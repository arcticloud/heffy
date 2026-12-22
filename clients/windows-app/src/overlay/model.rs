//! State of the companion and everything around it (port of macOS
//! `BuddyModel.swift`): pose, flight, follow spring, bubble timing,
//! confirmation countdown and its click rules, drawings. Pure: the window
//! layer feeds it commands, the pointer and the clock, then renders it.

use super::anim::{self, Flight, Rect, Vec2, polyline, spring_step};
use super::draw::{self, Board, Parsed};
use super::theme::{Appearance, buddy};
use crate::companion::{self, Companion};
use crate::contracts::{BuddyState, OverlayCmd, UiAction};

/// The confirmation pill fades in over `FADE_IN` seconds; it counts as shown
/// only once that is over.
pub const FADE_IN: f64 = 0.24;
/// No click counts in the first `SETTLE` seconds after the pill is fully
/// shown (S14a): an input already on its way (a click the person was about
/// to make where the pill appears, a key from the agent's own typing)
/// cannot answer it, and the person has time to read it.
pub const SETTLE: f64 = 1.0;
/// From the request to the first click that can count.
pub const ANSWER_AFTER: f64 = FADE_IN + SETTLE;
/// U3-4: after the settle the pointer must have been at least this far
/// (points) from the pill once, then come onto Yes by the mouse ...
pub const AWAY_PT: f64 = 40.0;
/// The engine moves, presses and scrolls no closer than this to a waiting
/// pill (points).
pub const PILL_GUARD_PT: f64 = 60.0;
/// ... and rest on it this long before a press counts.
pub const DWELL: f64 = 0.4;
/// Hovering the pill pauses its countdown, at most this long in all.
pub const MAX_PAUSE: f64 = 30.0;
/// The longest bubble text, in characters: a reply or transcript the
/// model makes as long as it likes is cut with an ellipsis (a say keeps its
/// start, a transcript its newest words).
pub const MAX_BUBBLE_CHARS: usize = 600;
/// The longest status-pill text and confirmation summary.
pub const MAX_LABEL_CHARS: usize = 80;
pub const MAX_SUMMARY_CHARS: usize = 600;
/// The top status pill lingers this long after a task finishes, then goes.
pub const TOP_LINGER: f64 = 2.0;
/// Fade-in and fade-out of the top status pill, seconds.
pub const TOP_FADE: f64 = 0.18;

/// `text` cut to `max` characters with an ellipsis: its start, or with
/// `tail` its end.
pub fn cap_text(text: &str, max: usize, tail: bool) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_string();
    }
    let keep = max.saturating_sub(1);
    if tail {
        let s: String = text.chars().skip(n - keep).collect();
        format!("\u{2026}{}", s.trim_start())
    } else {
        let s: String = text.chars().take(keep).collect();
        format!("{}\u{2026}", s.trim_end())
    }
}

/// A random spot in a monitor's middle for the pill: 30 to 70 % across, 30
/// to 55 % down. Different for every question (U3-4).
pub fn random_place() -> (f64, f64) {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    let r = h.finish();
    let unit = |bits: u64| (bits & 0xffff) as f64 / 65535.0;
    let (x, y) = (super::layout::PLACE_X, super::layout::PLACE_Y);
    (x.0 + (x.1 - x.0) * unit(r), y.0 + (y.1 - y.0) * unit(r >> 16))
}

/// A landing settles for this long, tilting this many degrees past level.
pub const SETTLE_TIME: f64 = 0.5;
pub const LAND_OVERSHOOT: f64 = 4.0;

/// How long a point stays when no task is running.
pub const POINT_HOLD: f64 = 6.0;
/// Leave enough time to see what the companion touched before it goes home.
const ARRIVAL_HOLD: f64 = 1.2;
/// A transcript stays this long after its last update, then fades.
pub const TRANSCRIPT_LIFE: f64 = 6.0;
pub const FADE: f64 = 0.4;

#[derive(Clone, Debug, PartialEq)]
pub struct Bubble {
    pub text: String,
    pub say: bool,
    pub start: f64,
}

impl Bubble {
    fn typed(&self) -> f64 {
        if self.say {
            (0.022 * self.text.chars().count() as f64).min(0.9)
        } else {
            0.0
        }
    }
    fn fade_start(&self) -> f64 {
        if self.say {
            let words = self.text.split_whitespace().count() as f64;
            self.start + self.typed() + 3.0 + 0.04 * words
        } else {
            self.start + TRANSCRIPT_LIFE
        }
    }
    /// Characters shown at `t` (a say types on, 22 ms a character, 0.9 s at most).
    pub fn visible_chars(&self, t: f64) -> usize {
        let n = self.text.chars().count();
        if !self.say {
            return n;
        }
        let per = 0.022f64.min(0.9 / n.max(1) as f64);
        (((t - self.start) / per).max(0.0) as usize).min(n)
    }
    pub fn opacity(&self, t: f64) -> f64 {
        let k_in = ((t - self.start) / 0.15).clamp(0.0, 1.0);
        let f = self.fade_start();
        let k_out = if t < f { 1.0 } else { (1.0 - (t - f) / FADE).max(0.0) };
        k_in * k_out
    }
    pub fn expired(&self, t: f64) -> bool {
        t >= self.fade_start() + FADE
    }
    fn animating(&self, t: f64) -> bool {
        t < self.start + self.typed().max(0.15) || t >= self.fade_start()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub id: String,
    pub summary: String,
    pub total: f64,
    pub start: f64,
    pub paused_for: f64,
    pub hover_start: Option<f64>,
    /// When the pointer came onto Yes by the mouse after the settle, having
    /// been away first; None while it is off Yes (S14a, U3-4).
    pub yes_entered: Option<f64>,
    /// The settle runs from here: the end of the fade-in, or the last press
    /// that came too early (the second press of a double click restarts it
    /// again, so it never counts: U3-4).
    pub settle_from: f64,
    /// The pointer was [`AWAY_PT`] or more from the pill after the settle,
    /// moved by the mouse.
    pub away: bool,
    /// Where the pill stands: the pointer when the question came (its
    /// monitor) and a random spot in that monitor's middle (fractions of
    /// its width and height), so no page can say where Yes will be.
    pub place: (Vec2, f64, f64),
    /// What the companion covers (global px) where it rests while the
    /// question waits; the pill keeps clear of it. None while it is hidden.
    pub avoid: Option<Rect>,
    /// The question has more text than the summary, shown only in the
    /// panel: the pill offers the panel, never Yes.
    pub more: bool,
}

impl Confirm {
    /// When the fade-in ends.
    pub fn shown_at(&self) -> f64 {
        self.start + FADE_IN
    }
    /// No click counts before this.
    pub fn settled_at(&self) -> f64 {
        self.settle_from + SETTLE
    }
    /// A press on Yes at `t` would count (U3-4): settled; after the settle
    /// the pointer was away from the pill, came onto Yes moved by the mouse
    /// (not a program) and rested there [`DWELL`].
    pub fn yes_armed(&self, t: f64) -> bool {
        t >= self.settled_at()
            && self.away
            && self
                .yes_entered
                .is_some_and(|e| e >= self.settled_at() && e <= t && t - e >= DWELL)
    }
    /// Seconds left; hovering the pill pauses the countdown, at most
    /// [`MAX_PAUSE`] in all.
    pub fn remaining(&self, t: f64) -> f64 {
        let paused = (self.paused_for + self.hover_start.map_or(0.0, |h| t - h)).min(MAX_PAUSE);
        (self.total - (t - self.start - paused)).max(0.0)
    }
    pub fn hovering(&self) -> bool {
        self.hover_start.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Trace {
    points: Vec<Vec2>,
    start: f64,
    duration: f64,
}

/// Which confirmation button a click hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmButton {
    Yes,
    No,
    /// In Yes's place when the summary does not fit the pill: opens the
    /// panel, where the full text and Yes are (S14b).
    Panel,
}

/// Which part of the compact top status pill a click hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopButton {
    /// Opening the panel.
    Body,
    /// Stop the current task and hide the pill.
    Stop,
}

/// The compact status pill at the top centre: Listening, Working, Waiting
/// or Paused, with Stop. It stays a short moment after a task ends and is
/// hidden while a confirmation pill asks the question.
#[derive(Clone, Debug, PartialEq)]
pub struct TopStatus {
    pub state: BuddyState,
    pub label: String,
    pub start: f64,
    pub hide_at: Option<f64>,
    pub dismissed: bool,
    /// The status is active (one of the four pill states), not lingering.
    pub live: bool,
}

impl Default for TopStatus {
    fn default() -> Self {
        TopStatus {
            state: BuddyState::Idle,
            label: String::new(),
            start: 0.0,
            hide_at: None,
            dismissed: false,
            live: false,
        }
    }
}

/// States that show the compact top status pill.
pub fn top_state(s: BuddyState) -> bool {
    matches!(
        s,
        BuddyState::Listening | BuddyState::Working | BuddyState::Waiting | BuddyState::Paused
    )
}

pub struct Model {
    pub state: BuddyState,
    pub label: String,
    pub visible: bool,
    pub follow: bool,
    /// The tip's resting position in global physical pixels.
    pub home: Vec2,
    home_scale: f64,
    pointer_scale: Option<f64>,
    /// Tip (hotspot) in global physical pixels.
    pub tip: Vec2,
    pub tilt: f64,
    pub pose_scale: f64,
    /// The companion drawn (a built-in asset).
    pub companion: &'static Companion,
    /// The question pill's text size and font (Settings > Appearance).
    pub look: Appearance,
    /// Horizontal mirror of the drawing, -1..1: a companion flying against
    /// the way it points turns over (through 0, like a sheet of paper).
    pub flip: f64,
    /// Horizontal error shake, points.
    pub shake: f64,
    /// Newest first: point, diameter (pt), opacity.
    pub trail: Vec<(Vec2, f64, f64)>,
    pub mic_level: f64,
    /// Wake-word listening is on: a faint slow ring shows it while idle.
    pub wake_on: bool,
    pub talk_open: bool,
    pub bubble: Option<Bubble>,
    pub confirm: Option<Confirm>,
    /// The compact top status pill's own state (UX-3b).
    pub top: TopStatus,
    /// Where the next pill stands (fractions), instead of a random spot:
    /// tests and the demo.
    pub fixed_place: Option<(f64, f64)>,
    pub ripple: Option<(Vec2, f64)>,
    pub burst_start: Option<f64>,
    pub board: Board,
    pub time: f64,
    /// Replies for the controller (confirmation answers), drained by the window layer.
    pub outbox: Vec<UiAction>,
    /// Refusals and notes for the log.
    pub log: Vec<String>,
    velocity: Vec2,
    flight: Option<Flight>,
    flight_ripples: bool,
    hold_until: Option<f64>,
    away: bool,
    return_requested: bool,
    last_arrival: Option<f64>,
    trace: Option<Trace>,
    mic_raw: f64,
    last_advance: f64,
    last_state_change: f64,
    /// 1, or -1 while it flies mirrored.
    facing: f64,
    /// A landing's settle: when it touched down.
    settle: Option<f64>,
    error_start: Option<f64>,
    state_reset: Option<f64>,
    placed: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

impl Model {
    pub fn new() -> Model {
        Model {
            state: BuddyState::Idle,
            label: String::new(),
            visible: true,
            follow: false,
            home: Vec2::default(),
            home_scale: 1.0,
            pointer_scale: None,
            tip: Vec2::default(),
            tilt: 0.0,
            pose_scale: 1.0,
            companion: companion::by_id(companion::DEFAULT_ID),
            look: Appearance::default(),
            flip: 1.0,
            shake: 0.0,
            trail: Vec::new(),
            mic_level: 0.0,
            wake_on: false,
            talk_open: false,
            bubble: None,
            confirm: None,
            top: TopStatus::default(),
            fixed_place: None,
            ripple: None,
            burst_start: None,
            board: Board::default(),
            time: 0.0,
            outbox: Vec::new(),
            log: Vec::new(),
            velocity: Vec2::default(),
            flight: None,
            flight_ripples: true,
            hold_until: None,
            away: false,
            return_requested: false,
            last_arrival: None,
            trace: None,
            mic_raw: 0.0,
            last_advance: 0.0,
            last_state_change: 0.0,
            facing: 1.0,
            settle: None,
            error_start: None,
            state_reset: None,
            placed: false,
        }
    }

