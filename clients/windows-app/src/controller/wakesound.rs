//! Was this computer playing sound while the name and the request after it
//! were heard? (S17) The answer goes to the brain as `wake.sound`: silent
//! starts the request hands-free, playing or unknown makes the brain ask
//! "Heard: ..." first.
//!
//! The readings are the loudest output peak every 25 ms (`audio::meter`).
//! Readings taken while the stream was muted for Heffy's own voice do not
//! count: the detector heard nothing then. A hole in the readings (the
//! meter not running yet, a device that could not be read) is "cannot
//! tell", never "silent".

use std::time::{Duration, Instant};

use heffy_client_core::protocol::Sound;

use crate::audio::own_spans::OwnSpans;

/// A peak at or above this (about -48 dBFS) is sound playing.
pub const PLAYING_PEAK: f32 = 0.004;
/// The name was said before `wake.detected` arrived: look back this far.
pub const LOOKBACK: Duration = Duration::from_millis(2500);
/// Readings further apart than this leave a hole.
pub const MAX_GAP: Duration = Duration::from_millis(300);
/// B2: a spoken answer to a question looks at the real output level over
/// this recent window (the meter itself, not that the stream is open).
pub const NOW_WINDOW: Duration = Duration::from_millis(500);

/// The output meter as the controller uses it.
pub trait SoundMeter {
    /// The wake stream opened: start reading. Err: it cannot ("unknown").
    fn start(&mut self) -> Result<(), String>;
    fn stop(&mut self);
    /// (when, loudest peak) since `since`; None when it is not reading.
    fn readings(&self, since: Instant) -> Option<Vec<(Instant, f32)>>;
}

/// Spans the stream was muted for Heffy's own voice (end None: still muted).
pub type Muted = [(Instant, Option<Instant>)];

/// The verdict over `[from, to]`. `muted` spans are when the microphone was
/// muted for Heffy's own voice; `own` is the timeline of sounds Heffy plays
/// itself (`audio::own_spans`). A reading inside an own span is not other
/// sound on this computer — but it is never silence either: the output
/// meter mixes every output device, so a peak there can be outside music
/// the chime happens to overlap. A masked peak keeps the verdict from
/// saying `Playing`, and it also withholds `Silent` (nothing can be
/// certified while the meter could have been hearing outside sound).
pub fn verdict(
    readings: Option<&[(Instant, f32)]>,
    from: Instant,
    to: Instant,
    muted: &Muted,
    own: &OwnSpans,
) -> Sound {
    let Some(all) = readings else { return Sound::Unknown };
    let unmuted = |t: Instant| !muted.iter().any(|(a, b)| t >= *a && b.is_none_or(|b| t <= b));
    let inside: Vec<(Instant, f32)> = all.iter().copied().filter(|(t, _)| *t >= from && *t <= to).collect();
    let mut own_peak = false;
    for (t, p) in &inside {
        if own.is_heffy_own_span(*t, *t) {
            own_peak |= (PLAYING_PEAK..=1.0).contains(p);
        } else if unmuted(*t) && (PLAYING_PEAK..=1.0).contains(p) {
            return Sound::Playing;
        }
    }
    // Windows reports peaks in [0, 1]. A failed sample or a change of
    // endpoints is explicit, even if the next poll succeeds within MAX_GAP.
    if inside.iter().any(|(_, p)| !(0.0..=1.0).contains(p)) {
        return Sound::Unknown;
    }
    let (Some(first), Some(last)) = (inside.first(), inside.last()) else {
        return Sound::Unknown;
    };
    let covered = first.0.saturating_duration_since(from) <= MAX_GAP
        && to.saturating_duration_since(last.0) <= MAX_GAP
        && inside
            .windows(2)
            .all(|w| w[1].0.saturating_duration_since(w[0].0) <= MAX_GAP);
    if covered && !own_peak {
        Sound::Silent
    } else {
        Sound::Unknown
    }
}

/// The latest actual meter reading inside `[from, to]`. This is the real
/// limit of what a verdict can certify: `now` may be up to `MAX_GAP` after
/// the last poll, and the brain must not treat the unreported gap as
/// measured silence.
pub fn measure_end(readings: Option<&[(Instant, f32)]>, from: Instant, to: Instant) -> Option<Instant> {
    readings?
        .iter()
        .filter(|(t, _)| *t >= from && *t <= to)
        .map(|(t, _)| *t)
        .max()
}

