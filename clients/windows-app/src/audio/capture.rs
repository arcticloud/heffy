//! Microphone capture: WASAPI shared mode, event-driven, on its own MTA thread.
//!
//! Format: we ask Windows for 24 kHz mono PCM16 directly
//! (`AUTOCONVERTPCM | SRC_DEFAULT_QUALITY`), which runs the engine's own
//! resampler. Arrays with more than two channels skip that and open in the
//! mix format, so we take channel 0 ourselves (see `convert::mono_rule`);
//! a device that refuses the conversion gets the same treatment. Setting
//! `HEFFY_AUDIO_NO_AUTOCONVERT=1` forces our own path (for testing it).
//!
//! Failures never hang or panic: `start` returns the first open error as a
//! sentence for the user (blocked by privacy settings, no mic, in use), and
//! later problems arrive as [`MicEvent`]s. When following the default device,
//! a default change or a disconnect reopens the new default; a chosen device
//! that disappears ends capture with `MicEvent::Failed`.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, WAVEFORMATEX, eCapture,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::WaitForMultipleObjects;

use super::chunk::Chunker;
use super::com::{self, ComGuard, Event};
use super::convert::{
    AUDCLNT_E_DEVICE_INVALIDATED, Converter, E_ACCESSDENIED, Format, describe_hresult, mono_rule, parse_waveformat,
};
use super::level::LevelMeter;
use super::watch::{AudioWatch, Verdict};
use crate::contracts::{AUDIO_RATE, CapturedAudio, MicSource};

/// What happens to the microphone besides PCM and levels.
#[derive(Clone, Debug, PartialEq)]
pub enum MicEvent {
    /// Capture runs on `name`. `format` is what Windows delivers and how it is
    /// turned into 24 kHz mono. `bluetooth`: opening it switched a headset to
    /// the hands-free profile (narrow-band audio until the mic closes).
    /// `muted`: the Windows mute switch for this mic is on (PCM arrives, all
    /// silence).
    Opened {
        name: String,
        format: String,
        bluetooth: bool,
        muted: bool,
    },
    /// The chosen microphone is gone; capture uses the default instead.
    UsingDefault { name: String },
    /// The default microphone changed (or was unplugged) and capture moved to
    /// the new one.
    Switched { name: String },
    /// No audio for 2 s (once per stall).
    Stalled { seconds: f64 },
    /// Audio is arriving again after `Stalled`.
    Recovered,
    /// Capture ended by itself (disconnect, 12 s without audio). Text for the
    /// user. The final partial chunk has been delivered; `stop()` is still
    /// safe to call.
    Failed(String),
}

pub type EventFn = Box<dyn FnMut(MicEvent) + Send>;

/// Time to wait for the first open (a Bluetooth headset switching profiles
/// can take a few seconds).
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);
/// Shared-mode buffer: room for scheduling hiccups; latency is set by the
/// engine period (10 ms), not by this.
const BUFFER_HNS: i64 = 2_000_000;
const DEFAULT_CHECK: Duration = Duration::from_secs(1);

pub struct WasapiMic {
    events: Arc<Mutex<Option<EventFn>>>,
    running: Option<Running>,
}

struct Running {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Default for WasapiMic {
    fn default() -> Self {
        Self::new()
    }
}

impl WasapiMic {
    pub fn new() -> Self {
        Self {
            events: Arc::new(Mutex::new(None)),
            running: None,
        }
    }

