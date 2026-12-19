//! The update waiter is a copy of heffy.exe in a folder this user can
//! write (`%LOCALAPPDATA%\Heffy\updates`). A DLL planted next to it under
//! the name of one heffy.exe imports must not load: every DLL comes from
//! System32. The copies planted here are System32's own files, so a failure
//! loads nothing harmful; the test only looks at where each module came from.
//!
//! The test is the waiter's debugger: Windows tells it about every DLL the
//! process loads, as it loads it, until the process ends. So the DLLs the
//! waiter loads later, by name (`msi.dll`, `userenv.dll`), are seen too, and
//! the test says they were seen (R1-11).
#![cfg(windows)]

use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[path = "../../windows/tests/common/pe.rs"]
mod pe;

#[repr(C)]
struct DebugEvent {
    code: u32,
    pid: u32,
    tid: u32,
    _pad: u32,
    /// The union of the per-event structures; `LOAD_DLL_DEBUG_INFO` starts
    /// with the DLL's file handle.
    info: [u64; 20],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn WaitForDebugEvent(event: *mut DebugEvent, ms: u32) -> i32;
    fn ContinueDebugEvent(pid: u32, tid: u32, status: u32) -> i32;
    fn GetFinalPathNameByHandleW(file: *mut c_void, path: *mut u16, len: u32, flags: u32) -> u32;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(token: *mut c_void, kind: u32, info: *mut c_void, len: u32, returned: *mut u32) -> i32;
}

