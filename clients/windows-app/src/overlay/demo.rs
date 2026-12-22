//! `heffy --overlay-demo [--visible-to-capture] [--fast] [--idle-test [--wake]]`: a ~30 s
//! tour of the overlay on every monitor. Prints to the console it was
//! started from. Esc twice ends it early; it always ends by itself.

use super::win;
use super::{Options, OverlayHandle, spawn_with};
use crate::contracts::{BuddyState, OverlayCmd, UiAction};
use serde_json::json;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};

struct Tour {
    h: OverlayHandle,
    replies: Receiver<UiAction>,
    start: Instant,
    escapes: Vec<Instant>,
    esc_down: bool,
    stop: bool,
}

impl Tour {
    fn send(&self, c: OverlayCmd) {
        self.h.send(c);
    }

    /// Wait until `t` seconds into the tour, watching Esc and replies.
    fn until(&mut self, t: f64) {
        let deadline = self.start + Duration::from_secs_f64(t);
        while !self.stop && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(15));
            let down = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16 & 0x8000 != 0;
            if down && !self.esc_down {
                let now = Instant::now();
                self.escapes
                    .retain(|e| now.duration_since(*e) < Duration::from_millis(1500));
                self.escapes.push(now);
                if self.escapes.len() >= 2 {
                    println!("demo: Esc twice, ending");
                    self.stop = true;
                }
            }
            self.esc_down = down;
            while let Ok(a) = self.replies.try_recv() {
                println!("demo: reply {}", serde_json::to_string(&a).unwrap_or_default());
            }
        }
    }

    fn at(&mut self, t: f64, c: OverlayCmd) {
        self.until(t);
        if !self.stop {
            self.send(c);
        }
    }
}

fn state(s: BuddyState) -> OverlayCmd {
    OverlayCmd::State { state: s, text: None }
}