    /// Receives [`MicEvent`]s from the capture thread.
    pub fn set_events(&mut self, f: EventFn) {
        if let Ok(mut g) = self.events.lock() {
            *g = Some(f);
        }
    }
}

impl Drop for WasapiMic {
    fn drop(&mut self) {
        let _ = MicSource::stop(self);
    }
}

impl MicSource for WasapiMic {
    fn start(
        &mut self,
        device: Option<&str>,
        on_chunk: Box<dyn FnMut(CapturedAudio) + Send>,
        on_level: Box<dyn FnMut(f32) + Send>,
    ) -> Result<(), String> {
        let _ = self.stop();
        let stop = Arc::new(Event::new()?);
        let (tx, rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let ctx = Ctx {
            want: device.map(str::to_owned).filter(|s| !s.is_empty()),
            stop: stop.clone(),
            events: self.events.clone(),
            on_chunk,
            on_level,
        };
        let thread = std::thread::Builder::new()
            .name("heffy-mic".into())
            .spawn(move || capture_thread(ctx, tx))
            .map_err(|e| format!("could not start the microphone thread: {e}"))?;
        match rx.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok(())) => {
                self.running = Some(Running {
                    stop,
                    thread: Some(thread),
                });
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                // Stuck in the driver: tell the thread to give up when it
                // returns, do not block the caller on it.
                stop.set();
                Err("The microphone did not start within 10 seconds. Unplug it and plug it back in, or pick another microphone.".into())
            }
        }
    }

    fn stop(&mut self) -> Result<(), String> {
        let Some(mut r) = self.running.take() else {
            return Ok(());
        };
        r.stop.set();
        if let Some(t) = r.thread.take() {
            t.join().map_err(|_| "the microphone thread crashed".to_string())?;
        }
        Ok(())
    }
}

struct Ctx {
    want: Option<String>,
    stop: Arc<Event>,
    events: Arc<Mutex<Option<EventFn>>>,
    on_chunk: Box<dyn FnMut(CapturedAudio) + Send>,
    on_level: Box<dyn FnMut(f32) + Send>,
}

impl Ctx {
    fn emit(&self, e: MicEvent) {
        if let Ok(mut g) = self.events.lock() {
            if let Some(f) = g.as_mut() {
                f(e);
            }
        }
    }
}

/// Chunks and levels across device sessions (a device switch keeps the
/// chunk boundary going). Every 24 kHz sample carries the wall-clock time
/// at which it was captured; a chunk reports the first sample's capture
/// time and the end boundary of the last sample, never the later time it
/// happens to leave a queue.
struct Pipeline {
    chunker: Chunker,
    meter: LevelMeter,
    samples: Vec<i16>,
    /// Capture time of each sample in `samples`; `None` means the device
    /// timestamp was missing, invalid or carried `TIMESTAMP_ERROR`.
    times: VecDeque<Option<Instant>>,
    /// Capture time of each sample already waiting in `chunker`.
    pending: VecDeque<Option<Instant>>,
}

impl Pipeline {
    fn feed(&mut self, ctx: &mut Ctx) {
        if self.samples.is_empty() {
            return;
        }
        {
            let Pipeline {
                chunker,
                samples,
                times,
                pending,
                ..
            } = self;
            pending.extend(times.drain(..));
            chunker.push(samples.as_slice(), |bytes| {
                let chunk = timed_chunk(pending, bytes);
                (ctx.on_chunk)(chunk);
            });
        }
        self.meter.push(&self.samples, &mut ctx.on_level);
        self.samples.clear();
    }

    fn finish(&mut self, ctx: &mut Ctx) {
        if let Some(bytes) = self.chunker.flush() {
            let chunk = timed_chunk(&mut self.pending, bytes);
            (ctx.on_chunk)(chunk);
        }
        self.pending.clear();
    }
}

fn sample_dur() -> Duration {
    Duration::from_secs_f64(1.0 / AUDIO_RATE as f64)
}

/// Bounds a newly emitted chunk from the capture times of its samples: the
/// first sample's time and the end of the last sample's period. A missing
/// or unreliable sample marks the whole chunk unreliable so it cannot
/// approve a voice confirmation.
fn timed_chunk(pending: &mut VecDeque<Option<Instant>>, bytes: Vec<u8>) -> CapturedAudio {
    let n = (bytes.len() / 2).max(1);
    let mut reliable = true;
    let mut from: Option<Instant> = None;
    let mut last: Option<Instant> = None;
    for _ in 0..n {
        match pending.pop_front() {
            Some(Some(t)) => {
                if from.is_none() {
                    from = Some(t);
                }
                last = Some(t);
            }
            Some(None) | None => reliable = false,
        }
    }
    let fallback = Instant::now();
    let from = from.unwrap_or(fallback);
    let last = last.unwrap_or(from);
    let to = last.checked_add(sample_dur()).unwrap_or(last);
    CapturedAudio::with_reliability(bytes, from, to, reliable)
}

