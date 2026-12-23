//! The OS seams. Each client implements these for its platform; `fakes`
//! implements them for tests on any OS.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use crate::open::{self, OpenOutcome, OpenRequest};
use crate::plan::PlannedEvent;
use crate::privacy::{AxNode, CapturePlan, ProcessProbe, TargetBinding, WindowInfo};
use crate::protocol::{AxElement, DisplayInfo, Mode, SystemAction};

/// How long a `system` line may take: a monitor answers slowly over its cable.
pub const SYSTEM_TIMEOUT: Duration = Duration::from_secs(3);

/// A `system` line at work on another thread. The command thread polls the
/// result; dropping this cancels what has not reached the screen yet.
pub struct SystemWork {
    reply: Receiver<Result<(), String>>,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

impl SystemWork {
    pub fn new(reply: Receiver<Result<(), String>>, cancelled: Arc<AtomicBool>, deadline: Instant) -> Self {
        Self {
            reply,
            cancelled,
            deadline,
        }
    }

    pub(crate) fn poll(&self) -> Option<Result<(), String>> {
        match self.reply.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Disconnected) => Some(Err("system_failed".into())),
            Err(TryRecvError::Empty) if Instant::now() >= self.deadline => Some(Err("system_timeout".into())),
            Err(TryRecvError::Empty) => None,
        }
    }
}

impl Drop for SystemWork {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

/// An `open` on its way: a program takes seconds to show its window. The
/// session thread polls the answer and goes on listening meanwhile. Nothing
/// takes it back once the OS was asked: dropping this forgets the answer.
pub struct OpenWork(Receiver<Result<OpenOutcome, String>>);

const OPEN_STOPPED: &str = "open_failed: the launcher stopped";

impl OpenWork {
    pub fn new(reply: Receiver<Result<OpenOutcome, String>>) -> Self {
        Self(reply)
    }

    /// The answer of a backend that opens at once.
    pub fn done(result: Result<OpenOutcome, String>) -> Self {
        let (send, reply) = channel();
        let _ = send.send(result);
        Self(reply)
    }

    pub fn wait(self) -> Result<OpenOutcome, String> {
        self.0.recv().unwrap_or_else(|_| Err(OPEN_STOPPED.into()))
    }

    pub(crate) fn poll(&self) -> Option<Result<OpenOutcome, String>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Disconnected) => Some(Err(OPEN_STOPPED.into())),
            Err(TryRecvError::Empty) => None,
        }
    }
}

/// One encoded frame.
#[derive(Debug, Clone)]
pub struct Frame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The process the pixels came from: Some(binding) for a Private-mode
    /// frame built only from that process's windows, None for full screen.
    pub owner: Option<TargetBinding>,
}

