//! `launch_in` and `finish_in` really run: the waiter and `msiexec` are a
//! small recording program (compiled here with the .NET Framework's
//! `csc.exe`, part of Windows), so the test sees the arguments, the
//! environment, and whether the installer could be changed while it ran.

use super::*;
use std::sync::OnceLock;

const FAKE: &str = r#"
using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.Text;
class Fake {
  static int Main(string[] args) {
    string me = System.Reflection.Assembly.GetExecutingAssembly().Location;
    var sb = new StringBuilder();
    foreach (string a in args) sb.Append("arg=").Append(a).Append('\n');
    var names = new List<string>();
    foreach (DictionaryEntry e in Environment.GetEnvironmentVariables()) names.Add(((string)e.Key).ToUpperInvariant());
    names.Sort(StringComparer.Ordinal);
    foreach (string n in names) sb.Append("env=").Append(n).Append('\n');
    for (int i = 0; i + 1 < args.Length; i++) {
      if (args[i] != "/i") continue;
      string msi = args[i + 1];
      string dir = Path.GetDirectoryName(msi);
      sb.Append("write=").Append(Try(() => { using (new FileStream(msi, FileMode.Open, FileAccess.ReadWrite, FileShare.ReadWrite)) {} })).Append('\n');
      sb.Append("read=").Append(Try(() => { using (new FileStream(msi, FileMode.Open, FileAccess.Read, FileShare.ReadWrite)) {} })).Append('\n');
      sb.Append("rename=").Append(Try(() => File.Move(msi, msi + ".moved"))).Append('\n');
      sb.Append("folder=").Append(Try(() => Directory.Move(dir, dir + "-moved"))).Append('\n');
      sb.Append("manifest=").Append(Try(() => File.WriteAllText(Path.Combine(dir, "heffy-update.json"), "{}"))).Append('\n');
    }
    File.WriteAllText(me + ".rec", sb.ToString());
    string code = me + ".code";
    return File.Exists(code) ? int.Parse(File.ReadAllText(code).Trim()) : 0;
  }
  static string Try(Action a) { try { a(); return "yes"; } catch (Exception) { return "no"; } }
}
"#;

/// The recording program, built once per test run.
fn fake() -> &'static Path {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("heffy-fake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fake.cs"), FAKE).unwrap();
        let sys = heffy_windows::win::system_dirs();
        let csc = Path::new(&sys.windows).join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
        let out = Command::new(&csc)
            .current_dir(&dir)
            .args(["/nologo", "/target:exe", "/out:fake.exe", "fake.cs"])
            .output()
            .expect("csc.exe from the .NET Framework");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        dir.join("fake.exe")
    })
}