/// WASAPI's `GetBuffer` QPC position is always in units of 100 ns, while
/// `QueryPerformanceCounter`/`QueryPerformanceFrequency` use raw counter
/// ticks. Convert raw QPC ticks to the shared 100 ns scale with the actual
/// counter frequency, then map them onto the same `Instant` clock the output
/// meter and confirmation reports use.
const WASAPI_UNITS_PER_SEC: i128 = 10_000_000;

fn qpc_to_100ns(raw_qpc: i64, freq: i64) -> Option<i64> {
    if freq <= 0 {
        return None;
    }
    let product = i128::from(raw_qpc) * WASAPI_UNITS_PER_SEC;
    let f = i128::from(freq);
    let mut q = product / f;
    let rem = product % f;
    if rem.abs() * 2 >= f {
        q += if product < 0 { -1 } else { 1 };
    }
    i64::try_from(q).ok()
}

struct CaptureClock {
    base: Instant,
    base_100ns: i64,
    freq: i64,
}

impl CaptureClock {
    fn new() -> Self {
        let mut freq = 0i64;
        let mut q1 = 0i64;
        let mut q2 = 0i64;
        let _ = unsafe { QueryPerformanceFrequency(&mut freq) };
        let _ = unsafe { QueryPerformanceCounter(&mut q1) };
        let base = Instant::now();
        let _ = unsafe { QueryPerformanceCounter(&mut q2) };
        let raw = q1 / 2 + q2 / 2;
        let base_100ns = qpc_to_100ns(raw, freq).unwrap_or(0);
        Self { base, base_100ns, freq }
    }

    #[cfg(test)]
    fn from_raw_qpc(base: Instant, raw_qpc: i64, freq: i64) -> Option<Self> {
        let base_100ns = qpc_to_100ns(raw_qpc, freq)?;
        Some(Self { base, base_100ns, freq })
    }

    /// Maps a WASAPI 100 ns timestamp (not raw QPC ticks) to `Instant`.
    /// Missing/zero timestamps or an unknown counter frequency return None,
    /// which makes the audio unreliable.
    fn instant_at_wasapi(&self, qpc_100ns: u64) -> Option<Instant> {
        if self.freq <= 0 || self.base_100ns <= 0 || qpc_100ns == 0 {
            return None;
        }
        let delta = i128::from(qpc_100ns) - i128::from(self.base_100ns);
        let ns = delta.checked_mul(100)?;
        if ns >= 0 {
            let dur = Duration::from_nanos(u64::try_from(ns).ok()?);
            self.base.checked_add(dur)
        } else {
            let dur = Duration::from_nanos(u64::try_from(-ns).ok()?);
            self.base.checked_sub(dur)
        }
    }
}

fn shift(base: Instant, secs: f64) -> Instant {
    if secs >= 0.0 {
        base + Duration::from_secs_f64(secs)
    } else {
        base.checked_sub(Duration::from_secs_f64(-secs)).unwrap_or(base)
    }
}

/// Stamps `produced` new output samples of a packet on the shared clock.
/// `out_before` and `in_before` are sample counts before this packet; wasapi
/// reports the device QPC position of the first input frame it records.
fn stamp_packet(
    input: &Format,
    out_before: u64,
    in_before: u64,
    produced: usize,
    times: &mut VecDeque<Option<Instant>>,
    clock: &CaptureClock,
    qpc_100ns: u64,
) -> Option<Instant> {
    if produced == 0 {
        return None;
    }
    let in_rate = f64::from(input.rate);
    let qinst = clock.instant_at_wasapi(qpc_100ns)?;
    let offset = out_before as f64 / f64::from(AUDIO_RATE) - in_before as f64 / in_rate;
    let t0 = shift(qinst, offset);
    for i in 0..produced {
        times.push_back(Some(t0 + Duration::from_secs_f64(i as f64 / f64::from(AUDIO_RATE))));
    }
    Some(t0)
}

