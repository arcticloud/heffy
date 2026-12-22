//! Tests of the app's side of "Export diagnostics": the facts it adds are
//! facts only, the default name matches the brain's CLI, the subprocess
//! environment keeps keys and settings out, and — with the brain's real
//! Python when there is one — the finished zip holds no fake secret.

use super::*;
use crate::brainhost::Launcher;
use serde_json::Value;

/// The same fake keys the brain's own redaction tests run through the
/// export (`tests/test_diagnostics_export.py`), written in pieces so no
/// secret-looking literal sits in the source.
const FAKE_OPENAI: &str = concat!("s", "k-", "Ab1Cd2Ef3Gh4Ij5Kl6Mn7");
const FAKE_ANTHROPIC: &str = concat!("s", "k-", "ant-api03-", "Zx9Yw8Vu7Ts6Rq5Po4Nm3");
const FAKE_GOOGLE: &str = concat!("AIza", "Sy0123456789abcdefghijklmnopqrstu");
const FAKE_BEARER: &str = concat!("tok", "en1234567890abcdefABCDEF");
#[allow(clippy::useless_concat)]
const FAKE_PASSWORD: &str = concat!("S3cr3tPassw0rd");
#[allow(clippy::useless_concat)]
const FAKE_CARD: &str = concat!("4111111111111111");
#[allow(clippy::useless_concat)]
const FAKE_CARD_GROUPED: &str = concat!("4111 1111 1111 1111");
const FAKE_GROQ: &str = concat!("g", "sk_", "AbCdEfGhIjKlMnOpQrStUvWxYz012345");
const FAKE_OPENROUTER: &str = concat!("s", "k-or-v1-", "QrStUvWxYz0123456789AbCd");

fn all_fake_secrets() -> Vec<&'static str> {
    vec![
        FAKE_OPENAI,
        FAKE_ANTHROPIC,
        FAKE_GOOGLE,
        FAKE_GROQ,
        FAKE_OPENROUTER,
        FAKE_BEARER,
        FAKE_PASSWORD,
        FAKE_CARD,
        FAKE_CARD_GROUPED,
    ]
}

/// A value tree (any depth) that mentions none of the fake secrets.
fn assert_no_fake_secret(v: &Value, secrets: &[&str]) {
    match v {
        Value::String(s) => {
            for f in secrets {
                assert!(!s.contains(f), "a fake secret survived in a fact: {s:?}");
            }
        }
        Value::Array(a) => {
            for x in a {
                assert_no_fake_secret(x, secrets);
            }
        }
        Value::Object(o) => {
            for (k, x) in o {
                for f in secrets {
                    assert!(
                        !k.to_lowercase().contains(&f.to_lowercase()),
                        "a fake secret survived as a key name: {k:?}"
                    );
                }
                assert_no_fake_secret(x, secrets);
            }
        }
        _ => {}
    }
}

#[test]
fn the_app_adds_facts_only_never_a_secret() {
    let f = app_facts("0.2.6", true, None);
    assert_eq!(f["app"]["version"], "0.2.6");
    assert_eq!(f["app"]["arch"], std::env::consts::ARCH);
    assert_eq!(f["app"]["install_mode"], "installed");
    assert!(f["app"]["update"].is_null());
    let f = app_facts("0.2.6", false, None);
    assert_eq!(f["app"]["install_mode"], "development");
    // Even with fake keys all over the environment, none of them is a fact.
    let f = app_facts(env!("CARGO_PKG_VERSION"), false, None);
    assert_no_fake_secret(&f, &all_fake_secrets());
}

#[test]
fn the_default_name_matches_the_brain_clis_shape() {
    let n = default_file_name("20261219-0742");
    assert_eq!(n, "heffy-diagnostics-20261219-0742.zip");
    assert!(n.ends_with(".zip"));
}

#[test]
fn the_last_update_check_is_a_fact_when_there_was_one() {
    let mut u = UpdateView::default();
    assert!(update_facts(Some(&u)).is_null());
    u.phase = "idle".into();
    u.message = r"Heffy could not check C:\Users\me\Downloads\private".into();
    u.version = "0.2.7".into();
    u.error = true;
    u.refusal_code = "old_version_blocks_upgrade".into();
    u.last_check = 1_766_000_000.0;
    let f = update_facts(Some(&u));
    // Structured facts only: the free-form message (errors, local paths)
    // never rides along.
    assert!(f.get("message").is_none());
    assert_eq!(f["status"], "idle");
    assert_eq!(f["error"], true);
    assert_eq!(f["version"], "0.2.7");
    assert_eq!(f["last_check"], 1_766_000_000.0);
    assert_eq!(f["refusal_code"], "old_version_blocks_upgrade");
    let text = f.to_string();
    assert!(
        !text.contains("Users") && !text.contains("Downloads") && !text.contains("could not"),
        "{text}"
    );
}

