//! A whole client session against a scripted brain in memory, with the fake
//! OS backends. Nothing on this machine is captured or touched.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use heffy_client_core::backend::{AxAction, Focused, Input};
use heffy_client_core::fakes::{self, FakeHandles, FakeSystem};
use heffy_client_core::media;
use heffy_client_core::plan::PlannedEvent;
use heffy_client_core::privacy::{AxNode, CaptureScope, TargetBinding};
use heffy_client_core::protocol::*;
use heffy_client_core::safety::{ConfirmPolicy, Decision, UserEvent, UserEventKind};
use heffy_client_core::transport::{Incoming, MemTransport, Transport, mem_pair};
use heffy_client_core::{Client, ClientConfig, SessionEvent};
use serde_json::{Value, json};

const APP: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};
const T: Duration = Duration::from_millis(200);

struct Brain(MemTransport);

impl Brain {
    fn say(&mut self, kind: &str, data: Value) {
        let env = json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
        self.0.send_text(env.to_string()).unwrap();
    }
    /// The next text event from the client (binary frames are returned as `media`).
    fn next(&mut self) -> (String, Value) {
        match self.0.recv(T).unwrap().expect("client sent nothing") {
            Incoming::Text(t) => {
                let v: Value = serde_json::from_str(&t).unwrap();
                (v["type"].as_str().unwrap().to_string(), v["data"].clone())
            }
            Incoming::Binary(b) => {
                let (kind, ts, seq, _) = media::decode(&b).unwrap();
                ("media".into(), json!({"kind": kind as u8, "ts": ts, "seq": seq}))
            }
            Incoming::Closed => panic!("closed"),
        }
    }
    fn expect(&mut self, kind: &str) -> Value {
        let (k, d) = self.next();
        assert_eq!(k, kind, "{d}");
        d
    }
    fn idle(&mut self) -> bool {
        self.0.recv(Duration::from_millis(20)).unwrap().is_none()
    }
    /// The next message that has arrived, if any.
    fn waiting(&mut self) -> Option<String> {
        self.0
            .recv(Duration::from_millis(20))
            .unwrap()
            .map(|m| format!("{m:?}"))
    }
}

fn session(mode: Mode, private: bool) -> (Client<MemTransport>, Brain, FakeHandles) {
    let (client_end, brain_end) = mem_pair();
    let (backends, handles) = fakes::backends(private.then_some(APP));
    let mut cfg = ClientConfig::new("heffy-test/0.1");
    cfg.mode = mode;
    if private {
        cfg.scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
    }
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(cfg, client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    let create = brain.expect("session.create");
    assert_eq!(create["mode"], json!(mode.as_str()));
    (c, brain, handles)
}

fn command(brain: &mut Brain, c: &mut Client<MemTransport>, cmds: Value) -> Vec<Value> {
    brain.say("computer.commands", json!({ "cmds": cmds }));
    c.pump(T).unwrap();
    brain.expect("computer.command.results")["results"]
        .as_array()
        .unwrap()
        .clone()
}

fn button(title: &str, rect: [i64; 4], enabled: bool) -> AxNode {
    AxNode {
        role: "button".into(),
        title: Some(title.into()),
        enabled,
        owner: Some(APP),
        rect,
        ..Default::default()
    }
}

#[test]
fn frames_say_they_were_captured_after_the_inputs_before_them() {
    // The brain's settle counts a frame captured after a command's `at` as
    // showing that command, even when the frame beats the acknowledgement.
    let (mut c, mut brain, _h) = session(Mode::DryRun, false);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    let first = brain.expect("media.frame.meta")["captured"].as_f64().unwrap();
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c1", "line": "click 640 360", "frame_seq": 1, "mode": "dry-run"}]),
    );
    let at = r[0]["at"].as_f64().unwrap();
    assert!(first <= at);
    std::thread::sleep(Duration::from_millis(2));
    assert!(c.capture_once().unwrap());
    let ts = brain.expect("media")["ts"].as_f64().unwrap();
    let captured = brain.expect("media.frame.meta")["captured"].as_f64().unwrap();
    assert!(at < captured && captured <= ts, "{at} < {captured} <= {ts}");
}

#[test]
fn commands_inherit_the_batch_frame_unless_they_name_their_own() {
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    assert!(c.capture_once().unwrap());
    assert_eq!(brain.expect("media")["seq"], 1);
    brain.expect(ev::FRAME_META);
    let mut send = |batch| {
        brain.say(ev::COMMANDS, batch);
        c.pump(T).unwrap();
        brain.expect(ev::COMMAND_RESULTS)["results"].take()
    };

    let results = send(json!({"frame_seq": 1, "cmds": [
        {"cmd_id": "batch", "line": "click 10 20"},
        {"cmd_id": "legacy", "line": "click 10 20", "seq": 99},
        {"cmd_id": "own", "line": "click 10 20", "frame_seq": 0, "seq": 1}
    ]}));
    assert_eq!(results[0]["ok"], true, "{results}");
    assert_eq!(results[0]["observed"]["planned"][0], "mouse_move 10.5 20.5");
    assert_eq!(results[1]["ok"], true);
    assert_eq!(results[2]["error"], "no_frame_mapping");

    let results = send(json!({"frame_seq": 99, "cmds": [
        {"cmd_id": "override", "line": "click 10 20", "frame_seq": 1},
        {"cmd_id": "unavailable", "line": "click 10 20", "seq": 1}
    ]}));
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[1]["error"], "no_frame_mapping");

    let results = send(json!({"cmds": [
        {"cmd_id": "legacy", "line": "click 10 20", "seq": 1},
        {"cmd_id": "missing", "line": "click 10 20"}
    ]}));
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[1]["error"], "no_frame_mapping");
    assert!(h.posted.borrow().is_empty());
}

#[test]
fn full_screen_dry_run_plans_and_posts_nothing() {
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    assert!(c.capture_once().unwrap());
    assert_eq!(brain.expect("media")["seq"], json!(1));
    let meta = brain.expect("media.frame.meta");
    assert_eq!((meta["width"].clone(), meta.get("region")), (json!(1280), None));
    assert!(brain.idle(), "no element table without a bound target");
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "click 640 360", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c2", "line": "type \"hello\"", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c3", "line": "say \"hi\"", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c4", "line": "click 640 360", "frame_seq": 99, "mode": "dry-run"},
            {"cmd_id": "c5", "line": "click 640 360", "frame_seq": 1, "mode": "drive"},
            {"cmd_id": "c6", "line": "press #1", "frame_seq": 1, "mode": "dry-run", "element": {"table": "t1", "n": 1}},
        ]),
    );
    assert_eq!(r[0]["observed"]["via"], json!("dry-run"));
    assert_eq!(
        r[0]["observed"]["planned"],
        json!(["mouse_move 640.5 360.5", "mouse_down left", "mouse_up left"])
    );
    assert_eq!(r[1]["observed"]["planned"], json!(["unicode 5 chars"]));
    assert_eq!(r[2]["observed"]["via"], json!("noop"));
    assert_eq!(r[3]["error"], json!("no_frame_mapping"));
    assert!(r[4]["error"].as_str().unwrap().starts_with("bad_command: mode drive"));
    assert_eq!(r[5]["error"], json!("no_target_app"));
    assert!(h.posted.borrow().is_empty(), "dry-run never posts");
    assert!(h.ax_reads.borrow().is_empty(), "no app is read without a target");
}

#[allow(clippy::type_complexity)]
#[test]
fn a_line_hook_answers_the_lines_the_client_handles_itself() {
    use heffy_client_core::session::LineContext;
    use std::sync::{Arc, Mutex};
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    type SeenLines = Arc<Mutex<Vec<(String, Option<LineContext>)>>>;
    let seen: SeenLines = Arc::default();
    let s2 = seen.clone();
    c.set_line_hook(Box::new(move |cmd: &WireCommand, ctx: &LineContext| {
        s2.lock().unwrap().push((cmd.line.clone(), Some(*ctx)));
        match cmd.line.split_whitespace().next() {
            Some("box") => Some(Ok(json!({"via": "overlay"}))),
            Some("label") => Some(Err("draw_paused: the user turned drawing off".into())),
            _ => None,
        }
    }));
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "box 10 20 30 40", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c2", "line": "label 1 2 \"x\"", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c3", "line": "click 640 360", "frame_seq": 1, "mode": "dry-run"},
        ]),
    );
    assert_eq!(r[0]["ok"], json!(true));
    assert_eq!(r[0]["observed"]["via"], json!("overlay"));
    assert_eq!(r[1]["ok"], json!(false));
    assert_eq!(r[1]["error"], json!("draw_paused: the user turned drawing off"));
    assert_eq!(
        r[2]["observed"]["via"],
        json!("dry-run"),
        "other lines still run as before"
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    let ctx = seen[0].1.unwrap();
    assert_eq!(
        ctx.mapping.map(|m| m.frame),
        Some([1280, 800]),
        "the frame's mapping comes with the line"
    );
    assert_eq!(ctx.element, None);
    // The session's own mode check comes with it: a hook that acts runs it.
    assert_eq!((ctx.session_mode, ctx.bound), (Mode::DryRun, false));
    assert!(ctx.may_act(Some(Mode::Drive)).unwrap_err().contains("dry-run session"));
    assert!(ctx.may_act(Some(Mode::DryRun)).is_ok());
    assert!(h.posted.borrow().is_empty());
}

#[test]
fn confirmations_are_denied_and_queries_never_read_other_apps() {
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    assert_eq!(c.cfg.confirm, ConfirmPolicy::Deny);
    brain.say(
        "confirm.request",
        json!({"confirm_id": "k1", "cmd_id": "c1", "summary": "press return (send)", "countdown_s": 60}),
    );
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k1", "approved": false})
    );
    brain.say("ax.query", json!({"query_id": "q1"}));
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("ax.result"),
        json!({"query_id": "q1", "app": null, "elements": []})
    );
    assert!(h.ax_reads.borrow().is_empty());
}