struct Session {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: Event,
    conv: Converter,
    block: usize,
    id: String,
    name: String,
    format: String,
    bluetooth: bool,
    muted: bool,
    /// Device input frames read in this session, and 24 kHz output samples
    /// produced by the converter. The resampler places output sample `k` at
    /// input time `k / rate`, which lets each packet's QPC bound its samples.
    in_samples: u64,
    out_samples: u64,
    /// End boundary of the last output sample already stamped (for the
    /// converter look-ahead flushed at stop/device change).
    next_time: Option<Instant>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

impl Session {
    fn opened(&self) -> MicEvent {
        MicEvent::Opened {
            name: self.name.clone(),
            format: self.format.clone(),
            bluetooth: self.bluetooth,
            muted: self.muted,
        }
    }

    /// Reads every packet waiting in the endpoint buffer. Returns frames read.
    /// Each produced 24 kHz sample gets its capture time from the packet's
    /// WASAPI QPC position (first frame recorded), converted to `Instant`.
    fn drain(
        &mut self,
        out: &mut Vec<i16>,
        times: &mut VecDeque<Option<Instant>>,
        clock: &CaptureClock,
    ) -> windows::core::Result<usize> {
        let mut total = 0;
        loop {
            let n = unsafe { self.capture.GetNextPacketSize()? };
            if n == 0 {
                return Ok(total);
            }
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            let mut qpc = 0u64;
            unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?
            };
            let frames_us = frames as usize;
            let before = out.len();
            let timestamp_ok = flags & (AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32) == 0;
            if frames_us > 0 {
                if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    self.conv.push_silence(frames_us, out);
                } else {
                    let bytes = unsafe { std::slice::from_raw_parts(data, frames_us * self.block) };
                    self.conv.push(bytes, out);
                }
                let produced = out.len() - before;
                self.stamp(produced, times, clock, qpc, timestamp_ok);
            }
            self.in_samples += frames_us as u64;
            unsafe { self.capture.ReleaseBuffer(frames)? };
            total += frames_us;
        }
    }

    /// Gives `produced` new output samples the capture times of the packet
    /// that produced them. Output sample `k` sits at input time `k/out_rate`
    /// (no resampler group delay), so the packet's QPC position (in 100 ns
    /// WASAPI units) fixes the whole stream on the shared clock. A missing,
    /// invalid or errored timestamp marks these samples unreliable.
    fn stamp(
        &mut self,
        produced: usize,
        times: &mut VecDeque<Option<Instant>>,
        clock: &CaptureClock,
        qpc_100ns: u64,
        timestamp_ok: bool,
    ) {
        if produced == 0 {
            return;
        }
        let fmt = self.conv.format();
        let t0 = if timestamp_ok {
            stamp_packet(
                &fmt,
                self.out_samples,
                self.in_samples,
                produced,
                times,
                clock,
                qpc_100ns,
            )
        } else {
            None
        };
        self.out_samples += produced as u64;
        match t0 {
            Some(t0) => {
                self.next_time = Some(t0 + Duration::from_secs_f64(produced as f64 / f64::from(AUDIO_RATE)));
            }
            None => {
                for _ in 0..produced {
                    times.push_back(None);
                }
                self.next_time = None;
            }
        }
    }

    /// Flushes the converter look-ahead at stop or device change, giving the
    /// samples it still owes the times that follow the last stamped sample.
    fn flush_converter(&mut self, out: &mut Vec<i16>, times: &mut VecDeque<Option<Instant>>) {
        let before = out.len();
        self.conv.finish(out);
        let produced = out.len() - before;
        if produced == 0 {
            return;
        }
        let t0 = self.next_time;
        for i in 0..produced {
            times.push_back(t0.map(|t| t + Duration::from_secs_f64(i as f64 / f64::from(AUDIO_RATE))));
        }
        self.out_samples += produced as u64;
        if let Some(t0) = t0 {
            self.next_time = Some(t0 + Duration::from_secs_f64(produced as f64 / f64::from(AUDIO_RATE)));
        }
    }
}

fn mic_err(e: &windows::core::Error) -> String {
    describe_hresult(com::hr(e), "microphone")
}