pub trait Capture {
    /// Re-read the display layout before bounds are used for a frame
    /// (#748). Default: no-op for backends that already read live
    /// coordinates (X11) or cannot change (portal snapshots). The session
    /// calls this at the top of every capture cycle.
    fn refresh(&mut self) {}
    fn displays(&self) -> Vec<DisplayInfo>;
    /// `[x, y, w, h]` of a display in global points.
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]>;
    /// Full screen only: the display to capture this cycle, read after
    /// `refresh` (Windows: the monitor under the pointer, so capture follows
    /// the user between monitors). None, the default, keeps the session's
    /// display. Private mode never asks.
    fn active_display(&self) -> Option<u32> {
        None
    }
    /// Top-level windows with their owning process (for Private mode).
    fn windows(&self) -> Vec<WindowInfo>;
    /// A frame of `plan` is wanted soon: someone is speaking to Heffy. A
    /// backend that has to learn something about the windows before a frame
    /// can use them (Windows: the password scan) starts now and never waits
    /// for it here, so the request does not wait for it later.
    fn prepare(&mut self, plan: &CapturePlan) {
        let _ = plan;
    }
    /// A grab is about to change which of the app's own windows screen
    /// capture may show (Windows hides them for the grab). Backends that keep
    /// queued frames should take what they already have now.
    fn before_affinity_change(&mut self) {}
    /// The app's own windows (or their visibility) just changed for capture
    /// at `since`. Backends that cache frames must only return a frame the
    /// compositor rendered after `since`; when they cannot prove that (no new
    /// frame, an empty frame, a read error, an unknown timestamp) the frame
    /// is not fresh and `Guarded` holds it as `HELD` (S8/S11c).
    fn after_affinity_change(&mut self, since: Instant) {
        let _ = since;
    }
    /// Whether the last `grab` returned a frame composed after the last
    /// `after_affinity_change`. Backends that keep no cached frames are fresh
    /// by default; a backend whose frame could be stale returns false.
    fn frame_fresh(&self) -> bool {
        true
    }
    /// Capture what `plan` allows: its region, masked to `plan.keep` when set.
    /// Windows: Windows.Graphics.Capture (per window in Private mode).
    /// Linux: X11 per-window capture, or the ScreenCast portal on Wayland.
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String>;
    /// A line for the local log about the last grab, when there is news
    /// (Windows: which windows the password scan blacked out).
    fn take_note(&mut self) -> Option<String> {
        None
    }
    /// The pointer in global points, for `client.state` when no UI reports
    /// it. None (the default): the session sends no state of its own.
    fn pointer(&self) -> Option<[f64; 2]> {
        None
    }
    /// The app instance in front (the owner of the foreground window), for
    /// `client.state.frontmost_app` when no UI reports it. Only the target's
    /// name is ever sent (`privacy::frontmost_for_wire`).
    fn frontmost(&self) -> Option<TargetBinding> {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AxAction {
    Press,
    Focus,
    Insert(String),
}

/// The element with keyboard focus, for `client.state.ax_focus`: what Space
/// or Return would press. Never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focused {
    /// The role as the element table names it ("field", "button"), or
    /// [`SECURE_ROLE`] for a password field.
    pub role: String,
    /// Its name (name, help text, else its nearest named ancestor), at most
    /// [`FOCUS_NAME_CHARS`] characters; "" when it has none.
    pub title: String,
    /// The title and text of the dialog around it.
    pub context: Option<String>,
    /// The file name of the program it belongs to (`WindowsTerminal.exe`),
    /// at most [`FOCUS_PROGRAM_CHARS`] characters, never a path; None when
    /// the backend cannot tell.
    pub program: Option<String>,
    /// Id of a known site in the focused browser window.
    pub page: Option<&'static str>,
    /// `Some("ancestor")` when `title` is a named ancestor's, not the
    /// element's own name: the brain then does not know what a click there
    /// presses (S12). None when the name is its own or empty.
    pub named_by: Option<&'static str>,
}

/// The role a focused password field is reported with: its name is sent,
/// its value never.
pub const SECURE_ROLE: &str = "securefield";
/// The longest focus name sent (as on macOS).
pub const FOCUS_NAME_CHARS: usize = 120;
/// The longest dialog context sent.
pub const FOCUS_CONTEXT_CHARS: usize = 300;
/// The longest program file name sent.
pub const FOCUS_PROGRAM_CHARS: usize = 64;

pub trait Accessibility {
    /// The bound target's accessibility tree, rects in pixels of the frame
    /// that shows `region` at `frame` size. Reads only that process.
    /// Windows: UI Automation. Linux: AT-SPI.
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String>;
    /// The window in front and its app, read like [`tree`], for a session that
    /// shows the whole screen. Only that one window: another window of the
    /// app may lie behind it. None on one of Heffy's own windows, with nothing
    /// in front, or when the backend cannot tell (the default).
    ///
    /// [`tree`]: Accessibility::tree
    fn front_tree(&mut self, region: [f64; 4], frame: [u32; 2]) -> Option<(TargetBinding, Vec<AxNode>)> {
        let _ = (region, frame);
        None
    }
    /// Act on an element without the pointer (invoke, focus, set value).
    /// Returns the `observed.via` value: ax-press, ax-focus, ax-insert, ax-value.
    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String>;
    /// The focused element of `target` (Private mode), or of the app in
    /// front without one. None when another app has focus while a target is
    /// bound (its element never leaves the client), when nothing has focus,
    /// or when the backend cannot tell (the default).
    fn focused(&mut self, target: Option<TargetBinding>) -> Option<Focused> {
        let _ = target;
        None
    }
    /// The control under global point `at`, reported like [`focused`]
    /// (role, name else its nearest named ancestor, the dialog around it,
    /// the program), never a value (S12). None on one of Heffy's own
    /// windows, on another app than `target` when one is bound, on nothing,
    /// or when the backend cannot tell (the default).
    ///
    /// [`focused`]: Accessibility::focused
    fn at(&mut self, at: [f64; 2], target: Option<TargetBinding>) -> Option<Focused> {
        let _ = (at, target);
        None
    }
    /// Whether [`at`](Accessibility::at) can answer: the client then sends
    /// the `ax.at` capability.
    fn names_points(&self) -> bool {
        false
    }
}

