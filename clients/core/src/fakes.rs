//! Fake OS backends: a fixture frame, a scripted accessibility tree, an input
//! recorder. They run on any OS and never touch the real screen, pointer or
//! keyboard, so the whole client is testable on a Mac.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Instant;

use crate::backend::{
    Accessibility, AxAction, Backends, Capture, Focused, Frame, Input, OpenWork, SYSTEM_TIMEOUT, SystemWork,
};
use crate::open::{OpenOutcome, OpenRequest};
use crate::plan::{Held, PlannedEvent};
use crate::privacy::{AxNode, CapturePlan, ProcessProbe, TargetBinding, WindowInfo};
use crate::protocol::{AxElement, DisplayInfo, Mode, SystemAction};

/// 1280x800 JPEG: white, a blue button-sized block in the middle.
pub const FIXTURE_JPEG: &[u8] = include_bytes!("../fixtures/frame.jpg");
pub const FIXTURE_SIZE: [u32; 2] = [1280, 800];

pub struct FakeCapture {
    pub display: DisplayInfo,
    pub windows: Vec<WindowInfo>,
    /// The owner the next frames report (Private mode). None = full screen.
    pub owner: Option<TargetBinding>,
    pub grabs: Rc<RefCell<u32>>,
    pub pointer: Rc<RefCell<Option<[f64; 2]>>>,
}

impl FakeCapture {
    pub fn new() -> Self {
        FakeCapture {
            display: DisplayInfo {
                id: 1,
                width_pt: 1280.0,
                height_pt: 800.0,
                scale: 1.0,
                origin: [0.0, 0.0],
            },
            windows: Vec::new(),
            owner: None,
            grabs: Rc::new(RefCell::new(0)),
            pointer: Rc::new(RefCell::new(None)),
        }
    }
}

impl Default for FakeCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl Capture for FakeCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        vec![self.display.clone()]
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        (display == self.display.id).then_some([
            self.display.origin[0],
            self.display.origin[1],
            self.display.width_pt,
            self.display.height_pt,
        ])
    }
    fn windows(&self) -> Vec<WindowInfo> {
        self.windows.clone()
    }
    fn pointer(&self) -> Option<[f64; 2]> {
        *self.pointer.borrow()
    }
    fn frontmost(&self) -> Option<TargetBinding> {
        self.owner
    }
    fn grab(&mut self, _display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        *self.grabs.borrow_mut() += 1;
        // The fixture stands in for whatever the plan allows; Private-mode
        // frames report the owner the test set.
        let owner = if plan.keep.is_some() { self.owner } else { None };
        Ok(Frame {
            jpeg: FIXTURE_JPEG.to_vec(),
            width: FIXTURE_SIZE[0],
            height: FIXTURE_SIZE[1],
            owner,
        })
    }
}

#[derive(Default)]
pub struct FakeAccessibility {
    pub tree: Rc<RefCell<Vec<AxNode>>>,
    pub acted: Rc<RefCell<Vec<(String, AxAction)>>>,
    pub reads: Rc<RefCell<Vec<TargetBinding>>>,
    /// What `focused` answers, and every target it was asked about.
    pub focus: Rc<RefCell<Option<Focused>>>,
    pub focus_reads: Rc<RefCell<Vec<Option<TargetBinding>>>>,
    /// What `at` answers, every point it was asked about, and whether it
    /// can answer at all (the `ax.at` capability; off by default).
    pub under: Rc<RefCell<Option<Focused>>>,
    /// The app whose window is in front, for a whole-screen session.
    pub front: Rc<RefCell<Option<TargetBinding>>>,
    pub under_reads: PointReads,
    pub points: Rc<RefCell<bool>>,
}

impl Accessibility for FakeAccessibility {
    fn tree(&mut self, target: TargetBinding, _region: [f64; 4], _frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.reads.borrow_mut().push(target);
        Ok(self.tree.borrow().clone())
    }
    fn front_tree(&mut self, _region: [f64; 4], _frame: [u32; 2]) -> Option<(TargetBinding, Vec<AxNode>)> {
        Some(((*self.front.borrow())?, self.tree.borrow().clone()))
    }
    fn act(&mut self, _target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        let name = element.title.clone().or(element.label.clone()).unwrap_or_default();
        self.acted.borrow_mut().push((name, action.clone()));
        Ok(match action {
            AxAction::Press => "ax-press",
            AxAction::Focus => "ax-focus",
            AxAction::Insert(_) => "ax-insert",
        })
    }
    fn focused(&mut self, target: Option<TargetBinding>) -> Option<Focused> {
        self.focus_reads.borrow_mut().push(target);
        self.focus.borrow().clone()
    }
    fn at(&mut self, at: [f64; 2], target: Option<TargetBinding>) -> Option<Focused> {
        self.under_reads.borrow_mut().push((at, target));
        self.under.borrow().clone()
    }
    fn names_points(&self) -> bool {
        *self.points.borrow()
    }
}

