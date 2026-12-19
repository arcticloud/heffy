//! Spoken replies (`say` lines) with a Windows voice
//! (Windows.Media.SpeechSynthesis, the OneCore voices in Settings > Time &
//! language > Speech). No key, no network: the macOS "system" engine.
//!
//! The synthesiser renders a WAV in memory; we convert it to 24 kHz mono and
//! play it through our own [`VoicePlayer`], so speech uses the same device
//! handling as the live voice and `stop()` silences it at once (MediaPlayer
//! would add a second playback stack with its own failure modes).
//!
//! Lines are queued and spoken in order on one worker thread (MTA).
//! `stop()` drops the line playing and every line queued.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation};
use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
use windows::core::HSTRING;

use super::com::ComGuard;
use super::convert::{Converter, parse_wav};
use super::render::VoicePlayer;
use super::text::{is_cyrillic_text, speaking_rate, speech_pieces};

/// Characters per synthesiser call after the first sentence.
const PIECE_CHARS: usize = 300;
use crate::contracts::{AUDIO_RATE, VoiceSink};

enum Cmd {
    Say(u64, String),
    Configure { voice: Option<String>, rate: f64 },
}

pub struct Speaker {
    tx: Option<mpsc::Sender<Cmd>>,
    generation: Arc<AtomicU64>,
    /// Lines queued, rendering or playing (S21, GLM W4): Heffy is "speaking"
    /// from the moment a line is queued, not only once its sound starts.
    lines: Arc<Lines>,
    player: Arc<Mutex<VoicePlayer>>,
    thread: Option<JoinHandle<()>>,
}

impl Speaker {
    /// `voice`: a name from [`Speaker::voices`] (or a voice id); `None` = the
    /// Windows default, switched to an installed Russian voice for a Cyrillic
    /// line when the default cannot read it.
    pub fn new(voice: Option<&str>, rate: f64) -> Result<Self, String> {
        let player = Arc::new(Mutex::new(VoicePlayer::new()?));
        let generation = Arc::new(AtomicU64::new(0));
        let lines = Arc::new(Lines::default());
        let (tx, rx) = mpsc::channel();
        let (p2, g2, l2) = (player.clone(), generation.clone(), lines.clone());
        let thread = std::thread::Builder::new()
            .name("heffy-tts".into())
            .spawn(move || worker(rx, p2, g2, l2))
            .map_err(|e| format!("could not start the speech thread: {e}"))?;
        let s = Self {
            tx: Some(tx),
            generation,
            lines,
            player,
            thread: Some(thread),
        };
        s.configure(voice, rate);
        Ok(s)
    }

    pub fn configure(&self, voice: Option<&str>, rate: f64) {
        self.send(Cmd::Configure {
            voice: voice.map(str::to_owned).filter(|v| !v.trim().is_empty()),
            rate,
        });
    }

    /// Queues one line; lines play in order.
    pub fn speak(&self, text: &str) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        self.lines.queued();
        if !self.send(Cmd::Say(self.generation.load(Ordering::SeqCst), t.to_owned())) {
            self.lines.done();
        }
    }

    /// Stops now and drops everything queued (talk key, Esc, barge-in).
    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut p) = self.player.lock() {
            p.flush();
        }
    }

    /// A short soft two-note sound (wake word heard), about 0.2 s, quiet.
    /// Returns how long it plays, from its own samples and the playback rate
    /// (zero when the player is unavailable).
    pub fn chime(&self) -> std::time::Duration {
        let samples = chime_samples();
        match self.player.lock() {
            Ok(mut p) => {
                p.play_samples(&samples);
                chime_length(&samples)
            }
            Err(_) => std::time::Duration::ZERO,
        }
    }

    /// True while a line is being played.
    pub fn is_speaking(&self) -> bool {
        self.player.lock().map(|p| !p.is_idle()).unwrap_or(false)
    }

    /// True from the moment a line is queued until it has played out (or a
    /// stop dropped it): rendering a long line can take longer than any
    /// fixed pause, so the wake word stays muted the whole time (S21). The
    /// chime is not a line: it plays as the request starts and must not
    /// mute the person's first words.
    pub fn is_busy(&self) -> bool {
        self.lines.busy()
    }

    fn send(&self, c: Cmd) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(c).is_ok())
    }

    /// Installed voice names for the Settings picker ("Microsoft Irina").
    pub fn voices() -> Vec<String> {
        Self::voices_with_language().into_iter().map(|(n, _)| n).collect()
    }

    /// (name, BCP-47 language) of every installed voice.
    pub fn voices_with_language() -> Vec<(String, String)> {
        let _com = ComGuard::mta();
        let Ok(all) = SpeechSynthesizer::AllVoices() else {
            return Vec::new();
        };
        all.into_iter()
            .filter_map(|v| Some((v.DisplayName().ok()?.to_string(), v.Language().ok()?.to_string())))
            .collect()
    }

    /// Renders `text` to 24 kHz mono PCM16 without playing it.
    pub fn synthesize(text: &str, voice: Option<&str>, rate: f64) -> Result<Vec<i16>, String> {
        let _com = ComGuard::mta()?;
        let synth = SpeechSynthesizer::new().map_err(|e| format!("Windows speech is not available: {e}"))?;
        let mut cfg = Config {
            voice: voice.map(str::to_owned),
            rate,
            applied: None,
        };
        cfg.apply(&synth, text);
        render(&synth, text)
    }
}

