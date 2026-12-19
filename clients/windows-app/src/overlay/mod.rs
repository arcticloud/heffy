//! The companion overlay: buddy cursor, status pill, mic rings, bubbles,
//! drawings and the confirmation pill. Work package D.
//!
//! One thread owns one click-through, top-most, capture-excluded window per
//! monitor (class `HeffyOverlay`) and draws with Direct2D into
//! DirectComposition swap chains. Commands arrive on a channel; the sender
//! wakes the thread with a posted thread message. The user's answer to a
//! confirmation comes back as `UiAction::ConfirmReply` (`injected: true` when
//! the click was synthetic).
#![allow(dead_code)]

mod anim;
pub mod draw;
pub(crate) mod fonts;
mod layout;
pub(crate) mod model;
pub(crate) mod theme;

#[cfg(windows)]
mod render;
#[cfg(windows)]
mod sheet;
#[cfg(windows)]
mod win;

use crate::contracts::{OverlayCmd, UiAction};
#[cfg(windows)]
use std::sync::mpsc;
use std::sync::mpsc::Sender;

/// Posted to the overlay thread when a command is queued.
#[cfg(windows)]
const WM_OVERLAY_WAKE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x0D;

enum Msg {
    Cmd(OverlayCmd),
    Quit,
}

#[derive(Clone, Copy, Debug, Default)]
struct Options {
    /// Start with the overlay visible to screen capture (WDA_NONE).
    visible_to_capture: bool,
    /// Print what happens to stdout (the demo).
    log: bool,
    /// Force the dark (true) or light (false) palette instead of the system's.
    dark: Option<bool>,
}

/// Commands go to the overlay thread; cheap to clone.
#[derive(Clone)]
pub struct OverlayHandle {
    tx: Sender<Msg>,
    thread_id: u32,
}

impl OverlayHandle {
    pub fn send(&self, cmd: OverlayCmd) {
        if self.tx.send(Msg::Cmd(cmd)).is_ok() {
            self.wake();
        }
    }

    /// Ends the overlay thread and closes its windows.
    pub fn quit(&self) {
        let _ = self.tx.send(Msg::Quit);
        self.wake();
    }

    fn wake(&self) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            let _ = windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                self.thread_id,
                WM_OVERLAY_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// Checks a draw line the way the overlay will (shape, options, limits on
/// text, points, width, colour, secrets), so the controller can refuse it
/// with feedback before acknowledging. Board limits (24 on screen, 8 kept)
/// are applied when it is drawn.
pub fn check_draw_line(line: &str) -> Result<(), String> {
    draw::parse_line(line).map(|_| ())
}

/// Starts the overlay thread. User answers to confirmations come back on
/// `actions` as `UiAction::ConfirmReply`.
pub fn spawn(actions: Sender<UiAction>) -> Result<OverlayHandle, String> {
    spawn_with(actions, Options::default()).map(|(h, _)| h)
}

#[cfg(windows)]
fn spawn_with(
    actions: Sender<UiAction>,
    opts: Options,
) -> Result<(OverlayHandle, std::thread::JoinHandle<()>), String> {
    let (tx, rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let join = std::thread::Builder::new()
        .name("heffy-overlay".into())
        .spawn(move || win::run(rx, actions, opts, ready_tx))
        .map_err(|e| format!("overlay thread: {e}"))?;
    let thread_id = ready_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|_| "overlay thread did not start".to_string())??;
    Ok((OverlayHandle { tx, thread_id }, join))
}

#[cfg(not(windows))]
fn spawn_with(
    _actions: Sender<UiAction>,
    _opts: Options,
) -> Result<(OverlayHandle, std::thread::JoinHandle<()>), String> {
    Err("the overlay needs Windows".into())
}

#[cfg(windows)]
mod demo;

/// `heffy --companion-sheet DIR`: every companion state to PNG, no window.
#[cfg(windows)]
pub fn sheet(args: &[String]) -> Result<(), String> {
    sheet::run(args)
}

/// `heffy --companion-sheet DIR`: every companion state to PNG, no window.
#[cfg(not(windows))]
pub fn sheet(_args: &[String]) -> Result<(), String> {
    Err("--companion-sheet needs Windows".into())
}

/// `--overlay-demo [--visible-to-capture]`: every state, mic levels, a
/// transcript and a reply, flights to every monitor, drawings and a
/// confirmation (prints the reply). Ends after ~30 s or Esc twice.
pub fn demo() -> Result<(), String> {
    #[cfg(windows)]
    {
        demo::run()
    }
    #[cfg(not(windows))]
    {
        Err("the overlay needs Windows".into())
    }
}