/// Every point `at` was asked about, with the target it was asked for.
pub type PointReads = Rc<RefCell<Vec<([f64; 2], Option<TargetBinding>)>>>;

/// What the fake launcher answers to `open`: Some makes the input backend
/// say it can open (`open` capability), and every request is recorded as
/// (text, mode, target name).
pub type FakeOpener = Rc<RefCell<Option<Box<dyn FnMut(&OpenRequest) -> Result<OpenOutcome, String>>>>>;
/// Some: the fake takes its time over an `open`. Its answers wait here for the test to call them.
pub type SlowOpen = Rc<RefCell<Option<Vec<Box<dyn FnOnce()>>>>>;
/// What the fake opened: text, mode and the target's name.
pub type FakeOpened = Rc<RefCell<Vec<(String, Mode, Option<String>)>>>;

/// What the fake does with `system` lines (lock, brightness).
#[derive(Default)]
pub struct FakeSystem {
    /// What the OS answers; None: it never does.
    pub answer: Option<Result<(), String>>,
    pub asked: Vec<SystemAction>,
    /// Set when the session gave up on the last one asked.
    pub cancelled: Arc<AtomicBool>,
    unanswered: Vec<mpsc::Sender<Result<(), String>>>,
}

impl FakeSystem {
    pub fn new(answer: Option<Result<(), String>>) -> FakeSystem {
        FakeSystem {
            answer,
            ..Default::default()
        }
    }
}

/// Records what would be posted and what the agent would hold. `fail_after`
/// makes the next post stop after that many events, like a SendInput call
/// that Windows cuts short; the fake then releases, as a real backend must.
#[derive(Default)]
pub struct FakeInput {
    /// None: this computer runs no `system` lines.
    pub system: Rc<RefCell<Option<FakeSystem>>>,
    pub posted: Rc<RefCell<Vec<(Mode, PlannedEvent)>>>,
    pub held: Rc<RefCell<Held>>,
    /// Every release, with what it let go of.
    pub released: Rc<RefCell<Vec<Vec<String>>>>,
    pub fail_after: Rc<RefCell<Option<usize>>>,
    pub opener: FakeOpener,
    pub opened: FakeOpened,
    pub slow_open: SlowOpen,
}

impl Input for FakeInput {
    fn can_run_system(&self) -> bool {
        self.system.borrow().is_some()
    }
    fn start_system(&mut self, action: SystemAction) -> Result<SystemWork, String> {
        let mut system = self.system.borrow_mut();
        let system = system.as_mut().ok_or("system_unsupported")?;
        system.asked.push(action);
        system.cancelled = Arc::default();
        let (send, reply) = mpsc::channel();
        match &system.answer {
            Some(answer) => drop(send.send(answer.clone())),
            None => system.unanswered.push(send),
        }
        Ok(SystemWork::new(
            reply,
            system.cancelled.clone(),
            Instant::now() + SYSTEM_TIMEOUT,
        ))
    }
    fn can_open(&self) -> bool {
        self.opener.borrow().is_some()
    }
    fn open(&mut self, req: &OpenRequest) -> Result<OpenOutcome, String> {
        self.opened
            .borrow_mut()
            .push((req.text.to_string(), req.mode, req.target.map(|(_, n)| n.to_string())));
        match self.opener.borrow_mut().as_mut() {
            Some(open) => open(req),
            None => Err(crate::open::UNSUPPORTED.into()),
        }
    }
    fn start_open(&mut self, req: &OpenRequest) -> OpenWork {
        let answer = self.open(req);
        let Some(waiting) = &mut *self.slow_open.borrow_mut() else {
            return OpenWork::done(answer);
        };
        let (send, reply) = mpsc::channel();
        waiting.push(Box::new(move || drop(send.send(answer))));
        OpenWork::new(reply)
    }
    fn name(&self) -> &'static str {
        "fake"
    }
    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        assert!(
            !mode.posts_nothing(),
            "dry-run and guide must never reach an input backend"
        );
        let cut = self.fail_after.borrow_mut().take();
        if cut == Some(0) {
            // Nothing was posted at all: a confirmed no-effect refusal.
            return Err("bad_command: the fake input posted nothing".into());
        }
        for e in events.iter().take(cut.unwrap_or(usize::MAX)) {
            self.posted.borrow_mut().push((mode, e.clone()));
            self.held.borrow_mut().apply(e);
        }
        if cut.is_some_and(|n| n < events.len()) {
            self.release_all()?;
            return Err("input: blocked part way (fake)".into());
        }
        Ok(if mode == Mode::Background && target.is_some() {
            "pid-events"
        } else {
            "hid-events"
        })
    }
    fn held(&self) -> Vec<String> {
        self.held.borrow().names()
    }
    fn release_all(&mut self) -> Result<Vec<String>, String> {
        let ups = self.held.borrow().release_events();
        self.release_with(ups)
    }
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        let ups = self.held.borrow().let_go_events();
        self.release_with(ups)
    }
}