fn record(exe: &Path, wait: bool) -> Option<Vec<String>> {
    let rec = PathBuf::from(format!("{}.rec", exe.display()));
    let until = Instant::now() + Duration::from_secs(if wait { 30 } else { 0 });
    loop {
        if let Ok(t) = std::fs::read_to_string(&rec) {
            return Some(t.lines().map(String::from).collect());
        }
        if Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn values(rec: &[String], key: &str) -> Vec<String> {
    rec.iter()
        .filter_map(|l| l.strip_prefix(&format!("{key}=")).map(String::from))
        .collect()
}

struct Setup {
    root: PathBuf,
    local: PathBuf,
    staged: Staged,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A private updates folder with a real package (ProductVersion `pkg`), a
/// manifest and a signature.
fn setup(tag: &str, pkg: &str) -> Setup {
    let root = std::env::temp_dir().join(format!("heffy-install-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let local = root.join("Heffy");
    let f = Folder::open(&local, true).unwrap().unwrap();
    let name = "Heffy-windows-x64.msi";
    msi::make_package(&f.path().join(name), pkg).unwrap();
    let data = std::fs::read(f.path().join(name)).unwrap();
    let (sha256, size) = hash_reader(&mut &data[..], u64::MAX).unwrap();
    f.write(MANIFEST, br#"{"version":"0.3.0"}"#).unwrap();
    f.write(SIGNATURE, b"signature").unwrap();
    Setup {
        root,
        local,
        staged: Staged {
            version: "0.3.0".into(),
            name: name.into(),
            sha256,
            size,
            notes_url: String::new(),
        },
    }
}

fn env() -> Vec<(OsString, OsString)> {
    minimal_env(std::env::vars_os(), &heffy_windows::win::system_dirs())
}

fn env_names(e: &[(OsString, OsString)]) -> Vec<String> {
    let mut v: Vec<String> = e.iter().map(|(k, _)| k.to_string_lossy().to_uppercase()).collect();
    v.sort();
    v
}

/// Tests run the recording `msiexec` directly with the waiter's minimal
/// environment instead of `ShellExecuteExW("runas")`: no UAC prompt ever
/// shows in a test. Production always elevates through Windows' prompt.
fn fake_elevated(program: &Path, args: &[OsString], env: &[(OsString, OsString)]) -> Result<i32, u32> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env_clear()
        .envs(env.iter().cloned())
        .current_dir(program.parent().unwrap_or_else(|| Path::new(".")));
    match cmd.status() {
        Ok(st) => Ok(st.code().unwrap_or(-1)),
        Err(_) => Err(1),
    }
}

/// A folder standing in for System32 with the recording `msiexec.exe`.
fn system32(s: &Setup, code: Option<i32>) -> PathBuf {
    let d = s.root.join("system32");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::copy(fake(), d.join("msiexec.exe")).unwrap();
    if let Some(c) = code {
        std::fs::write(d.join("msiexec.exe.code"), c.to_string()).unwrap();
    }
    d
}

fn verified(s: &Setup) -> Outcome {
    Outcome::Verified(Offer {
        version: s.staged.version.clone(),
        name: s.staged.name.clone(),
        sha256: s.staged.sha256.clone(),
        size: s.staged.size,
        notes_url: String::new(),
        releases_url: RELEASES_URL.into(),
        path: Some(updates_dir(&s.local).join(&s.staged.name)),
    })
}

#[test]
fn launch_starts_a_checked_copy_with_the_minimal_environment() {
    let s = setup("launch", "0.3.0");
    let l = Launch {
        local: s.local.clone(),
        me: fake().to_path_buf(),
        system32: PathBuf::from(heffy_windows::win::system_dirs().system32),
        env: env(),
        elevated: false,
    };
    launch_in(&l, &s.staged, true, 4242).unwrap();
    let waiter = updates_dir(&s.local).join(WAITER);
    let rec = record(&waiter, true).expect("the waiter ran");
    assert_eq!(values(&rec, "arg"), waiter_args(&s.staged, true, 4242));
    assert_eq!(values(&rec, "env"), env_names(&l.env));
    assert!(
        !values(&rec, "env")
            .iter()
            .any(|n| n.contains("PROXY") || n.starts_with("HEFFY") || n == "__COMPAT_LAYER")
    );
    assert_eq!(
        std::fs::read(&waiter).unwrap(),
        std::fs::read(fake()).unwrap(),
        "a byte-for-byte copy"
    );
}

#[test]
fn launch_refuses_a_changed_installer_and_never_runs_as_administrator() {
    let s = setup("launch-bad", "0.3.0");
    let me = fake().to_path_buf();
    let l = |elevated| Launch {
        local: s.local.clone(),
        me: me.clone(),
        system32: PathBuf::from(heffy_windows::win::system_dirs().system32),
        env: env(),
        elevated,
    };
    let other = Staged {
        sha256: "c".repeat(64),
        ..s.staged.clone()
    };
    assert!(
        launch_in(&l(false), &other, false, 1)
            .unwrap_err()
            .contains("no longer matches")
    );
    assert!(!updates_dir(&s.local).join(WAITER).exists(), "nothing was started");
    let fresh = s.root.join("never");
    let admin = Launch {
        local: fresh.clone(),
        ..l(true)
    };
    assert_eq!(launch_in(&admin, &s.staged, false, 1).unwrap_err(), ADMIN);
    assert!(!fresh.exists(), "as administrator not even the folder is made");
}

#[test]
fn finish_verifies_while_holding_then_runs_msiexec_and_opens_heffy_again() {
    let s = setup("finish", "0.3.0");
    let sys32 = system32(&s, None);
    let heffy = s.root.join("pf").join("heffy.exe");
    std::fs::create_dir_all(heffy.parent().unwrap()).unwrap();
    std::fs::copy(fake(), &heffy).unwrap();
    let asked = std::cell::RefCell::new(Vec::new());
    let msi_path = updates_dir(&s.local).join(&s.staged.name);
    let verify = |dir: &Path, current: &str| {
        // Called while everything is held: nobody can change the files now.
        let held = std::fs::OpenOptions::new().write(true).open(&msi_path).is_err()
            && std::fs::OpenOptions::new()
                .write(true)
                .open(dir.join(MANIFEST))
                .is_err()
            && std::fs::OpenOptions::new()
                .write(true)
                .open(dir.join(SIGNATURE))
                .is_err();
        asked.borrow_mut().push((dir.to_path_buf(), current.to_string(), held));
        verified(&s)
    };
    let f = Finish {
        local: s.local.clone(),
        system32: sys32.clone(),
        installed: Some(heffy.clone()),
        installed_version: Some("0.2.999".into()),
        elevated: false,
        env: env(),
        reopen_env: env(),
        verify: &verify,
        launch_elevated: &fake_elevated,
    };
    assert_eq!(finish_in(&s.staged, true, &f), Ok(Some(0)));
    assert_eq!(
        asked.borrow().clone(),
        vec![(updates_dir(&s.local), "0.2.999".to_string(), true)],
        "verified once, against the installed version when it is newer than this app"
    );
    let rec = record(&sys32.join("msiexec.exe"), false).expect("msiexec ran");
    assert_eq!(
        values(&rec, "arg"),
        ["/i", &msi_path.to_string_lossy(), "/passive", "/norestart"]
    );
    assert_eq!(values(&rec, "env"), env_names(&f.env));
    // While msiexec ran: it could read the installer, nobody could change,
    // move or replace it, its manifest or its folder.
    assert_eq!(values(&rec, "read"), ["yes"]);
    assert_eq!(values(&rec, "write"), ["no"]);
    assert_eq!(values(&rec, "rename"), ["no"]);
    assert_eq!(values(&rec, "folder"), ["no"]);
    assert_eq!(values(&rec, "manifest"), ["no"]);
    let reopened = record(&heffy, true).expect("Heffy opened again");
    assert!(values(&reopened, "arg").is_empty());
    let log = std::fs::read_to_string(updates_dir(&s.local).join(folder::LOG)).unwrap();
    assert!(
        log.contains("installing Heffy 0.3.0") && log.contains("msiexec ended with 0"),
        "{log}"
    );
}

#[test]
fn a_declined_prompt_is_remembered_for_that_version() {
    let s = setup("declined", "0.3.0");
    let sys32 = system32(&s, Some(MSI_DECLINED));
    let verify = |_: &Path, _: &str| verified(&s);
    let f = Finish {
        local: s.local.clone(),
        system32: sys32,
        installed: None,
        installed_version: None,
        elevated: false,
        env: env(),
        reopen_env: env(),
        verify: &verify,
        launch_elevated: &fake_elevated,
    };
    assert_eq!(finish_in(&s.staged, false, &f), Ok(Some(MSI_DECLINED)));
    let folder = Folder::open(&s.local, false).unwrap().unwrap();
    assert!(declined(&folder, "0.3.0"));
}

/// G7: any install that did not finish (policy blocked it, the package failed,
/// the person closed the prompt) stops Quit from running it again for that
/// version; a finished one (0, or 3010 asking for a restart of Windows) does not
/// leave the mark.
#[test]
fn an_install_that_did_not_finish_is_not_started_again_on_every_quit() {
    for (code, marked) in [
        (1603, true),
        (1625, true),
        (1223, true),
        (-1, true),
        (1602, true),
        (0, false),
        (3010, false),
    ] {
        let s = setup(&format!("failed{code}"), "0.3.0");
        let verify = |_: &Path, _: &str| verified(&s);
        let f = Finish {
            local: s.local.clone(),
            system32: system32(&s, Some(code)),
            installed: None,
            installed_version: None,
            elevated: false,
            env: env(),
            reopen_env: env(),
            verify: &verify,
            launch_elevated: &fake_elevated,
        };
        assert_eq!(finish_in(&s.staged, false, &f), Ok(Some(code)));
        let folder = Folder::open(&s.local, false).unwrap().unwrap();
        assert_eq!(declined(&folder, "0.3.0"), marked, "exit code {code}");
        assert!(!declined(&folder, "0.4.0"), "a newer version is tried again");
    }
}

#[test]
fn nothing_installs_when_the_last_check_fails() {
    let s = setup("refused", "0.3.0");
    let sys32 = system32(&s, None);
    let run = |verify: &dyn Fn(&Path, &str) -> Outcome, staged: &Staged| {
        let f = Finish {
            local: s.local.clone(),
            system32: sys32.clone(),
            installed: None,
            installed_version: None,
            elevated: false,
            env: env(),
            reopen_env: env(),
            verify,
            launch_elevated: &fake_elevated,
        };
        finish_in(staged, false, &f)
    };
    // The brain refuses (a manifest the key did not sign, say).
    let refused = |_: &Path, _: &str| {
        Outcome::Failed("The update is not signed by Heffy's update key, so it was refused.".into())
    };
    assert_eq!(run(&refused, &s.staged), Ok(None));
    // The brain verified some other release than the one handed over.
    let other = |_: &Path, _: &str| match verified(&s) {
        Outcome::Verified(o) => Outcome::Verified(Offer {
            version: "0.4.0".into(),
            ..o
        }),
        o => o,
    };
    assert_eq!(run(&other, &s.staged), Ok(None));
    assert!(record(&sys32.join("msiexec.exe"), false).is_none(), "msiexec never ran");
    let log = std::fs::read_to_string(updates_dir(&s.local).join(folder::LOG)).unwrap();
    assert!(log.contains("not installed: The update is not signed"), "{log}");
    assert!(log.contains("failed its last check"), "{log}");
}

#[test]
fn a_package_whose_own_version_differs_is_refused() {
    let s = setup("pkgver", "0.4.0");
    let sys32 = system32(&s, None);
    let verify = |_: &Path, _: &str| verified(&s);
    let f = Finish {
        local: s.local.clone(),
        system32: sys32.clone(),
        installed: None,
        installed_version: None,
        elevated: false,
        env: env(),
        reopen_env: env(),
        verify: &verify,
        launch_elevated: &fake_elevated,
    };
    assert_eq!(finish_in(&s.staged, false, &f), Ok(None));
    assert!(record(&sys32.join("msiexec.exe"), false).is_none());
    let log = std::fs::read_to_string(updates_dir(&s.local).join(folder::LOG)).unwrap();
    assert!(log.contains("own version is not the signed one"), "{log}");
}

#[test]
fn the_waiter_does_nothing_as_administrator() {
    let s = setup("admin", "0.3.0");
    let sys32 = system32(&s, None);
    let called = std::cell::Cell::new(false);
    let verify = |_: &Path, _: &str| {
        called.set(true);
        verified(&s)
    };
    let f = Finish {
        local: s.local.clone(),
        system32: sys32.clone(),
        installed: None,
        installed_version: None,
        elevated: true,
        env: env(),
        reopen_env: env(),
        verify: &verify,
        launch_elevated: &fake_elevated,
    };
    assert_eq!(finish_in(&s.staged, true, &f), Ok(None));
    assert!(!called.get() && record(&sys32.join("msiexec.exe"), false).is_none());
    assert!(
        !updates_dir(&s.local).join(folder::LOG).exists(),
        "not even the log was touched"
    );
}
