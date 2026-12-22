//! Where the pill, the confirmation pill and the bubble sit around the
//! companion (macOS `OverlayRootView`, `LabelPill`, `ConfirmPill`,
//! `SpeechBubble`). Points, relative to the body centre; the renderer scales
//! by the DPI of the monitor the companion is on. Text is measured by the
//! caller (DirectWrite live, a fake in tests).

use super::anim::{Rect, Vec2};
use super::theme::{Appearance, Font, size};

pub trait Measure {
    /// Width and height (points) of `text` wrapped at `max_w`, at most `max_lines` lines.
    fn measure(&self, text: &str, font: Font, max_w: f64, max_lines: usize) -> (f64, f64);
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatusPill {
    pub rect: Rect,
    /// The mark's centre (the dot, or the middle row of the sound bars).
    pub dot: (f64, f64),
    pub text: Rect,
    /// Listening: the red capsule with sound bars instead of a dot.
    pub wave: bool,
}

pub const PILL_CENTER_Y: f64 = 22.0 + 18.0;
/// The status pill's mark, points wide: a dot, or five sound bars while listening.
pub const STATUS_DOT: f64 = 7.0;
pub const STATUS_WAVE: f64 = 23.0;

/// Keep `r` inside `bounds` horizontally (8 pt margin) when it fits.
fn clamp_x(mut r: Rect, bounds: &Rect) -> Rect {
    let (lo, hi) = (bounds.x + 8.0, bounds.right() - 8.0);
    if r.w <= hi - lo {
        if r.x < lo {
            r.x = lo;
        } else if r.right() > hi {
            r.x = hi - r.w;
        }
    }
    r
}

fn clamp_y(mut r: Rect, bounds: &Rect) -> Rect {
    let (lo, hi) = (bounds.y + 8.0, bounds.bottom() - 8.0);
    if r.h <= hi - lo {
        if r.y < lo {
            r.y = lo;
        } else if r.bottom() > hi {
            r.y = hi - r.h;
        }
    }
    r
}

/// Capsule under the body: dot, word. `bounds` = the monitor, in the same
/// space (points from the body centre).
pub fn status_pill(m: &dyn Measure, text: &str, wave: bool, bounds: &Rect) -> StatusPill {
    let (tw, th) = m.measure(text, Font::Status, 260.0, 1);
    // The prototype's listening pill: 10 pt in, the mark, 8 pt, the word, 14 pt out.
    let mark = if wave { STATUS_WAVE } else { STATUS_DOT };
    let w = 10.0 + mark + 8.0 + tw + 14.0;
    let h = size::PILL_H;
    let rect = clamp_x(Rect::new(-w / 2.0, PILL_CENTER_Y - h / 2.0, w, h), bounds);
    let rect = if rect.bottom() > bounds.bottom() - 4.0 {
        rect.offset(0.0, -(2.0 * PILL_CENTER_Y))
    } else {
        rect
    };
    let cy = rect.y + h / 2.0;
    StatusPill {
        dot: (rect.x + 10.0 + mark / 2.0, cy),
        text: Rect::new(rect.x + 10.0 + mark + 8.0, cy - th / 2.0, tw, th),
        wave,
        rect,
    }
}

/// Place a corner companion's label above its bubble and to the left of its body.
pub fn corner_status(mut pill: StatusPill, bounds: &Rect, body: Rect, bubble: Option<Rect>) -> StatusPill {
    let top = bubble.map_or(body.y, |r| r.y.min(body.y));
    let rect = clamp_y(
        clamp_x(
            Rect::new(
                body.x - pill.rect.w - 8.0,
                top - pill.rect.h - 8.0,
                pill.rect.w,
                pill.rect.h,
            ),
            bounds,
        ),
        bounds,
    );
    let (dx, dy) = (rect.x - pill.rect.x, rect.y - pill.rect.y);
    pill.rect = rect;
    pill.dot = (pill.dot.0 + dx, pill.dot.1 + dy);
    pill.text = pill.text.offset(dx, dy);
    pill
}

/// Position an answer card above and left of the corner companion.
pub fn corner_card(body: Rect, w: f64, h: f64, monitor: Rect, s: f64) -> Rect {
    let margin = 8.0 * s;
    let (w, h) = (w * s, h * s);
    Rect::new(
        (body.x - margin - w).max(monitor.x + margin),
        (body.y - margin - h).max(monitor.y + margin),
        w,
        h,
    )
}

/// The compact status pill at the top centre of a monitor (UX-3b):
/// dot (or listening bars), one line of status and a Stop button. Points
/// relative to the monitor's top-left; `s` = its px per pt.
#[derive(Clone, Debug, PartialEq)]
pub struct TopPill {
    pub rect: Rect,
    pub dot: (f64, f64),
    pub text: Rect,
    pub stop: Rect,
    pub stop_text: Rect,
    pub wave: bool,
}

pub const TOP_MIN_W: f64 = 240.0;
pub const TOP_MAX_W: f64 = 320.0;
pub const TOP_HEIGHT: f64 = size::PILL_H;
pub const TOP_Y: f64 = 10.0;
pub const TOP_EDGE: f64 = 8.0;
pub const TOP_STOP: &str = "Stop";
const TOP_PAD_L: f64 = 12.0;
const TOP_PAD_R: f64 = 6.0;
const TOP_MARK_GAP: f64 = 8.0;
const TOP_STOP_GAP: f64 = 10.0;
const TOP_STOP_PAD: f64 = 12.0;
const TOP_STOP_MIN_W: f64 = 56.0;
const TOP_STOP_INSET_Y: f64 = 4.0;

/// Lays out the top-centre status pill on a monitor (`bounds` = the monitor
/// in points relative to its top-left). Its width stays between 240 and 320
/// DIP where the monitor has room; the words are one line and never move the
/// pill off the monitor.
pub fn top_pill(m: &dyn Measure, label: &str, wave: bool, bounds: &Rect, s: f64) -> TopPill {
    let s = if s.is_finite() && s > 0.0 { s } else { 1.0 };
    let mark = if wave { STATUS_WAVE } else { STATUS_DOT };
    let (tw, th) = m.measure(label, Font::Status, UNBOUNDED, 1);
    let tw = up(tw, s);
    let (sw, sh) = m.measure(TOP_STOP, Font::Status, UNBOUNDED, 1);
    let sw = up(sw, s);
    let stop_w = (sw + 2.0 * TOP_STOP_PAD).max(TOP_STOP_MIN_W);
    let h = TOP_HEIGHT;
    let avail = (bounds.w - 2.0 * TOP_EDGE).max(1.0);
    let max_w = TOP_MAX_W.min(avail);
    let min_w = TOP_MIN_W.min(max_w);
    let natural = TOP_PAD_L + mark + TOP_MARK_GAP + tw + TOP_STOP_GAP + stop_w + TOP_PAD_R;
    let w = natural.clamp(min_w, max_w);
    let rect = clamp_x(
        Rect::new(bounds.x + (bounds.w - w) / 2.0, bounds.y + TOP_Y, w, h),
        bounds,
    );
    let cy = rect.y + h / 2.0;
    let dot = (rect.x + TOP_PAD_L + mark / 2.0, cy);
    let text_x = rect.x + TOP_PAD_L + mark + TOP_MARK_GAP;
    let stop_h = (h - 2.0 * TOP_STOP_INSET_Y).max(18.0);
    let stop = Rect::new(rect.right() - TOP_PAD_R - stop_w, cy - stop_h / 2.0, stop_w, stop_h);
    let text_w = (stop.x - TOP_STOP_GAP - text_x).max(1.0).min(tw.max(1.0));
    let text = Rect::new(text_x, cy - th / 2.0, text_w, th);
    let stop_text = Rect::new(stop.center().x - sw / 2.0, cy - sh / 2.0, sw, sh);
    TopPill {
        rect,
        dot,
        text,
        stop,
        stop_text,
        wave,
    }
}

/// The question pill (round 3): countdown ring, the question, a divider,
/// “Don’t send” and “Allow”; or, when the question cannot be shown whole,
/// the handover form: "Heffy has a question for you" and "Open the panel",
/// no “Allow”.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmPill {
    pub rect: Rect,
    pub ring: Rect,
    /// The question (when it `fits`) or the handover line, one line each
    /// (the handover line wraps only in the stacked form).
    pub text: Rect,
    /// The whole question is on the pill, on one line, measured with the
    /// chosen font at the monitor's DPI. When it is not, the pill shows none
    /// of it and offers the panel instead of Yes: the person approves only
    /// text they could read in full (S14a, S14b, N4, S17).
    pub fits: bool,
    /// The handover form is too wide for the monitor at this size: the
    /// line goes above and the panel button below it, full width.
    pub stacked: bool,
    /// Lines of the handover text (stacked form only; 1 otherwise).
    pub lines: usize,
    pub divider: Option<Rect>,
    /// “Don’t send”, only beside a question that fits.
    pub no: Option<Rect>,
    pub no_text: Option<Rect>,
    /// “Allow”, or "Open the panel" when the question does not fit.
    pub yes: Rect,
    pub yes_text: Rect,
    /// What the person chose in Settings > Appearance.
    pub look: Appearance,
}

