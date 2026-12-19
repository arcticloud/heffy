//! Microphone capture and voice playback (WASAPI). Work package B.
//!
//! - [`mic`] / [`mic_with_events`]: a [`MicSource`] giving 24 kHz mono PCM16
//!   in exact 1920-byte (40 ms) chunks and a 0..1 level at ~20 Hz. Device
//!   changes, stalls (2 s warn / 12 s stop) and failures arrive as
//!   [`MicEvent`]s.
//! - [`voice`]: a [`VoiceSink`] that plays the brain's kind-3 audio on the
//!   default speakers; `flush()` silences it at once.
//! - [`list_inputs`]: capture endpoints as (id, friendly name).
//! - [`Speaker`]: reads `say` text aloud with a Windows voice.
//! - [`mic_test`]: `heffy --mic-test`.
//!
//! Pure logic (chunker, level, watchdog, resampler, format conversion) lives
//! in modules without Windows calls so it is tested on any OS.
#![allow(dead_code)]

pub mod chunk;
pub mod convert;
pub mod level;
pub mod own_spans;
pub mod pcm;
pub mod resample;
pub mod text;
pub mod watch;

#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod com;
#[cfg(windows)]
mod meter;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod tts;

#[cfg(windows)]
#[allow(unused_imports)] // API for the controller (WP owner of controller.rs)
pub use capture::{EventFn, MicEvent, WasapiMic};
#[cfg(windows)]
pub use meter::OutputMeter;
// 026-L2-own-audio: the timeline of sounds Heffy plays itself (issue #12).
pub use own_spans::OwnSpans;
#[cfg(windows)]
pub use render::VoicePlayer;
#[cfg(windows)]
#[allow(unused_imports)]
pub use tts::Speaker;

use crate::contracts::{CapturedAudio, MicSource, VoiceSink};

/// The microphone, following the Windows default input unless `start` gets
/// an endpoint id. Events are dropped; use [`mic_with_events`] to see them.
#[cfg(windows)]
pub fn mic() -> Box<dyn MicSource> {
    Box::new(WasapiMic::new())
}

/// The microphone with a handler for device changes, stalls and failures
/// (called on the capture thread).
#[cfg(windows)]
pub fn mic_with_events(on_event: EventFn) -> Box<dyn MicSource> {
    let mut m = WasapiMic::new();
    m.set_events(on_event);
    Box::new(m)
}

/// Voice playback on the default speakers. The device opens on the first
/// sound, so this succeeds even when no speakers are connected yet.
#[cfg(windows)]
pub fn voice() -> Result<Box<dyn VoiceSink>, String> {
    Ok(Box::new(VoicePlayer::new()?))
}

/// Active microphones as (endpoint id, friendly name). The id goes to
/// `MicSource::start` and `Settings::microphone_id`.
#[cfg(windows)]
pub fn list_inputs() -> Vec<(String, String)> {
    com::list_inputs()
}

#[cfg(not(windows))]
pub fn mic() -> Box<dyn MicSource> {
    struct NoMic;
    impl MicSource for NoMic {
        fn start(
            &mut self,
            _: Option<&str>,
            _: Box<dyn FnMut(CapturedAudio) + Send>,
            _: Box<dyn FnMut(f32) + Send>,
        ) -> Result<(), String> {
            Err("microphone capture is only available on Windows".into())
        }
        fn stop(&mut self) -> Result<(), String> {
            Ok(())
        }
    }
    Box::new(NoMic)
}

#[cfg(not(windows))]
pub fn voice() -> Result<Box<dyn VoiceSink>, String> {
    Err("voice playback is only available on Windows".into())
}

#[cfg(not(windows))]
pub fn list_inputs() -> Vec<(String, String)> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn mic_test() -> Result<(), String> {
    Err("--mic-test is only available on Windows".into())
}

/// Where `--mic-test` writes its report besides the console.
#[cfg(windows)]
pub fn mic_test_log_path() -> std::path::PathBuf {
    std::env::temp_dir().join("heffy-mic-test.log")
}

