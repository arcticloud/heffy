//! Companions: the character the overlay draws next to the pointer, loaded
//! from asset files instead of drawn in code.
//!
//! An asset (`clients/windows-app/companions/<id>.json`, written by
//! `companions/tools/svg2companion.py` from an artist's SVGs, format in
//! `companions/README.md`) holds, for every state the overlay shows, two
//! vector drawings (`full` for 64 px and up, `small` for cursor sizes) made of
//! layers of flat shapes, and the motion of the figure and of each layer.
//! build.rs embeds every asset in the folder, so adding a companion is adding
//! a file; nothing is read from disk at run time, and nothing a web page or
//! the model sends can load a drawing.
//!
//! Pure and unit tested: parsing, validation, the motion maths. The overlay
//! (`overlay/render.rs`) and the pages (`ui/page.rs`, `ui/app.js`) draw it;
//! a page gets the list in its HTML and each drawing over the bridge when
//! it asks for a built-in id ([`art_message`]).
#![allow(dead_code)]

mod geom_impl {
    include!("geom.rs");
}
#[cfg(test)]
use geom_impl::flatten;
pub use geom_impl::{Seg, bounds_of, parse_colour, parse_d};

pub mod raster {
    use super::geom_impl::*;
    include!("raster.rs");
}

use crate::contracts::BuddyState;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The companion a new install starts with.
pub const DEFAULT_ID: &str = "paper-plane";
/// The asset format this build reads.
pub const FORMAT: u32 = 1;

/// Every state a companion draws (asset keys), in the order the picker shows them.
pub const STATES: [&str; 8] = [
    "idle",
    "listening",
    "thinking",
    "acting",
    "asking",
    "done",
    "stopped",
    "error",
];
/// Drawn instead of `idle` while the wake word is on, when the asset has it.
pub const IDLE_WAKE: &str = "idle_wake";

// Built-in assets and the mark, embedded by build.rs.
include!(concat!(env!("OUT_DIR"), "/companions.rs"));

/// The asset key for an overlay state.
pub fn state_key(s: BuddyState, wake_on: bool) -> &'static str {
    match s {
        BuddyState::Idle if wake_on => IDLE_WAKE,
        BuddyState::Idle => "idle",
        BuddyState::Listening => "listening",
        BuddyState::Thinking => "thinking",
        BuddyState::Working => "acting",
        BuddyState::Waiting => "asking",
        BuddyState::Paused => "stopped",
        BuddyState::Error => "error",
        BuddyState::Done => "done",
    }
}

