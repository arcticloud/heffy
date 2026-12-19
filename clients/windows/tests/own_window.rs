//! Drive mode never clicks or types into Heffy's own windows (H1): a
//! window of this test process stands in for Heffy's panel. Shows a
//! small window, so it runs only with HEFFY_WINDOWS_E2E=1.
#![cfg(windows)]

use std::time::Duration;

use heffy_client_core::backend::Input;
use heffy_client_core::lines::Button;
use heffy_client_core::plan::PlannedEvent;
use heffy_client_core::protocol::Mode;
use heffy_windows::win::{input::WinInput, probe};
use heffy_windows::winlist::OWN_WINDOW;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetForegroundWindow, MSG, PM_REMOVE, PeekMessageW, SW_SHOW,
    SetForegroundWindow, ShowWindow, TranslateMessage, WINDOW_STYLE, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::w;

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: this thread's own message queue.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[test]
fn drive_refuses_points_and_keys_on_our_own_window() {
    if std::env::var("HEFFY_WINDOWS_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set HEFFY_WINDOWS_E2E=1 (shows a small window)");
        return;
    }
    // Physical pixels, as the client works in.
    heffy_windows::win::init().unwrap();
    // SAFETY: a plain top-most popup of the predefined STATIC class, destroyed below.
    let h: HWND = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            w!("STATIC"),
            w!("Heffy own-window test"),
            // SS_NOTIFY: a static window that answers hit tests.
            WS_POPUP | WS_VISIBLE | WINDOW_STYLE(0x100),
            200,
            200,
            300,
            200,
            None,
            None,
            None,
            None,
        )
    }
    .expect("test window");
    // SAFETY: the window just created.
    unsafe {
        let _ = ShowWindow(h, SW_SHOW);
    }
    for _ in 0..10 {
        pump();
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(
        probe::is_own_window(probe::window_at(350, 300, false)),
        "the test window is under the point"
    );

    let mut input = WinInput::default();
    let click = [
        PlannedEvent::MouseMove { x: 350.0, y: 300.0 },
        PlannedEvent::MouseDown { button: Button::Left },
        PlannedEvent::MouseUp { button: Button::Left },
    ];
    let r = input.post(&click, Mode::Drive, None);
    println!("click on our own window in full-screen Drive: {r:?}");
    assert_eq!(r, Err(OWN_WINDOW.to_string()));
    assert!(input.held().is_empty(), "nothing was pressed");

    // SAFETY: may fail when another process owns the foreground; checked below.
    let front = unsafe {
        let _ = SetForegroundWindow(h);
        pump();
        GetForegroundWindow()
    };
    if front == h {
        let r = input.post(&[PlannedEvent::Unicode { text: "sk-or-x".into() }], Mode::Drive, None);
        println!("typing while our own window is in front: {r:?}");
        assert_eq!(r, Err(OWN_WINDOW.to_string()));
    } else {
        println!("typing check skipped: Windows kept another window in front");
    }
    // SAFETY: the window this test created.
    unsafe {
        let _ = DestroyWindow(h);
    }
    pump();
}