pub const NO: &str = "Don’t send";
pub const YES: &str = "Allow";
pub const PANEL: &str = "Open the panel";
/// The pill's line when the question does not fit it.
pub const HANDOVER: &str = "Heffy has a question for you";
/// The prototype's widest pill, points.
pub const PILL_MAX_W: f64 = 620.0;
/// The pill keeps this far from the monitor's left and right edges.
pub const PILL_EDGE: f64 = 8.0;
/// Pill geometry (points): the prototype's `.pill` (padding 7 8 7 12, 12
/// between its parts, the 28 pt ring, a 1 pt divider, 18 pt of button
/// padding each side, at least 52 high).
pub mod pill {
    pub const PAD_L: f64 = 12.0;
    pub const PAD_R: f64 = 8.0;
    pub const PAD_V: f64 = 7.0;
    pub const GAP: f64 = 12.0;
    pub const RING: f64 = 28.0;
    pub const DIVIDER: f64 = 1.0;
    pub const DIVIDER_H: f64 = 24.0;
    pub const BUTTON_PAD: f64 = 18.0;
    pub const MIN_H: f64 = 52.0;
}

/// `v` points rounded up to whole device pixels at `s` px per pt, plus one
/// pixel: what a measured run of text needs on that monitor, so nothing a
/// rasteriser rounds can reach past its box.
fn up(v: f64, s: f64) -> f64 {
    ((v * s).ceil() + 1.0) / s
}

/// Width of a button with `label` at `font` (points), and the label's size.
fn button(m: &dyn Measure, label: &str, font: Font, s: f64) -> (f64, f64, f64) {
    let (w, h) = m.measure(label, font, UNBOUNDED, 1);
    let w = up(w, s);
    (w + 2.0 * pill::BUTTON_PAD, w, h)
}

/// The question as the pill measures and draws it: without the spaces and
/// line ends around it.
pub fn question_text(summary: &str) -> &str {
    summary.trim()
}

/// What ends a line in DirectWrite even with wrapping off.
pub const HARD_BREAKS: [char; 7] = ['\n', '\r', '\u{0B}', '\u{0C}', '\u{85}', '\u{2028}', '\u{2029}'];

/// Wide enough that no measured line is ever cut or trimmed.
pub const UNBOUNDED: f64 = 100_000.0;

