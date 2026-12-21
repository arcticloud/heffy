//! Built-in updates in the controller, against a fake update worker.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use super::*;
use crate::update::{Offer, Outcome, Staged, UpdateMsg, UpdatePort, UpdateReq};

const SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[derive(Default)]
pub(super) struct Rec {
    reqs: Vec<UpdateReq>,
    launches: Vec<(PathBuf, Staged, bool)>,
    cannot_install: bool,
    elevated: bool,
    launch_fails: bool,
}

thread_local! {
    static REC: RefCell<Rec> = RefCell::new(Rec::default());
}

fn rec<T>(f: impl FnOnce(&mut Rec) -> T) -> T {
    REC.with(|r| f(&mut r.borrow_mut()))
}

/// The harness's update port: what the controller asked, and what it started.
pub(super) struct FakeUpdates;
impl UpdatePort for FakeUpdates {
    fn send(&mut self, req: UpdateReq) {
        rec(|r| r.reqs.push(req));
    }
    fn can_install(&self) -> bool {
        !rec(|r| r.cannot_install)
    }
    fn elevated(&self) -> bool {
        rec(|r| r.elevated)
    }
    fn launch(&mut self, local: &Path, s: &Staged, relaunch: bool) -> Result<(), String> {
        if rec(|r| r.launch_fails) {
            return Err(
                "The downloaded installer no longer matches the signed manifest, so it was not installed.".into(),
            );
        }
        rec(|r| r.launches.push((local.to_path_buf(), s.clone(), relaunch)));
        Ok(())
    }
}

fn offer(version: &str) -> Offer {
    Offer {
        version: version.into(),
        name: "Heffy-windows-x64.msi".into(),
        sha256: SHA.into(),
        size: 4,
        notes_url: format!("https://github.com/arcticloud/heffy/releases/tag/v{version}"),
        releases_url: crate::update::RELEASES_URL.into(),
        path: None,
    }
}

fn update(h: &mut Harness, m: UpdateMsg) {
    h.internal.send(Internal::Update(m)).unwrap();
    h.ctl.tick();
}

fn updates_dir(h: &Harness) -> PathBuf {
    crate::update::updates_dir(&h.local)
}

/// What a finished download leaves: the installer, the signed manifest and its signature.
fn leave_download(dir: &Path) {
    std::fs::write(dir.join("Heffy-windows-x64.msi"), b"abcd").unwrap();
    std::fs::write(dir.join(crate::update::MANIFEST), br#"{"version":"0.9.0"}"#).unwrap();
    std::fs::write(dir.join(crate::update::SIGNATURE), b"sig").unwrap();
}

/// The same kept files, but the package is a real (test-built) MSI whose own
/// ProductVersion is `version`, so the shared version preflight can read it.
#[cfg(windows)]
fn leave_real_download(dir: &Path, version: &str) {
    std::fs::create_dir_all(dir).unwrap();
    crate::update::msi::make_package(&dir.join("Heffy-windows-x64.msi"), version).unwrap();
    std::fs::write(
        dir.join(crate::update::MANIFEST),
        format!(r#"{{"version":"{version}"}}"#),
    )
    .unwrap();
    std::fs::write(dir.join(crate::update::SIGNATURE), b"sig").unwrap();
}

/// A check the person asked for finds 0.9.0, downloads and verifies it.
fn to_ready(h: &mut Harness) -> Staged {
    h.act(UiAction::CheckUpdates { injected: false });
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Check {
            current: env!("CARGO_PKG_VERSION").into()
        })
    );
    assert_eq!(h.ctl.view().update.phase, "checking");
    update(h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    let dir = updates_dir(h);
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Download {
            current: env!("CARGO_PKG_VERSION").into(),
            local: h.local.clone()
        })
    );
    assert_eq!(h.ctl.view().update.phase, "downloading");
    update(h, UpdateMsg::Progress(0.5));
    assert_eq!(h.ctl.view().update.progress, Some(0.5));
    leave_download(&dir);
    update(
        h,
        UpdateMsg::Downloaded(Outcome::Downloaded(Offer {
            path: Some(dir.join("Heffy-windows-x64.msi")),
            ..offer("0.9.0")
        })),
    );
    let v = &h.ctl.view().update;
    assert_eq!((v.phase.as_str(), v.version.as_str(), v.size), ("ready", "0.9.0", 4));
    Staged::of(&offer("0.9.0"))
}

#[cfg(windows)]
#[test]
fn a_check_downloads_a_verified_update_and_the_panel_offers_restart() {
    let mut h = Harness::connected(accepted());
    let s = to_ready(&mut h);
    for kept in [
        crate::update::MANIFEST,
        crate::update::SIGNATURE,
        "Heffy-windows-x64.msi",
    ] {
        assert!(updates_dir(&h).join(kept).exists(), "{kept} is kept for the next start");
    }
    // Never restarts or installs by itself: nothing was started.
    assert!(rec(|r| r.launches.is_empty()));
    assert!(!h.ctl.quitting());
    // Restart installs it and opens Heffy again.
    h.act(UiAction::RestartToUpdate { injected: false });
    assert_eq!(rec(|r| r.launches.clone()), vec![(h.local.clone(), s, true)]);
    assert!(h.ctl.quitting());
    assert!(h.ctl.take_effects().contains(&Effect::Quit));
}

#[cfg(windows)]
#[test]
fn a_downloaded_update_installs_when_the_person_quits() {
    let mut h = Harness::connected(accepted());
    let s = to_ready(&mut h);
    h.act(UiAction::Quit { injected: false });
    assert_eq!(
        rec(|r| r.launches.clone()),
        vec![(h.local.clone(), s, false)],
        "installs, does not reopen"
    );
}

/// R1-6: a click a program made (the shell marks it `injected`) installs nothing.
#[cfg(windows)]
#[test]
fn a_synthetic_restart_or_quit_installs_nothing() {
    let mut h = Harness::connected(accepted());
    to_ready(&mut h);
    h.act(UiAction::RestartToUpdate { injected: true });
    assert!(rec(|r| r.launches.is_empty()) && !h.ctl.quitting());
    assert_eq!(h.ctl.view().update.phase, "ready");
    // Quit still quits (it always may), and installs nothing.
    h.act(UiAction::Quit { injected: true });
    assert!(rec(|r| r.launches.is_empty()), "no installer was started");
    assert!(h.ctl.quitting() && h.ctl.take_effects().contains(&Effect::Quit));
    // The same request without the flag from a page counts as synthetic.
    let a: UiAction = serde_json::from_str(r#"{"type":"quit"}"#).unwrap();
    assert_eq!(a, UiAction::Quit { injected: true });
}

#[test]
fn quitting_without_an_update_starts_nothing() {
    let mut h = Harness::connected(accepted());
    h.act(UiAction::Quit { injected: false });
    assert!(rec(|r| r.launches.is_empty()));
}

#[cfg(windows)]
#[test]
fn restart_waits_until_the_task_ends() {
    let mut h = Harness::connected(accepted());
    to_ready(&mut h);
    h.event(super::task(1, "active", "read the page"));
    h.act(UiAction::RestartToUpdate { injected: false });
    assert!(rec(|r| r.launches.is_empty()) && !h.ctl.quitting());
    assert!(h.ctl.view().notices.iter().any(|n| n == crate::update::STOP_TASK_FIRST));
    assert_eq!(h.ctl.view().update.phase, "ready");
}

#[cfg(windows)]
#[test]
fn an_installer_that_fails_its_last_check_is_dropped_and_said() {
    let mut h = Harness::connected(accepted());
    to_ready(&mut h);
    rec(|r| r.launch_fails = true);
    h.act(UiAction::RestartToUpdate { injected: false });
    assert!(!h.ctl.quitting(), "Heffy keeps running");
    let v = h.ctl.view().update.clone();
    assert_eq!(v.phase, "idle");
    assert!(v.error && v.message.contains("no longer matches"));
    assert!(!updates_dir(&h).join("Heffy-windows-x64.msi").exists());
}

#[test]
fn the_answers_a_person_sees() {
    let mut h = Harness::connected(accepted());
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::UpToDate("Heffy is up to date.".into())),
    );
    let v = h.ctl.view().update.clone();
    assert_eq!(
        (v.phase.as_str(), v.message.as_str(), v.error),
        ("idle", "Heffy is up to date.", false)
    );
    assert!(v.last_check > 0.0);
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "The update is not signed by Heffy's update key, so it was refused.".into(),
        )),
    );
    let v = h.ctl.view().update.clone();
    assert!(v.error && v.message.contains("not signed"));
    assert_eq!(
        rec(|r| r
            .reqs
            .iter()
            .filter(|q| matches!(q, UpdateReq::Download { .. }))
            .count()),
        0
    );
}

