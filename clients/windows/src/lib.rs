//! Heffy client for Windows.
//!
//! The session, protocol, safety and privacy rules come from
//! `heffy-client-core`. This crate adds the Windows backends:
//!
//! - capture: Windows.Graphics.Capture. Full screen (the default): one
//!   monitor item, the monitor under the pointer. Private mode (opt-in): one item per top-level window of
//!   the bound process (pid plus creation time), composited on black; no
//!   window, no frame ([`frame`], [`winlist`], `win::capture`).
//! - accessibility: UI Automation, one cache request on the target's own
//!   windows; password fields are never read ([`uia`], `win::ax`).
//! - input: UIA patterns (Invoke, Toggle, Select, Value, SetFocus) for
//!   element lines and posted window messages for raw lines in background
//!   mode, never moving the pointer ([`background`]); SendInput tagged with
//!   EVENT_TAG only in drive mode, refused while a modifier is held ([`keys`]).
//! - user monitor: low-level keyboard and mouse hooks; Esc twice stops
//!   everything, user input takes over ([`hooks`], `win::monitor`).
//!
//! Everything that decides something is OS-neutral and tested on any OS.
//! The `win` module only calls the Windows APIs and is compiled on Windows
//! (checked from a Mac with `make check-windows`).

pub mod agent;
pub mod background;
pub mod brain;
pub mod brightness;
pub mod datadir;
pub mod frame;
pub mod hooks;
pub mod keys;
pub mod open;
pub mod pillguard;
pub mod secure;
pub mod trust;
pub mod uia;
pub mod winlist;

#[cfg(windows)]
pub mod win;

use heffy_client_core::consent::Gate;

/// The Windows-only `win` API surface the app calls unconditionally, kept
/// available as the inert non-Windows counterpart.
#[cfg(not(windows))]
pub mod win {
    use crate::open::SystemDirs;

    pub fn system_dirs() -> SystemDirs {
        SystemDirs::default()
    }

    pub mod probe {
        pub fn protect(_pid: u32) {}
    }
}

use heffy_client_core::fakes;
use heffy_client_core::runner::{self, Args, FAKE_TARGET, RunHooks};

/// The window class of Heffy's own overlay windows (click-through,
/// top-most, one per monitor, drawn by the app). The backends never treat
/// them as content: window lists leave them out and the background and drive
/// hit tests look through them, so an overlay over the target never turns
/// an action into `off_target_window`.
pub use winlist::OVERLAY_CLASS;

pub const CLIENT_NAME: &str = concat!(
    "heffy-windows/",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);

/// Shown before the first frame: what is shared, with whom, and how to stop.
pub fn disclosure(a: &Args) -> String {
    let what = match &a.private {
        Some(name) => format!("only the windows of {name} (Private mode)"),
        None => "your full screen (the monitor under the pointer, following it between monitors)".into(),
    };
    format!(
        "Heffy is sharing {what} with the brain at {} until this run ends. \
         Windows draws a yellow border around what is shared. Press Esc twice to stop everything. \
         Esc twice may not reach Heffy while a window running as administrator has focus; \
         click another window first, or close this terminal to stop.",
        a.brain
    )
}

/// Exit code of a command-line start refused with administrator rights (or
/// one whose token could not be checked); distinct from the usage code 2.
pub const EXIT_ELEVATED: i32 = 77;

/// The startup steps before anything is dispatched: parse (which resolves
/// relative `diagnostics export --out` paths), harden the process, then
/// check for administrator rights. Returns the parsed command, or the exit
/// code that stops startup.
fn startup<T, E: std::fmt::Display>(
    parse: impl FnOnce() -> T,
    harden: impl FnOnce() -> Result<(), String>,
    elevated: impl FnOnce() -> Result<bool, E>,
) -> Result<T, i32> {
    let command = parse();
    if let Err(e) = harden() {
        eprintln!("{e}");
        return Err(1);
    }
    // Helpers and agents never act with administrator rights, and they say
    // so without a dialog: one line on the console, a code of its own,
    // before anything is dispatched.
    match elevated() {
        Ok(false) => Ok(command),
        Ok(true) => {
            eprintln!("Heffy's command line does not run with administrator rights. Start Heffy normally instead.");
            Err(EXIT_ELEVATED)
        }
        Err(e) => {
            eprintln!("Heffy's command line could not check its Windows permissions ({e}), so it stopped.");
            Err(EXIT_ELEVATED)
        }
    }
}