/// Lays out the question pill relative to its home (`confirm_home`),
/// centred under it and kept on that monitor (`bounds`, points; `s` = its
/// px per pt). The question is measured as it will be drawn: the chosen
/// font and size (`look`), the monitor's DPI. It goes on the pill only
/// when it is the `whole` question, sits on one line and the pill with it
/// fits the monitor and [`PILL_MAX_W`]; else the pill hands over to the
/// panel. Nothing is ever shortened.
pub fn confirm_pill(
    m: &dyn Measure,
    summary: &str,
    whole: bool,
    look: Appearance,
    s: f64,
    bounds: &Rect,
) -> ConfirmPill {
    let s = if s.is_finite() && s > 0.0 { s } else { 1.0 };
    let font = Font::Pill(look);
    let btn_h = look.size.pill_button();
    let h = pill::MIN_H.max(btn_h + 2.0 * pill::PAD_V);
    let avail = PILL_MAX_W.min(bounds.w - 2.0 * PILL_EDGE);
    let (_, line_h) = m.measure("Ag", font, UNBOUNDED, 1);
    let lead = pill::PAD_L + pill::RING + pill::GAP;
    let (no_w, nw, nh) = button(m, NO, font, s);
    let (yes_w, yw, yh) = button(m, YES, font, s);
    // Drawn exactly as measured: `question_text`.
    let question = question_text(summary);
    let (qw, qh) = m.measure(question, font, UNBOUNDED, 1);
    let qw = up(qw, s);
    // One line: DirectWrite breaks a line only at these when nothing wraps.
    // (Its height is not the test: a script the face lacks, set in the
    // system's fallback font, has a taller line.)
    let one_line = !question.is_empty() && !question.contains(HARD_BREAKS);
    let full_w = lead + qw + pill::GAP + pill::DIVIDER + pill::GAP + no_w + pill::GAP + yes_w + pill::PAD_R;
    let fits = whole && one_line && full_w <= avail;
    let (pw_btn, pw, ph) = button(m, PANEL, font, s);
    let (hw, _) = m.measure(HANDOVER, font, UNBOUNDED, 1);
    let hw = up(hw, s);
    let hand_w = lead + hw + pill::GAP + pill::DIVIDER + pill::GAP + pw_btn + pill::PAD_R;
    let stacked = !fits && hand_w > avail;
    if stacked {
        // A monitor too narrow for even the handover line beside its
        // button (a small screen at a large scale): the line wraps above,
        // the button goes below at full width. Its label never clips.
        let w = avail.max(pw_btn + pill::PAD_L + pill::PAD_R);
        let tw = (w - lead - pill::PAD_R).max(1.0);
        let (_, th) = m.measure(HANDOVER, font, tw, 8);
        let lines = ((th / line_h.max(1.0)).round() as usize).max(1);
        let top_h = th.max(pill::RING);
        let h = pill::PAD_V + 4.0 + top_h + pill::GAP + btn_h + pill::PAD_V;
        let rect = question_rect(w, h, bounds);
        let top = rect.y + pill::PAD_V + 4.0;
        let ring = Rect::new(
            rect.x + pill::PAD_L,
            top + (top_h - pill::RING) / 2.0,
            pill::RING,
            pill::RING,
        );
        let text = Rect::new(ring.right() + pill::GAP, top + (top_h - th) / 2.0, tw, th);
        let yes = Rect::new(
            rect.x + pill::PAD_L,
            top + top_h + pill::GAP,
            w - pill::PAD_L - pill::PAD_R,
            btn_h,
        );
        let yes_text = Rect::new(yes.center().x - pw / 2.0, yes.center().y - ph / 2.0, pw, ph);
        return ConfirmPill {
            rect,
            ring,
            text,
            fits: false,
            stacked: true,
            lines,
            divider: None,
            no: None,
            no_text: None,
            yes,
            yes_text,
            look,
        };
    }
    let (tw, w) = if fits { (qw, full_w) } else { (hw, hand_w) };
    let th = if fits { qh.max(line_h) } else { line_h };
    let rect = question_rect(w, h, bounds);
    let cy = rect.y + h / 2.0;
    let mut x = rect.x + pill::PAD_L;
    let ring = Rect::new(x, cy - pill::RING / 2.0, pill::RING, pill::RING);
    x += pill::RING + pill::GAP;
    let text = Rect::new(x, cy - th / 2.0, tw, th);
    x += tw + pill::GAP;
    let divider = Rect::new(x, cy - pill::DIVIDER_H / 2.0, pill::DIVIDER, pill::DIVIDER_H);
    x += pill::DIVIDER + pill::GAP;
    let (no, no_text) = if fits {
        let no = Rect::new(x, cy - btn_h / 2.0, no_w, btn_h);
        x += no_w + pill::GAP;
        (
            Some(no),
            Some(Rect::new(no.center().x - nw / 2.0, cy - nh / 2.0, nw, nh)),
        )
    } else {
        (None, None)
    };
    let (bw, lw, lh) = if fits { (yes_w, yw, yh) } else { (pw_btn, pw, ph) };
    let yes = Rect::new(x, cy - btn_h / 2.0, bw, btn_h);
    let yes_text = Rect::new(yes.center().x - lw / 2.0, cy - lh / 2.0, lw, lh);
    ConfirmPill {
        rect,
        ring,
        text,
        fits,
        stacked: false,
        lines: 1,
        divider: Some(divider),
        no,
        no_text,
        yes,
        yes_text,
        look,
    }
}

fn question_rect(w: f64, h: f64, bounds: &Rect) -> Rect {
    clamp_y(clamp_x(Rect::new(-w / 2.0, 0.0, w, h), bounds), bounds)
}

/// Points around the confirmation pill where no drawing the model made is
/// shown while the question waits (S14d).
pub const PILL_CLEAR: f64 = 200.0;
/// The header of everything the model wrote that the overlay shows (a
/// `say` bubble, note and answer cards), so it never passes for the app's
/// own words (S14d).
pub const MODEL_MARK: &str = "AI model";

/// A drawing covering `item` (global px) is near the pill at `pill` (global
/// px) on a monitor of `s` px per pt.
pub fn near_pill(item: &Rect, pill: &Rect, s: f64) -> bool {
    item.intersects(&pill.inset(-PILL_CLEAR * s, -PILL_CLEAR * s))
}

/// Where the pill stands when no question names a place (between
/// questions): the primary monitor's middle.
pub const CONFIRM_DEFAULT: (f64, f64) = (0.5, 0.4);