#[test]
fn a_download_the_brain_puts_elsewhere_or_for_another_release_is_refused() {
    let mut h = Harness::connected(accepted());
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    let elsewhere = Offer {
        path: Some(PathBuf::from(r"C:\Users\Public\Heffy-windows-x64.msi")),
        ..offer("0.9.0")
    };
    update(&mut h, UpdateMsg::Downloaded(Outcome::Downloaded(elsewhere)));
    assert_eq!(h.ctl.view().update.phase, "idle");
    assert!(h.ctl.view().update.error);
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    let dir = updates_dir(&h);
    let other = Offer {
        path: Some(dir.join("Heffy-windows-x64.msi")),
        sha256: "c".repeat(64),
        ..offer("0.9.0")
    };
    update(&mut h, UpdateMsg::Downloaded(Outcome::Downloaded(other)));
    assert_eq!(h.ctl.view().update.phase, "idle");
    h.act(UiAction::RestartToUpdate { injected: false });
    assert!(rec(|r| r.launches.is_empty()));
}

#[test]
fn a_copy_not_installed_by_the_installer_only_says_an_update_exists() {
    rec(|r| r.cannot_install = true);
    let mut h = Harness::connected(accepted());
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    let v = h.ctl.view().update.clone();
    assert_eq!(v.phase, "idle");
    assert!(v.message.contains("0.9.0") && v.message.contains("releases page"));
    assert!(
        !v.can_install && !v.notice,
        "no notice either: nothing updates by itself here"
    );
    assert!(rec(|r| !r.reqs.iter().any(|q| matches!(q, UpdateReq::Download { .. }))));
}

#[test]
fn the_first_check_notice_decides_nothing_until_it_is_answered() {
    let mut h = Harness::connected(accepted());
    assert_eq!(h.ctl.settings().update_auto, None);
    assert!(h.ctl.view().update.notice, "the panel shows the notice");
    // Nothing is checked by itself while undecided.
    h.ctl.tick();
    assert!(rec(|r| r.reqs.is_empty()));
    // R1-7: the panel showing it (or another request hiding it, or a minute
    // passing) turns nothing on: the setting stays unset, on screen and saved.
    h.act(UiAction::UpdateNoticeShown);
    assert_eq!(h.ctl.settings().update_auto, None);
    assert_eq!(crate::settings::load_present(&h.dir).0.update_auto, None);
    assert!(h.ctl.view().update.notice);
    h.ctl.updates_started_ago(std::time::Duration::from_secs(3600));
    h.ctl.tick();
    assert!(rec(|r| r.reqs.is_empty()), "still no check without an answer");
    // Only a button decides.
    h.act(UiAction::UpdateNotice {
        keep: false,
        injected: false,
    });
    assert_eq!(h.ctl.settings().update_auto, Some(false));
    assert!(!h.ctl.view().update.notice);
    // Shown again later: a decision is never overridden.
    h.act(UiAction::UpdateNoticeShown);
    assert_eq!(h.ctl.settings().update_auto, Some(false));
}

#[test]
fn turn_on_closes_the_notice_and_starts_automatic_checks() {
    let mut h = Harness::connected(accepted());
    h.act(UiAction::UpdateNoticeShown);
    h.act(UiAction::UpdateNotice {
        keep: true,
        injected: false,
    });
    assert_eq!(h.ctl.settings().update_auto, Some(true));
    assert_eq!(crate::settings::load_present(&h.dir).0.update_auto, Some(true));
    assert!(!h.ctl.view().update.notice);
}

#[test]
fn no_notice_before_onboarding_is_done() {
    let mut h = harness_with(Settings {
        disclosure_accepted: true,
        ..Settings::default()
    });
    h.ctl.start();
    assert!(!h.ctl.view().update.notice);
    h.act(UiAction::UpdateNoticeShown);
    assert_eq!(h.ctl.settings().update_auto, None);
}

/// A start after a restart: the kept download is offered only once the
/// brain verified it again with this build's key.
#[cfg(windows)]
#[test]
fn a_ready_update_is_verified_again_at_the_next_start() {
    let mut h = Harness::connected(accepted());
    let s = to_ready(&mut h);
    let (dir, rec_) = (h.dir.clone(), h.rec.clone());
    drop(h);
    let mut again = super::harness_at(dir, rec_);
    again.ctl.start();
    assert_eq!(
        again.ctl.view().update.phase,
        "verifying",
        "not offered before the check"
    );
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Verify {
            current: env!("CARGO_PKG_VERSION").into(),
            local: again.local.clone()
        })
    );
    again.act(UiAction::RestartToUpdate { injected: false });
    assert!(rec(|r| r.launches.is_empty()), "nothing installs while it is checked");
    let path = updates_dir(&again).join(&s.name);
    update(
        &mut again,
        UpdateMsg::Verified(Outcome::Verified(Offer {
            path: Some(path),
            ..offer("0.9.0")
        })),
    );
    let v = again.ctl.view().update.clone();
    assert_eq!((v.phase.as_str(), v.version.as_str()), ("ready", s.version.as_str()));
}

