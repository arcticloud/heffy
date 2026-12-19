//! public #1213: the binary, with no brain listening and no bundled brain
//! next to it (a cargo build), says how to start one; a peer that accepts
//! and fails the handshake keeps its own error. Loopback and --fake only.
//!
//! An elevated shell never reaches the brain: the command line refuses with
//! its own code before anything is dispatched. There the tests assert that
//! refusal, and no peer ever waits for a connection that is never made.

use std::net::TcpListener;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

fn run(url: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_heffy-windows"))
        .args(["--fake", "--brain", url])
        .output()
        .unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

/// In an elevated shell the command line refuses by design, with its own
/// code and one line, before anything is dispatched.
#[allow(dead_code)]
fn refused_elevated(out: &Output) -> bool {
    out.status.code() == Some(77) && stderr(out).contains("administrator rights")
}

fn assert_refused(out: &Output) {
    assert_eq!(out.status.code(), Some(77), "{}", stderr(out));
    assert!(
        stderr(out).contains("Heffy's command line does not run with administrator rights"),
        "{}",
        stderr(out)
    );
    assert!(
        !stderr(out).contains("heffy-brain.cmd"),
        "nothing was dispatched: {}",
        stderr(out)
    );
    assert!(!stderr(out).contains("handshake failed:"), "{}", stderr(out));
}

/// Whether this test's own process (and so every child it starts) runs with
/// administrator rights, from the token itself, before anything is run.
#[cfg(windows)]
fn this_process_is_elevated() -> bool {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: *mut std::ffi::c_void, access: u32, token: *mut *mut std::ffi::c_void) -> i32;
        fn GetTokenInformation(
            token: *mut std::ffi::c_void,
            kind: u32,
            info: *mut std::ffi::c_void,
            len: u32,
            returned: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
    }
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION: u32 = 20;
    let mut token = std::ptr::null_mut();
    let mut elevated = 0u32;
    let mut returned = 0u32;
    // SAFETY: an owned token of this process and a sized out-buffer.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        GetTokenInformation(
            token,
            TOKEN_ELEVATION,
            (&mut elevated as *mut u32).cast(),
            4,
            &mut returned,
        );
    }
    elevated != 0
}

#[cfg(not(windows))]
fn this_process_is_elevated() -> bool {
    false
}

/// The peer's accept, bounded: a child that never connects (a refusal, a
/// crash) cannot hang this test.
fn a_peer(listen: &TcpListener, max: Duration) -> Option<std::net::TcpStream> {
    listen
        .set_nonblocking(true)
        .unwrap_or_else(|e| panic!("the listener: {e}"));
    let until = Instant::now() + max;
    let connection = loop {
        match listen.accept() {
            Ok((connection, _)) => break Some(connection),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > until {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("the listener: {e}"),
        }
    };
    listen
        .set_nonblocking(false)
        .unwrap_or_else(|e| panic!("the listener: {e}"));
    connection
}

#[test]
fn a_refused_brain_says_how_to_start_one() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}/v1/session", listener.local_addr().unwrap());
    drop(listener);
    if this_process_is_elevated() {
        // The command line refuses before anything is dispatched; no brain
        // behaviour can be exercised from here.
        assert_refused(&run(&url));
        return;
    }
    let out = run(&url);
    let error = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{error}");
    assert!(error.contains("cannot reach the brain:"), "{error}");
    assert!(error.contains("heffy-brain.cmd"), "{error}");
}

#[test]
fn a_failed_handshake_keeps_its_own_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}/v1/session", listener.local_addr().unwrap());
    if this_process_is_elevated() {
        // Nothing is dispatched: no peer, no wait, only the refusal.
        assert_refused(&run(&url));
        return;
    }
    // The peer runs beside the child (a connect waits in the backlog
    // until it is accepted): its bounded wait is shorter than the
    // handshake would ever need, and the child connects within seconds of
    // starting, so a child that never connects cannot hang this test.
    let peer = std::thread::spawn(move || {
        a_peer(&listener, Duration::from_secs(30)).map(|c| c.shutdown(std::net::Shutdown::Both).unwrap())
    });
    let out = run(&url);
    peer.join().unwrap().expect("the child connected to the peer");
    let error = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{error}");
    assert!(error.contains("handshake failed:"), "{error}");
    assert!(!error.contains("heffy-brain.cmd"), "{error}");
}