/// Two sine notes (E5 then A5) with soft edges, at about -20 dBFS.
pub fn chime_samples() -> Vec<i16> {
    let rate = AUDIO_RATE as f64;
    let mut out = Vec::new();
    for (freq, ms) in [(659.25, 90.0), (880.0, 120.0)] {
        let n = (rate * ms / 1000.0) as usize;
        let edge = (rate * 0.012) as usize;
        for i in 0..n {
            let env = (i.min(n - 1 - i) as f64 / edge as f64).min(1.0);
            let v = (std::f64::consts::TAU * freq * i as f64 / rate).sin() * env * 3200.0;
            out.push(v as i16);
        }
    }
    out
}

/// How long `samples` play at the playback rate.
fn chime_length(samples: &[i16]) -> std::time::Duration {
    std::time::Duration::from_secs_f64(samples.len() as f64 / f64::from(AUDIO_RATE))
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.stop();
        self.tx = None; // ends the worker's recv loop
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Config {
    voice: Option<String>,
    rate: f64,
    /// Voice id currently set on the synthesiser.
    applied: Option<String>,
}

fn find_voice(want: &str) -> Option<VoiceInformation> {
    let all = SpeechSynthesizer::AllVoices().ok()?;
    let want_l = want.to_lowercase();
    let voices: Vec<VoiceInformation> = all.into_iter().collect();
    let name = |v: &VoiceInformation| {
        v.DisplayName()
            .map(|s| s.to_string().to_lowercase())
            .unwrap_or_default()
    };
    let id = |v: &VoiceInformation| v.Id().map(|s| s.to_string().to_lowercase()).unwrap_or_default();
    voices
        .iter()
        .find(|v| name(v) == want_l || id(v) == want_l)
        .or_else(|| voices.iter().find(|v| name(v).contains(&want_l)))
        .cloned()
}

fn voice_for_language(prefixes: &[&str]) -> Option<VoiceInformation> {
    let all = SpeechSynthesizer::AllVoices().ok()?;
    all.into_iter().find(|v| {
        let lang = v.Language().map(|s| s.to_string().to_lowercase()).unwrap_or_default();
        prefixes.iter().any(|p| lang.starts_with(p))
    })
}

impl Config {
    fn apply(&mut self, synth: &SpeechSynthesizer, text: &str) {
        let target = match &self.voice {
            Some(v) => find_voice(v),
            None => {
                let default = SpeechSynthesizer::DefaultVoice().ok();
                let lang = default
                    .as_ref()
                    .and_then(|v| v.Language().ok())
                    .map(|s| s.to_string().to_lowercase())
                    .unwrap_or_default();
                const CYRILLIC: [&str; 6] = ["ru", "uk", "be", "bg", "sr", "kk"];
                if is_cyrillic_text(text) && !CYRILLIC.iter().any(|p| lang.starts_with(p)) {
                    voice_for_language(&["ru", "uk"]).or(default)
                } else {
                    default
                }
            }
        };
        if let Some(v) = target {
            let id = v.Id().map(|s| s.to_string()).ok();
            if id != self.applied && synth.SetVoice(&v).is_ok() {
                self.applied = id;
            }
        }
        if let Ok(o) = synth.Options() {
            let _ = o.SetSpeakingRate(speaking_rate(self.rate));
        }
    }
}

fn render(synth: &SpeechSynthesizer, text: &str) -> Result<Vec<i16>, String> {
    let fail = |e: windows::core::Error| format!("Windows speech failed: {}", e.message());
    let stream = synth
        .SynthesizeTextToStreamAsync(&HSTRING::from(text))
        .map_err(fail)?
        .join()
        .map_err(fail)?;
    let size = u32::try_from(stream.Size().map_err(fail)?).map_err(|_| "speech too long".to_string())?;
    let buffer = Buffer::Create(size).map_err(fail)?;
    let ib = stream
        .ReadAsync(&buffer, size, InputStreamOptions::None)
        .map_err(fail)?
        .join()
        .map_err(fail)?;
    let reader = DataReader::FromBuffer(&ib).map_err(fail)?;
    let mut bytes = vec![0u8; reader.UnconsumedBufferLength().map_err(fail)? as usize];
    reader.ReadBytes(&mut bytes).map_err(fail)?;
    let (fmt, data) = parse_wav(&bytes)?;
    let mut conv = Converter::new(fmt, AUDIO_RATE)?;
    let mut out = Vec::with_capacity(data.len());
    conv.push(data, &mut out);
    conv.finish(&mut out);
    Ok(out)
}

/// Spoken lines not finished yet: queued by `speak`, done by the worker
/// after the line played out or was dropped.
#[derive(Default)]
pub struct Lines(AtomicUsize);

impl Lines {
    pub fn queued(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    pub fn done(&self) {
        let mut n = self.0.load(Ordering::SeqCst);
        while n > 0 {
            match self.0.compare_exchange(n, n - 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return,
                Err(now) => n = now,
            }
        }
    }
    pub fn busy(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }
}

fn worker(rx: mpsc::Receiver<Cmd>, player: Arc<Mutex<VoicePlayer>>, generation: Arc<AtomicU64>, lines: Arc<Lines>) {
    let Ok(_com) = ComGuard::mta() else { return };
    let Ok(synth) = SpeechSynthesizer::new() else { return };
    let mut cfg = Config {
        voice: None,
        rate: 1.0,
        applied: None,
    };
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Configure { voice, rate } => {
                cfg.voice = voice;
                cfg.rate = rate;
            }
            Cmd::Say(g, text) => {
                say(&synth, &mut cfg, &player, &generation, g, &text);
                lines.done();
            }
        }
    }
}