/// What any process of this user can put in the folder (an installer and a
/// manifest that claims a newer version) is never offered when the brain
/// does not verify it, and is removed.
#[cfg(windows)]
#[test]
fn a_planted_update_that_does_not_verify_is_removed_quietly() {
    let mut h = Harness::connected(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_download(&dir);
    std::fs::write(dir.join(crate::update::MANIFEST), br#"{"version":"9.9.9"}"#).unwrap();
    h.ctl.start();
    assert_eq!(h.ctl.view().update.phase, "verifying");
    update(
        &mut h,
        UpdateMsg::Verified(Outcome::Failed(
            "The update is not signed by Heffy's update key, so it was refused.".into(),
        )),
    );
    let v = h.ctl.view().update.clone();
    assert_eq!(v.phase, "idle");
    // Fix round 1: the refusal is said, with the one next action. The
    // planted file is still never offered and is removed; the person just
    // sees why the waiting update did not appear.
    assert!(v.error && v.message.contains("not signed"), "the refusal is said");
    assert_eq!(v.action, "open_releases");
    assert!(!dir.join("Heffy-windows-x64.msi").exists() && !dir.join(crate::update::MANIFEST).exists());
    h.act(UiAction::Quit { injected: false });
    assert!(rec(|r| r.launches.is_empty()));
}

/// The update that is installed already: no check at all, the folder is emptied.
#[cfg(windows)]
#[test]
fn an_installed_update_is_cleaned_away_without_a_check() {
    let mut h = Harness::connected(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_download(&dir);
    std::fs::write(
        dir.join(crate::update::MANIFEST),
        format!(r#"{{"version":"{}"}}"#, env!("CARGO_PKG_VERSION")),
    )
    .unwrap();
    h.ctl.start();
    assert_eq!(h.ctl.view().update.phase, "idle");
    assert!(rec(|r| r.reqs.is_empty()));
    assert!(!dir.join("Heffy-windows-x64.msi").exists());
}

#[test]
fn as_administrator_nothing_about_updates_runs() {
    rec(|r| r.elevated = true);
    let mut h = Harness::connected(Settings {
        update_auto: Some(true),
        ..accepted()
    });
    let dir = updates_dir(&h);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!h.ctl.view().update.notice);
    h.ctl.updates_started_ago(std::time::Duration::from_secs(3600));
    h.ctl.tick();
    h.act(UiAction::CheckUpdates { injected: false });
    assert!(rec(|r| r.reqs.is_empty()), "no check, daily or asked");
    let v = h.ctl.view().update.clone();
    assert!(v.admin && v.message == crate::update::ADMIN && !v.error);
    assert!(!dir.exists(), "the folder is not even made");
}

/// After the person said no to Windows' prompt, quitting does not ask again;
/// Restart still installs, and forgets the "no".
#[cfg(windows)]
#[test]
fn a_declined_prompt_is_not_asked_again_at_quit() {
    let mut h = Harness::connected(accepted());
    let s = to_ready(&mut h);
    std::fs::write(
        updates_dir(&h).join(crate::update::DECLINED_FILE),
        br#"{"version":"0.9.0"}"#,
    )
    .unwrap();
    let (dir, rec_) = (h.dir.clone(), h.rec.clone());
    drop(h);
    let mut again = super::harness_at(dir, rec_);
    again.ctl.start();
    let path = updates_dir(&again).join(&s.name);
    update(
        &mut again,
        UpdateMsg::Verified(Outcome::Verified(Offer {
            path: Some(path),
            ..offer("0.9.0")
        })),
    );
    let v = again.ctl.view().update.clone();
    assert!(v.phase == "ready" && v.declined);
    again.act(UiAction::RestartToUpdate { injected: false });
    assert_eq!(rec(|r| r.launches.clone()), vec![(again.local.clone(), s, true)]);
    assert!(!updates_dir(&again).join(crate::update::DECLINED_FILE).exists());
}

#[cfg(windows)]
#[test]
fn a_declined_prompt_keeps_quit_from_installing() {
    let mut h = Harness::connected(accepted());
    let s = to_ready(&mut h);
    std::fs::write(
        updates_dir(&h).join(crate::update::DECLINED_FILE),
        br#"{"version":"0.9.0"}"#,
    )
    .unwrap();
    let (dir, rec_) = (h.dir.clone(), h.rec.clone());
    drop(h);
    let mut again = super::harness_at(dir, rec_);
    again.ctl.start();
    let path = updates_dir(&again).join(&s.name);
    update(
        &mut again,
        UpdateMsg::Verified(Outcome::Verified(Offer {
            path: Some(path),
            ..offer("0.9.0")
        })),
    );
    again.act(UiAction::Quit { injected: false });
    assert!(rec(|r| r.launches.is_empty()), "no prompt loop at every quit");
}

#[cfg(windows)]
#[test]
fn the_daily_check_runs_once_a_day_only_when_on() {
    let checks = || rec(|r| r.reqs.iter().filter(|q| matches!(q, UpdateReq::Check { .. })).count());
    // Undecided: never, however long Heffy runs.
    let mut h = Harness::connected(accepted());
    h.ctl.updates_started_ago(std::time::Duration::from_secs(3600));
    h.ctl.tick();
    assert_eq!(checks(), 0);
    // Off: never.
    let mut h = Harness::connected(Settings {
        update_auto: Some(false),
        ..accepted()
    });
    h.ctl.updates_started_ago(std::time::Duration::from_secs(3600));
    h.ctl.tick();
    assert_eq!(checks(), 0);
    // On: not in the first 30 seconds, then once.
    let mut h = Harness::connected(Settings {
        update_auto: Some(true),
        ..accepted()
    });
    h.ctl.tick();
    assert_eq!(checks(), 0, "not right at start");
    h.ctl.updates_started_ago(crate::update::FIRST_CHECK_AFTER);
    h.ctl.tick();
    assert_eq!(checks(), 1);
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "Could not reach GitHub. Check your connection and try again.".into(),
        )),
    );
    h.ctl.tick();
    h.ctl.tick();
    assert_eq!(checks(), 1, "a failed check waits for tomorrow too");
    let f = crate::update::Folder::open(&h.local, false).unwrap().unwrap();
    assert!(
        crate::update::read_last_check(&f) > 0.0,
        "kept on disk for the next start"
    );
    drop(f);
    // A daily find downloads by itself; installing still waits for the person.
    let mut h = Harness::connected(Settings {
        update_auto: Some(true),
        ..accepted()
    });
    let _ = std::fs::remove_file(updates_dir(&h).join(crate::update::LAST_CHECK_FILE));
    h.ctl.updates_started_ago(crate::update::FIRST_CHECK_AFTER);
    h.ctl.tick();
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    assert_eq!(h.ctl.view().update.phase, "downloading");
    assert!(rec(|r| r.launches.is_empty()));
}

// ------------------------------------------------ R1-8: a newer release replaces a waiting one

/// A newer release is downloaded the same way: a check, then its download.
fn newer_downloaded(h: &mut Harness, version: &str) {
    update(h, UpdateMsg::Checked(Outcome::Available(offer(version))));
    assert_eq!(h.ctl.view().update.phase, "downloading");
    let dir = updates_dir(h);
    leave_download(&dir);
    update(
        h,
        UpdateMsg::Downloaded(Outcome::Downloaded(Offer {
            path: Some(dir.join("Heffy-windows-x64.msi")),
            ..offer(version)
        })),
    );
}

#[cfg(windows)]
#[test]
fn a_check_asked_for_while_an_update_waits_finds_a_newer_one_and_replaces_it() {
    let mut h = Harness::connected(accepted());
    to_ready(&mut h);
    rec(|r| r.reqs.clear());
    h.act(UiAction::CheckUpdates { injected: false });
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Check {
            current: env!("CARGO_PKG_VERSION").into()
        }),
        "a person who declined 0.9.0 can still look for 0.9.1"
    );
    newer_downloaded(&mut h, "0.9.1");
    let v = h.ctl.view().update.clone();
    assert_eq!((v.phase.as_str(), v.version.as_str()), ("ready", "0.9.1"));
    h.act(UiAction::RestartToUpdate { injected: false });
    let launched = rec(|r| r.launches.clone());
    assert_eq!(launched.len(), 1);
    assert_eq!(
        launched[0].1.version, "0.9.1",
        "the newer one installs, never the one it replaced"
    );
}

#[cfg(windows)]
#[test]
fn the_daily_check_runs_while_an_update_waits() {
    let mut h = Harness::connected(Settings {
        update_auto: Some(true),
        ..accepted()
    });
    to_ready(&mut h);
    rec(|r| r.reqs.clear());
    // A day later (the last check is long ago) and Heffy has run for a while.
    h.ctl.updates_started_ago(std::time::Duration::from_secs(3600));
    h.ctl.set_last_update_check_for_test(1.0);
    h.ctl.tick();
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Check {
            current: env!("CARGO_PKG_VERSION").into()
        })
    );
}

#[cfg(windows)]
#[test]
fn nothing_newer_or_a_failed_check_leaves_the_waiting_update_waiting() {
    let mut h = Harness::connected(accepted());
    let s = to_ready(&mut h);
    let downloads = |h: &Harness| {
        let _ = h;
        rec(|r| {
            r.reqs
                .iter()
                .filter(|q| matches!(q, UpdateReq::Download { .. }))
                .count()
        })
    };
    let before = downloads(&h);
    for answer in [
        Outcome::Available(offer("0.9.0")),
        Outcome::Available(offer("0.8.0")),
        Outcome::UpToDate("Heffy is up to date.".into()),
        Outcome::Failed("GitHub did not answer.".into()),
    ] {
        h.act(UiAction::CheckUpdates { injected: false });
        update(&mut h, UpdateMsg::Checked(answer));
        let v = h.ctl.view().update.clone();
        assert_eq!((v.phase.as_str(), v.version.as_str()), ("ready", "0.9.0"), "{v:?}");
        assert_eq!(downloads(&h), before, "nothing was downloaded for {v:?}");
    }
    h.act(UiAction::RestartToUpdate { injected: false });
    assert_eq!(rec(|r| r.launches.clone()), vec![(h.local.clone(), s, true)]);
}

#[cfg(windows)]
#[test]
fn a_download_that_fails_while_one_waits_checks_the_waiting_one_again() {
    let mut h = Harness::connected(accepted());
    to_ready(&mut h);
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.1"))));
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Failed("The download stopped early.".into())),
    );
    assert_eq!(
        h.ctl.view().update.phase,
        "verifying",
        "the waiting one is verified again, not trusted"
    );
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Verify {
            current: env!("CARGO_PKG_VERSION").into(),
            local: h.local.clone()
        })
    );
    let path = updates_dir(&h).join("Heffy-windows-x64.msi");
    update(
        &mut h,
        UpdateMsg::Verified(Outcome::Verified(Offer {
            path: Some(path),
            ..offer("0.9.0")
        })),
    );
    let v = h.ctl.view().update.clone();
    assert_eq!((v.phase.as_str(), v.version.as_str()), ("ready", "0.9.0"));
}