// ---------------------------------------------------------------- the file

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetFile {
    format: u32,
    id: String,
    name: String,
    #[serde(default)]
    blurb: String,
    #[serde(rename = "box")]
    box_: [f64; 2],
    hotspot: [f64; 2],
    center: [f64; 2],
    length: f64,
    size: f64,
    small_below: f64,
    heading: f64,
    max_tilt: f64,
    trail: String,
    states: BTreeMap<String, StateFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateFile {
    full: Vec<LayerFile>,
    small: Vec<LayerFile>,
    #[serde(default)]
    motion: Vec<TrackFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerFile {
    id: String,
    pivot: [f64; 2],
    #[serde(default)]
    keyline: bool,
    #[serde(default)]
    motion: Vec<TrackFile>,
    shapes: Vec<ShapeFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShapeFile {
    d: String,
    fill: Option<String>,
    stroke: Option<String>,
    width: Option<f64>,
    cap: Option<String>,
    join: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackFile {
    ch: String,
    wave: Option<[f64; 3]>,
    keys: Option<Vec<[f64; 2]>>,
    mic: Option<[f64; 2]>,
    #[serde(default, rename = "loop")]
    looped: bool,
    ease: Option<String>,
    every: Option<[f64; 2]>,
    delay: Option<f64>,
}

// ---------------------------------------------------------------- loaded

/// Straight RGBA, 0..1.
pub type Colour = [f32; 4];

fn colour(s: &str) -> Result<Colour, String> {
    let c = parse_colour(s)?;
    Ok([
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        c[3] as f32 / 255.0,
    ])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub segs: Vec<Seg>,
    pub fill: Option<Colour>,
    /// Colour, width (asset units), cap, join.
    pub stroke: Option<(Colour, f64, Cap, Join)>,
    /// The `d` it was read from (the pages draw it as SVG).
    pub d: String,
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub id: String,
    pub pivot: (f64, f64),
    /// Drawn only where the surroundings may be dark (a light rim).
    pub keyline: bool,
    pub motion: Vec<Track>,
    pub shapes: Vec<Shape>,
}

#[derive(Clone, Debug)]
pub struct Art {
    pub full: Vec<Layer>,
    pub small: Vec<Layer>,
    pub motion: Vec<Track>,
    /// Bounds of each drawing with its props (asset units).
    pub full_bounds: (f64, f64, f64, f64),
    pub small_bounds: (f64, f64, f64, f64),
}

impl Art {
    pub fn layers(&self, small: bool) -> &[Layer] {
        if small { &self.small } else { &self.full }
    }
    pub fn bounds(&self, small: bool) -> (f64, f64, f64, f64) {
        if small { self.small_bounds } else { self.full_bounds }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    X,
    Y,
    /// Along the direction the companion points (`heading`).
    Fwd,
    Rot,
    Scale,
    Sx,
    Sy,
    Opacity,
}

impl Channel {
    fn of(s: &str) -> Option<Channel> {
        Some(match s {
            "x" => Channel::X,
            "y" => Channel::Y,
            "fwd" => Channel::Fwd,
            "rot" => Channel::Rot,
            "scale" => Channel::Scale,
            "sx" => Channel::Sx,
            "sy" => Channel::Sy,
            "opacity" => Channel::Opacity,
            _ => return None,
        })
    }
    /// Scale and opacity multiply (a track gives a factor); the rest add.
    fn factor(self) -> bool {
        matches!(self, Channel::Scale | Channel::Sx | Channel::Sy | Channel::Opacity)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Smooth,
    Linear,
    Out,
    In,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Amplitude, period (s), phase (0..1).
    Wave(f64, f64, f64),
    /// Times (s from the state's start) and values.
    Keys(Vec<(f64, f64)>),
    /// Base + gain x the microphone level (0..1).
    Mic(f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub ch: Channel,
    pub src: Source,
    pub looped: bool,
    pub ease: Ease,
    /// Replay the keys at random intervals of this many seconds (a blink).
    pub every: Option<(f64, f64)>,
    pub delay: f64,
}

#[derive(Clone, Debug)]
pub struct Companion {
    pub id: String,
    pub name: String,
    pub blurb: String,
    pub box_size: (f64, f64),
    /// The point that points: it sits on the spot the companion acts on.
    pub hotspot: (f64, f64),
    /// The body's centre (the pill and bubble sit around it).
    pub center: (f64, f64),
    /// Body length, asset units; drawn `size` points long.
    pub length: f64,
    pub size: f64,
    /// Below this many device pixels of body length the `small` drawings are used.
    pub small_below: f64,
    /// Where the hotspot points at rest, degrees (screen: 0 right, -90 up).
    pub heading: f64,
    pub max_tilt: f64,
    pub trail: Colour,
    pub art: BTreeMap<String, Art>,
    /// The file it came from (the pages get it in two parts: the list
    /// without drawings in the HTML, the drawings over the bridge).
    pub json: &'static str,
}

/// Limits a built-in asset is held to (a test checks every one).
pub const MAX_SHAPES: usize = 400;
pub const MAX_TRACKS: usize = 16;

fn track(t: TrackFile, at: &str) -> Result<Track, String> {
    let ch = Channel::of(&t.ch).ok_or_else(|| format!("{at}: channel {:?}", t.ch))?;
    let src = match (t.wave, t.keys, t.mic) {
        (Some([a, p, ph]), None, None) => {
            if !(p > 0.05 && p <= 60.0) || !a.is_finite() || !ph.is_finite() {
                return Err(format!("{at}: wave period 0.05 to 60 s"));
            }
            Source::Wave(a, p, ph)
        }
        (None, Some(k), None) => {
            if k.len() < 2 || k.len() > 32 || k[0][0] != 0.0 || k.windows(2).any(|w| w[1][0] <= w[0][0]) {
                return Err(format!("{at}: keys start at 0 s and rise"));
            }
            if k.iter().any(|p| !p[0].is_finite() || !p[1].is_finite() || p[0] > 60.0) {
                return Err(format!("{at}: keys within 60 s"));
            }
            Source::Keys(k.into_iter().map(|p| (p[0], p[1])).collect())
        }
        (None, None, Some([b, g])) if b.is_finite() && g.is_finite() => Source::Mic(b, g),
        _ => return Err(format!("{at}: a track has one of wave, keys or mic")),
    };
    let ease = match t.ease.as_deref().unwrap_or("smooth") {
        "smooth" => Ease::Smooth,
        "linear" => Ease::Linear,
        "out" => Ease::Out,
        "in" => Ease::In,
        e => return Err(format!("{at}: ease {e:?}")),
    };
    let every = match t.every {
        Some([a, b]) if a > 0.2 && b >= a && b <= 600.0 => Some((a, b)),
        Some(_) => return Err(format!("{at}: every is [shortest s, longest s]")),
        None => None,
    };
    let delay = t.delay.unwrap_or(0.0);
    if !(0.0..60.0).contains(&delay) {
        return Err(format!("{at}: delay 0 to 60 s"));
    }
    Ok(Track {
        ch,
        src,
        looped: t.looped,
        ease,
        every,
        delay,
    })
}

fn tracks(v: Vec<TrackFile>, at: &str) -> Result<Vec<Track>, String> {
    if v.len() > MAX_TRACKS {
        return Err(format!("{at}: more than {MAX_TRACKS} tracks"));
    }
    v.into_iter().map(|t| track(t, at)).collect()
}

fn layers(v: Vec<LayerFile>, at: &str) -> Result<Vec<Layer>, String> {
    let mut out = Vec::new();
    for l in v {
        let lat = format!("{at}.{}", l.id);
        let mut shapes = Vec::new();
        for s in l.shapes {
            let segs = parse_d(&s.d).map_err(|e| format!("{lat}: {e}"))?;
            let fill = s
                .fill
                .as_deref()
                .map(colour)
                .transpose()
                .map_err(|e| format!("{lat}: {e}"))?;
            let stroke = match s.stroke.as_deref() {
                Some(c) => {
                    let w = s.width.unwrap_or(1.0);
                    if !(w > 0.0 && w < 200.0) {
                        return Err(format!("{lat}: stroke width"));
                    }
                    let cap = match s.cap.as_deref().unwrap_or("butt") {
                        "butt" => Cap::Butt,
                        "round" => Cap::Round,
                        "square" => Cap::Square,
                        x => return Err(format!("{lat}: cap {x:?}")),
                    };
                    let join = match s.join.as_deref().unwrap_or("miter") {
                        "miter" => Join::Miter,
                        "round" => Join::Round,
                        "bevel" => Join::Bevel,
                        x => return Err(format!("{lat}: join {x:?}")),
                    };
                    Some((colour(c).map_err(|e| format!("{lat}: {e}"))?, w, cap, join))
                }
                None => None,
            };
            shapes.push(Shape {
                segs,
                fill,
                stroke,
                d: s.d,
            });
        }
        out.push(Layer {
            id: l.id,
            pivot: (l.pivot[0], l.pivot[1]),
            keyline: l.keyline,
            motion: tracks(l.motion, &lat)?,
            shapes,
        });
    }
    if out.iter().map(|l| l.shapes.len()).sum::<usize>() > MAX_SHAPES {
        return Err(format!("{at}: more than {MAX_SHAPES} shapes"));
    }
    if !out.iter().any(|l| l.id == "body") {
        return Err(format!("{at}: no body layer"));
    }
    Ok(out)
}

fn layer_bounds(ls: &[Layer]) -> (f64, f64, f64, f64) {
    bounds_of(ls.iter().flat_map(|l| {
        l.shapes
            .iter()
            .map(|s| (s.segs.as_slice(), s.stroke.map_or(0.0, |(_, w, _, _)| w / 2.0)))
    }))
    .unwrap_or((0.0, 0.0, 1.0, 1.0))
}

impl Companion {
    /// Reads and checks one asset.
    pub fn parse(json: &'static str) -> Result<Companion, String> {
        let f: AssetFile = serde_json::from_str(json).map_err(|e| format!("asset: {e}"))?;
        if f.format != FORMAT {
            return Err(format!("{}: format {} (this build reads {FORMAT})", f.id, f.format));
        }
        if f.id.is_empty()
            || f.id.len() > 32
            || !f
                .id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err(format!("id {:?}", f.id));
        }
        if f.name.trim().is_empty() || f.name.chars().count() > 40 || f.blurb.chars().count() > 200 {
            return Err(format!("{}: name or blurb", f.id));
        }
        let finite = [
            f.box_[0],
            f.box_[1],
            f.hotspot[0],
            f.hotspot[1],
            f.center[0],
            f.center[1],
            f.length,
            f.size,
            f.small_below,
            f.heading,
            f.max_tilt,
        ];
        if finite.iter().any(|v| !v.is_finite())
            || f.length <= 0.0
            || !(12.0..=96.0).contains(&f.size)
            || !(0.0..=180.0).contains(&f.max_tilt)
        {
            return Err(format!("{}: geometry", f.id));
        }
        let mut art = BTreeMap::new();
        for (key, st) in f.states {
            if !STATES.contains(&key.as_str()) && key != IDLE_WAKE {
                return Err(format!("{}: unknown state {key}", f.id));
            }
            let at = format!("{}.{key}", f.id);
            let full = layers(st.full, &format!("{at}.full"))?;
            let small = layers(st.small, &format!("{at}.small"))?;
            art.insert(
                key,
                Art {
                    full_bounds: layer_bounds(&full),
                    small_bounds: layer_bounds(&small),
                    full,
                    small,
                    motion: tracks(st.motion, &at)?,
                },
            );
        }
        for s in STATES {
            if !art.contains_key(s) {
                return Err(format!("{}: no drawing for {s}", f.id));
            }
        }
        Ok(Companion {
            id: f.id,
            name: f.name,
            blurb: f.blurb,
            box_size: (f.box_[0], f.box_[1]),
            hotspot: (f.hotspot[0], f.hotspot[1]),
            center: (f.center[0], f.center[1]),
            length: f.length,
            size: f.size,
            small_below: f.small_below,
            heading: f.heading,
            max_tilt: f.max_tilt,
            trail: colour(&f.trail)?,
            art,
            json,
        })
    }

    /// The drawing for `key`, or idle's when the asset has none (`idle_wake`).
    pub fn art(&self, key: &str) -> &Art {
        self.art
            .get(key)
            .or_else(|| self.art.get("idle"))
            .expect("idle is checked at load")
    }

    /// Points per asset unit.
    pub fn pt_per_unit(&self) -> f64 {
        self.size / self.length
    }

    /// Whether `px_per_pt` draws the small (cursor-size) drawing.
    pub fn small_at(&self, px_per_pt: f64) -> bool {
        self.size * px_per_pt < self.small_below
    }

    /// The hotspot-to-centre offset, points.
    pub fn center_offset(&self) -> (f64, f64) {
        let k = self.pt_per_unit();
        (
            (self.center.0 - self.hotspot.0) * k,
            (self.center.1 - self.hotspot.1) * k,
        )
    }

    /// Everything any of its drawings covers, props included, full and
    /// cursor-size, in points around the hotspot: (left, top, right, bottom).
    pub fn extent(&self) -> (f64, f64, f64, f64) {
        let k = self.pt_per_unit();
        let (hx, hy) = self.hotspot;
        let mut e = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for art in self.art.values() {
            for small in [false, true] {
                let b = art.bounds(small);
                e = (e.0.min(b.0), e.1.min(b.1), e.2.max(b.2), e.3.max(b.3));
            }
        }
        if !e.0.is_finite() {
            e = (0.0, 0.0, self.box_size.0, self.box_size.1);
        }
        ((e.0 - hx) * k, (e.1 - hy) * k, (e.2 - hx) * k, (e.3 - hy) * k)
    }

    /// How far right of the centre the drawing for `key` reaches, points.
    pub fn reach_right(&self, key: &str, small: bool) -> f64 {
        (self.art(key).bounds(small).2 - self.center.0) * self.pt_per_unit()
    }
}

/// The built-in companions (default first) and the app mark, as JSON for
/// the pages: `{"mark": {...}, "companions": [{...}, ...]}`. Every `<` is
/// written `\u003c`, so the text can sit inside a `<script>` element.
///
/// Each companion comes without its drawings (`states`): a traced one
/// weighs 400 to 700 KB and WebView2 loads about 1.4 MB of page, so the page
/// asks for them (`ui_companion`) and gets [`art_message`] over the bridge.
pub fn page_json(with_companions: bool) -> String {
    let list: Vec<String> = if with_companions {
        all().iter().map(|c| catalogue_entry(c.json)).collect()
    } else {
        Vec::new()
    };
    format!("{{\"mark\":{},\"companions\":[{}]}}", MARK.trim(), list.join(",")).replace('<', "\\u003c")
}

/// A companion's file without its drawings.
fn catalogue_entry(json: &str) -> String {
    let mut v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("states");
    }
    v.to_string()
}

/// The drawings of the built-in companion `id`, as the message the shell
/// posts to a page that asked for them: `{"type": "companion", "id": ...,
/// "states": {...}}`. Only a built-in id has one: a page names a companion,
/// it never hands the app a drawing.
pub fn art_message(id: &str) -> Option<String> {
    let c = all().iter().find(|c| c.id == id)?;
    let v: serde_json::Value = serde_json::from_str(c.json).ok()?;
    Some(serde_json::json!({ "type": "companion", "id": c.id, "states": v.get("states")? }).to_string())
}

/// The plane's poses for the pages (`companions/poses/paper-plane.json`,
/// written by `svg2companion.py --set-poses` from the art set): a wave on
/// the welcome, celebrate on the last word of the setup, sleeping when no
/// brain is connected, fly-arc while a speech model downloads.
const POSES: &str = include_str!("../../companions/poses/paper-plane.json");

/// The pose `name` as the message the shell posts to a page that asked for
/// it: `{"type": "pose", "name": ..., "pose": {"full": [...], "bounds": [...]}}`.
/// Only a pose the build has.
pub fn pose_message(name: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(POSES).ok()?;
    let p = v.get("poses")?.get(name)?;
    Some(serde_json::json!({ "type": "pose", "name": name, "pose": p }).to_string())
}

/// The built-in companions, the default first. A broken asset is left out
/// (a test makes sure none is).
pub fn all() -> &'static [Companion] {
    static ALL: OnceLock<Vec<Companion>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: Vec<Companion> = BUILTIN
            .iter()
            .filter_map(|(_, json)| Companion::parse(json).ok())
            .collect();
        v.sort_by_key(|c| (c.id != DEFAULT_ID, c.id.clone()));
        v
    })
}

/// The companion called `id`, or the default for an id no build has.
pub fn by_id(id: &str) -> &'static Companion {
    let all = all();
    all.iter()
        .find(|c| c.id == id)
        .or_else(|| all.iter().find(|c| c.id == DEFAULT_ID))
        .unwrap_or(&all[0])
}

/// Whether `id` names a built-in companion.
pub fn known(id: &str) -> bool {
    all().iter().any(|c| c.id == id)
}

/// The mark (app and tray icon) for `px` pixels: shapes to paint in a 256
/// box. Simpler drawings for small sizes.
pub fn mark_paint(px: u32) -> Vec<raster::Paint> {
    mark_paint_of(MARK, px)
}

/// [`mark_paint`] for a mark file other than the built-in one (the sheet
/// shows a new art set's mark before it replaces `mark.json`).
pub fn mark_paint_of(json: &str, px: u32) -> Vec<raster::Paint> {
    #[derive(Deserialize)]
    struct MarkFile {
        small: Vec<ShapeFile>,
        medium: Vec<ShapeFile>,
        large: Vec<ShapeFile>,
    }
    let Ok(m) = serde_json::from_str::<MarkFile>(json) else {
        return Vec::new();
    };
    let shapes = if px <= 24 {
        m.small
    } else if px <= 48 {
        m.medium
    } else {
        m.large
    };
    shapes
        .into_iter()
        .filter_map(|s| {
            Some(raster::Paint {
                segs: parse_d(&s.d).ok()?,
                fill: s.fill.as_deref().and_then(|c| parse_colour(c).ok()),
                stroke: s
                    .stroke
                    .as_deref()
                    .and_then(|c| parse_colour(c).ok())
                    .map(|c| (c, s.width.unwrap_or(1.0))),
            })
        })
        .collect()
}

/// The mark at `size` x `size` pixels (BGRA, straight alpha).
pub fn mark_bgra(size: u32) -> Vec<u8> {
    mark_bgra_of(MARK, size)
}

/// The mark with the red "microphone open" dot (S20).
pub fn mark_bgra_listening(size: u32) -> Vec<u8> {
    mark_bgra_listening_of(MARK, size)
}

/// [`mark_bgra`] of another mark file.
pub fn mark_bgra_of(json: &str, size: u32) -> Vec<u8> {
    raster::rasterize(
        &mark_paint_of(json, size),
        256.0,
        256.0,
        size,
        if size > 64 { 3 } else { 6 },
    )
}

/// [`mark_bgra_listening`] of another mark file.
pub fn mark_bgra_listening_of(json: &str, size: u32) -> Vec<u8> {
    let mut px = mark_bgra_of(json, size);
    raster::listening_dot(&mut px, size);
    px
}

// ---------------------------------------------------------------- motion

fn ease(e: Ease, u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    match e {
        Ease::Linear => u,
        Ease::Out => 1.0 - (1.0 - u).powi(3),
        Ease::In => u * u * u,
        Ease::Smooth => {
            if u < 0.5 {
                4.0 * u * u * u
            } else {
                1.0 - (-2.0 * u + 2.0).powi(3) / 2.0
            }
        }
    }
}

fn keys_at(k: &[(f64, f64)], t: f64, e: Ease) -> f64 {
    if t <= k[0].0 {
        return k[0].1;
    }
    for w in k.windows(2) {
        if t <= w[1].0 {
            let u = (t - w[0].0) / (w[1].0 - w[0].0);
            return w[0].1 + (w[1].1 - w[0].1) * ease(e, u);
        }
    }
    k[k.len() - 1].1
}

/// 0..1 from `n`, the same every time (blink spacing).
fn jitter(n: i64) -> f64 {
    let mut x = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x % 10_000) as f64 / 10_000.0
}