#[test]
fn a_whole_screen_session_names_the_controls_of_the_window_in_front() {
    let query = |c: &mut Client<MemTransport>, brain: &mut Brain| {
        brain.say("ax.query", json!({"query_id": "q1"}));
        c.pump(T).unwrap();
        brain.expect("ax.result")
    };
    for (mode, shown) in [(Mode::Background, true), (Mode::Drive, true), (Mode::DryRun, false)] {
        let (mut c, mut brain, h) = session(mode, false);
        let mut field = button("Search", [10, 10, 80, 30], true);
        field.role = "field".into();
        field.value = Some("my private words".into());
        let mut text = button("A long article", [10, 50, 80, 30], true);
        text.role = "text".into();
        let mut foreign = button("Elsewhere", [10, 90, 80, 30], true);
        foreign.owner = None;
        h.tree
            .borrow_mut()
            .extend([field, text, foreign, button("Save", [600, 300, 80, 30], true)]);
        assert!(c.capture_once().unwrap());
        brain.expect("media");
        brain.expect("media.frame.meta");
        // Heffy itself, or nothing, in front.
        assert_eq!(query(&mut c, &mut brain)["elements"], json!([]));
        *h.front.borrow_mut() = Some(APP);
        let r = query(&mut c, &mut brain);
        assert_eq!(r["app"], json!(null));
        let names: Vec<_> = r["elements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["title"].clone())
            .collect();
        assert_eq!(
            names,
            if shown {
                vec![json!("Search"), json!("Save")]
            } else {
                vec![]
            }
        );
        assert_eq!(r.get("frame").is_some_and(|f| !f.is_null()), shown);
        assert!(!r.to_string().contains("private words"));
        assert!(h.ax_reads.borrow().is_empty()); // no bound app was read

        // Too many to be sure that a name stands for one control: none.
        let many = (0..700).map(|i| button(&format!("b{i}"), [i % 500, i / 2, 10, 10], true));
        *h.tree.borrow_mut() = many.collect();
        assert_eq!(query(&mut c, &mut brain)["elements"], json!([]));
    }
}

#[test]
fn private_background_session_acts_on_the_target_without_the_pointer() {
    let (mut c, mut brain, h) = session(Mode::Background, true);
    h.tree.borrow_mut().extend([
        button("Search", [600, 300, 80, 30], true),
        button("Later", [100, 100, 80, 30], false),
    ]);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    let meta = brain.expect("media.frame.meta");
    assert_eq!(meta["region"], json!([92.0, 92.0, 816.0, 516.0]));
    assert_eq!(meta["windows"], json!(1));
    let table = brain.expect("ax.elements");
    assert_eq!(table["table"], json!("t1"));
    assert_eq!(table["elements"][0]["title"], json!("Search"));
    assert_eq!(table["elements"][1]["enabled"], json!(false));
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    assert_eq!(brain.expect("ax.elements")["unchanged"], json!(true));

    let el = |n| json!({"table": "t1", "n": n});
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "press #1", "frame_seq": 2, "mode": "background", "element": el(1)},
            {"cmd_id": "c2", "line": "type #1 \"Jev\"", "frame_seq": 2, "mode": "background", "element": el(1)},
            {"cmd_id": "c3", "line": "press #2", "frame_seq": 2, "mode": "background", "element": el(2)},
            {"cmd_id": "c4", "line": "press #1", "frame_seq": 2, "mode": "background", "element": {"table": "t9", "n": 1}},
            {"cmd_id": "c5", "line": "click 10 10", "frame_seq": 2, "mode": "background"},
        ]),
    );
    assert_eq!(r[0]["observed"]["via"], json!("ax-press"));
    assert_eq!(r[1]["observed"]["via"], json!("ax-insert"));
    assert_eq!(r[2]["error"], json!("element_disabled"));
    assert_eq!(r[3]["error"], json!("stale_target"));
    assert_eq!(r[4]["observed"]["via"], json!("pid-events"));
    assert_eq!(h.acted.borrow().len(), 2);
    assert!(h.posted.borrow().iter().all(|(m, _)| *m == Mode::Background));

    // The element moved: the old table no longer holds.
    h.tree.borrow_mut()[0].rect = [10, 10, 80, 30];
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c6", "line": "press #1", "frame_seq": 2, "mode": "background", "element": el(1)}]),
    );
    assert_eq!(r[0]["error"], json!("stale_target"));
    // Queries answer with the target's elements only.
    brain.say("ax.query", json!({"query_id": "q1"}));
    c.pump(T).unwrap();
    let res = brain.expect("ax.result");
    assert_eq!(res["app"], json!("FixtureApp"));
    assert_eq!(res["elements"].as_array().unwrap().len(), 2);
    assert!(h.ax_reads.borrow().iter().all(|b| *b == APP));
}

#[test]
fn background_refuses_focus_stealing_element_lines_and_says_why() {
    // #747: in Background mode a focus line, or a press on a text field (which
    // focuses it), would pull the target to the front. The client refuses it
    // before the backend is called, and the refusal goes back to the brain as
    // a failed result with a reason, never dropped.
    let (mut c, mut brain, h) = session(Mode::Background, true);
    let field = AxNode {
        role: "field".into(),
        title: Some("Name".into()),
        enabled: true,
        owner: Some(APP),
        rect: [300, 400, 200, 30],
        ..Default::default()
    };
    h.tree
        .borrow_mut()
        .extend([button("Search", [600, 300, 80, 30], true), field]);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    let table = brain.expect("ax.elements");
    assert_eq!(table["elements"][0]["title"], json!("Search"));
    assert_eq!(table["elements"][1]["role"], json!("field"));

    let el = |n| json!({"table": "t1", "n": n});
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "focus #1", "frame_seq": 1, "mode": "background", "element": el(1)},
            {"cmd_id": "c2", "line": "press #2", "frame_seq": 1, "mode": "background", "element": el(2)},
            {"cmd_id": "c3", "line": "focus #2", "frame_seq": 1, "mode": "background", "element": el(2)},
            {"cmd_id": "c4", "line": "press #1", "frame_seq": 1, "mode": "background", "element": el(1)},
            {"cmd_id": "c5", "line": "type #2 \"Ada\"", "frame_seq": 1, "mode": "background", "element": el(2)},
        ]),
    );
    assert_eq!(r.len(), 5, "every line gets a result: {r:?}");
    for (i, id) in ["c1", "c2", "c3"].iter().enumerate() {
        assert_eq!(r[i]["cmd_id"], json!(id));
        assert_eq!(r[i]["ok"], json!(false), "{id} is refused: {}", r[i]);
        let why = r[i]["error"].as_str().expect("a refusal carries its reason");
        assert!(why.starts_with("background_focus: "), "{why}");
        assert!(why.contains("Drive mode"), "the reason says what to do instead: {why}");
    }
    // Pressing a button and typing into a field still run in Background.
    assert_eq!(r[3]["observed"]["via"], json!("ax-press"));
    assert_eq!(r[4]["observed"]["via"], json!("ax-insert"));
    let acted = h.acted.borrow();
    assert_eq!(acted.len(), 2, "the refused lines never reached the backend: {acted:?}");
    assert!(acted.iter().all(|(_, a)| *a != AxAction::Focus));
}

#[test]
fn private_capture_stops_for_good_when_the_pid_is_reused() {
    let (mut c, mut brain, h) = session(Mode::DryRun, true);
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    h.alive.borrow_mut().insert(APP.pid, 999); // same pid, another process
    assert!(!c.capture_once().unwrap());
    h.alive.borrow_mut().insert(APP.pid, APP.start_time);
    assert!(!c.capture_once().unwrap(), "latched");
    assert!(brain.idle(), "nothing sent after the guard tripped");
    assert_eq!(*h.grabs.borrow(), 2);
    assert!(c.log.iter().any(|l| l.contains("pid was reused")));
}

#[test]
fn escape_twice_nacks_and_stops_every_later_command() {
    let (mut c, mut brain, h) = session(Mode::Background, true);
    c.capture_once().unwrap();
    while !brain.idle() {}
    let esc = |t| UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    };
    assert_eq!(c.on_user_event(esc(1.0)).unwrap(), Decision::Ignore);
    assert_eq!(c.on_user_event(esc(1.4)).unwrap(), Decision::KillAll);
    assert_eq!(
        brain.expect("computer.input.nack"),
        json!({"scope": "escape", "cmd_ids": [], "released": []})
    );
    assert!(c.stopped());
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c1", "line": "click 10 10", "frame_seq": 1, "mode": "background"}]),
    );
    assert_eq!(r[0]["ok"], json!(false));
    assert!(h.posted.borrow().is_empty());
    assert!(!c.capture_once().unwrap());
}

#[test]
fn guide_mode_refuses_every_acting_command_and_posts_nothing() {
    let (mut c, mut brain, h) = session(Mode::Guide, true);
    h.tree.borrow_mut().push(button("Search", [600, 300, 80, 30], true));
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    let el = json!({"table": "t1", "n": 1});
    // A brain (buggy or compromised) sending acting lines in guide: every one refused here.
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "click 10 10", "frame_seq": 1, "mode": "guide"},
            {"cmd_id": "c2", "line": "press return", "frame_seq": 1},
            {"cmd_id": "c3", "line": "type \"hi\"", "frame_seq": 1, "mode": "guide"},
            {"cmd_id": "c4", "line": "press #1", "frame_seq": 1, "mode": "guide", "element": el},
            {"cmd_id": "c5", "line": "focus #1", "frame_seq": 1, "mode": "guide", "element": el},
            {"cmd_id": "c6", "line": "scroll 10 10 0 3", "frame_seq": 1, "mode": "guide"},
            {"cmd_id": "c7", "line": "say \"It is the blue button\"", "frame_seq": 1, "mode": "guide"},
        ]),
    );
    for res in &r[..6] {
        assert_eq!(res["ok"], json!(false), "{res}");
        assert_eq!(res["error"], json!("bad_command: guide mode never acts"), "{res}");
    }
    assert_eq!(r[6]["observed"]["via"], json!("noop"), "say is not input");
    assert!(h.posted.borrow().is_empty(), "nothing posted in guide");
    assert!(h.acted.borrow().is_empty(), "no accessibility action in guide");
}

#[test]
fn windows_private_session_announces_the_selected_display_before_the_first_frame() {
    use heffy_client_core::backend::{Capture, Frame};
    use heffy_client_core::privacy::{CapturePlan, WindowInfo};

    struct Screens(fakes::FakeCapture);

    impl Capture for Screens {
        fn displays(&self) -> Vec<DisplayInfo> {
            let screen = |id, origin| DisplayInfo {
                id,
                origin,
                ..self.0.display.clone()
            };
            vec![
                screen(1, [0.0, 0.0]),
                screen(3, [1280.0, 0.0]),
                screen(7, [-1280.0, -200.0]),
            ]
        }
        fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
            let d = self.displays().into_iter().find(|d| d.id == display)?;
            Some([d.origin[0], d.origin[1], d.width_pt, d.height_pt])
        }
        fn windows(&self) -> Vec<WindowInfo> {
            vec![WindowInfo {
                owner: APP,
                rect: [-1280.0, -200.0, 1280.0, 800.0],
                on_screen: true,
            }]
        }
        fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
            self.0.grab(display, plan)
        }
    }

    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "test"}));
    let (mut backends, h) = fakes::backends(Some(APP));
    backends.capture = Box::new(Screens(fakes::FakeCapture {
        owner: Some(APP),
        ..Default::default()
    }));
    let mut cfg = ClientConfig::new("heffy-windows/0.1");
    cfg.scope = CaptureScope::Private {
        display: 7,
        binding: APP,
        name: "FixtureApp".into(),
    };
    let mut c = Client::new(cfg, client_end, backends);
    c.start(T).unwrap();
    let create: SessionCreate = serde_json::from_value(brain.expect("session.create")).unwrap();
    assert_eq!(create.displays.iter().map(|d| d.id).collect::<Vec<_>>(), [7, 1, 3]);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    let meta = brain.expect("media.frame.meta");
    assert_eq!(meta["display"], 7);
    assert_eq!(meta["region"], json!([-1280.0, -200.0, 1280.0, 800.0]));
    brain.expect("ax.elements");
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "p", "line": "click 10 10", "frame_seq": 1, "mode": "dry-run"}]),
    );
    assert_eq!(r[0]["observed"]["planned"][0], "mouse_move -1269.5 -189.5");
    assert!(h.posted.borrow().is_empty());
}

#[test]
fn each_capture_cycle_reads_the_live_display_layout() {
    // Public #748: a monitor moved after startup. The session refreshes the
    // layout before it reads bounds, so the frame's region follows the
    // monitor instead of the startup coordinates (Private mode found no
    // target window there before).
    use heffy_client_core::backend::{Capture, Frame};
    use heffy_client_core::privacy::{CapturePlan, WindowInfo};
    use std::cell::Cell;
    use std::rc::Rc;

    struct Moving {
        inner: fakes::FakeCapture,
        /// Where the OS has the monitor now; `live` catches up on refresh.
        os: Rc<Cell<[f64; 2]>>,
        live: [f64; 2],
    }

    impl Capture for Moving {
        fn refresh(&mut self) {
            self.live = self.os.get();
        }
        fn displays(&self) -> Vec<DisplayInfo> {
            vec![DisplayInfo {
                origin: self.live,
                ..self.inner.display.clone()
            }]
        }
        fn display_bounds(&self, _display: u32) -> Option<[f64; 4]> {
            let d = &self.inner.display;
            Some([self.live[0], self.live[1], d.width_pt, d.height_pt])
        }
        fn windows(&self) -> Vec<WindowInfo> {
            // Windows are always read live, as on Windows.
            let o = self.os.get();
            vec![WindowInfo {
                owner: APP,
                rect: [o[0] + 10.0, o[1] + 10.0, 400.0, 300.0],
                on_screen: true,
            }]
        }
        fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
            self.inner.grab(display, plan)
        }
    }

    let os = Rc::new(Cell::new([0.0, 0.0]));
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "test"}));
    let (mut backends, _h) = fakes::backends(Some(APP));
    backends.capture = Box::new(Moving {
        inner: fakes::FakeCapture {
            owner: Some(APP),
            ..Default::default()
        },
        os: os.clone(),
        live: [0.0, 0.0],
    });
    let mut cfg = ClientConfig::new("heffy-windows/0.1");
    cfg.scope = CaptureScope::Private {
        display: 1,
        binding: APP,
        name: "FixtureApp".into(),
    };
    let mut c = Client::new(cfg, client_end, backends);
    c.start(T).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    assert_eq!(
        brain.expect("media.frame.meta")["region"],
        json!([2.0, 2.0, 416.0, 316.0])
    );
    brain.expect("ax.elements");

    // The user moves the monitor 1280 points right and 200 down. The
    // window keeps its place on it; the region (8 points of padding)
    // follows.
    os.set([1280.0, 200.0]);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    assert_eq!(
        brain.expect("media.frame.meta")["region"],
        json!([1282.0, 202.0, 416.0, 316.0])
    );
}

