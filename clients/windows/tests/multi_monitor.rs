//! Full-screen capture follows the monitor under the pointer, on any OS: a
//! session over an in-memory brain with three monitors laid out as on a real
//! desk (primary 2560x1440 at 0,0, a 2560x1440 to its left at -2560,0 and a
//! 1920x1080 below at -1265,1440). Each frame names its monitor and scale,
//! and a click in frame pixels lands on that monitor in virtual-screen
//! pixels, negative origins included, then in SendInput's absolute space.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use heffy_client_core::backend::{Capture, Frame};
use heffy_client_core::fakes;
use heffy_client_core::privacy::{CapturePlan, WindowInfo};
use heffy_client_core::protocol::{DisplayInfo, Mode};
use heffy_client_core::transport::{Incoming, MemTransport, Transport, mem_pair};
use heffy_client_core::{Client, ClientConfig};
use heffy_windows::{CLIENT_NAME, frame, keys, winlist};
use serde_json::{Value, json};

const T: Duration = Duration::from_millis(200);

/// `[left, top, right, bottom]` of each monitor, the primary first.
const DESK: [[i32; 4]; 3] = [[0, 0, 2560, 1440], [-2560, 0, 0, 1440], [-1265, 1440, 655, 2520]];
/// SM_X/YVIRTUALSCREEN, SM_CX/CYVIRTUALSCREEN for that desk.
const VIRTUAL: keys::VirtualScreen = [-2560, 0, 5120, 2520];

/// The Windows capture's display logic over a fixed desk: the active display
/// is the one under `pointer` (winlist::display_at, as win::capture does).
struct Desk {
    pointer: Rc<Cell<(i32, i32)>>,
    grabbed: Rc<Cell<u32>>,
}

impl Capture for Desk {
    fn displays(&self) -> Vec<DisplayInfo> {
        DESK.iter()
            .enumerate()
            .map(|(i, r)| DisplayInfo {
                id: i as u32 + 1,
                width_pt: (r[2] - r[0]) as f64,
                height_pt: (r[3] - r[1]) as f64,
                scale: 1.0,
                origin: [r[0] as f64, r[1] as f64],
            })
            .collect()
    }
    fn active_display(&self) -> Option<u32> {
        winlist::display_at(self.pointer.get(), &DESK).map(|i| i as u32 + 1)
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        let r = DESK.get(display.checked_sub(1)? as usize)?;
        Some([r[0] as f64, r[1] as f64, (r[2] - r[0]) as f64, (r[3] - r[1]) as f64])
    }
    fn windows(&self) -> Vec<WindowInfo> {
        Vec::new()
    }
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        self.grabbed.set(display);
        // The real backend caps the frame's longer edge at frame::MAX_EDGE.
        let w = plan.region[2] as u32;
        let h = plan.region[3] as u32;
        let edge = w.max(h);
        let (fw, fh) = if edge > frame::MAX_EDGE {
            if h >= w {
                let fw = ((w as u64 * frame::MAX_EDGE as u64) / h as u64).max(1) as u32;
                (fw, frame::MAX_EDGE)
            } else {
                (frame::MAX_EDGE, (h as u64 * frame::MAX_EDGE as u64 / w as u64) as u32)
            }
        } else {
            (w, h)
        };
        Ok(Frame {
            jpeg: fakes::FIXTURE_JPEG.to_vec(),
            width: fw,
            height: fh,
            owner: None,
        })
    }
}

struct Brain(MemTransport);

impl Brain {
    fn say(&mut self, kind: &str, data: Value) {
        let env = json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
        self.0.send_text(env.to_string()).unwrap();
    }
    fn expect(&mut self, kind: &str) -> Value {
        loop {
            match self.0.recv(T).unwrap().expect("client sent nothing") {
                Incoming::Text(t) => {
                    let v: Value = serde_json::from_str(&t).unwrap();
                    assert_eq!(v["type"], kind, "{v}");
                    return v["data"].clone();
                }
                Incoming::Binary(_) => continue, // the JPEG itself
                Incoming::Closed => panic!("closed"),
            }
        }
    }
}