/// `TokenElevation` for the token this test process runs with: the waiter
/// refuses elevated, so the test knows which exit code to expect.
fn process_elevated() -> bool {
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

const EXCEPTION_DEBUG_EVENT: u32 = 1;
const CREATE_PROCESS_DEBUG_EVENT: u32 = 3;
const EXIT_PROCESS_DEBUG_EVENT: u32 = 5;
const LOAD_DLL_DEBUG_EVENT: u32 = 6;
const DBG_CONTINUE: u32 = 0x0001_0002;
const DBG_EXCEPTION_NOT_HANDLED: u32 = 0x8001_0001;
const DEBUG_ONLY_THIS_PROCESS: u32 = 0x2;

fn final_path(file: *mut c_void) -> Option<String> {
    let mut buf = [0u16; 1024];
    // SAFETY: a file handle the debug event gave us and a sized buffer.
    let n = unsafe { GetFinalPathNameByHandleW(file, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
    (n > 0 && n < buf.len()).then(|| {
        String::from_utf16_lossy(&buf[..n])
            .trim_start_matches(r"\\?\")
            .to_lowercase()
    })
}

/// Runs `cmd` as `DEBUG_ONLY_THIS_PROCESS` until it ends and returns every
/// module it loaded, as full lower-case paths, and its exit.
fn run_and_list_modules(cmd: &mut Command) -> (Vec<String>, bool, Option<i32>) {
    use std::os::windows::process::CommandExt;
    let mut child = cmd
        .creation_flags(DEBUG_ONLY_THIS_PROCESS)
        .spawn()
        .expect("the waiter starts");
    let mut loaded = Vec::new();
    let until = Instant::now() + Duration::from_secs(60);
    let mut ended = false;
    let mut ev = DebugEvent {
        code: 0,
        pid: 0,
        tid: 0,
        _pad: 0,
        info: [0; 20],
    };
    while Instant::now() < until {
        // SAFETY: a struct of the documented size; this thread started the process.
        if unsafe { WaitForDebugEvent(&mut ev, 5000) } == 0 {
            continue;
        }
        let mut status = DBG_CONTINUE;
        match ev.code {
            LOAD_DLL_DEBUG_EVENT | CREATE_PROCESS_DEBUG_EVENT => {
                let file = ev.info[0] as *mut c_void;
                if !file.is_null() {
                    if let Some(p) = final_path(file) {
                        loaded.push(p);
                    }
                    // SAFETY: the handle the event owns.
                    unsafe { CloseHandle(file) };
                }
            }
            EXCEPTION_DEBUG_EVENT => {
                // The first breakpoint is the loader's own; anything else is the program's.
                let code = ev.info[0] as u32;
                if code != 0x8000_0003 {
                    status = DBG_EXCEPTION_NOT_HANDLED;
                }
            }
            _ => {}
        }
        let (pid, tid, code) = (ev.pid, ev.tid, ev.code);
        // SAFETY: the process and thread this event came from.
        unsafe { ContinueDebugEvent(pid, tid, status) };
        if code == EXIT_PROCESS_DEBUG_EVENT {
            ended = true;
            break;
        }
    }
    if !ended {
        let _ = child.kill();
    }
    let code = child.wait().ok().and_then(|s| s.code());
    (loaded, ended, code)
}

/// The DLLs Windows always loads from System32 itself (KnownDLLs).
fn known_dlls() -> Vec<String> {
    let out = Command::new("reg")
        .args([
            "query",
            r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\KnownDLLs",
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter(|w| w.to_lowercase().ends_with(".dll"))
        .map(|w| w.to_lowercase())
        .collect()
}

#[test]
fn a_dll_planted_beside_the_waiter_is_never_loaded() {
    let exe = Path::new(env!("CARGO_BIN_EXE_heffy"));
    let system32 = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    let known = known_dlls();
    let imported: Vec<String> = pe::imports(exe)
        .into_iter()
        .map(|d| d.to_lowercase())
        .filter(|d| !d.starts_with("api-ms-") && !d.starts_with("ext-ms-") && !known.contains(d))
        .filter(|d| system32.join(d).is_file())
        .collect();
    // Also loaded later, from System32 by name: msi.dll and userenv.dll.
    let planted: Vec<String> = imported
        .iter()
        .cloned()
        .chain(["msi.dll".to_string(), "userenv.dll".to_string()])
        .collect();
    assert!(
        !imported.is_empty(),
        "heffy.exe imports DLLs that are not KnownDLLs, so the test means something"
    );
    let dir = std::env::temp_dir().join(format!("heffy-plant-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let waiter = dir.join("heffy-handoff.exe");
    std::fs::copy(exe, &waiter).unwrap();
    // The waiter's reopen target must never be the owner's installed Heffy:
    // the test stages its own copy in its own sandbox and points the waiter
    // at it in the waiter's environment. The production handoff cannot
    // carry that variable (the app starts the waiter with the pinned
    // environment of `minimal_env` only), and `reopen` still opens its
    // target only when only trusted accounts can change it — the staged
    // copy is refused, so nothing is started at all.
    let staged = dir.join("staged");
    std::fs::create_dir_all(&staged).unwrap();
    let staged_exe = staged.join("heffy.exe");
    std::fs::copy(exe, &staged_exe).unwrap();
    assert!(
        staged_exe.starts_with(&dir),
        "the reopen target stays in this test's sandbox"
    );
    for d in &planted {
        std::fs::copy(system32.join(d), dir.join(d)).unwrap();
    }
    // A process that is already gone: the waiter has nothing to wait for and
    // goes on to read the installed version (msi.dll) and the person's
    // environment (userenv.dll), then ends.
    let gone = {
        let mut p = Command::new("cmd").args(["/d", "/c", "exit"]).spawn().unwrap();
        let pid = p.id();
        let _ = p.wait();
        pid
    };
    let mut cmd = Command::new(&waiter);
    cmd.args([
        "--finish-update",
        // After Restart: only then the person's environment is read (G6).
        "--relaunch",
        "--wait-pid",
        &gone.to_string(),
        "--file",
        "Heffy-windows-x64.msi",
        "--version",
        "0.3.0",
        "--sha256",
        &"a".repeat(64),
        "--size",
        "1",
    ])
    .env_clear()
    .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
    .env("LOCALAPPDATA", dir.join("local"))
    .env("HEFFY_TEST_REOPEN_EXE", &staged_exe)
    .env("PATH", &dir)
    .current_dir(&dir)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    let (loaded, ended, code) = run_and_list_modules(&mut cmd);
    assert!(ended, "the waiter ran to its end ({loaded:?})");
    let lower: Vec<String> = loaded.iter().map(|m| m.to_lowercase()).collect();
    let here = dir.to_string_lossy().to_lowercase();
    let from_here: Vec<&String> = lower
        .iter()
        .filter(|m| m.starts_with(&here) && !m.ends_with("heffy-handoff.exe"))
        .collect();
    assert!(from_here.is_empty(), "loaded from the waiter's folder: {from_here:?}");
    let sys = system32.to_string_lossy().to_lowercase();
    // R1-11: the DLLs it loads by name, later, were really loaded, from System32.
    for late in ["msi.dll", "userenv.dll"] {
        let all: Vec<&String> = lower.iter().filter(|m| m.ends_with(&format!("\\{late}"))).collect();
        assert_eq!(
            all,
            [&format!("{sys}\\{late}")],
            "{late} loaded from System32 and only from there: {lower:?}"
        );
    }
    assert!(
        imported
            .iter()
            .any(|d| lower.iter().any(|m| m == &format!("{sys}\\{d}"))),
        "the imported DLLs came from System32: {lower:?}"
    );
    // The waiter's silence is observable: it never shows a dialog, and its
    // exit code and one log line say what it did. With administrator rights
    // it refuses with 3; without them, with nothing staged here, the
    // handoff fails with 1 and leaves one fixed line in its own app log
    // (LOCALAPPDATA is this test's folder).
    if process_elevated() {
        assert_eq!(code, Some(3), "an elevated waiter refuses without a dialog");
    } else {
        assert_eq!(code, Some(1), "with nothing staged the handoff fails and says so");
        let log =
            std::fs::read_to_string(dir.join("local").join("Heffy").join("logs").join("app.log")).unwrap_or_default();
        assert!(log.contains("The update was not installed."), "{log:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