/// One line: rendered piece by piece and played; returns once it played
/// out or a stop dropped it.
fn say(
    synth: &SpeechSynthesizer,
    cfg: &mut Config,
    player: &Mutex<VoicePlayer>,
    generation: &AtomicU64,
    g: u64,
    text: &str,
) {
    if g != generation.load(Ordering::SeqCst) {
        return;
    }
    // One voice for the whole line, chosen from all of it.
    cfg.apply(synth, text);
    // Sentence by sentence: speech starts after the first one is
    // rendered; the rest render (much faster than real time)
    // while it plays, queued back to back.
    for piece in speech_pieces(text, PIECE_CHARS) {
        if g != generation.load(Ordering::SeqCst) {
            break;
        }
        let Ok(pcm) = render(synth, &piece) else { continue };
        // Play under the lock and re-check: a stop() between
        // render and here bumped the generation, and its flush
        // is ordered after this play by the same lock.
        if let Ok(mut p) = player.lock()
            && g == generation.load(Ordering::SeqCst)
        {
            p.play_samples(&pcm);
        }
    }
    // Wait for this line before rendering the next, so a stop()
    // never leaves rendered-but-unplayed lines behind.
    loop {
        let idle = player
            .lock()
            .map(|p| p.wait_idle(Duration::from_millis(20)))
            .unwrap_or(true);
        if idle || g != generation.load(Ordering::SeqCst) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S21: a line counts from its queueing to its end; a stray done never
    /// goes below zero.
    #[test]
    fn lines_count_from_queued_to_done() {
        let l = Lines::default();
        assert!(!l.busy());
        l.queued();
        l.queued();
        l.done();
        assert!(l.busy(), "one still queued or rendering");
        l.done();
        l.done();
        assert!(!l.busy());
        l.queued();
        assert!(l.busy());
    }

    /// `HEFFY_AUDIO_E2E=1`: the default voice renders speech (no playback).
    #[test]
    fn e2e_synthesize() {
        if std::env::var("HEFFY_AUDIO_E2E").as_deref() != Ok("1") {
            return;
        }
        let voices = Speaker::voices();
        assert!(!voices.is_empty(), "no Windows voices installed");
        let pcm = Speaker::synthesize("Heffy test.", None, 1.0).unwrap();
        // About a second of speech at 24 kHz, with real signal in it.
        assert!(pcm.len() > 12_000, "{}", pcm.len());
        assert!(pcm.iter().any(|v| v.unsigned_abs() > 1000));
        let named = Speaker::synthesize("Test.", Some(&voices[0]), 1.5).unwrap();
        assert!(!named.is_empty());
    }

    /// `HEFFY_AUDIO_E2E=1`: speak queues and plays; stop silences at once
    /// and drops the queued lines.
    #[test]
    fn e2e_speak_and_stop() {
        if std::env::var("HEFFY_AUDIO_E2E").as_deref() != Ok("1") {
            return;
        }
        let s = Speaker::new(None, 1.0).unwrap();
        s.speak("This is a long sentence that keeps the voice busy for a few seconds at least.");
        s.speak("A second line that must never be heard.");
        let t = std::time::Instant::now();
        while !s.is_speaking() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(s.is_speaking(), "speech did not start");
        let started = t.elapsed();
        std::thread::sleep(Duration::from_millis(300));
        let t = std::time::Instant::now();
        s.stop();
        while s.is_speaking() && t.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!s.is_speaking(), "still speaking after stop");
        let stopped = t.elapsed();
        std::thread::sleep(Duration::from_millis(500));
        assert!(!s.is_speaking(), "the queued line played after stop");
        eprintln!("tts: first audio after {started:?}, silent {stopped:?} after stop");
    }
}