#[test]
fn full_screen_frames_follow_the_pointer_and_clicks_land_on_that_monitor() {
    let pointer = Rc::new(Cell::new((100, 100)));
    let grabbed = Rc::new(Cell::new(0));
    let (mut backends, _h) = fakes::backends(None);
    backends.capture = Box::new(Desk {
        pointer: pointer.clone(),
        grabbed: grabbed.clone(),
    });
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "test"}));
    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = Mode::DryRun;
    let mut c = Client::new(cfg, client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    let create = brain.expect("session.create");
    let origins: Vec<Value> = create["displays"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["origin"].clone())
        .collect();
    assert_eq!(
        origins,
        [json!([0.0, 0.0]), json!([-2560.0, 0.0]), json!([-1265.0, 1440.0])],
        "every monitor is reported with its origin"
    );

    // (pointer, display, frame width, scale, frame click, expected global point)
    let cases = [
        ((100, 100), 1, 1920, 0.75, (960, 540), (960.5 / 0.75, 540.5 / 0.75)),
        ((-10, 700), 2, 1920, 0.75, (0, 0), (-2560.0 + 0.5 / 0.75, 0.5 / 0.75)),
        ((0, 1500), 3, 1920, 1.0, (10, 20), (-1265.0 + 10.5, 1440.0 + 20.5)),
        ((-1265, 2519), 3, 1920, 1.0, (1919, 1079), (654.5, 2519.5)),
        (
            (2000, 1500),
            1,
            1920,
            0.75,
            (1919, 1079),
            (2560.0 - 0.5 / 0.75, 1440.0 - 0.5 / 0.75),
        ),
    ];
    for (seq, (at, display, width, scale, click, want)) in cases.into_iter().enumerate() {
        let seq = seq as u32 + 1;
        pointer.set(at);
        assert!(c.capture_once().unwrap());
        assert_eq!(grabbed.get(), display, "pointer {at:?}");
        let meta = brain.expect("media.frame.meta");
        assert_eq!(meta["display"], display, "{meta}");
        assert_eq!(meta["width"], width, "{meta}");
        assert_eq!(meta["scale"], scale, "{meta}");
        assert_eq!(meta["seq"], seq);
        brain.say(
            "computer.commands",
            json!({"cmds": [{"cmd_id": format!("c{seq}"), "line": format!("click {} {}", click.0, click.1), "frame_seq": seq, "mode": "dry-run"}]}),
        );
        c.pump(T).unwrap();
        let results = brain.expect("computer.command.results");
        let planned = results["results"][0]["observed"]["planned"][0]
            .as_str()
            .unwrap()
            .to_string();
        let xy: Vec<f64> = planned
            .strip_prefix("mouse_move ")
            .unwrap()
            .split(' ')
            .map(|v| v.parse().unwrap())
            .collect();
        assert!(
            (xy[0] - want.0).abs() <= 0.05 && (xy[1] - want.1).abs() <= 0.05,
            "display {display}: {planned} vs {want:?}"
        );
        // (planned points are printed to 0.1 px.) The point is on the monitor the frame showed, and SendInput can
        // address it on the virtual desktop.
        let on = winlist::display_at((xy[0].floor() as i32, xy[1].floor() as i32), &DESK);
        assert_eq!(on, Some(display as usize - 1), "{planned}");
        let ax = keys::absolute(xy[0], VIRTUAL[0], VIRTUAL[2]).unwrap();
        let ay = keys::absolute(xy[1], VIRTUAL[1], VIRTUAL[3]).unwrap();
        assert!((0..=65535).contains(&ax) && (0..=65535).contains(&ay));
        // And back: the absolute unit lands on the same pixel.
        let px = VIRTUAL[0] as f64 + (ax as f64 * VIRTUAL[2] as f64 / 65536.0);
        assert_eq!(px.floor(), xy[0].floor(), "x round trip for {planned}");
    }
    // An older frame still maps through its own monitor, not the newest one.
    brain.say(
        "computer.commands",
        json!({"cmds": [{"cmd_id": "old", "line": "click 10 20", "frame_seq": 3, "mode": "dry-run"}]}),
    );
    c.pump(T).unwrap();
    let results = brain.expect("computer.command.results");
    assert_eq!(
        results["results"][0]["observed"]["planned"][0],
        "mouse_move -1254.5 1460.5"
    );
}