/// Reads and frees the mix format.
fn mix_format(client: &IAudioClient) -> windows::core::Result<(Format, Vec<u8>)> {
    unsafe {
        let p = client.GetMixFormat()?;
        let len = 18 + usize::from((*p).cbSize);
        let raw = std::slice::from_raw_parts(p as *const u8, len).to_vec();
        CoTaskMemFree(Some(p as *const _));
        let fmt = parse_waveformat(&raw)
            .map_err(|e| windows::core::Error::new(windows::core::HRESULT(0x8889_0008u32 as i32), e))?;
        Ok((fmt, raw))
    }
}

fn activate(dev: &IMMDevice) -> windows::core::Result<IAudioClient> {
    unsafe { dev.Activate::<IAudioClient>(CLSCTX_ALL, None) }
}

fn open_session(dev: &IMMDevice) -> Result<Session, String> {
    let client = activate(dev).map_err(|e| mic_err(&e))?;
    let (mix, mix_raw) = mix_format(&client).map_err(|e| mic_err(&e))?;
    let force_own = std::env::var("HEFFY_AUDIO_NO_AUTOCONVERT").is_ok_and(|v| v == "1");
    let base = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;

    let mut chosen: Option<(IAudioClient, Format, String)> = None;
    if mix.channels <= 2 && !force_own {
        let want = Format::waveformatex_pcm16(AUDIO_RATE, 1);
        let flags = base | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let r = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                BUFFER_HNS,
                0,
                want.as_ptr() as *const WAVEFORMATEX,
                None,
            )
        };
        match r {
            Ok(()) => {
                chosen = Some((
                    client,
                    Format::BRAIN,
                    format!("{} -> 24000 Hz mono s16 (Windows converts)", mix.describe()),
                ))
            }
            Err(e) if com::hr(&e) == E_ACCESSDENIED => return Err(mic_err(&e)),
            // Refused: a failed Initialize leaves the client unusable, so
            // the mix-format path below activates a fresh one.
            Err(_) => {}
        }
    }
    let (client, fmt, format) = match chosen {
        Some(c) => c,
        None => {
            let client = activate(dev).map_err(|e| mic_err(&e))?;
            unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    base,
                    BUFFER_HNS,
                    0,
                    mix_raw.as_ptr() as *const WAVEFORMATEX,
                    None,
                )
            }
            .map_err(|e| mic_err(&e))?;
            let desc = format!("{} ({}) -> 24000 Hz mono s16", mix.describe(), mono_rule(mix.channels));
            (client, mix, desc)
        }
    };
    let conv = Converter::new(fmt, AUDIO_RATE)?;
    let capture: IAudioCaptureClient = unsafe { client.GetService() }.map_err(|e| mic_err(&e))?;
    let event = Event::new()?;
    unsafe { client.SetEventHandle(event.0) }.map_err(|e| mic_err(&e))?;
    unsafe { client.Start() }.map_err(|e| mic_err(&e))?;
    Ok(Session {
        client,
        capture,
        event,
        conv,
        block: usize::from(fmt.block_align),
        id: com::device_id(dev),
        name: com::friendly_name(dev),
        format,
        bluetooth: com::is_bluetooth(dev),
        muted: com::volume(dev).is_some_and(|(_, m)| m),
        in_samples: 0,
        out_samples: 0,
        next_time: None,
    })
}

/// Opens the wanted device, or the default. The bool is true when the wanted
/// device was not usable and the default was opened instead.
fn open(en: &IMMDeviceEnumerator, want: Option<&str>) -> Result<(Session, bool), String> {
    if let Some(id) = want {
        match com::device_by_id(en, id)
            .map_err(|e| mic_err(&e))
            .and_then(|d| open_session(&d))
        {
            Ok(s) => return Ok((s, false)),
            // Privacy blocks every mic: say so instead of trying the default.
            Err(e) if e == describe_hresult(E_ACCESSDENIED, "microphone") => return Err(e),
            Err(_) => {}
        }
    }
    let dev = com::default_device(en, eCapture).map_err(|e| mic_err(&e))?;
    Ok((open_session(&dev)?, want.is_some()))
}