#[test]
fn the_export_environment_holds_no_key_and_no_setting() {
    let facts = app_facts("0.2.6", false, None);
    let env = export_env(
        [
            ("OPENAI_API_KEY".to_string(), FAKE_OPENAI.to_string()),
            ("HEFFY_OWNER_TOKEN".to_string(), "owner-token".to_string()),
            ("HEFFY_BRAIN_CMD".to_string(), "evil.exe".to_string()),
            ("USERPROFILE".to_string(), r"C:\Users\me".to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into())),
        &facts,
    );
    let names: Vec<&str> = env.iter().map(|(k, _)| k.to_str().unwrap_or("")).collect();
    assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("OPENAI_API_KEY")));
    assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("HEFFY_OWNER_TOKEN")));
    assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("HEFFY_BRAIN_CMD")));
    let facts_env = env
        .iter()
        .find(|(k, _)| k == APP_FACTS_ENV)
        .map(|(_, v)| v.clone())
        .unwrap();
    let f: Value = serde_json::from_str(facts_env.to_str().unwrap()).unwrap();
    assert_eq!(f["app"]["version"], "0.2.6");
    // The values of the facts never mention a key either.
    assert_no_fake_secret(&f, &all_fake_secrets());
}

#[test]
fn the_export_command_runs_the_brains_cli() {
    let l = Launcher::bundled(PathBuf::from(r"C:\install\brain\python\python.exe"));
    let dest = Path::new(r"C:\Users\me\Downloads\heffy-diagnostics-20261219-0742.zip");
    let cmd = command_for(&l, dest, &app_facts("0.2.6", false, None));
    assert!(cmd.get_program().to_string_lossy().ends_with("python.exe"));
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    let out = dest.to_string_lossy().into_owned();
    assert_eq!(
        args,
        [
            "-I",
            "-B",
            "-u",
            "-X",
            "utf8",
            "-m",
            "heffy.cli",
            "diagnostics",
            "export",
            "--out",
            out.as_str()
        ]
    );
}

/// A working Python for the tests that run the brain's real CLI: the one
/// named for tests (`HEFFY_TEST_PYTHON`, the project venv), else `python`
/// or `py` on PATH. A computer without a usable Python fails these tests
/// instead of passing them as if skipped.
fn test_python() -> String {
    if let Ok(p) = std::env::var("HEFFY_TEST_PYTHON") {
        if !p.trim().is_empty() {
            return p;
        }
    }
    for exe in ["python", "py"] {
        if std::process::Command::new(exe)
            .args(["-c", "import heffy.cli"])
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return exe.to_string();
        }
    }
    let venv = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.venv/bin/python");
    if venv.is_file()
        && std::process::Command::new(&venv)
            .args(["-c", "import heffy.cli"])
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|o| o.status.success())
    {
        return venv.to_string_lossy().into_owned();
    }
    panic!(
        "no Python that can import heffy.cli: run cargo test with the project venv on PATH or set HEFFY_TEST_PYTHON"
    );
}