impl FakeInput {
    fn release_with(&mut self, ups: Vec<PlannedEvent>) -> Result<Vec<String>, String> {
        let names = self.held.borrow().names();
        let mode = self.posted.borrow().last().map(|(m, _)| *m).unwrap_or(Mode::Drive);
        self.posted.borrow_mut().extend(ups.into_iter().map(|e| (mode, e)));
        self.held.borrow_mut().clear();
        self.released.borrow_mut().push(names.clone());
        Ok(names)
    }
}

#[derive(Default, Clone)]
pub struct FakeProbe {
    pub alive: Rc<RefCell<HashMap<u32, u64>>>,
}

impl ProcessProbe for FakeProbe {
    fn start_time(&self, pid: u32) -> Option<u64> {
        self.alive.borrow().get(&pid).copied()
    }
}

/// Handles to inspect the fakes after they are boxed into `Backends`.
pub struct FakeHandles {
    pub grabs: Rc<RefCell<u32>>,
    pub tree: Rc<RefCell<Vec<AxNode>>>,
    pub acted: Rc<RefCell<Vec<(String, AxAction)>>>,
    pub ax_reads: Rc<RefCell<Vec<TargetBinding>>>,
    pub posted: Rc<RefCell<Vec<(Mode, PlannedEvent)>>>,
    pub held: Rc<RefCell<Held>>,
    pub released: Rc<RefCell<Vec<Vec<String>>>>,
    pub fail_after: Rc<RefCell<Option<usize>>>,
    pub alive: Rc<RefCell<HashMap<u32, u64>>>,
    pub focus: Rc<RefCell<Option<Focused>>>,
    pub focus_reads: Rc<RefCell<Vec<Option<TargetBinding>>>>,
    pub under: Rc<RefCell<Option<Focused>>>,
    pub front: Rc<RefCell<Option<TargetBinding>>>,
    pub under_reads: PointReads,
    pub points: Rc<RefCell<bool>>,
    pub opener: FakeOpener,
    pub opened: FakeOpened,
    pub slow_open: SlowOpen,
    pub system: Rc<RefCell<Option<FakeSystem>>>,
    /// What the fake capture reports as the pointer (None: no state of its own).
    pub pointer: Rc<RefCell<Option<[f64; 2]>>>,
}

/// Fake backends. `target` makes the fake capture report frames from that
/// app instance and lists one window for it; it is also alive in the probe.
pub fn backends(target: Option<TargetBinding>) -> (Backends, FakeHandles) {
    let mut capture = FakeCapture::new();
    let probe = FakeProbe::default();
    if let Some(t) = target {
        capture.owner = Some(t);
        capture.windows.push(WindowInfo {
            owner: t,
            rect: [100.0, 100.0, 800.0, 500.0],
            on_screen: true,
        });
        probe.alive.borrow_mut().insert(t.pid, t.start_time);
    }
    let ax = FakeAccessibility::default();
    let input = FakeInput::default();
    let handles = FakeHandles {
        grabs: capture.grabs.clone(),
        tree: ax.tree.clone(),
        acted: ax.acted.clone(),
        ax_reads: ax.reads.clone(),
        posted: input.posted.clone(),
        held: input.held.clone(),
        released: input.released.clone(),
        fail_after: input.fail_after.clone(),
        alive: probe.alive.clone(),
        focus: ax.focus.clone(),
        focus_reads: ax.focus_reads.clone(),
        under: ax.under.clone(),
        front: ax.front.clone(),
        under_reads: ax.under_reads.clone(),
        points: ax.points.clone(),
        opener: input.opener.clone(),
        system: input.system.clone(),
        opened: input.opened.clone(),
        slow_open: input.slow_open.clone(),
        pointer: capture.pointer.clone(),
    };
    (
        Backends {
            capture: Box::new(capture),
            ax: Box::new(ax),
            input: Box::new(input),
            probe: Box::new(probe),
        },
        handles,
    )
}
