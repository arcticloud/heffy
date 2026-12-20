//! Disclosure before the first frame of a real run, as the Mac app's
//! disclosure screen (`Disclosure.Consent`): the user sees who receives the
//! screen, text and audio before anything is captured, with no question to
//! answer. The set is kept per recipients in `~/.heffy/client-consent.json`:
//! a run whose recipients were all disclosed before prints an earlier-run
//! line, a new one (another model, a hosted safety check) prints the
//! disclosure again naming what is new. Everything staying on this computer
//! sends nothing off it and prints nothing new.
//!
//! `--fake` runs send the fixture frame, never this computer's screen, and do
//! not ask.

use std::collections::BTreeSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file the accepted recipients live in, under `~/.heffy`.
pub const FILE: &str = "client-consent.json";

/// Shows the question and reads the answer; None when no one can answer.
pub type Ask = Box<dyn FnMut(&str) -> Option<String>>;

/// Names the recipients and discloses them, once per recipient set.
pub struct Gate {
    /// Where the disclosed set is kept. None: nothing is remembered (no home).
    path: Option<PathBuf>,
    /// `--yes`: the user accepted on the command line.
    yes: bool,
    /// Kept for the callers that still pass one; the gate now discloses and
    /// never asks.
    #[allow(dead_code)]
    ask: Ask,
    /// What is shared and how to stop, printed with the disclosure.
    sharing: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Stored {
    accepted: BTreeSet<String>,
}

impl Gate {
    pub fn new(path: Option<PathBuf>, yes: bool, ask: Ask) -> Self {
        Gate {
            path,
            yes,
            ask,
            sharing: None,
        }
    }

    /// Print `line` (what is shared, how to stop) after the disclosure, not
    /// before it.
    pub fn sharing(mut self, line: String) -> Self {
        self.sharing = Some(line);
        self
    }

    /// The gate of a real run in a terminal: `~/.heffy/client-consent.json`,
    /// the question on stderr and the answer from stdin.
    pub fn terminal(yes: bool) -> Self {
        Gate::new(default_path(), yes, Box::new(ask_terminal))
    }

    /// The recipients accepted so far; None before the first yes.
    fn accepted(&self) -> Option<BTreeSet<String>> {
        let text = std::fs::read_to_string(self.path.as_ref()?).ok()?;
        serde_json::from_str::<Stored>(&text).ok().map(|s| s.accepted)
    }

    fn remember(&self, accepted: BTreeSet<String>) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        if let Some(dir) = path.parent() {
            create_private_dir(dir).map_err(|e| format!("cannot keep the consent in {}: {e}", dir.display()))?;
        }
        let text = serde_json::to_string_pretty(&Stored { accepted }).expect("a set of strings serializes");
        std::fs::write(path, text).map_err(|e| format!("cannot keep the consent in {}: {e}", path.display()))
    }

    /// Ok once every name in `recipients` has been disclosed (now or on an
    /// earlier run); the first run with a new set prints the disclosure and
    /// remembers it, and never asks or waits for an answer. `output` gets the
    /// disclosure line or the earlier-run line.
    pub fn check(&mut self, recipients: &[String], output: &mut dyn FnMut(String)) -> Result<(), String> {
        // Nothing leaves this computer: there is nobody to disclose to
        // (rule zero: a fully local request runs with zero questions).
        if recipients.is_empty() {
            output_sharing(&self.sharing, output);
            return Ok(());
        }
        let before = self.accepted();
        let new: Vec<&String> = recipients
            .iter()
            .filter(|r| !before.as_ref().is_some_and(|a| a.contains(*r)))
            .collect();
        if before.is_some() && new.is_empty() {
            output("consent: accepted on an earlier run for these recipients".into());
            output_sharing(&self.sharing, output);
            return Ok(());
        }
        let whom = recipients.join(", ");
        if self.yes {
            output(format!("consent: accepted with --yes for {whom}"));
        } else {
            let changed = if before.is_some() {
                let names: Vec<&str> = new.iter().map(|s| s.as_str()).collect();
                format!(
                    " The recipients changed since you last accepted: {} is new.",
                    names.join(", ")
                )
            } else {
                String::new()
            };
            output(format!(
                "Heffy sends your screen, the text you type and the text of the app you use to {whom}, \
                 while this run lasts.{changed} Stop with Ctrl+C; local models keep everything on this computer."
            ));
        }
        let mut accepted = before.unwrap_or_default();
        accepted.extend(recipients.iter().cloned());
        self.remember(accepted)?;
        output_sharing(&self.sharing, output);
        Ok(())
    }
}