/// When the `n`th repeat of an `every` track starts (n >= 1).
fn every_start(n: i64, lo: f64, hi: f64) -> f64 {
    let p = (lo + hi) / 2.0;
    n as f64 * p + jitter(n) * (hi - lo) / 2.0
}

fn duration(k: &[(f64, f64)]) -> f64 {
    k[k.len() - 1].0
}

impl Track {
    /// The track's value `t` seconds into the state.
    pub fn value(&self, t: f64, mic: f64) -> f64 {
        let t = t - self.delay;
        let raw = match &self.src {
            Source::Wave(a, p, ph) => {
                let s = a * (std::f64::consts::TAU * (t / p + ph)).sin();
                return if self.ch.factor() { 1.0 + s } else { s };
            }
            Source::Mic(b, g) => return b + g * mic.clamp(0.0, 1.0),
            Source::Keys(k) => {
                let d = duration(k);
                if let Some((lo, hi)) = self.every {
                    let p = (lo + hi) / 2.0;
                    let mut n = (t / p).floor() as i64;
                    let mut local = -1.0;
                    while n >= 1 {
                        local = t - every_start(n, lo, hi);
                        if local >= 0.0 {
                            break;
                        }
                        n -= 1;
                    }
                    if n < 1 || local < 0.0 {
                        k[0].1
                    } else {
                        keys_at(k, local, self.ease)
                    }
                } else if self.looped {
                    if t < 0.0 {
                        keys_at(k, (t % d + d) % d, self.ease)
                    } else {
                        keys_at(k, t % d, self.ease)
                    }
                } else {
                    keys_at(k, t, self.ease)
                }
            }
        };
        raw
    }

