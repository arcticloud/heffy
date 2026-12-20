//! Drawing on the user's screen: the `x-draw` lines (protocol
//! `protocol/heffy-protocol.v1.json`). The app advertises `draw` when
//! drawing is on; the brain then sends shapes, ink and the answer card as
//! ordinary `computer.commands` lines. The session hands each one to the
//! hook below (core's `LineHook`, on the session thread): it is checked the
//! way the overlay will draw it, its frame pixels are moved to screen pixels,
//! the overlay command goes to the UI thread, and the brain hears
//! `observed.via = overlay` or the refusal (`bad_command`, `stale_target`,
//! `no_frame_mapping`), like macOS `ClientSession.runDraw`.

use std::sync::mpsc::Sender;

use heffy_client_core::plan::Mapping;
use heffy_client_core::protocol::WireCommand;
use heffy_client_core::session::{LineContext, LineHook};
use serde_json::{Value, json};

use super::ports::{Internal, Wake};
use crate::contracts::OverlayCmd;
use crate::overlay::draw::{self, Parsed};

/// Frame pixels to screen (virtual-screen physical) pixels.
fn to_screen(m: &Mapping, x: f64, y: f64) -> (f64, f64) {
    let (sx, sy) = scale(m);
    (m.region[0] + x * sx, m.region[1] + y * sy)
}

fn scale(m: &Mapping) -> (f64, f64) {
    (
        m.region[2] / f64::from(m.frame[0].max(1)),
        m.region[3] / f64::from(m.frame[1].max(1)),
    )
}

/// What the overlay must do for draw line `c`, or why it is refused.
/// `Ok(None)`: not a draw line (the session runs it).
pub fn overlay_cmd(c: &WireCommand, ctx: &LineContext) -> Result<Option<OverlayCmd>, String> {
    if !draw::is_draw_line(&c.line) {
        return Ok(None);
    }
    let parsed = draw::parse_line(&c.line).map_err(|e| format!("bad_command: {e}"))?;
    let spec = match parsed {
        Parsed::Clear => return Ok(Some(OverlayCmd::Clear)),
        Parsed::Draw(spec) => spec,
    };
    let line = c.line.trim();
    let command = if let Some(n) = spec.element {
        let r = c
            .element
            .as_ref()
            .ok_or("bad_command: an element line without a table")?;
        if r.n != n {
            return Err("bad_command: element id differs from the table reference".into());
        }
        let [x, y, w, h] = ctx.element.ok_or("stale_target")?;
        let m = ctx.mapping.as_ref().ok_or("no_frame_mapping")?;
        let (sx, sy) = scale(m);
        let (gx, gy) = to_screen(m, x as f64, y as f64);
        json!({"line": line, "rect": {"x": gx.round(), "y": gy.round(), "w": (w as f64 * sx).round(), "h": (h as f64 * sy).round()}})
    } else if spec.nums.is_empty() {
        // `erase @id`, or an answer card placed by the overlay.
        json!({"line": line})
    } else {
        let m = ctx.mapping.as_ref().ok_or("no_frame_mapping")?;
        let mapped =
            draw::map_line(line, |x, y| to_screen(m, x, y), scale(m)).map_err(|e| format!("bad_command: {e}"))?;
        json!({"line": mapped})
    };
    Ok(Some(OverlayCmd::Draw { command }))
}

/// The session's hook for session `serial`: draw lines go to the UI thread
/// as `Internal::Overlay`, everything else to the session.
pub fn hook(out: Sender<Internal>, wake: Wake, serial: u64) -> LineHook {
    Box::new(
        move |c: &WireCommand, ctx: &LineContext| -> Option<Result<Value, String>> {
            match overlay_cmd(c, ctx) {
                Ok(None) => None,
                Ok(Some(cmd)) => {
                    if out.send(Internal::Overlay { serial, cmd }).is_ok() {
                        wake();
                    }
                    Some(Ok(json!({"via": "overlay"})))
                }
                Err(e) => Some(Err(e)),
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use heffy_client_core::protocol::{ElementRef, Mode};

    fn cmd(line: &str) -> WireCommand {
        WireCommand {
            cmd_id: "0001".into(),
            line: line.into(),
            seq: Some(1),
            frame_seq: None,
            mode: None,
            target: None,
            element: None,
            image: None,
            launch: None,
            task_id: None,
            step_id: None,
            retry: None,
            attempt: None,
            recording: None,
        }
    }

    fn ctx() -> LineContext {
        LineContext {
            mapping: Some(Mapping {
                region: [-1920.0, 0.0, 1920.0, 1080.0],
                frame: [960, 540],
            }),
            element: None,
            session_mode: Mode::DryRun,
            drive_consent: false,
            bound: false,
        }
    }

    #[test]
    fn draw_lines_become_overlay_commands_in_screen_pixels() {
        let got = overlay_cmd(&cmd("box 100 50 20 10 \"Start\""), &ctx()).unwrap();
        assert_eq!(
            got,
            Some(OverlayCmd::Draw {
                command: json!({"line": "box -1720 100 40 20 \"Start\""})
            })
        );
        assert_eq!(overlay_cmd(&cmd("clear"), &ctx()).unwrap(), Some(OverlayCmd::Clear));
        assert_eq!(
            overlay_cmd(
                &cmd("erase @a"),
                &LineContext {
                    mapping: None,
                    element: None,
                    session_mode: Mode::DryRun,
                    drive_consent: false,
                    bound: false
                }
            )
            .unwrap(),
            Some(OverlayCmd::Draw {
                command: json!({"line": "erase @a"})
            })
        );
    }

    #[test]
    fn input_lines_are_left_to_the_session() {
        assert_eq!(overlay_cmd(&cmd("click 10 20"), &ctx()).unwrap(), None);
        assert_eq!(overlay_cmd(&cmd("point 10 20"), &ctx()).unwrap(), None);
    }

    #[test]
    fn element_lines_carry_the_element_rectangle() {
        let mut c = cmd("box #3 \"Save\"");
        c.element = Some(ElementRef {
            table: "t1".into(),
            n: 3,
        });
        let mut x = ctx();
        x.element = Some([10, 20, 30, 40]);
        assert_eq!(
            overlay_cmd(&c, &x).unwrap(),
            Some(OverlayCmd::Draw {
                command: json!({"line": "box #3 \"Save\"", "rect": {"x": -1900.0, "y": 40.0, "w": 60.0, "h": 80.0}})
            })
        );
        x.element = None;
        assert_eq!(overlay_cmd(&c, &x).unwrap_err(), "stale_target");
        c.element = None;
        assert!(overlay_cmd(&c, &ctx()).unwrap_err().starts_with("bad_command"));
    }

    #[test]
    fn refusals_are_errors_the_brain_understands() {
        assert!(
            overlay_cmd(&cmd("box 1 2"), &ctx())
                .unwrap_err()
                .starts_with("bad_command")
        );
        assert!(overlay_cmd(&cmd("label 1 2 \"enter your password\""), &ctx()).is_err());
        let none = LineContext {
            mapping: None,
            element: None,
            session_mode: Mode::DryRun,
            drive_consent: false,
            bound: false,
        };
        assert_eq!(overlay_cmd(&cmd("box 1 2 3 4"), &none).unwrap_err(), "no_frame_mapping");
    }
}