fn default_id(en: &IMMDeviceEnumerator) -> Option<String> {
    com::default_device(en, eCapture).ok().map(|d| com::device_id(&d))
}

enum Exit {
    Stopped,
    /// Default device changed, or ours was lost while following the default.
    Reopen,
    Failed(String),
}

fn capture_thread(mut ctx: Ctx, init: mpsc::SyncSender<Result<(), String>>) {
    let _com = match ComGuard::mta() {
        Ok(g) => g,
        Err(e) => {
            let _ = init.send(Err(e));
            return;
        }
    };
    let en = match com::enumerator() {
        Ok(en) => en,
        Err(e) => {
            let _ = init.send(Err(e));
            return;
        }
    };
    let (mut session, fell_back) = match open(&en, ctx.want.as_deref()) {
        Ok(s) => s,
        Err(e) => {
            let _ = init.send(Err(e));
            return;
        }
    };
    // From here on `start` has returned Ok; problems are events.
    let _ = init.send(Ok(()));
    let mut follow_default = ctx.want.is_none() || fell_back;
    if fell_back {
        ctx.emit(MicEvent::UsingDefault {
            name: session.name.clone(),
        });
    }
    ctx.emit(session.opened());

    let mut pipe = Pipeline {
        chunker: Chunker::new(),
        meter: LevelMeter::default(),
        samples: Vec::with_capacity(4096),
        times: VecDeque::new(),
        pending: VecDeque::new(),
    };
    let capture_clock = CaptureClock::new();
    let clock = Instant::now();
    let mut watch = AudioWatch::default();
    watch.start(0.0);
    let mut last_default_check = Instant::now();

    loop {
        let exit = run(
            &mut ctx,
            &mut session,
            &mut pipe,
            &mut watch,
            &clock,
            &capture_clock,
            &en,
            follow_default,
            &mut last_default_check,
        );
        match exit {
            Exit::Stopped => break,
            Exit::Failed(msg) => {
                drop(session);
                finish(&mut ctx, &mut pipe);
                ctx.emit(MicEvent::Failed(msg));
                return;
            }
            Exit::Reopen => {
                // Keep what the old device gave us, then move on.
                let mut out = std::mem::take(&mut pipe.samples);
                let mut times = std::mem::take(&mut pipe.times);
                session.flush_converter(&mut out, &mut times);
                pipe.samples = out;
                pipe.times = times;
                pipe.feed(&mut ctx);
                let old = session.id.clone();
                drop(session);
                match reopen_default(&en, &ctx.stop) {
                    Some(Ok(s)) => {
                        session = s;
                        follow_default = true;
                        if session.id != old {
                            ctx.emit(MicEvent::Switched {
                                name: session.name.clone(),
                            });
                        }
                        ctx.emit(session.opened());
                    }
                    Some(Err(e)) => {
                        finish(&mut ctx, &mut pipe);
                        ctx.emit(MicEvent::Failed(e));
                        return;
                    }
                    None => {
                        // Stop arrived while waiting for a device.
                        finish(&mut ctx, &mut pipe);
                        return;
                    }
                }
            }
        }
    }
    // Stop: take what is still in the endpoint buffer (the last syllable).
    let mut out = std::mem::take(&mut pipe.samples);
    let mut times = std::mem::take(&mut pipe.times);
    let _ = session.drain(&mut out, &mut times, &capture_clock);
    session.flush_converter(&mut out, &mut times);
    pipe.samples = out;
    pipe.times = times;
    pipe.feed(&mut ctx);
    drop(session);
    finish(&mut ctx, &mut pipe);
}

fn finish(ctx: &mut Ctx, pipe: &mut Pipeline) {
    pipe.finish(ctx);
}