/// G8: the notice's answer opts into or out of network checks, so a click a
/// program made (or one during a task) changes nothing.
#[test]
fn a_synthetic_or_busy_answer_to_the_notice_changes_nothing() {
    let mut h = Harness::connected(accepted());
    h.act(UiAction::UpdateNotice {
        keep: true,
        injected: true,
    });
    assert_eq!(h.ctl.settings().update_auto, None);
    assert!(h.ctl.view().update.notice);
    let a: UiAction = serde_json::from_str(r#"{"type":"update_notice","keep":true}"#).unwrap();
    assert_eq!(
        a,
        UiAction::UpdateNotice {
            keep: true,
            injected: true
        }
    );
    h.act(a);
    assert_eq!(h.ctl.settings().update_auto, None);
    // During a task even a real click waits.
    h.event(super::task(1, "active", "read the page"));
    assert!(h.ctl.busy());
    h.act(UiAction::UpdateNotice {
        keep: true,
        injected: false,
    });
    assert_eq!(h.ctl.settings().update_auto, None);
}

/// G2-2: a check a program asked for, or one during a task, reaches nothing,
/// also after "No thanks" or before the notice was answered.
#[test]
fn a_synthetic_or_busy_check_asks_nothing_and_stages_nothing() {
    let mut h = Harness::connected(accepted());
    h.act(UiAction::UpdateNotice {
        keep: false,
        injected: false,
    });
    assert_eq!(h.ctl.settings().update_auto, Some(false));
    h.act(UiAction::CheckUpdates { injected: true });
    assert_eq!(h.ctl.view().update.phase, "idle");
    assert!(rec(|r| r.reqs.is_empty()), "no request went to GitHub");
    let a: UiAction = serde_json::from_str(r#"{"type":"check_updates"}"#).unwrap();
    assert_eq!(a, UiAction::CheckUpdates { injected: true });
    h.act(a);
    assert!(rec(|r| r.reqs.is_empty()));
    h.event(super::task(1, "active", "read the page"));
    h.act(UiAction::CheckUpdates { injected: false });
    assert!(rec(|r| r.reqs.is_empty()), "not during a task");
}

// ----------------------------------------- 026-L5-update-retry: retry/result state

/// A transient error offers Retry, an update refused as not genuine offers
/// Open releases, and an ordinary answer offers Check again.
#[test]
fn a_failed_or_finished_update_offers_one_next_action() {
    let mut h = Harness::connected(accepted());
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "Could not reach GitHub. Check your connection and try again.".into(),
        )),
    );
    let v = h.ctl.view().update.clone();
    assert!(v.error);
    assert_eq!(v.action, "retry");
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "The update is not signed by Heffy's update key, so it was refused.".into(),
        )),
    );
    assert_eq!(h.ctl.view().update.action, "open_releases");
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::UpToDate("Heffy is up to date.".into())),
    );
    let v = h.ctl.view().update.clone();
    assert!(!v.error);
    assert_eq!(v.action, "check_again");
    // A download that failed transiently offers Retry too.
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Failed("GitHub answered 503. Try again later.".into())),
    );
    let v = h.ctl.view().update.clone();
    assert!(v.error);
    assert_eq!(v.action, "retry");
}

fn attempt(
    attempt: usize,
    ok: bool,
    class: crate::update::retry::ErrorClass,
    message: &str,
    at: f64,
) -> crate::update::retry::AttemptRecord {
    crate::update::retry::AttemptRecord {
        attempt,
        ok,
        class,
        message: message.into(),
        version: String::new(),
        at,
        verified_signature: false,
        verified_sha256: false,
        verified_size: false,
    }
}

/// Every attempt of a stage is recorded as it happens, with its real number,
/// the stage's start time and the versions — not everything as "attempt 1".
#[cfg(windows)]
#[test]
fn every_update_attempt_is_recorded_for_diagnostics() {
    let mut h = Harness::connected(accepted());
    h.act(UiAction::CheckUpdates { injected: false });
    // The brain's second attempt of the check failed, then the stage failed.
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Check,
            attempt(
                2,
                false,
                crate::update::retry::ErrorClass::Timeout,
                "GitHub did not answer.",
                100.5,
            ),
        ),
    );
    let file = h.local.join(crate::update::retry::RESULT_FILE);
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["schema"], 1);
    assert_eq!(v["stage"], "check");
    assert_eq!(v["attempt"], 2, "the real attempt number");
    assert_eq!(v["ok"], false);
    assert_eq!(v["error_class"], "timeout");
    assert_eq!(v["current"], env!("CARGO_PKG_VERSION"));
    assert!(v["started"].as_f64().unwrap() > 0.0, "the stage's start is kept");
    assert_eq!(v["at"], 100.5);
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "GitHub did not answer within 10 seconds. Check your connection and try again.".into(),
        )),
    );
    // A download attempt carries the version it is for.
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            attempt(
                1,
                false,
                crate::update::retry::ErrorClass::Offline,
                "Could not reach GitHub.",
                200.0,
            ),
        ),
    );
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["stage"], "download");
    assert_eq!(v["error_class"], "offline");
    assert_eq!(v["version"], "0.9.0");
    // A controller-side failure after the brain's attempts counts as the
    // next attempt, with its own time.
    let dir = updates_dir(&h);
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Downloaded(Offer {
            path: Some(dir.join("Heffy-windows-x64.msi")),
            ..offer("0.9.0")
        })),
    );
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["stage"], "download");
    assert_eq!(v["ok"], false);
    assert_eq!(v["attempt"], 2, "the controller's own failure is the next attempt");
    // A successful attempt is recorded as ok with no error class.
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_download(&dir);
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            attempt(
                1,
                true,
                crate::update::retry::ErrorClass::Other,
                "Heffy 0.9.0 is downloaded and verified.",
                300.0,
            ),
        ),
    );
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Downloaded(Offer {
            path: Some(dir.join("Heffy-windows-x64.msi")),
            ..offer("0.9.0")
        })),
    );
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!((v["stage"].as_str(), v["ok"].as_bool()), (Some("download"), Some(true)));
    assert!(v.get("error_class").is_none());
}

/// A kept download that fails its second check is said, not dropped in
/// silence: the panel shows the reason and the one next action.
#[cfg(windows)]
#[test]
fn a_kept_download_that_fails_to_verify_again_is_said() {
    let mut h = Harness::connected(accepted());
    to_ready(&mut h);
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.1"))));
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Failed("The download stopped early.".into())),
    );
    assert_eq!(h.ctl.view().update.phase, "verifying");
    update(
        &mut h,
        UpdateMsg::Verified(Outcome::Failed(
            "The download does not match the signed manifest (SHA-256), so it was refused and deleted.".into(),
        )),
    );
    let v = h.ctl.view().update.clone();
    assert!(v.error, "the failure is shown");
    assert!(v.message.contains("SHA-256"));
    assert_eq!(v.action, "retry");
}

/// A release this copy cannot take — no build for it, or no key to verify
/// with — is answered by the releases page, never by Check again.
#[test]
fn a_release_this_copy_cannot_take_points_at_the_releases_page() {
    let mut h = Harness::connected(accepted());
    rec(|r| r.cannot_install = true);
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    let v = h.ctl.view().update.clone();
    assert!(!v.error);
    assert_eq!(v.action, "open_releases");
    assert!(v.message.contains("releases page"));
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::NoBuild(
            "Heffy 0.3.0 has no build for this computer (windows-x64).".into(),
        )),
    );
    assert_eq!(h.ctl.view().update.action, "open_releases");
}

/// A failed install at quit is in the diagnostics, and the download stays
/// for the next start to verify and offer again.
#[cfg(windows)]
#[test]
fn a_failed_install_at_quit_is_recorded_and_kept_for_the_next_start() {
    let mut h = Harness::connected(accepted());
    to_ready(&mut h);
    rec(|r| r.launch_fails = true);
    h.act(UiAction::Quit { injected: false });
    assert!(rec(|r| r.launches.is_empty()));
    let file = h.local.join(crate::update::retry::RESULT_FILE);
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["stage"], "install");
    assert_eq!(v["ok"], false);
    assert_eq!(v["version"], "0.9.0");
    // The outcome is preserved: nothing was cleaned, so the next start
    // verifies the kept download and offers it again.
    let dir = updates_dir(&h);
    assert!(dir.join("Heffy-windows-x64.msi").exists());
    assert!(dir.join(crate::update::MANIFEST).exists());
    assert!(dir.join(crate::update::SIGNATURE).exists());
}