/// Where the confirmation pill sits (S14a, U3-4): on the monitor where the
/// pointer was when the question came (the person is looking there), at a
/// random spot in that monitor's middle chosen once per question. Nothing
/// the model sends (a `point`, a click target, the companion's flight) moves
/// it, it never flips at an edge, and no page can know in advance where
/// Yes will be: a page that tells the person "click here" cannot put Yes
/// under that click. Not the top centre: that is a maximised browser's tab
/// strip and address bar, the strip a page can most plausibly ask a person
/// to click.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConfirmHome {
    /// The pill's top centre, global px.
    pub origin: Vec2,
    /// Px per pt on that monitor.
    pub s: f64,
    /// That monitor in points relative to `origin`.
    pub bounds: Rect,
}

impl ConfirmHome {
    /// Global px rect of a rect laid out relative to `origin` (points).
    #[allow(clippy::wrong_self_convention)]
    pub fn to_px(&self, r: Rect) -> Rect {
        Rect::new(
            self.origin.x + r.x * self.s,
            self.origin.y + r.y * self.s,
            r.w * self.s,
            r.h * self.s,
        )
    }
}

/// `monitors` = (px rect, px per pt). The primary monitor is the one whose
/// top-left corner is the origin of the virtual screen.
pub fn confirm_home(monitors: &[(Rect, f64)], place: Option<(Vec2, f64, f64)>) -> ConfirmHome {
    let usable = |(r, s): &(Rect, f64)| r.w > 0.0 && r.h > 0.0 && s.is_finite() && *s > 0.0;
    let (mon, s) = place
        .and_then(|(at, _, _)| monitors.iter().find(|m| m.0.contains(at) && usable(m)))
        .or_else(|| monitors.iter().find(|(r, _)| r.x == 0.0 && r.y == 0.0))
        .or_else(|| monitors.first())
        .copied()
        .filter(usable)
        .unwrap_or((Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0));
    let (fx, fy) = place.map_or(CONFIRM_DEFAULT, |(_, fx, fy)| (fx.clamp(0.0, 1.0), fy.clamp(0.0, 0.8)));
    let origin = Vec2::new(mon.x + fx * mon.w, mon.y + fy * mon.h);
    ConfirmHome {
        origin,
        s,
        bounds: Rect::new((mon.x - origin.x) / s, (mon.y - origin.y) / s, mon.w / s, mon.h / s),
    }
}

/// The random spots for the pill's top centre, fractions of its monitor
/// (U3-4); [`random_place`](super::model::random_place) draws from them.
pub const PLACE_X: (f64, f64) = (0.30, 0.70);
pub const PLACE_Y: (f64, f64) = (0.30, 0.55);
/// Where the pill may go when the companion fills the middle: still not the
/// top quarter (a browser's tabs and address bar) and never off the monitor.
const WIDE_X: (f64, f64) = (0.08, 0.92);
const WIDE_Y: (f64, f64) = (0.25, 0.92);
/// Points kept clear between the pill and the companion.
pub const PILL_KEEP: f64 = 16.0;

impl ConfirmHome {
    /// The monitor, global px.
    pub fn monitor(&self) -> Rect {
        self.to_px(self.bounds)
    }

    /// The same monitor with the pill's top centre at `origin` (global px).
    fn at(&self, origin: Vec2) -> ConfirmHome {
        let mon = self.monitor();
        let s = self.s;
        ConfirmHome {
            origin,
            s,
            bounds: Rect::new((mon.x - origin.x) / s, (mon.y - origin.y) / s, mon.w / s, mon.h / s),
        }
    }

    /// Global px rect a pill of `w` x `h` points takes here (kept on the
    /// monitor as [`confirm_pill`] keeps it).
    fn pill_at(&self, w: f64, h: f64) -> Rect {
        self.to_px(question_rect(w, h, &self.bounds))
    }
}

/// The pill's home moved off the companion (`avoid`, global px: everything
/// the companion draws where it rests while the question waits), for a pill
/// of `w` x `h` points. The spot stays random (U3-4): a spot that is clear
/// already is kept; one that is not is carried, by its own position, to a
/// spot spread evenly over the rest of the random middle (the middle minus
/// every spot too close to the companion). Only when the companion leaves no
/// such spot is the wider monitor used, the same way, and on a monitor too
/// small even for that the pill goes under or over the companion.
pub fn clear_of(home: ConfirmHome, w: f64, h: f64, avoid: Rect) -> ConfirmHome {
    let s = home.s;
    let keep = PILL_KEEP * s;
    let hits = |c: &ConfirmHome| c.pill_at(w, h).inset(-keep, -keep).intersects(&avoid);
    if !hits(&home) {
        return home;
    }
    let mon = home.monitor();
    let (pw, ph) = (w * s, h * s);
    // Top centres whose pill comes within `keep` of the companion (one px
    // wider, so a spot on its edge is clear).
    let no = Rect::new(
        avoid.x - keep - pw / 2.0 - 1.0,
        avoid.y - keep - ph - 1.0,
        avoid.w + 2.0 * keep + pw + 2.0,
        avoid.h + 2.0 * keep + ph + 2.0,
    );
    let region = |fx: (f64, f64), fy: (f64, f64)| {
        let x0 = (mon.x + fx.0 * mon.w).max(mon.x + PILL_EDGE * s + pw / 2.0);
        let x1 = (mon.x + fx.1 * mon.w).min(mon.right() - PILL_EDGE * s - pw / 2.0);
        let y0 = mon.y + fy.0 * mon.h;
        let y1 = (mon.y + fy.1 * mon.h).min(mon.bottom() - PILL_EDGE * s - ph);
        Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    };
    // The sampled spot, as two even fractions: its place in the part of
    // the region it fell in that is too close.
    let o = home.origin;
    let frac = |v: f64, a: f64, b: f64| {
        if b - a > 1e-9 {
            ((v - a) / (b - a)).clamp(0.0, 1.0)
        } else {
            0.5
        }
    };
    for (fx, fy) in [(PLACE_X, PLACE_Y), (WIDE_X, WIDE_Y)] {
        let r = region(fx, fy);
        let cut = (
            no.x.max(r.x),
            no.y.max(r.y),
            no.right().min(r.right()),
            no.bottom().min(r.bottom()),
        );
        let u = frac(o.x, cut.0, cut.2);
        let v = frac(o.y, cut.1, cut.3);
        let parts = free_parts(r, no);
        let total: f64 = parts.iter().map(|p| p.w * p.h).sum();
        if total <= 0.0 {
            continue;
        }
        // `u` picks the part by area and the place across it, `v` the
        // place down it: even over every free spot.
        let mut t = u * total;
        for p in &parts {
            let a = p.w * p.h;
            if t <= a || std::ptr::eq(p, parts.last().unwrap_or(p)) {
                let across = if a > 0.0 { (t / a).clamp(0.0, 1.0) } else { 0.5 };
                let c = home.at(Vec2::new(p.x + across * p.w, p.y + v * p.h));
                if !hits(&c) {
                    return c;
                }
                break;
            }
            t -= a;
        }
    }
    // A monitor too small for both: right under the companion, else over it.
    let x = avoid
        .center()
        .x
        .clamp(mon.x + pw / 2.0, (mon.right() - pw / 2.0).max(mon.x + pw / 2.0));
    let under = home.at(Vec2::new(x, avoid.bottom() + keep));
    if !hits(&under) && under.pill_at(w, h).bottom() <= mon.bottom() {
        return under;
    }
    home.at(Vec2::new(x, (avoid.y - keep - ph).max(mon.y)))
}