/// What the panel says about the sound with the heard request.
pub fn said(s: Sound) -> &'static str {
    match s {
        Sound::Silent => "nothing was playing on this computer",
        Sound::Playing => "this computer was playing sound",
        Sound::Unknown => "Heffy could not tell whether this computer was playing sound",
    }
}

/// The real meter (Windows): a thread while the wake stream is open.
#[cfg(windows)]
#[derive(Default)]
pub struct OutputMeterPort {
    meter: Option<crate::audio::OutputMeter>,
}

#[cfg(windows)]
impl SoundMeter for OutputMeterPort {
    fn start(&mut self) -> Result<(), String> {
        if self.meter.is_none() {
            self.meter = Some(crate::audio::OutputMeter::start()?);
        }
        Ok(())
    }
    fn stop(&mut self) {
        self.meter = None;
    }
    fn readings(&self, since: Instant) -> Option<Vec<(Instant, f32)>> {
        self.meter.as_ref().map(|m| m.since(since))
    }
}

/// No meter: every request is "cannot tell" (asked first).
pub struct NoMeter;
impl SoundMeter for NoMeter {
    fn start(&mut self) -> Result<(), String> {
        Err("no output meter".into())
    }
    fn stop(&mut self) {}
    fn readings(&self, _: Instant) -> Option<Vec<(Instant, f32)>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steady(from: Instant, secs: f64, peak: f32) -> Vec<(Instant, f32)> {
        (0..=(secs * 40.0) as u64)
            .map(|i| (from + Duration::from_millis(25 * i), peak))
            .collect()
    }

    /// An empty own-audio timeline: no sound Heffy plays in the test's window.
    fn no_own() -> OwnSpans {
        OwnSpans::new()
    }

    /// The chime as playback records it: `len` of samples from `start`.
    fn chime(len: Duration, start: Instant) -> OwnSpans {
        let r = OwnSpans::new();
        r.register(start, len);
        r
    }