/// Startup verification after a failed install at quit never overwrites the
/// recorded install outcome: the result file keeps both.
#[cfg(windows)]
#[test]
fn startup_verification_keeps_the_install_outcome_in_the_result_file() {
    let mut h = Harness::connected(accepted());
    to_ready(&mut h);
    rec(|r| r.launch_fails = true);
    h.act(UiAction::Quit { injected: false });
    let file = h.local.join(crate::update::retry::RESULT_FILE);
    let install: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(install["stage"], "install");
    assert_eq!(install["ok"], false);
    assert_eq!(install["version"], "0.9.0");
    let (dir, rec_) = (h.dir.clone(), h.rec.clone());
    drop(h);
    rec(|r| r.launch_fails = false);
    let mut again = super::harness_at(dir, rec_);
    again.ctl.start();
    assert_eq!(again.ctl.view().update.phase, "verifying");
    update(
        &mut again,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Verify,
            attempt(
                1,
                true,
                crate::update::retry::ErrorClass::Other,
                "Heffy 0.9.0 is verified again.",
                500.0,
            ),
        ),
    );
    let file = again.local.join(crate::update::retry::RESULT_FILE);
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(v["stage"], "verify");
    assert_eq!(v["ok"], true);
    assert_eq!(
        v["previous"]["stage"], "install",
        "the install outcome is kept beside it"
    );
    assert_eq!(v["previous"]["ok"], false);
    assert_eq!(v["previous"]["version"], "0.9.0");
    assert_eq!(v["previous"]["error_class"], "hash_mismatch");
    assert_eq!(v["previous"]["at"], install["at"]);
}

/// Sol review round 3, finding 2: the waiter's refusal (a downgrade or a
/// declined UAC prompt) is read once at start and shown in the app view as
/// the shared sentence and its one action, until the person dismisses it.
#[cfg(windows)]
#[test]
fn a_refused_update_shows_its_sentence_and_action_until_dismissed() {
    use crate::preflight::{Code, message};
    for code in [Code::OldVersionBlocksUpgrade, Code::UacDeclined] {
        let mut h = harness_with(accepted());
        {
            let f = crate::update::Folder::open(&h.local, true).unwrap().unwrap();
            crate::update::write_refusal(&f, code);
        }
        h.ctl.start();
        let v = h.ctl.view().update.clone();
        let (sentence, action) = message(code);
        assert_eq!(v.refusal_code, code.name());
        assert_eq!(v.refusal_sentence, sentence);
        assert_eq!(v.refusal_action, action);
        assert!(
            !updates_dir(&h).join(crate::update::REFUSAL_FILE).exists(),
            "shown once, then removed from the folder"
        );
        h.act(UiAction::DismissUpdateRefusal);
        let v = h.ctl.view().update.clone();
        assert!(
            v.refusal_code.is_empty() && v.refusal_sentence.is_empty() && v.refusal_action.is_empty(),
            "dismissed"
        );
    }
}

// ----------------------------------------- 026-L7-update-record: last result and repair

/// The last update result is one plain sentence in the view, and Repair
/// installation is offered only after a failed result on a copy that can
/// install.
#[test]
fn the_last_update_result_shows_in_one_sentence_and_repair_only_after_a_failure() {
    let at = 1_797_681_600.0; // 19 Dec 2026, 12:00 UTC
    let record = |dir: &Path, ok: bool, reason: &str, class: &str| {
        crate::update::retry::record_update_result_with(
            dir,
            &crate::update::retry::Attempt {
                stage: "install",
                attempt: 1,
                error_class: class,
                ok,
                message: "msiexec finished with 0.".into(),
                current: "0.2.5".into(),
                version: "0.2.6".into(),
                started: at - 3.0,
                at,
            },
            &crate::update::retry::RecordMeta {
                reason: reason.into(),
                verified_signature: true,
                verified_sha256: reason != "hash_mismatch",
                verified_size: true,
                reboot: false,
                declined: reason == "declined",
            },
        )
        .unwrap();
    };
    {
        let mut h = harness_with(accepted());
        record(&h.local, true, "updated", "");
        h.ctl.start();
        let v = h.ctl.view().update.clone();
        assert_eq!(v.last_result, "Updated from 0.2.5 to 0.2.6 on 19 Dec.");
        assert!(v.last_result_ok);
        assert!(!v.repair, "a successful result offers no repair");
    }
    {
        let mut h = harness_with(accepted());
        record(&h.local, false, "declined", "uac_declined");
        h.ctl.start();
        let v = h.ctl.view().update.clone();
        assert_eq!(
            v.last_result,
            "The update to 0.2.6 was not installed because the Windows permission prompt was declined."
        );
        assert!(!v.last_result_ok);
        assert!(v.repair, "a failed result offers Repair installation");
    }
    {
        // A copy that cannot install never offers Repair installation.
        let mut h = harness_with(accepted());
        rec(|r| r.cannot_install = true);
        record(&h.local, false, "hash_mismatch", "hash_mismatch");
        h.ctl.start();
        let v = h.ctl.view().update.clone();
        assert_eq!(
            v.last_result,
            "The update to 0.2.6 failed because the download did not match its signature."
        );
        assert!(!v.repair);
    }
}

/// A failed startup verification is shown in Settings over the install result
/// it kept, and offers Repair installation.
#[test]
fn a_failed_startup_verification_is_shown_over_a_previous_install_result() {
    let mut h = harness_with(accepted());
    let meta = |reason: &str, ok: bool| crate::update::retry::RecordMeta {
        reason: reason.into(),
        verified_signature: true,
        verified_sha256: ok,
        verified_size: ok,
        reboot: false,
        declined: false,
    };
    crate::update::retry::record_update_result_with(
        &h.local,
        &crate::update::retry::Attempt {
            stage: "install",
            attempt: 1,
            error_class: "",
            ok: true,
            message: "Updated Heffy.".into(),
            current: "0.2.5".into(),
            version: "0.9.0".into(),
            started: 10.0,
            at: 12.0,
        },
        &meta("updated", true),
    )
    .unwrap();
    crate::update::retry::record_update_result_with(
        &h.local,
        &crate::update::retry::Attempt {
            stage: "verify",
            attempt: 1,
            error_class: "hash_mismatch",
            ok: false,
            message: "The installer does not match the signed manifest, so it was not installed.".into(),
            current: "0.2.5".into(),
            version: "0.9.0".into(),
            started: 20.0,
            at: 21.0,
        },
        &meta("hash_mismatch", false),
    )
    .unwrap();
    h.ctl.start();
    let v = h.ctl.view().update.clone();
    assert!(!v.last_result_ok, "the failed verification is the last result");
    assert_eq!(
        v.last_result,
        "The update to 0.9.0 failed because the download did not match its signature."
    );
    assert!(v.repair, "a failed verification offers Repair");
}

/// A failed download left an honest failure beside a kept download that still
/// passes the brain's checks. Repair installation verifies it again with the
/// same checks and, when they pass, installs that kept MSI without checking
/// for the update again. A synthetic click does nothing.
#[cfg(windows)]
#[test]
fn repair_with_a_still_valid_kept_installer_reuses_it_without_checking_again() {
    let mut h = Harness::connected(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(windows)]
    leave_real_download(&dir, "0.9.0");
    #[cfg(not(windows))]
    leave_download(&dir);
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            crate::update::retry::AttemptRecord {
                attempt: 1,
                ok: false,
                class: crate::update::retry::ErrorClass::HashMismatch,
                message: "The download does not match the signed manifest (SHA-256), so it was refused and deleted."
                    .into(),
                version: "0.9.0".into(),
                at: 500.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "The download does not match the signed manifest (SHA-256), so it was refused and deleted.".into(),
        )),
    );
    let v = h.ctl.view().update.clone();
    assert_eq!(
        v.last_result,
        "The update to 0.9.0 failed because the download did not match its signature."
    );
    assert!(v.repair);
    rec(|r| {
        r.launch_fails = false;
        r.reqs.clear();
        r.launches.clear();
    });
    // A click a program made is ignored: Repair can start an installer.
    h.act(UiAction::RepairInstallation { injected: true });
    assert!(rec(|r| r.reqs.is_empty() && r.launches.is_empty()));
    h.act(UiAction::RepairInstallation { injected: false });
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Verify {
            current: env!("CARGO_PKG_VERSION").into(),
            local: h.local.clone()
        }),
        "the kept download is checked again, not downloaded again"
    );
    assert_eq!(h.ctl.view().update.phase, "verifying");
    let verified = Offer {
        path: Some(dir.join("Heffy-windows-x64.msi")),
        ..offer("0.9.0")
    };
    update(&mut h, UpdateMsg::Verified(Outcome::Verified(verified.clone())));
    assert_eq!(
        rec(|r| r.launches.clone()),
        vec![(h.local.clone(), Staged::of(&verified), true)],
        "the still valid kept MSI is reused and installed"
    );
    assert!(
        !rec(|r| r.reqs.iter().any(|q| matches!(q, UpdateReq::Check { .. }))),
        "no new update check after the kept MSI passed its checks"
    );
    assert_eq!(h.ctl.view().update.phase, "installing");
    assert!(h.ctl.quitting());
}