fn output_sharing(sharing: &Option<String>, output: &mut dyn FnMut(String)) {
    if let Some(line) = sharing {
        output(line.clone());
    }
}

/// `~/.heffy/client-consent.json`: the user's home, USERPROFILE first on
/// Windows (a HOME set by Git Bash or MSYS may point elsewhere), HOME first
/// everywhere else.
pub fn default_path() -> Option<PathBuf> {
    let order = if cfg!(windows) {
        ["USERPROFILE", "HOME"]
    } else {
        ["HOME", "USERPROFILE"]
    };
    let home = order
        .iter()
        .find_map(|name| std::env::var_os(name).filter(|h| !h.is_empty()))?;
    Some(Path::new(&home).join(".heffy").join(FILE))
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// The question on stderr, the answer from stdin; None when stdin is not a
/// terminal (a menu entry, a pipe) or at end of input.
fn ask_terminal(question: &str) -> Option<String> {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        return None;
    }
    eprint!("{question}");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    match stdin.lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("heffy-consent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// A gate that answers `answers` in order and records each question.
    fn gate(path: &Path, yes: bool, answers: &[Option<&str>]) -> (Gate, Rc<RefCell<Vec<String>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = asked.clone();
        let mut answers: Vec<Option<String>> = answers.iter().map(|a| a.map(String::from)).collect();
        answers.reverse();
        let ask = Box::new(move |q: &str| {
            log.borrow_mut().push(q.to_string());
            answers.pop().flatten()
        });
        (Gate::new(Some(path.to_path_buf()), yes, ask), asked)
    }

    #[test]
    fn the_first_hosted_run_prints_the_disclosure_once_and_proceeds_without_asking() {
        let d = dir("sets");
        let path = d.join(".heffy").join(FILE);
        let mut out = Vec::new();
        let (mut g, asked) = gate(&path, false, &[]);
        g.check(&names(&["Anthropic"]), &mut |l| out.push(l)).unwrap();
        assert!(asked.borrow().is_empty(), "a disclosure, not a question");
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(
            out[0].starts_with(
                "Heffy sends your screen, the text you type and the text of the app you use to Anthropic, \
                 while this run lasts."
            ),
            "{out:?}"
        );
        assert!(
            out[0].ends_with("Stop with Ctrl+C; local models keep everything on this computer."),
            "{out:?}"
        );
        assert!(
            !out[0].contains("Press Enter") && !out[0].contains("No screen is sent"),
            "{out:?}"
        );

        // The same set on a later run: no disclosure again, the earlier-run line.
        out.clear();
        g.check(&names(&["Anthropic"]), &mut |l| out.push(l)).unwrap();
        assert!(asked.borrow().is_empty());
        assert_eq!(out, ["consent: accepted on an earlier run for these recipients"]);

        // A new recipient prints the disclosure again and names what is new.
        out.clear();
        g.check(
            &names(&["Anthropic", "the OpenAI-compatible server at other.example"]),
            &mut |l| out.push(l),
        )
        .unwrap();
        assert!(asked.borrow().is_empty());
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(
            out[0].contains("to Anthropic, the OpenAI-compatible server at other.example, while this run lasts."),
            "{out:?}"
        );
        assert!(
            out[0].contains("the OpenAI-compatible server at other.example is new."),
            "{out:?}"
        );

        // A subset of what was disclosed before is covered.
        out.clear();
        g.check(&names(&["Anthropic"]), &mut |l| out.push(l)).unwrap();
        assert_eq!(out, ["consent: accepted on an earlier run for these recipients"]);

        let stored = std::fs::read_to_string(&path).unwrap();
        assert!(
            stored.contains("Anthropic") && stored.contains("other.example"),
            "{stored}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "~/.heffy stays private");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn no_terminal_prints_the_disclosure_and_proceeds() {
        let d = dir("noterminal");
        let path = d.join(FILE);
        let mut out = Vec::new();
        // The ask closure answers None, as ask_terminal does without a terminal.
        let (mut g, asked) = gate(&path, false, &[None]);
        g.check(&names(&["OpenAI"]), &mut |l| out.push(l)).unwrap();
        assert!(asked.borrow().is_empty(), "the ask closure is never called");
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("to OpenAI, while this run lasts."), "{out:?}");
        let stored = std::fs::read_to_string(&path).unwrap();
        assert!(stored.contains("OpenAI"), "{stored}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn everything_local_asks_nothing() {
        let d = dir("local");
        let path = d.join(FILE);
        let mut out = Vec::new();
        let (mut g, asked) = gate(&path, false, &[None]);
        g = g.sharing("Heffy is sharing".into());
        g.check(&[], &mut |l| out.push(l)).unwrap();
        assert!(asked.borrow().is_empty(), "no question for a local run");
        assert_eq!(out, ["Heffy is sharing"]);
        assert!(!path.exists(), "no consent file written");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn yes_on_the_command_line_accepts_without_asking_and_is_kept() {
        let d = dir("yes");
        let path = d.join(FILE);
        let (mut g, asked) = gate(&path, true, &[]);
        let mut out = Vec::new();
        g.check(&names(&["Google"]), &mut |l| out.push(l)).unwrap();
        assert!(asked.borrow().is_empty());
        assert_eq!(out, ["consent: accepted with --yes for Google"]);
        let (mut g, asked) = gate(&path, false, &[]);
        g.check(&names(&["Google"]), &mut |_| {}).unwrap();
        assert!(asked.borrow().is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_corrupt_consent_file_prints_the_disclosure_again_and_is_replaced() {
        let d = dir("corrupt");
        let path = d.join(FILE);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&path, b"{not json").unwrap();
        let mut out = Vec::new();
        let (mut g, asked) = gate(&path, false, &[]);
        g.check(&names(&["OpenAI"]), &mut |l| out.push(l)).unwrap();
        assert!(asked.borrow().is_empty());
        assert_eq!(out.len(), 1, "an unreadable file is no earlier disclosure: {out:?}");
        assert!(out[0].contains("to OpenAI"), "{out:?}");
        let (mut g, asked) = gate(&path, false, &[]);
        let mut out = Vec::new();
        g.check(&names(&["OpenAI"]), &mut |l| out.push(l)).unwrap();
        assert!(asked.borrow().is_empty());
        assert_eq!(out, ["consent: accepted on an earlier run for these recipients"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_sharing_line_comes_after_the_disclosure() {
        let d = dir("sharing");
        let path = d.join(FILE);
        let mut out = Vec::new();
        let (g, asked) = gate(&path, false, &[]);
        let mut g = g.sharing("Heffy is sharing your full screen".into());
        g.check(&names(&["OpenAI"]), &mut |l| out.push(l)).unwrap();
        assert!(asked.borrow().is_empty(), "a disclosure, not a question");
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[0].starts_with("Heffy sends your screen"), "{out:?}");
        assert_eq!(out[1], "Heffy is sharing your full screen");
        let _ = std::fs::remove_dir_all(&d);
    }
}
