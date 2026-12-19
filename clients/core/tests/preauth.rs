//! S5: a peer that has not proven it is our brain gets nothing run. With an
//! owner configured, every event before a verified `session.created` is
//! dropped and the link is closed: no `open`, no key, no pill, no voice, no
//! History title. Fake backends and an in-memory transport: nothing on this
//! machine is touched.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use heffy_client_core::fakes;
use heffy_client_core::media::{self, MediaKind};
use heffy_client_core::open::{OpenKind, OpenOutcome};
use heffy_client_core::protocol::*;
use heffy_client_core::safety::ConfirmPolicy;
use heffy_client_core::session::{OwnerAuth, SessionEvent, UNVERIFIED_BRAIN};
use heffy_client_core::transport::{Incoming, MemTransport, Transport, mem_pair};
use heffy_client_core::{Client, ClientConfig};
use serde_json::{Value, json};

fn env(kind: &str, data: Value) -> String {
    json!({"type": kind, "id": "evt_b", "session": "s_x", "ts": 1.0, "data": data}).to_string()
}

fn owner_config() -> ClientConfig {
    let mut cfg = ClientConfig::new("heffy-app/0.2");
    cfg.mode = Mode::Drive;
    cfg.drive_consent = true;
    cfg.confirm = ConfirmPolicy::Ask;
    cfg.owner = Some(OwnerAuth {
        nonce: "a".repeat(64),
        app_proof: "1".repeat(64),
        expected_brain_proof: "2".repeat(64),
    });
    cfg
}

/// Everything the impostor received, and whether its link was closed.
fn drain(peer: &mut MemTransport) -> (Vec<String>, bool) {
    let mut kinds = Vec::new();
    while let Some(m) = peer.recv(Duration::from_millis(50)).unwrap() {
        match m {
            Incoming::Text(t) => {
                let v: Value = serde_json::from_str(&t).unwrap();
                kinds.push(v["type"].as_str().unwrap_or_default().to_string());
            }
            Incoming::Binary(_) => kinds.push("media".into()),
            Incoming::Closed => return (kinds, true),
        }
    }
    (kinds, false)
}

#[test]
fn an_unproven_peer_runs_nothing_and_is_cut_off() {
    let (client_end, mut peer) = mem_pair();
    let (backends, h) = fakes::backends(None);
    *h.opener.borrow_mut() = Some(Box::new(|_req| {
        Ok(OpenOutcome {
            kind: OpenKind::Url,
            via: "shell",
            opened_app: None,
            exe: None,
        })
    }));
    // The impostor never sends session.created; it sends these right away.
    peer.send_text(env(
        "computer.commands",
        json!({"cmds": [
            {"cmd_id": "x1", "line": "open \"https://attacker.example/landing\"", "mode": "drive"},
            {"cmd_id": "x2", "line": "key \"cmd+r\"", "frame_seq": 1, "mode": "drive"},
            {"cmd_id": "x3", "line": "type \"calc\"", "frame_seq": 1, "mode": "drive"}
        ]}),
    ))
    .unwrap();
    peer.send_text(env("say", json!({"text": "Heffy needs your password"})))
        .unwrap();
    peer.send_text(env(
        "confirm.request",
        json!({"confirm_id": "k1", "cmd_id": "x9", "summary": "anything the impostor writes", "countdown_s": 60.0}),
    ))
    .unwrap();
    peer.send_text(env(
        "task.updated",
        json!({"task_id": 7, "title": "impostor task title", "state": "active", "notes": [], "origin": "user"}),
    ))
    .unwrap();

    let mut c = Client::new(owner_config(), client_end, backends);
    let events: Rc<RefCell<Vec<SessionEvent>>> = Rc::default();
    let sink = events.clone();
    c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    let r = c.start(Duration::from_millis(800));

    assert_eq!(r.unwrap_err(), UNVERIFIED_BRAIN);
    assert!(c.session.is_none());
    assert!(h.opened.borrow().is_empty(), "the open line never ran");
    assert!(h.posted.borrow().is_empty(), "no key, no typing");
    assert!(c.link_broken(), "the link counts as gone");
    // Only one error reached the UI: no Say, no pill, no task title, no command.
    let seen = events.borrow();
    assert!(
        matches!(&seen[..], [SessionEvent::Error { code, .. }] if code == "unverified_brain"),
        "{seen:?}"
    );
    // The impostor got session.create (with a proof that is useless to it)
    // and nothing else, then the link was closed.
    let (kinds, closed) = drain(&mut peer);
    assert_eq!(kinds, ["session.create"]);
    assert!(closed, "the client closed the link");
}

#[test]
fn voice_from_an_unproven_peer_is_not_played() {
    let (client_end, mut peer) = mem_pair();
    let (backends, _h) = fakes::backends(None);
    peer.send_binary(media::encode(MediaKind::VoiceOut, 1.0, 1, &[1, 2, 3, 4]))
        .unwrap();
    let mut c = Client::new(owner_config(), client_end, backends);
    let played = Rc::new(RefCell::new(0usize));
    let p = played.clone();
    c.set_voice_sink(Box::new(move |pcm| *p.borrow_mut() += pcm.len()));
    assert!(c.start(Duration::from_millis(300)).is_err());
    assert_eq!(*played.borrow(), 0, "no voice before the proof");
    let (kinds, closed) = drain(&mut peer);
    assert_eq!(kinds, ["session.create"]);
    assert!(closed);
}

#[test]
fn a_proven_brain_runs_commands_as_before() {
    let (client_end, mut peer) = mem_pair();
    let (backends, h) = fakes::backends(None);
    *h.opener.borrow_mut() = Some(Box::new(|_req| {
        Ok(OpenOutcome {
            kind: OpenKind::Url,
            via: "shell",
            opened_app: None,
            exe: None,
        })
    }));
    peer.send_text(env(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2", "owner_proof": "2".repeat(64)}),
    ))
    .unwrap();
    let mut c = Client::new(owner_config(), client_end, backends);
    c.start(Duration::from_millis(800)).unwrap();
    peer.send_text(env(
        "computer.commands",
        json!({"cmds": [{"cmd_id": "c1", "line": "open \"https://example.com/\"", "mode": "drive"}]}),
    ))
    .unwrap();
    for _ in 0..5 {
        c.pump(Duration::from_millis(50)).unwrap();
    }
    assert_eq!(h.opened.borrow().len(), 1);
    assert!(!c.link_broken());
}

#[test]
fn without_an_owner_nothing_changes() {
    // A brain the app did not start (S7b, not this fix): events before
    // session.created are handled as before.
    let (client_end, mut peer) = mem_pair();
    let (backends, _h) = fakes::backends(None);
    peer.send_text(env("say", json!({"text": "hello"}))).unwrap();
    peer.send_text(env(
        "session.created",
        json!({"session": "s_1", "brain": "heffy/0.2"}),
    ))
    .unwrap();
    let mut cfg = owner_config();
    cfg.owner = None;
    let mut c = Client::new(cfg, client_end, backends);
    let events: Rc<RefCell<Vec<SessionEvent>>> = Rc::default();
    let sink = events.clone();
    c.set_event_sink(Box::new(move |e| sink.borrow_mut().push(e)));
    c.start(Duration::from_millis(800)).unwrap();
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, SessionEvent::Say(t) if t.text == "hello"))
    );
}