#[test]
fn session_create_carries_the_platform() {
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(
        ClientConfig::new("heffy-windows/0.1"),
        client_end,
        fakes::backends(None).0,
    );
    c.start(Duration::from_secs(1)).unwrap();
    assert_eq!(brain.expect("session.create")["platform"], json!("windows"));
    let (_, mut brain2) = {
        let (client_end, brain_end) = mem_pair();
        let mut b = Brain(brain_end);
        b.say("session.created", json!({"session": "s_2", "brain": "heffy/0.2"}));
        let mut c = Client::new(ClientConfig::new("heffy-test/0.1"), client_end, fakes::backends(None).0);
        c.start(Duration::from_secs(1)).unwrap();
        (c, b)
    };
    assert_eq!(
        brain2.expect("session.create").get("platform"),
        None,
        "absent means macos"
    );
}

fn drive_session() -> (Client<MemTransport>, Brain, FakeHandles) {
    let (client_end, brain_end) = mem_pair();
    let (backends, handles) = fakes::backends(None);
    let mut cfg = ClientConfig::new("heffy-test/0.1");
    cfg.mode = Mode::Drive;
    cfg.drive_consent = true;
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(cfg, client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    (c, brain, handles)
}

fn cmd(id: &str, line: &str) -> Value {
    json!({"cmd_id": id, "line": line, "frame_seq": 1, "mode": "drive"})
}

/// A monitor that hands out one batch of user events per poll, in order.
fn monitor(polls: Vec<Vec<UserEvent>>) -> Box<dyn FnMut() -> Vec<UserEvent>> {
    let mut polls = polls.into_iter();
    Box::new(move || polls.next().unwrap_or_default())
}

const CLICK: UserEvent = UserEvent {
    kind: UserEventKind::MouseDown,
    tag: 0,
    t: 1.0,
};

fn esc(t: f64) -> UserEvent {
    UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    }
}

#[test]
fn escape_twice_releases_what_the_agent_holds() {
    let (mut c, mut brain, h) = drive_session();
    let r = command(
        &mut brain,
        &mut c,
        json!([cmd("c1", "hold control"), cmd("c2", "hold mouse")]),
    );
    assert!(r.iter().all(|r| r["ok"] == json!(true)), "{r:?}");
    assert_eq!(h.held.borrow().names(), ["control", "mouse_left"]);
    c.on_user_event(esc(1.0)).unwrap();
    // The first Esc while the agent holds keys is already a takeover: it lets go.
    let first = brain.expect("computer.input.nack");
    assert_eq!(first["scope"], json!("user-input"));
    assert_eq!(first["released"], json!(["control", "mouse_left"]));
    assert_eq!(c.on_user_event(esc(1.3)).unwrap(), Decision::KillAll);
    assert_eq!(brain.expect("computer.input.nack")["scope"], json!("escape"));
    assert!(h.held.borrow().is_empty());
    let posted = h.posted.borrow();
    let tail: Vec<String> = posted.iter().rev().take(2).map(|(_, e)| e.to_string()).collect();
    assert_eq!(
        tail,
        ["key_up control", "mouse_up left"],
        "button up, then the key, actually posted"
    );
}

#[test]
fn a_stop_mid_drag_lets_go_where_the_button_went_down() {
    // Esc twice, a takeover or exit while the agent drags: letting go over
    // whatever the pointer was dragged onto would fire it.
    let lines = ["move 10 72", "hold mouse", "move 640 360"];
    for stop in ["esc", "exit"] {
        let (mut c, mut brain, h) = drive_session();
        let batch: Vec<Value> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| cmd(&format!("c{i}"), l))
            .collect();
        let r = command(&mut brain, &mut c, json!(batch));
        assert!(r.iter().all(|r| r["ok"] == json!(true)), "{r:?}");
        let down = h.posted.borrow()[0].1.to_string(); // the move before the button went down
        if stop == "esc" {
            c.on_user_event(esc(1.0)).unwrap();
        } else {
            drop(c);
        }
        let posted = h.posted.borrow();
        let tail: Vec<String> = posted.iter().rev().take(2).rev().map(|(_, e)| e.to_string()).collect();
        assert_eq!(tail, [down.as_str(), "mouse_up left"], "{stop}");
        assert!(h.held.borrow().is_empty());
    }
    // The brain's own `release all` ends the drag where the pointer is.
    let (mut c, mut brain, h) = drive_session();
    let mut batch: Vec<Value> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| cmd(&format!("c{i}"), l))
        .collect();
    batch.push(cmd("c9", "release all"));
    command(&mut brain, &mut c, json!(batch));
    let posted: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    assert_eq!(posted.len(), 4, "{posted:?}"); // no move back
    assert_eq!(posted[3], "mouse_up left");
}