/// A tampered kept MSI fails the same verification before install: Repair
/// installation never starts the installer, removes the bad file and checks
/// for the update again.
#[cfg(windows)]
#[test]
fn repair_with_a_tampered_installer_never_installs_it_and_checks_again() {
    let mut h = Harness::connected(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_download(&dir);
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            crate::update::retry::AttemptRecord {
                attempt: 1,
                ok: false,
                class: crate::update::retry::ErrorClass::HashMismatch,
                message: "The download does not match the signed manifest (SHA-256), so it was refused and deleted."
                    .into(),
                version: "0.9.0".into(),
                at: 500.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "The download does not match the signed manifest (SHA-256), so it was refused and deleted.".into(),
        )),
    );
    // One byte changed in the kept file: the brain's verify says hash mismatch.
    let msi = dir.join("Heffy-windows-x64.msi");
    std::fs::write(&msi, b"abcX").unwrap();
    rec(|r| {
        r.launch_fails = false;
        r.reqs.clear();
        r.launches.clear();
    });
    h.act(UiAction::RepairInstallation { injected: false });
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Verify {
            current: env!("CARGO_PKG_VERSION").into(),
            local: h.local.clone()
        })
    );
    let msg = "The download does not match the signed manifest (SHA-256), so it was refused and deleted.";
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Verify,
            crate::update::retry::AttemptRecord {
                attempt: 1,
                ok: false,
                class: crate::update::retry::ErrorClass::HashMismatch,
                message: msg.into(),
                version: "0.9.0".into(),
                at: 510.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(&mut h, UpdateMsg::Verified(Outcome::Failed(msg.into())));
    assert!(rec(|r| r.launches.is_empty()), "a changed installer is never installed");
    assert!(
        rec(|r| matches!(r.reqs.last(), Some(UpdateReq::Check { .. }))),
        "after the tampered file fails, the update is checked again"
    );
    assert_eq!(h.ctl.view().update.phase, "checking");
    assert!(!msi.exists(), "the changed installer is removed");
    let v = h.ctl.view().update.clone();
    assert_eq!(
        v.last_result,
        "The update to 0.9.0 failed because the download did not match its signature."
    );
    assert!(!v.repair, "the repair is running again as a fresh check");
}

// ---- Fix round 1: native click, busy recheck, failed Ready, preflight,
// ---- missing attempts, elevated read, repair-transition capture ----

/// Repair can start the installer, so a message a program made (marked
/// injected, or a bare one the page did not attest) never verifies or starts
/// anything.
#[test]
fn a_repair_without_a_native_click_never_starts_the_installer() {
    let mut h = Harness::connected(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_download(&dir);
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            crate::update::retry::AttemptRecord {
                attempt: 1,
                ok: false,
                class: crate::update::retry::ErrorClass::HashMismatch,
                message: "The download does not match the signed manifest (SHA-256), so it was refused and deleted."
                    .into(),
                version: "0.9.0".into(),
                at: 500.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "The download does not match the signed manifest (SHA-256), so it was refused and deleted.".into(),
        )),
    );
    assert!(h.ctl.view().update.repair);
    rec(|r| {
        r.launch_fails = false;
        r.reqs.clear();
        r.launches.clear();
    });
    let bare: UiAction = serde_json::from_str(r#"{"type":"repair_installation"}"#).unwrap();
    assert_eq!(bare, UiAction::RepairInstallation { injected: true });
    h.act(bare);
    h.act(UiAction::RepairInstallation { injected: true });
    assert!(rec(|r| r.reqs.is_empty() && r.launches.is_empty()));
    assert_eq!(h.ctl.view().update.phase, "idle");
}

/// A voice task that starts while Repair is verifying asynchronously: when
/// verification ends the installer is not started, Heffy stays open, the
/// staged update and its declined marker stay, and the person is told why.
/// Once the task ends, Repair works again.
#[cfg(windows)]
#[test]
fn repair_verification_ending_during_a_task_waits_and_keeps_the_kept_update() {
    let mut h = Harness::connected(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_real_download(&dir, "0.9.0");
    std::fs::write(dir.join(crate::update::DECLINED_FILE), br#"{"version":"0.9.0"}"#).unwrap();
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            crate::update::retry::AttemptRecord {
                attempt: 1,
                ok: false,
                class: crate::update::retry::ErrorClass::HashMismatch,
                message: "The download does not match the signed manifest (SHA-256), so it was refused and deleted."
                    .into(),
                version: "0.9.0".into(),
                at: 500.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "The download does not match the signed manifest (SHA-256), so it was refused and deleted.".into(),
        )),
    );
    rec(|r| {
        r.launch_fails = false;
        r.reqs.clear();
        r.launches.clear();
    });
    h.act(UiAction::RepairInstallation { injected: false });
    assert_eq!(h.ctl.view().update.phase, "verifying");
    h.event(super::task(1, "active", "read the page"));
    assert!(h.ctl.busy());
    let verified = Offer {
        path: Some(dir.join("Heffy-windows-x64.msi")),
        ..offer("0.9.0")
    };
    update(&mut h, UpdateMsg::Verified(Outcome::Verified(verified.clone())));
    assert!(rec(|r| r.launches.is_empty()), "no installer while the task runs");
    assert!(!h.ctl.quitting(), "Heffy stays open during the task");
    let v = h.ctl.view().update.clone();
    assert_eq!(
        (v.phase.as_str(), v.version.as_str()),
        ("ready", "0.9.0"),
        "the staged update is preserved"
    );
    assert!(h.ctl.view().notices.iter().any(|n| n == crate::update::STOP_TASK_FIRST));
    assert!(
        dir.join(crate::update::DECLINED_FILE).exists(),
        "the decline marker is not cleared while the task runs"
    );
    assert!(
        dir.join("Heffy-windows-x64.msi").exists(),
        "the kept installer stays for after the task"
    );
    h.event(super::task(1, "done", "read the page"));
    assert!(!h.ctl.busy());
    rec(|r| {
        r.reqs.clear();
        r.launches.clear();
    });
    h.act(UiAction::RepairInstallation { injected: false });
    assert_eq!(h.ctl.view().update.phase, "verifying");
    update(&mut h, UpdateMsg::Verified(Outcome::Verified(verified)));
    assert_eq!(
        rec(|r| r.launches.clone()),
        vec![(h.local.clone(), Staged::of(&offer("0.9.0")), true)]
    );
    assert!(h.ctl.quitting());
}

/// Reopening after a failed install with the still valid retained installer:
/// startup verification puts it in Ready, the failed result stays shown and
/// Repair is offered there as the one recovery action (the UI hides Restart,
/// Check and Retry); pressing Repair verifies again and installs it.
#[cfg(windows)]
#[test]
fn reopening_with_a_failed_install_record_and_a_valid_kept_msi_offers_repair_as_the_one_recovery() {
    let mut h = harness_with(accepted());
    let at = 1_797_681_600.0;
    crate::update::retry::record_update_result_with(
        &h.local,
        &crate::update::retry::Attempt {
            stage: "install",
            attempt: 1,
            error_class: "uac_declined",
            ok: false,
            message: "The person declined Windows' permission prompt.".into(),
            current: "0.2.5".into(),
            version: "0.9.0".into(),
            started: at - 3.0,
            at,
        },
        &crate::update::retry::RecordMeta {
            reason: "declined".into(),
            verified_signature: true,
            verified_sha256: true,
            verified_size: true,
            reboot: false,
            declined: true,
        },
    )
    .unwrap();
    let dir = updates_dir(&h);
    leave_real_download(&dir, "0.9.0");
    std::fs::write(dir.join(crate::update::DECLINED_FILE), br#"{"version":"0.9.0"}"#).unwrap();
    rec(|r| {
        r.reqs.clear();
        r.launches.clear();
        r.launch_fails = false;
    });
    h.ctl.start();
    assert_eq!(h.ctl.view().update.phase, "verifying");
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Verify {
            current: env!("CARGO_PKG_VERSION").into(),
            local: h.local.clone()
        })
    );
    let verified = Offer {
        path: Some(dir.join("Heffy-windows-x64.msi")),
        ..offer("0.9.0")
    };
    update(&mut h, UpdateMsg::Verified(Outcome::Verified(verified.clone())));
    let v = h.ctl.view().update.clone();
    assert_eq!(v.phase, "ready");
    assert!(!v.last_result_ok, "the failed install result stays shown");
    assert!(
        v.last_result.contains("permission prompt was declined"),
        "{}",
        v.last_result
    );
    assert!(v.repair, "Repair is offered for a failed Ready record");
    rec(|r| {
        r.reqs.clear();
        r.launches.clear();
    });
    h.act(UiAction::RepairInstallation { injected: false });
    assert_eq!(h.ctl.view().update.phase, "verifying");
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Verify {
            current: env!("CARGO_PKG_VERSION").into(),
            local: h.local.clone()
        })
    );
    update(&mut h, UpdateMsg::Verified(Outcome::Verified(verified)));
    assert_eq!(
        rec(|r| r.launches.clone()),
        vec![(h.local.clone(), Staged::of(&offer("0.9.0")), true)]
    );
    assert!(h.ctl.quitting());
}