    pub fn rest(pointer: Vec2, scale: f64) -> Vec2 {
        Vec2::new(
            pointer.x + buddy::REST_OFFSET.0 * scale,
            pointer.y + buddy::REST_OFFSET.1 * scale,
        )
    }

    pub fn set_home(&mut self, tip: Vec2, scale: f64) {
        self.home = tip;
        self.home_scale = scale;
    }

    pub(super) fn set_pointer_scale(&mut self, scale: f64) {
        self.pointer_scale = Some(scale);
    }

    fn resting(&self, pointer: Vec2, scale: f64) -> Vec2 {
        if self.follow {
            Self::rest(pointer, self.pointer_scale.unwrap_or(scale))
        } else {
            self.home
        }
    }

    pub fn at_home(&self) -> bool {
        !self.follow && self.tip == self.home && self.flight.is_none()
    }

    /// One command from the controller. `scale` = px per pt where the
    /// companion is now.
    pub fn apply(&mut self, cmd: OverlayCmd, now: f64, pointer: Vec2, scale: f64) {
        self.place_once(pointer, scale);
        match cmd {
            OverlayCmd::State { state, text } => self.set_state(state, text, now),
            OverlayCmd::MicLevel { level } => {
                self.mic_raw = if level.is_finite() {
                    (level as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
            OverlayCmd::Say { text } => self.bubble(text, true, now),
            OverlayCmd::Transcript { text } => self.bubble(text, false, now),
            OverlayCmd::Point { x, y } if !anim::sane(Vec2::new(x, y)) => {
                self.log.push("point refused: not a screen position".into());
            }
            OverlayCmd::Point { x, y } => self.act_at(Vec2::new(x, y), now, scale, true, false),
            OverlayCmd::Act { .. } => {} // The window layer supplies the target.
            OverlayCmd::Rest { follow } => {
                let changed = self.follow != follow;
                self.follow = follow;
                self.hold_until = None;
                self.trace = None;
                self.return_requested |= changed || self.away;
                self.update_rest(pointer, scale, now);
            }
            OverlayCmd::Ink { event } => match draw::from_ink(&event) {
                Ok((parsed, life)) => self.draw(parsed, None, now, life, scale),
                Err(e) => self.log.push(format!("ink.draw refused: {e}")),
            },
            OverlayCmd::Draw { command } => match draw::line_of(&command) {
                Some((line, rect)) => match draw::parse_line(&line) {
                    Ok(parsed) => self.draw(parsed, rect, now, draw::limits::LIFE, scale),
                    Err(e) => self.log.push(format!("draw refused: {e}")),
                },
                None => self.log.push("draw refused: no line".into()),
            },
            OverlayCmd::Clear => {
                self.board.clear();
                self.trace = None;
                if self.follow {
                    self.hold_until = None;
                }
            }
            OverlayCmd::Confirm {
                id,
                summary,
                seconds,
                more,
            } => {
                let seconds = if seconds.is_finite() {
                    seconds.clamp(1.0, 3600.0)
                } else {
                    12.0
                };
                let (fx, fy) = self.fixed_place.unwrap_or_else(random_place);
                let shown = heffy_client_core::safety::shown_text(&summary);
                // A summary cut to fit the overlay is not the whole question:
                // the pill hands it to the panel (S14b).
                let more = more || shown.chars().count() > MAX_SUMMARY_CHARS;
                self.confirm = Some(Confirm {
                    id,
                    summary: cap_text(&shown, MAX_SUMMARY_CHARS, false),
                    total: seconds,
                    start: now,
                    paused_for: 0.0,
                    hover_start: None,
                    yes_entered: None,
                    settle_from: now + FADE_IN,
                    away: false,
                    place: (
                        if self.visible && self.at_home() {
                            self.home
                        } else {
                            pointer
                        },
                        fx,
                        fy,
                    ),
                    avoid: self
                        .visible
                        .then(|| self.rest_extent(if self.at_home() { self.home_scale } else { scale })),
                    more,
                });
                self.set_state(BuddyState::Waiting, None, now);
            }
            OverlayCmd::ConfirmDone { id } => {
                if self.confirm.as_ref().is_some_and(|c| c.id == id) {
                    self.confirm = None;
                }
            }
            OverlayCmd::Show { visible } => self.visible = visible,
            OverlayCmd::Wake { on } => self.wake_on = on,
            OverlayCmd::Talk { open } => {
                self.talk_open = open;
                self.update_top(self.state, now);
            }
            OverlayCmd::Companion { id } => {
                self.companion = companion::by_id(&id);
                // The new one starts its state from the beginning (a picker
                // that changes it shows its entrance at once).
                self.last_state_change = now;
            }
            OverlayCmd::Appearance { text_size, font } => self.look = Appearance::of(&text_size, &font),
            OverlayCmd::VisibleToCapture { .. } => {}
        }
    }

    fn place_once(&mut self, pointer: Vec2, scale: f64) {
        if !self.placed {
            self.placed = true;
            self.tip = self.resting(pointer, scale);
        }
    }

    pub(super) fn act(&mut self, target: Vec2, now: f64, pointer: Vec2, scale: f64, ripple: bool, same_window: bool) {
        self.place_once(pointer, scale);
        self.act_at(target, now, scale, ripple, same_window);
    }

    fn act_at(&mut self, target: Vec2, now: f64, scale: f64, ripple: bool, same_window: bool) {
        if self.confirm.is_some() || !anim::sane(target) {
            return;
        }
        self.return_requested = false;
        if same_window && self.away {
            if self.flight.is_some() {
                self.flight_ripples |= ripple;
            } else if ripple && self.ripple.is_none() {
                self.ripple = Some((self.tip, now));
                self.last_arrival = Some(now);
            }
        } else {
            self.trace = None;
            self.fly(target, now, scale, ripple);
            self.away = true;
            self.last_arrival = None;
        }
        self.hold_until = Some(self.flight.map_or(now, |f| f.end_time()) + POINT_HOLD);
    }

    fn task_running(&self) -> bool {
        matches!(
            self.state,
            BuddyState::Thinking | BuddyState::Working | BuddyState::Waiting
        )
    }

    fn return_due(&self) -> Option<f64> {
        if !self.return_requested || self.confirm.is_some() {
            return None;
        }
        if self.follow || !self.away {
            return Some(self.time);
        }
        self.flight
            .is_none()
            .then(|| self.last_arrival.map_or(self.time, |t| t + ARRIVAL_HOLD))
    }

    fn update_rest(&mut self, pointer: Vec2, scale: f64, now: f64) {
        if self.hold_until.is_some_and(|h| now >= h) {
            self.hold_until = None;
            self.velocity = Vec2::default();
            if !self.follow && !self.task_running() {
                self.return_requested = true;
            }
        }
        let resting = self.resting(pointer, scale);
        let home_moved = !self.follow && !self.away && self.rest_point() != resting;
        if self.confirm.is_none() && (home_moved || self.return_due().is_some_and(|t| now >= t)) {
            self.away = false;
            self.return_requested = false;
            if self.rest_point() != resting {
                self.fly(resting, now, scale, false);
            }
        }
    }

    pub fn set_state(&mut self, s: BuddyState, text: Option<String>, now: f64) {
        let changed = s != self.state;
        self.state = s;
        self.label = text
            .filter(|t| !t.trim().is_empty())
            .map(|t| cap_text(t.trim(), MAX_LABEL_CHARS, false))
            .unwrap_or_else(|| s.word().to_string());
        if changed {
            self.last_state_change = now;
        }
        self.error_start = (s == BuddyState::Error).then_some(now);
        if s == BuddyState::Done {
            self.burst_start = Some(now);
        }
        self.state_reset = if s == BuddyState::Idle && !self.label.is_empty() {
            Some(now + 3.0)
        } else {
            matches!(s, BuddyState::Error | BuddyState::Done).then_some(now + 4.0)
        };
        self.update_top(s, now);
    }

    /// Keep the compact top pill in step with the companion's state.
    fn update_top(&mut self, s: BuddyState, now: f64) {
        if top_state(s) || (self.talk_open && s == BuddyState::Thinking) {
            // Stop hides the pill until a new task starts (Listening or
            // Working); a Stopped/Paused notice right after Stop stays hidden.
            let resume = self.top.dismissed && matches!(s, BuddyState::Listening | BuddyState::Working);
            if resume {
                self.top.dismissed = false;
                self.top.start = now;
            } else if !self.top.live {
                self.top.start = now;
            }
            self.top.state = s;
            self.top.label = self.label.clone();
            self.top.hide_at = None;
            self.top.live = true;
        } else if s == BuddyState::Idle && !self.label.is_empty() {
            self.top.live = false;
            self.top.state = s;
            self.top.label = self.label.clone();
            self.top.hide_at = Some(now + 3.0);
        } else if self.top.live {
            self.top.live = false;
            self.top.hide_at = Some(now + TOP_LINGER);
            if !self.label.is_empty() {
                self.top.state = s;
                self.top.label = self.label.clone();
            } else {
                self.top.state = BuddyState::Done;
                self.top.label = BuddyState::Done.word().to_string();
            }
        } else if self.top.hide_at.is_some_and(|h| now < h) && !self.label.is_empty() {
            // Still lingering: show the latest words, keep the deadline.
            self.top.state = s;
            self.top.label = self.label.clone();
        }
    }

    /// Whether the compact top status pill is on screen at `now`. It is
    /// hidden while a confirmation pill waits (no duplicate question).
    pub fn top_visible(&self, now: f64) -> bool {
        if self.confirm.is_some() || self.top.dismissed {
            return false;
        }
        self.top.live || self.top.hide_at.is_some_and(|h| now < h)
    }

    /// Opacity of the compact top status pill at `now` (fade in and out).
    pub fn top_alpha(&self, now: f64) -> f64 {
        if !self.top_visible(now) {
            return 0.0;
        }
        let a = ((now - self.top.start) / TOP_FADE).clamp(0.0, 1.0);
        self.top
            .hide_at
            .map_or(a, |h| a.min(((h - now) / TOP_FADE).clamp(0.0, 1.0)))
    }

    pub fn top_shown_state(&self) -> BuddyState {
        self.top.state
    }

    pub fn top_shown_label(&self) -> &str {
        &self.top.label
    }

    /// A click on the compact top pill: its body opens the panel, Stop
    /// stops the task and hides the pill at once.
    pub fn click_top(&mut self, button: TopButton, now: f64) -> Option<UiAction> {
        if !self.top_visible(now) {
            return None;
        }
        match button {
            TopButton::Body => Some(UiAction::OpenPanel),
            TopButton::Stop => {
                self.top.dismissed = true;
                self.top.live = false;
                self.top.hide_at = None;
                self.log.push("top pill: stop".into());
                Some(UiAction::Stop)
            }
        }
    }

    fn bubble(&mut self, text: String, say: bool, now: f64) {
        let text = cap_text(text.trim(), MAX_BUBBLE_CHARS, !say);
        if text.is_empty() {
            if !say {
                self.bubble = None;
            }
            return;
        }
        // A transcript that grows does not fade in again; its life restarts.
        let continuing = !say && self.bubble.as_ref().is_some_and(|b| !b.say && b.opacity(now) > 0.5);
        let start = if continuing { now - 0.15 } else { now };
        self.bubble = Some(Bubble { text, say, start });
    }

    fn draw(&mut self, parsed: Parsed, rect: Option<Rect>, now: f64, life: f64, scale: f64) {
        let mut at = now;
        if self.follow
            && let Parsed::Draw(spec) = &parsed
        {
            if spec.shape().is_ink() {
                if let Ok(place) = draw::place(spec, rect) {
                    let speed = spec.speed.unwrap_or(700) as f64;
                    let dur = polyline::duration(&place.points, speed);
                    at = now + self.trace(place.points, dur, now, scale);
                }
            }
        }
        if let Err(e) = self.board.apply(parsed, rect, at, life) {
            self.log.push(format!("draw refused: {e}"));
        }
    }

    /// Fly to the start of `points`, then move along them for `duration`
    /// seconds like a hand holding the pen. Returns seconds until the ink starts.
    fn trace(&mut self, points: Vec<Vec2>, duration: f64, now: f64, scale: f64) -> f64 {
        let Some(first) = points.first().copied() else {
            return 0.0;
        };
        if self.confirm.is_some() {
            // The companion stays clear of the question (the ink still shows).
            return 0.0;
        }
        self.fly(first, now, scale, false);
        self.away = true;
        let begin = self.flight.map_or(now, |f| f.end_time()) + 0.05;
        self.trace = Some(Trace {
            points,
            start: begin,
            duration,
        });
        self.hold_until = Some(begin + duration + 1.5);
        begin - now
    }

    pub fn fly(&mut self, target: Vec2, now: f64, scale: f64, ripple: bool) {
        if self.confirm.is_some() {
            // While a question waits the companion stays where it was when
            // it came, clear of the pill (the pill was placed around it).
            self.log.push("flight held: a question waits".into());
            return;
        }
        if !anim::sane(target) {
            self.log.push("flight refused: not a screen position".into());
            return;
        }
        if !anim::sane(self.tip) {
            self.tip = target;
            self.velocity = Vec2::new(0.0, 0.0);
        }
        self.hold_until = None;
        self.flight_ripples = ripple;
        self.flight = Some(Flight::plan(self.tip, target, now, scale));
        // Flying against the way it points, it turns over and flies nose first.
        let d = target.sub(self.tip);
        let points_right = self.companion.heading.to_radians().cos() > 0.0;
        self.facing = if d.x.abs() > 0.3 * d.len() && d.len() > 1.0 && (d.x > 0.0) != points_right {
            -1.0
        } else {
            1.0
        };
    }

    /// Where the companion comes to rest: the end of the path it traces or
    /// the flight it is on, else where it is.
    pub fn rest_point(&self) -> Vec2 {
        if let Some(p) = self.trace.as_ref().and_then(|t| t.points.last()) {
            return *p;
        }
        self.flight.map_or(self.tip, |f| f.end)
    }

    /// What every drawing of the companion covers at [`Self::rest_point`],
    /// global px at `scale` px per pt.
    pub fn rest_extent(&self, scale: f64) -> Rect {
        let extent = self.tip_extent(scale);
        let p = self.rest_point();
        extent.offset(p.x, p.y)
    }

    /// Bounds relative to the tip, at the given monitor's scale.
    pub fn tip_extent(&self, scale: f64) -> Rect {
        let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let (l, t, r, b) = self.companion.extent();
        Rect::new(l * s, t * s, (r - l) * s, (b - t) * s)
    }

    /// Where the hotspot points, degrees, mirrored while it flies mirrored.
    pub fn heading(&self) -> f64 {
        let h = self.companion.heading;
        if self.facing < 0.0 { 180.0 - h } else { h }
    }

    /// Seconds since the state began (the companion's motion clock).
    pub fn state_age(&self, now: f64) -> f64 {
        (now - self.last_state_change).max(0.0)
    }

    /// The asset key of the drawing shown now.
    pub fn art_key(&self) -> &'static str {
        companion::state_key(self.state, self.wake_on)
    }

    /// The pointer entered or left the confirmation pill.
    pub fn hover_confirm(&mut self, inside: bool, now: f64) {
        let Some(c) = self.confirm.as_mut() else { return };
        if inside && c.hover_start.is_none() {
            c.hover_start = Some(now);
        }
        if !inside {
            if let Some(h) = c.hover_start.take() {
                c.paused_for += now - h;
            }
        }
    }

    /// Where the pointer is now (U3-4): on which button, whether it is
    /// [`AWAY_PT`] or more from the pill (`far`), whether the mouse put it
    /// there (`real`: the click witness saw a real move to this point), and
    /// whether a program moved the pointer since the last call (`tainted`).
    /// A program's move disarms Yes until the pointer goes away again.
    pub fn pointer(&mut self, button: Option<ConfirmButton>, far: bool, real: bool, tainted: bool, now: f64) {
        let Some(c) = self.confirm.as_mut() else { return };
        if tainted {
            if c.away || c.yes_entered.is_some() {
                self.log.push(format!(
                    "confirmation {}: a program moved the pointer; Yes disarmed",
                    c.id
                ));
            }
            c.away = false;
            c.yes_entered = None;
            return;
        }
        let settled = now >= c.settled_at();
        if far && real && settled {
            c.away = true;
        }
        if button == Some(ConfirmButton::Yes) {
            if c.yes_entered.is_none() && c.away && real && settled {
                c.yes_entered = Some(now);
            }
        } else {
            c.yes_entered = None;
        }
    }

    /// Kept for the demo and the tests: the mouse on `button`.
    pub fn hover_button(&mut self, button: Option<ConfirmButton>, now: f64) {
        self.pointer(button, button.is_none(), true, false, now);
    }

    /// A click on a confirmation button, `now` = when it was pressed.
    /// Injected input (posted by a program, SendInput) is reported as such
    /// and the pill stays: the controller ignores those, the agent cannot
    /// answer its own question. A click before the pill was fully shown and
    /// settled does not count at all, nor a Yes the pointer was already on
    /// when the pill appeared.
    pub fn click_confirm(&mut self, button: ConfirmButton, injected: bool, now: f64) -> Option<UiAction> {
        let c = self.confirm.as_ref()?;
        if button == ConfirmButton::Panel {
            // Opens the panel; the question keeps waiting. A program's click
            // does nothing.
            return (!injected).then_some(UiAction::OpenPanel);
        }
        let ok = button == ConfirmButton::Yes;
        if injected {
            self.log.push(format!("confirmation {}: injected click ignored", c.id));
            return Some(UiAction::ConfirmReply {
                id: c.id.clone(),
                ok,
                injected: true,
            });
        }
        if now < c.settled_at() || ok && !c.yes_armed(now) {
            // Too early, or Yes not armed: the press does not count and the
            // settle starts again, so a double click's second press does
            // not count either (U3-4).
            let why = if now < c.settled_at() {
                "before the pill settled"
            } else {
                "before Yes was armed"
            };
            self.log.push(format!(
                "confirmation {}: click {:.2} s after the pill appeared ignored ({why}); the settle restarts",
                c.id,
                now - c.start
            ));
            if let Some(c) = self.confirm.as_mut() {
                c.settle_from = now;
                c.away = false;
                c.yes_entered = None;
            }
            return None;
        }
        let id = c.id.clone();
        self.confirm = None;
        Some(UiAction::ConfirmReply {
            id,
            ok,
            injected: false,
        })
    }

    /// One frame. `scale` = px per pt at the tip.
    pub fn advance(&mut self, pointer: Vec2, scale: f64, now: f64) {
        self.place_once(pointer, scale);
        // A bad position goes back to rest.
        if !anim::sane(self.tip) || !self.velocity.x.is_finite() || !self.velocity.y.is_finite() {
            self.tip = self.resting(pointer, scale);
            self.velocity = Vec2::new(0.0, 0.0);
            self.flight = None;
            self.trace = None;
            self.away = false;
            self.return_requested = false;
            self.hold_until = None;
        }
        let dt = if self.last_advance == 0.0 {
            1.0 / 60.0
        } else {
            (now - self.last_advance).clamp(0.0, 0.05)
        };
        self.last_advance = now;
        self.time = now;
        self.update_rest(pointer, scale, now);
        // Mic level: 40 ms attack, 180 ms release.
        let tau = if self.mic_raw > self.mic_level { 0.04 } else { 0.18 };
        self.mic_level += (self.mic_raw - self.mic_level) * (1.0 - (-dt / tau).exp());
        if (self.mic_level - self.mic_raw).abs() < 0.002 {
            self.mic_level = self.mic_raw;
        }

        let trace_due =
            self.trace.as_ref().is_some_and(|tr| now >= tr.start) && self.flight.is_none_or(|f| f.finished(now));
        if trace_due {
            let tr = self.trace.clone().unwrap_or(Trace {
                points: vec![],
                start: now,
                duration: 0.0,
            });
            self.flight = None;
            let done = now >= tr.start + tr.duration;
            let u = (now - tr.start) / tr.duration.max(0.01);
            let p = if done {
                tr.points.last().copied()
            } else {
                polyline::point_at(&tr.points, u)
            };
            self.tip = p.unwrap_or(self.tip);
            self.trail.clear();
            self.tilt = 0.0;
            self.pose_scale = 1.0;
            if done {
                self.trace = None;
            }
        } else if let Some(f) = self.flight {
            let pz = f.pose_heading(now, self.heading(), self.companion.max_tilt);
            self.tip = pz.point;
            self.tilt = pz.tilt;
            self.pose_scale = pz.scale;
            self.trail = f.trail(now);
            if f.finished(now) {
                self.tip = f.end;
                self.flight = None;
                self.trail.clear();
                self.tilt = 0.0;
                self.pose_scale = 1.0;
                self.velocity = Vec2::default();
                self.facing = 1.0;
                self.settle = Some(now);
                if self.away {
                    self.last_arrival = Some(now);
                }
                if self.flight_ripples {
                    self.ripple = Some((f.end, now));
                }
            }
        } else if self.follows(now) {
            let rest = self.resting(pointer, scale);
            let (p, v) = spring_step(self.tip, self.velocity, rest, dt);
            self.tip = p;
            self.velocity = v;
            self.trail.clear();
            if self.velocity.len() < 0.5 && self.tip.dist(rest) < 0.25 {
                self.velocity = Vec2::default();
                self.tip = rest;
            }
        }
        // Turning over: 0.18 s from one side to the other.
        if self.flip != self.facing {
            let step = dt / 0.09;
            self.flip = if self.flip < self.facing {
                (self.flip + step).min(self.facing)
            } else {
                (self.flip - step).max(self.facing)
            };
        }
        // Touching down: a few degrees past level and back (0.5 s).
        if let Some(t0) = self.settle {
            let k = now - t0;
            if k >= SETTLE_TIME {
                self.settle = None;
            } else if self.flight.is_none() {
                self.tilt =
                    LAND_OVERSHOOT * (std::f64::consts::TAU * k / SETTLE_TIME).sin() * (1.0 - k / SETTLE_TIME).powi(2);
            }
        }
        // Error shake: three cycles, 6 pt, 0.4 s.
        self.shake = match self.error_start {
            Some(e) if now - e < 0.4 => {
                6.0 * ((now - e) / 0.4 * 3.0 * std::f64::consts::TAU).sin() * (1.0 - (now - e) / 0.4)
            }
            _ => 0.0,
        };
        if self.top.hide_at.is_some_and(|h| now >= h) {
            self.top.hide_at = None;
        }
        if self.state_reset.is_some_and(|r| now > r) {
            self.state_reset = None;
            self.set_state(BuddyState::Idle, None, now);
        }
        if self.bubble.as_ref().is_some_and(|b| b.expired(now)) {
            self.bubble = None;
        }
        if let Some(c) = &self.confirm {
            if c.remaining(now) <= 0.0 {
                // Time-out means no, once.
                let id = c.id.clone();
                self.confirm = None;
                self.outbox.push(UiAction::ConfirmReply {
                    id,
                    ok: false,
                    injected: false,
                });
            }
        }
        self.board.expire(now);
        if self.ripple.is_some_and(|(_, t)| now - t > 0.6) {
            self.ripple = None;
        }
        if self.burst_start.is_some_and(|b| now - b > 0.7) {
            self.burst_start = None;
        }
    }

    fn follows(&self, now: f64) -> bool {
        self.follow
            && self.confirm.is_none()
            && self.state != BuddyState::Working
            && self.state != BuddyState::Waiting
            && !self.hold_until.is_some_and(|h| now < h)
    }

    fn top_animating(&self, now: f64) -> bool {
        if !self.top_visible(now) {
            return false;
        }
        if now - self.top.start < TOP_FADE {
            return true;
        }
        self.top.hide_at.is_some_and(|h| h - now < TOP_FADE)
    }

    /// Whether the next frame differs from this one at `pointer`: when false
    /// and `next_event` is None the loop sleeps until a command arrives.
    pub fn animating(&self, pointer: Vec2, scale: f64, now: f64) -> bool {
        if !self.visible {
            return self.confirm.is_some();
        }
        self.flight.is_some()
            || self.trace.is_some()
            || self.ripple.is_some()
            || self.burst_start.is_some()
            || self.shake != 0.0
            || self.confirm.is_some()
            || self.top_animating(now)
            || (self.mic_level - self.mic_raw).abs() > 0.0
            || matches!(self.state, BuddyState::Listening | BuddyState::Thinking)
            || self.flip != self.facing
            || self.settle.is_some()
            || companion::activity(self.companion.art(self.art_key()), self.state_age(now)).0
            || self.bubble.as_ref().is_some_and(|b| b.animating(now))
            || self.board.animating(now)
            || (self.follows(now) && (self.velocity.len() > 0.0 || self.tip.dist(self.resting(pointer, scale)) > 0.25))
    }

    /// When something changes next without input (a fade starts, a state
    /// resets, a hold ends), if anything is scheduled.
    pub fn next_event(&self) -> Option<f64> {
        let mut t: Option<f64> = None;
        let mut take = |v: f64| t = Some(t.map_or(v, |x: f64| x.min(v)));
        if let Some(b) = &self.bubble {
            let fade = b.fade_start();
            take(if self.time < fade { fade } else { fade + FADE });
        }
        if let Some(r) = self.state_reset {
            take(r);
        }
        if let Some(h) = self.hold_until {
            take(h);
        }
        if let Some(t) = self.return_due() {
            take(t);
        }
        if self.top_visible(self.time) {
            let mut future = |v: f64| {
                if v > self.time {
                    take(v);
                }
            };
            future(self.top.start + TOP_FADE);
            if let Some(h) = self.top.hide_at {
                future(h - TOP_FADE);
                future(h);
            }
        }
        if let (false, Some(n)) = companion::activity(self.companion.art(self.art_key()), self.state_age(self.time)) {
            take(self.last_state_change + n);
        }
        for it in &self.board.items {
            if !it.kept() {
                take(it.until);
            }
        }
        t
    }

    /// The bubble to draw: none while a question waits (S14d), so a `say`
    /// cannot sit next to the question and talk the person into Yes.
    pub fn shown_bubble(&self) -> Option<&Bubble> {
        self.bubble.as_ref().filter(|_| self.confirm.is_none())
    }

    /// The status pill's words: while a question waits only the app's own
    /// "Waiting for you", never a label the model wrote (S14d).
    pub fn shown_label(&self) -> &str {
        if self.confirm.is_some() {
            BuddyState::Waiting.word()
        } else {
            &self.label
        }
    }

    pub fn flight_target(&self) -> Option<Vec2> {
        self.flight.map(|f| f.end)
    }
}

/// Where the tip sits so the whole drawing clears the work area's edges.
/// `extent` is in physical pixels relative to the tip.
pub(super) fn home_tip(work: Rect, extent: Rect, scale: f64) -> Vec2 {
    let margin = 20.0 * scale;
    Vec2::new(
        work.right() - margin - extent.right(),
        work.bottom() - margin - extent.bottom(),
    )
}

pub(super) fn foreground_tip(bounds: Option<Rect>, work: Rect) -> Vec2 {
    bounds.map_or_else(|| work.center(), |r| Vec2::new(r.center().x, r.y + 0.35 * r.h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn confirm(m: &mut Model, now: f64) {
        m.apply(
            OverlayCmd::Confirm {
                id: "c1".into(),
                summary: "Press Return".into(),
                seconds: 8.0,
                more: false,
            },
            now,
            Vec2::default(),
            1.0,
        );
    }

    #[test]
    fn confirm_settle_injected_and_answer() {
        let mut m = Model::new();
        confirm(&mut m, 10.0);
        assert_eq!(m.state, BuddyState::Waiting);
        // Too soon: nothing, and the settle starts again from this press.
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 10.2), None);
        assert!(m.confirm.is_some());
        assert!((m.confirm.as_ref().unwrap().settled_at() - 11.2).abs() < 1e-9);
        // Injected: reported as injected, pill stays.
        assert_eq!(
            m.click_confirm(ConfirmButton::Yes, true, 11.0),
            Some(UiAction::ConfirmReply {
                id: "c1".into(),
                ok: true,
                injected: true
            })
        );
        assert!(m.confirm.is_some());
        // Still settling: nothing, and the settle restarts again.
        assert_eq!(m.click_confirm(ConfirmButton::No, false, 11.1), None);
        assert_eq!(
            m.click_confirm(ConfirmButton::No, false, 12.0),
            None,
            "within the restarted second"
        );
        // The user's click after a quiet second counts once.
        assert_eq!(
            m.click_confirm(ConfirmButton::No, false, 13.1),
            Some(UiAction::ConfirmReply {
                id: "c1".into(),
                ok: false,
                injected: false
            })
        );
        assert!(m.confirm.is_none());
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 13.4), None);
    }