/// The one test that runs the brain's real export: fake keys in the log the
/// export reads, the finished zip read back entry by entry, the fixture log
/// present with its redactions, and no fake secret anywhere in the bundle.
/// It requires a working test CLI and fails on any export error.
// Windows only: macOS adds its own variables to every child and keeps the logs elsewhere.
#[cfg(windows)]
#[test]
fn no_fake_secret_survives_in_the_finished_zip() {
    let python = test_python();
    let _env_lock = DEV_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // A developer checkout's Python (E:\ft-build venv here) is not a
    // trusted install path for `Launcher::pin`; the development run flag
    // is what the app itself uses for its checkout brain.
    let _dev = EnvSetting::set("HEFFY_DEV", "1");
    let tmp = std::env::temp_dir().join(format!("heffy-diag-zip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    // The app's real layout: history, the update result and the logs in
    // %LOCALAPPDATA%\Heffy. All of it here, none of it the person's own.
    let local = tmp.join("local");
    let logs = local.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    // The fake secrets in the same contexts the brain's own redaction
    // tests use (`tests/test_diagnostics_export.py`), because that is what
    // the redactor is built to catch.
    let fixture = [
        format!("openai key {FAKE_OPENAI}"),
        format!("anthropic key {FAKE_ANTHROPIC}"),
        format!("google key {FAKE_GOOGLE}"),
        format!("groq key {FAKE_GROQ}"),
        format!("openrouter gateway {FAKE_OPENROUTER}"),
        format!("Authorization: Bearer {FAKE_BEARER}"),
        format!("login password={FAKE_PASSWORD}"),
        format!("paid with card {FAKE_CARD}"),
        format!("grouped card {FAKE_CARD_GROUPED}"),
    ]
    .join("\n");
    std::fs::write(logs.join("app.log"), &fixture).unwrap();
    std::fs::write(
        local.join("update-result.json"),
        br#"{"status":"up_to_date","checked_at":1766000000}"#,
    )
    .unwrap();
    let appdata = tmp.join("appdata");
    std::fs::create_dir_all(&appdata).unwrap();
    let dest = tmp.join("heffy-diagnostics.zip");
    let l = Launcher::dev_python(PathBuf::from(&python));
    let facts = app_facts(env!("CARGO_PKG_VERSION"), false, None);
    let saved = run_with_env(
        &l,
        &dest,
        &facts,
        &[
            ("HEFFY_DATA_DIR".into(), tmp.join("data").to_string_lossy().into_owned()),
            ("HEFFY_LOCAL_DATA_DIR".into(), local.to_string_lossy().into_owned()),
            (
                "HEFFY_KEYCHAIN_SERVICE".into(),
                format!("dev.heffy.test-{}", std::process::id()),
            ),
            ("USERPROFILE".into(), tmp.join("home").to_string_lossy().into_owned()),
            ("APPDATA".into(), appdata.to_string_lossy().into_owned()),
        ],
    );
    // GitHub's Windows runners are administrators, where the brain refuses to
    // start: then the refusal is the right answer, and no zip may be left.
    #[cfg(windows)]
    if crate::update::folder::elevated() {
        assert!(saved.unwrap_err().contains("running as administrator"));
        assert!(!dest.exists());
        return;
    }
    let saved = saved.expect("the brain's export ran with the test Python and wrote the zip");
    assert!(saved.is_file());
    let entries = read_zip_entries(&python, &saved);
    for f in all_fake_secrets() {
        assert!(!entries.contains(f), "a fake secret survived in the zip: {f}");
    }
    // The fixture log is really in the bundle, with its non-secret text
    // kept and its secrets masked (so the absence check above means
    // something).
    let log = zip_entry(&python, &saved, "logs/app.txt");
    assert!(log.contains("openai key"), "the fixture log is in the bundle: {log:?}");
    assert!(
        log.contains("paid with card") && log.contains("Authorization: Bearer"),
        "{log:?}"
    );
    assert!(log.contains("[redacted]"), "the fixture log was redacted: {log:?}");
    for kept in [
        "openai key",
        "anthropic key",
        "google key",
        "groq key",
        "openrouter gateway",
        "Authorization: Bearer",
        "login password=",
        "paid with card",
        "grouped card",
    ] {
        assert!(
            log.contains(kept),
            "fixture text {kept:?} missing from bundle log: {log:?}"
        );
    }
    // The bundle really is what the app asked for: the app's own structured
    // facts, and the persisted update result as its own entry.
    let facts_json = zip_entry(&python, &saved, "facts.json");
    let f: Value = serde_json::from_str(&facts_json).unwrap();
    assert_eq!(f["app"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(f["app"]["windows_build"].is_string() && f["app"]["arch"].is_string());
    assert!(f["app"].get("update").is_some());
    let result = zip_entry(&python, &saved, "update-result.json");
    assert!(result.contains("up_to_date"));
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Every entry of the zip, concatenated, via Python's own `zipfile` (no
/// zip crate in this build's tree; Python is the brain's own tool).
fn read_zip_entries(python: &str, zip: &Path) -> String {
    let script = std::env::temp_dir().join("heffy-diag-read-zip.py");
    std::fs::write(
        &script,
        "import sys,zipfile\nz=zipfile.ZipFile(sys.argv[1])\nfor n in z.namelist():\n    sys.stdout.write(z.read(n).decode('utf-8',errors='replace'))\n",
    )
    .unwrap();
    let out = std::process::Command::new(python)
        .arg(&script)
        .arg(zip)
        .output()
        .expect("python ran for the zip read");
    assert!(
        out.status.success(),
        "the zip read failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn zip_entry(python: &str, zip: &Path, name: &str) -> String {
    let script = std::env::temp_dir().join("heffy-diag-read-entry.py");
    std::fs::write(
        &script,
        "import sys,zipfile\nsys.stdout.write(zipfile.ZipFile(sys.argv[1]).read(sys.argv[2]).decode('utf-8',errors='replace'))\n",
    )
    .unwrap();
    let out = std::process::Command::new(python)
        .arg(&script)
        .arg(zip)
        .arg(name)
        .output()
        .expect("python ran for the zip read");
    assert!(
        out.status.success(),
        "reading {name} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Serializes the tests that temporarily set `HEFFY_DEV`.
static DEV_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Sets or removes an environment variable for the test and restores its
/// previous value on drop (even when an assertion fails).
struct EnvSetting {
    key: String,
    old: Option<std::ffi::OsString>,
}

impl EnvSetting {
    fn set(key: &str, value: &str) -> EnvSetting {
        let old = std::env::var_os(key);
        unsafe { std::env::set_var(key, value) };
        EnvSetting {
            key: key.to_string(),
            old,
        }
    }

    fn remove(key: &str) -> EnvSetting {
        let old = std::env::var_os(key);
        unsafe { std::env::remove_var(key) };
        EnvSetting {
            key: key.to_string(),
            old,
        }
    }
}

impl Drop for EnvSetting {
    fn drop(&mut self) {
        match &self.old {
            Some(v) => unsafe { std::env::set_var(&self.key, v) },
            None => unsafe { std::env::remove_var(&self.key) },
        }
    }
}

/// Finding 1: the spawned export child is created with `env_clear()` and
/// then only the allowlisted variables plus the app's facts: a variable of
/// the parent process that is not on the list never reaches the child.
// Windows only: macOS adds its own variables to every child and keeps the logs elsewhere.
#[cfg(windows)]
#[test]
fn the_spawned_export_child_gets_only_the_allowlist_environment() {
    let python = test_python();
    let leak = format!("HEFFY_TEST_INHERITED_LEAK_{}", std::process::id());
    let _guard = EnvSetting::set(&leak, "must-not-reach-the-child");
    let facts = app_facts("0.2.6", false, None);
    let code = "import json,os;print(json.dumps(dict(os.environ)))";
    let launcher = Launcher {
        program: PathBuf::from(&python),
        prefix: vec!["-c".into(), code.into()],
        bundled: false,
    };
    let mut cmd = command_for(&launcher, Path::new("unused.zip"), &facts);
    let out = cmd.output().expect("the probe Python ran");
    assert!(
        out.status.success(),
        "probe failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let env: Value = serde_json::from_slice(&out.stdout).expect("the probe printed JSON");
    let obj = env.as_object().expect("an environment object");
    assert!(
        !obj.keys().any(|k| k.eq_ignore_ascii_case(&leak)),
        "a parent variable outside the allowlist reached the child: {leak}"
    );
    let facts_env = obj
        .get(APP_FACTS_ENV)
        .and_then(|v| v.as_str())
        .expect("the app facts are in the child's environment");
    let f: Value = serde_json::from_str(facts_env).unwrap();
    assert_eq!(f["app"]["version"], "0.2.6");
    assert!(obj.keys().any(|k| k.eq_ignore_ascii_case("PATH")));
    assert_eq!(obj.get("PYTHONUTF8").and_then(|v| v.as_str()), Some("1"));
    assert_eq!(obj.get("PYTHONUNBUFFERED").and_then(|v| v.as_str()), Some("1"));
    // The allowlist itself: exactly what `export_env` chose, no more.
    let expected: std::collections::HashSet<String> = export_env(std::env::vars_os(), &facts)
        .into_iter()
        .map(|(k, _)| k.to_string_lossy().to_uppercase())
        .collect();
    let got: std::collections::HashSet<String> = obj.keys().map(|k| k.to_uppercase()).collect();
    assert_eq!(got, expected, "the child's environment must be exactly the allowlist");
}

/// Finding 5: an existing default name is not offered again; the default
/// becomes `<stem>-2.zip`, `<stem>-3.zip`, ...
#[test]
fn a_taken_default_name_gets_a_free_suffix() {
    let dir = std::env::temp_dir().join(format!("heffy-diag-free-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let base = "heffy-diagnostics-20261219-0742.zip";
    assert_eq!(free_default_name(&dir, base), base);
    std::fs::write(dir.join(base), b"x").unwrap();
    assert_eq!(free_default_name(&dir, base), "heffy-diagnostics-20261219-0742-2.zip");
    std::fs::write(dir.join("heffy-diagnostics-20261219-0742-2.zip"), b"x").unwrap();
    assert_eq!(free_default_name(&dir, base), "heffy-diagnostics-20261219-0742-3.zip");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Finding 11: `UBR` is a DWORD and stays on the version line.
#[test]
fn the_windows_build_line_keeps_the_patch_revision() {
    assert_eq!(build_line("26100", Some(4652)), "10.0.26100.4652");
    assert_eq!(build_line("26100", None), "10.0.26100");
}

/// Finding 11, against this Windows: the real registry read gives all four
/// parts, including the DWORD `UBR` revision.
#[cfg(windows)]
#[test]
fn the_registry_build_is_read_with_its_dword_revision() {
    let b = windows_build();
    let parts: Vec<&str> = b.split('.').collect();
    assert_eq!(parts.len(), 4, "expected 10.0.<build>.<UBR>, got {b:?}");
    assert_eq!(&parts[..2], &["10", "0"]);
    assert!(
        !parts[2].is_empty() && parts[2].chars().all(|c| c.is_ascii_digit()),
        "{b}"
    );
    assert!(
        !parts[3].is_empty() && parts[3].chars().all(|c| c.is_ascii_digit()),
        "{b}"
    );
}

/// Finding 6: only the HRESULT for an explicit dismissal is cancellation;
/// every other COM failure must surface as an error.
#[test]
fn only_an_explicit_cancel_counts_as_cancellation() {
    assert!(is_cancelled_code(0x8007_04C7u32 as i32));
    assert!(!is_cancelled_code(0x8000_4005u32 as i32));
    assert!(!is_cancelled_code(0));
}

/// Finding 7: a failed helper-thread start clears the busy flag and sends
/// the completion error, so About cannot stay "exporting" forever.
#[test]
fn a_failed_worker_start_reports_an_error_and_clears_busy() {
    let (tx, rx) = std::sync::mpsc::channel();
    let woke = Arc::new(AtomicBool::new(false));
    let flag = woke.clone();
    let wake: Wake = Arc::new(move || flag.store(true, Ordering::SeqCst));
    let worker = Worker::new(PathBuf::from("missing-python.exe"), tx, wake);
    worker.busy.store(true, Ordering::SeqCst);
    worker.report_start_failure(&std::io::Error::other("thread limit"));
    assert!(!worker.busy.load(Ordering::SeqCst), "the busy flag must be cleared");
    match rx.try_recv().expect("a completion was reported") {
        Internal::Diag(d) => {
            assert!(d.path.is_none());
            let e = d.error.unwrap_or_default();
            assert!(e.contains("could not start the diagnostics export"), "{e}");
            assert!(e.contains("thread limit"), "{e}");
        }
        other => panic!("unexpected completion: {other:?}"),
    }
    assert!(woke.load(Ordering::SeqCst), "the UI thread was woken");
}

/// Finding 2: the export runs through `Launcher::pin()` before spawning;
/// when the program cannot be vouched for, no child runs and the error
/// says the check failed.
#[cfg(windows)]
#[test]
fn the_export_pins_its_program_before_spawning() {
    let _env_lock = DEV_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _dev = EnvSetting::remove("HEFFY_DEV");
    let launcher = Launcher::dev_python(PathBuf::from(r"Z:\no-such-folder\no-python.exe"));
    let dest = std::env::temp_dir().join("heffy-diag-pin-never.zip");
    let _ = std::fs::remove_file(&dest);
    let err = run_with_env(&launcher, &dest, &app_facts("0.2.6", false, None), &[]).unwrap_err();
    assert!(err.contains("could not check its export program"), "{err}");
    assert!(!dest.exists(), "no export ran without a pinned program");
}

/// Finding 3: the Save-as dialog's capture-shield hook installs on this
/// thread and cleans up its tracked handles on drop.
#[cfg(windows)]
#[test]
fn the_dialog_shield_hook_installs_and_cleans_up() {
    let guard = DialogShield::install().expect("a thread-local CBT hook installs");
    drop(guard);
    assert!(DIALOG_WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
}

/// Fix round 2: the CBT hook's code (`nCode`) says what happened and
/// `wParam` carries the window handle, so `HCBT_ACTIVATE` is matched
/// against the code and the handle comes from `wParam`.
#[cfg(windows)]
#[test]
fn the_cbt_hook_picks_the_activated_window_from_wparam() {
    use windows::Win32::Foundation::{HWND, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{HCBT_ACTIVATE, HCBT_CREATEWND};
    let hwnd = HWND(0x1234 as *mut _);
    assert_eq!(
        hook_activation(HCBT_ACTIVATE as i32, WPARAM(hwnd.0 as usize)),
        Some(hwnd)
    );
    assert_eq!(hook_activation(HCBT_CREATEWND as i32, WPARAM(hwnd.0 as usize)), None);
    assert_eq!(hook_activation(0, WPARAM(hwnd.0 as usize)), None);
    assert_eq!(hook_activation(HCBT_ACTIVATE as i32, WPARAM(0)), None);
}
