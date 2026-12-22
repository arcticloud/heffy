//! The settings schema version, its migration chain and the start-up
//! decision over both settings documents (issue 7).
//!
//! Every settings document — `settings.json` and the safety copy in
//! Credential Manager — carries a `schema_version`. A document without the
//! field, or with the 0 an unstamped write leaves, is version 1: everything
//! before 0.2.6. Both raw documents are read before anything is repaired or
//! written. A profile from a version newer than this build is never
//! rewritten or repaired: its known protected fields are used read-only for
//! the session and no start-up question appears. A corrupted copy is left as
//! it is and still asks.
//!
//! Migration steps are pure functions on the settings documents: they never
//! write anything and never touch Credential Manager. The migrated documents
//! are saved once after all steps through the normal settings save path. A
//! step only changes what the schema changed: it never lowers a safety
//! setting and never writes a key.

use crate::contracts::Settings;
use crate::seal::{Start, Stored, Why};
use serde_json::Value;
use std::path::Path;

/// The schema this build writes: one more than the steps the chain has.
pub const CURRENT: u32 = 1 + STEPS.len() as u32;

/// A step: turns a document of version `i + 1` into `i + 2`, changing only
/// the fields the schema changed.
type Step = fn(&mut Settings);

/// The chain, in order. Step 1 (everything before 0.2.6 → 0.2.6) is the
/// acting default of 0.2.5: [`crate::seal::acting_default`]. Step 2
/// (0.2.6 schema 2 → 3) adds opt-in crash reports, off for every profile
/// that existed before them. Step 3 (0.2.7, schema 3 → 4) moves the
/// companion to the corner. Step 4 (0.2.8, schema 4 → 5) moves the old
/// default Live model to the faster one. A later schema appends its step
/// here; [`CURRENT`] follows.
const STEPS: &[Step] = &[
    step_acting_default,
    step_crash_reports_off,
    step_companion_corner,
    step_live_model_faster,
];
/// The schema whose step moved the companion to the corner. The protected copy
/// has no field for it, so a stale file needs the step once more.
const CORNER_SCHEMA: u32 = 4;

fn step_acting_default(s: &mut Settings) {
    if let Some(moved) = crate::seal::acting_default(s) {
        *s = moved;
    }
}

/// 0.2.6 crash reports (issue #16, ADR 0003): a new optional field, off for
/// every profile that migrates. It never turns anything on.
fn step_crash_reports_off(s: &mut Settings) {
    s.crash_reports = false;
}

fn step_companion_corner(s: &mut Settings) {
    s.follow_cursor = false;
}

/// 0.2.8 Live model: the faster Gemini Live model is the default now. A
/// profile that still holds exactly the old default moves to it; any other
/// value (a choice of the person, OpenAI Realtime, "off") stays. If the
/// faster model cannot connect the brain falls back to the old one by itself.
fn step_live_model_faster(s: &mut Settings) {
    if s.live_provider == "gemini-live:gemini-4-live" {
        s.live_provider = "gemini-live:gemini-live-1".into();
    }
}

/// The schema version of a raw document (the file's JSON or the protected
/// copy's JSON): its `schema_version` field. No field — or the 0 a write
/// before the chain ran leaves — is version 1.
pub fn version_of(raw: &Value) -> u32 {
    match raw.get("schema_version").and_then(Value::as_u64) {
        None | Some(0) => 1,
        Some(v) => u32::try_from(v).unwrap_or(u32::MAX),
    }
}

/// Whether any document is from a version this build does not know: the
/// chain then runs nothing and writes nothing.
#[allow(dead_code)]
pub fn future(file_raw: Option<&Value>, seal_raw: Option<&Value>) -> bool {
    [file_raw, seal_raw]
        .into_iter()
        .flatten()
        .any(|raw| version_of(raw) > CURRENT)
}

/// What the start of the app does with the settings schema.
#[derive(Clone, Debug, PartialEq)]
pub struct Migration {
    /// The settings after the chain ran. None: nothing to run (the profile
    /// is at the current schema, or a document is from a newer one).
    pub settings: Option<Settings>,
    /// The schema versions the steps brought the profile through.
    pub ran: Vec<u32>,
    /// A document is newer than this build: nothing ran, nothing was
    /// written, and `version` is the newest version seen.
    pub future: bool,
    /// The profile's schema version as the chain saw it.
    pub version: u32,
}