#[test]
fn takeover_fires_while_a_batch_runs_and_the_rest_never_runs() {
    let (mut c, mut brain, h) = drive_session();
    // Nothing before c1; the user clicks before c2.
    c.set_user_monitor(monitor(vec![vec![], vec![CLICK]]));
    brain.say(
        "computer.commands",
        json!({"cmds": [cmd("c1", "hold shift"), cmd("c2", "press a"), cmd("c3", "press b")]}),
    );
    c.pump(T).unwrap();
    let nack = brain.expect("computer.input.nack");
    assert_eq!(
        nack,
        json!({"scope": "user-input", "cmd_ids": ["c2", "c3"], "released": ["shift"]})
    );
    let results = brain.expect("computer.command.results")["results"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(results[0]["ok"], json!(true));
    for r in &results[1..] {
        assert_eq!(r["error"], json!("bad_command: interrupted by the user"));
    }
    let keys: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    assert_eq!(
        keys,
        ["key_down shift", "key_up shift"],
        "c2 and c3 never posted, shift let go"
    );
}

#[test]
fn escape_twice_mid_batch_stops_before_the_next_command_in_any_mode() {
    // Background: takeover is off, Esc twice still stops the batch at once.
    let (mut c, mut brain, h) = session(Mode::Background, true);
    c.capture_once().unwrap();
    while !brain.idle() {}
    c.set_user_monitor(monitor(vec![vec![], vec![esc(1.0), esc(1.2)]]));
    let bg = |id: &str, n: u32| json!({"cmd_id": id, "line": format!("click {n} {n}"), "frame_seq": 1, "mode": "background"});
    brain.say(
        "computer.commands",
        json!({"cmds": [bg("c1", 10), bg("c2", 20), bg("c3", 30)]}),
    );
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("computer.input.nack"),
        json!({"scope": "escape", "cmd_ids": ["c2", "c3"], "released": []})
    );
    let results = brain.expect("computer.command.results")["results"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(
        results.iter().map(|r| r["ok"].as_bool().unwrap()).collect::<Vec<_>>(),
        [true, false, false]
    );
    assert!(c.stopped());
    assert_eq!(h.posted.borrow().len(), 3, "only c1's move, down and up");
    // Every later batch is refused.
    let r = command(&mut brain, &mut c, json!([bg("c4", 40)]));
    assert_eq!(r[0]["error"], json!("bad_command: stopped by the user"));
    assert_eq!(h.posted.borrow().len(), 3);
}

#[test]
fn the_runner_loop_sees_takeover_while_the_agent_holds_a_key() {
    // Between brain messages nothing is in flight; a held key still makes the agent busy.
    let (mut c, mut brain, h) = drive_session();
    command(&mut brain, &mut c, json!([cmd("c1", "hold control")]));
    c.set_user_monitor(monitor(vec![vec![CLICK]]));
    assert_eq!(c.poll_user().unwrap(), Decision::Interrupt);
    assert_eq!(brain.expect("computer.input.nack")["released"], json!(["control"]));
    assert!(h.held.borrow().is_empty());
    // Nothing held, nothing in flight: a click is the user's own business.
    c.set_user_monitor(monitor(vec![vec![CLICK]]));
    assert_eq!(c.poll_user().unwrap(), Decision::Ignore);
}

#[test]
fn background_mode_never_takes_over_but_esc_twice_still_stops() {
    let (mut c, mut brain, h) = session(Mode::Background, true);
    c.capture_once().unwrap();
    while !brain.idle() {}
    c.set_user_monitor(monitor(vec![vec![], vec![CLICK], vec![CLICK]]));
    let bg = |id: &str, line: &str| json!({"cmd_id": id, "line": line, "frame_seq": 1, "mode": "background"});
    let r = command(
        &mut brain,
        &mut c,
        json!([bg("c1", "click 10 10"), bg("c2", "click 20 20")]),
    );
    assert!(
        r.iter().all(|r| r["ok"] == json!(true)),
        "the user keeps working elsewhere: {r:?}"
    );
    assert_eq!(h.posted.borrow().len(), 6);
    c.set_user_monitor(monitor(vec![vec![esc(2.0), esc(2.2)]]));
    assert_eq!(c.poll_user().unwrap(), Decision::KillAll);
    assert!(c.stopped());
}

#[test]
fn a_failed_post_releases_and_so_do_release_all_and_exit() {
    let (mut c, mut brain, h) = drive_session();
    // Windows cuts the post short after the first event of `press control+c`.
    *h.fail_after.borrow_mut() = Some(1);
    let r = command(&mut brain, &mut c, json!([cmd("c1", "press control+c")]));
    assert_eq!(r[0]["ok"], json!(false));
    assert!(h.held.borrow().is_empty(), "control was let go");
    assert!(
        h.released.borrow().contains(&vec!["control".to_string()]),
        "{:?}",
        h.released.borrow()
    );
    assert_eq!(h.posted.borrow().last().unwrap().1.to_string(), "key_up control");
    // `release all` lets go of everything.
    command(&mut brain, &mut c, json!([cmd("c2", "hold shift")]));
    let r = command(&mut brain, &mut c, json!([cmd("c3", "release all")]));
    assert_eq!(r[0]["observed"]["released"], json!(["shift"]));
    // Exit (or an error unwinding the client) lets go too.
    command(&mut brain, &mut c, json!([cmd("c4", "hold option")]));
    drop(c);
    assert_eq!(h.released.borrow().last().unwrap(), &vec!["option".to_string()]);
    assert!(h.held.borrow().is_empty());
}

#[test]
fn open_is_planned_in_dry_run_and_never_leaves_the_target() {
    let open = |name: &str, mode: &str| json!([{"cmd_id": "c1", "line": format!("open \"{name}\""), "frame_seq": 1, "mode": mode}]);
    let (mut c, mut brain, _) = session(Mode::DryRun, false);
    let r = command(&mut brain, &mut c, open("Notepad", "dry-run"));
    assert_eq!(r[0]["observed"], json!({"via": "dry-run", "planned": ["open"]}));
    let (mut c, mut brain, h) = session(Mode::Background, true);
    let r = command(&mut brain, &mut c, open("Notepad", "background"));
    assert_eq!(r[0]["error"], json!("off_target_app"));
    let r = command(&mut brain, &mut c, open("fixtureapp.exe", "background"));
    assert_eq!(
        r[0]["error"],
        json!("bad_command: this client cannot open apps or folders yet")
    );
    assert!(h.posted.borrow().is_empty());
}

/// A session whose fake input can open: `open` is advertised in session.create.
fn opening_session(mode: Mode, private: bool) -> (Client<MemTransport>, Brain, FakeHandles, Value) {
    use heffy_client_core::open::{OpenKind, OpenOutcome};
    let (client_end, brain_end) = mem_pair();
    let (backends, h) = fakes::backends(private.then_some(APP));
    *h.opener.borrow_mut() = Some(Box::new(|req| {
        if req.text == "Missing" {
            return Err("open_not_found".into());
        }
        let kind = match req.link {
            Some(l) if l.mailto => OpenKind::Draft,
            Some(_) => OpenKind::Url,
            None if req.text == "Downloads" => OpenKind::Folder,
            None => OpenKind::App,
        };
        Ok(OpenOutcome {
            kind,
            via: if req.mode == Mode::DryRun { "dry-run" } else { "shell" },
            opened_app: (kind == OpenKind::App).then(|| "Notepad".into()),
            exe: None,
        })
    }));
    let mut cfg = ClientConfig::new("heffy-windows/0.2");
    cfg.mode = mode;
    cfg.drive_consent = mode == Mode::Drive;
    if private {
        cfg.scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
    }
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(cfg, client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    let create = brain.expect("session.create");
    (c, brain, h, create)
}

#[test]
fn a_client_that_can_open_says_so_and_the_backend_resolves() {
    let open = |name: &str, mode: &str| json!([{"cmd_id": "c1", "line": format!("open \"{name}\""), "frame_seq": 1, "mode": mode}]);
    let (_, _, _, create) = session_create_without_open();
    assert!(!create["capabilities"].as_array().unwrap().contains(&json!("open")));

    let (mut c, mut brain, h, create) = opening_session(Mode::DryRun, false);
    assert!(create["capabilities"].as_array().unwrap().contains(&json!("open")));
    let r = command(&mut brain, &mut c, open("Notepad", "dry-run"));
    assert_eq!(
        r[0]["observed"],
        json!({"via": "dry-run", "open": "app"}),
        "dry-run names no app"
    );
    let r = command(&mut brain, &mut c, open("https://example.com", "dry-run"));
    assert_eq!(r[0]["observed"]["open"], json!("url"));
    let r = command(&mut brain, &mut c, open("Missing", "dry-run"));
    assert_eq!(r[0]["error"], json!("open_not_found"));
    // Refused schemes and bad links never reach the backend.
    let r = command(
        &mut brain,
        &mut c,
        open("file:///C:/Windows/System32/calc.exe", "dry-run"),
    );
    assert!(r[0]["error"].as_str().unwrap().starts_with("open_scheme_refused"));
    let r = command(&mut brain, &mut c, open("https://user@example.com", "dry-run"));
    assert!(r[0]["error"].as_str().unwrap().starts_with("open_invalid_url"));
    assert_eq!(h.opened.borrow().len(), 3);
    assert!(
        h.opened
            .borrow()
            .iter()
            .all(|(_, m, t)| *m == Mode::DryRun && t.is_none())
    );

    // Drive names the opened app for the brain's check; nothing is posted.
    let (mut c, mut brain, h, _) = opening_session(Mode::Drive, false);
    let r = command(&mut brain, &mut c, open("Notepad", "drive"));
    assert_eq!(
        r[0]["observed"],
        json!({"via": "shell", "open": "app", "opened_app": "Notepad"})
    );
    let r = command(&mut brain, &mut c, open("mailto:a@example.org", "drive"));
    assert_eq!(r[0]["observed"], json!({"via": "shell", "open": "draft"}));
    assert!(h.posted.borrow().is_empty(), "open posts no input events");

    // With a target: the backend gets it; a mail draft is never opened.
    let (mut c, mut brain, h, _) = opening_session(Mode::Background, true);
    let r = command(&mut brain, &mut c, open("mailto:a@example.org", "background"));
    assert_eq!(r[0]["error"], json!("off_target_app"));
    assert!(h.opened.borrow().is_empty());
    let r = command(&mut brain, &mut c, open("FixtureApp", "background"));
    assert_eq!(
        r[0]["observed"],
        json!({"via": "shell", "open": "app"}),
        "background names no app"
    );
    assert_eq!(
        h.opened.borrow()[0],
        (
            "FixtureApp".to_string(),
            Mode::Background,
            Some("FixtureApp".to_string())
        )
    );
    assert!(h.posted.borrow().is_empty());
}

/// The brain's next command may be for the app that has just opened: one report
/// follows it, even when nothing changed. A page shows up later than its answer.
#[test]
fn one_state_report_follows_an_opened_app() {
    let (mut c, mut brain, h, _) = opening_session(Mode::Drive, false);
    *h.pointer.borrow_mut() = Some([100.0, 200.0]);
    assert!(c.report_state(None).unwrap());
    brain.expect("client.state");
    for (name, reports) in [("https://example.com", false), ("Notepad", true)] {
        let asked = std::time::Instant::now();
        let line = json!([{"cmd_id": "c1", "line": format!("open \"{name}\""), "frame_seq": 1, "mode": "drive"}]);
        assert_eq!(command(&mut brain, &mut c, line)[0]["ok"], json!(true));
        let said = c.report_state(None).unwrap();
        let again = c.report_state(None).unwrap();
        // Every command gets one more report a second and a half later.
        if asked.elapsed() < Duration::from_secs(1) {
            assert_eq!((said, again), (reports, false), "{name}");
        }
        assert!(said || !reports, "{name}");
        while brain.waiting().is_some() {}
    }
}

fn session_create_without_open() -> (Client<MemTransport>, Brain, FakeHandles, Value) {
    let (client_end, brain_end) = mem_pair();
    let (backends, h) = fakes::backends(None);
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(ClientConfig::new("heffy-linux/0.2"), client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    let create = brain.expect("session.create");
    (c, brain, h, create)
}

#[test]
fn client_state_reports_the_focused_element_with_the_last_command() {
    use heffy_client_core::backend::Focused;
    let (mut c, mut brain, h) = session(Mode::DryRun, true);
    // No pointer from the backend and none from a UI: no state of its own.
    assert!(!c.report_state(None).unwrap());
    *h.pointer.borrow_mut() = Some([100.4, 200.0]);
    assert!(c.report_state(None).unwrap());
    let s = brain.expect("client.state");
    assert_eq!(s["pointer"], json!({"x": 100.0, "y": 200.0}));
    assert_eq!(s["frontmost_app"], json!("FixtureApp"));
    assert!(s.get("ax_focus").is_none(), "nothing focused: no ax_focus");
    assert_eq!(
        h.focus_reads.borrow().last(),
        Some(&Some(APP)),
        "only the target is read"
    );
    assert!(!c.report_state(None).unwrap(), "nothing changed");

    *h.focus.borrow_mut() = Some(Focused {
        role: "securefield".into(),
        title: "Password".into(),
        context: None,
        program: None,
        page: None,
        named_by: None,
    });
    assert!(c.report_state(None).unwrap());
    let s = brain.expect("client.state");
    assert_eq!(s["ax_focus"], json!({"role": "securefield", "title": "Password"}));

    // The program it belongs to goes along, so the brain can tell a
    // terminal (S1); an empty one is left out.
    *h.focus.borrow_mut() = Some(Focused {
        role: "text".into(),
        title: "Windows PowerShell".into(),
        context: None,
        program: Some("WindowsTerminal.exe".into()),
        page: None,
        named_by: None,
    });
    assert!(c.report_state(None).unwrap());
    let s = brain.expect("client.state");
    assert_eq!(
        s["ax_focus"],
        json!({"role": "text", "title": "Windows PowerShell", "program": "WindowsTerminal.exe"})
    );
    *h.focus.borrow_mut() = Some(Focused {
        role: "text".into(),
        title: "Windows PowerShell".into(),
        context: None,
        program: Some(String::new()),
        page: None,
        named_by: None,
    });
    assert!(c.report_state(None).unwrap());
    let s = brain.expect("client.state");
    assert_eq!(s["ax_focus"], json!({"role": "text", "title": "Windows PowerShell"}));

    // After a command the report names it, and goes out again once the
    // brain would trust it.
    command(&mut brain, &mut c, json!([cmd("c_000000000007", "click 10 10")]));
    assert!(c.report_state(None).unwrap());
    let s = brain.expect("client.state");
    assert_eq!(s["ax_focus"]["after_cmd"], json!("c_000000000007"));
    assert!(!c.report_state(None).unwrap());
    std::thread::sleep(Duration::from_millis(1600));
    assert!(c.report_state(None).unwrap(), "one more after the command settled");
    brain.expect("client.state");
    assert!(!c.report_state(None).unwrap());
    // A UI's own pointer report wins over the backend's.
    assert!(c.report_state(Some((Point { x: 900.0, y: 10.0 }, None))).unwrap());
    let s = brain.expect("client.state");
    assert_eq!(
        (s["pointer"]["x"].clone(), s["frontmost_app"].clone()),
        (json!(900.0), Value::Null)
    );
}

#[test]
fn changing_only_the_focused_tab_page_sends_another_client_state() {
    let (mut c, mut brain, h) = session(Mode::DryRun, true);
    *h.pointer.borrow_mut() = Some([100.0, 200.0]);
    *h.focus.borrow_mut() = Some(Focused {
        role: "document".into(),
        title: String::new(),
        context: None,
        program: Some("chrome.exe".into()),
        page: Some("youtube"),
        named_by: None,
    });
    assert!(c.report_state(None).unwrap());
    let mut youtube = brain.expect(ev::CLIENT_STATE);
    assert_eq!(
        youtube["ax_focus"].as_object_mut().unwrap().remove("page"),
        Some(json!("youtube"))
    );
    assert!(!c.report_state(None).unwrap());

    h.focus.borrow_mut().as_mut().unwrap().page = None;
    assert!(c.report_state(None).unwrap());
    assert_eq!(brain.expect(ev::CLIENT_STATE), youtube);
    assert!(!c.report_state(None).unwrap());
}

#[test]
fn client_state_never_names_another_app() {
    let (mut c, mut brain, _) = session(Mode::DryRun, true);
    let other = TargetBinding { pid: 7, start_time: 7 };
    c.send_state(vec![], Point { x: 1.0, y: 2.0 }, Some(other)).unwrap();
    assert_eq!(brain.expect("client.state")["frontmost_app"], Value::Null);
    c.send_state(vec![], Point { x: 1.0, y: 2.0 }, Some(APP)).unwrap();
    assert_eq!(brain.expect("client.state")["frontmost_app"], json!("FixtureApp"));
}

#[test]
fn a_wait_holds_back_later_commands_and_the_session_stays_responsive() {
    let (mut c, mut brain, _) = session(Mode::DryRun, false);
    let ids = |v: Value| -> Vec<Value> {
        let results = v["results"].as_array().unwrap();
        results.iter().map(|r| r["cmd_id"].clone()).collect()
    };
    let start = Instant::now();
    let line = |id: &str, line: &str| json!({"cmd_id": id, "line": line});
    brain.say(
        "computer.commands",
        json!({"cmds": [line("c1", "say \"a\""), line("c2", "wait 150"), line("c3", "say \"b\"")]}),
    );
    c.pump(T).unwrap();
    assert_eq!(ids(brain.expect("computer.command.results")), ["c1"]);
    // Frames, queries and more commands are handled while it waits.
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    brain.say("ax.query", json!({"query_id": "q1"}));
    c.pump(T).unwrap();
    brain.expect("ax.result");
    brain.say("computer.commands", json!({"cmds": [line("c4", "say \"c\"")]}));
    c.pump(T).unwrap();
    assert!(brain.idle(), "c4 keeps its place in the queue");
    while c.results.len() < 4 {
        c.pump(Duration::from_secs(5)).unwrap(); // returns when the wait is over, not after 5 s
    }
    let took = start.elapsed();
    assert!(
        took >= Duration::from_millis(150) && took < Duration::from_secs(3),
        "{took:?}"
    );
    assert_eq!(ids(brain.expect("computer.command.results")), ["c2", "c3", "c4"]);
}

#[test]
fn stop_cuts_a_wait_short_and_drops_what_follows() {
    let batch = json!({"cmds": [cmd("c1", "hold shift"), cmd("c2", "wait 60"), cmd("c3", "press a")]});
    let (mut c, mut brain, h) = drive_session();
    brain.say("computer.commands", batch.clone());
    c.pump(T).unwrap();
    brain.expect("computer.command.results");
    assert_eq!(c.on_user_event(CLICK).unwrap(), Decision::Interrupt);
    assert_eq!(
        brain.expect("computer.input.nack"),
        json!({"scope": "user-input", "cmd_ids": ["c2", "c3"], "released": ["shift"]})
    );
    let refused = brain.expect("computer.command.results")["results"].clone();
    assert_eq!(refused[1]["error"], json!("bad_command: interrupted by the user"));

    // The brain ends the task: nothing is sent back, and Shift comes up.
    brain.say("computer.commands", batch);
    c.pump(T).unwrap();
    brain.expect("computer.command.results");
    brain.say("computer.label.updated", json!({"label": "Paused"}));
    std::thread::sleep(Duration::from_millis(80)); // the wait is over too, but the task ended first
    c.pump(T).unwrap();
    c.pump(Duration::ZERO).unwrap();
    assert!(brain.idle());
    let posted: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    let once = ["key_down shift", "key_up shift"];
    assert_eq!(posted, [once, once].concat(), "never `press a`");
}

/// Accept a move between refusals. Leave input classification to the session.
struct OffTargetInput {
    inner: Box<dyn Input>,
    error: &'static str,
}

impl Input for OffTargetInput {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        if matches!(events, [PlannedEvent::MouseMove { .. }]) {
            self.inner.post(events, mode, target)
        } else {
            Err(self.error.into())
        }
    }

    fn release_all(&mut self) -> Result<Vec<String>, String> {
        self.inner.release_all()
    }
}

fn off_target_session(client: &str, mode: Mode, error: &'static str) -> (Client<MemTransport>, Brain, FakeHandles) {
    let (client_end, brain_end) = mem_pair();
    let (mut backends, h) = fakes::backends(Some(APP));
    backends.input = Box::new(OffTargetInput {
        inner: backends.input,
        error,
    });
    let mut cfg = ClientConfig::new(client);
    cfg.mode = mode;
    cfg.drive_consent = mode == Mode::Drive;
    cfg.scope = CaptureScope::Private {
        display: 1,
        binding: APP,
        name: "FixtureApp".into(),
    };
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(cfg, client_end, backends);
    c.start(T).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    (c, brain, h)
}

#[test]
fn background_off_target_window_refusals_get_distinct_local_hints() {
    let (mut c, mut brain, h) = off_target_session("heffy-windows/0.1", Mode::Background, "off_target_window");
    let bg = |id: &str, line: &str| json!({"cmd_id": id, "line": line, "frame_seq": 1, "mode": "background"});
    let r = command(
        &mut brain,
        &mut c,
        json!([
            bg("p1", "click 10 20"),
            bg("ok", "move 30 40"),
            bg("k1", r#"type "search words""#),
            bg("k2", "press return"),
            bg("p2", "scroll 20 30 0 1"),
        ]),
    );
    assert_eq!(r.len(), 5);
    for (res, id) in r.iter().zip(["p1", "ok", "k1", "k2", "p2"]) {
        assert_eq!(res["cmd_id"], id);
        assert_eq!(res["ok"], id == "ok");
        if id == "ok" {
            assert_eq!(res["observed"]["via"], "pid-events");
        } else {
            assert_eq!(res["error"], "off_target_window");
            assert!(res.get("observed").is_none());
        }
    }
    let pointer = "Background pointer input refused. Check that the requested point is inside the target window and unobstructed.";
    let keyboard = "Background keyboard/text input refused. Check that the target window is still open and the intended field is selected.";
    assert_eq!(
        c.refusal_hints().collect::<Vec<_>>(),
        [
            format!("p1: {pointer}"),
            format!("k1: {keyboard}"),
            format!("k2: {keyboard}"),
            format!("p2: {pointer}")
        ]
    );
    assert!(c.log.is_empty() && c.said.is_empty());
    assert_eq!(h.posted.borrow().len(), 1);
    assert_eq!(h.released.borrow().len(), 4);
}

#[test]
fn off_target_window_hints_stay_gated_to_exact_windows_background_post_failures() {
    let windows = "heffy-windows/0.1";
    for (client, mode, error) in [
        ("heffy-linux/0.1", Mode::Background, "off_target_window"),
        (windows, Mode::Drive, "off_target_window"),
        (
            windows,
            Mode::Background,
            "off_target_window: the target app is not in front",
        ),
        (windows, Mode::Background, "input: blocked part way (fake)"),
    ] {
        let (mut c, mut brain, _) = off_target_session(client, mode, error);
        let r = command(
            &mut brain,
            &mut c,
            json!([{"cmd_id": "c1", "line": "click 10 10", "frame_seq": 1}]),
        );
        assert_eq!(r[0]["error"], error);
        assert!(c.refusal_hints().next().is_none());
    }

    let (mut c, mut brain, _) = off_target_session(windows, Mode::Background, "off_target_window");
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "click 10 10", "frame_seq": 99},
            {"cmd_id": "c2", "line": "press #1", "frame_seq": 1, "element": {"table": "t9", "n": 1}},
        ]),
    );
    assert_eq!(r[0]["error"], "no_frame_mapping");
    assert_eq!(r[1]["error"], "stale_target");
    assert!(c.refusal_hints().next().is_none());

    c.cfg.scope = CaptureScope::FullScreen { display: 1 };
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c3", "line": "press return", "frame_seq": 1}]),
    );
    assert_eq!(r[0]["error"], "no_target_app");
    assert!(c.refusal_hints().next().is_none());
}