    #[test]
    fn quiet_throughout_is_silent_and_any_sound_is_playing() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        let own = no_own();
        let mut r = steady(t0, 4.0, 0.0);
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Silent);
        r[60].1 = 0.2; // a video, 1.5 s in
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Playing);
        // Below the threshold: dither, a fan in the DAC.
        r[60].1 = 0.001;
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Silent);
        r[60].1 = f32::NAN;
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Unknown);
    }

    #[test]
    fn even_one_failed_poll_means_the_meter_cannot_certify_silence() {
        let t = Instant::now();
        let mut r = steady(t, 1.0, 0.0);
        let own = no_own();
        for bad in [f32::NAN, -0.1, 1.1] {
            r[20].1 = bad;
            assert_eq!(
                verdict(Some(&r), t, t + Duration::from_secs(1), &[], &own),
                Sound::Unknown
            );
        }
        r[10].1 = 0.2;
        assert_eq!(
            verdict(Some(&r), t, t + Duration::from_secs(1), &[], &own),
            Sound::Playing
        );
    }

    #[test]
    fn coverage_ends_at_the_last_actual_reading() {
        let t0 = Instant::now();
        let readings = steady(t0, 1.0, 0.0);
        let now = t0 + Duration::from_millis(1250);
        let own = no_own();
        assert_eq!(verdict(Some(&readings), t0, now, &[], &own), Sound::Silent);
        assert_eq!(
            measure_end(Some(&readings), t0, now),
            Some(t0 + Duration::from_millis(1000))
        );
        assert_eq!(measure_end(Some(&[]), t0, now), None);
    }

    #[test]
    fn heffys_own_voice_while_muted_does_not_count() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        let mut r = steady(t0, 4.0, 0.0);
        for x in &mut r[40..80] {
            x.1 = 0.5; // Heffy speaking, 1 s to 2 s
        }
        let muted = [(t0 + Duration::from_millis(990), Some(t0 + Duration::from_millis(2010)))];
        let own = no_own();
        assert_eq!(verdict(Some(&r), t0, to, &muted, &own), Sound::Silent);
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Playing);
        let still = [(t0 + Duration::from_millis(990), None)];
        assert_eq!(verdict(Some(&r), t0, to, &still, &own), Sound::Silent);
    }

    #[test]
    fn the_threshold_looks_at_the_real_peak_not_at_an_open_stream() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(1);
        // A quiet browser stream, Heffy's own monitor, a notification: below
        // the peak threshold is silent; one real sample at the threshold is playing.
        let own = no_own();
        let mut r = steady(t0, 1.0, 0.0);
        r[20].1 = PLAYING_PEAK * 0.9;
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Silent);
        r[20].1 = PLAYING_PEAK;
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Playing);
        // A current window works the same as the wake lookback.
        let mut now = steady(t0, 1.0, 0.0);
        let to = t0 + Duration::from_millis(1000);
        let from = to - NOW_WINDOW;
        assert_eq!(verdict(Some(&now), from, to, &[], &own), Sound::Silent);
        now[39].1 = 0.02;
        assert_eq!(verdict(Some(&now), from, to, &[], &own), Sound::Playing);
    }

    #[test]
    fn a_hole_or_no_meter_is_unknown_never_silent() {
        let t0 = Instant::now();
        let own = no_own();
        let to = t0 + Duration::from_secs(4);
        assert_eq!(verdict(None, t0, to, &[], &own), Sound::Unknown);
        assert_eq!(verdict(Some(&[]), t0, to, &[], &own), Sound::Unknown);
        // The meter started 1 s late (the name came right after the stream opened).
        let late = steady(t0 + Duration::from_secs(1), 3.0, 0.0);
        assert_eq!(verdict(Some(&late), t0, to, &[], &own), Sound::Unknown);
        // A device could not be read for half a second.
        let mut gap = steady(t0, 4.0, 0.0);
        gap.drain(40..60);
        assert_eq!(verdict(Some(&gap), t0, to, &[], &own), Sound::Unknown);
        // Readings stopped before the request ended.
        let short = steady(t0, 3.0, 0.0);
        assert_eq!(verdict(Some(&short), t0, to, &[], &own), Sound::Unknown);
        // A hole, but sound where it read: playing.
        gap[10].1 = 0.3;
        assert_eq!(verdict(Some(&gap), t0, to, &[], &own), Sound::Playing);
    }

    // ----- issue #12: one timeline of Heffy's own sounds --------------------

    /// wake → chime → request: the chime the meter hears is Heffy's own, so
    /// it is not other sound — and it is never a silence certificate either,
    /// because the meter mixes every output device: a peak inside the
    /// chime's span can be outside music. The same readings without the
    /// timeline are playing.
    #[test]
    fn the_chime_heard_on_the_meter_is_not_other_sound_and_never_a_silence_certificate() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        // The chime sounds from 0.5 s in, 210 ms of samples (the real chime).
        let chime = chime(Duration::from_millis(210), t0 + Duration::from_millis(500));
        let mut r = steady(t0, 4.0, 0.0);
        for x in &mut r[20..35] {
            x.1 = 0.3; // the chime on the meter: 0.5 s to 0.85 s
        }
        assert_eq!(verdict(Some(&r), t0, to, &[], &chime), Sound::Unknown);
        assert_ne!(verdict(Some(&r), t0, to, &[], &chime), Sound::Playing);
        // Without the timeline the same meter says playing.
        assert_eq!(verdict(Some(&r), t0, to, &[], &no_own()), Sound::Playing);
    }

    /// Finding 1 regression: a peak from outside sound that happens to
    /// overlap one of Heffy's own spans can never be certified as silence —
    /// the verdict says unknown, never silent, and never playing (the own
    /// span cannot be pinned on the meter alone).
    #[test]
    fn an_external_peak_overlapping_an_own_span_is_never_certified_silent() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        // The chime's span, 0.5 s to 0.86 s with the tail.
        let own = chime(Duration::from_millis(210), t0 + Duration::from_millis(500));
        let mut r = steady(t0, 4.0, 0.0);
        for x in &mut r[22..34] {
            x.1 = 0.4; // the only loud readings sit inside the own span
        }
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Unknown, "never silent");
        // With nothing of Heffy's own on the timeline the peak is playing.
        assert_eq!(verdict(Some(&r), t0, to, &[], &no_own()), Sound::Playing);
        // The moment the outside peak outlasts the span, it is playing.
        for x in &mut r[34..36] {
            x.1 = 0.4; // past the span's end
        }
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Playing);
    }

    /// Real music during the request is playing, own sound or not: only the
    /// readings inside an own span are excluded.
    #[test]
    fn real_music_during_the_request_is_still_playing() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        let chime = chime(Duration::from_millis(210), t0 + Duration::from_millis(500));
        let mut r = steady(t0, 4.0, 0.0);
        for x in &mut r[20..35] {
            x.1 = 0.3; // the chime, 0.5 s to 0.85 s
        }
        for x in &mut r[100..160] {
            x.1 = 0.4; // music, 2.5 s to 4 s
        }
        assert_eq!(verdict(Some(&r), t0, to, &[], &chime), Sound::Playing);
    }

    /// Two own sounds that overlap: their peaks are not other sound, and
    /// they are not silence either (a peak under them can be outside
    /// music); music after both spans is playing.
    #[test]
    fn two_overlapping_own_sounds_exclude_the_whole_covered_time() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        let own = OwnSpans::new();
        own.register(t0 + Duration::from_millis(500), Duration::from_millis(300)); // to +950 ms
        own.register(t0 + Duration::from_millis(800), Duration::from_millis(300)); // to +1250 ms
        let mut r = steady(t0, 4.0, 0.0);
        for x in &mut r[20..50] {
            x.1 = 0.3; // loud from 0.5 s to 1.25 s, all inside the spans
        }
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Unknown);
        r[60].1 = 0.3; // music after both spans
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Playing);
    }

    /// Two own sounds right after one another: a peak at their seam is
    /// inside both spans, counts neither as other sound nor as silence, and
    /// a peak in a real gap between two spans is other sound.
    #[test]
    fn adjacent_own_sounds_leave_no_seam_between_them() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        let own = OwnSpans::new();
        own.register(t0 + Duration::from_millis(500), Duration::from_millis(210)); // ends +860 ms
        own.register(t0 + Duration::from_millis(860), Duration::from_millis(300)); // to +1310 ms
        let mut r = steady(t0, 4.0, 0.0);
        // Loud only at the seam, 0.85 s to 0.87 s: inside both spans.
        for x in &mut r[34..36] {
            x.1 = 0.3;
        }
        assert_eq!(verdict(Some(&r), t0, to, &[], &own), Sound::Unknown);
        // A gap between the spans makes the same peak other sound.
        let gapped = OwnSpans::new();
        gapped.register(t0 + Duration::from_millis(500), Duration::from_millis(210)); // ends +860 ms
        gapped.register(t0 + Duration::from_millis(900), Duration::from_millis(300));
        assert_eq!(
            verdict(Some(&r), t0, to, &[], &gapped),
            Sound::Playing,
            "a gap is other sound"
        );
    }

    /// Music that starts inside the chime's device tail still counts as
    /// playing once it outlasts the tail.
    #[test]
    fn music_starting_inside_the_device_tail_counts_once_it_outlasts_the_tail() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        // The chime's span ends at 0.5 s + 210 ms + 150 ms = 0.86 s.
        let chime = chime(Duration::from_millis(210), t0 + Duration::from_millis(500));
        let mut r = steady(t0, 4.0, 0.0);
        for x in &mut r[20..160] {
            x.1 = 0.4; // music starts inside the tail, 0.825 s on, and keeps going
        }
        assert_eq!(verdict(Some(&r), t0, to, &[], &chime), Sound::Playing);
        // The readings inside the tail alone count neither as other sound
        // nor as silence: they are masked, so the verdict stays unknown.
        let mut only_tail = steady(t0, 4.0, 0.0);
        for x in &mut only_tail[32..34] {
            x.1 = 0.4; // 0.8 s to 0.85 s: inside the tail
        }
        assert_eq!(
            verdict(Some(&only_tail), t0, to, &[], &chime),
            Sound::Unknown,
            "never silent"
        );
    }

    /// A reading inside an own span still certifies coverage: the meter did
    /// read there, so the time is not a hole.
    #[test]
    fn a_reading_inside_an_own_span_is_still_covered_not_a_hole() {
        let t0 = Instant::now();
        let to = t0 + Duration::from_secs(4);
        let chime = chime(Duration::from_millis(210), t0 + Duration::from_millis(500));
        let r = steady(t0, 4.0, 0.0);
        // Whole window read (quietly outside the chime): silent, not unknown.
        assert_eq!(verdict(Some(&r), t0, to, &[], &chime), Sound::Silent);
    }
}
