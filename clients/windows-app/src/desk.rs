//! Is the person at this desktop (S21)? The wake word never listens while
//! the Windows session is locked or disconnected (WTS session notifications
//! to the tray window), nor while the input desktop is not the person's
//! own (the lock screen, the UAC secure desktop, a disconnected session:
//! `OpenInputDesktop` fails or names another desktop). Read-only: nothing
//! here touches input or the screen.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// WTS_SESSION_LOCK and the like, set from the tray window's messages.
static LOCKED: AtomicBool = AtomicBool::new(false);
static DISCONNECTED: AtomicBool = AtomicBool::new(false);

/// `WM_WTSSESSION_CHANGE` with its `wParam` code (winuser.h values).
pub fn session_change(code: u32) {
    match code {
        7 => LOCKED.store(true, Ordering::SeqCst),            // WTS_SESSION_LOCK
        8 => LOCKED.store(false, Ordering::SeqCst),           // WTS_SESSION_UNLOCK
        2 | 4 => DISCONNECTED.store(true, Ordering::SeqCst),  // WTS_CONSOLE/REMOTE_DISCONNECT
        1 | 3 => DISCONNECTED.store(false, Ordering::SeqCst), // WTS_CONSOLE/REMOTE_CONNECT
        _ => {}
    }
}

/// Locked or disconnected, as the notifications said.
pub fn session_away() -> bool {
    LOCKED.load(Ordering::SeqCst) || DISCONNECTED.load(Ordering::SeqCst)
}

/// The desktop that gets input is this session's "Default" one. False when
/// it cannot be opened (the lock screen, the secure desktop) or has another
/// name ("Winlogon", "Screen-saver").
#[cfg(windows)]
pub fn input_desktop_is_ours() -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
    };
    unsafe {
        let Ok(desk) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else {
            return false;
        };
        let mut name = [0u16; 64];
        let mut needed = 0u32;
        let read = GetUserObjectInformationW(
            HANDLE(desk.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            (name.len() * 2) as u32,
            Some(&mut needed),
        );
        let _ = CloseDesktop(desk);
        if read.is_err() {
            return false;
        }
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        String::from_utf16_lossy(&name[..end]).eq_ignore_ascii_case("Default")
    }
}

#[cfg(not(windows))]
pub fn input_desktop_is_ours() -> bool {
    true
}

/// The controller's view: away when the notifications say so, or when the
/// input desktop is not ours (checked at most twice a second).
pub struct RealDesk {
    checked: Option<(Instant, bool)>,
}

impl RealDesk {
    pub fn new() -> Self {
        Self { checked: None }
    }
}

impl Default for RealDesk {
    fn default() -> Self {
        Self::new()
    }
}

const POLL: Duration = Duration::from_millis(500);

impl crate::controller::ports::DeskPort for RealDesk {
    fn away(&mut self) -> bool {
        if session_away() {
            return true;
        }
        let now = Instant::now();
        match self.checked {
            Some((at, ours)) if now.saturating_duration_since(at) < POLL => !ours,
            _ => {
                let ours = input_desktop_is_ours();
                self.checked = Some((now, ours));
                !ours
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_and_disconnect_notifications_set_and_clear_away() {
        session_change(7);
        assert!(session_away());
        session_change(2);
        session_change(8);
        assert!(session_away(), "unlocked but still disconnected");
        session_change(1);
        assert!(!session_away());
        session_change(5); // a logon: no change
        assert!(!session_away());
    }
}