#[test]
fn a_point_query_names_the_control_under_a_pixel_click() {
    // S12: ax.at only from a backend that can name a point; the answer is the
    // control under the point of the frame the click was planned on.
    let (client_end, brain_end) = mem_pair();
    let (backends, h) = fakes::backends(None);
    *h.points.borrow_mut() = true;
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(ClientConfig::new("heffy-test/0.1"), client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    let caps = brain.expect("session.create")["capabilities"].clone();
    assert!(caps.as_array().unwrap().contains(&json!("ax.at")), "{caps}");
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    let seq = brain.expect("media.frame.meta")["seq"].clone();

    *h.under.borrow_mut() = Some(Focused {
        role: "button".into(),
        title: "Send".into(),
        context: Some("".into()),
        program: Some("olk.exe".into()),
        page: None,
        named_by: Some("ancestor"),
    });
    brain.say(
        "ax.query",
        json!({"query_id": "at_1", "at": {"x": 640.0, "y": 360.0, "frame_seq": seq}}),
    );
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("ax.result"),
        json!({"query_id": "at_1", "app": null, "elements": [],
               "at": {"role": "button", "title": "Send", "program": "olk.exe", "named_by": "ancestor"}})
    );
    assert_eq!(h.under_reads.borrow().len(), 1);
    assert!(h.ax_reads.borrow().is_empty(), "no element table is read for a point");

    // A frame the client no longer knows, or nothing named there: no `at`.
    brain.say(
        "ax.query",
        json!({"query_id": "at_2", "at": {"x": 1.0, "y": 1.0, "frame_seq": 999}}),
    );
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("ax.result"),
        json!({"query_id": "at_2", "app": null, "elements": []})
    );
    assert_eq!(h.under_reads.borrow().len(), 1);
    *h.under.borrow_mut() = Some(Focused {
        role: "".into(),
        title: "".into(),
        context: None,
        program: None,
        page: None,
        named_by: None,
    });
    brain.say(
        "ax.query",
        json!({"query_id": "at_3", "at": {"x": 1.0, "y": 1.0, "frame_seq": seq}}),
    );
    c.pump(T).unwrap();
    assert_eq!(brain.expect("ax.result").get("at"), None);
}

#[test]
fn a_backend_that_cannot_name_points_does_not_say_ax_at() {
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(ClientConfig::new("heffy-test/0.1"), client_end, fakes::backends(None).0);
    c.start(Duration::from_secs(1)).unwrap();
    let caps = brain.expect("session.create")["capabilities"].clone();
    assert!(!caps.as_array().unwrap().contains(&json!("ax.at")), "{caps}");
}

/// The launch step (TASK-OPEN-APP): a session whose person picked
/// Background but no app runs in dry-run and offers `open.launch`.
type Seen = Rc<RefCell<Vec<SessionEvent>>>;

fn launch_session(open_launch: bool) -> (Client<MemTransport>, Brain, FakeHandles, Value, Seen) {
    launch_session_with_owner(open_launch, true)
}

fn launch_session_with_owner(
    open_launch: bool,
    verified: bool,
) -> (Client<MemTransport>, Brain, FakeHandles, Value, Seen) {
    use heffy_client_core::open::{OpenKind, OpenOutcome};
    let (client_end, brain_end) = mem_pair();
    let (backends, h) = fakes::backends(None);
    *h.opener.borrow_mut() = Some(Box::new(|req| {
        let kind = match req.link {
            Some(_) => OpenKind::Url,
            None if req.text == "Downloads" => OpenKind::Folder,
            None => OpenKind::App,
        };
        Ok(OpenOutcome {
            kind,
            via: if req.launch { "shell" } else { "dry-run" },
            opened_app: (req.launch && kind == OpenKind::App).then(|| "Microsoft Edge".into()),
            exe: (req.launch && kind == OpenKind::App).then(|| "msedge".into()),
        })
    }));
    let mut cfg = ClientConfig::new("heffy-windows/0.2");
    cfg.mode = Mode::DryRun;
    cfg.open_launch = open_launch;
    cfg.extra_capabilities.push(ev::VOICE_ACT_NOW.into());
    cfg.confirm = ConfirmPolicy::Ask;
    cfg.owner = verified.then(|| heffy_client_core::session::OwnerAuth {
        nonce: "a".repeat(32),
        app_proof: "1".repeat(64),
        expected_brain_proof: "2".repeat(64),
    });
    let mut brain = Brain(brain_end);
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "owner_proof": "2".repeat(64), "wake": true}),
    );
    let mut c = Client::new(cfg, client_end, backends);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    c.start(Duration::from_secs(1)).unwrap();
    let create = brain.expect("session.create");
    (c, brain, h, create, seen)
}

fn task(brain: &mut Brain, c: &mut Client<MemTransport>, id: &str, state: &str, origin: &str, planned_by: &str) {
    open_task(brain, c, id, state, origin, planned_by, "open Microsoft Edge");
}

fn open_task(
    brain: &mut Brain,
    c: &mut Client<MemTransport>,
    id: &str,
    state: &str,
    origin: &str,
    planned_by: &str,
    title: &str,
) {
    brain.say(
        "task.updated",
        json!({"task_id": id, "state": state, "title": title, "origin": origin, "planned_by": planned_by, "local": "command"}),
    );
    c.pump(T).unwrap();
}

fn launch_cmd(text: &str) -> Value {
    json!([{"cmd_id": "c1", "line": format!("open \"{text}\""), "frame_seq": 1, "mode": "dry-run", "launch": true}])
}

/// The launch `open` of a task the brain started early from talk recording `rec`.
fn launch_rec(text: &str, rec: u64) -> Value {
    json!([{"cmd_id": "c1", "line": format!("open \"{text}\""), "frame_seq": 1, "mode": "dry-run", "launch": true, "recording": rec}])
}