/// A repaired kept package whose own ProductVersion is not the signed
/// version fails the shared version preflight: nothing launches, the package
/// is removed and the update is checked again.
#[cfg(windows)]
#[test]
fn repair_with_a_wrong_package_version_checks_again_and_never_installs() {
    let mut h = Harness::connected(accepted());
    let dir = updates_dir(&h);
    leave_real_download(&dir, "0.9.1");
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            crate::update::retry::AttemptRecord {
                attempt: 1,
                ok: false,
                class: crate::update::retry::ErrorClass::HashMismatch,
                message: "The download does not match the signed manifest (SHA-256), so it was refused and deleted."
                    .into(),
                version: "0.9.0".into(),
                at: 500.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "The download does not match the signed manifest (SHA-256), so it was refused and deleted.".into(),
        )),
    );
    rec(|r| {
        r.launch_fails = false;
        r.reqs.clear();
        r.launches.clear();
    });
    h.act(UiAction::RepairInstallation { injected: false });
    let verified = Offer {
        path: Some(dir.join("Heffy-windows-x64.msi")),
        ..offer("0.9.0")
    };
    update(&mut h, UpdateMsg::Verified(Outcome::Verified(verified)));
    assert!(rec(|r| r.launches.is_empty()), "a wrong version package never installs");
    assert!(
        rec(|r| matches!(r.reqs.last(), Some(UpdateReq::Check { .. }))),
        "the update is checked again after the version preflight fails"
    );
    assert_eq!(h.ctl.view().update.phase, "checking");
    assert!(!dir.join("Heffy-windows-x64.msi").exists());
    assert!(!h.ctl.quitting());
}

/// The kept package passes the brain verification but fails the launch-time
/// integrity check: it is removed without launching and the update is
/// checked fresh (never left only as an error beside a deleted file).
#[cfg(windows)]
#[test]
fn repair_whose_launch_integrity_check_fails_checks_again() {
    let mut h = Harness::connected(accepted());
    let dir = updates_dir(&h);
    leave_real_download(&dir, "0.9.0");
    h.act(UiAction::CheckUpdates { injected: false });
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            crate::update::retry::AttemptRecord {
                attempt: 1,
                ok: false,
                class: crate::update::retry::ErrorClass::HashMismatch,
                message: "The download does not match the signed manifest (SHA-256), so it was refused and deleted."
                    .into(),
                version: "0.9.0".into(),
                at: 500.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(
        &mut h,
        UpdateMsg::Checked(Outcome::Failed(
            "The download does not match the signed manifest (SHA-256), so it was refused and deleted.".into(),
        )),
    );
    rec(|r| {
        r.launch_fails = true;
        r.reqs.clear();
        r.launches.clear();
    });
    h.act(UiAction::RepairInstallation { injected: false });
    let verified = Offer {
        path: Some(dir.join("Heffy-windows-x64.msi")),
        ..offer("0.9.0")
    };
    update(&mut h, UpdateMsg::Verified(Outcome::Verified(verified)));
    assert!(rec(|r| r.launches.is_empty()), "a failed launch check installs nothing");
    assert!(
        rec(|r| matches!(r.reqs.last(), Some(UpdateReq::Check { .. }))),
        "a retained package that fails launch validation goes to a fresh check"
    );
    assert_eq!(h.ctl.view().update.phase, "checking");
    assert!(!dir.join("Heffy-windows-x64.msi").exists());
    assert!(!h.ctl.quitting());
}

/// Worker failures that arrive without an Attempted event (the folder for
/// the download could not be opened, or the kept files could not be held
/// for verification) still write a terminal failure, so Settings shows it
/// and offers Repair; when an Attempted event did arrive, it stands and no
/// extra attempt is invented.
#[cfg(windows)]
#[test]
fn worker_failures_without_an_attempt_are_still_recorded() {
    let read_json = |h: &Harness| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(h.local.join(crate::update::retry::RESULT_FILE)).unwrap())
            .unwrap()
    };
    // Download: folder failure, no Attempted.
    let mut h = Harness::connected(accepted());
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    assert_eq!(h.ctl.view().update.phase, "downloading");
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Failed(
            "The updates folder is not a plain private folder of this account, so Heffy does not update from it."
                .into(),
        )),
    );
    let raw = read_json(&h);
    assert_eq!(raw["stage"], "download");
    assert_eq!(raw["ok"], false);
    assert_eq!(raw["attempt"], 1, "the missing attempt is recorded as the first");
    let v = h.ctl.view().update.clone();
    assert!(
        v.last_result.contains("updates folder"),
        "the terminal failure is the last result: {}",
        v.last_result
    );
    assert!(v.repair, "a terminal worker failure offers Repair");

    // Download: an Attempted event came first and stands.
    let mut h = Harness::connected(accepted());
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Download,
            crate::update::retry::AttemptRecord {
                attempt: 2,
                ok: false,
                class: crate::update::retry::ErrorClass::Offline,
                message: "Could not reach GitHub.".into(),
                version: "0.9.0".into(),
                at: 700.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Failed("Could not reach GitHub.".into())),
    );
    let raw = read_json(&h);
    assert_eq!(
        (
            raw["stage"].as_str(),
            raw["attempt"].as_u64(),
            raw["error_class"].as_str()
        ),
        (Some("download"), Some(2), Some("offline")),
        "the recorded attempt is not replaced by a second failure"
    );

    // Verify: holding the kept files fails before any attempt.
    let mut h = harness_with(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_download(&dir);
    h.ctl.start();
    assert_eq!(h.ctl.view().update.phase, "verifying");
    update(
        &mut h,
        UpdateMsg::Verified(Outcome::Failed(
            "The updates folder or the downloaded installer can be changed by other accounts, so it was not installed."
                .into(),
        )),
    );
    let raw = read_json(&h);
    assert_eq!(
        (raw["stage"].as_str(), raw["ok"].as_bool(), raw["attempt"].as_u64()),
        (Some("verify"), Some(false), Some(1))
    );
    let v = h.ctl.view().update.clone();
    assert!(
        v.last_result.contains("can be changed") || !v.last_result.is_empty(),
        "{}",
        v.last_result
    );
    assert!(v.repair, "a failed verification offers Repair");

    // Verify: the worker's own attempt stands when it reported one.
    let mut h = harness_with(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_download(&dir);
    h.ctl.start();
    update(
        &mut h,
        UpdateMsg::Attempted(
            crate::update::retry::Stage::Verify,
            crate::update::retry::AttemptRecord {
                attempt: 2,
                ok: false,
                class: crate::update::retry::ErrorClass::BadSignature,
                message: "The update is not signed by Heffy's update key, so it was refused.".into(),
                version: "0.9.0".into(),
                at: 710.0,
                verified_signature: false,
                verified_sha256: false,
                verified_size: false,
            },
        ),
    );
    update(
        &mut h,
        UpdateMsg::Verified(Outcome::Failed(
            "The update is not signed by Heffy's update key, so it was refused.".into(),
        )),
    );
    let raw = read_json(&h);
    assert_eq!(
        (
            raw["stage"].as_str(),
            raw["attempt"].as_u64(),
            raw["error_class"].as_str()
        ),
        (Some("verify"), Some(2), Some("bad_signature"))
    );
}

/// Missing-attempt download and verify failures are recorded and shown in
/// Settings even when the updates folder cannot be opened, so the result file
/// is written beside it instead of being lost.
#[cfg(windows)]
#[test]
fn missing_attempt_failures_are_shown_beside_an_unopenable_updates_folder() {
    let read_json = |h: &Harness| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(h.local.join(crate::update::retry::RESULT_FILE)).unwrap())
            .unwrap()
    };
    let break_folder = |h: &Harness| {
        let dir = updates_dir(h);
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, b"not a folder").unwrap();
    };
    // Download: the folder becomes unopenable after the stage started.
    let mut h = Harness::connected(accepted());
    h.act(UiAction::CheckUpdates { injected: false });
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.9.0"))));
    assert_eq!(h.ctl.view().update.phase, "downloading");
    break_folder(&h);
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Failed(
            "The updates folder is not a plain private folder of this account, so Heffy does not update from it."
                .into(),
        )),
    );
    let raw = read_json(&h);
    assert_eq!(
        (raw["stage"].as_str(), raw["ok"].as_bool(), raw["attempt"].as_u64()),
        (Some("download"), Some(false), Some(1))
    );
    let v = h.ctl.view().update.clone();
    assert!(
        v.last_result.contains("updates folder"),
        "the failed download is shown: {}",
        v.last_result
    );
    assert!(v.repair, "a terminal worker failure offers Repair");

    // Verify: the kept files are there, then the folder becomes unopenable
    // before the worker's failure arrives.
    let mut h = harness_with(accepted());
    let dir = updates_dir(&h);
    std::fs::create_dir_all(&dir).unwrap();
    leave_download(&dir);
    h.ctl.start();
    assert_eq!(h.ctl.view().update.phase, "verifying");
    break_folder(&h);
    update(
        &mut h,
        UpdateMsg::Verified(Outcome::Failed(
            "The updates folder or the downloaded installer can be changed by other accounts, so it was not installed."
                .into(),
        )),
    );
    let raw = read_json(&h);
    assert_eq!(
        (raw["stage"].as_str(), raw["ok"].as_bool(), raw["attempt"].as_u64()),
        (Some("verify"), Some(false), Some(1))
    );
    let v = h.ctl.view().update.clone();
    assert!(
        v.last_result.contains("updates folder"),
        "the failed verification is shown: {}",
        v.last_result
    );
    assert!(v.repair, "a failed verification offers Repair");
}

