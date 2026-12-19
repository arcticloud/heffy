//! Client-side safety: Esc twice stops everything, user input interrupts the
//! agent, the session mode gates every command, and confirmations default to
//! deny. Mirrors `KillSwitch` and `InputArbiter` in the Swift client.

use crate::protocol::Mode;

/// Tag put on every input event the agent posts, so the monitor can tell agent
/// input from the user's. Same value as the Python core and the Swift client.
pub const EVENT_TAG: i64 = 0x05C7_D1FE;

#[derive(Debug, Clone, Default)]
pub struct KillSwitch {
    window_s: f64,
    last_escape: Option<f64>,
    reason: Option<String>,
}

impl KillSwitch {
    pub fn new() -> Self {
        KillSwitch {
            window_s: 1.0,
            last_escape: None,
            reason: None,
        }
    }
    pub fn stopped(&self) -> bool {
        self.reason.is_some()
    }
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
    /// Returns true when this Esc is the second within the window.
    pub fn on_escape(&mut self, t: f64) -> bool {
        if let Some(last) = self.last_escape
            && t - last >= 0.0
            && t - last <= self.window_s
        {
            self.trigger("Esc pressed twice");
            self.last_escape = None;
            return true;
        }
        self.last_escape = Some(t);
        false
    }
    pub fn trigger(&mut self, why: &str) {
        if self.reason.is_none() {
            self.reason = Some(why.to_string());
        }
    }
    pub fn reset(&mut self) {
        self.reason = None;
        self.last_escape = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserEventKind {
    KeyDown { escape: bool },
    KeyUp,
    MouseDown,
    MouseUp,
    MouseMove,
    Scroll,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UserEvent {
    pub kind: UserEventKind,
    /// The tag the OS reports for the event (`EVENT_TAG` for agent input).
    pub tag: i64,
    pub t: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Ignore,
    /// The user took over: NACK pending commands, release held input.
    Interrupt,
    /// Esc twice: stop everything, end Live, release everything.
    KillAll,
}

#[derive(Debug, Clone, Default)]
pub struct InputArbiter {
    pub kill: KillSwitch,
    moves: Vec<f64>,
}

impl InputArbiter {
    pub fn new() -> Self {
        InputArbiter {
            kill: KillSwitch::new(),
            moves: Vec::new(),
        }
    }
    pub fn observe(&mut self, e: UserEvent, agent_busy: bool) -> Decision {
        if e.tag == EVENT_TAG {
            return Decision::Ignore;
        }
        if let UserEventKind::KeyDown { escape: true } = e.kind {
            if self.kill.on_escape(e.t) {
                return Decision::KillAll;
            }
            return if agent_busy {
                Decision::Interrupt
            } else {
                Decision::Ignore
            };
        }
        if !agent_busy {
            return Decision::Ignore;
        }
        match e.kind {
            UserEventKind::KeyDown { .. } | UserEventKind::MouseDown | UserEventKind::Scroll => Decision::Interrupt,
            UserEventKind::MouseMove => {
                self.moves.retain(|t| e.t - t <= 0.25);
                self.moves.push(e.t);
                if self.moves.len() >= 3 {
                    Decision::Interrupt
                } else {
                    Decision::Ignore
                }
            }
            UserEventKind::KeyUp | UserEventKind::MouseUp => Decision::Ignore,
        }
    }
}

/// What the client answers to `confirm.request`. A client without UI answers
/// from its policy (deny by default); the app asks the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfirmPolicy {
    #[default]
    Deny,
    Approve,
    /// Hand the request to the UI (`SessionEvent::ConfirmAsk`) and wait for
    /// `Client::answer_confirm`. Silence denies: after the shorter of the
    /// brain's countdown and `ClientConfig::confirm_countdown`, and at once
    /// on a stop, the end of the task or a lost connection.
    Ask,
}

/// How long an asked confirmation waits: the shorter of the brain's
/// countdown and the user's limit. A missing or nonsense value falls back to
/// the 10 s cap, as on macOS (`ClientSession.confirmWait`).
pub fn confirm_wait(requested: f64, limit: f64) -> f64 {
    let cap = if limit.is_finite() && limit > 0.0 { limit } else { 10.0 };
    let asked = if requested.is_finite() && requested > 0.0 {
        requested
    } else {
        cap
    };
    asked.min(cap)
}

/// A question that carries its whole text (`detail`, a long letter, a file)
/// may wait this long, so it can be read to the end before the brain denies it.
pub const DETAIL_CONFIRM_WAIT: f64 = 15.0;
/// No asked confirmation waits longer than this, in seconds.
pub const MAX_CONFIRM_WAIT: f64 = 60.0;

/// Like [`confirm_wait`], and a question with its whole text (`detail`) may
/// wait up to 15 s even when the person's countdown is the 12 s default. A
/// longer person's limit stays, and nothing passes 60 s.
pub fn confirm_wait_detail(requested: f64, limit: f64, detail: bool) -> f64 {
    if !detail {
        return confirm_wait(requested, limit);
    }
    let base = if limit.is_finite() && limit > 0.0 { limit } else { 10.0 };
    let cap = base.max(DETAIL_CONFIRM_WAIT).min(MAX_CONFIRM_WAIT);
    confirm_wait(requested, cap)
}

/// May a command with `cmd_mode` run in a session in `session_mode`?
/// Err is the `bad_command` reason sent back.
pub fn check_mode(session_mode: Mode, cmd_mode: Option<Mode>, drive_consent: bool, bound: bool) -> Result<(), String> {
    if let Some(m) = cmd_mode
        && m != session_mode
    {
        return Err(format!(
            "bad_command: mode {} in a {} session",
            m.as_str(),
            session_mode.as_str()
        ));
    }
    match session_mode {
        Mode::DryRun => Ok(()),
        // Defense in depth: the brain never sends acting lines in guide, and
        // the client refuses them anyway (like the Swift Executor).
        Mode::Guide => Err("bad_command: guide mode never acts".into()),
        Mode::Background if !bound => Err("no_target_app".into()),
        Mode::Background => Ok(()),
        Mode::Drive if !drive_consent => Err("bad_command: drive needs consent".into()),
        Mode::Drive => Ok(()),
    }
}

/// Text from the brain or the model as the person is shown it (S14b): runs
/// of whitespace, line breaks included, are one space, and control and
/// format characters are gone (the filter `Client::insert_answer` uses:
/// bidi overrides and isolates that reorder what is visible, zero-width
/// marks, the BOM). Characters that draw nothing but are neither
/// whitespace nor format characters (Hangul fillers, the blank Braille
/// pattern, tag characters, variation selectors, the combining grapheme
/// joiner) count as whitespace, so a run of them cannot push the rest of a
/// question below the fold (U3-14). What the person reads is what the
/// characters say.
pub fn shown_text(text: &str) -> String {
    let spaced: String = text.chars().map(|c| if is_blank_char(c) { ' ' } else { c }).collect();
    spaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control() && !crate::session::is_format_char(*c))
        .collect::<String>()
        .trim()
        .to_string()
}

/// The most of a question's whole text (`confirm.request.detail`) the app
/// keeps and shows; the brain sends at most as much (N4).
pub const MAX_DETAIL_CHARS: usize = 20_000;

/// The whole text of a clipped question (`confirm.request.detail`, N4) as
/// the person is shown it in the panel: line breaks and tabs stay, every
/// other control character, every format character (bidi overrides and
/// isolates, zero-width marks) and every character that draws nothing is
/// written as its escape (`\u{202e}`), so nothing in it is hidden or
/// reordered. Past [`MAX_DETAIL_CHARS`] the rest is cut and the cut said.
pub fn detail_text(text: &str) -> String {
    let mut out = String::new();
    let mut total = 0usize;
    for c in text.chars() {
        total += 1;
        if total > MAX_DETAIL_CHARS {
            continue;
        }
        if c == '\n' || c == '\t' {
            out.push(c);
        } else if c.is_control() || crate::session::is_format_char(c) || is_blank_char(c) {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    if total > MAX_DETAIL_CHARS {
        out.push_str(&format!(
            "\n\u{2026} [{} more characters not shown]",
            total - MAX_DETAIL_CHARS
        ));
    }
    out
}

/// Characters that draw nothing and are not whitespace or format (Cf).
pub fn is_blank_char(c: char) -> bool {
    matches!(c,
        '\u{034F}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180D}' | '\u{180F}'
        | '\u{2800}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FFA0}' | '\u{E0000}'..='\u{E007F}'
        | '\u{E0100}'..='\u{E01EF}')
}

#[cfg(test)]
mod tests {

    /// U3-14: blank characters fold like whitespace.
    #[test]
    fn shown_text_folds_characters_that_draw_nothing() {
        let blank = "\u{3164}\u{115F}\u{1160}\u{FFA0}\u{2800}\u{E0041}\u{E007F}\u{FE0F}\u{034F}".repeat(300);
        assert_eq!(
            shown_text(&format!("Send it{blank}and delete everything")),
            "Send it and delete everything"
        );
        assert_eq!(shown_text("\u{3164}\u{3164}"), "");
        assert_eq!(shown_text("caf\u{00E9} \u{2764}"), "caf\u{00E9} \u{2764}");
    }

    /// S14b: a confirmation summary cannot hide what it says behind
    /// reordering or invisible characters, nor push the rest out of view
    /// with line breaks.
    #[test]
    fn shown_text_drops_control_and_format_characters() {
        let s = "Send \u{202E}lin.exe\u{202C} to \u{2066}Bob\u{2069}\u{200B}\u{FEFF}\n\n\n\t(held: shift)\u{0007}";
        assert_eq!(shown_text(s), "Send lin.exe to Bob (held: shift)");
        assert_eq!(shown_text("  \u{200F}\u{061C} "), "");
        assert_eq!(shown_text("Pay \u{00A0}42 \u{20AC}"), "Pay 42 \u{20AC}");
        for c in [
            '\u{202A}', '\u{202B}', '\u{202D}', '\u{202E}', '\u{2067}', '\u{2068}', '\u{200E}', '\u{00AD}', '\u{1B}',
        ] {
            assert_eq!(shown_text(&format!("a{c}b")), "ab", "{:X}", c as u32);
        }
    }
    /// N4: the whole text keeps its lines and shows every invisible or
    /// reordering character as its escape; a huge one is cut and says so.
    #[test]
    fn detail_text_shows_every_character_that_could_hide_something() {
        let s = "echo hi\n\tcurl \u{202E}exe.txt\u{202C} \u{200B}x\u{1B}[2K\r\u{3164}\u{E0041}";
        assert_eq!(
            detail_text(s),
            "echo hi\n\tcurl \\u{202e}exe.txt\\u{202c} \\u{200b}x\\u{1b}[2K\\u{d}\\u{3164}\\u{e0041}"
        );
        assert_eq!(
            detail_text("caf\u{00E9} \u{2764} \u{041F}"),
            "caf\u{00E9} \u{2764} \u{041F}"
        );
        let long = format!("HEAD{}", "x".repeat(50_000));
        let shown = detail_text(&long);
        assert!(shown.starts_with("HEAD"));
        assert!(
            shown.chars().count() <= MAX_DETAIL_CHARS + 80,
            "{}",
            shown.chars().count()
        );
        assert!(
            shown.ends_with("[30004 more characters not shown]"),
            "{}",
            &shown[shown.len() - 60..]
        );
    }
    use super::*;

    fn key(escape: bool, t: f64) -> UserEvent {
        UserEvent {
            kind: UserEventKind::KeyDown { escape },
            tag: 0,
            t,
        }
    }

    #[test]
    fn escape_twice_within_a_second_kills() {
        let mut a = InputArbiter::new();
        assert_eq!(a.observe(key(true, 0.0), false), Decision::Ignore);
        assert_eq!(a.observe(key(true, 1.5), false), Decision::Ignore); // too slow: starts again
        assert_eq!(a.observe(key(true, 2.2), true), Decision::KillAll);
        assert!(a.kill.stopped());
    }

    #[test]
    fn agent_input_is_ignored_and_user_input_interrupts() {
        let mut a = InputArbiter::new();
        let ours = UserEvent {
            kind: UserEventKind::MouseDown,
            tag: EVENT_TAG,
            t: 0.0,
        };
        assert_eq!(a.observe(ours, true), Decision::Ignore);
        assert_eq!(
            a.observe(
                UserEvent {
                    kind: UserEventKind::MouseDown,
                    tag: 0,
                    t: 0.1
                },
                true
            ),
            Decision::Interrupt
        );
        assert_eq!(a.observe(key(false, 0.2), false), Decision::Ignore);
        let mv = |t| UserEvent {
            kind: UserEventKind::MouseMove,
            tag: 0,
            t,
        };
        assert_eq!(a.observe(mv(1.0), true), Decision::Ignore);
        assert_eq!(a.observe(mv(1.1), true), Decision::Ignore);
        assert_eq!(a.observe(mv(1.2), true), Decision::Interrupt);
    }

    #[test]
    fn modes_gate_commands() {
        assert!(check_mode(Mode::DryRun, Some(Mode::DryRun), false, false).is_ok());
        assert!(check_mode(Mode::DryRun, Some(Mode::Drive), true, true).is_err());
        assert_eq!(
            check_mode(Mode::Background, None, false, false),
            Err("no_target_app".into())
        );
        assert!(check_mode(Mode::Drive, None, false, true).is_err());
        assert!(check_mode(Mode::Drive, None, true, false).is_ok());
        assert!(
            check_mode(Mode::Guide, None, true, true).is_err(),
            "guide never acts, even bound and consented"
        );
        assert!(check_mode(Mode::Guide, Some(Mode::Guide), true, true).is_err());
        assert_eq!(ConfirmPolicy::default(), ConfirmPolicy::Deny);
    }

    #[test]
    fn an_asked_confirmation_waits_the_shorter_countdown() {
        assert_eq!(confirm_wait(60.0, 8.0), 8.0);
        assert_eq!(confirm_wait(3.0, 8.0), 3.0);
        assert_eq!(confirm_wait(f64::NAN, 8.0), 8.0);
        assert_eq!(confirm_wait(60.0, 0.0), 10.0);
        assert_eq!(confirm_wait(-1.0, f64::INFINITY), 10.0);
    }

    #[test]
    fn a_long_question_gets_fifteen_seconds_and_a_short_one_its_limit() {
        assert_eq!(confirm_wait_detail(60.0, 12.0, false), 12.0);
        assert_eq!(confirm_wait_detail(60.0, 12.0, true), 15.0);
        assert_eq!(confirm_wait_detail(30.0, 12.0, true), 15.0);
        assert_eq!(confirm_wait_detail(10.0, 12.0, true), 10.0);
        assert_eq!(confirm_wait_detail(60.0, 30.0, true), 30.0);
        assert_eq!(confirm_wait_detail(60.0, 3600.0, true), 60.0);
        assert_eq!(confirm_wait_detail(60.0, 0.0, true), 15.0);
    }
}