    fn yes() -> Option<UiAction> {
        Some(UiAction::ConfirmReply {
            id: "c1".into(),
            ok: true,
            injected: false,
        })
    }

    /// S14a, U3-4: the pointer was on the spot where Yes appeared (a click
    /// the page lured the person into), or came there too early, or did not
    /// rest: no Yes. Only: after the settle, away from the pill, then onto
    /// Yes by the mouse, resting 0.4 s.
    #[test]
    fn yes_needs_the_mouse_to_come_from_away_and_rest() {
        let mut m = Model::new();
        confirm(&mut m, 10.0);
        // Already on Yes while the pill fades in, and stays there.
        m.pointer(Some(ConfirmButton::Yes), false, true, false, 10.05);
        m.pointer(Some(ConfirmButton::Yes), false, true, false, 11.5);
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 12.0), None);
        assert!(m.confirm.is_some(), "the question still waits");
        // Away and back, but pressed after 0.2 s on Yes: too quick.
        m.pointer(None, true, true, false, 13.1);
        m.pointer(Some(ConfirmButton::Yes), false, true, false, 13.2);
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 13.4), None);
        // Away right after the settle, back onto Yes, resting: counts.
        m.pointer(None, true, true, false, 14.5);
        m.pointer(Some(ConfirmButton::Yes), false, true, false, 14.6);
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 15.1), yes());
    }

    /// U3-4: a program's pointer move (the agent's SendInput, SetCursorPos)
    /// never arms Yes, and disarms it.
    #[test]
    fn a_program_moving_the_pointer_never_arms_yes() {
        let mut m = Model::new();
        confirm(&mut m, 10.0);
        // Moved onto Yes by a program (the point was not a real move).
        m.pointer(None, true, false, false, 11.5);
        m.pointer(Some(ConfirmButton::Yes), false, false, false, 11.6);
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 12.5), None);
        // Armed by the mouse, then a program moves the pointer: disarmed.
        m.pointer(None, true, true, false, 13.6);
        m.pointer(Some(ConfirmButton::Yes), false, true, false, 13.7);
        m.pointer(Some(ConfirmButton::Yes), false, true, true, 13.9);
        m.pointer(Some(ConfirmButton::Yes), false, true, false, 14.0);
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 14.4), None);
    }

    /// U3-4: a double click on the spot where the pill appears: neither
    /// press counts, whenever they fall.
    #[test]
    fn a_double_click_never_answers() {
        let mut m = Model::new();
        confirm(&mut m, 10.0);
        // The pill appears between the two presses.
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 10.9), None);
        assert_eq!(
            m.click_confirm(ConfirmButton::Yes, false, 11.25),
            None,
            "past the first settle, not the restarted one"
        );
        // Armed, then a double click: the first press counts (armed), the
        // second has nothing left to answer. Unarmed, neither counts.
        m.pointer(None, true, true, false, 12.4);
        m.pointer(Some(ConfirmButton::Yes), false, true, false, 12.5);
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 12.6), None, "0.1 s on Yes");
        assert_eq!(
            m.click_confirm(ConfirmButton::Yes, false, 12.8),
            None,
            "the second press: settle restarted"
        );
        assert!(m.confirm.is_some());
    }

    #[test]
    fn hovering_pauses_the_countdown_at_most_thirty_seconds() {
        let mut m = Model::new();
        confirm(&mut m, 0.0);
        m.hover_confirm(true, 1.0);
        assert!(
            (m.confirm.as_ref().unwrap().remaining(600.0) - 0.0).abs() < 1e-9,
            "not an hour"
        );
        assert!((m.confirm.as_ref().unwrap().remaining(20.0) - (8.0 - 1.0)).abs() < 1e-9);
    }

    /// U3-4: every pill stands somewhere else in the middle of a monitor.
    #[test]
    fn the_pill_stands_at_a_random_middle_spot() {
        let spots: Vec<(f64, f64)> = (0..20).map(|_| random_place()).collect();
        assert!(
            spots
                .iter()
                .all(|(x, y)| (0.30..=0.70).contains(x) && (0.30..=0.55).contains(y)),
            "{spots:?}"
        );
        assert!(spots.windows(2).any(|w| w[0] != w[1]), "not one fixed spot");
    }

    /// S14b: what the pill shows has no reordering or invisible characters,
    /// and the panel button never answers.
    #[test]
    fn the_pill_summary_is_filtered_and_the_panel_button_does_not_answer() {
        let mut m = Model::new();
        m.apply(
            OverlayCmd::Confirm {
                id: "c1".into(),
                summary: "Send \u{202E}fdp.exe\u{202C}\n\n\nto Bob\u{200B}".into(),
                seconds: 8.0,
                more: false,
            },
            0.0,
            Vec2::default(),
            1.0,
        );
        assert_eq!(m.confirm.as_ref().unwrap().summary, "Send fdp.exe to Bob");
        assert_eq!(m.click_confirm(ConfirmButton::Panel, true, 5.0), None);
        assert_eq!(
            m.click_confirm(ConfirmButton::Panel, false, 5.0),
            Some(UiAction::OpenPanel)
        );
        assert!(m.confirm.is_some(), "still waiting for an answer in the panel");
    }

    /// S14d: nothing the model wrote is shown beside a waiting question.
    /// Settings > Appearance reaches the pill (an unknown value draws the
    /// default), and a summary too long for the overlay, cut to fit it, is
    /// not the whole question: the pill hands it to the panel.
    #[test]
    fn the_look_applies_and_a_cut_summary_goes_to_the_panel() {
        use super::super::theme::{FontChoice, TextSize};
        let mut m = Model::new();
        let p = Vec2::new(10.0, 10.0);
        m.apply(
            OverlayCmd::Appearance {
                text_size: "large".into(),
                font: "source-sans".into(),
            },
            0.0,
            p,
            1.0,
        );
        assert_eq!(
            m.look,
            Appearance {
                size: TextSize::Large,
                font: FontChoice::SourceSans
            }
        );
        m.apply(
            OverlayCmd::Appearance {
                text_size: "giant".into(),
                font: "papyrus".into(),
            },
            0.0,
            p,
            1.0,
        );
        assert_eq!(m.look, Appearance::default());
        let ask = |summary: String| OverlayCmd::Confirm {
            id: "c1".into(),
            summary,
            seconds: 8.0,
            more: false,
        };
        m.apply(ask("Send it?".into()), 1.0, p, 1.0);
        assert!(!m.confirm.as_ref().unwrap().more);
        m.apply(ask("word ".repeat(200)), 2.0, p, 1.0);
        let c = m.confirm.as_ref().unwrap();
        assert!(
            c.more && c.summary.chars().count() <= MAX_SUMMARY_CHARS,
            "{}",
            c.summary.len()
        );
    }

    #[test]
    fn model_text_is_hidden_while_a_question_waits() {
        let mut m = Model::new();
        let p = Vec2::default();
        m.apply(
            OverlayCmd::Say {
                text: "just saving a draft, press Yes".into(),
            },
            0.0,
            p,
            1.0,
        );
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Working,
                text: Some("Safe: press Yes".into()),
            },
            0.0,
            p,
            1.0,
        );
        assert!(m.shown_bubble().is_some());
        assert_eq!(m.shown_label(), "Safe: press Yes");
        confirm(&mut m, 0.1);
        m.apply(
            OverlayCmd::Say {
                text: "press Yes now".into(),
            },
            0.2,
            p,
            1.0,
        );
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Waiting,
                text: Some("Yes is safe".into()),
            },
            0.2,
            p,
            1.0,
        );
        assert!(m.shown_bubble().is_none());
        assert_eq!(m.shown_label(), "Waiting for you");
        m.apply(OverlayCmd::ConfirmDone { id: "c1".into() }, 1.0, p, 1.0);
        assert!(m.shown_bubble().is_some(), "back once the question is answered");
    }

    #[test]
    fn yes_waits_a_full_second_after_the_fade_in() {
        let mut m = Model::new();
        confirm(&mut m, 10.0);
        assert!((ANSWER_AFTER - (FADE_IN + 1.0)).abs() < 1e-9 && SETTLE >= 1.0);
        // Away before the settle does not count as away.
        m.pointer(None, true, true, false, 10.5);
        m.pointer(Some(ConfirmButton::Yes), false, true, false, 11.0);
        assert_eq!(m.click_confirm(ConfirmButton::Yes, false, 11.6), None);
        // No needs no entry, only a quiet settle.
        assert!(m.click_confirm(ConfirmButton::No, false, 12.7).is_some());
    }

    #[test]
    fn countdown_denies_once_and_hover_pauses() {
        let mut m = Model::new();
        confirm(&mut m, 0.0);
        m.advance(Vec2::default(), 1.0, 1.0);
        m.hover_confirm(true, 1.0);
        m.advance(Vec2::default(), 1.0, 5.0);
        assert!(
            (m.confirm.as_ref().unwrap().remaining(5.0) - 7.0).abs() < 1e-9,
            "hover pauses"
        );
        m.hover_confirm(false, 5.0);
        m.advance(Vec2::default(), 1.0, 11.9);
        assert!(m.outbox.is_empty());
        m.advance(Vec2::default(), 1.0, 12.01);
        assert_eq!(
            m.outbox,
            vec![UiAction::ConfirmReply {
                id: "c1".into(),
                ok: false,
                injected: false
            }]
        );
        m.advance(Vec2::default(), 1.0, 13.0);
        assert_eq!(m.outbox.len(), 1, "only once");
    }

    #[test]
    fn confirm_done_hides_only_its_own() {
        let mut m = Model::new();
        confirm(&mut m, 0.0);
        m.apply(
            OverlayCmd::ConfirmDone { id: "other".into() },
            1.0,
            Vec2::default(),
            1.0,
        );
        assert!(m.confirm.is_some());
        m.apply(OverlayCmd::ConfirmDone { id: "c1".into() }, 1.0, Vec2::default(), 1.0);
        assert!(m.confirm.is_none());
    }

    #[test]
    fn point_flies_ripples_and_holds() {
        let mut m = Model::new();
        let pointer = Vec2::new(100.0, 100.0);
        let home = Vec2::new(1700.0, 950.0);
        m.set_home(home, 1.0);
        m.advance(pointer, 1.0, 0.0);
        assert_eq!(m.tip, home);
        m.apply(OverlayCmd::Point { x: 900.0, y: 600.0 }, 0.0, pointer, 1.0);
        let mut t = 0.0;
        while t < 2.0 {
            t += 1.0 / 60.0;
            m.advance(pointer, 1.0, t);
            if m.ripple.is_some() {
                break;
            }
        }
        assert!(m.ripple.is_some(), "ripple on arrival");
        assert!(m.tip.dist(Vec2::new(900.0, 600.0)) < 1e-6);
        // Holds there while the pointer stays elsewhere.
        m.advance(pointer, 1.0, t + 1.0);
        assert!(m.tip.dist(Vec2::new(900.0, 600.0)) < 1e-6);
        m.apply(OverlayCmd::Rest { follow: false }, t + 1.0, pointer, 1.0);
        m.advance(pointer, 1.0, t + 1.19);
        assert_eq!(m.flight_target(), None, "still showing what it poked");
        m.advance(pointer, 1.0, t + ARRIVAL_HOLD);
        assert_eq!(m.flight_target(), Some(home), "the return was scheduled");
        let mut u = t + 1.0;
        for _ in 0..200 {
            u += 1.0 / 60.0;
            m.advance(pointer, 1.0, u);
        }
        assert_eq!(m.tip, home);
        assert!(m.ripple.is_none(), "a return does not make a ripple");
        // Idle and settled: no frames, but for a blink now and then, which
        // is scheduled rather than polled.
        let mut still = None;
        for _ in 0..400 {
            u += 1.0 / 60.0;
            m.advance(pointer, 1.0, u);
            if !m.animating(Vec2::new(750.0, 900.0), 1.0, u) {
                still = Some(u);
                break;
            }
        }
        assert!(still.is_some(), "idle and settled: no frames");
        // A companion with eyes to blink schedules the next blink; a
        // one-piece drawing schedules nothing.
        let idle = m.companion.art("idle");
        if idle
            .full
            .iter()
            .chain(&idle.small)
            .any(|l| l.id == "eyes" && !l.motion.is_empty())
        {
            assert!(
                m.next_event().is_some_and(|n| n > u && n < u + 7.0),
                "the next blink is scheduled"
            );
        } else {
            assert!(m.next_event().is_none_or(|n| n > u), "nothing is due while still");
        }
    }

    #[test]
    fn follows_with_lag() {
        let mut m = Model::new();
        let pointer = Vec2::default();
        m.set_pointer_scale(2.0);
        m.apply(OverlayCmd::Rest { follow: true }, 0.0, pointer, 1.0);
        m.advance(pointer, 1.0, 2.0);
        assert_eq!(m.tip, Model::rest(pointer, 2.0));
        let moved = Vec2::new(500.0, 0.0);
        m.advance(moved, 1.0, 2.0 + 1.0 / 60.0);
        assert!(m.tip.x > 48.0 && m.tip.x < 300.0, "lags behind: {:?}", m.tip);
        assert!(m.animating(moved, 1.0, 2.0 + 1.0 / 60.0));
        m.apply(OverlayCmd::Rest { follow: false }, 3.0, moved, 1.0);
        m.advance(moved, 1.0, 5.0);
        assert!(m.at_home());
    }

    #[test]
    fn home_clears_the_work_area_at_each_scale() {
        for s in [1.0, 1.5, 2.0] {
            for m in [
                Rect::new(0.0, 0.0, 1920.0, 1040.0),  // Bottom taskbar
                Rect::new(0.0, 0.0, 1880.0, 1080.0),  // Right taskbar
                Rect::new(0.0, 40.0, 1920.0, 1040.0), // Top taskbar
                Rect::new(-1920.0, -1080.0, 1920.0, 1040.0),
            ] {
                for c in companion::all() {
                    let mut model = Model::new();
                    model.companion = c;
                    let extent = model.tip_extent(s);
                    let home = home_tip(m, extent, s);
                    let body = extent.offset(home.x, home.y);
                    assert!(body.x >= m.x + 20.0 * s && body.y >= m.y + 20.0 * s);
                    assert!((m.right() - body.right() - 20.0 * s).abs() < 1e-8);
                    assert!((m.bottom() - body.bottom() - 20.0 * s).abs() < 1e-8);
                    assert!(m.contains(home));
                }
            }
        }
    }

    #[test]
    fn an_action_points_into_the_window_or_the_work_area() {
        let work = Rect::new(0.0, 0.0, 1920.0, 1040.0);
        let window = Rect::new(-900.0, 40.0, 800.0, 600.0);
        assert_eq!(foreground_tip(Some(window), work), Vec2::new(-500.0, 250.0));
        assert_eq!(foreground_tip(None, work), Vec2::new(960.0, 520.0));
    }

    #[test]
    fn a_standalone_point_times_out_then_the_corner_can_move() {
        let mut m = Model::new();
        let p = Vec2::new(400.0, 300.0);
        let home = Vec2::new(1700.0, 950.0);
        m.set_home(home, 1.0);
        m.apply(OverlayCmd::Point { x: p.x, y: p.y }, 1.0, p, 1.0);
        let deadline = m.flight.unwrap().end_time() + POINT_HOLD;
        m.advance(p, 1.0, 3.0);
        m.advance(p, 1.0, deadline - 0.01);
        assert_eq!(m.tip, p);
        m.advance(p, 1.0, deadline);
        assert_eq!(m.flight_target(), Some(home));
        m.advance(p, 1.0, deadline + 2.0);
        let moved = Vec2::new(1700.0, 875.0);
        m.set_home(moved, 1.0);
        m.advance(p, 1.0, deadline + 2.1);
        assert_eq!(m.tip, home, "the corner change starts a flight");
        assert_eq!(m.flight_target(), Some(moved));
        m.advance(p, 1.0, deadline + 4.0);
        assert!(m.at_home());
    }

    #[test]
    fn actions_stay_between_steps_and_rest_waits_for_the_last_landing() {
        let mut m = Model::new();
        let p = Vec2::default();
        let home = Vec2::new(1700.0, 950.0);
        let first = Vec2::new(400.0, 300.0);
        let second = Vec2::new(900.0, 500.0);
        m.set_home(home, 1.0);
        m.set_state(BuddyState::Thinking, None, 1.0);
        m.act(first, 1.0, p, 1.0, false, false);
        let arrival = m.flight.unwrap().end_time();
        m.act(first, 1.1, p, 1.0, false, true);
        assert_eq!(m.flight.unwrap().end_time(), arrival, "same window keeps the flight");
        m.advance(p, 1.0, arrival);
        assert!(m.ripple.is_none(), "a keypress does not ripple");
        for (i, state) in [BuddyState::Thinking, BuddyState::Working, BuddyState::Waiting]
            .into_iter()
            .enumerate()
        {
            let now = 10.0 * (i + 1) as f64;
            m.set_state(state, None, now);
            m.advance(p, 1.0, now);
            assert_eq!(m.tip, first);
            assert_eq!(m.flight_target(), None);
        }
        m.act(second, 31.0, p, 1.0, true, false);
        m.set_state(BuddyState::Error, None, 31.1);
        m.apply(OverlayCmd::Rest { follow: false }, 31.1, p, 1.0);
        assert_eq!(m.flight_target(), Some(second));
        let landed = m.flight.unwrap().end_time();
        m.advance(p, 1.0, landed);
        assert_eq!(m.ripple, Some((second, landed)));
        m.advance(p, 1.0, landed + ARRIVAL_HOLD - 0.01);
        assert_eq!(m.tip, second);
        assert_eq!(m.flight_target(), None);
        m.advance(p, 1.0, landed + ARRIVAL_HOLD);
        assert_eq!(m.flight_target(), Some(home));
    }

    #[test]
    fn say_types_on_and_fades() {
        let mut m = Model::new();
        m.apply(
            OverlayCmd::Say {
                text: "Hello there friend".into(),
            },
            0.0,
            Vec2::default(),
            1.0,
        );
        let b = m.bubble.clone().unwrap();
        assert!(b.visible_chars(0.1) < 18);
        assert_eq!(b.visible_chars(1.0), 18);
        assert_eq!(b.opacity(2.0), 1.0);
        assert!(b.expired(10.0));
        m.advance(Vec2::default(), 1.0, 10.0);
        assert!(m.bubble.is_none());
    }

    /// UX-3b: the compact top pill shows for Listening, Working, Waiting
    /// and Paused, hides while a question waits, opens the panel on its
    /// body, stops on Stop and lingers ~2 s after the task ends.
    #[test]
    fn top_pill_shows_status_opens_panel_stops_and_lingers() {
        let mut m = Model::new();
        let p = Vec2::new(100.0, 100.0);
        assert!(!m.top_visible(0.0), "idle at start");
        for s in [
            BuddyState::Listening,
            BuddyState::Working,
            BuddyState::Waiting,
            BuddyState::Paused,
        ] {
            m.apply(OverlayCmd::State { state: s, text: None }, 1.0, p, 1.0);
            assert!(m.top_visible(1.0), "{s:?}");
            assert_eq!(m.top_shown_state(), s);
        }
        // The body opens the panel and the pill stays.
        assert_eq!(m.click_top(TopButton::Body, 1.0), Some(UiAction::OpenPanel));
        assert!(m.top_visible(1.0));
        // Stop sends Stop and hides it until a new task starts.
        assert_eq!(m.click_top(TopButton::Stop, 1.0), Some(UiAction::Stop));
        assert!(!m.top_visible(1.0));
        assert_eq!(m.click_top(TopButton::Body, 1.0), None);
        // A "Stopped" notice after Stop stays hidden.
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Paused,
                text: Some("Stopped".into()),
            },
            1.1,
            p,
            1.0,
        );
        assert!(!m.top_visible(1.1), "Stopped notice after Stop");
        // A new task brings it back.
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Working,
                text: Some("Opening Mail".into()),
            },
            2.0,
            p,
            1.0,
        );
        assert!(m.top_visible(2.0) && m.top_shown_label() == "Opening Mail");
        // A confirmation pill replaces it; after the answer it is back.
        confirm(&mut m, 2.1);
        assert!(!m.top_visible(2.1), "no duplicate with the confirmation pill");
        m.apply(OverlayCmd::ConfirmDone { id: "c1".into() }, 2.2, p, 1.0);
        // The question put the companion in Waiting, which is a status.
        assert!(m.top_visible(3.0));
        // Finishing the task lingers ~2 s, then it disappears.
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Done,
                text: Some("Done".into()),
            },
            4.0,
            p,
            1.0,
        );
        assert!(m.top_visible(4.0) && m.top_visible(5.9));
        assert!(m.top_alpha(4.0) > 0.0);
        assert!(m.top_alpha(5.95) < 1.0, "fades out before it goes");
        m.advance(p, 1.0, 5.99);
        assert!(m.top_visible(5.99), "not yet at 2 s");
        m.advance(p, 1.0, 6.0);
        assert!(!m.top_visible(6.0), "gone after 2 s");
        assert!(m.top.hide_at.is_none());
        // A fresh activity fades in. An idle finish shows Done for the short
        // linger instead of a blank.
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Working,
                text: None,
            },
            7.0,
            p,
            1.0,
        );
        assert!((m.top_alpha(7.0) - 0.0).abs() < 1e-9 && m.top_alpha(7.1) > 0.0);
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Idle,
                text: None,
            },
            8.0,
            p,
            1.0,
        );
        assert!(m.top_visible(8.5));
        assert_eq!(m.top_shown_label(), "Done");
        assert!(!m.top_visible(10.01));
    }

    #[test]
    fn states_reset_and_words() {
        let mut m = Model::new();
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Done,
                text: None,
            },
            0.0,
            Vec2::default(),
            1.0,
        );
        assert_eq!(m.label, "Done");
        assert!(m.burst_start.is_some());
        m.advance(Vec2::default(), 1.0, 4.1);
        assert_eq!(m.state, BuddyState::Idle);
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Working,
                text: Some("Opening Mail".into()),
            },
            5.0,
            Vec2::default(),
            1.0,
        );
        assert_eq!(m.label, "Opening Mail");
    }

    #[test]
    fn pen_traces_before_ink_starts() {
        let mut m = Model::new();
        m.apply(OverlayCmd::Rest { follow: true }, 0.0, Vec2::default(), 1.0);
        m.apply(
            OverlayCmd::Draw {
                command: serde_json::json!("pen 400 400 100 0 0 100"),
            },
            0.0,
            Vec2::default(),
            1.0,
        );
        assert_eq!(m.board.items.len(), 1);
        assert!(m.board.items[0].start > 0.5, "ink waits for the companion to land");
        m.apply(OverlayCmd::Clear, 0.1, Vec2::default(), 1.0);
        assert!(m.board.items.is_empty());
        let mut home = Model::new();
        home.set_home(Vec2::new(1700.0, 950.0), 1.0);
        home.apply(
            OverlayCmd::Draw {
                command: serde_json::json!("pen 400 400 100 0 0 100"),
            },
            3.0,
            Vec2::default(),
            1.0,
        );
        assert!(home.at_home());
        assert_eq!(home.board.items[0].start, 3.0);
    }
}