/// An elevated copy does not read (or show) the last result file at all.
#[test]
fn an_elevated_copy_does_not_read_the_last_result_file() {
    let mut h = harness_with(accepted());
    crate::update::retry::record_update_result_with(
        &h.local,
        &crate::update::retry::Attempt {
            stage: "install",
            attempt: 1,
            error_class: "hash_mismatch",
            ok: false,
            message: "The downloaded installer no longer matches the signed manifest, so it was not installed.".into(),
            current: "0.2.5".into(),
            version: "0.9.0".into(),
            started: 10.0,
            at: 12.0,
        },
        &crate::update::retry::RecordMeta {
            reason: "hash_mismatch".into(),
            verified_signature: false,
            verified_sha256: false,
            verified_size: false,
            reboot: false,
            declined: false,
        },
    )
    .unwrap();
    rec(|r| r.elevated = true);
    h.ctl.start();
    let v = h.ctl.view().update.clone();
    assert!(v.admin);
    assert!(
        v.last_result.is_empty(),
        "an elevated copy reads no result: {}",
        v.last_result
    );
    assert!(!v.repair);
}

/// Drives the whole Repair transition from a failed result: Repair verifies
/// the tampered kept installer, refuses it, checks fresh, downloads and
/// verifies 0.2.6, and after the installer finishes the last result is the
/// updated sentence with no Repair button. With HEFFY_L7_CAPTURE_DIR set the
/// real UpdateView before and after Repair is written there for the
/// screenshots, so the after-Repair screen is captured from this test.
#[cfg(windows)]
#[test]
fn repair_transition_after_a_tampered_kept_installer_ends_updated_and_captures_the_view() {
    let at = 1_797_681_600.0; // 19 Dec 2026, 12:00 UTC
    let capture = std::env::var_os("HEFFY_L7_CAPTURE_DIR").map(PathBuf::from);
    let snap = |name: &str, v: &crate::contracts::UpdateView| {
        if let Some(d) = &capture {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join(format!("{name}.json")), serde_json::to_vec_pretty(v).unwrap()).unwrap();
        }
    };
    let mut h = harness_with(Settings {
        update_auto: Some(true),
        ..accepted()
    });
    crate::update::retry::record_update_result_with(
        &h.local,
        &crate::update::retry::Attempt {
            stage: "install",
            attempt: 1,
            error_class: "hash_mismatch",
            ok: false,
            message: "The downloaded installer no longer matches the signed manifest, so it was not installed.".into(),
            current: "0.2.5".into(),
            version: "0.2.6".into(),
            started: at - 60.0,
            at: at - 60.0,
        },
        &crate::update::retry::RecordMeta {
            reason: "hash_mismatch".into(),
            verified_signature: false,
            verified_sha256: false,
            verified_size: false,
            reboot: false,
            declined: false,
        },
    )
    .unwrap();
    if let Ok(Some(f)) = crate::update::Folder::open(&h.local, true) {
        crate::update::write_last_check(&f, at - 60.0);
    }
    rec(|r| {
        r.reqs.clear();
        r.launches.clear();
        r.launch_fails = false;
    });
    h.ctl.start();
    let before = h.ctl.view().update.clone();
    assert_eq!(before.phase, "idle");
    assert_eq!(
        before.last_result,
        "The update to 0.2.6 failed because the download did not match its signature."
    );
    assert!(!before.last_result_ok && before.repair);
    snap("settings-last-update-failed-repair", &before);
    // The kept files are tampered with: Repair's verification refuses them.
    let dir = updates_dir(&h);
    std::fs::write(dir.join("Heffy-windows-x64.msi"), b"abcd").unwrap();
    std::fs::write(dir.join(crate::update::MANIFEST), br#"{"version":"0.2.6"}"#).unwrap();
    std::fs::write(dir.join(crate::update::SIGNATURE), b"sig").unwrap();
    rec(|r| r.reqs.clear());
    h.act(UiAction::RepairInstallation { injected: false });
    assert_eq!(
        rec(|r| r.reqs.last().cloned()),
        Some(UpdateReq::Verify {
            current: env!("CARGO_PKG_VERSION").into(),
            local: h.local.clone()
        })
    );
    update(
        &mut h,
        UpdateMsg::Verified(Outcome::Failed(
            "The installer does not match the signed manifest, so it was not installed.".into(),
        )),
    );
    assert_eq!(
        h.ctl.view().update.phase,
        "checking",
        "Repair checks fresh after refusing the tampered file"
    );
    assert!(
        rec(|r| matches!(r.reqs.last(), Some(UpdateReq::Check { .. }))),
        "a fresh update check follows the refused kept installer"
    );
    assert!(!dir.join("Heffy-windows-x64.msi").exists());
    // The fresh check finds 0.2.6, downloads and verifies it.
    update(&mut h, UpdateMsg::Checked(Outcome::Available(offer("0.2.6"))));
    assert_eq!(h.ctl.view().update.phase, "downloading");
    std::fs::write(dir.join("Heffy-windows-x64.msi"), b"abcd").unwrap();
    std::fs::write(dir.join(crate::update::MANIFEST), br#"{"version":"0.2.6"}"#).unwrap();
    std::fs::write(dir.join(crate::update::SIGNATURE), b"sig").unwrap();
    update(
        &mut h,
        UpdateMsg::Downloaded(Outcome::Downloaded(Offer {
            path: Some(dir.join("Heffy-windows-x64.msi")),
            ..offer("0.2.6")
        })),
    );
    assert_eq!(h.ctl.view().update.phase, "ready");
    // The waiter ran and installed it: its success record replaces the old one.
    crate::update::retry::record_update_result_with(
        &h.local,
        &crate::update::retry::Attempt {
            stage: "install",
            attempt: 1,
            error_class: "",
            ok: true,
            message: "msiexec finished with 0.".into(),
            current: "0.2.5".into(),
            version: "0.2.6".into(),
            started: at - 2.0,
            at,
        },
        &crate::update::retry::RecordMeta {
            reason: "updated".into(),
            verified_signature: true,
            verified_sha256: true,
            verified_size: true,
            reboot: false,
            declined: false,
        },
    )
    .unwrap();
    {
        let f = crate::update::Folder::open(&h.local, false).unwrap().unwrap();
        f.clean(&[]);
    }
    let (settings_dir, shared) = (h.dir.clone(), h.rec.clone());
    drop(h);
    let mut again = super::harness_at(settings_dir, shared);
    again.ctl.start();
    let after = again.ctl.view().update.clone();
    assert_eq!(after.phase, "idle");
    assert_eq!(after.last_result, "Updated from 0.2.5 to 0.2.6 on 19 Dec.");
    assert!(after.last_result_ok);
    assert!(!after.repair, "after the update finishes there is no Repair button");
    snap("settings-last-update-after-repair", &after);
}