/// `heffy --mic-test`: 3 s from the default microphone, then a quiet
/// 0.5 s 440 Hz tone. The app is a GUI-subsystem binary, so the report goes
/// to the parent console (`AttachConsole`) or the pipe it was started with,
/// and always to `%TEMP%\heffy-mic-test.log`.
#[cfg(windows)]
pub fn mic_test() -> Result<(), String> {
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::{eCapture, eRender};
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    let log_path = mic_test_log_path();
    let log = Mutex::new(std::fs::File::create(&log_path).ok());
    let say = |line: String| {
        let _ = writeln!(std::io::stdout(), "{line}");
        if let Ok(mut g) = log.lock() {
            if let Some(f) = g.as_mut() {
                let _ = writeln!(f, "{line}");
            }
        }
    };
    say(String::new());
    say(format!("Heffy mic test (report also in {})", log_path.display()));

    {
        let _com = com::ComGuard::mta()?;
        let en = com::enumerator()?;
        for (label, flow) in [("default input ", eCapture), ("default output", eRender)] {
            match com::default_device(&en, flow) {
                Ok(d) => say(format!(
                    "{label}: {}{}\n                path: {}\n                Windows volume: {}",
                    com::friendly_name(&d),
                    if com::is_bluetooth(&d) {
                        "  [Bluetooth: hands-free profile while the mic is open]"
                    } else {
                        ""
                    },
                    com::device_path(&d).unwrap_or_else(|| "?".into()),
                    com::volume(&d)
                        .map(|(v, m)| format!("{:.0}%{}", v * 100.0, if m { ", MUTED" } else { "" }))
                        .unwrap_or_else(|| "?".into())
                )),
                Err(e) => say(format!(
                    "{label}: none ({})",
                    convert::describe_hresult(com::hr(&e), "device")
                )),
            }
        }
    }
    let inputs = list_inputs();
    say(format!("microphones: {}", inputs.len()));
    for (id, name) in &inputs {
        say(format!("  - {name}  ({id})"));
    }

    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let sizes = Arc::new(Mutex::new(Vec::<usize>::new()));
    let peak_sample = Arc::new(Mutex::new(0u16));
    let levels = Arc::new(Mutex::new(Vec::<f32>::new()));
    let ev2 = events.clone();
    let mut mic = mic_with_events(Box::new(move |e| {
        if let Ok(mut g) = ev2.lock() {
            g.push(format!("{e:?}"));
        }
    }));
    let (s2, p2, l2) = (sizes.clone(), peak_sample.clone(), levels.clone());
    let t0 = Instant::now();
    mic.start(
        None,
        Box::new(move |c: CapturedAudio| {
            let peak = c
                .pcm
                .chunks_exact(2)
                .map(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs())
                .max()
                .unwrap_or(0);
            if let Ok(mut g) = p2.lock() {
                *g = (*g).max(peak);
            }
            if let Ok(mut g) = s2.lock() {
                g.push(c.pcm.len());
            }
        }),
        Box::new(move |l| {
            if let Ok(mut g) = l2.lock() {
                g.push(l);
            }
        }),
    )
    .map_err(|e| {
        say(format!("microphone failed: {e}"));
        e
    })?;
    let opened_in = t0.elapsed();
    std::thread::sleep(Duration::from_secs(3));
    mic.stop()?;

    for e in events.lock().map(|g| g.clone()).unwrap_or_default() {
        say(format!("event: {e}"));
    }
    let sizes = sizes.lock().map(|g| g.clone()).unwrap_or_default();
    let mut hist = BTreeMap::new();
    for s in &sizes {
        *hist.entry(*s).or_insert(0usize) += 1;
    }
    let total: usize = sizes.iter().sum();
    say(format!(
        "captured 3 s (opened in {} ms): {} chunks, bytes per chunk {:?}, {} bytes = {:.2} s of 24 kHz audio",
        opened_in.as_millis(),
        sizes.len(),
        hist,
        total,
        total as f64 / 48_000.0
    ));
    let levels = levels.lock().map(|g| g.clone()).unwrap_or_default();
    let peak_level = levels.iter().copied().fold(0f32, f32::max);
    let mean_level = if levels.is_empty() {
        0.0
    } else {
        levels.iter().sum::<f32>() / levels.len() as f32
    };
    let min_level = levels.iter().copied().fold(1f32, f32::min);
    let ps = *peak_sample.lock().map_err(|_| "lock")?;
    let peak_db = if ps == 0 {
        f64::NEG_INFINITY
    } else {
        20.0 * (f64::from(ps) / 32768.0).log10()
    };
    say(format!(
        "level (0..1 = -50..0 dBFS, {} reports): peak {:.2}, mean {:.2}, min {:.2}; peak sample {} ({:.1} dBFS)",
        levels.len(),
        peak_level,
        mean_level,
        min_level,
        ps,
        peak_db
    ));
    if ps == 0 {
        say(
            "WARNING: every sample was zero. The mic may be muted, blocked in privacy settings, or a dead channel."
                .into(),
        );
    } else if peak_db < -70.0 {
        // A live mic in a quiet room still shows -60..-40 dBFS of room noise.
        say("WARNING: near-digital silence (below -70 dBFS). Check the mic's own mute button and gain.".into());
    }

    say("playing a 0.5 s 440 Hz tone at -20 dBFS on the default output...".into());
    let mut player = VoicePlayer::new()?;
    player.play_samples(&pcm::tone(440.0, 0.5, 0.1));
    let ok = player.wait_idle(Duration::from_secs(3));
    match player.take_error() {
        Some(e) => say(format!("playback problem: {e}")),
        None if ok => say("tone played".into()),
        None => say("tone did not finish within 3 s".into()),
    }
    Ok(())
}