/// The chain at the start of the app. `settings` is what the controller
/// would run with: the protected copy's values over the file's, so the
/// steps decide on the values the copy vouches for. The chain runs only
/// while the profile is below [`CURRENT`], and a restart does not run a
/// step again: the stamped documents say the chain was here.
#[allow(dead_code)]
pub fn at_start(settings: &Settings, file_raw: Option<&Value>, seal_raw: Option<&Value>) -> Migration {
    if future(file_raw, seal_raw) {
        let version = [file_raw, seal_raw]
            .into_iter()
            .flatten()
            .map(version_of)
            .max()
            .unwrap_or(CURRENT);
        return Migration {
            settings: None,
            ran: Vec::new(),
            future: true,
            version,
        };
    }
    let file_version = file_raw.map(version_of);
    let seal_version = seal_raw.map_or(1, version_of);
    at_versions(settings, file_version, seal_version)
}

/// The chain for the two documents' schema versions. `file_version` is None
/// when there is no settings file. Pure: it returns the settings the
/// documents should hold; the caller saves them once through the normal
/// settings save path.
pub fn at_versions(settings: &Settings, file_version: Option<u32>, seal_version: u32) -> Migration {
    if seal_version > CURRENT || file_version.is_some_and(|v| v > CURRENT) {
        let version = [file_version, Some(seal_version)]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or(CURRENT);
        return Migration {
            settings: None,
            ran: Vec::new(),
            future: true,
            version,
        };
    }
    // The protected copy decides the profile's version when it was read;
    // the chain only runs for a profile whose copy was readable, which the
    // caller guards.
    let mut s = settings.clone();
    let mut ran = Vec::new();
    for (i, step) in STEPS.iter().enumerate() {
        // Step `i` turns version `i + 1` into `i + 2`.
        if (i as u32 + 1) < seal_version {
            continue;
        }
        // 0.2.5's one-off wrote its flag but no stamp (an older copy of this
        // very file): the step already ran. Skip it, but stamp the documents.
        if i == 0 && seal_version <= 1 && settings.acting_default {
            continue;
        }
        step(&mut s);
        ran.push(i as u32 + 2);
    }
    let needs_stamp = seal_version < CURRENT || file_version.is_some_and(|v| v < CURRENT) || !ran.is_empty();
    if !needs_stamp {
        return Migration {
            settings: None,
            ran,
            future: false,
            version: seal_version,
        };
    }
    s.schema_version = CURRENT;
    Migration {
        settings: Some(s),
        ran,
        future: false,
        version: seal_version,
    }
}

/// What the start of the app decided about both settings documents.
#[derive(Clone, Debug, PartialEq)]
pub struct Boot {
    /// The settings this session runs with.
    pub settings: Settings,
    /// The start-up question ("keep the values from your settings file?"):
    /// the file's settings and why Heffy asks. None: no question.
    pub ask: Option<(Settings, Why)>,
    /// The notice when the file was changed outside Heffy and the stored
    /// values were kept.
    pub notice: Option<String>,
    /// A document is from a newer schema: both documents are kept as they
    /// are for the whole session (no write, no repair, no question).
    pub read_only: bool,
}

/// The start-up settings check, called once by the controller before it
/// reads the settings. Reads both documents as raw JSON first, decides the
/// schema state before any repair or write, and saves through
/// `safety_write` and the settings file only when something changed.
pub fn boot(data_dir: &Path, stored: Stored, safety_write: &mut dyn FnMut(&Settings) -> Result<(), String>) -> Boot {
    let machine = crate::autostart::installed_machine_transfer();
    let had_protected_copy = matches!(stored, Stored::Found(_));
    let legacy = if had_protected_copy || machine.is_some() {
        None
    } else {
        crate::autostart::installed_choice()
    };
    boot_with(
        data_dir,
        stored,
        machine.as_ref(),
        legacy,
        safety_write,
        &mut |dir, s| crate::settings::save_to(dir, s),
    )
}