/// The binary: `--fake` runs the fake backends on any OS; otherwise the real
/// Windows backends (Windows only).
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let agent_command = match startup(
        // Parse agent commands and resolve relative `diagnostics export --out`
        // paths before hardening moves the current folder to System32 (S2).
        || agent::parse(&args),
        || {
            #[cfg(windows)]
            {
                win::harden_process()
            }
            #[cfg(not(windows))]
            {
                Ok(())
            }
        },
        || -> Result<bool, String> {
            #[cfg(windows)]
            {
                win::process_elevated().map_err(|e| e.to_string())
            }
            #[cfg(not(windows))]
            {
                Ok(false)
            }
        },
    ) {
        Ok(command) => command,
        Err(code) => return code,
    };
    // `mcp`, `doctor` and `diagnostics export`: Heffy for coding agents (agent.rs).
    if let Some(command) = agent_command {
        return match command {
            Ok(command) => agent::run(command, &std::env::current_exe().unwrap_or_default()),
            Err(e) => {
                eprintln!("{e}\nusage: {}", agent::USAGE.trim_start());
                2
            }
        };
    }
    let a = match runner::parse_args(&args) {
        Ok(a) => a,
        Err(e) if e.starts_with("usage:") || e.contains("\nusage:") => {
            eprintln!("{e}\n{}", agent::USAGE);
            return 2;
        }
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let print = |line: String| println!("{line}");
    let result = if a.fake {
        // --fake never starts a brain: it is the Start menu entry's check
        // for one that already answers.
        let backends = fakes::backends(a.private.as_ref().map(|_| FAKE_TARGET)).0;
        runner::run_with_output(CLIENT_NAME, &a, backends, RunHooks::fake(), print).map_err(explain)
    } else {
        run_real(&a, print)
    };
    runner::exit_code(result)
}

/// A real run, with the bundled brain started first when none listens
/// (public #1213), before anything is shared.
fn run_real(a: &Args, print: impl FnMut(String)) -> Result<(), String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let ensured = brain::ensure(&a.brain, &exe, brain::START_WAIT)?;
    let mut started = ensured.started;
    if let Some(b) = &started {
        for note in b.notes() {
            eprintln!("brain: {note}");
        }
    }
    // The brain may listen on the next free port (another program held the asked one).
    let a = &Args {
        brain: ensured.url,
        ..a.clone()
    };
    let owner_token = ensured.owner_token;
    // A run without --text only checks the connection: no capture backend,
    // no input hooks; the fake ones stand in and no frame is sent. It still
    // proves the token of the brain this run started.
    let result = if a.text.is_none() {
        let backends = fakes::backends(None).0;
        let hooks = RunHooks {
            owner_token,
            ..RunHooks::fake()
        };
        runner::run_with_output(CLIENT_NAME, a, backends, hooks, print)
    } else {
        real(a, owner_token, print)
    };
    match &mut started {
        // The brain this run started: if it died, its own output says why.
        Some(b) => result.map_err(|e| match b.exited() {
            Some(why) => format!("{e}\n{why}"),
            None => e,
        }),
        None => result.map_err(explain),
    }
}

/// "cannot reach the brain" alone does not say what to do: add how to start
/// one. Only for a brain this run did not start.
pub fn explain(error: String) -> String {
    if error.starts_with("cannot reach the brain:") {
        format!("{error}\n{}", brain::START_HINT)
    } else {
        error
    }
}

#[cfg(windows)]
fn real(a: &Args, owner_token: Option<String>, output: impl FnMut(String)) -> Result<(), String> {
    win::init()?;
    let target = a.private.as_deref().map(win::find_target).transpose()?;
    let backends = win::backends(target, a.mode == heffy_client_core::protocol::Mode::Background)?;
    let monitor = win::monitor::Monitor::start()?;
    let hooks = RunHooks {
        // Unused without --private (full screen binds nothing).
        target: target.unwrap_or(FAKE_TARGET),
        // The session owns the monitor; the hooks come off when it ends.
        user_events: Box::new(move || monitor.drain()),
        // What is shared, printed once the user said yes.
        consent: Some(Gate::terminal(a.yes).sharing(disclosure(a))),
        owner_token,
    };
    runner::run_with_output(CLIENT_NAME, a, backends, hooks, output)
}