pub fn run() -> Result<(), String> {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let args: Vec<String> = std::env::args().collect();
    let visible = args.iter().any(|a| a == "--visible-to-capture");
    // Shorter tour (the stills only).
    let fast = args.iter().any(|a| a == "--fast");
    let idle = args.iter().any(|a| a == "--idle-test");
    let (atx, arx) = mpsc::channel();
    let (h, join) = spawn_with(
        atx,
        Options {
            visible_to_capture: visible,
            log: true,
            dark: args.iter().any(|a| a == "--light").then_some(false),
        },
    )?;
    println!("demo: overlay up (visible to capture: {visible})");
    let mons = win::monitors();
    let Some(primary) = mons.iter().find(|m| m.primary).or(mons.first()) else {
        return Err("no monitor".into());
    };
    let p = primary.rect;
    let mut tour = Tour {
        h,
        replies: arx,
        start: Instant::now(),
        escapes: Vec::new(),
        esc_down: false,
        stop: false,
    };
    if idle {
        // An idle companion for 10 s: frames only while it settles.
        tour.at(0.0, OverlayCmd::Rest { follow: false });
        if args.iter().any(|a| a == "--wake") {
            // Listening for its name: the faint ring while idle.
            tour.send(OverlayCmd::Wake { on: true });
        }
        tour.until(10.0);
        tour.h.quit();
        let _ = join.join();
        println!("demo: idle test done");
        return Ok(());
    }
    let s = primary.scale;
    // The stage: the companion parked left of centre on the primary monitor.
    let (cx, cy) = (p.x + p.w * 0.30, p.y + p.h * 0.42);
    let park = |x: f64, y: f64| OverlayCmd::Point { x, y };

    tour.at(0.1, park(cx, cy));
    tour.at(1.4, state(BuddyState::Listening));
    // Mic levels (a voice-like envelope) and the words as they are heard.
    let words = ["Find", "the", "quarterly", "report", "and", "send", "it", "to", "Anna"];
    let mut t: f64 = 1.5;
    let mut said = 0;
    while t < 4.1 {
        let lv = (0.5 + 0.5 * (t * 9.0).sin()) * (0.35 + 0.65 * (t * 2.3).sin().abs());
        tour.at(t, OverlayCmd::MicLevel { level: lv as f32 });
        let heard = (((t - 2.0) / 0.22).floor() as i64 + 1).clamp(0, words.len() as i64) as usize;
        if heard > said {
            said = heard;
            tour.send(OverlayCmd::Transcript {
                text: words[..said].join(" "),
            });
        }
        t += 0.05;
    }
    tour.at(4.2, OverlayCmd::MicLevel { level: 0.0 });
    tour.at(4.3, state(BuddyState::Thinking));
    tour.at(4.3, park(cx, cy));
    tour.at(
        6.0,
        OverlayCmd::State {
            state: BuddyState::Working,
            text: Some("Opening Excel".into()),
        },
    );
    // Drawings next to the companion.
    let (bx, by) = (cx + 260.0 * s, cy - 120.0 * s);
    tour.at(
        6.3,
        OverlayCmd::Draw {
            command: json!(format!(
                "box {} {} {} {} \"Quarterly report\" @r",
                bx as i64,
                by as i64,
                (300.0 * s) as i64,
                (90.0 * s) as i64
            )),
        },
    );
    tour.at(
        6.8,
        OverlayCmd::Draw {
            command: json!(format!(
                "arrow {} {} {} {} color=blue",
                (bx - 140.0 * s) as i64,
                (by + 230.0 * s) as i64,
                (bx - 8.0 * s) as i64,
                (by + 60.0 * s) as i64
            )),
        },
    );
    tour.at(
        7.2,
        OverlayCmd::Draw {
            command: json!(format!(
                "step 1 {} {} \"Open it\" color=indigo",
                (bx + 330.0 * s) as i64,
                (by + 200.0 * s) as i64
            )),
        },
    );
    tour.at(
        7.5,
        OverlayCmd::Draw {
            command: json!(format!(
                "label {} {} \"Sales, Q3\" color=green",
                (bx + 150.0 * s) as i64,
                (by + 260.0 * s) as i64
            )),
        },
    );
    tour.at(7.8, OverlayCmd::Ink { event: json!({"shape": "circle", "params": {"x": (bx + 600.0 * s) as i64, "y": (by + 40.0 * s) as i64, "r": (36.0 * s) as i64}, "color": "#4285ff", "ttl_ms": 6000}) });
    tour.at(
        8.0,
        OverlayCmd::Say {
            text: "I found the quarterly report. It is the second file in Documents.".into(),
        },
    );
    if !fast {
        // Flights to every monitor's centre, back to the stage.
        let mut tt = 10.0;
        for m in &mons {
            let c = m.rect.center();
            tour.at(tt, park(c.x, c.y));
            tt += 1.3;
        }
        tour.at(tt, park(cx, cy));
        tour.at(
            tt + 0.2,
            OverlayCmd::Draw {
                command: json!(format!(
                    "pen {} {} 60 -30 60 30 60 -30 60 30 speed=slow color=red",
                    (cx + 40.0 * s) as i64,
                    (cy + 200.0 * s) as i64
                )),
            },
        );
        tour.at(
            tt + 0.4,
            OverlayCmd::Draw {
                command: json!(format!(
                    "card {} {} \"Sales grew 12% in Q3.\\nThe file is shared with Anna.\"",
                    (cx + 480.0 * s) as i64,
                    (cy + 140.0 * s) as i64
                )),
            },
        );
    }
    let tc = if fast { 10.0 } else { 16.5 };
    tour.at(tc, OverlayCmd::Clear);
    tour.at(tc + 0.1, park(cx, cy));
    tour.at(
        tc + 0.3,
        OverlayCmd::Confirm {
            id: "demo-1".into(),
            summary: "Send the email to Anna".into(),
            seconds: 8.0,
            more: false,
        },
    );
    println!(
        "demo: confirmation shown at {:.1} s; click Yes or No, or wait 8 s",
        tc + 0.3
    );
    tour.until(tc + 8.7);
    tour.at(tc + 8.8, OverlayCmd::ConfirmDone { id: "demo-1".into() });
    tour.at(tc + 8.9, park(cx, cy));
    tour.at(tc + 9.0, state(BuddyState::Paused));
    tour.at(
        tc + 10.2,
        OverlayCmd::State {
            state: BuddyState::Error,
            text: Some("Couldn't reach Mail".into()),
        },
    );
    tour.at(tc + 11.4, state(BuddyState::Done));
    tour.at(tc + 11.5, park(cx, cy));
    tour.at(tc + 12.6, OverlayCmd::Draw { command: json!("answer \"## Done\\nThe report went to **Anna**.\\n- Sales grew 12%\\n- Costs held flat\\n1. Open Mail\\n2. Check Sent\"") });
    tour.at(tc + 12.7, park(cx, cy));
    tour.at(tc + 14.6, state(BuddyState::Idle));
    tour.at(tc + 14.6, OverlayCmd::Rest { follow: false });
    tour.until(tc + 15.5);
    tour.h.quit();
    let _ = join.join();
    while let Ok(a) = tour.replies.try_recv() {
        println!("demo: reply {}", serde_json::to_string(&a).unwrap_or_default());
    }
    println!("demo: done");
    Ok(())
}