/// The same start-up decision with the installer record and the two write
/// ports passed in, so tests can exercise a pending installer transfer and
/// a failed file write without the real registry.
pub fn boot_with(
    data_dir: &Path,
    stored: Stored,
    machine: Option<&crate::autostart::MachineTransfer>,
    legacy_choice: Option<bool>,
    safety_write: &mut dyn FnMut(&Settings) -> Result<(), String>,
    file_write: &mut dyn FnMut(&Path, &Settings) -> Result<(), String>,
) -> Boot {
    use crate::controller::applog::{kind, log};
    let seal_value: Option<Value> = match &stored {
        Stored::Found(json) => serde_json::from_str::<Value>(json).ok(),
        _ => None,
    };
    // The future-seal check comes before the file is read and repaired: a
    // malformed file next to a newer protected copy is left as it is for
    // the read-only session, not renamed to `settings.json.bad`.
    let future_seal = seal_value.as_ref().is_some_and(|raw| version_of(raw) > CURRENT);
    let (file_settings, file_raw, exists) = crate::settings::load_start(data_dir, future_seal);
    let file_version = file_raw.as_ref().map(version_of);
    let seal_version = seal_value.as_ref().map(version_of);
    let had_protected_copy = matches!(stored, Stored::Found(_));

    // A document from a newer schema: use the known protected fields,
    // read-only for the session; never rewrite, never repair, no question.
    let future_version = [file_version, seal_version]
        .into_iter()
        .flatten()
        .filter(|v| *v > CURRENT)
        .max();
    if let Some(version) = future_version {
        log(&format!(
            "settings: schema version {} is newer than this build ({}); Heffy runs with the protected copy's values and changed nothing",
            version, CURRENT
        ));
        return match crate::seal::start(&file_settings, exists, stored) {
            Start::Use { mut settings, .. } => {
                settings.schema_version = version;
                Boot {
                    settings,
                    ask: None,
                    notice: None,
                    read_only: true,
                }
            }
            Start::Ask { running, file, why } => {
                log(match why {
                    Why::Missing => "settings: no protected copy; asking",
                    Why::Unreadable(_) => "settings: the protected copy could not be read; asking",
                });
                Boot {
                    settings: running,
                    ask: Some((file, why)),
                    notice: None,
                    read_only: true,
                }
            }
        };
    }

    let file_ver = file_version.unwrap_or(1);
    let seal_ver = seal_version.unwrap_or(1);
    let sealed_readable = matches!(&stored, Stored::Found(json) if crate::seal::decode_copy(json).is_ok());
    // The protected copy is at a newer known schema than the file (a save
    // of the file failed after the copy committed): repair only the file
    // from the committed copy, with no tamper notice and no copy rewrite.
    let stale = sealed_readable && exists && file_raw.is_some() && seal_ver > file_ver;

    let mut notice = None;
    let mut settings;
    let mut start_write = false;
    let mut start_file_due = false;
    if stale {
        let Stored::Found(json) = &stored else {
            unreachable!("a readable protected copy is stored");
        };
        let safety = crate::seal::decode_copy(json).expect("a readable protected copy");
        settings = safety.apply(&file_settings);
        if file_ver < CORNER_SCHEMA && seal_ver >= CORNER_SCHEMA {
            // The stamp committed before the file. Reapply the cosmetic
            // change, which has no field in the protected copy.
            step_companion_corner(&mut settings);
        }
    } else {
        match crate::seal::start(&file_settings, exists, stored) {
            Start::Use {
                settings: start_settings,
                write,
                notice: n,
            } => {
                settings = start_settings;
                start_write = write;
                start_file_due = write && exists;
                if let Some(n) = n {
                    log("settings: the file was changed outside the app; the stored values were kept");
                    notice = Some(n);
                }
            }
            Start::Ask { running, file, why } => {
                log(match why {
                    Why::Missing => "settings: no protected copy; asking",
                    Why::Unreadable(_) => "settings: the protected copy could not be read; asking",
                });
                return Boot {
                    settings: running,
                    ask: Some((file, why)),
                    notice: None,
                    read_only: false,
                };
            }
        }
    }

    // The installer's sign-in choice: sealed in the protected copy, applied
    // once when a new confirmed stamp arrives.
    let mut transfer_write = false;
    if let Some(t) = crate::autostart::trusted_installer_transfer(
        had_protected_copy,
        settings.installer_stamp.as_deref(),
        machine.map(|m| (m.on, m.stamp.as_str(), m.confirmed)),
        legacy_choice,
    ) {
        let changed = t.apply && settings.launch_at_login != t.on;
        let stamp_changed = settings.installer_stamp != t.stamp;
        if changed || stamp_changed {
            if t.apply {
                settings.launch_at_login = t.on;
            }
            settings.installer_stamp = t.stamp;
            if changed {
                log("settings: the installer's sign-in choice was applied");
            } else if !t.apply && stamp_changed {
                log("settings: an unconfirmed installer choice kept the sealed sign-in setting");
            }
            transfer_write = true;
        }
    }

    // The schema chain runs over the protected copy's values, once, after
    // the start checks and the installer choice. The steps are pure.
    let before_migration = settings.clone();
    let migrated_settings = if sealed_readable {
        let file_version_for_chain = if stale { Some(seal_ver) } else { file_version };
        at_versions(&settings, file_version_for_chain, seal_ver).settings
    } else {
        None
    };
    let migrated = migrated_settings.is_some();
    let mut migration_log = None;
    if let Some(m) = migrated_settings {
        if m.mode != settings.mode {
            migration_log = Some("settings: Heffy acts by default now: the mode moved to Drive");
        }
        settings = m;
    }

    // Save once through the normal settings save path, after all steps.
    let safety_due = start_write || transfer_write || migrated;
    let mut committed = true;
    if safety_due {
        match safety_write(&settings) {
            Ok(()) => {
                if start_write {
                    log("settings: protected copy written");
                }
            }
            Err(e) => {
                log(&format!("settings: the protected copy was not written: {}", kind(&e)));
                committed = false;
            }
        }
    }
    if let Some(line) = migration_log {
        log(line);
    }
    if committed && migrated {
        log(&format!(
            "settings: the settings schema was migrated to version {}",
            CURRENT
        ));
    }
    if stale && !migrated && !transfer_write && !start_write {
        log("settings: the settings file was older than the protected copy and was written again from it");
    }
    let mut file_due = start_file_due || transfer_write || (migrated && exists && committed) || stale;
    if !committed {
        if migrated {
            // The migration does not commit without the protected copy.
            settings = before_migration;
        }
        file_due = start_file_due || transfer_write || stale;
    }
    if file_due {
        if let Err(e) = file_write(data_dir, &settings) {
            log(&format!("settings: {e}"));
        }
    }
    Boot {
        settings,
        ask: None,
        notice,
        read_only: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_document_without_the_stamp_is_version_one() {
        assert_eq!(version_of(&json!({})), 1);
        assert_eq!(version_of(&json!({"mode": "background"})), 1);
        assert_eq!(version_of(&json!({"schema_version": 0})), 1, "0 is an unstamped write");
        assert_eq!(version_of(&json!({"schema_version": 1})), 1);
        assert_eq!(version_of(&json!({"schema_version": 2})), 2);
        assert_eq!(version_of(&json!({"schema_version": 99})), 99);
    }

    #[test]
    fn a_version_one_profile_runs_the_chain_once_and_the_restart_runs_nothing() {
        let v1 = json!({"mode": "dry-run"});
        let s = Settings::default();
        let first = at_start(&s, Some(&v1), Some(&v1));
        assert_eq!(first.ran, vec![2, 3, 4, CURRENT]);
        let done = first.settings.as_ref().unwrap();
        assert_eq!(done.schema_version, CURRENT);
        assert!(!done.crash_reports, "crash reports stay off after migration");
        // The stamped documents: the second run is a no-op.
        let stamped = json!({"schema_version": CURRENT});
        let second = at_start(&s, Some(&stamped), Some(&stamped));
        assert_eq!(
            second,
            Migration {
                settings: None,
                ran: Vec::new(),
                future: false,
                version: CURRENT
            }
        );
    }

    #[test]
    fn a_profile_025_already_moved_skips_the_step_but_is_stamped() {
        // 0.2.5's one-off wrote its flag but no stamp (an older copy of
        // this very file): the step must not run again, and the documents
        // still get their schema stamp.
        let v1 = json!({"schema_version": 0});
        let s = Settings {
            acting_default: true,
            ..Default::default()
        };
        let first = at_start(&s, Some(&v1), Some(&v1));
        assert_eq!(first.ran, vec![3, 4, CURRENT], "every step after the first ran");
        let after = first.settings.expect("stamped");
        assert_eq!(after.schema_version, CURRENT);
        assert_eq!(after.mode, s.mode, "no value changed");
        assert!(!after.crash_reports);
        // The stamped documents: the next run is a no-op.
        let stamped = json!({"schema_version": CURRENT});
        assert_eq!(at_start(&after, Some(&stamped), Some(&stamped)).settings, None);
    }

    #[test]
    fn migration_from_schema_two_turns_crash_reports_off_whatever_was_asked() {
        // Even a settings document that asked for crash reports is turned
        // off when an older protected copy migrates: opt-in only.
        let mut s = Settings {
            crash_reports: true,
            ..Settings::default()
        };
        s.acting_default = true;
        let v2 = json!({"schema_version": 2, "crash_reports": true});
        let m = at_start(&s, Some(&v2), Some(&v2));
        assert_eq!(m.ran, vec![3, 4, CURRENT], "steps 3 to 5 ran");
        let after = m.settings.expect("migrated and stamped");
        assert_eq!(after.schema_version, CURRENT);
        assert!(!after.crash_reports, "off after migration");
        // A current profile that chose on keeps it: the chain does not run.
        let stamped = json!({"schema_version": CURRENT, "crash_reports": true});
        let on = Settings {
            crash_reports: true,
            schema_version: CURRENT,
            ..Settings::default()
        };
        let again = at_start(&on, Some(&stamped), Some(&stamped));
        assert_eq!(again.settings, None);
        assert_eq!(again.ran, Vec::<u32>::new());
        // A fresh install is off too.
        assert!(!Settings::new_install().crash_reports);
    }

    #[test]
    fn a_future_version_runs_nothing() {
        let v99 = json!({"schema_version": 99});
        let m = at_start(&Settings::default(), Some(&v99), Some(&v99));
        assert!(m.future && m.settings.is_none() && m.ran.is_empty());
        // The chain never downgrades a stamp, whatever the other document says.
        assert!(future(Some(&v99), None) && future(None, Some(&v99)));
    }

    #[test]
    fn the_old_default_live_model_moves_to_the_faster_one_and_any_choice_stays() {
        // A profile of 0.2.7 (schema 4) that holds the old default is moved
        // once and stamped.
        let v4 = json!({"schema_version": 4});
        let old = Settings {
            live_provider: "gemini-live:gemini-4-live".into(),
            ..Settings::default()
        };
        let m = at_start(&old, Some(&v4), Some(&v4));
        assert_eq!(m.ran, vec![CURRENT], "only the Live step ran");
        let after = m.settings.expect("migrated and stamped");
        assert_eq!(after.schema_version, CURRENT);
        assert_eq!(after.live_provider, "gemini-live:gemini-live-1");
        // Any other value is somebody's choice, or "off", and stays.
        for keep in [
            "openai-realtime:gpt-realtime",
            "gemini-duplex:gemini-live-duplex-1",
            "gemini-live:gemini-live-1",
            "gemini-live:some-other-model",
            "",
        ] {
            let s = Settings {
                live_provider: keep.into(),
                ..Settings::default()
            };
            let after = at_start(&s, Some(&v4), Some(&v4)).settings.expect("stamped");
            assert_eq!(after.live_provider, keep, "{keep:?} is kept");
        }
        // A profile already at the current schema is not touched again: a
        // person who picks the older model afterwards keeps it.
        let stamped = json!({"schema_version": CURRENT});
        let picked = Settings {
            live_provider: "gemini-live:gemini-4-live".into(),
            schema_version: CURRENT,
            ..Settings::default()
        };
        assert_eq!(at_start(&picked, Some(&stamped), Some(&stamped)).settings, None);
    }

    #[test]
    fn a_new_install_starts_on_the_faster_live_model() {
        assert_eq!(Settings::default().live_provider, "gemini-live:gemini-live-1");
        assert_eq!(Settings::new_install().live_provider, "gemini-live:gemini-live-1");
    }
}