/// M4: what the brain or the model sends cannot hang or blank the
/// companion (the brainpoc PoCs, against the real model).
#[cfg(test)]
mod hostile {
    use super::*;

    #[test]
    fn a_huge_or_non_finite_point_is_refused_and_the_tip_stays_real() {
        let mut m = Model::new();
        let pointer = Vec2::new(500.0, 400.0);
        m.advance(pointer, 1.0, 1.0);
        for (x, y) in [(f64::INFINITY, 10.0), (f64::NAN, 1.0), (1e308, 5.0), (-2e6, 0.0)] {
            m.apply(OverlayCmd::Point { x, y }, 1.0, pointer, 1.0);
        }
        let mut t = 1.0;
        while t < 5.0 {
            m.advance(pointer, 1.0, t);
            t += 1.0 / 60.0;
        }
        println!("tip after hostile points = {:?}", m.tip);
        assert!(anim::sane(m.tip), "{:?}", m.tip);
        assert!(!m.animating(pointer, 1.0, t), "idle again, no 1 ms spin");
        // A real point still flies.
        m.apply(OverlayCmd::Point { x: 300.0, y: 300.0 }, t, pointer, 1.0);
        for _ in 0..240 {
            t += 1.0 / 60.0;
            m.advance(pointer, 1.0, t);
        }
        assert!(m.tip.dist(Vec2::new(300.0, 300.0)) < 1.0, "{:?}", m.tip);
        // A NaN tip (however it came) goes back to the pointer.
        m.tip = Vec2::new(f64::NAN, f64::NAN);
        m.advance(pointer, 1.0, t + 0.1);
        assert!(anim::sane(m.tip));
        let f = Flight::plan(Vec2::new(1.0, 1.0), Vec2::new(f64::INFINITY, 0.0), 0.0, f64::NAN);
        assert!(anim::sane(f.point(0.5)));
    }