#[cfg(not(windows))]
fn real(a: &Args, owner_token: Option<String>, _: impl FnMut(String)) -> Result<(), String> {
    let _ = RunHooks {
        target: FAKE_TARGET,
        user_events: Box::new(Vec::new),
        consent: Some(Gate::terminal(a.yes)),
        owner_token,
    };
    Err("the real Windows backends run on Windows only; use --fake here".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_name_reports_the_package_release() {
        let release = CLIENT_NAME.strip_prefix("heffy-windows/").unwrap();
        assert!(release.split('.').eq(env!("CARGO_PKG_VERSION").split('.').take(2)));
    }

    #[test]
    fn the_disclosure_names_what_is_shared() {
        let full = runner::parse_args(&["--fake".to_string()]).unwrap();
        assert!(disclosure(&full).contains("full screen"));
        assert!(disclosure(&full).contains("Esc twice"));
        assert!(
            disclosure(&full).contains("running as administrator has focus"),
            "the hooks' known gap is said"
        );
        let private = runner::parse_args(&["--private".to_string(), "notepad".to_string()]).unwrap();
        assert!(disclosure(&private).contains("only the windows of notepad"));
    }

    #[test]
    fn a_refused_brain_says_how_to_start_one() {
        let refused = "cannot reach the brain: connection refused (os error 10061)".to_string();
        let explained = explain(refused.clone());
        assert!(explained.starts_with(&refused));
        assert!(explained.contains("heffy-brain.cmd"), "{explained}");
        assert!(explained.contains("--port"), "{explained}");
        let other = "handshake failed: bad response".to_string();
        assert_eq!(explain(other.clone()), other);
    }

    #[test]
    fn real_backends_say_where_they_run() {
        #[cfg(not(windows))]
        assert!(
            real(&runner::parse_args(&[]).unwrap(), None, |_| {})
                .unwrap_err()
                .contains("Windows only")
        );
    }

    #[test]
    fn startup_parses_before_hardening_and_checks_elevation_before_dispatch() {
        let log = std::cell::RefCell::new(Vec::new());
        let result: Result<Option<Result<agent::Agent, String>>, i32> = startup(
            || {
                log.borrow_mut().push("parse");
                Some(Ok(agent::Agent::Doctor {
                    json: false,
                    port: None,
                }))
            },
            || {
                log.borrow_mut().push("harden");
                Ok(())
            },
            || -> Result<bool, String> {
                log.borrow_mut().push("elevated");
                Ok(false)
            },
        );
        let command = result.expect("startup succeeds");
        log.borrow_mut().push("dispatch");
        assert!(matches!(command, Some(Ok(agent::Agent::Doctor { .. }))));
        assert_eq!(*log.borrow(), ["parse", "harden", "elevated", "dispatch"]);
    }

    #[test]
    fn startup_keeps_a_parse_error_until_hardening_and_elevation_finish() {
        let log = std::cell::RefCell::new(Vec::new());
        let result: Result<Option<Result<agent::Agent, String>>, i32> = startup(
            || {
                log.borrow_mut().push("parse");
                Some(Err("bad args".to_string()))
            },
            || {
                log.borrow_mut().push("harden");
                Ok(())
            },
            || -> Result<bool, String> {
                log.borrow_mut().push("elevated");
                Ok(false)
            },
        );
        assert_eq!(result.unwrap().unwrap().unwrap_err(), "bad args");
        assert_eq!(*log.borrow(), ["parse", "harden", "elevated"]);
    }

    #[test]
    fn startup_stops_with_code_1_when_hardening_fails() {
        let log = std::cell::RefCell::new(Vec::new());
        let result = startup(
            || {
                log.borrow_mut().push("parse");
                None::<()>
            },
            || {
                log.borrow_mut().push("harden");
                Err("could not harden".to_string())
            },
            || -> Result<bool, String> {
                log.borrow_mut().push("elevated");
                Ok(false)
            },
        );
        assert_eq!(result.unwrap_err(), 1);
        assert_eq!(*log.borrow(), ["parse", "harden"]);
    }

    #[test]
    fn startup_stops_with_code_77_and_skips_dispatch_when_elevated_or_check_fails() {
        for elevated in [Ok(true), Err("token unreadable".to_string())] {
            let log = std::cell::RefCell::new(Vec::new());
            let result = startup(
                || {
                    log.borrow_mut().push("parse");
                    None::<()>
                },
                || {
                    log.borrow_mut().push("harden");
                    Ok(())
                },
                || -> Result<bool, String> {
                    log.borrow_mut().push("elevated");
                    elevated
                },
            );
            assert_eq!(result.unwrap_err(), EXIT_ELEVATED);
            assert_eq!(*log.borrow(), ["parse", "harden", "elevated"]);
        }
    }
}