pub trait Input {
    /// `input_backend` in session.create.
    fn name(&self) -> &'static str;
    /// Whether this computer can be locked and its screen made brighter or
    /// darker (capability `system.basic`).
    fn can_run_system(&self) -> bool {
        false
    }
    fn start_system(&mut self, _action: SystemAction) -> Result<SystemWork, String> {
        Err("system_unsupported".into())
    }
    /// Post events. Background mode delivers to `target` only (no pointer
    /// takeover); drive mode posts system input. Returns `observed.via`.
    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String>;
    /// Keys and buttons the agent holds down now (`plan::Held::names`). A
    /// backend that posts system input tracks them, leaves them out of its
    /// "user holds a modifier" check, and lets go of them in `release_all`.
    fn held(&self) -> Vec<String> {
        Vec::new()
    }
    /// Let go of everything the agent holds; returns what was released. The
    /// session calls it on Esc twice, user takeover, a failed post, `release
    /// all` and exit. A backend whose post fails part way through also
    /// releases before returning the error.
    fn release_all(&mut self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Let go as a stop does (Esc twice, takeover, a failed post, exit): a
    /// held mouse button first goes back to where it went down
    /// (`Held::let_go_events`), so the control it was dragged onto does not
    /// fire. Backends that hold a button override it.
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        self.release_all()
    }
    /// Whether [`Input::open`] works: the session then advertises the
    /// `open` capability and the brain plans `open "Name"` lines.
    fn can_open(&self) -> bool {
        false
    }
    /// `open "..."`: posts no input events. Dry-run only resolves the name;
    /// Background never brings anything forward; Drive brings what it
    /// opened forward. With a target, only that app (or a web link in it,
    /// when it is a browser) is opened: anything else is `off_target_app`.
    /// Errors: `open_not_found`, `off_target_app`, `open_failed: ...`.
    fn open(&mut self, req: &OpenRequest) -> Result<OpenOutcome, String> {
        let _ = req;
        Err(open::UNSUPPORTED.into())
    }
    /// [`Input::open`] without waiting until it is done.
    fn start_open(&mut self, req: &OpenRequest) -> OpenWork {
        OpenWork::done(self.open(req))
    }
}

/// Every OS seam a client needs, boxed so the session is OS-neutral.
pub struct Backends {
    pub capture: Box<dyn Capture>,
    pub ax: Box<dyn Accessibility>,
    pub input: Box<dyn Input>,
    pub probe: Box<dyn ProcessProbe>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn work_answers_once_the_os_does_and_gives_up_at_the_deadline() {
        let (send, reply) = mpsc::channel();
        let work = SystemWork::new(reply, Arc::default(), Instant::now() + SYSTEM_TIMEOUT);
        assert_eq!(work.poll(), None);
        send.send(Ok(())).unwrap();
        assert_eq!(work.poll(), Some(Ok(())));

        let (_send, reply) = mpsc::channel();
        let work = SystemWork::new(reply, Arc::default(), Instant::now());
        assert_eq!(work.poll(), Some(Err("system_timeout".into())));

        let (send, reply) = mpsc::channel();
        drop(send);
        let work = SystemWork::new(reply, Arc::default(), Instant::now() + SYSTEM_TIMEOUT);
        assert_eq!(work.poll(), Some(Err("system_failed".into())));
    }

    #[test]
    fn dropping_the_work_tells_its_thread_to_stop() {
        let (_send, reply) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        drop(SystemWork::new(
            reply,
            cancelled.clone(),
            Instant::now() + SYSTEM_TIMEOUT,
        ));
        assert!(cancelled.load(Ordering::Acquire));
    }
}