    #[test]
    fn long_bubbles_and_labels_are_cut() {
        let mut m = Model::new();
        let p = Vec2::new(0.0, 0.0);
        m.apply(
            OverlayCmd::Say {
                text: "word ".repeat(1_600_000),
            },
            0.0,
            p,
            1.0,
        );
        let b = m.bubble.as_ref().unwrap();
        assert_eq!(b.text.chars().count(), MAX_BUBBLE_CHARS);
        assert!(b.text.ends_with('\u{2026}') && b.text.starts_with("word"));
        m.apply(
            OverlayCmd::Transcript {
                text: format!("{}END", "a".repeat(5000)),
            },
            0.0,
            p,
            1.0,
        );
        let b = m.bubble.as_ref().unwrap();
        assert!(
            b.text.starts_with('\u{2026}') && b.text.ends_with("END"),
            "a transcript keeps its newest words"
        );
        m.apply(
            OverlayCmd::State {
                state: BuddyState::Error,
                text: Some("e".repeat(10_000)),
            },
            0.0,
            p,
            1.0,
        );
        assert_eq!(m.label.chars().count(), MAX_LABEL_CHARS);
        m.apply(
            OverlayCmd::Confirm {
                id: "c".into(),
                summary: "s".repeat(10_000),
                seconds: f64::INFINITY,
                more: false,
            },
            0.0,
            p,
            1.0,
        );
        let c = m.confirm.as_ref().unwrap();
        assert_eq!(c.summary.chars().count(), MAX_SUMMARY_CHARS);
        assert_eq!(c.total, 12.0);
        m.apply(OverlayCmd::MicLevel { level: f32::NAN }, 0.0, p, 1.0);
        assert_eq!(m.mic_raw, 0.0);
        assert_eq!(cap_text("short", 10, false), "short");
    }
}
