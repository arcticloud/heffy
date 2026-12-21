//! "Export diagnostics" (Settings > About, issue #6): the controller's
//! part. One click starts the port's dialog and export; the port's report
//! is what the page shows (`AppView.diag`). No question, no network, no
//! key: the bundle is written where the person chose, on this computer.

use super::{Controller, applog::log};
use crate::contracts::DiagView;
use crate::diag_export;

impl Controller {
    /// The Settings > About action: one click, one zip, no question.
    pub(super) fn on_diag_action(&mut self) {
        // One at a time: a second click while the dialog or the export
        // runs is dropped (the page keeps the button busy anyway).
        if matches!(self.view.diag.phase.as_str(), "choosing" | "exporting") {
            log("diag: one export is already running");
            return;
        }
        self.view.diag = DiagView {
            phase: "exporting".into(),
            ..DiagView::default()
        };
        let facts = diag_export::app_facts(
            &self.view.version,
            crate::update::installed_here(),
            Some(&self.view.update),
        );
        self.ports.diag.export(facts);
        log("diag: export asked");
    }

    /// The port's report: where the zip was saved (or why not). The saved
    /// path and the user-facing error stay in About (`AppView.diag`); the
    /// app log gets only a fixed outcome code, never a path or helper text.
    pub(super) fn on_diag_done(&mut self, d: diag_export::DiagDone) {
        log(&format!("diag: {}", outcome_code(&d)));
        match (&d.path, &d.error) {
            (Some(p), _) => {
                self.view.diag = DiagView {
                    phase: "saved".into(),
                    path: p.to_string_lossy().into_owned(),
                    error: String::new(),
                };
            }
            (None, Some(e)) => {
                self.view.diag = DiagView {
                    phase: "error".into(),
                    path: String::new(),
                    error: e.clone(),
                };
            }
            // The person closed the Save-as dialog: nothing happened.
            (None, None) => {
                self.view.diag = DiagView {
                    phase: "idle".into(),
                    ..DiagView::default()
                }
            }
        }
    }
}

/// Fixed outcome words for `app.log` (a later diagnostics bundle includes
/// it): never the chosen path or the raw helper error.
pub(super) fn outcome_code(d: &diag_export::DiagDone) -> &'static str {
    match (&d.path, &d.error) {
        (Some(_), _) => "saved",
        (None, Some(_)) => "failed",
        (None, None) => "cancelled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diag_log_lines_are_fixed_outcome_codes() {
        let saved = diag_export::DiagDone {
            path: Some(std::path::PathBuf::from(
                r"C:\Users\me\Downloads\heffy-diagnostics-secret-name.zip",
            )),
            error: None,
        };
        let failed = diag_export::DiagDone {
            path: None,
            error: Some("Heffy's export stopped: C:\\Users\\me\\private\\notes.txt".into()),
        };
        assert_eq!(outcome_code(&saved), "saved");
        assert_eq!(outcome_code(&failed), "failed");
        assert_eq!(outcome_code(&diag_export::DiagDone::default()), "cancelled");
        for d in [&saved, &failed, &diag_export::DiagDone::default()] {
            let line = format!("diag: {}", outcome_code(d));
            assert!(
                !line.contains("Users") && !line.contains("secret") && !line.contains("notes"),
                "{line}"
            );
        }
    }
}