/// A disconnect makes Windows pick the next default within a moment; try for
/// about 2 s. None when stop was requested meanwhile.
fn reopen_default(en: &IMMDeviceEnumerator, stop: &Event) -> Option<Result<Session, String>> {
    let mut last = String::new();
    for _ in 0..8 {
        match com::default_device(en, eCapture)
            .map_err(|e| mic_err(&e))
            .and_then(|d| open_session(&d))
        {
            Ok(s) => return Some(Ok(s)),
            Err(e) => last = e,
        }
        let r = unsafe { WaitForMultipleObjects(&[stop.0], false, 250) };
        if r == WAIT_OBJECT_0 {
            return None;
        }
    }
    if last == describe_hresult(E_ACCESSDENIED, "microphone") {
        // Privacy was switched off mid-capture: that is the news, not a cable.
        return Some(Err(last));
    }
    Some(Err(format!("The microphone was disconnected. {last}")))
}

#[allow(clippy::too_many_arguments)]
fn run(
    ctx: &mut Ctx,
    s: &mut Session,
    pipe: &mut Pipeline,
    watch: &mut AudioWatch,
    clock: &Instant,
    capture_clock: &CaptureClock,
    en: &IMMDeviceEnumerator,
    follow_default: bool,
    last_default_check: &mut Instant,
) -> Exit {
    let lost = |e: windows::core::Error| {
        if follow_default {
            Exit::Reopen
        } else if com::hr(&e) == AUDCLNT_E_DEVICE_INVALIDATED {
            Exit::Failed(
                "The microphone was disconnected or disabled. Plug it back in or pick another one in Settings.".into(),
            )
        } else {
            Exit::Failed(mic_err(&e))
        }
    };
    loop {
        let handles = [s.event.0, ctx.stop.0];
        let r = unsafe { WaitForMultipleObjects(&handles, false, 100) };
        if r.0 == WAIT_OBJECT_0.0 + 1 {
            return Exit::Stopped;
        }
        if r == WAIT_OBJECT_0 || r == WAIT_TIMEOUT {
            match s.drain(&mut pipe.samples, &mut pipe.times, &capture_clock) {
                Ok(frames) => {
                    if frames > 0 && watch.pcm(clock.elapsed().as_secs_f64()) {
                        ctx.emit(MicEvent::Recovered);
                    }
                    if !pipe.samples.is_empty() {
                        pipe.feed(ctx);
                    }
                }
                Err(e) => return lost(e),
            }
        } else {
            return Exit::Failed("Waiting for the microphone failed.".into());
        }
        match watch.check(clock.elapsed().as_secs_f64()) {
            Verdict::Warn { stalled_for } => ctx.emit(MicEvent::Stalled { seconds: stalled_for }),
            Verdict::Stop { .. } => {
                return Exit::Failed("Microphone stopped: no sound from it for 12 seconds. Check that it is plugged in, or pick another microphone in Settings.".into());
            }
            Verdict::Healthy | Verdict::Stalled { .. } => {}
        }
        if follow_default && last_default_check.elapsed() >= DEFAULT_CHECK {
            *last_default_check = Instant::now();
            if let Some(id) = default_id(en) {
                if id != s.id {
                    return Exit::Reopen;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::CHUNK_BYTES;

    #[test]
    fn capture_times_use_wasapi_100ns_units_at_any_qpc_frequency() {
        let t0 = Instant::now();
        // 24 MHz QPC, not 10 MHz: raw ticks are 41.67 ns while WASAPI gives
        // 100 ns units. Base raw QPC 48,000,000 ticks = 2 s = 20,000,000
        // WASAPI units; 22,000,000 units is 200 ms later.
        let clock = CaptureClock::from_raw_qpc(t0, 48_000_000, 24_000_000).unwrap();
        let qinst = clock.instant_at_wasapi(22_000_000).unwrap();
        assert_eq!(qinst, t0 + Duration::from_millis(200));
        assert_eq!(clock.instant_at_wasapi(0), None);
        // Two 960-sample (40 ms) chunks from an 80 ms packet whose first
        // frame is at qinst: output samples sit at 24 kHz on the same clock.
        let fmt = Format {
            rate: 48_000,
            channels: 1,
            kind: super::super::convert::SampleKind::I16,
            block_align: 2,
        };
        let mut times = VecDeque::new();
        stamp_packet(&fmt, 0, 0, 1920, &mut times, &clock, 22_000_000);
        let mut pending = times.clone();
        let a = timed_chunk(&mut pending, vec![0u8; 1920]);
        let b = timed_chunk(&mut pending, vec![0u8; 1920]);
        assert!(a.reliable && b.reliable);
        assert_eq!(a.from, t0 + Duration::from_millis(200));
        assert_eq!(b.from, a.from + Duration::from_millis(40));
        assert_eq!(a.to, a.from + Duration::from_millis(40));
        assert_eq!(b.to, b.from + Duration::from_millis(40));
        // Missing/errored timestamps mark the chunk unreliable.
        let mut bad = VecDeque::from(vec![None; 960]);
        let c = timed_chunk(&mut bad, vec![0u8; 1920]);
        assert!(!c.reliable);
    }

    /// Real microphone: `HEFFY_AUDIO_E2E=1 cargo test -p heffy-app e2e`.
    #[test]
    fn e2e_three_seconds_from_default_mic() {
        if std::env::var("HEFFY_AUDIO_E2E").as_deref() != Ok("1") {
            return;
        }
        let sizes = Arc::new(Mutex::new(Vec::<usize>::new()));
        let levels = Arc::new(Mutex::new(0usize));
        let mut mic = WasapiMic::new();
        let s2 = sizes.clone();
        let l2 = levels.clone();
        mic.start(
            None,
            Box::new(move |c| s2.lock().unwrap().push(c.pcm.len())),
            Box::new(move |_| *l2.lock().unwrap() += 1),
        )
        .expect("default microphone opens");
        std::thread::sleep(Duration::from_secs(3));
        mic.stop().unwrap();
        let sizes = sizes.lock().unwrap();
        let full = sizes.iter().filter(|&&n| n == CHUNK_BYTES).count();
        assert!(full >= 70, "{full} full chunks in 3 s");
        // Only the very last chunk may be short.
        assert!(sizes[..sizes.len() - 1].iter().all(|&n| n == CHUNK_BYTES));
        assert!(*levels.lock().unwrap() >= 50);
    }

    /// A saved microphone that no longer exists falls back to the default.
    #[test]
    fn e2e_missing_device_uses_default() {
        if std::env::var("HEFFY_AUDIO_E2E").as_deref() != Ok("1") {
            return;
        }
        let events = Arc::new(Mutex::new(Vec::new()));
        let e2 = events.clone();
        let mut mic = WasapiMic::new();
        mic.set_events(Box::new(move |e| e2.lock().unwrap().push(e)));
        mic.start(
            Some("{0.0.1.00000000}.{00000000-0000-0000-0000-000000000000}"),
            Box::new(|_| {}),
            Box::new(|_| {}),
        )
        .expect("falls back to the default microphone");
        std::thread::sleep(Duration::from_millis(200));
        mic.stop().unwrap();
        let events = events.lock().unwrap();
        assert!(
            matches!(events.first(), Some(MicEvent::UsingDefault { .. })),
            "{events:?}"
        );
        assert!(events.iter().any(|e| matches!(e, MicEvent::Opened { .. })));
    }

    #[test]
    fn e2e_own_conversion_path() {
        if std::env::var("HEFFY_AUDIO_E2E").as_deref() != Ok("1") {
            return;
        }
        // Same as above through our converter (mix format, channel rule,
        // resampler). Env is process-wide; run with --test-threads=1 if
        // other audio tests run alongside.
        unsafe { std::env::set_var("HEFFY_AUDIO_NO_AUTOCONVERT", "1") };
        let count = Arc::new(Mutex::new(0usize));
        let c2 = count.clone();
        let mut mic = WasapiMic::new();
        let r = mic.start(
            None,
            Box::new(move |c| {
                if c.pcm.len() == CHUNK_BYTES {
                    *c2.lock().unwrap() += 1
                }
            }),
            Box::new(|_| {}),
        );
        unsafe { std::env::remove_var("HEFFY_AUDIO_NO_AUTOCONVERT") };
        r.expect("default microphone opens");
        std::thread::sleep(Duration::from_secs(3));
        mic.stop().unwrap();
        let n = *count.lock().unwrap();
        assert!(n >= 70, "{n} full chunks in 3 s");
    }
}
