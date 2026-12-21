//! Binary media frames: `[1 byte kind][8 bytes float64 ts][4 bytes uint32 seq][payload]`,
//! header big endian (struct `>BdI`, 13 bytes).
//!
//! For audio (kind 2) `ts` is the client-clock capture time of the first
//! PCM sample in the payload; the chunk's duration follows from its length
//! at 24 kHz, so its last sample is bounded on the same clock.

use std::time::{Duration, Instant};

pub const HEADER_BYTES: usize = 13;
/// Captured audio always arrives at this rate and is PCM16 mono.
pub const AUDIO_RATE: u32 = 24_000;

/// One PCM16 chunk and the wall-clock bounds of its captured samples. `from`
/// is the capture time of the first sample; `to` is the end of the last
/// sample (exclusive boundary). Both must be on the same `Instant` clock as
/// media timestamps and the output meter. `reliable` is false when the
/// capture device gave a missing, invalid or errored timestamp; such audio
/// must not be able to approve a voice confirmation.
#[derive(Debug, Clone)]
pub struct CapturedAudio {
    pub pcm: Vec<u8>,
    pub from: Instant,
    pub to: Instant,
    pub reliable: bool,
}

impl CapturedAudio {
    pub fn new(pcm: Vec<u8>, from: Instant, to: Instant) -> Self {
        Self {
            pcm,
            from,
            to,
            reliable: true,
        }
    }
    pub fn with_reliability(pcm: Vec<u8>, from: Instant, to: Instant, reliable: bool) -> Self {
        Self {
            pcm,
            from,
            to,
            reliable,
        }
    }
    pub fn from_pcm_now(pcm: Vec<u8>) -> Self {
        let to = Instant::now();
        let dur = Duration::from_secs_f64((pcm.len() / 2) as f64 / AUDIO_RATE as f64);
        let from = to.checked_sub(dur).unwrap_or(to);
        Self::new(pcm, from, to)
    }
}

impl From<Vec<u8>> for CapturedAudio {
    fn from(pcm: Vec<u8>) -> Self {
        Self::from_pcm_now(pcm)
    }
}

/// Equality for tests compares what was captured; timestamps are checked
/// explicitly where they matter.
impl PartialEq for CapturedAudio {
    fn eq(&self, other: &Self) -> bool {
        self.pcm == other.pcm
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MediaKind {
    /// Client -> brain JPEG screen frame.
    ScreenFrame = 1,
    /// Client -> brain PCM16 24 kHz mono audio.
    AudioIn = 2,
    /// Brain -> client PCM16 24 kHz mono agent voice.
    VoiceOut = 3,
    /// Client -> brain PCM16 24 kHz mono follow-up answer audio (origin
    /// follow_up, bound to one question and recording; never push to talk).
    FollowUpAudio = 4,
}

impl MediaKind {
    pub fn from_byte(b: u8) -> Option<MediaKind> {
        match b {
            1 => Some(MediaKind::ScreenFrame),
            2 => Some(MediaKind::AudioIn),
            3 => Some(MediaKind::VoiceOut),
            4 => Some(MediaKind::FollowUpAudio),
            _ => None,
        }
    }
}

pub fn encode(kind: MediaKind, ts: f64, seq: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_BYTES + payload.len());
    out.push(kind as u8);
    out.extend_from_slice(&ts.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn decode(frame: &[u8]) -> Result<(MediaKind, f64, u32, &[u8]), String> {
    if frame.len() < HEADER_BYTES {
        return Err("short media frame".into());
    }
    let kind = MediaKind::from_byte(frame[0]).ok_or("unknown media kind")?;
    let ts = f64::from_be_bytes(frame[1..9].try_into().unwrap());
    let seq = u32::from_be_bytes(frame[9..13].try_into().unwrap());
    if !ts.is_finite() || ts < 0.0 {
        return Err("invalid media timestamp".into());
    }
    Ok((kind, ts, seq, &frame[HEADER_BYTES..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_matches_python_struct_layout() {
        let f = encode(MediaKind::ScreenFrame, 0.5, 17, b"jpeg");
        // struct.pack(">BdI", 1, 0.5, 17) in Python
        assert_eq!(&f[..13], &[1, 0x3f, 0xe0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 17]);
        let (k, ts, seq, p) = decode(&f).unwrap();
        assert_eq!((k, ts, seq, p), (MediaKind::ScreenFrame, 0.5, 17, &b"jpeg"[..]));
        assert!(decode(&f[..5]).is_err());
        assert!(decode(&encode(MediaKind::VoiceOut, f64::NAN, 1, b"")).is_err());
    }
}
