//! The update rules that need no folder or process (`super`).

use super::*;

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn answer(status: &str, version: &str, extra: &str) -> String {
    format!(
        r#"{{"status":"{status}","current":"0.2.0","version":"{version}","tag":"v{version}","platform":"windows-x64","notes_url":"https://github.com/arcticloud/heffy/releases/tag/v{version}","releases_url":"https://github.com/arcticloud/heffy/releases","asset":{{"name":"Heffy-windows-x64.msi","size":1234,"sha256":"{SHA}","publisher":null,"team_id":null}}{extra}}}"#
    )
}

#[test]
fn versions_are_strict_and_only_newer_counts() {
    assert_eq!(version("1.2.3"), Some((1, 2, 3)));
    for bad in [
        "1.2",
        "1.2.3.4",
        "01.2.3",
        "1.2.x",
        "v1.2.3",
        "1.2.3-rc1",
        "",
        " 1.2.3",
        "1234567.0.0",
    ] {
        assert_eq!(version(bad), None, "{bad}");
    }
    assert!(is_newer("0.3.0", "0.2.9") && is_newer("0.2.10", "0.2.9") && is_newer("1.0.0", "0.99.99"));
    assert!(!is_newer("0.2.0", "0.2.0"), "the same version is no update");
    assert!(!is_newer("0.1.9", "0.2.0"), "never a downgrade");
    assert!(!is_newer("0.3.0", "junk") && !is_newer("junk", "0.2.0"));
}

#[test]
fn an_offer_is_read_and_checked_again() {
    let o = parse(&format!("note: x\n{}\n", answer("available", "0.3.0", "")), "0.2.0");
    let Outcome::Available(o) = o else { panic!("{o:?}") };
    assert_eq!(
        (o.version.as_str(), o.name.as_str(), o.size),
        ("0.3.0", "Heffy-windows-x64.msi", 1234)
    );
    // No downgrade, even if the brain said available (the app's own check).
    assert!(
        matches!(parse(&answer("available", "0.2.0", ""), "0.2.0"), Outcome::Failed(m) if m.contains("not be newer"))
    );
    assert!(matches!(
        parse(&answer("available", "0.1.0", ""), "0.2.0"),
        Outcome::Failed(_)
    ));
    // A tag that is not the version, another platform, a bad hash or name: refused.
    let bad = [
        answer("available", "0.3.0", "").replace("\"tag\":\"v0.3.0\"", "\"tag\":\"v0.4.0\""),
        answer("available", "0.3.0", "").replace("windows-x64\",\"notes", "macos-arm64\",\"notes"),
        answer("available", "0.3.0", "").replace(SHA, "XYZ"),
        answer("available", "0.3.0", "").replace("Heffy-windows-x64.msi", "..\\\\evil.msi"),
        answer("available", "0.3.0", "").replace("Heffy-windows-x64.msi", "Heffy.exe"),
        answer("available", "0.3.0", "").replace("\"size\":1234", "\"size\":0"),
        answer("available", "0.3.0", "").replace("\"size\":1234", "\"size\":4294967296"),
        "not json".into(),
        "".into(),
        r#"{"status":"surprise"}"#.into(),
    ];
    for b in bad {
        assert!(matches!(parse(&b, "0.2.0"), Outcome::Failed(_)), "{b}");
    }
    // Links in the answer open only Heffy's GitHub pages.
    let o = parse(
        &answer("available", "0.3.0", "").replace(
            "https://github.com/arcticloud/heffy/releases/tag/v0.3.0",
            "https://evil.example/x",
        ),
        "0.2.0",
    );
    let Outcome::Available(o) = o else { panic!() };
    assert_eq!(o.notes_url, RELEASES_URL);
}