/// A builtin task of the person's the brain started early from talk recording `rec`.
fn held_task(brain: &mut Brain, c: &mut Client<MemTransport>, id: &str, state: &str, title: &str, rec: u64) {
    brain.say(
        "task.updated",
        json!({"task_id": id, "state": state, "title": title, "origin": "user", "planned_by": "builtin", "local": "command", "recording": rec}),
    );
    c.pump(T).unwrap();
}

#[test]
fn launch_metadata_cannot_authorize_an_unsolicited_or_different_open() {
    let (mut c, mut brain, h, _, _) = launch_session(true);
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    task(&mut brain, &mut c, "t1", "done", "user", "builtin");
    c.send_text("open Microsoft Edge").unwrap();
    brain.expect(ev::INPUT_TEXT_APPEND);
    task(&mut brain, &mut c, "t2", "active", "user", "builtin");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Notepad"))[0]["ok"], false);
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"], true);
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert_eq!(h.opened.borrow().len(), 1);
}

#[test]
fn the_launch_step_opens_the_persons_own_open_for_real_and_says_what() {
    use heffy_client_core::open::OpenKind;
    let (mut c, mut brain, h, create, seen) = launch_session(true);
    let caps = create["capabilities"].as_array().unwrap();
    assert!(caps.contains(&json!("open")) && caps.contains(&json!("open.launch")));
    assert!(caps.contains(&json!("open.launch.direct")));
    assert_eq!(create["mode"], json!("dry-run"));
    c.send_text("open Microsoft Edge").unwrap();
    brain.expect(ev::INPUT_TEXT_APPEND);
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    let r = command(&mut brain, &mut c, launch_cmd("Microsoft Edge"));
    assert_eq!(
        r[0]["observed"],
        json!({"via": "shell", "open": "app", "launched": true})
    );
    assert!(seen.borrow().iter().any(|e| matches!(e,
        SessionEvent::Opened { kind: OpenKind::App, name, exe } if name == "Microsoft Edge" && exe.as_deref() == Some("msedge"))));
    task(&mut brain, &mut c, "t1", "done", "user", "builtin");
    c.send_text("open example.com").unwrap();
    brain.expect(ev::INPUT_TEXT_APPEND);
    open_task(
        &mut brain,
        &mut c,
        "t2",
        "active",
        "user",
        "builtin",
        "open example.com",
    );
    let r = command(&mut brain, &mut c, launch_cmd("https://example.com"));
    assert_eq!(r[0]["observed"]["open"], json!("url"));
    task(&mut brain, &mut c, "t2", "done", "user", "builtin");
    c.send_text("open Downloads").unwrap();
    brain.expect(ev::INPUT_TEXT_APPEND);
    open_task(&mut brain, &mut c, "t3", "active", "user", "builtin", "open Downloads");
    let r = command(&mut brain, &mut c, launch_cmd("Downloads"));
    assert_eq!(r[0]["observed"]["open"], json!("folder"));
    // A real Do it for real click on a heard result counts, as wake again.
    task(&mut brain, &mut c, "t3", "done", "user", "builtin");
    c.send_heard_replay("open Notepad").unwrap();
    brain.expect(ev::INPUT_TEXT_APPEND);
    open_task(&mut brain, &mut c, "t4", "active", "wake", "builtin", "open Notepad");
    let r = command(&mut brain, &mut c, launch_cmd("Notepad"));
    assert_eq!(r[0]["observed"]["launched"], json!(true));
    // Clicks, keys, scrolls and typing in the same session stay a plan.
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect(ev::FRAME_META);
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "k1", "line": "click 10 20", "frame_seq": 1, "mode": "dry-run", "launch": true},
            {"cmd_id": "k2", "line": "type \"hello\"", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "k3", "line": "press ctrl+w", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "k4", "line": "scroll 10 10 0 120", "frame_seq": 1, "mode": "dry-run"}
        ]),
    );
    assert!(
        r.iter()
            .all(|x| x["ok"] == json!(true) && x["observed"]["via"] == json!("dry-run")),
        "{r:?}"
    );
    assert!(h.posted.borrow().is_empty(), "nothing is posted in the launch step");
}

/// A launch session whose program is still starting: asked for, no window yet.
fn starting_session() -> (Client<MemTransport>, Brain, FakeHandles, Seen) {
    let (mut c, mut brain, h, _, seen) = launch_session(true);
    *h.slow_open.borrow_mut() = Some(Vec::new());
    c.send_text("open Microsoft Edge").unwrap();
    brain.expect(ev::INPUT_TEXT_APPEND);
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    brain.say("computer.commands", json!({"cmds": launch_cmd("Microsoft Edge")}));
    c.pump(T).unwrap();
    c.pump(Duration::from_millis(5)).unwrap();
    assert!(brain.idle(), "nothing is reported while the program is starting");
    (c, brain, h, seen)
}

fn the_window_is_there(h: &FakeHandles) {
    for answer in h.slow_open.borrow_mut().as_mut().unwrap().drain(..) {
        answer();
    }
}

#[test]
fn the_session_goes_on_while_a_program_starts() {
    let (mut c, mut brain, h, seen) = starting_session();
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media"); // the person is heard
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect(ev::FRAME_META);
    // Their own mouse and keys are in the way of nothing.
    assert_eq!(c.on_user_event(CLICK).unwrap(), Decision::Ignore);
    the_window_is_there(&h);
    c.pump(Duration::from_millis(5)).unwrap();
    let r = brain.expect("computer.command.results")["results"].clone();
    assert_eq!(
        r[0]["observed"],
        json!({"via": "shell", "open": "app", "launched": true})
    );
    assert_eq!(r.as_array().unwrap().len(), 1);
    assert_eq!(h.opened.borrow().len(), 1, "it is asked once");
    let shown = |e: &&SessionEvent| matches!(e, SessionEvent::Command { .. });
    assert_eq!(seen.borrow().iter().filter(shown).count(), 1);
    assert!(!c.busy());
}

#[test]
fn a_stop_does_not_wait_for_a_program_that_starts() {
    let (mut c, mut brain, h, _) = starting_session();
    c.user_stop().unwrap();
    brain.expect(ev::INPUT_NACK);
    assert_eq!(brain.expect("computer.command.results")["results"][0]["ok"], false);
    the_window_is_there(&h);
    c.pump(Duration::from_millis(5)).unwrap();
    assert!(!c.busy());
    while let Some(text) = brain.waiting() {
        assert!(!text.contains("computer.command.results"), "answered twice: {text}");
    }
}

#[test]
fn a_talk_key_open_needs_actual_audio() {
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    c.end_audio(None).unwrap();
    brain.expect(ev::INPUT_AUDIO_END);
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Notepad"))[0]["ok"], false);
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"], true);
    task(&mut brain, &mut c, "t1", "done", "user", "builtin");
    c.end_audio(None).unwrap();
    brain.expect(ev::INPUT_AUDIO_END);
    task(&mut brain, &mut c, "t2", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert_eq!(h.opened.borrow().len(), 1);
}

#[test]
fn only_a_talk_key_press_grants_authority_before_the_release() {
    // Audio alone (no key press the app reported) gets nothing before the
    // release: it may be Live's startup sound before live.state arrives.
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert!(h.opened.borrow().is_empty());
}

#[test]
fn live_startup_audio_never_grants_launch_authority() {
    // Live was asked for and live.state has not come yet: a key press then
    // grants nothing, and a late builtin task of the person's finds no
    // authority that Live's first chunks minted.
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.start_live(None, false).unwrap();
    brain.expect(ev::LIVE_START);
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    c.begin_talk();
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert!(h.opened.borrow().is_empty());
}

#[test]
fn a_launch_logs_its_kind_and_never_the_target() {
    let (mut c, mut brain, h, _, seen) = launch_session(true);
    c.begin_talk();
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    held_task(
        &mut brain,
        &mut c,
        "t1",
        "active",
        "open https://example.com/search?q=private",
        1,
    );
    let r = command(
        &mut brain,
        &mut c,
        launch_rec("https://example.com/search?q=private", 1),
    );
    assert_eq!(r[0]["observed"]["launched"], json!(true), "{r:?}");
    assert_eq!(h.opened.borrow().len(), 1);
    let logs: Vec<String> = seen
        .borrow()
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Log(l) => Some(l.clone()),
            _ => None,
        })
        .collect();
    assert!(logs.iter().any(|l| l == "launch step: opened url"), "{logs:?}");
    assert!(
        !logs.iter().any(|l| l.contains("example") || l.contains("private")),
        "{logs:?}"
    );
}

#[test]
fn only_an_open_of_the_held_recording_spends_the_hold_authority() {
    // A builtin of the person's that the brain did not start from this
    // recording (no `recording`, another one), or an open line that does not
    // carry this recording, gets nothing while the keys are held.
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.begin_talk();
    c.report_state(Some((Point { x: 5.0, y: 5.0 }, None))).unwrap();
    assert_eq!(brain.expect(ev::CLIENT_STATE)["talk_recording"], json!(1));
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false,
        "a task with no recording"
    );
    task(&mut brain, &mut c, "t1", "done", "user", "builtin");
    held_task(&mut brain, &mut c, "t2", "active", "open Microsoft Edge", 7);
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 7))[0]["ok"],
        false,
        "another recording"
    );
    held_task(&mut brain, &mut c, "t2", "done", "open Microsoft Edge", 7);
    held_task(&mut brain, &mut c, "t3", "active", "open Microsoft Edge", 1);
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false,
        "an open line without the recording"
    );
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        true
    );
    assert_eq!(h.opened.borrow().len(), 1);
    // Released: the next report carries no recording.
    c.end_audio(None).unwrap();
    brain.expect(ev::INPUT_AUDIO_END);
    c.report_state(Some((Point { x: 500.0, y: 500.0 }, None))).unwrap();
    assert!(brain.expect(ev::CLIENT_STATE).get("talk_recording").is_none());
}

#[test]
fn a_held_grant_waits_for_an_open_of_its_own_recording() {
    // A builtin of the person's that is not this recording's open (a scroll,
    // a late task) can neither use the hold authority nor spend it.
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.begin_talk();
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    held_task(&mut brain, &mut c, "t0", "active", "scroll down", 1);
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        false
    );
    held_task(&mut brain, &mut c, "t0", "done", "scroll down", 1);
    held_task(&mut brain, &mut c, "t1", "active", "open Microsoft Edge", 1);
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        true
    );
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        false
    );
    assert_eq!(h.opened.borrow().len(), 1);
}

#[test]
fn a_talk_key_open_starts_while_the_keys_are_still_held() {
    // "Open Chrome and go to Pinterest": the brain starts the open from a
    // stable partial transcript while the person is still talking.
    let (mut c, mut brain, h, create, _) = launch_session(true);
    assert!(
        create["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("open.launch.early"))
    );
    c.begin_talk();
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    held_task(&mut brain, &mut c, "t1", "active", "open Microsoft Edge", 1);
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    assert_eq!(command(&mut brain, &mut c, launch_rec("Notepad", 1))[0]["ok"], false);
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        true
    );
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        false,
        "one use"
    );
    held_task(&mut brain, &mut c, "t1", "done", "open Microsoft Edge", 1);
    // Another task during the same hold gets nothing: the hold authority is spent.
    held_task(&mut brain, &mut c, "t2", "active", "open Microsoft Edge", 1);
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        false
    );
    task(&mut brain, &mut c, "t2", "done", "user", "builtin");
    // The release still re-arms the authority for the final transcript.
    c.end_audio(None).unwrap();
    brain.expect(ev::INPUT_AUDIO_END);
    task(&mut brain, &mut c, "t3", "active", "user", "builtin");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"], true);
    assert_eq!(h.opened.borrow().len(), 2);
}

