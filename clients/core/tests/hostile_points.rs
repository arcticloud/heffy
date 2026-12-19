//! A brain's point that is not finite or is far off every screen never
//! reaches the overlay as a global point (M4): it is dropped, and a sane one
//! still maps.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use heffy_client_core::fakes;
use heffy_client_core::protocol::{encode, ev};
use heffy_client_core::session::{Client, ClientConfig, SessionEvent};
use heffy_client_core::transport::{Transport, mem_pair};
use serde_json::json;

fn safety_at(x: f64, y: f64) -> Option<[f64; 2]> {
    let (transport, mut brain) = mem_pair();
    let (backends, _h) = fakes::backends(None);
    let mut c = Client::new(ClientConfig::new("heffy-windows/test"), transport, backends);
    let seen: Rc<RefCell<Vec<SessionEvent>>> = Rc::default();
    let s2 = seen.clone();
    c.set_event_sink(Box::new(move |e| s2.borrow_mut().push(e)));
    brain
        .send_text(encode(
            ev::SESSION_CREATED,
            Some("s"),
            0.0,
            1,
            &json!({"session": "s", "brain": "t"}),
        ))
        .unwrap();
    c.start(Duration::from_secs(1)).unwrap();
    assert!(c.capture_once().unwrap());
    let event = json!({"cmd_id": "c1", "target": {"x": x, "y": y}, "frame_seq": 1});
    brain
        .send_text(encode(ev::SAFETY_STARTED, Some("s"), 1.0, 2, &event))
        .unwrap();
    for _ in 0..5 {
        let _ = c.pump(Duration::from_millis(20));
    }
    let at = seen
        .borrow()
        .iter()
        .find_map(|e| match e {
            SessionEvent::SafetyStarted { at, .. } => Some(*at),
            _ => None,
        })
        .expect("the safety event reaches the app");
    at
}

#[test]
fn a_huge_safety_target_is_dropped_and_a_sane_one_maps() {
    assert_eq!(safety_at(1e308, 10.0), None, "1e308 would map to infinity");
    assert_eq!(safety_at(10.0, -1e300), None);
    assert_eq!(safety_at(2.0e7, 10.0), None, "far off every screen");
    let at = safety_at(100.0, 50.0).expect("a point on the frame");
    assert!(at.iter().all(|v| v.is_finite()), "{at:?}");
}