/// `r` minus `cut`, as up to four rectangles that do not overlap (above,
/// below, left, right), the empty ones left out.
fn free_parts(r: Rect, cut: Rect) -> Vec<Rect> {
    if !r.intersects(&cut) {
        return if r.w > 0.0 && r.h > 0.0 { vec![r] } else { vec![] };
    }
    let (top, bottom) = (cut.y.max(r.y), cut.bottom().min(r.bottom()));
    let parts = [
        Rect::new(r.x, r.y, r.w, top - r.y),
        Rect::new(r.x, bottom, r.w, r.bottom() - bottom),
        Rect::new(r.x, top, cut.x.min(r.right()) - r.x, bottom - top),
        Rect::new(
            cut.right().max(r.x),
            top,
            r.right() - cut.right().max(r.x),
            bottom - top,
        ),
    ];
    parts.into_iter().filter(|p| p.w > 0.0 && p.h > 0.0).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct BubbleLayout {
    /// The whole shape including the tail.
    pub rect: Rect,
    /// The rounded body.
    pub body: Rect,
    pub text: Rect,
    pub tail_left: bool,
    /// Tail tip y.
    pub tail_y: f64,
}

/// Listening, as the prototype draws it: the red capsule right of the
/// companion (`left` points right of the body centre), the person's words in
/// a bubble under it. None when that does not fit the monitor (the
/// companion near its right or bottom edge): the usual places are used.
pub fn listening(
    m: &dyn Measure,
    label: &str,
    transcript: Option<&str>,
    bounds: &Rect,
    left: f64,
) -> Option<(StatusPill, Option<BubbleLayout>)> {
    let (tw, th) = m.measure(label, Font::Status, 260.0, 1);
    let h = size::PILL_H;
    let w = 10.0 + STATUS_WAVE + 8.0 + tw + 14.0;
    let rect = Rect::new(left, -h / 2.0 + 6.0, w, h);
    let cy = rect.y + h / 2.0;
    let pill = StatusPill {
        dot: (rect.x + 10.0 + STATUS_WAVE / 2.0, cy),
        text: Rect::new(rect.x + 10.0 + STATUS_WAVE + 8.0, cy - th / 2.0, tw, th),
        rect,
        wave: true,
    };
    let mut right = rect.right();
    let mut bottom = rect.bottom();
    let bubble = transcript.map(|t| {
        let inner = size::BUBBLE_MAX_W - 24.0;
        let (bw, bh) = m.measure(t, Font::Bubble, inner, size::BUBBLE_LINES);
        let bw = bw.min(inner) + 3.0; // room for the caret
        let body = Rect::new(left, rect.bottom() + 8.0, bw + 24.0, bh + 18.0);
        right = right.max(body.right());
        bottom = body.bottom();
        BubbleLayout {
            rect: body,
            body,
            text: Rect::new(body.x + 12.0, body.y + 9.0, bw, bh),
            tail_left: true,
            tail_y: body.center().y,
        }
    });
    (right <= bounds.right() - 8.0 && bottom <= bounds.bottom() - 8.0 && rect.y >= bounds.y + 8.0)
        .then_some((pill, bubble))
}

/// Height of the `MODEL_MARK` line over a `say` bubble's text.
pub const MARK_H: f64 = 15.0;

/// Bubble beside the body: right of it, or left when it would run off the
/// monitor. Its tail tip sits 16 pt from the body centre. `marked`: the
/// model's words (a `say`), headed by `MODEL_MARK`; a transcript (the
/// person's own words) is not.
pub fn bubble(m: &dyn Measure, text: &str, bounds: &Rect, marked: bool) -> BubbleLayout {
    bubble_at(m, text, bounds, marked, 16.0)
}

/// [`bubble`] starting `left` points right of the body centre. A negative
/// offset puts it on the left even when the right has room.
pub fn bubble_at(m: &dyn Measure, text: &str, bounds: &Rect, marked: bool, left: f64) -> BubbleLayout {
    let inner = size::BUBBLE_MAX_W - 24.0;
    let (tw, th) = m.measure(text, Font::Bubble, inner, size::BUBBLE_LINES);
    let mark = if marked { MARK_H } else { 0.0 };
    let tw = tw.min(inner) + 3.0; // room for the transcript caret
    let tw = if marked {
        tw.max(m.measure(MODEL_MARK, Font::Caption, inner, 1).0 + 13.0)
    } else {
        tw
    };
    let tail = size::BUBBLE_TAIL;
    let w = tw + 24.0 + tail;
    let h = th + 18.0 + mark;
    let flip = left < 0.0 || left + 8.0 + size::BUBBLE_MAX_W > bounds.right();
    let x = if flip { -left.abs() - w } else { left };
    let rect = clamp_y(clamp_x(Rect::new(x, -h / 2.0, w, h), bounds), bounds);
    let body = if flip {
        Rect::new(rect.x, rect.y, w - tail, h)
    } else {
        Rect::new(rect.x + tail, rect.y, w - tail, h)
    };
    let text = Rect::new(body.x + 12.0, body.y + 9.0 + mark, tw, th);
    let tail_y = 0.0f64.clamp(body.y + 12.0, body.bottom() - 12.0);
    BubbleLayout {
        rect,
        body,
        text,
        tail_left: !flip,
        tail_y,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// 7 pt per character, 16 pt lines, wrapping at `max_w`.
    pub struct Fake;
    impl Measure for Fake {
        fn measure(&self, text: &str, _f: Font, max_w: f64, max_lines: usize) -> (f64, f64) {
            let w = text.chars().count() as f64 * 7.0;
            let lines = ((w / max_w).ceil() as usize).clamp(1, max_lines.max(1));
            (w.min(max_w), lines as f64 * 16.0)
        }
    }

    fn screen() -> Rect {
        Rect::new(-1000.0, -500.0, 2000.0, 1000.0)
    }

    #[test]
    fn status_pill_sits_under_the_body() {
        let p = status_pill(&Fake, "Thinking", false, &screen());
        assert_eq!(p.rect.h, size::PILL_H);
        assert!((p.rect.center().x).abs() < 1e-9, "centred");
        assert!((p.rect.center().y - PILL_CENTER_Y).abs() < 1e-9);
        assert!(p.text.x > p.dot.0 && p.text.right() < p.rect.right());
    }

    #[test]
    fn pills_stay_on_screen() {
        let edge = Rect::new(-20.0, -500.0, 2000.0, 1000.0); // body 20 pt from the left edge
        let p = status_pill(&Fake, "Waiting for you", false, &edge);
        assert!(p.rect.x >= -12.0 - 1e-9);
    }

    fn look() -> Appearance {
        Appearance::default()
    }

    /// S14a, U3-4: the pill's place is the question's random spot on the
    /// monitor the pointer was on. The companion, a model `point`, the
    /// pointer later on: none of them moves it.
    #[test]
    fn the_pill_keeps_clear_of_the_companion_and_its_spot_stays_random() {
        let mon = Rect::new(0.0, 0.0, 2560.0, 1440.0);
        let desk = [(mon, 1.5)];
        let s = 1.5;
        let size = |h: &ConfirmHome| confirm_pill(&Fake, "Press Return in Mail", true, look(), h.s, &h.bounds).rect;
        // The companion right in the middle of the random region.
        let avoid = Rect::new(1230.0, 560.0, 100.0 * s, 70.0 * s);
        let keep = PILL_KEEP * s;
        let mut spots = Vec::new();
        for _ in 0..400 {
            let (fx, fy) = super::super::model::random_place();
            let home = confirm_home(&desk, Some((Vec2::new(10.0, 10.0), fx, fy)));
            let r = size(&home);
            let clear = clear_of(home, r.w, r.h, avoid);
            let px =
                clear.to_px(confirm_pill(&Fake, "Press Return in Mail", true, look(), clear.s, &clear.bounds).rect);
            assert!(!px.inset(-keep + 1e-6, -keep + 1e-6).intersects(&avoid), "{px:?}");
            assert!(
                px.x >= mon.x && px.right() <= mon.right() && px.bottom() <= mon.bottom(),
                "{px:?}"
            );
            // Still the random middle: the room around the companion is enough.
            let (ox, oy) = ((clear.origin.x - mon.x) / mon.w, (clear.origin.y - mon.y) / mon.h);
            assert!(
                (PLACE_X.0 - 1e-9..=PLACE_X.1 + 1e-9).contains(&ox)
                    && (PLACE_Y.0 - 1e-9..=PLACE_Y.1 + 1e-9).contains(&oy),
                "{ox} {oy}"
            );
            if !home.pill_at(r.w, r.h).inset(-keep, -keep).intersects(&avoid) {
                assert_eq!(clear, home, "a clear spot is kept");
            }
            spots.push(clear.origin);
        }
        // Spread over what is left: above, below, left and right of the
        // companion, and no spot taken twice.
        let c = avoid.center();
        assert!(spots.iter().any(|p| p.y < avoid.y - 100.0) && spots.iter().any(|p| p.y > avoid.bottom()));
        assert!(spots.iter().any(|p| p.x < c.x - 400.0) && spots.iter().any(|p| p.x > c.x + 400.0));
        let distinct: std::collections::HashSet<(i64, i64)> = spots.iter().map(|p| (p.x as i64, p.y as i64)).collect();
        assert!(distinct.len() > 300, "{}", distinct.len());
        // A small monitor the companion fills: under it, never on it.
        let small = [(Rect::new(0.0, 0.0, 460.0, 260.0), 1.0)];
        let home = confirm_home(&small, Some((Vec2::new(1.0, 1.0), 0.5, 0.4)));
        let r = size(&home);
        let body = Rect::new(150.0, 60.0, 70.0, 50.0);
        let clear = clear_of(home, r.w, r.h, body);
        let px = clear.to_px(confirm_pill(&Fake, "Press Return in Mail", true, look(), clear.s, &clear.bounds).rect);
        assert!(
            !px.intersects(&body) && px.bottom() <= 260.0 && px.x >= 0.0 && px.right() <= 460.0,
            "{px:?}"
        );
    }

    #[test]
    fn the_confirmation_pill_stands_where_the_question_put_it() {
        let desk = [
            (Rect::new(-2560.0, 0.0, 2560.0, 1440.0), 1.0),
            (Rect::new(0.0, 0.0, 2560.0, 1440.0), 1.5),
            (Rect::new(-1265.0, 1440.0, 1920.0, 1080.0), 1.0),
        ];
        // The pointer on the left monitor: the pill is there.
        let home = confirm_home(&desk, Some((Vec2::new(-100.0, 700.0), 0.5, 0.4)));
        assert_eq!(home.s, 1.0);
        assert_eq!(home.origin, Vec2::new(-1280.0, 576.0));
        let a = confirm_pill(&Fake, "Press Return in Mail", true, look(), home.s, &home.bounds);
        let px = home.to_px(a.rect);
        assert!((px.center().x + 1280.0).abs() < 1e-9, "centred on the spot: {px:?}");
        // Not the top strip of the monitor (a browser's tabs and address bar).
        assert!(px.y >= 0.25 * 1440.0, "{px:?}");
        // A monitor list in another order changes nothing.
        let mut other = desk;
        other.swap(0, 2);
        assert_eq!(confirm_home(&other, Some((Vec2::new(-100.0, 700.0), 0.5, 0.4))), home);
        // Another spot for another question.
        assert_ne!(confirm_home(&desk, Some((Vec2::new(-100.0, 700.0), 0.3, 0.5))), home);
        // The pointer off every monitor: the primary one.
        assert_eq!(confirm_home(&desk, Some((Vec2::new(9e9, 9e9), 0.5, 0.4))).s, 1.5);
        // Never off the screen and never flipped at an edge.
        let narrow = [(Rect::new(0.0, 0.0, 800.0, 600.0), 1.0)];
        for fx in [0.0, 0.3, 0.7, 1.0] {
            let n = confirm_home(&narrow, Some((Vec2::new(1.0, 1.0), fx, 0.55)));
            for q in ["Send it?", &"x".repeat(200)] {
                let p = n.to_px(confirm_pill(&Fake, q, true, look(), n.s, &n.bounds).rect);
                assert!(
                    p.x >= 0.0 && p.right() <= 800.0 && p.y >= 0.0 && p.bottom() <= 600.0,
                    "{p:?}"
                );
            }
        }
        // No monitors at all (between display changes): still a place.
        assert!(confirm_home(&[], None).origin.x.is_finite());
    }

    #[test]
    fn confirm_parts_in_order_and_hit_rects() {
        assert_eq!((NO, YES), ("Don’t send", "Allow"), "UX-5: the pill’s two buttons");
        let c = confirm_pill(&Fake, "Press Return in Mail", true, look(), 1.0, &screen());
        assert_eq!(c.rect.h, pill::MIN_H);
        assert!(c.fits && !c.stacked);
        let (no, div) = (c.no.expect("Don’t send"), c.divider.expect("divider"));
        assert!(c.ring.right() < c.text.x);
        assert!(c.text.right() < div.x);
        assert!(div.right() < no.x && no.right() < c.yes.x);
        assert!(c.yes.right() <= c.rect.right());
        // The whole question's measured width, never less.
        assert!(c.text.w >= 20.0 * 7.0);
        // Bigger text, taller buttons, a taller pill.
        let xl = Appearance {
            size: super::super::theme::TextSize::XLarge,
            ..look()
        };
        let big = confirm_pill(&Fake, "Press Return in Mail", true, xl, 1.0, &screen());
        assert_eq!(big.yes.h, 44.0);
        assert_eq!(big.rect.h, 58.0);
    }

    /// Round 2 seam (S14a x N4/S17): a question whose whole text only the
    /// panel shows offers the panel on the pill, never Yes, however short
    /// its summary. Round 3: and the pill shows none of it.
    #[test]
    fn a_question_with_more_text_than_its_summary_sends_yes_to_the_panel() {
        let short = confirm_pill(&Fake, "type: 851 characters", false, look(), 1.0, &screen());
        assert!(!short.fits && short.no.is_none(), "{short:?}");
        assert_eq!(short.text.w, up(HANDOVER.len() as f64 * 7.0, 1.0));
        assert!(confirm_pill(&Fake, "type: 851 characters", true, look(), 1.0, &screen()).fits);
    }

    /// The pill shows the whole question on one line or hands over: a
    /// question too wide for the pill (or with a line break) is not cut, it
    /// is not there at all, and there is no Yes.
    #[test]
    fn a_question_that_does_not_fit_hands_over_to_the_panel() {
        // 620 pt less the ring, divider, both buttons and the gaps.
        let btn = |label: &str| up(label.chars().count() as f64 * 7.0, 1.0) + 2.0 * pill::BUTTON_PAD;
        let room = PILL_MAX_W
            - (pill::PAD_L + pill::RING + 4.0 * pill::GAP + pill::DIVIDER + btn(NO) + btn(YES) + pill::PAD_R);
        let mut last_fit = 0;
        for n in 1..120 {
            let c = confirm_pill(&Fake, &"a".repeat(n), true, look(), 1.0, &screen());
            if c.fits {
                assert!(c.text.w >= n as f64 * 7.0 && c.rect.w <= PILL_MAX_W, "{c:?}");
                assert_eq!(last_fit, n - 1, "fits, then never again");
                last_fit = n;
            } else {
                assert!(
                    c.no.is_none() && c.text.w == up(HANDOVER.len() as f64 * 7.0, 1.0),
                    "{c:?}"
                );
            }
        }
        assert!(
            (last_fit as f64 * 7.0 - room).abs() <= 8.0,
            "{last_fit} chars for {room} pt"
        );
        for q in ["Send this?\nAnd that.", "Send this?\u{2028}And that.", "Send\rthis?"] {
            assert!(!confirm_pill(&Fake, q, true, look(), 1.0, &screen()).fits, "{q:?}");
        }
        // A narrow monitor takes less: 400 pt at most.
        let narrow = Rect::new(-200.0, -300.0, 400.0, 600.0);
        let c = confirm_pill(&Fake, &"a".repeat(30), true, look(), 2.0, &narrow);
        assert!(!c.fits && c.rect.w <= 400.0 - 2.0 * PILL_EDGE, "{c:?}");
        // Narrower still: the handover stacks, its button whole and full width.
        let tiny = Rect::new(-120.0, -300.0, 240.0, 600.0);
        let c = confirm_pill(&Fake, "Send it?", true, look(), 2.0, &tiny);
        assert!(!c.fits && c.stacked && c.lines >= 2, "{c:?}");
        assert!(c.yes_text.x >= c.yes.x && c.yes_text.right() <= c.yes.right(), "{c:?}");
        for r in [c.ring, c.text, c.yes] {
            assert!(r.x >= c.rect.x && r.right() <= c.rect.right() + 1e-9, "{r:?} in {c:?}");
            assert!(
                r.y >= c.rect.y && r.bottom() <= c.rect.bottom() + 1e-9,
                "{r:?} in {c:?}"
            );
        }
        assert!(c.rect.x >= tiny.x && c.rect.right() <= tiny.right());
    }

    /// Listening: the capsule right of the companion, the words under it,
    /// both clear of the body; near the right edge it falls back.
    #[test]
    fn listening_puts_the_capsule_beside_and_the_words_under_it() {
        let (p, b) = listening(&Fake, "Listening", Some("forward the March invoice"), &screen(), 30.0).expect("room");
        let b = b.expect("the words");
        assert!(p.wave && p.rect.x == 30.0 && b.body.x == 30.0);
        assert!(b.body.y >= p.rect.bottom() && b.text.w >= 25.0 * 7.0);
        assert!(
            listening(&Fake, "Listening", None, &screen(), 30.0)
                .unwrap()
                .1
                .is_none()
        );
        let near = Rect::new(-1000.0, -500.0, 1100.0, 1000.0); // 100 pt to the right edge
        assert!(listening(&Fake, "Listening", Some("forward the March invoice"), &near, 30.0).is_none());
    }

    #[test]
    fn bubble_flips_near_the_right_edge_and_wraps() {
        let b = bubble(&Fake, "Hello", &screen(), false);
        assert!(b.tail_left && b.rect.x == 16.0);
        let near = Rect::new(-1000.0, -500.0, 1100.0, 1000.0); // 100 pt to the right edge
        let f = bubble(&Fake, "Hello", &near, false);
        assert!(!f.tail_left && f.rect.right() == -16.0);
        let long = bubble(&Fake, &"word ".repeat(80), &screen(), false);
        assert!(long.body.w <= size::BUBBLE_MAX_W + 3.0);
        assert_eq!(long.text.h, 64.0, "four lines at most");
    }

    /// UX-3b: the compact top pill is top-centre, 240..320 DIP wide, one
    /// line, with Stop on its right and every part inside the capsule.
    #[test]
    fn the_top_pill_is_compact_top_centre_with_stop() {
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        for (label, wave) in [
            ("Listening", true),
            ("Working", false),
            ("Waiting for you", false),
            ("Paused", false),
            ("Opening the quarterly report in Excel", false),
        ] {
            let p = top_pill(&Fake, label, wave, &bounds, 1.0);
            assert!(p.rect.w >= TOP_MIN_W && p.rect.w <= TOP_MAX_W, "{label}: {:?}", p.rect);
            assert!(
                (p.rect.center().x - bounds.center().x).abs() < 1e-9,
                "{label}: {:?}",
                p.rect
            );
            assert_eq!(p.rect.y, TOP_Y);
            assert_eq!(p.rect.h, TOP_HEIGHT);
            assert_eq!(p.wave, wave);
            assert!(p.dot.0 > p.rect.x && p.text.x > p.dot.0);
            assert!(
                p.text.right() <= p.stop.x - TOP_STOP_GAP + 1e-9,
                "{label}: {:?} {:?}",
                p.text,
                p.stop
            );
            assert!(p.stop.right() <= p.rect.right(), "{label}");
            assert!(p.stop.x >= p.rect.x && p.stop_text.x >= p.stop.x && p.stop_text.right() <= p.stop.right() + 1e-9);
            assert_eq!(p.stop_text.y.round(), (p.stop.center().y - p.stop_text.h / 2.0).round());
            assert!(p.text.x >= p.rect.x && p.text.right() <= p.stop.x);
        }
        // A narrow monitor keeps the pill inside it and the Stop button whole.
        let narrow = Rect::new(0.0, 0.0, 360.0, 640.0);
        let p = top_pill(&Fake, "Waiting for you", false, &narrow, 1.0);
        assert!(
            p.rect.x >= TOP_EDGE && p.rect.right() <= narrow.right() - TOP_EDGE,
            "{:?}",
            p.rect
        );
        assert!(p.stop.right() <= p.rect.right() && p.stop.w >= TOP_STOP_MIN_W);
        // At 2x the geometry stays in DIPs (the pixel rounding differs by
        // less than a point).
        let hi = top_pill(&Fake, "Working", false, &bounds, 2.0);
        let lo = top_pill(&Fake, "Working", false, &bounds, 1.0);
        assert!((hi.rect.w - lo.rect.w).abs() <= 1.0, "{:?} {:?}", hi.rect, lo.rect);
        assert!((hi.rect.center().x - bounds.center().x).abs() < 1e-9);
        assert!((hi.stop.w - lo.stop.w).abs() <= 1.0);
    }

    /// S14d: the model's words carry the model's mark; drawings near the
    /// waiting pill are hidden.
    #[test]
    fn a_say_bubble_is_marked_and_drawings_keep_clear_of_the_pill() {
        let plain = bubble(&Fake, "Hi", &screen(), false);
        let said = bubble(&Fake, "Hi", &screen(), true);
        assert_eq!(said.body.h, plain.body.h + MARK_H);
        assert!(said.text.y >= said.body.y + MARK_H);
        assert!(said.body.w >= MODEL_MARK.len() as f64 * 7.0, "the mark fits: {said:?}");
        let pill = Rect::new(1000.0, 96.0, 500.0, 51.0);
        assert!(
            near_pill(&Rect::new(1100.0, 200.0, 50.0, 20.0), &pill, 1.5),
            "just under the pill"
        );
        assert!(near_pill(&Rect::new(700.0, 0.0, 30.0, 30.0), &pill, 1.5), "beside it");
        assert!(
            !near_pill(&Rect::new(1100.0, 900.0, 50.0, 20.0), &pill, 1.5),
            "far below"
        );
    }
}