#[test]
fn an_open_matched_during_the_hold_survives_the_release() {
    // The task row came while the keys were held, the open command only after
    // the release: the release does not take the open away.
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.begin_talk();
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    held_task(&mut brain, &mut c, "t1", "active", "open Microsoft Edge", 1);
    c.end_audio(None).unwrap();
    brain.expect(ev::INPUT_AUDIO_END);
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        true
    );
    assert_eq!(
        command(&mut brain, &mut c, launch_rec("Microsoft Edge", 1))[0]["ok"],
        false
    );
    assert_eq!(h.opened.borrow().len(), 1);
}

#[test]
fn a_stopped_talk_recording_has_no_launch_authority() {
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.begin_talk();
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    c.user_stop().unwrap();
    while !brain.idle() {}
    c.resume();
    while !brain.idle() {}
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert!(h.opened.borrow().is_empty());
}

#[test]
fn wake_live_and_follow_up_audio_get_no_hold_authority() {
    use heffy_client_core::protocol::WakeStart;
    // A follow-up answer (media kind 4) is never push to talk.
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.start_followup(1, "q1", "r1").unwrap();
    brain.expect(ev::INPUT_FOLLOWUP_START);
    c.send_followup_audio_at(&media::CapturedAudio::from_pcm_now(vec![1, 2]))
        .unwrap();
    brain.expect("media");
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert!(h.opened.borrow().is_empty());
    // Audio streamed while listening for the name.
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.start_wake(&WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: None,
        talk_idle_s: None,
    })
    .unwrap();
    brain.expect(ev::WAKE_START);
    brain.say("wake.state", json!({"on":true,"word":"Heffy"}));
    c.pump(T).unwrap();
    c.send_wake_audio(&[1, 2]).unwrap();
    brain.expect("media");
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    task(&mut brain, &mut c, "t1", "active", "wake", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert!(h.opened.borrow().is_empty());
    // Live audio.
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.start_live(None, false).unwrap();
    brain.expect(ev::LIVE_START);
    brain.say(ev::LIVE_STATE, json!({"on": true}));
    c.pump(T).unwrap();
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert!(h.opened.borrow().is_empty());
}

#[test]
fn a_wake_app_launch_during_playback_is_direct() {
    use heffy_client_core::protocol::WakeStart;
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.start_wake(&WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: None,
        talk_idle_s: Some(30),
    })
    .unwrap();
    brain.expect(ev::WAKE_START);
    brain.say("wake.state", json!({"on":true,"word":"Heffy"}));
    c.pump(T).unwrap();
    brain.say("wake.detected", json!({"word":"Heffy","at":1.0}));
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard":true}));
    c.pump(T).unwrap();
    assert!(c.take_wake_request());
    c.send_wake_sound(heffy_client_core::protocol::Sound::Playing).unwrap();
    brain.expect(ev::WAKE_SOUND);
    task(&mut brain, &mut c, "t1", "active", "wake", "builtin");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"], true);
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    // The follow command gets its own grant, even without a new name.
    task(&mut brain, &mut c, "t1", "done", "wake", "builtin");
    brain.say(
        "talk.state",
        json!({"open":true,"idle_s":30,"left_s":30,"reason":"opened"}),
    );
    c.pump(T).unwrap();
    brain.say("wake.detected", json!({"word":"Heffy","at":1.1,"follow":true}));
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard":true}));
    c.pump(T).unwrap();
    assert!(c.take_wake_request());
    c.send_wake_sound(heffy_client_core::protocol::Sound::Playing).unwrap();
    brain.expect(ev::WAKE_SOUND);
    task(&mut brain, &mut c, "t2", "active", "wake", "builtin");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Notepad"))[0]["ok"], false);
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"], true);
    assert_eq!(h.opened.borrow().len(), 2);
}

#[test]
fn a_wake_launch_of_an_unknown_address_during_playback_needs_approval() {
    use heffy_client_core::protocol::{Sound, WakeStart};
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.start_wake(&WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: None,
        talk_idle_s: Some(30),
    })
    .unwrap();
    brain.expect(ev::WAKE_START);
    brain.say(ev::WAKE_STATE, json!({"on":true,"word":"Heffy"}));
    c.pump(T).unwrap();
    brain.say(
        ev::TALK_STATE,
        json!({"open":true,"idle_s":30,"left_s":30,"reason":"opened"}),
    );
    c.pump(T).unwrap();
    for (i, sound) in [Sound::Playing, Sound::Unknown, Sound::Silent].into_iter().enumerate() {
        brain.say(ev::WAKE_DETECTED, json!({"word":"Heffy","at":i,"follow":true}));
        c.pump(T).unwrap();
        brain.say(ev::WAKE_ENDED, json!({"heard":true}));
        c.pump(T).unwrap();
        assert!(c.take_wake_request());
        c.send_wake_sound(sound).unwrap();
        brain.expect(ev::WAKE_SOUND);
        open_task(
            &mut brain,
            &mut c,
            "t1",
            "active",
            "wake",
            "builtin",
            "open https://example.com",
        );
        assert_eq!(
            command(&mut brain, &mut c, launch_cmd("https://example.com"))[0]["ok"],
            sound == Sound::Silent
        );
        open_task(
            &mut brain,
            &mut c,
            "t1",
            "done",
            "wake",
            "builtin",
            "open https://example.com",
        );
    }
    assert_eq!(h.opened.borrow().len(), 1);
    brain.say(ev::WAKE_DETECTED, json!({"word":"Heffy","at":4,"follow":true}));
    c.pump(T).unwrap();
    brain.say(ev::WAKE_ENDED, json!({"heard":true}));
    c.pump(T).unwrap();
    assert!(c.take_wake_request());
    c.send_wake_sound(Sound::Playing).unwrap();
    brain.expect(ev::WAKE_SOUND);
    brain.say(
        ev::CONFIRM_REQUEST,
        json!({"confirm_id":"heard", "summary":"Heard: open https://example.com", "wake":true, "countdown_s":30}),
    );
    c.pump(T).unwrap();
    assert!(c.answer_confirm("heard", true).unwrap());
    assert_eq!(brain.expect(ev::CONFIRM_REPLY)["approved"], true);
    open_task(
        &mut brain,
        &mut c,
        "t2",
        "active",
        "wake",
        "builtin",
        "open https://example.com",
    );
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("https://example.com"))[0]["ok"],
        true
    );
    assert_eq!(h.opened.borrow().len(), 2);
    open_task(
        &mut brain,
        &mut c,
        "t2",
        "done",
        "wake",
        "builtin",
        "open https://example.com",
    );
    brain.say(ev::WAKE_DETECTED, json!({"word":"Heffy","at":5,"follow":true}));
    c.pump(T).unwrap();
    brain.say(ev::WAKE_ENDED, json!({"heard":true}));
    c.pump(T).unwrap();
    assert!(c.take_wake_request());
    c.send_wake_sound(Sound::Playing).unwrap();
    brain.expect(ev::WAKE_SOUND);
    open_task(&mut brain, &mut c, "t3", "active", "wake", "builtin", "open Pinterest");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("https://www.pinterest.com"))[0]["ok"],
        true
    );
    assert_eq!(h.opened.borrow().len(), 3);
}

#[test]
fn a_spoken_yes_to_a_wake_launch_grants_the_same_one_use_launch() {
    use heffy_client_core::protocol::{Sound, WakeStart};
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.start_wake(&WakeStart {
        words: vec!["Хеффи".into()],
        sensitivity: None,
        talk_idle_s: None,
    })
    .unwrap();
    brain.expect(ev::WAKE_START);
    brain.say("wake.state", json!({"on":true,"word":"Хеффи"}));
    c.pump(T).unwrap();
    brain.say("wake.detected", json!({"word":"Хеффи","at":1.0}));
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard":true}));
    c.pump(T).unwrap();
    assert!(c.take_wake_request());
    c.send_wake_sound(Sound::Playing).unwrap();
    brain.expect(ev::WAKE_SOUND);
    brain.say(
        ev::CONFIRM_REQUEST,
        json!({"confirm_id":"heard", "summary":"Heard: открой Edge", "wake":true, "voice":true, "countdown_s":30}),
    );
    c.pump(T).unwrap();
    assert_eq!(c.pending_confirms(), vec!["heard".to_string()]);
    // B2: the brain resolved the question from the spoken yes itself, so the
    // client gets confirm.done and sends no confirm.reply.
    brain.say(ev::CONFIRM_DONE, json!({"confirm_id":"heard", "approved":true}));
    c.pump(T).unwrap();
    assert!(c.pending_confirms().is_empty());
    assert!(brain.idle(), "a spoken answer must not send a click reply");
    // B1: the next wake task gets the same one-use launch as after a click.
    brain.say(
        ev::TASK_UPDATED,
        json!({"task_id":"t1","state":"active","title":"Хеффи, открой Edge","origin":"wake","planned_by":"builtin","local":"command"}),
    );
    c.pump(T).unwrap();
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Edge"))[0]["ok"], true);
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Edge"))[0]["ok"], false);
    assert_eq!(h.opened.borrow().len(), 1);
}

#[test]
fn a_wake_launch_on_a_silent_pc_consumes_its_authority_once() {
    use heffy_client_core::protocol::{Sound, WakeStart};
    let (mut c, mut brain, h, _, _) = launch_session(true);
    c.start_wake(&WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: None,
        talk_idle_s: None,
    })
    .unwrap();
    brain.expect(ev::WAKE_START);
    brain.say("wake.state", json!({"on":true,"word":"Heffy"}));
    c.pump(T).unwrap();
    brain.say("wake.detected", json!({"word":"Heffy","at":1.0}));
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard":true}));
    c.pump(T).unwrap();
    assert!(c.take_wake_request());
    c.send_wake_sound(Sound::Silent).unwrap();
    brain.expect(ev::WAKE_SOUND);
    brain.say(ev::TASK_UPDATED, json!({"task_id":"t1","state":"active","title":"Открой Эдж","origin":"wake","planned_by":"builtin","local":"command"}));
    c.pump(T).unwrap();
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Notepad"))[0]["ok"], false);
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"], true);
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert_eq!(h.opened.borrow().len(), 1);
}

#[test]
fn only_a_current_voice_request_can_switch_to_background() {
    let (mut c, mut brain, _, _, seen) = launch_session(true);
    let request = json!({"origin":"user", "text":"Хеффи, делай сразу!"});
    brain.say(ev::VOICE_ACT_NOW, request.clone());
    c.pump(T).unwrap();
    assert!(!seen.borrow().iter().any(|e| matches!(e, SessionEvent::VoiceActNow)));
    c.send_audio(&[1, 2]).unwrap();
    brain.expect("media");
    c.end_audio(None).unwrap();
    brain.expect(ev::INPUT_AUDIO_END);
    for _ in 0..2 {
        brain.say(ev::VOICE_ACT_NOW, request.clone());
        c.pump(T).unwrap();
    }
    assert_eq!(
        seen.borrow()
            .iter()
            .filter(|e| matches!(e, SessionEvent::VoiceActNow))
            .count(),
        1
    );
}