#[cfg(windows)]
#[test]
fn a_download_must_name_its_file() {
    let ok = answer(
        "downloaded",
        "0.3.0",
        r#","path":"C:\\Users\\a\\AppData\\Local\\Heffy\\updates\\Heffy-windows-x64.msi""#,
    );
    assert!(matches!(parse(&ok, "0.2.0"), Outcome::Downloaded(o) if o.path.is_some()));
    let other = answer("downloaded", "0.3.0", r#","path":"C:\\Users\\a\\Downloads\\other.msi""#);
    assert!(matches!(parse(&other, "0.2.0"), Outcome::Failed(_)));
    let relative = answer("downloaded", "0.3.0", r#","path":"Heffy-windows-x64.msi""#);
    assert!(matches!(parse(&relative, "0.2.0"), Outcome::Failed(_)));
}

#[test]
fn the_other_answers() {
    assert_eq!(
        parse(r#"{"status":"up_to_date","message":"Heffy is up to date."}"#, "0.2.0"),
        Outcome::UpToDate("Heffy is up to date.".into())
    );
    assert!(matches!(
        parse(r#"{"status":"no_key","message":"no key"}"#, "0.2.0"),
        Outcome::NoKey(_)
    ));
    assert!(matches!(
        parse(r#"{"status":"no_build","message":"none"}"#, "0.2.0"),
        Outcome::NoBuild(_)
    ));
    assert_eq!(
        parse(
            r#"{"status":"error","error":"GitHub is limiting requests right now."}"#,
            "0.2.0"
        ),
        Outcome::Failed("GitHub is limiting requests right now.".into())
    );
    assert_eq!(progress(r#"{"progress": 50, "total": 200}"#), Some(0.25));
    assert_eq!(progress(r#"{"progress": 5, "total": 0}"#), None);
    assert_eq!(progress("note: x"), None);
}

#[test]
fn the_commands_name_this_platform_and_folder() {
    assert_eq!(
        check_args("0.2.0"),
        [
            "update",
            "check",
            "--json",
            "--current",
            "0.2.0",
            "--platform",
            "windows-x64"
        ]
    );
    let d = download_args("0.2.0", Path::new(r"C:\u\updates"));
    assert_eq!(&d[..2], ["update", "download"]);
    assert!(d.windows(2).any(|w| w[0] == "--to" && w[1] == r"C:\u\updates"));
    assert!(d.contains(&"--progress".to_string()) && d.contains(&"--keep-manifest".to_string()));
    let v = verify_args("0.2.0", Path::new(r"C:\u\updates"));
    assert_eq!(&v[..3], ["update", "verify", "--json"]);
    assert!(v.windows(2).any(|w| w[0] == "--dir" && w[1] == r"C:\u\updates"));
    assert!(v.windows(2).any(|w| w[0] == "--current" && w[1] == "0.2.0"));
}

#[test]
fn the_daily_check_is_opt_in_and_daily() {
    let now = 1_000_000.0;
    assert!(!due(None, 0.0, now), "nothing before the notice was seen");
    assert!(!due(Some(false), 0.0, now), "off is off");
    assert!(due(Some(true), 0.0, now));
    assert!(!due(Some(true), now - 3600.0, now));
    assert!(due(Some(true), now - CHECK_EVERY, now));
    assert!(due(Some(true), now + 3600.0, now), "a clock that went back");
}

#[test]
fn the_waiter_reads_back_exactly_what_it_was_given() {
    let s = Staged {
        version: "0.3.0".into(),
        name: "Heffy-windows-x64.msi".into(),
        sha256: SHA.into(),
        size: 9,
        notes_url: String::new(),
    };
    let a = waiter_args(&s, true, 77);
    assert_eq!(a[0], FINISH_FLAG);
    assert_eq!(parse_waiter_args(&a[1..]), Ok((s.clone(), true, Some(77))));
    assert_eq!(
        parse_waiter_args(&waiter_args(&s, false, 5)[1..]),
        Ok((s.clone(), false, Some(5)))
    );
    for bad in [
        vec![
            "--file",
            r"..\x.msi",
            "--version",
            "0.3.0",
            "--sha256",
            SHA,
            "--size",
            "9",
        ],
        vec![
            "--file",
            r"C:\x.msi",
            "--version",
            "0.3.0",
            "--sha256",
            SHA,
            "--size",
            "9",
        ],
        vec!["--file", "x.msi", "--version", "0.3", "--sha256", SHA, "--size", "9"],
        vec![
            "--file",
            "x.msi",
            "--version",
            "0.3.0",
            "--sha256",
            "abc",
            "--size",
            "9",
        ],
        vec!["--file", "x.msi", "--version", "0.3.0", "--sha256", SHA, "--size", "0"],
        vec![
            "--file",
            "x.msi",
            "--version",
            "0.3.0",
            "--sha256",
            SHA,
            "--size",
            "9",
            "--msi",
            "y",
        ],
        vec!["--file"],
    ] {
        let v: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
        assert!(parse_waiter_args(&v).is_err(), "{bad:?}");
    }
}

#[cfg(windows)]
#[test]
fn msiexec_runs_from_system32_quietly_and_never_restarts_windows() {
    let (p, a) = msiexec_command(
        Path::new(r"C:\Windows\system32"),
        Path::new(r"C:\Users\a b\AppData\Local\Heffy\updates\Heffy-windows-x64.msi"),
    );
    assert_eq!(p, Path::new(r"C:\Windows\system32\msiexec.exe"));
    let a: Vec<String> = a.iter().map(|s| s.to_string_lossy().into_owned()).collect();
    assert_eq!(
        a,
        [
            "/i",
            r"C:\Users\a b\AppData\Local\Heffy\updates\Heffy-windows-x64.msi",
            "/passive",
            "/norestart"
        ]
    );
}

#[cfg(windows)]
#[test]
fn a_start_trusts_nothing_the_folder_says_by_itself() {
    let local = std::env::temp_dir()
        .join(format!("heffy-upd-{}", std::process::id()))
        .join("Heffy");
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    let f = Folder::open(&local, true).unwrap().unwrap();
    // The manifest's version is read only to decide whether to verify at all.
    assert_eq!(kept_version(&f), None);
    f.write(MANIFEST, br#"{"version":"0.3.0","assets":{}}"#).unwrap();
    assert_eq!(kept_version(&f).as_deref(), Some("0.3.0"));
    f.write(MANIFEST, br#"{"version":"0.3"}"#).unwrap();
    assert_eq!(kept_version(&f), None);
    // A declined prompt counts for its own version only.
    assert!(!declined(&f, "0.3.0"));
    f.write(DECLINED_FILE, br#"{"version":"0.3.0"}"#).unwrap();
    assert!(declined(&f, "0.3.0") && !declined(&f, "0.4.0"));
    write_last_check(&f, 42.0);
    assert_eq!(read_last_check(&f), 42.0);
    // Cleaning keeps what is named, the log and the last check.
    std::fs::write(f.path().join(".download-x.part"), b"zz").unwrap();
    std::fs::write(f.path().join(WAITER), b"old").unwrap();
    std::fs::write(f.path().join("Heffy-windows-x64.msi"), b"abcd").unwrap();
    f.clean(&["Heffy-windows-x64.msi", MANIFEST]);
    assert!(f.exists("Heffy-windows-x64.msi") && f.exists(MANIFEST) && f.exists(LAST_CHECK_FILE));
    assert!(!f.exists(".download-x.part") && !f.exists(WAITER) && !f.exists(DECLINED_FILE));
    drop(f);
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
}

#[test]
fn a_flood_on_stdout_is_drained_and_refused() {
    let big = vec![b'x'; (MAX_ANSWER_BYTES + 4096) as usize];
    let mut r = std::io::Cursor::new(big);
    assert_eq!(read_capped(&mut r, MAX_ANSWER_BYTES), Err(UNREADABLE.to_string()));
    assert_eq!(
        r.position(),
        MAX_ANSWER_BYTES + 4096,
        "read to the end, so the writer never blocks"
    );
    let mut ok = std::io::Cursor::new(b"{\"status\":\"up_to_date\"}\n".to_vec());
    assert_eq!(
        read_capped(&mut ok, MAX_ANSWER_BYTES).unwrap(),
        "{\"status\":\"up_to_date\"}\n"
    );
}

#[test]
fn the_waiter_and_msiexec_get_a_minimal_environment() {
    let base: Vec<(OsString, OsString)> = [
        ("HTTPS_PROXY", "http://proxy.example:8080"),
        ("__COMPAT_LAYER", "RunAsAdmin"),
        ("HEFFY_DEV", "1"),
        ("HEFFY_BRAIN_CMD", r"C:\evil.exe"),
        ("OPENAI_API_KEY", "sk-secret"),
        ("PATH", r"C:\Users\a\bin;C:\Windows\system32"),
        ("PATHEXT", ".EXE"),
        ("LOCALAPPDATA", r"C:\Users\a\AppData\Local"),
        ("APPDATA", r"\\server\share"),
        ("TEMP", r"C:\Users\a\AppData\Local\Temp"),
    ]
    .iter()
    .map(|(k, v)| (OsString::from(k), OsString::from(v)))
    .collect();
    let sys = heffy_windows::open::SystemDirs {
        system32: r"C:\Windows\system32".into(),
        windows: r"C:\Windows".into(),
    };
    let env = minimal_env(base, &sys);
    let get = |n: &str| {
        env.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(n))
            .map(|(_, v)| v.to_string_lossy().into_owned())
    };
    let names: Vec<String> = env.iter().map(|(k, _)| k.to_string_lossy().to_uppercase()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        ["LOCALAPPDATA", "PATH", "SYSTEMDRIVE", "SYSTEMROOT", "TEMP", "WINDIR"]
    );
    assert_eq!(get("PATH").as_deref(), Some(r"C:\Windows\system32"));
    assert_eq!(get("SystemRoot").as_deref(), Some(r"C:\Windows"));
}

/// The brain's own answers on the Windows path, as tests/test_update_windows.py
/// recorded them (fake GitHub on 127.0.0.1, every trust rule exercised there).
#[cfg(windows)]
#[test]
fn the_brains_real_answers_parse() {
    let available = include_str!("../../../../tests/fixtures/update-windows/available.json");
    let downloaded = include_str!("../../../../tests/fixtures/update-windows/downloaded.json");
    let refused = include_str!("../../../../tests/fixtures/update-windows/error-signature.json");
    let current = include_str!("../../../../tests/fixtures/update-windows/up_to_date.json");
    let no_key = include_str!("../../../../tests/fixtures/update-windows/no_key.json");
    let verified = include_str!("../../../../tests/fixtures/update-windows/verified.json");
    let Outcome::Available(o) = parse(available, "0.2.0") else {
        panic!("{available}")
    };
    assert_eq!(
        (o.version.as_str(), o.name.as_str(), o.size),
        ("0.3.0", "Heffy-windows-x64.msi", 60000)
    );
    assert_eq!(o.notes_url, "https://github.com/arcticloud/heffy/releases/tag/v0.3.0");
    let Outcome::Downloaded(o) = parse(downloaded, "0.2.0") else {
        panic!("{downloaded}")
    };
    assert_eq!(
        o.path.as_deref(),
        Some(Path::new(
            r"C:\Users\you\AppData\Local\Heffy\updates\Heffy-windows-x64.msi"
        ))
    );
    assert_eq!(
        parse(refused, "0.2.0"),
        Outcome::Failed("The update is not signed by Heffy's update key, so it was refused.".into())
    );
    assert_eq!(
        parse(current, "0.3.0"),
        Outcome::UpToDate("Heffy is up to date.".into())
    );
    assert!(matches!(parse(no_key, "0.2.0"), Outcome::NoKey(m) if m.contains("releases page")));
    let Outcome::Verified(o) = parse(verified, "0.2.0") else {
        panic!("{verified}")
    };
    assert_eq!((o.version.as_str(), o.size), ("0.3.0", 60000));
    assert!(o.path.is_some());
    assert!(
        matches!(parse(verified, "0.3.0"), Outcome::Failed(_)),
        "installed already"
    );
    // The same release, once this app is that version: refused, never reinstalled.
    assert!(matches!(parse(available, "0.3.0"), Outcome::Failed(_)));
    assert!(matches!(parse(downloaded, "0.4.0"), Outcome::Failed(_)));
}

/// No proxy, key, owner token or test feed from the app's environment
/// reaches the brain's update command (it gets the helper environment).
#[test]
fn the_update_command_gets_no_proxy_key_or_test_feed() {
    let base: Vec<(OsString, OsString)> = [
        ("HTTPS_PROXY", "http://proxy.example:8080"),
        ("http_proxy", "http://proxy.example:8080"),
        ("ALL_PROXY", "socks5://proxy.example:1080"),
        ("NO_PROXY", "*"),
        ("HEFFY_UPDATE_TEST_FEED", "http://127.0.0.1:1"),
        ("HEFFY_UPDATE_TEST_KEYS", r"C:\keys.json"),
        ("OPENAI_API_KEY", "sk-secret"),
        ("HEFFY_OWNER_TOKEN", "t"),
        ("SSLKEYLOGFILE", r"C:\keys.log"),
        ("LOCALAPPDATA", r"C:\Users\a\AppData\Local"),
    ]
    .iter()
    .map(|(k, v)| (OsString::from(k), OsString::from(v)))
    .collect();
    let env = crate::brainhost::helper_env(base, &heffy_windows::win::system_dirs());
    let names: Vec<String> = env.iter().map(|(k, _)| k.to_string_lossy().to_uppercase()).collect();
    for gone in [
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "HEFFY_UPDATE_TEST_FEED",
        "HEFFY_UPDATE_TEST_KEYS",
        "OPENAI_API_KEY",
        "HEFFY_OWNER_TOKEN",
        "SSLKEYLOGFILE",
    ] {
        assert!(!names.iter().any(|n| n == gone), "{gone} reached the update command");
    }
    assert!(names.iter().any(|n| n == "LOCALAPPDATA"));
}

#[cfg(windows)]
#[test]
fn sha256_streams_like_the_known_answers() {
    let (h, n) = hash_reader(&mut &b"abc"[..], 3).unwrap();
    assert_eq!(
        (h.as_str(), n),
        ("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", 3)
    );
    let (h, _) = hash_reader(&mut &b""[..], 0).unwrap();
    assert_eq!(h, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert!(hash_reader(&mut &b"abcd"[..], 3).is_err(), "past the size cap");
}

/// The installer, its manifest and signature are held so nobody can change
/// them, and only while the held installer still matches.
#[cfg(windows)]
#[test]
fn the_install_check_holds_the_files_and_rehashes_the_installer() {
    let local = std::env::temp_dir()
        .join(format!("heffy-upd-held-{}", std::process::id()))
        .join("Heffy");
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    let f = Folder::open(&local, true).unwrap().unwrap();
    let data = b"an installer";
    let (sha, _) = hash_reader(&mut &data[..], 100).unwrap();
    let s = Staged {
        version: "0.3.0".into(),
        name: "Heffy-windows-x64.msi".into(),
        sha256: sha,
        size: data.len() as u64,
        notes_url: String::new(),
    };
    std::fs::write(f.path().join(&s.name), data).unwrap();
    assert!(hold_update(&f, &s).unwrap_err().contains("manifest is missing"));
    f.write(MANIFEST, b"{}").unwrap();
    f.write(SIGNATURE, b"sig").unwrap();
    let held = hold_update(&f, &s).expect("a matching file in a private folder");
    for name in [s.name.as_str(), MANIFEST, SIGNATURE] {
        let p = f.path().join(name);
        assert!(std::fs::OpenOptions::new().write(true).open(&p).is_err(), "{name}");
        assert!(std::fs::rename(&p, f.path().join("other")).is_err(), "{name}");
        assert!(std::fs::remove_file(&p).is_err(), "{name}");
        assert!(
            std::fs::File::open(&p).is_ok(),
            "others still read {name} (msiexec and the brain do)"
        );
    }
    drop(held);
    // A changed file (same size) is refused.
    std::fs::write(f.path().join(&s.name), b"AN INSTALLER").unwrap();
    assert!(hold_update(&f, &s).unwrap_err().contains("no longer matches"));
    // A bigger one too, before it is read to the end.
    std::fs::write(f.path().join(&s.name), b"an installer, and more").unwrap();
    assert!(hold_update(&f, &s).is_err());
    // A file others can write: refused before anything is read.
    std::fs::write(f.path().join(&s.name), data).unwrap();
    let st = std::process::Command::new("icacls")
        .arg(f.path().join(&s.name))
        .args(["/grant", "*S-1-1-0:M"])
        .output()
        .unwrap();
    assert!(st.status.success());
    assert!(hold_update(&f, &s).unwrap_err().contains("other accounts"));
    drop(f);
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
}

/// R1-5: before the brain re-checks a kept download, its manifest, its
/// signature and every installer in the folder are held, and a link in the
/// place of any of them (to a file, or to a network share Windows would sign
/// in to) is refused without the brain being asked at all.
#[cfg(windows)]
#[test]
fn a_kept_download_is_held_and_a_link_among_its_files_is_refused() {
    let root = std::env::temp_dir().join(format!("heffy-upd-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let local = root.join("Heffy");
    std::fs::create_dir_all(&root).unwrap();
    let f = Folder::open(&local, true).unwrap().unwrap();
    for (name, data) in [
        (MANIFEST, &b"{}"[..]),
        (SIGNATURE, b"sig"),
        ("Heffy-windows-x64.msi", b"msi"),
        ("update.log", b""),
    ] {
        std::fs::write(f.path().join(name), data).unwrap();
    }
    {
        let held = hold_kept(&f).expect("three plain files");
        assert_eq!(
            held.len(),
            3,
            "the manifest, the signature and the installer; not the log"
        );
        for name in [MANIFEST, SIGNATURE, "Heffy-windows-x64.msi"] {
            let p = f.path().join(name);
            assert!(
                std::fs::OpenOptions::new().write(true).open(&p).is_err(),
                "{name} cannot be written"
            );
            assert!(std::fs::remove_file(&p).is_err(), "{name} cannot be replaced");
        }
    }
    for name in [MANIFEST, SIGNATURE, "Heffy-windows-x64.msi"] {
        for target in [root.join("elsewhere.bin"), PathBuf::from(r"\\192.0.2.1\heffy\x")] {
            std::fs::write(root.join("elsewhere.bin"), b"x").unwrap();
            let p = f.path().join(name);
            let kept = std::fs::read(&p).unwrap();
            std::fs::remove_file(&p).unwrap();
            if std::os::windows::fs::symlink_file(&target, &p).is_err() {
                std::fs::write(&p, kept).unwrap();
                continue; // no right to make links here
            }
            assert!(hold_kept(&f).is_err(), "{name} -> {}", target.display());
            std::fs::remove_file(&p).unwrap();
            std::fs::write(&p, kept).unwrap();
        }
    }
    drop(f);
    let _ = std::fs::remove_dir_all(&root);
}

/// G4: names compare as Windows compares them: a manifest or signature in
/// capitals is still held and checked.
#[cfg(windows)]
#[test]
fn a_kept_download_in_capitals_is_held_too() {
    let root = std::env::temp_dir().join(format!("heffy-upd-caps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let local = root.join("Heffy");
    std::fs::create_dir_all(&root).unwrap();
    let f = Folder::open(&local, true).unwrap().unwrap();
    for name in ["HEFFY-UPDATE.JSON", "HEFFY-UPDATE.JSON.SIG", "HEFFY-WINDOWS-X64.MSI"] {
        std::fs::write(f.path().join(name), b"x").unwrap();
    }
    assert_eq!(hold_kept(&f).unwrap().len(), 3);
    drop(f);
    let _ = std::fs::remove_dir_all(&root);
}

/// G3 and G4: on an installed copy the worker's check, download and verify run
/// the install's own brain and nothing found on PATH, and the verify holds the
/// kept files first.
#[test]
fn the_update_worker_runs_only_the_installed_brain_and_holds_what_it_verifies() {
    let src = include_str!("mod.rs");
    let worker = &src[src.find("impl UpdateWorker {").unwrap()..];
    let worker = &worker[..worker.find("impl UpdatePort for UpdateWorker").unwrap()];
    assert!(
        !worker.contains("run(&me"),
        "a request runs through run_for, which never searches PATH on an install"
    );
    // The three request sites (check, download, verify) all run the installed
    // brain. Whitespace is removed, so a rewrap cannot weaken the test.
    let flat = worker.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    assert_eq!(
        flat.matches("run_for(installed,&me").count(),
        3,
        "check, download and verify each run the installed brain"
    );
    let verify = &worker[worker.find("UpdateReq::Verify").unwrap()..];
    assert!(
        verify.contains("hold_kept(&f)"),
        "the kept files are held while the brain verifies them"
    );
    assert!(verify.find("hold_kept(&f)").unwrap() < verify.find("run_for(").unwrap());
}

#[test]
fn an_install_without_its_brain_has_no_launcher_and_never_searches_path() {
    let root = std::env::temp_dir().join(format!("heffy-upd-brain-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::write(root.join("bin").join("heffy.exe"), b"").unwrap();
    let exe = root.join("bin").join("heffy.exe");
    let all = |_: &Path| true;
    assert_eq!(launcher_for(true, &exe, &all).unwrap_err(), NO_BRAIN);
    let _ = std::fs::remove_dir_all(&root);
}

/// G6: an environment name that starts with a letter outside ASCII (Cyrillic,
/// accented) must not stop the installer from running.
#[cfg(windows)]
#[test]
fn an_environment_entry_may_start_with_any_letter() {
    let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    let split = |t: &str| win_env::split_entry(&w(t));
    let pair = |a: &str, b: &str| Some((std::ffi::OsString::from(a), std::ffi::OsString::from(b)));
    assert_eq!(split("PATH=C:\\a;C:\\b"), pair("PATH", "C:\\a;C:\\b"));
    assert_eq!(split("=C:=C:\\Users"), pair("=C:", "C:\\Users"));
    assert_eq!(split("Ёж=1"), pair("Ёж", "1"));
    assert_eq!(split("É=a=b"), pair("É", "a=b"));
    assert_eq!(split("ПУТЬ=C:\\папка"), pair("ПУТЬ", "C:\\папка"));
    assert_eq!(split("NOEQUALS"), None);
}

/// G6: the user's own environment is read only when Heffy is to open again.
#[test]
fn the_user_environment_is_read_only_for_a_restart() {
    let src = include_str!("mod.rs");
    let flat = src.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("reopen_env: if relaunch { win_env::user_env()"));
    assert!(!flat.contains("reopen_env: win_env::user_env()"));
}

// ------------------------------------------------------- update retry/backoff

/// A transient failure retries and recovers when the next attempt succeeds.
#[test]
fn a_transient_failure_retries_and_recovers() {
    let mut calls = 0;
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    let ok = retry::retry(
        |_| {
            calls += 1;
            if calls == 1 {
                Err(retry::Failure {
                    class: retry::ErrorClass::Offline,
                    retry_after: None,
                    message: "offline".into(),
                })
            } else {
                Ok(())
            }
        },
        &mut |d| sleeps.push(d),
    );
    assert!(ok.is_ok());
    assert_eq!(calls, 2, "the second attempt succeeded");
    assert_eq!(
        sleeps,
        vec![std::time::Duration::from_secs(2)],
        "the first backoff is 2 s"
    );
}

/// A rate limit respects the server's `Retry-After` when it is longer than the
/// ordinary backoff.
#[test]
fn a_rate_limit_respects_retry_after() {
    let mut calls = 0;
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    let ok = retry::retry(
        |_| {
            calls += 1;
            if calls == 1 {
                Err(retry::Failure {
                    class: retry::ErrorClass::RateLimited,
                    retry_after: Some(5.0),
                    message: "limited".into(),
                })
            } else {
                Ok(())
            }
        },
        &mut |d| sleeps.push(d),
    );
    assert!(ok.is_ok());
    assert_eq!(
        sleeps,
        vec![std::time::Duration::from_secs(5)],
        "Retry-After wins over the 2 s backoff"
    );
}

/// A server's `Retry-After` deadline is honoured in full: the next attempt
/// waits exactly as long as the server said, however long that is.
#[test]
fn a_long_retry_after_is_deferred_until_the_deadline() {
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    let err = retry::retry(
        |_| {
            Err::<(), _>(retry::Failure {
                class: retry::ErrorClass::RateLimited,
                retry_after: Some(3600.0),
                message: "limited".into(),
            })
        },
        &mut |d| sleeps.push(d),
    );
    assert!(err.is_err());
    assert_eq!(sleeps.len(), 2, "three attempts mean two waits");
    assert!(
        sleeps.iter().all(|d| *d == std::time::Duration::from_secs(3600)),
        "deferred until the server's deadline: {sleeps:?}"
    );
}

/// A hash mismatch is a content failure: it is never retried in a loop.
#[test]
fn a_hash_mismatch_does_not_retry() {
    let mut calls = 0;
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    let err = retry::retry(
        |_| {
            calls += 1;
            Err::<(), _>(retry::Failure {
                class: retry::ErrorClass::HashMismatch,
                retry_after: None,
                message: "bad hash".into(),
            })
        },
        &mut |d| sleeps.push(d),
    );
    assert!(err.is_err());
    assert_eq!(calls, 1, "a content failure is never retried");
    assert!(sleeps.is_empty());
}

/// The brain's error words land in the right classes, and only the transient
/// ones are retried.
#[test]
fn error_messages_are_classified() {
    let c = retry::classify;
    assert_eq!(
        c("Could not reach GitHub. Check your connection and try again."),
        retry::ErrorClass::Offline
    );
    assert_eq!(
        c("GitHub is limiting requests right now. Try again in an hour."),
        retry::ErrorClass::RateLimited
    );
    assert_eq!(
        c("GitHub did not answer within 10 seconds. Check your connection and try again."),
        retry::ErrorClass::Timeout
    );
    assert_eq!(
        c("GitHub answered 500. Try again later."),
        retry::ErrorClass::HttpServer
    );
    assert_eq!(
        c("The update is not signed by Heffy's update key, so it was refused."),
        retry::ErrorClass::BadSignature
    );
    assert_eq!(
        c("The download does not match the signed manifest (SHA-256), so it was refused and deleted."),
        retry::ErrorClass::HashMismatch
    );
    assert_eq!(
        c("The download was larger than the signed manifest says, so it was refused and deleted."),
        retry::ErrorClass::SizeMismatch
    );
    assert_eq!(
        c("The update's manifest is not valid, so the update was refused."),
        retry::ErrorClass::BadManifest
    );
    for t in [
        retry::ErrorClass::Offline,
        retry::ErrorClass::RateLimited,
        retry::ErrorClass::Timeout,
        retry::ErrorClass::HttpServer,
    ] {
        assert!(t.transient(), "{t:?}");
    }
    for t in [
        retry::ErrorClass::BadManifest,
        retry::ErrorClass::HashMismatch,
        retry::ErrorClass::SizeMismatch,
        retry::ErrorClass::BadSignature,
        retry::ErrorClass::UacDeclined,
        retry::ErrorClass::MsiCancelled,
        retry::ErrorClass::MsiFailed,
        retry::ErrorClass::Other,
    ] {
        assert!(!t.transient(), "{t:?}");
    }
}

/// The `Retry-After` the brain reported is read back from its JSON answer.
#[test]
fn retry_after_is_read_from_the_answer() {
    assert_eq!(
        retry::retry_after_of(r#"{"status":"error","error":"limited","retry_after":42}"#),
        Some(42.0)
    );
    assert_eq!(retry::retry_after_of(r#"{"status":"error","error":"limited"}"#), None);
    assert_eq!(retry::retry_after_of("not json"), None);
}

/// `record_update_result` writes the documented shape and replaces the old one.
#[test]
fn the_update_result_file_is_written() {
    let dir = std::env::temp_dir().join(format!("heffy-result-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = retry::record_update_result(
        &dir,
        &retry::Attempt {
            stage: "check",
            attempt: 2,
            error_class: "rate_limited",
            ok: false,
            message: "GitHub is limiting requests right now.".into(),
            current: "0.2.6".into(),
            version: "".into(),
            started: 1230.0,
            at: 1234.5,
        },
    );
    let text = std::fs::read_to_string(dir.join(retry::RESULT_FILE)).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["schema"], 1);
    assert_eq!(v["stage"], "check");
    assert_eq!(v["attempt"], 2);
    assert_eq!(v["error_class"], "rate_limited");
    assert_eq!(v["ok"], false);
    assert_eq!(v["current"], "0.2.6");
    assert_eq!(v["started"], 1230.0);
    assert_eq!(v["at"], 1234.5);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The result file is written past links, not through them: a junction in
/// `update-result.json`'s place is replaced by the new file (the target
/// keeps its bytes), and a junctioned folder on the way is refused.
#[cfg(windows)]
#[test]
fn the_result_file_is_written_past_a_link_never_through_it() {
    fn junction(from: &Path, to: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(from)
            .arg(to)
            .output()
            .is_ok_and(|o| o.status.success())
    }
    let root = std::env::temp_dir().join(format!("heffy-result-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let a = retry::Attempt {
        stage: "check",
        attempt: 1,
        error_class: "offline",
        ok: false,
        message: "Could not reach GitHub.".into(),
        current: "0.2.6".into(),
        version: "".into(),
        started: 1.0,
        at: 2.0,
    };
    // A junction where the result file would go is replaced, never followed.
    let dir = root.join("plain");
    std::fs::create_dir_all(&dir).unwrap();
    let secret = root.join("secret");
    std::fs::create_dir_all(&secret).unwrap();
    std::fs::write(secret.join("keep.txt"), b"do not touch").unwrap();
    assert!(junction(&dir.join(retry::RESULT_FILE), &secret));
    assert!(
        retry::record_update_result(&dir, &a).is_ok(),
        "the write replaces the junction"
    );
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(retry::RESULT_FILE)).unwrap()).unwrap();
    assert_eq!(v["stage"], "check");
    assert_eq!(
        std::fs::read_to_string(secret.join("keep.txt")).unwrap(),
        "do not touch"
    );
    assert!(
        std::fs::symlink_metadata(dir.join(retry::RESULT_FILE))
            .unwrap()
            .file_type()
            .is_file()
    );

    // A junctioned folder on the way is refused: nothing is written at all.
    let linked = root.join("linked");
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    assert!(junction(&linked, &root.join("elsewhere")));
    assert!(
        retry::record_update_result(&linked, &a).is_err(),
        "a link on the way is refused"
    );
    assert!(!linked.join(retry::RESULT_FILE).exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// A junction anywhere on the folder chain is still refused by the result
/// writer, so nothing is written through the link into its target.
#[cfg(windows)]
#[test]
fn a_junction_on_the_folder_chain_still_writes_nothing() {
    fn junction(from: &Path, to: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(from)
            .arg(to)
            .output()
            .is_ok_and(|o| o.status.success())
    }
    let root = std::env::temp_dir().join(format!("heffy-result-chain-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let a = retry::Attempt {
        stage: "download",
        attempt: 1,
        error_class: "offline",
        ok: false,
        message: "Could not reach GitHub.".into(),
        current: "0.2.6".into(),
        version: "0.9.0".into(),
        started: 1.0,
        at: 2.0,
    };
    // A junction in a parent folder of local_dir is refused.
    let real = root.join("real");
    std::fs::create_dir_all(real.join("Heffy")).unwrap();
    let linked = root.join("linked");
    assert!(junction(&linked, &real));
    let local = linked.join("Heffy");
    assert!(
        retry::record_update_result(&local, &a).is_err(),
        "a junction in the chain is refused"
    );
    assert!(
        !real.join("Heffy").join(retry::RESULT_FILE).exists(),
        "nothing is written through the junction"
    );
    assert!(!local.join(retry::RESULT_FILE).exists());

    // A junction in the updates folder's own place is refused too.
    let plain = root.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let target = root.join("target");
    std::fs::create_dir_all(&target).unwrap();
    assert!(junction(&plain.join("updates"), &target));
    assert!(
        retry::record_update_result(&plain, &a).is_err(),
        "a junction at updates is refused"
    );
    assert!(!target.join(retry::RESULT_FILE).exists());
    assert!(!plain.join(retry::RESULT_FILE).exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// The result writer fallback: when the updates folder cannot be opened (the
/// held result is an error or missing), the result file is still created and
/// can be read back from `local_dir`.
#[test]
fn the_result_writer_falls_back_beside_an_unopenable_updates_folder() {
    let dir = std::env::temp_dir().join(format!("heffy-result-beside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let text = br#"{"schema":1,"stage":"download","attempt":1,"ok":false,"error_class":"offline","message":"Could not reach GitHub.","from":"0.2.5","to":"0.9.0","started":10.0,"at":12.0}"#;
    retry::write_result_file_beside::<Folder>(&dir, text, Err("the updates folder was refused".into())).unwrap();
    assert!(dir.join(retry::RESULT_FILE).is_file(), "the file is beside the folder");
    let rec = retry::read_update_result(&dir).expect("the fallback result reads back");
    assert_eq!(
        (rec.stage.as_str(), rec.ok, rec.error_class.as_str()),
        ("download", false, "offline")
    );
    assert_eq!(rec.message, "Could not reach GitHub.");
    // A missing folder (Ok(None)) uses the same fallback.
    let other = dir.join("missing");
    retry::write_result_file_beside::<Folder>(&other, text, Ok(None)).unwrap();
    assert!(retry::read_update_result(&other).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------- the worker's real retry path

/// The production path: a brain answer with a transient class is retried,
/// and the next answer stands. Every attempt is reported with its number,
/// the class, the versions and the times.
#[test]
fn run_update_retries_the_brain_on_a_transient_answer() {
    let answers = [
        r#"{"status":"error","error":"GitHub answered 503. Try again later.","error_class":"http_server"}"#
            .to_string(),
        r#"{"status":"available","current":"0.2.6","version":"0.3.0","tag":"v0.3.0","platform":"windows-x64","releases_url":"https://github.com/arcticloud/heffy/releases/tag/v0.3.0","asset":{"name":"Heffy-windows-x64.msi","size":4,"sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}"#
            .to_string(),
    ];
    let mut it = answers.into_iter();
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    let mut reports: Vec<retry::AttemptRecord> = Vec::new();
    let o = run_update(
        "0.2.6",
        || Ok(it.next().unwrap()),
        &mut |d| sleeps.push(d),
        &mut |rec| reports.push(rec),
    );
    assert!(matches!(o, Outcome::Available(_)), "the second answer stands");
    assert_eq!(sleeps, vec![std::time::Duration::from_secs(2)], "the first backoff");
    assert_eq!(reports.len(), 2, "every attempt is reported");
    assert_eq!((reports[0].attempt, reports[0].ok), (1, false));
    assert_eq!(
        reports[0].class,
        retry::ErrorClass::HttpServer,
        "the class comes from the brain"
    );
    assert_eq!((reports[1].attempt, reports[1].ok), (2, true));
    assert_eq!(reports[1].version, "0.3.0", "the successful attempt names the version");
    assert!(reports.iter().all(|r| r.at > 0.0), "every attempt carries its time");
}

/// An HTTP 400 arrives with the class `bad_manifest`: it is refused at once,
/// although its words ("GitHub answered 400") would read as a server error.
#[test]
fn run_update_never_retries_a_400_the_class_names_it_terminal() {
    let answers = [
        r#"{"status":"error","error":"GitHub answered 400. Try again later.","error_class":"bad_manifest"}"#
            .to_string(),
        r#"{"status":"up_to_date","message":"Heffy is up to date."}"#.to_string(),
    ];
    let mut it = answers.into_iter();
    let mut calls = 0;
    let o = run_update(
        "0.2.6",
        || {
            calls += 1;
            Ok(it.next().unwrap())
        },
        &mut |_| panic!("a bad manifest is never waited for"),
        &mut |_| {},
    );
    assert!(
        matches!(&o, Outcome::Failed(m) if m.contains("GitHub answered 400")),
        "the refusal is the answer"
    );
    assert_eq!(calls, 1, "a bad manifest is never retried");
}

/// A server's `Retry-After` reaches the wait through the production path:
/// the answer's `retry_after` seconds are deferred before the retry.
#[test]
fn run_update_defers_the_brain_retry_after() {
    let answers = [
        r#"{"status":"error","error":"GitHub is limiting requests right now. Try again in an hour.","error_class":"rate_limited","retry_after":45}"#
            .to_string(),
        r#"{"status":"up_to_date","message":"Heffy is up to date."}"#
            .to_string(),
    ];
    let mut it = answers.into_iter();
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    run_update("0.2.6", || Ok(it.next().unwrap()), &mut |d| sleeps.push(d), &mut |_| {});
    assert_eq!(sleeps, vec![std::time::Duration::from_secs(45)]);
}

/// The one next action follows the failure's class and whether this copy can
/// install at all.
#[test]
fn the_next_action_follows_the_error() {
    let a = |m: Option<&str>, can: bool| retry::action_for(m.map(retry::classify), can, m.unwrap_or(""));
    assert_eq!(a(Some("Could not reach GitHub."), true).as_str(), "retry");
    assert_eq!(
        a(Some("The update is not signed by Heffy's update key."), true).as_str(),
        "open_releases"
    );
    assert_eq!(
        a(Some("The download does not match the signed manifest (SHA-256)."), true).as_str(),
        "retry"
    );
    assert_eq!(
        a(Some("GitHub is limiting requests right now."), false).as_str(),
        "open_releases"
    );
    assert_eq!(a(None, true).as_str(), "check_again");
    assert_eq!(retry::Stage::Check.as_str(), "check");
    assert_eq!(retry::Stage::Install.as_str(), "install");
}

/// Finding 5 (round 3): an invalid test override for the waiter's reopen
/// target is refused — the waiter starts nothing and never falls back to
/// the real installed Heffy.
#[cfg(windows)]
#[test]
fn an_invalid_test_reopen_target_refuses_and_never_names_the_installed_exe() {
    // The one valid override: a local drive path that is a real file.
    let me = std::env::current_exe().unwrap();
    assert_eq!(test_reopen_target(me.as_os_str()), Some(me.clone()));
    // UNC, a directory and a missing path are all invalid — and none of
    // them may name the installed Heffy instead.
    assert_eq!(
        test_reopen_target(std::ffi::OsStr::new(r"\\server\share\heffy.exe")),
        None
    );
    assert_eq!(test_reopen_target(std::ffi::OsStr::new(r"C:\Windows")), None);
    assert_eq!(
        test_reopen_target(std::ffi::OsStr::new(r"C:\heffy-tests\missing\heffy.exe")),
        None
    );
}

// ------------------------------------------------- fix round 2: deadlines, sticky

/// The brain's fractional `Retry-After` is read and waited exactly, never
/// truncated or rounded down to an earlier deadline.
#[test]
fn retry_after_keeps_a_fractional_deadline() {
    assert_eq!(
        retry::retry_after_of(r#"{"status":"error","retry_after":9.5}"#),
        Some(9.5)
    );
    assert_eq!(retry::retry_after_of(r#"{"status":"error","retry_after":-1}"#), None);
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    let err = retry::retry(
        |_| {
            Err::<(), _>(retry::Failure {
                class: retry::ErrorClass::RateLimited,
                retry_after: Some(9.5),
                message: "limited".into(),
            })
        },
        &mut |d| sleeps.push(d),
    );
    assert!(err.is_err());
    assert_eq!(
        sleeps,
        vec![
            std::time::Duration::from_millis(9500),
            std::time::Duration::from_millis(9500)
        ],
        "the fractional deadline is kept"
    );
}

/// The production retry path waits the brain's exact fractional deadline.
#[test]
fn run_update_defers_to_the_exact_fractional_retry_after() {
    let answers = [
        r#"{"status":"error","error":"GitHub is limiting requests right now. Try again in an hour.","error_class":"rate_limited","retry_after":12.5}"#
            .to_string(),
        r#"{"status":"up_to_date","message":"Heffy is up to date."}"#
            .to_string(),
    ];
    let mut it = answers.into_iter();
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    run_update("0.2.6", || Ok(it.next().unwrap()), &mut |d| sleeps.push(d), &mut |_| {});
    assert_eq!(sleeps, vec![std::time::Duration::from_millis(12500)]);
}

/// End to end from the brain's answer for a source that answered 400 and a
/// mirror that answered 503: the class stays `bad_manifest` and the worker
/// never retries the source that answered 400.
#[test]
fn run_update_never_retries_a_source_400_over_a_mirror_503() {
    let answers = [
        r#"{"current":"0.2.6","error":"GitHub answered 400. Try again later.","error_class":"bad_manifest","releases_url":"https://github.com/arcticloud/heffy/releases","status":"error"}"#
            .to_string(),
        r#"{"status":"up_to_date","message":"Heffy is up to date."}"#.to_string(),
    ];
    let mut it = answers.into_iter();
    let mut calls = 0;
    let mut sleeps: Vec<std::time::Duration> = Vec::new();
    let o = run_update(
        "0.2.6",
        || {
            calls += 1;
            Ok(it.next().unwrap())
        },
        &mut |d| sleeps.push(d),
        &mut |_| {},
    );
    assert!(
        matches!(&o, Outcome::Failed(m) if m.contains("GitHub answered 400")),
        "the source's 400 is the answer"
    );
    assert_eq!(calls, 1, "the worker never retries a source that answered 400");
    assert!(sleeps.is_empty());
}

/// A startup verification written after an install outcome keeps both in the
/// result file: the verification is what happened last, the install outcome
/// is kept under `previous` and never overwritten by a later verification.
#[test]
fn startup_verification_keeps_the_recorded_install_outcome() {
    let dir = std::env::temp_dir().join(format!("heffy-result-previous-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let install = retry::Attempt {
        stage: "install",
        attempt: 1,
        error_class: "msi_failed",
        ok: false,
        message: "msiexec failed with exit code 1603.".into(),
        current: "0.2.6".into(),
        version: "0.9.0".into(),
        started: 10.0,
        at: 12.0,
    };
    assert!(retry::record_update_result(&dir, &install).is_ok());
    let verify = retry::Attempt {
        stage: "verify",
        attempt: 1,
        error_class: "",
        ok: true,
        message: "Heffy 0.9.0 is verified again.".into(),
        current: "0.2.6".into(),
        version: "0.9.0".into(),
        started: 20.0,
        at: 21.0,
    };
    assert!(retry::record_update_result(&dir, &verify).is_ok());
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(retry::RESULT_FILE)).unwrap()).unwrap();
    assert_eq!((v["stage"].as_str(), v["ok"].as_bool()), (Some("verify"), Some(true)));
    assert_eq!(v["previous"]["stage"], "install");
    assert_eq!(v["previous"]["ok"], false);
    assert_eq!(v["previous"]["error_class"], "msi_failed");
    assert_eq!(v["previous"]["message"], "msiexec failed with exit code 1603.");
    assert_eq!(v["previous"]["version"], "0.9.0");
    assert_eq!(v["previous"]["at"], 12.0);
    // A later verification failure keeps the install outcome beside it too.
    let verify_fail = retry::Attempt {
        stage: "verify",
        attempt: 2,
        error_class: "hash_mismatch",
        ok: false,
        message: "The installer does not match the signed manifest, so it was not installed.".into(),
        current: "0.2.6".into(),
        version: "0.9.0".into(),
        started: 20.0,
        at: 30.0,
    };
    assert!(retry::record_update_result(&dir, &verify_fail).is_ok());
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(retry::RESULT_FILE)).unwrap()).unwrap();
    assert_eq!(v["stage"], "verify");
    assert_eq!(v["ok"], false);
    assert_eq!(v["error_class"], "hash_mismatch");
    assert_eq!(v["previous"]["stage"], "install");
    assert_eq!(v["previous"]["ok"], false);
    assert_eq!(v["previous"]["at"], 12.0);
    // A new stage replaces both.
    let check = retry::Attempt {
        stage: "check",
        attempt: 1,
        error_class: "offline",
        ok: false,
        message: "Could not reach GitHub.".into(),
        current: "0.2.6".into(),
        version: "".into(),
        started: 40.0,
        at: 41.0,
    };
    assert!(retry::record_update_result(&dir, &check).is_ok());
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(retry::RESULT_FILE)).unwrap()).unwrap();
    assert_eq!(v["stage"], "check");
    assert!(v.get("previous").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A failed startup verification is the last outcome even when an install
/// outcome is kept under `previous`; a successful verification still shows
/// the install outcome it checked.
#[test]
fn a_failed_verification_stands_over_a_previous_install_outcome() {
    let dir = std::env::temp_dir().join(format!("heffy-result-verify-effective-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let install = retry::Attempt {
        stage: "install",
        attempt: 1,
        error_class: "",
        ok: true,
        message: "Updated Heffy.".into(),
        current: "0.2.6".into(),
        version: "0.9.0".into(),
        started: 10.0,
        at: 12.0,
    };
    assert!(retry::record_update_result(&dir, &install).is_ok());
    let verify_ok = retry::Attempt {
        stage: "verify",
        attempt: 1,
        error_class: "",
        ok: true,
        message: "Heffy 0.9.0 is verified again.".into(),
        current: "0.2.6".into(),
        version: "0.9.0".into(),
        started: 20.0,
        at: 21.0,
    };
    assert!(retry::record_update_result(&dir, &verify_ok).is_ok());
    let rec = retry::read_update_result(&dir).unwrap();
    assert_eq!((rec.effective().stage.as_str(), rec.effective().ok), ("install", true));

    let verify_fail = retry::Attempt {
        stage: "verify",
        attempt: 2,
        error_class: "hash_mismatch",
        ok: false,
        message: "The installer does not match the signed manifest, so it was not installed.".into(),
        current: "0.2.6".into(),
        version: "0.9.0".into(),
        started: 20.0,
        at: 30.0,
    };
    assert!(retry::record_update_result(&dir, &verify_fail).is_ok());
    let rec = retry::read_update_result(&dir).unwrap();
    assert_eq!(rec.effective().stage, "verify");
    assert!(!rec.effective().ok);
    assert_eq!(rec.effective().reason, "hash_mismatch");
    assert_eq!(
        rec.sentence(),
        "The update to 0.9.0 failed because the download did not match its signature."
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A private updates folder holding a real (test-built) package whose
/// ProductVersion is `package_version`, the signed-manifest stand-ins held
/// beside it, and `Staged`/`Offer` matching its bytes.
#[cfg(windows)]
fn staged_folder(tag: &str, package_version: &str) -> (PathBuf, PathBuf, Staged, Offer) {
    let root = std::env::temp_dir().join(format!("heffy-finish-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let local = root.join("Heffy");
    let staged;
    let offer;
    {
        let f = Folder::open(&local, true).unwrap().unwrap();
        let name = "Heffy-windows-x64.msi";
        let msi_path = f.path().join(name);
        msi::make_package(&msi_path, package_version).unwrap();
        let data = std::fs::read(&msi_path).unwrap();
        let (sha256, size) = hash_reader(&mut &data[..], u64::MAX).unwrap();
        f.write(MANIFEST, br#"{"version":"0.3.0"}"#).unwrap();
        f.write(SIGNATURE, b"signature").unwrap();
        staged = Staged {
            version: package_version.into(),
            name: name.into(),
            sha256,
            size,
            notes_url: String::new(),
        };
        offer = Offer {
            version: staged.version.clone(),
            name: staged.name.clone(),
            sha256: staged.sha256.clone(),
            size: staged.size,
            notes_url: String::new(),
            releases_url: RELEASES_URL.into(),
            path: Some(msi_path),
        };
    }
    (root, local, staged, offer)
}

/// Sol review round 3, finding 2: the downgrade the signed verifier refuses
/// is classified as `old_version_blocks_upgrade` and written where the app
/// UI reads it (its sentence and action, not only `update.log`). The signed
/// verifier still decides first, while every file is held, and the
/// installer never runs.
#[cfg(windows)]
#[test]
fn a_refused_downgrade_is_persisted_for_the_app_ui_with_its_sentence_and_action() {
    use crate::preflight::{Code, message};
    let (root, local, staged, offer) = staged_folder("downgrade", "0.3.0");
    let verified = std::cell::Cell::new(0usize);
    let held_while_verified = std::cell::Cell::new(false);
    let msi_path = offer.path.clone().unwrap();
    let verify = |_dir: &Path, current: &str| -> Outcome {
        verified.set(verified.get() + 1);
        held_while_verified.set(current == "0.3.1" && std::fs::OpenOptions::new().write(true).open(&msi_path).is_err());
        Outcome::Failed("The update would not be newer than 0.3.1, so it was refused.".into())
    };
    let launch_called = std::cell::Cell::new(false);
    let launch_elevated = |_: &Path, _: &[OsString], _: &[(OsString, OsString)]| -> Result<i32, u32> {
        launch_called.set(true);
        Ok(0)
    };
    let finish = Finish {
        local: local.clone(),
        system32: root.join("no-system32"),
        installed: Some(root.join("heffy.exe")),
        installed_version: Some("0.3.1".into()),
        elevated: false,
        env: vec![],
        reopen_env: vec![],
        verify: &verify,
        launch_elevated: &launch_elevated,
    };
    assert_eq!(finish_in(&staged, false, &finish), Ok(None));
    assert_eq!(verified.get(), 1, "the signed verifier decides first");
    assert!(
        held_while_verified.get(),
        "verification runs while the folder, installer, manifest and signature are held"
    );
    assert!(!launch_called.get(), "a refused downgrade never starts the installer");
    let folder = Folder::open(&local, false).unwrap().unwrap();
    assert_eq!(read_refusal(&folder), Some(Code::OldVersionBlocksUpgrade));
    let (sentence, action) = message(Code::OldVersionBlocksUpgrade);
    let log = std::fs::read_to_string(folder.path().join(folder::LOG)).unwrap();
    assert!(log.contains(sentence) && log.contains(action), "{log}");
    assert!(
        !declined(&folder, &staged.version),
        "a refused downgrade is not a cancelled prompt"
    );
    drop(folder);
    let _ = std::fs::remove_dir_all(&root);
}

/// Sol review round 3, finding 2: UAC decline is read from the elevated
/// launch result itself (`ShellExecuteExW` failing with ERROR_CANCELLED
/// 1223), never from an MSI message. 1602 stays the person's cancellation
/// (`declined.json`, no `uac_declined`) and 1925 is only an installer error.
#[cfg(windows)]
#[test]
fn only_a_declined_elevation_launch_is_uac_declined_and_msi_codes_keep_their_meaning() {
    use crate::preflight::{Code, message};
    let (uac_sentence, uac_action) = message(Code::UacDeclined);
    type Case = (&'static str, Result<i32, u32>, i32, Option<Code>, &'static str);
    let cases: [Case; 4] = [
        (
            "elevation-cancelled",
            Err(crate::preflight::ERROR_CANCELLED),
            crate::preflight::ERROR_CANCELLED as i32,
            Some(Code::UacDeclined),
            "uac_declined",
        ),
        (
            "msi-cancelled",
            Ok(MSI_DECLINED),
            MSI_DECLINED,
            None,
            "msiexec ended with 1602",
        ),
        ("msi-1925", Ok(1925), 1925, None, "msiexec ended with 1925"),
        ("launch-error", Err(5), -1, None, "did not start"),
    ];
    for (tag, launch_result, expected_code, expected_refusal, log_fragment) in cases {
        let (root, local, staged, offer) = staged_folder(tag, "0.3.0");
        let verify = |_dir: &Path, current: &str| -> Outcome {
            assert!(current != "0.3.1");
            Outcome::Verified(offer.clone())
        };
        let seen = std::cell::RefCell::new(Vec::new());
        let launch_elevated = |program: &Path, args: &[OsString], _env: &[(OsString, OsString)]| -> Result<i32, u32> {
            seen.borrow_mut().push((
                program.to_path_buf(),
                args.iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            ));
            launch_result
        };
        let finish = Finish {
            local: local.clone(),
            system32: root.join("system32"),
            installed: None,
            installed_version: None,
            elevated: false,
            env: vec![],
            reopen_env: vec![],
            verify: &verify,
            launch_elevated: &launch_elevated,
        };
        assert_eq!(finish_in(&staged, false, &finish), Ok(Some(expected_code)), "{tag}");
        let folder = Folder::open(&local, false).unwrap().unwrap();
        let (want_program, want_args) = msiexec_command(&finish.system32, &folder.path().join(&staged.name));
        let want_args: Vec<String> = want_args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            seen.borrow().as_slice(),
            [(want_program.clone(), want_args)].as_slice(),
            "{tag}: the elevated launcher gets System32's msiexec and the held package"
        );
        assert_eq!(read_refusal(&folder), expected_refusal, "{tag}");
        assert!(
            declined(&folder, &staged.version),
            "{tag}: not installed, so quitting does not retry"
        );
        let log = std::fs::read_to_string(folder.path().join(folder::LOG)).unwrap();
        assert!(log.contains(log_fragment), "{tag}: {log}");
        if expected_refusal == Some(Code::UacDeclined) {
            assert!(
                log.contains(uac_sentence) && log.contains(uac_action) && log.contains("uac_declined"),
                "{tag}: the shared sentence and action are recorded: {log}"
            );
        } else {
            assert!(
                !log.contains(uac_sentence) && !log.contains("uac_declined"),
                "{tag}: an MSI code or launch error is never read as UAC declined: {log}"
            );
        }
        drop(folder);
        let _ = std::fs::remove_dir_all(&root);
    }
}

// ---- 026-L7-update-record: honest result record and its one plain sentence ----

/// Every install outcome (success, a due restart, a declined UAC prompt, an
/// MSI failure and a download that no longer matches the signed manifest)
/// leaves an honest result record and the one sentence Settings shows.
#[cfg(windows)]
#[test]
fn install_outcomes_leave_an_honest_record_and_the_right_sentence() {
    fn run(
        tag: &str,
        launch: Result<i32, u32>,
        tamper: bool,
        want_ok: bool,
        want_reason: &str,
        want_declined: bool,
        want_reboot: bool,
    ) {
        let (root, local, staged, offer) = staged_folder(tag, "0.3.0");
        let msi_path = offer.path.clone().unwrap();
        if tamper {
            let mut data = std::fs::read(&msi_path).unwrap();
            data[0] ^= 0xff;
            std::fs::write(&msi_path, &data).unwrap();
        }
        let verify = |_dir: &Path, _current: &str| -> Outcome { Outcome::Verified(offer.clone()) };
        let launch_called = std::cell::Cell::new(false);
        let launch_elevated = |_: &Path, _: &[OsString], _: &[(OsString, OsString)]| -> Result<i32, u32> {
            launch_called.set(true);
            launch
        };
        let finish = Finish {
            local: local.clone(),
            system32: root.join("system32"),
            installed: None,
            installed_version: None,
            elevated: false,
            env: vec![],
            reopen_env: vec![],
            verify: &verify,
            launch_elevated: &launch_elevated,
        };
        let got = finish_in(&staged, false, &finish).unwrap();
        if tamper {
            assert!(!launch_called.get(), "{tag}: a changed installer never starts");
            assert_eq!(got, None, "{tag}");
        }
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(local.join(retry::RESULT_FILE)).unwrap()).unwrap();
        assert_eq!(raw["schema"], 1, "{tag}");
        assert_eq!(raw["from"], CURRENT, "{tag}");
        assert_eq!(raw["to"], "0.3.0", "{tag}");
        assert_eq!(raw["stage"], "install", "{tag}");
        assert_eq!(raw["ok"], want_ok, "{tag}");
        assert_eq!(raw["reason"], want_reason, "{tag}");
        assert_eq!(raw["declined"], want_declined, "{tag}");
        assert_eq!(raw["reboot"], want_reboot, "{tag}");
        let checks_passed = !tamper && (want_ok || want_declined || want_reason == "msi_failed");
        assert_eq!(raw["verified"]["signature"], checks_passed, "{tag}");
        assert_eq!(raw["verified"]["sha256"], checks_passed, "{tag}");
        assert_eq!(raw["verified"]["size"], checks_passed, "{tag}");
        assert_eq!(raw["error_class"].is_null(), want_ok, "{tag}");
        if !want_ok {
            let want_class = match want_reason {
                "declined" => "uac_declined",
                other => other,
            };
            assert_eq!(raw["error_class"], want_class, "{tag}: the class names the refusal");
        }
        let rec = retry::read_update_result(&local).unwrap();
        assert_eq!(rec.effective().stage, "install", "{tag}");
        assert_eq!(rec.effective().ok, want_ok, "{tag}");
        assert_eq!(rec.effective().reason, want_reason, "{tag}");
        assert_eq!(rec.effective().declined, want_declined, "{tag}");
        assert_eq!(rec.effective().reboot, want_reboot, "{tag}");
        assert_eq!(rec.effective().verified_signature, checks_passed, "{tag}");
        assert_eq!(rec.effective().verified_sha256, checks_passed, "{tag}");
        assert_eq!(rec.effective().verified_size, checks_passed, "{tag}");
        assert!(
            rec.effective().started > 0.0 && rec.effective().at >= rec.effective().started,
            "{tag}"
        );
        let sentence = rec.sentence();
        if want_ok {
            assert!(
                sentence.starts_with(&format!("Updated from {CURRENT} to 0.3.0 on ")),
                "{tag}: {sentence}"
            );
            if want_reboot {
                assert!(
                    sentence.ends_with(", and Windows needs a restart."),
                    "{tag}: {sentence}"
                );
            } else {
                assert!(sentence.ends_with('.'), "{tag}: {sentence}");
                assert!(!sentence.contains("restart"), "{tag}: {sentence}");
            }
        } else {
            let want = match want_reason {
                "declined" => {
                    "The update to 0.3.0 was not installed because the Windows permission prompt was declined."
                }
                "msi_cancelled" => "The update to 0.3.0 was cancelled in the installer.",
                "msi_failed" => "The update to 0.3.0 failed because the installer stopped with an error.",
                "hash_mismatch" => "The update to 0.3.0 failed because the download did not match its signature.",
                other => panic!("{tag}: unknown expectation {other}"),
            };
            assert_eq!(sentence, want, "{tag}");
        }
        drop(local);
        let _ = std::fs::remove_dir_all(&root);
    }
    run("l7-success", Ok(0), false, true, "updated", false, false);
    run("l7-reboot", Ok(MSI_RESTART_DUE), false, true, "updated", false, true);
    run(
        "l7-decline",
        Err(crate::preflight::ERROR_CANCELLED),
        false,
        false,
        "declined",
        true,
        false,
    );
    run("l7-msi-fail", Ok(1603), false, false, "msi_failed", false, false);
    run("l7-msi-cancel", Ok(1602), false, false, "msi_cancelled", true, false);
    run("l7-hash", Ok(0), true, false, "hash_mismatch", false, false);
}

/// The sentence and the extended fields read back from a fixed record, so
/// the wording and the date do not depend on when the test runs.
#[test]
fn the_result_sentence_is_one_plain_sentence_for_the_date_and_reason() {
    let dir = std::env::temp_dir().join(format!("heffy-result-sentence-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let at = 1_797_681_600.0; // 19 Dec 2026, 12:00 UTC
    let write = |reason: &str,
                 ok: bool,
                 class: &str,
                 stage: &str,
                 reboot: bool,
                 declined: bool,
                 sig: bool,
                 sha: bool,
                 size: bool| {
        retry::record_update_result_with(
            &dir,
            &retry::Attempt {
                stage,
                attempt: 1,
                error_class: class,
                ok,
                message: if ok { "msiexec finished with 0." } else { "failed" }.into(),
                current: "0.2.5".into(),
                version: "0.2.6".into(),
                started: at - 3.0,
                at,
            },
            &retry::RecordMeta {
                reason: reason.into(),
                verified_signature: sig,
                verified_sha256: sha,
                verified_size: size,
                reboot,
                declined,
            },
        )
        .unwrap();
        retry::read_update_result(&dir).unwrap().sentence()
    };
    assert_eq!(
        write("updated", true, "", "install", false, false, true, true, true),
        "Updated from 0.2.5 to 0.2.6 on 19 Dec."
    );
    assert_eq!(
        write("updated", true, "", "install", true, false, true, true, true),
        "Updated from 0.2.5 to 0.2.6 on 19 Dec., and Windows needs a restart."
    );
    assert_eq!(
        write(
            "hash_mismatch",
            false,
            "hash_mismatch",
            "download",
            false,
            false,
            true,
            false,
            true
        ),
        "The update to 0.2.6 failed because the download did not match its signature."
    );
    assert_eq!(
        write(
            "declined",
            false,
            "uac_declined",
            "install",
            false,
            true,
            true,
            true,
            true
        ),
        "The update to 0.2.6 was not installed because the Windows permission prompt was declined."
    );
    assert_eq!(
        write(
            "msi_cancelled",
            false,
            "msi_cancelled",
            "install",
            false,
            true,
            true,
            true,
            true
        ),
        "The update to 0.2.6 was cancelled in the installer."
    );
    assert_eq!(
        write(
            "msi_failed",
            false,
            "msi_failed",
            "install",
            false,
            false,
            true,
            true,
            true
        ),
        "The update to 0.2.6 failed because the installer stopped with an error."
    );
    // A startup verification shows the kept install outcome, not itself.
    assert_eq!(
        write("updated", true, "", "install", false, false, true, true, true),
        "Updated from 0.2.5 to 0.2.6 on 19 Dec."
    );
    let verify = retry::Attempt {
        stage: "verify",
        attempt: 1,
        error_class: "",
        ok: true,
        message: "Heffy 0.2.6 is verified again.".into(),
        current: "0.2.5".into(),
        version: "0.2.6".into(),
        started: at,
        at: at + 1.0,
    };
    assert!(retry::record_update_result(&dir, &verify).is_ok());
    assert_eq!(
        retry::read_update_result(&dir).unwrap().sentence(),
        "Updated from 0.2.5 to 0.2.6 on 19 Dec."
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Fix round 1: shared version preflight, honest flags, safe result read ----

/// The package's own ProductVersion preflight is shared by the waiter and by
/// Repair: a package whose ProductVersion is not the signed version is
/// refused before anything launches, and the waiter still runs the same check.
#[cfg(windows)]
#[test]
fn the_version_preflight_is_shared_and_a_wrong_package_version_never_installs() {
    let (root, local, staged, offer) = staged_folder("verpre", "0.3.0");
    let folder = Folder::open(&local, false).unwrap().unwrap();
    assert!(version_preflight(&folder, &staged).is_ok());
    assert!(retained_version_preflight(&local, &staged).is_ok());
    let wrong = Staged {
        version: "0.3.1".into(),
        ..staged.clone()
    };
    let err = version_preflight(&folder, &wrong).unwrap_err();
    assert!(err.contains("own version"), "{err}");
    assert!(
        retained_version_preflight(&local, &wrong)
            .unwrap_err()
            .contains("own version")
    );
    drop(folder);
    let wrong_offer = Offer {
        version: "0.3.1".into(),
        ..offer.clone()
    };
    let verify = |_dir: &Path, _current: &str| Outcome::Verified(wrong_offer.clone());
    let launched = std::cell::Cell::new(false);
    let launch_elevated = |_: &Path, _: &[OsString], _: &[(OsString, OsString)]| -> Result<i32, u32> {
        launched.set(true);
        Ok(0)
    };
    let finish = Finish {
        local: local.clone(),
        system32: root.join("system32"),
        installed: None,
        installed_version: None,
        elevated: false,
        env: vec![],
        reopen_env: vec![],
        verify: &verify,
        launch_elevated: &launch_elevated,
    };
    assert_eq!(finish_in(&wrong, false, &finish), Ok(None));
    assert!(
        !launched.get(),
        "a wrong package ProductVersion never starts the installer"
    );
    let rec = retry::read_update_result(&local).unwrap();
    assert!(!rec.effective().ok);
    assert!(
        rec.effective().message.contains("own version"),
        "{}",
        rec.effective().message
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The recorded verified flags come only from checks that completed: an
/// "up to date" or "no key" check never claims a signature check, a size or
/// hash error never claims one either, and the worker reports those honestly.
#[test]
fn result_flags_come_only_from_checks_that_completed() {
    let check = |msg: &str| {
        retry::RecordMeta::derived(&retry::Attempt {
            stage: "check",
            attempt: 1,
            error_class: "",
            ok: true,
            message: msg.into(),
            current: "0.2.5".into(),
            version: "".into(),
            started: 1.0,
            at: 2.0,
        })
    };
    for msg in [
        "Heffy is up to date.",
        "This build has no update key, so it cannot verify updates.",
    ] {
        let m = check(msg);
        assert!(!m.verified_signature && !m.verified_sha256 && !m.verified_size, "{msg}");
    }
    let avail = check("Heffy 0.9.0 is available.");
    assert!(avail.verified_signature && !avail.verified_sha256 && !avail.verified_size);
    let size_fail = retry::RecordMeta::derived(&retry::Attempt {
        stage: "download",
        attempt: 1,
        error_class: "size_mismatch",
        ok: false,
        message: "The download was larger than the signed manifest says, so it was refused and deleted.".into(),
        current: "0.2.5".into(),
        version: "0.9.0".into(),
        started: 1.0,
        at: 2.0,
    });
    assert!(!size_fail.verified_signature && !size_fail.verified_sha256 && !size_fail.verified_size);
    let verify_fail = retry::RecordMeta::derived(&retry::Attempt {
        stage: "verify",
        attempt: 1,
        error_class: "hash_mismatch",
        ok: false,
        message: "The installer does not match the signed manifest, so it was not installed.".into(),
        current: "0.2.5".into(),
        version: "0.9.0".into(),
        started: 1.0,
        at: 2.0,
    });
    assert!(!verify_fail.verified_signature && !verify_fail.verified_sha256 && !verify_fail.verified_size);
    let downloaded = retry::RecordMeta::derived(&retry::Attempt {
        stage: "download",
        attempt: 1,
        error_class: "",
        ok: true,
        message: "Heffy 0.9.0 is downloaded and verified.".into(),
        current: "0.2.5".into(),
        version: "0.9.0".into(),
        started: 1.0,
        at: 2.0,
    });
    assert!(downloaded.verified_signature && downloaded.verified_sha256 && downloaded.verified_size);
    // The worker reports the real outcome for those check answers.
    let mut up = Vec::new();
    run_update(
        "0.2.5",
        || Ok(r#"{"status":"up_to_date","message":"Heffy is up to date."}"#.to_string()),
        &mut |_| {},
        &mut |r| up.push(r),
    );
    assert!(
        up.len() == 1 && up[0].ok && !up[0].verified_signature && !up[0].verified_sha256 && !up[0].verified_size,
        "{up:?}"
    );
    let mut nk = Vec::new();
    run_update(
        "0.2.5",
        || Ok(r#"{"status":"no_key","message":"This build has no update key."}"#.to_string()),
        &mut |_| {},
        &mut |r| nk.push(r),
    );
    assert!(
        nk.len() == 1 && nk[0].ok && !nk[0].verified_signature && !nk[0].verified_sha256 && !nk[0].verified_size,
        "{nk:?}"
    );
    let mut sz = Vec::new();
    run_update(
        "0.2.5",
        || {
            Ok(
                r#"{"status":"error","error":"The download was larger than the signed manifest says, so it was refused and deleted.","error_class":"size_mismatch"}"#
                    .to_string(),
            )
        },
        &mut |_| {},
        &mut |r| sz.push(r),
    );
    assert!(
        sz.len() == 1 && !sz[0].ok && !sz[0].verified_signature && !sz[0].verified_sha256 && !sz[0].verified_size,
        "{sz:?}"
    );
    let mut av = Vec::new();
    let available = answer("available", "0.9.0", "");
    run_update("0.2.5", || Ok(available.clone()), &mut |_| {}, &mut |r| av.push(r));
    assert!(
        av.len() == 1 && av[0].ok && av[0].verified_signature && !av[0].verified_sha256 && !av[0].verified_size,
        "{av:?}"
    );
}

/// Reading the result file holds the validated folder chain and enforces the
/// byte cap on the same no-reparse, single-name handle: an oversize file, a
/// junction in its place and a hard link with a second name are all refused.
#[cfg(windows)]
#[test]
fn read_update_result_refuses_links_and_oversize_on_the_same_handle() {
    let root = std::env::temp_dir().join(format!("heffy-result-read-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let local = root.join("Heffy");
    let a = retry::Attempt {
        stage: "check",
        attempt: 1,
        error_class: "offline",
        ok: false,
        message: "Could not reach GitHub.".into(),
        current: "0.2.5".into(),
        version: "".into(),
        started: 1.0,
        at: 2.0,
    };
    retry::record_update_result(&local, &a).unwrap();
    let result = local.join(retry::RESULT_FILE);
    assert!(retry::read_update_result(&local).is_some(), "a plain record reads back");
    let mut big = serde_json::to_vec(&serde_json::json!({"stage":"check","ok":true})).unwrap();
    big.resize(retry::RESULT_MAX_BYTES as usize + 1, b' ');
    std::fs::write(&result, &big).unwrap();
    assert!(
        retry::read_update_result(&local).is_none(),
        "the byte cap is enforced on the handle"
    );
    std::fs::remove_file(&result).unwrap();
    let target = root.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let st = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&result)
        .arg(&target)
        .output()
        .unwrap();
    assert!(st.status.success(), "{st:?}");
    assert!(
        retry::read_update_result(&local).is_none(),
        "a junction in the result file's place is never followed"
    );
    std::fs::remove_dir(&result).unwrap();
    let outside = root.join("outside.json");
    std::fs::write(&outside, br#"{"stage":"check","ok":true,"attempt":1}"#).unwrap();
    std::fs::hard_link(&outside, &result).unwrap();
    assert!(
        retry::read_update_result(&local).is_none(),
        "a file with a second name is refused"
    );
    let _ = std::fs::remove_dir_all(&root);
}