    /// Whether the track moves at `t`, and when it next starts to if not.
    fn activity(&self, t: f64) -> (bool, Option<f64>) {
        match &self.src {
            Source::Wave(..) | Source::Mic(..) => (true, None),
            Source::Keys(k) => {
                let d = duration(k);
                let tl = t - self.delay;
                if self.looped {
                    return (true, None);
                }
                if let Some((lo, hi)) = self.every {
                    let p = (lo + hi) / 2.0;
                    let n = ((tl / p).floor() as i64).max(0);
                    for m in (n - 1).max(1)..=n + 2 {
                        let s = every_start(m, lo, hi);
                        if tl >= s && tl <= s + d {
                            return (true, None);
                        }
                        if s > tl {
                            return (false, Some(s + self.delay));
                        }
                    }
                    (false, None)
                } else if tl < 0.0 {
                    (false, Some(self.delay))
                } else {
                    (tl <= d, None)
                }
            }
        }
    }
}

/// An affine map, row vectors like Direct2D: [m11 m12 m21 m22 dx dy].
pub type Aff = [f64; 6];
pub const IDENT: Aff = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a` then `b`.
pub fn aff_mul(a: Aff, b: Aff) -> Aff {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}
pub fn aff_translate(x: f64, y: f64) -> Aff {
    [1.0, 0.0, 0.0, 1.0, x, y]
}
pub fn aff_scale(x: f64, y: f64) -> Aff {
    [x, 0.0, 0.0, y, 0.0, 0.0]
}
pub fn aff_rotate(deg: f64) -> Aff {
    let (s, c) = deg.to_radians().sin_cos();
    [c, s, -s, c, 0.0, 0.0]
}
pub fn aff_apply(m: Aff, p: (f64, f64)) -> (f64, f64) {
    (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5])
}

/// The motion of a set of tracks about `pivot` (asset units): its map and opacity.
pub fn motion(tracks: &[Track], pivot: (f64, f64), heading: f64, t: f64, mic: f64) -> (Aff, f64) {
    let (mut dx, mut dy, mut fwd, mut rot) = (0.0, 0.0, 0.0, 0.0);
    let (mut sc, mut sx, mut sy, mut op) = (1.0, 1.0, 1.0, 1.0);
    for tr in tracks {
        let v = tr.value(t, mic);
        if !v.is_finite() {
            continue;
        }
        match tr.ch {
            Channel::X => dx += v,
            Channel::Y => dy += v,
            Channel::Fwd => fwd += v,
            Channel::Rot => rot += v,
            Channel::Scale => sc *= v,
            Channel::Sx => sx *= v,
            Channel::Sy => sy *= v,
            Channel::Opacity => op *= v,
        }
    }
    let (hs, hc) = heading.to_radians().sin_cos();
    dx += fwd * hc;
    dy += fwd * hs;
    let m = aff_mul(
        aff_mul(
            aff_mul(aff_translate(-pivot.0, -pivot.1), aff_scale(sc * sx, sc * sy)),
            aff_rotate(rot),
        ),
        aff_translate(pivot.0 + dx, pivot.1 + dy),
    );
    (m, op.clamp(0.0, 1.0))
}

/// One frame of a state's drawing: the figure's map and each layer's map
/// (both in asset units, the layer's already including the figure's) and
/// opacity, in drawing order.
pub fn pose(c: &Companion, art: &Art, small: bool, t: f64, mic: f64) -> Vec<(Aff, f64)> {
    let (fig, fop) = motion(&art.motion, c.center, c.heading, t, mic);
    art.layers(small)
        .iter()
        .map(|l| {
            let (m, op) = motion(&l.motion, l.pivot, c.heading, t, mic);
            (aff_mul(m, fig), op * fop)
        })
        .collect()
}

/// Whether `art` moves `t` seconds into its state, and if not, when it
/// next starts to (seconds from the state's start): the overlay draws no
/// frames while nothing moves.
pub fn activity(art: &Art, t: f64) -> (bool, Option<f64>) {
    let mut next: Option<f64> = None;
    let all = art
        .motion
        .iter()
        .chain(art.full.iter().chain(art.small.iter()).flat_map(|l| l.motion.iter()));
    for tr in all {
        let (on, n) = tr.activity(t);
        if on {
            return (true, None);
        }
        if let Some(n) = n {
            next = Some(next.map_or(n, |x: f64| x.min(n)));
        }
    }
    (false, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hue in degrees (0..360) of an RGB colour; 0 for a grey.
    fn hue_of(r: f64, g: f64, b: f64) -> f64 {
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        if hi <= lo {
            return 0.0;
        }
        let d = hi - lo;
        let h = if hi == r {
            60.0 * ((g - b) / d)
        } else if hi == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        (h + 360.0) % 360.0
    }

    #[test]
    fn every_built_in_companion_loads_with_every_state() {
        assert!(!BUILTIN.is_empty());
        for (file, json) in BUILTIN {
            let c = Companion::parse(json).unwrap_or_else(|e| panic!("{file}: {e}"));
            for s in STATES {
                let a = c.art(s);
                assert!(!a.full.is_empty() && !a.small.is_empty(), "{file}: {s}");
            }
            // The hotspot is at the top-left of the idle drawing: little
            // sits above or left of where it points (an arrow's barb may).
            let (x0, y0, _, _) = c.art("idle").bounds(false);
            let slack = c.length * 0.2;
            assert!(
                x0 > c.hotspot.0 - slack && y0 > c.hotspot.1 - slack,
                "{file}: ({x0}, {y0}) is far above or left of the tip"
            );
        }
        assert_eq!(all()[0].id, DEFAULT_ID);
        assert_eq!(by_id("no-such-companion").id, DEFAULT_ID);
        assert!(known("paper-plane") && !known("drop"));
        // The whole cobalt family of the art set, all built in; robot-finger
        // is held back by the art's owner.
        for id in [
            "paper-plane",
            "paper-crane",
            "paper-arrow",
            "paw-cat",
            "paw-dog",
            "paw-gecko",
            "hedgehog",
            "robot-pincer",
            "robot-glove",
        ] {
            assert!(known(id), "{id} is not built in");
        }
        assert!(!known("robot-finger"));
        assert_eq!(all().len(), BUILTIN.len(), "a built-in asset failed to load");
    }

    /// The pages carry the list without drawings (a traced companion is 400
    /// to 700 KB, a page at most about 1.4 MB) and get each companion's
    /// drawings over the bridge; only a built-in id has any.
    #[test]
    fn every_built_in_companion_reaches_the_pages_over_the_bridge() {
        let page: serde_json::Value = serde_json::from_str(&page_json(true)).unwrap();
        let list = page["companions"].as_array().unwrap();
        assert_eq!(list.len(), all().len());
        for (entry, c) in list.iter().zip(all()) {
            assert_eq!(entry["id"], c.id.as_str());
            assert!(
                entry.get("states").is_none(),
                "{}: the drawings stay out of the page",
                c.id
            );
            assert!(entry["name"].is_string() && entry["box"].is_array() && entry["length"].is_number());
            let m: serde_json::Value =
                serde_json::from_str(&art_message(&c.id).expect("a built-in has drawings")).unwrap();
            assert_eq!(m["type"], "companion");
            assert_eq!(m["id"], c.id.as_str());
            for s in STATES {
                for v in ["full", "small"] {
                    assert!(
                        m["states"][s][v].as_array().is_some_and(|a| !a.is_empty()),
                        "{} {s} {v}",
                        c.id
                    );
                }
            }
        }
        for id in ["", "drop", "../paper-plane", "paper-plane.json", "PAPER-PLANE"] {
            assert!(art_message(id).is_none(), "{id:?}");
        }
        assert!(
            serde_json::from_str::<serde_json::Value>(&page_json(false)).unwrap()["companions"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    /// The plane's poses the pages use come over the bridge too, each a
    /// drawing with its bounds on the pose canvas; nothing else does.
    #[test]
    fn the_planes_poses_reach_the_pages_over_the_bridge() {
        for name in ["wave-hello", "celebrate", "sleeping", "fly-arc"] {
            let m: serde_json::Value = serde_json::from_str(&pose_message(name).expect(name)).unwrap();
            assert_eq!(m["type"], "pose");
            assert_eq!(m["name"], name);
            assert!(m["pose"]["full"].as_array().is_some_and(|a| !a.is_empty()), "{name}");
            let b: Vec<f64> = m["pose"]["bounds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect();
            assert!(
                b.len() == 4
                    && b[0] >= 0.0
                    && b[1] >= 0.0
                    && b[2] <= 600.0
                    && b[3] <= 400.0
                    && b[2] > b[0]
                    && b[3] > b[1],
                "{name}: {b:?}"
            );
        }
        for name in ["", "robot-finger", "states", "../mark", "WAVE-HELLO"] {
            assert!(pose_message(name).is_none(), "{name:?}");
        }
    }

    /// Heffy has no violet anywhere (the owner): no companion, pose or mark
    /// draws with violet or lavender (hue 236 to 300 degrees, coloured).
    /// The final cobalt set draws thinking in sky cyan; an earlier one drew
    /// it violet and this test caught it. The inks (near black with a blue
    /// cast) and the paper whites are not violet.
    #[test]
    fn no_companion_and_not_the_mark_draws_violet() {
        let files: Vec<(&str, &str)> = BUILTIN
            .iter()
            .map(|(f, j)| (*f, *j))
            .chain([("mark.json", MARK), ("poses/paper-plane.json", POSES)])
            .collect();
        for (file, json) in files {
            let b = json.as_bytes();
            for i in 0..b.len().saturating_sub(6) {
                if b[i] != b'#' || !b[i + 1..i + 7].iter().all(u8::is_ascii_hexdigit) {
                    continue;
                }
                let px = |k: usize| f64::from(u8::from_str_radix(&json[i + k..i + k + 2], 16).unwrap()) / 255.0;
                let (r, g, bl) = (px(1), px(3), px(5));
                let (hi, lo) = (r.max(g).max(bl), r.min(g).min(bl));
                let light = (hi + lo) / 2.0;
                if hi <= lo || light <= 0.2 || light >= 0.95 {
                    continue;
                }
                let sat = (hi - lo) / (1.0 - (2.0 * light - 1.0).abs());
                let hue = hue_of(r, g, bl);
                assert!(
                    !(sat > 0.35 && (236.0..=300.0).contains(&hue)),
                    "{file}: {} is violet (hue {hue:.0})",
                    &json[i..i + 7]
                );
            }
        }
    }

    #[test]
    fn every_overlay_state_has_a_drawing() {
        let c = by_id(DEFAULT_ID);
        for s in [
            BuddyState::Idle,
            BuddyState::Listening,
            BuddyState::Thinking,
            BuddyState::Working,
            BuddyState::Waiting,
            BuddyState::Paused,
            BuddyState::Error,
            BuddyState::Done,
        ] {
            for wake in [false, true] {
                let key = state_key(s, wake);
                assert!(c.art.contains_key(key) || key == IDLE_WAKE, "{key}");
            }
        }
        assert_eq!(state_key(BuddyState::Idle, true), IDLE_WAKE);
        assert_eq!(state_key(BuddyState::Working, false), "acting");
    }

    #[test]
    fn path_data_reads_what_the_tool_writes_and_refuses_the_rest() {
        let s = parse_d("M1 2L3 4C5 6 7 8 9 10Q11 12 13 14A5 6 30 0 1 15 16Z").unwrap();
        assert_eq!(s.len(), 6);
        assert_eq!(s[4], Seg::Arc(5.0, 6.0, 30.0, false, true, 15.0, 16.0));
        assert!(parse_d("L1 2").is_err());
        assert!(parse_d("M1 2 h 3").is_err());
        assert!(parse_d("M1e400 2").is_err());
        assert!(parse_d("").is_err());
        // An implicit line after M, as SVG allows.
        assert_eq!(parse_d("M0 0 10 0").unwrap()[1], Seg::Line(10.0, 0.0));
    }

    #[test]
    fn an_arc_flattens_onto_its_circle() {
        let segs = parse_d("M0 10A10 10 0 0 1 20 10A10 10 0 0 1 0 10Z").unwrap();
        let polys = flatten(&segs, 0.5);
        assert_eq!(polys.len(), 1);
        for (x, y) in &polys[0].0 {
            assert!(((x - 10.0).hypot(y - 10.0) - 10.0).abs() < 0.05);
        }
        let b = bounds_of(std::iter::once((segs.as_slice(), 0.0))).unwrap();
        assert!(
            (b.0 - 0.0).abs() < 0.1 && (b.2 - 20.0).abs() < 0.1 && (b.1 - 0.0).abs() < 0.1 && (b.3 - 20.0).abs() < 0.1
        );
    }

    fn keys(k: &[(f64, f64)], looped: bool, every: Option<(f64, f64)>) -> Track {
        Track {
            ch: Channel::Sy,
            src: Source::Keys(k.to_vec()),
            looped,
            ease: Ease::Linear,
            every,
            delay: 0.0,
        }
    }

    #[test]
    fn keys_play_once_loop_or_repeat_at_random_intervals() {
        let k = [(0.0, 1.0), (0.1, 0.0), (0.2, 1.0)];
        let once = keys(&k, false, None);
        assert!((once.value(0.05, 0.0) - 0.5).abs() < 1e-9);
        assert_eq!(once.value(5.0, 0.0), 1.0);
        let looped = keys(&k, true, None);
        assert!((looped.value(2.05, 0.0) - 0.5).abs() < 1e-9);
        // A blink every 3 to 6 s: never at the start, then spaced 3 to 6 s.
        let blink = keys(&k, false, Some((3.0, 6.0)));
        assert_eq!(blink.value(0.1, 0.0), 1.0);
        let starts: Vec<f64> = (1..20).map(|n| every_start(n, 3.0, 6.0)).collect();
        assert!(starts[0] >= 3.0);
        for w in starts.windows(2) {
            assert!((3.0..=6.0 + 1e-9).contains(&(w[1] - w[0])), "{w:?}");
        }
        let s3 = starts[2];
        assert!((blink.value(s3 + 0.1, 0.0) - 0.0).abs() < 1e-9);
        // Between blinks nothing moves, and the next blink is known.
        let a = Art {
            full: vec![],
            small: vec![],
            motion: vec![blink],
            full_bounds: (0.0, 0.0, 1.0, 1.0),
            small_bounds: (0.0, 0.0, 1.0, 1.0),
        };
        let (on, next) = activity(&a, s3 + 0.5);
        assert!(!on);
        assert!((next.unwrap() - starts[3]).abs() < 1e-9);
        assert!(activity(&a, s3 + 0.05).0);
    }

    #[test]
    fn waves_and_the_microphone_drive_their_channels() {
        let w = Track {
            ch: Channel::Y,
            src: Source::Wave(4.0, 2.0, 0.25),
            looped: false,
            ease: Ease::Smooth,
            every: None,
            delay: 0.0,
        };
        assert!((w.value(0.0, 0.0) - 4.0).abs() < 1e-9);
        let op = Track {
            ch: Channel::Opacity,
            src: Source::Mic(0.2, 0.8),
            looped: false,
            ease: Ease::Smooth,
            every: None,
            delay: 0.0,
        };
        assert!((op.value(3.0, 0.5) - 0.6).abs() < 1e-9);
        let (m, o) = motion(&[w, op], (10.0, 10.0), 0.0, 0.0, 1.0);
        assert_eq!(aff_apply(m, (10.0, 10.0)), (10.0, 14.0));
        assert_eq!(o, 1.0);
    }

    #[test]
    fn fwd_moves_along_the_heading_and_rotation_keeps_the_pivot() {
        let f = Track {
            ch: Channel::Fwd,
            src: Source::Keys(vec![(0.0, 10.0), (1.0, 10.0)]),
            looped: false,
            ease: Ease::Linear,
            every: None,
            delay: 0.0,
        };
        let (m, _) = motion(&[f], (0.0, 0.0), -90.0, 0.5, 0.0);
        let p = aff_apply(m, (0.0, 0.0));
        assert!(p.0.abs() < 1e-9 && (p.1 + 10.0).abs() < 1e-9);
        let r = Track {
            ch: Channel::Rot,
            src: Source::Keys(vec![(0.0, 90.0), (1.0, 90.0)]),
            looped: false,
            ease: Ease::Linear,
            every: None,
            delay: 0.0,
        };
        let (m, _) = motion(&[r], (5.0, 5.0), 0.0, 0.0, 0.0);
        let p = aff_apply(m, (5.0, 5.0));
        assert!((p.0 - 5.0).abs() < 1e-9 && (p.1 - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_still_state_draws_no_frames_and_a_moving_one_does() {
        let c = by_id(DEFAULT_ID);
        assert!(!activity(c.art("stopped"), 5.0).0, "stopped is still");
        assert!(activity(c.art("thinking"), 5.0).0, "thinking circles");
        assert!(activity(c.art("acting"), 5.0).0);
        // Done lands, then stands still.
        assert!(activity(c.art("done"), 0.2).0);
        assert!(!activity(c.art("done"), 3.0).0);
        // Idle is still: it blinks now and then if its art has eyes to blink
        // (a traced set's one-piece drawing has none).
        for c in all() {
            let idle = c.art("idle");
            let (on, next) = activity(idle, 0.5);
            assert!(!on, "{}: idle is still", c.id);
            let eyes = idle
                .full
                .iter()
                .chain(&idle.small)
                .any(|l| l.id == "eyes" && !l.motion.is_empty());
            assert_eq!(
                next.is_some(),
                eyes,
                "{}: a blink is scheduled exactly when there are eyes to blink",
                c.id
            );
        }
    }

    #[test]
    fn the_mark_fills_its_box_and_leaves_the_top_right_for_the_dot() {
        for size in [16u32, 20, 24, 32, 48, 64, 256] {
            let px = mark_bgra(size);
            assert_eq!(px.len(), (size * size * 4) as usize);
            let a = |x: u32, y: u32| px[((y * size + x) * 4 + 3) as usize];
            assert_eq!(a(size - 1, 0), 0, "top-right corner is empty at {size}");
            assert_eq!(a(0, size - 1), 0, "bottom-left corner is empty at {size}");
            let covered = (0..size * size).filter(|i| px[(*i * 4 + 3) as usize] > 0).count() as f64;
            let ratio = covered / (size * size) as f64;
            assert!((0.25..0.75).contains(&ratio), "coverage {ratio} at {size}");
            // No orange: the old drop's red-orange (#FF7246, hue 13 degrees)
            // is gone; a yellow or amber shade (hue 35 and up) and the pink
            // blush (pale) are not it. No violet either: the mark is the idle
            // plane, cobalt (hue about 230) and paper. And no plain black: the
            // darkest colour is the ink, a blue-black (#090910 and its
            // neighbours), so a pixel that is dark and not bluish is a stray
            // fill.
            for p in px.chunks(4).filter(|p| p[3] > 200) {
                let (b, g, r) = (p[0] as f64, p[1] as f64, p[2] as f64);
                let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
                let sat = if hi > 0.0 { (hi - lo) / hi } else { 0.0 };
                let hue = if hi == r && hi > lo {
                    60.0 * (g - b) / (hi - lo)
                } else {
                    -1.0
                };
                assert!(
                    !(hi > 180.0 && sat > 0.6 && (4.0..30.0).contains(&hue)),
                    "orange pixel at {size}: {p:?}"
                );
                let h = hue_of(r, g, b);
                assert!(
                    !(hi > 120.0 && sat > 0.35 && (245.0..300.0).contains(&h)),
                    "violet pixel at {size}: {p:?}"
                );
                assert!(
                    r + g + b > 40.0 || (b > 0.0 && b >= r && b >= g),
                    "black pixel at {size}: {p:?}"
                );
            }
        }
    }

    #[test]
    fn the_listening_mark_has_a_red_dot_where_the_plain_one_is_empty() {
        for size in [16u32, 20, 24, 32, 48] {
            let plain = mark_bgra(size);
            let lit = mark_bgra_listening(size);
            let (x, y) = ((size as f64 * 0.79) as u32, (size as f64 * 0.21) as u32);
            let o = ((y * size + x) * 4) as usize;
            assert!(plain[o + 3] < 40, "the corner is clear at {size}");
            assert!(
                lit[o + 2] > 200 && lit[o + 1] < 90 && lit[o + 3] > 240,
                "a red dot at {size}: {:?}",
                &lit[o..o + 4]
            );
        }
    }

    #[test]
    fn an_open_path_fills_as_if_each_subpath_were_closed_on_its_own() {
        let black = Some([0, 0, 0, 255]);
        let paint = |d: &str| raster::Paint {
            segs: parse_d(d).unwrap(),
            fill: black,
            stroke: None,
        };
        // Two crease lines with the default (black) fill: no area at all.
        let lines = raster::rasterize(&[paint("M2,2 L30,2 M30,30 L2,30")], 32.0, 32.0, 32, 2);
        assert!(lines.chunks(4).all(|p| p[3] == 0), "lines with a fill paint nothing");
        // An open triangle fills like a closed one.
        let tri = raster::rasterize(&[paint("M2,2 L30,2 L30,30")], 32.0, 32.0, 32, 2);
        let a = |x: u32, y: u32| tri[((y * 32 + x) * 4 + 3) as usize];
        assert_eq!(a(24, 8), 255);
        assert_eq!(a(8, 24), 0);
    }
}