#[test]
fn an_unverified_brain_never_gets_launch() {
    let (mut c, mut brain, h, create, _) = launch_session_with_owner(true, false);
    assert!(
        !create["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("open.launch"))
    );
    c.send_text("open Microsoft Edge").unwrap();
    brain.expect(ev::INPUT_TEXT_APPEND);
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(
        command(&mut brain, &mut c, launch_cmd("Microsoft Edge"))[0]["ok"],
        false
    );
    assert!(h.opened.borrow().is_empty());
}

#[test]
fn only_the_persons_own_instant_open_may_launch() {
    let refused = json!(heffy_client_core::open::LAUNCH_REFUSED);
    let (mut c, mut brain, h, _, seen) = launch_session(true);
    // No task of the person's running: nothing launches.
    let r = command(&mut brain, &mut c, launch_cmd("Notepad"));
    assert_eq!(r[0]["error"], refused);
    // A model-added task, a History replay, an MCP client: origin model.
    task(&mut brain, &mut c, "t1", "active", "model", "builtin");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Notepad"))[0]["error"], refused);
    // A task the model planned, even the person's own.
    task(&mut brain, &mut c, "t1", "active", "user", "openrouter:test/planner");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Notepad"))[0]["error"], refused);
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    for bad in [
        "notepad.exe",
        "C:\\Windows\\notepad.exe",
        "setup.lnk",
        "run.bat",
        "\\\\server\\share\\x",
        "~\\Documents",
        "notepad C:\\secret.txt",
        "-s",
        "mailto:a@example.org",
    ] {
        let r = command(&mut brain, &mut c, launch_cmd(bad));
        assert_eq!(r[0]["ok"], json!(false), "{bad}");
    }
    for scheme in [
        "file:///C:/Windows/System32/calc.exe",
        "ms-settings:",
        "shell:startup",
        "javascript:alert(1)",
    ] {
        let r = command(&mut brain, &mut c, launch_cmd(scheme));
        assert!(
            r[0]["error"].as_str().unwrap().starts_with("open_scheme_refused"),
            "{scheme}"
        );
    }
    assert!(h.opened.borrow().is_empty(), "nothing refused reaches the launcher");
    assert!(!seen.borrow().iter().any(|e| matches!(e, SessionEvent::Opened { .. })));
    // After the task ends, nothing launches.
    task(&mut brain, &mut c, "t1", "done", "user", "builtin");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Notepad"))[0]["error"], refused);
}

#[test]
fn launch_needs_the_launch_step() {
    let refused = json!(heffy_client_core::open::LAUNCH_REFUSED);
    // Not offered: the flag from the brain changes nothing.
    let (mut c, mut brain, h, create, _) = launch_session(false);
    assert!(
        !create["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("open.launch"))
    );
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    assert_eq!(command(&mut brain, &mut c, launch_cmd("Notepad"))[0]["error"], refused);
    assert!(h.opened.borrow().is_empty());
    // A private-mode session never offers it, and launch there is refused.
    let (mut c, mut brain, _, create) = opening_session(Mode::DryRun, true);
    assert!(
        !create["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("open.launch"))
    );
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    let r = command(&mut brain, &mut c, launch_cmd("FixtureApp"));
    assert_eq!(r[0]["error"], refused);
    // Without `launch` an open in the launch step stays a plan.
    let (mut c, mut brain, _, _, seen) = launch_session(true);
    task(&mut brain, &mut c, "t1", "active", "user", "builtin");
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c1", "line": "open \"Notepad\"", "frame_seq": 1, "mode": "dry-run"}]),
    );
    assert_eq!(r[0]["observed"], json!({"via": "dry-run", "open": "app"}));
    assert!(!seen.borrow().iter().any(|e| matches!(e, SessionEvent::Opened { .. })));
}

/// A session on a computer that can be locked and dimmed.
fn system_session(mode: Mode, answer: Option<Result<(), String>>) -> (Client<MemTransport>, Brain, FakeHandles, Value) {
    let (client_end, brain_end) = mem_pair();
    let (backends, h) = fakes::backends(None);
    *h.system.borrow_mut() = Some(FakeSystem::new(answer));
    let mut cfg = ClientConfig::new("heffy-test/0.1");
    cfg.mode = mode;
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    let mut c = Client::new(cfg, client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    let create = brain.expect("session.create");
    (c, brain, h, create)
}

/// A task as the brain numbers it.
fn numbered(brain: &mut Brain, c: &mut Client<MemTransport>, id: u32, state: &str, origin: &str, planned_by: &str) {
    brain.say(
        "task.updated",
        json!({"task_id": id, "state": state, "title": "brighter", "origin": origin, "planned_by": planned_by, "local": "command"}),
    );
    c.pump(T).unwrap();
}

fn system_cmd(id: &str, line: &str, task: Option<u32>, mode: &str) -> Value {
    let mut cmd = json!({"cmd_id": id, "line": line, "mode": mode});
    if let Some(task) = task {
        cmd["task_id"] = json!(task.to_string());
    }
    json!([cmd])
}

fn asked(h: &FakeHandles) -> Vec<SystemAction> {
    h.system.borrow().as_ref().unwrap().asked.clone()
}

#[test]
fn a_computer_that_can_be_locked_and_dimmed_says_so_and_no_other_does() {
    let (_c, _brain, _h, create) = system_session(Mode::Background, None);
    let caps = create["capabilities"].as_array().unwrap();
    assert!(caps.contains(&json!("system.basic")));

    // An app cannot offer it for a computer that cannot do it.
    let (client_end, brain_end) = mem_pair();
    let (backends, _h) = fakes::backends(None);
    let mut cfg = ClientConfig::new("heffy-test/0.1");
    cfg.extra_capabilities.push("system.basic".into());
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    Client::new(cfg, client_end, backends)
        .start(Duration::from_secs(1))
        .unwrap();
    let create = brain.expect("session.create");
    assert!(
        !create["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("system.basic"))
    );
}

#[test]
fn the_persons_own_request_locks_the_computer_and_changes_the_brightness() {
    for (mode, origin) in [(Mode::Background, "user"), (Mode::Drive, "wake")] {
        let (mut c, mut brain, h, _) = system_session(mode, Some(Ok(())));
        for (id, line, action) in [
            (
                1,
                "system brightness 60",
                SystemAction::Brightness(Brightness::Absolute(60)),
            ),
            (
                2,
                "system brightness +10",
                SystemAction::Brightness(Brightness::Relative(10)),
            ),
            (
                3,
                "system brightness -10",
                SystemAction::Brightness(Brightness::Relative(-10)),
            ),
            (4, "system lock", SystemAction::Lock),
        ] {
            numbered(&mut brain, &mut c, id, "active", origin, "builtin");
            let r = command(&mut brain, &mut c, system_cmd("c1", line, Some(id), mode.as_str()));
            assert_eq!(r[0]["ok"], true, "{line}: {r:?}");
            assert_eq!(r[0]["observed"], json!({"via": "system"}));
            assert_eq!(asked(&h).last(), Some(&action));
            numbered(&mut brain, &mut c, id, "done", origin, "builtin");
        }
        assert_eq!(asked(&h).len(), 4);
        assert!(h.posted.borrow().is_empty(), "no key or click stands in for it");
    }
}

#[test]
fn a_system_line_needs_the_persons_own_builtin_task_and_runs_once() {
    let (mut c, mut brain, h, _) = system_session(Mode::Background, Some(Ok(())));
    let refused = |r: &[Value]| r[0]["ok"] == false && r[0]["error"] == "system_refused";
    // No task at all, then a task of a model, then one that a routine or an agent started.
    assert!(refused(&command(
        &mut brain,
        &mut c,
        system_cmd("c1", "system lock", None, "background")
    )));
    numbered(&mut brain, &mut c, 1, "active", "user", "model");
    assert!(refused(&command(
        &mut brain,
        &mut c,
        system_cmd("c2", "system lock", Some(1), "background")
    )));
    numbered(&mut brain, &mut c, 2, "active", "mcp", "builtin");
    assert!(refused(&command(
        &mut brain,
        &mut c,
        system_cmd("c3", "system lock", Some(2), "background")
    )));
    // The right task, under another mode or another number.
    numbered(&mut brain, &mut c, 3, "active", "user", "builtin");
    assert!(refused(&command(
        &mut brain,
        &mut c,
        system_cmd("c4", "system lock", Some(3), "drive")
    )));
    assert!(refused(&command(
        &mut brain,
        &mut c,
        system_cmd("c5", "system lock", Some(9), "background")
    )));
    assert!(asked(&h).is_empty());
    // One line for one request.
    let r = command(
        &mut brain,
        &mut c,
        system_cmd("c6", "system brightness 60", Some(3), "background"),
    );
    assert_eq!(r[0]["ok"], true);
    assert!(refused(&command(
        &mut brain,
        &mut c,
        system_cmd("c7", "system lock", Some(3), "background")
    )));
    assert_eq!(asked(&h).len(), 1);
}

/// The planner began the task, then the decider named a command for the person's own words.
#[test]
fn a_task_understood_from_the_persons_own_words_gets_the_same_one_line() {
    let (mut c, mut brain, h, _) = system_session(Mode::Background, Some(Ok(())));
    let run = |c: &mut Client<MemTransport>, brain: &mut Brain, id: &str, line: &str, task: u32| {
        command(brain, c, system_cmd(id, line, Some(task), "background"))[0]["error"].clone()
    };
    let refused = json!("system_refused");
    numbered(&mut brain, &mut c, 1, "active", "user", "openai:gpt-6-luna");
    assert_eq!(run(&mut c, &mut brain, "c1", "system lock", 1), refused);
    numbered(&mut brain, &mut c, 1, "active", "user", "words");
    assert_eq!(run(&mut c, &mut brain, "c2", "system brightness -10", 1), Value::Null);
    // Its row again, with a new note for example, gives nothing more.
    numbered(&mut brain, &mut c, 1, "active", "user", "words");
    assert_eq!(run(&mut c, &mut brain, "c3", "system lock", 1), refused);
    // Never for a request that is not the person's.
    numbered(&mut brain, &mut c, 2, "active", "model", "words");
    assert_eq!(run(&mut c, &mut brain, "c4", "system lock", 2), refused);
    assert_eq!(asked(&h), [SystemAction::Brightness(Brightness::Relative(-10))]);
}

#[test]
fn guide_and_a_plain_dry_run_never_touch_the_computer() {
    for mode in [Mode::Guide, Mode::DryRun] {
        let (mut c, mut brain, h, _) = system_session(mode, Some(Ok(())));
        numbered(&mut brain, &mut c, 1, "active", "user", "builtin");
        let r = command(
            &mut brain,
            &mut c,
            system_cmd("c1", "system lock", Some(1), mode.as_str()),
        );
        assert_eq!(r[0]["error"], "system_refused", "{mode:?}");
        assert!(asked(&h).is_empty());
    }
}

#[test]
fn a_monitor_that_refuses_is_reported_and_a_wrong_line_is_not_run() {
    let (mut c, mut brain, h, _) = system_session(Mode::Background, Some(Err("brightness_unsupported".into())));
    numbered(&mut brain, &mut c, 1, "active", "user", "builtin");
    let r = command(
        &mut brain,
        &mut c,
        system_cmd("c1", "system brightness 60", Some(1), "background"),
    );
    assert_eq!(r[0]["error"], "brightness_unsupported");
    for (i, line) in [
        "system",
        "system brightness 101",
        "system brightness +-5",
        "system lock now",
        "system shutdown",
    ]
    .into_iter()
    .enumerate()
    {
        let task = 10 + i as u32;
        numbered(&mut brain, &mut c, task, "active", "user", "builtin");
        let r = command(&mut brain, &mut c, system_cmd("c1", line, Some(task), "background"));
        assert_eq!(r[0]["ok"], false, "{line}");
    }
    assert_eq!(asked(&h).len(), 1);
}

#[test]
fn a_slow_monitor_holds_the_line_and_a_stop_gives_it_up() {
    let (mut c, mut brain, h, _) = system_session(Mode::Background, None);
    numbered(&mut brain, &mut c, 1, "active", "user", "builtin");
    brain.say(
        "computer.commands",
        json!({"cmds": system_cmd("c1", "system brightness 60", Some(1), "background")}),
    );
    c.pump(T).unwrap();
    c.pump(Duration::from_millis(5)).unwrap();
    assert!(brain.idle(), "nothing is reported while the monitor is still at it");
    assert_eq!(asked(&h).len(), 1, "it is asked once");
    let cancelled = h.system.borrow().as_ref().unwrap().cancelled.clone();
    assert!(!cancelled.load(std::sync::atomic::Ordering::Acquire));
    c.user_stop().unwrap();
    assert!(cancelled.load(std::sync::atomic::Ordering::Acquire));
}
