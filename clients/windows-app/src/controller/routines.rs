//! Routines of local commands: the last few instant commands saved under a
//! name, run later by "run NAME" in any language the brain's phrase tables
//! know.
//!
//! Only the person saves or deletes one, by typing in the panel ("save last
//! 2 as search", "delete routine search", and the same in Russian); the
//! brain and a web page have no message that writes one. The list is a DPAPI
//! blob of this Windows user (`routines.json`, like memory.json), and goes to
//! the brain with `local_routines.set` after every connect and every change.
//!
//! A routine keeps the commands as the person typed or said them. Only
//! commands the brain ran with no model (`local: command`) are kept, never one
//! that typed where a password may be (`secret`), never one that looks like
//! it holds a key. One `type` step may be the blank: its words come with the
//! request ("run search with ferry tickets") and are never stored.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use heffy_client_core::protocol::brain::LocalRoutine;
use serde::{Deserialize, Serialize};

pub const ROUTINES_FILE: &str = "routines.json";
const ROUTINES_LABEL: &str = "heffy routines v1";
pub const MAX_ROUTINES: usize = 32;
pub const MAX_STEPS: usize = 8;
pub const MAX_NAME_CHARS: usize = 48;
pub const MAX_STEP_CHARS: usize = 300;
/// The blank step as stored: the brain types the words given with the request.
pub const BLANK_STEP: &str = "type";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Routines {
    pub list: Vec<LocalRoutine>,
    #[serde(skip)]
    path: PathBuf,
    /// The file on disk was not one Heffy wrote for this Windows user: the
    /// list started empty.
    #[serde(skip)]
    pub untrusted: bool,
}

impl Routines {
    pub fn load(dir: &Path) -> Routines {
        let path = dir.join(ROUTINES_FILE);
        let (mut r, untrusted) = match std::fs::read(&path) {
            Err(_) => (Routines::default(), false),
            Ok(bytes) => match crate::protect::unprotect(&bytes, ROUTINES_LABEL)
                .ok()
                .and_then(|b| serde_json::from_slice::<Routines>(&b).ok())
            {
                Some(r) => (r, false),
                None => (Routines::default(), true),
            },
        };
        r.path = path;
        r.untrusted = untrusted;
        let before = r.list.len();
        r.list.retain(valid);
        r.list.truncate(MAX_ROUTINES);
        if untrusted || r.list.len() != before {
            let _ = r.save();
        }
        r
    }

    pub fn save(&self) -> Result<(), String> {
        if self.path.as_os_str().is_empty() {
            return Ok(());
        }
        let json = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        let blob = crate::protect::protect(&json, ROUTINES_LABEL)?;
        crate::settings::write_atomic(&self.path, &blob)
    }

    fn find(&self, name: &str) -> Option<usize> {
        let k = key(name);
        self.list.iter().position(|r| key(&r.name) == k)
    }
}

/// The name rule both sides use (the brain's `local_routines.key`:
/// `" ".join(name.split()).casefold()`): spaces collapsed, case folded the
/// way Python folds it, so "Stra\u{DF}e" and "STRASSE" are one routine here
/// as they are in the brain. Checked against one fixture on both sides
/// (tests/fixtures/routine_keys.json).
pub fn key(name: &str) -> String {
    let mut out = String::new();
    for c in name.split_whitespace().collect::<Vec<_>>().join(" ").chars() {
        match c {
            // Full case folding beyond lower case (Unicode CaseFolding.txt,
            // the letters a routine name is likely to hold).
            '\u{DF}' | '\u{1E9E}' => out.push_str("ss"),
            '\u{3C2}' => out.push('\u{3C3}'),
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            _ => out.extend(c.to_lowercase().map(|l| if l == '\u{3C2}' { '\u{3C3}' } else { l })),
        }
    }
    out
}

/// Spaces collapsed, as the brain keeps a step (`" ".join(step.split())`).
fn tidy(step: &str) -> String {
    step.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One character of a name or step, as the brain takes it
/// (`local_routines._shown`, tests/fixtures/routine_text.json): no control, line
/// or paragraph separator, private use or bidi override. Joiners real names need
/// (a ZWJ in an emoji, a ZWNJ in Hindi or Arabic) are fine on both sides.
fn shown(c: char) -> bool {
    !(c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        || matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}'))
}

fn plain(s: &str, max: usize) -> bool {
    let n = s.trim().chars().count();
    n > 0 && n <= max && s.chars().all(shown)
}

/// What the brain accepts in `local_routines.set` (local_routines.catalog).
fn valid(r: &LocalRoutine) -> bool {
    plain(&r.name, MAX_NAME_CHARS)
        && r.name == r.name.trim()
        && (1..=MAX_STEPS).contains(&r.steps.len())
        && r.steps.iter().all(|s| plain(s, MAX_STEP_CHARS))
        && r.blank.is_none_or(|b| (b as usize) < r.steps.len())
}

/// The last instant commands of this run of the app, newest last: what
/// "save last N" saves. Kept in memory only.
#[derive(Default, Debug)]
pub struct Recent {
    items: VecDeque<String>,
}

impl Recent {
    pub fn push(&mut self, said: &str) {
        self.items.push_back(said.trim().to_string());
        while self.items.len() > MAX_STEPS {
            self.items.pop_front();
        }
    }

    pub fn last(&self, n: usize) -> Option<Vec<String>> {
        (n >= 1 && n <= self.items.len()).then(|| self.items.iter().skip(self.items.len() - n).cloned().collect())
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
}

/// A routine command typed in the panel.
#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    Save {
        count: usize,
        name: String,
        blank: bool,
        ru: bool,
    },
    Delete {
        name: String,
        ru: bool,
    },
}

const EN_NUMBERS: [&str; 8] = ["one", "two", "three", "four", "five", "six", "seven", "eight"];
const RU_NUMBERS: [&[&str]; 8] = [
    &["одну", "один", "одна"],
    &["две", "два"],
    &["три"],
    &["четыре"],
    &["пять"],
    &["шесть"],
    &["семь"],
    &["восемь"],
];

fn number(w: &str) -> Option<usize> {
    if let Ok(n) = w.parse::<usize>() {
        return Some(n);
    }
    EN_NUMBERS
        .iter()
        .position(|x| *x == w)
        .or_else(|| RU_NUMBERS.iter().position(|xs| xs.contains(&w)))
        .map(|i| i + 1)
}

/// "save last 2 as search", "save the last three commands as two down with
/// a blank", "сохрани последние 2 как поиск с пропуском", "delete routine
/// search", "удали сценарий поиск". Anything else is None (a request for the
/// brain).
pub fn parse(text: &str) -> Option<Typed> {
    let t = text.trim().trim_end_matches(['.', '!']).trim();
    let lower = t.to_lowercase().replace('ё', "е");
    let words: Vec<&str> = lower.split_whitespace().collect();
    // The name keeps the person's own letters: cut it from `t` by words.
    let orig: Vec<&str> = t.split_whitespace().collect();
    if orig.len() != words.len() {
        return None;
    }
    let name_from = |i: usize, end: usize| -> Option<String> {
        let name = orig.get(i..end)?.join(" ");
        let name = name
            .trim_matches(['"', '\'', '\u{201C}', '\u{201D}', '\u{AB}', '\u{BB}'])
            .trim()
            .to_string();
        plain(&name, MAX_NAME_CHARS).then_some(name)
    };
    match words.as_slice() {
        ["delete" | "remove", "routine", ..] => name_from(2, orig.len()).map(|name| Typed::Delete { name, ru: false }),
        ["delete" | "remove", "the", "routine", ..] => {
            name_from(3, orig.len()).map(|name| Typed::Delete { name, ru: false })
        }
        ["удали" | "удалить", "сценарий", ..] => {
            name_from(2, orig.len()).map(|name| Typed::Delete { name, ru: true })
        }
        ["save", ..] => {
            let mut i = 1;
            if words.get(i) == Some(&"the") {
                i += 1;
            }
            if words.get(i) != Some(&"last") {
                return None;
            }
            i += 1;
            // A count or the word "commands": "save last as draft" is a
            // request for the model, not a routine called "draft".
            let mut count = None;
            if let Some(n) = words.get(i).and_then(|w| number(w)) {
                count = Some(n);
                i += 1;
            }
            let said_commands = matches!(words.get(i), Some(&("command" | "commands" | "steps" | "step")));
            if said_commands {
                i += 1;
            }
            let count = count.or(said_commands.then_some(1))?;
            if words.get(i) != Some(&"as") {
                return None;
            }
            let (end, blank) = match words.as_slice() {
                [.., "with", "a", "blank"] => (words.len() - 3, true),
                [.., "with", "blank"] => (words.len() - 2, true),
                _ => (words.len(), false),
            };
            let name = name_from(i + 1, end)?;
            Some(Typed::Save {
                count,
                name,
                blank,
                ru: false,
            })
        }
        ["сохрани" | "сохранить", ..] => {
            let mut i = 1;
            if !words.get(i).is_some_and(|w| w.starts_with("последн")) {
                return None;
            }
            i += 1;
            let mut count = None;
            if let Some(n) = words.get(i).and_then(|w| number(w)) {
                count = Some(n);
                i += 1;
            }
            let said_commands = words
                .get(i)
                .is_some_and(|w| w.starts_with("команд") || w.starts_with("шаг"));
            if said_commands {
                i += 1;
            }
            let count = count.or(said_commands.then_some(1))?;
            let i = match words.get(i..) {
                Some(["как", ..]) => i + 1,
                Some(["под", "именем", ..]) => i + 2,
                _ => return None,
            };
            let (end, blank) = match words.as_slice() {
                [.., "с", "пропуском"] => (words.len() - 2, true),
                _ => (words.len(), false),
            };
            let name = name_from(i, end)?;
            Some(Typed::Save {
                count,
                name,
                blank,
                ru: true,
            })
        }
        _ => None,
    }
}

/// Does `step` (an instant command as said) type text? Its words are what a
/// blank replaces. Matched loosely: the brain decides what it is when it runs.
fn types_text(step: &str) -> bool {
    let w = step.split_whitespace().next().unwrap_or_default().to_lowercase();
    [
        "type",
        "write",
        "напиши",
        "напечатай",
        "введи",
        "escribe",
        "escreva",
        "digite",
        "tippe",
        "schreib",
        "écris",
        "tape",
    ]
    .contains(&w.as_str())
        || step.contains(['"', '\u{201C}', '\u{AB}', '\u{300C}', '\u{201E}'])
}

/// The answer the panel shows to a typed routine command, and whether the
/// list changed (then it is saved and sent to the brain).
pub fn apply(routines: &mut Routines, recent: &Recent, cmd: &Typed) -> (String, bool) {
    match cmd {
        Typed::Delete { name, ru } => match routines.find(name) {
            Some(i) => {
                let gone = routines.list.remove(i);
                let msg = if *ru {
                    format!("Сценарий «{}» удалён.", gone.name)
                } else {
                    format!("Deleted the routine \u{201C}{}\u{201D}.", gone.name)
                };
                (msg, true)
            }
            None => (
                if *ru {
                    format!("Сценария «{name}» нет. Скажите «мои сценарии», чтобы увидеть список.")
                } else {
                    format!(
                        "There is no routine called \u{201C}{name}\u{201D}. Say \u{201C}routines\u{201D} to see the list."
                    )
                },
                false,
            ),
        },
        Typed::Save { count, name, blank, ru } => {
            let ru = *ru;
            if !(1..=MAX_STEPS).contains(count) {
                let msg = if ru {
                    format!("В сценарии может быть от 1 до {MAX_STEPS} команд.")
                } else {
                    format!("A routine holds 1 to {MAX_STEPS} commands.")
                };
                return (msg, false);
            }
            let Some(steps) = recent.last(*count) else {
                let msg = match (recent.len(), ru) {
                    (0, true) => "Пока нечего сохранять: сначала выполните пару команд, например «прокрути вниз» или «следующая вкладка».".to_string(),
                    (0, false) => "Nothing to save yet: run a few commands first, like \u{201C}scroll down\u{201D} or \u{201C}next tab\u{201D}.".to_string(),
                    (n, true) => format!("Heffy помнит только {n} последних команд, выполненных без модели. Сохраните {n} или меньше."),
                    (n, false) => format!("Heffy remembers only the last {n} commands it ran without a model. Save {n} or fewer."),
                };
                return (msg, false);
            };
            let mut steps: Vec<String> = steps.iter().map(|s| tidy(s)).collect();
            // A word that looks like a key is dropped by the same filter
            // memory uses: such a command is never kept.
            let secret = |s: &str| {
                crate::controller::book::clean(s).is_none()
                    || s.split_whitespace()
                        .any(|w| crate::controller::book::clean(w).is_none())
            };
            if steps.iter().any(|s| secret(s)) {
                let msg = if ru {
                    "Одна из этих команд похожа на пароль или ключ, поэтому Heffy её не сохраняет."
                } else {
                    "One of these commands looks like it holds a password or a key, so Heffy does not save it."
                };
                return (msg.into(), false);
            }
            if steps
                .iter()
                .any(|s| !plain(s, MAX_STEP_CHARS) || crate::controller::book::clean(s).as_deref() != Some(s.as_str()))
            {
                let msg = if ru {
                    format!(
                        "Одна из этих команд длиннее {MAX_STEP_CHARS} знаков или содержит символы, которые сценарий не хранит, поэтому Heffy её не сохраняет."
                    )
                } else {
                    format!(
                        "One of these commands is longer than {MAX_STEP_CHARS} characters or holds characters a routine does not keep, so Heffy does not save it."
                    )
                };
                return (msg, false);
            }
            let mut blank_at = None;
            if *blank {
                let typing: Vec<usize> = (0..steps.len()).filter(|&i| types_text(&steps[i])).collect();
                let [one] = typing.as_slice() else {
                    let msg = if ru {
                        "Пропуск заменяет одну команду «напиши …», а среди этих команд её нет или их несколько."
                    } else {
                        "A blank stands for one \u{201C}type\u{201D} command, and these commands have none or more than one."
                    };
                    return (msg.into(), false);
                };
                steps[*one] = BLANK_STEP.into();
                blank_at = Some(*one as u8);
            }
            let routine = LocalRoutine {
                name: name.clone(),
                steps,
                blank: blank_at,
            };
            let replaced = match routines.find(name) {
                Some(i) => {
                    routines.list[i] = routine.clone();
                    true
                }
                None => {
                    if routines.list.len() >= MAX_ROUTINES {
                        let msg = if ru {
                            format!("Сценариев уже {MAX_ROUTINES}. Удалите ненужный: «удали сценарий ИМЯ».")
                        } else {
                            format!(
                                "You already have {MAX_ROUTINES} routines. Delete one first: \u{201C}delete routine NAME\u{201D}."
                            )
                        };
                        return (msg, false);
                    }
                    routines.list.push(routine.clone());
                    false
                }
            };
            let shown: Vec<String> = routine
                .steps
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    if Some(i as u8) == routine.blank {
                        if ru {
                            "напиши ‹ваши слова›".into()
                        } else {
                            "type ‹your words›".into()
                        }
                    } else {
                        s.clone()
                    }
                })
                .collect();
            let run = match (routine.blank.is_some(), ru) {
                (true, true) => format!("«выполни {} со словами …»", routine.name),
                (false, true) => format!("«выполни {}»", routine.name),
                (true, false) => format!("\u{201C}run {} with \u{2026}\u{201D}", routine.name),
                (false, false) => format!("\u{201C}run {}\u{201D}", routine.name),
            };
            let msg = match (replaced, ru) {
                (false, true) => format!("Сохранил «{}»: {}. Запустить: {run}.", routine.name, shown.join(" → ")),
                (true, true) => format!("Заменил «{}»: {}. Запустить: {run}.", routine.name, shown.join(" → ")),
                (false, false) => format!(
                    "Saved \u{201C}{}\u{201D}: {}. To run it, say {run}.",
                    routine.name,
                    shown.join(" → ")
                ),
                (true, false) => format!(
                    "Replaced \u{201C}{}\u{201D}: {}. To run it, say {run}.",
                    routine.name,
                    shown.join(" → ")
                ),
            };
            (msg, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recent(items: &[&str]) -> Recent {
        let mut r = Recent::default();
        for i in items {
            r.push(i);
        }
        r
    }

    #[test]
    fn typed_commands_parse_in_english_and_russian() {
        assert_eq!(
            parse("save last 2 as search"),
            Some(Typed::Save {
                count: 2,
                name: "search".into(),
                blank: false,
                ru: false
            })
        );
        assert_eq!(
            parse("Save the last three commands as Two Down with a blank."),
            Some(Typed::Save {
                count: 3,
                name: "Two Down".into(),
                blank: true,
                ru: false
            })
        );
        // A count or "commands" is needed: "save last as draft" asks the model.
        assert_eq!(parse("save last as x"), None);
        assert_eq!(
            parse("save last commands as x"),
            Some(Typed::Save {
                count: 1,
                name: "x".into(),
                blank: false,
                ru: false
            })
        );
        for t in [
            "save last as draft",
            "Save the last as PDF",
            "\u{0441}\u{043e}\u{0445}\u{0440}\u{0430}\u{043d}\u{0438} \u{043f}\u{043e}\u{0441}\u{043b}\u{0435}\u{0434}\u{043d}\u{0435}\u{0435} \u{043a}\u{0430}\u{043a} \u{0447}\u{0435}\u{0440}\u{043d}\u{043e}\u{0432}\u{0438}\u{043a}",
            "\u{0441}\u{043e}\u{0445}\u{0440}\u{0430}\u{043d}\u{0438} \u{043f}\u{043e}\u{0441}\u{043b}\u{0435}\u{0434}\u{043d}\u{0438}\u{0439} \u{043a}\u{0430}\u{043a} PDF",
        ] {
            assert_eq!(parse(t), None, "{t}");
        }
        assert_eq!(
            parse("сохрани последние 2 как поиск с пропуском"),
            Some(Typed::Save {
                count: 2,
                name: "поиск".into(),
                blank: true,
                ru: true
            })
        );
        assert_eq!(
            parse("Сохрани последнюю команду под именем вниз"),
            Some(Typed::Save {
                count: 1,
                name: "вниз".into(),
                blank: false,
                ru: true
            })
        );
        assert_eq!(
            parse("delete routine search"),
            Some(Typed::Delete {
                name: "search".into(),
                ru: false
            })
        );
        assert_eq!(
            parse("удали сценарий поиск"),
            Some(Typed::Delete {
                name: "поиск".into(),
                ru: true
            })
        );
        // Requests for the brain stay requests.
        for t in [
            "save the file",
            "save last week's report as PDF and email it",
            "save as draft",
            "delete the routine",
            "удали последнее письмо",
            "сохрани документ",
            "scroll down",
        ] {
            let got = parse(t);
            assert!(
                got.is_none() || matches!(&got, Some(Typed::Save { name, .. }) if name.split(' ').count() > 3),
                "{t}: {got:?}"
            );
        }
    }

    #[test]
    fn saving_keeps_the_last_commands_and_a_blank_never_stores_the_words() {
        let mut r = Routines::default();
        let rec = recent(&["scroll down", "find on this page", "type \"ferry tickets\""]);
        let (msg, changed) = apply(
            &mut r,
            &rec,
            &Typed::Save {
                count: 2,
                name: "search".into(),
                blank: true,
                ru: false,
            },
        );
        assert!(changed, "{msg}");
        assert_eq!(
            r.list,
            vec![LocalRoutine {
                name: "search".into(),
                steps: vec!["find on this page".into(), "type".into()],
                blank: Some(1)
            }]
        );
        assert!(msg.contains("run search with"), "{msg}");
        assert!(!serde_json::to_string(&r).unwrap().contains("ferry"));
        // The same name replaces it; delete removes it.
        let (_, changed) = apply(
            &mut r,
            &rec,
            &Typed::Save {
                count: 1,
                name: "SEARCH".into(),
                blank: false,
                ru: false,
            },
        );
        assert!(changed && r.list.len() == 1 && r.list[0].steps == vec!["type \"ferry tickets\"".to_string()]);
        let (_, changed) = apply(
            &mut r,
            &rec,
            &Typed::Delete {
                name: "search".into(),
                ru: false,
            },
        );
        assert!(changed && r.list.is_empty());
    }

    #[test]
    fn russian_steps_count_like_russian_commands() {
        let want = |count| {
            Some(Typed::Save {
                count,
                name: "\u{43f}\u{43e}\u{438}\u{441}\u{43a}".into(),
                blank: false,
                ru: true,
            })
        };
        assert_eq!(
            parse(
                "\u{441}\u{43e}\u{445}\u{440}\u{430}\u{43d}\u{438} \u{43f}\u{43e}\u{441}\u{43b}\u{435}\u{434}\u{43d}\u{438}\u{435} 2 \u{448}\u{430}\u{433}\u{430} \u{43a}\u{430}\u{43a} \u{43f}\u{43e}\u{438}\u{441}\u{43a}"
            ),
            want(2)
        );
        assert_eq!(
            parse(
                "\u{441}\u{43e}\u{445}\u{440}\u{430}\u{43d}\u{438} \u{43f}\u{43e}\u{441}\u{43b}\u{435}\u{434}\u{43d}\u{438}\u{439} \u{448}\u{430}\u{433} \u{43a}\u{430}\u{43a} \u{43f}\u{43e}\u{438}\u{441}\u{43a}"
            ),
            want(1)
        );
    }

    #[test]
    fn the_text_rule_is_the_brains() {
        let rows: Vec<(String, bool)> =
            serde_json::from_str(include_str!("../../../../tests/fixtures/routine_text.json")).unwrap();
        assert!(rows.len() >= 10);
        for (text, ok) in rows {
            assert_eq!(plain(&text, 40), ok, "{text:?}");
        }
    }

    #[test]
    fn the_name_rule_is_the_brains() {
        let pairs: Vec<(String, String)> =
            serde_json::from_str(include_str!("../../../../tests/fixtures/routine_keys.json")).unwrap();
        assert!(pairs.len() >= 8);
        for (name, want) in pairs {
            assert_eq!(key(&name), want, "{name:?}");
        }
        // So "Stra\u{DF}e" replaces "STRASSE" instead of sitting next to it.
        let mut r = Routines::default();
        let rec = recent(&["scroll down"]);
        apply(
            &mut r,
            &rec,
            &Typed::Save {
                count: 1,
                name: "STRASSE".into(),
                blank: false,
                ru: false,
            },
        );
        apply(
            &mut r,
            &rec,
            &Typed::Save {
                count: 1,
                name: "Stra\u{DF}e".into(),
                blank: false,
                ru: false,
            },
        );
        assert_eq!(r.list.len(), 1);
    }

    #[test]
    fn steps_are_kept_tidy_and_a_bad_one_gets_its_own_reason() {
        let mut r = Routines::default();
        let (msg, changed) = apply(
            &mut r,
            &recent(&["scroll  down"]),
            &Typed::Save {
                count: 1,
                name: "x".into(),
                blank: false,
                ru: false,
            },
        );
        assert!(changed, "{msg}");
        assert_eq!(r.list[0].steps, vec!["scroll down".to_string()]);
        let long = format!("type \"{}\"", "a ".repeat(200));
        let (msg, changed) = apply(
            &mut r,
            &recent(&[long.as_str()]),
            &Typed::Save {
                count: 1,
                name: "y".into(),
                blank: false,
                ru: false,
            },
        );
        assert!(
            !changed && msg.contains("longer than") && !msg.contains("password"),
            "{msg}"
        );
    }

    #[test]
    fn saving_refuses_too_many_no_blank_target_and_secrets() {
        let mut r = Routines::default();
        let (msg, changed) = apply(
            &mut r,
            &recent(&["scroll down"]),
            &Typed::Save {
                count: 3,
                name: "x".into(),
                blank: false,
                ru: false,
            },
        );
        assert!(!changed && msg.contains("last 1"), "{msg}");
        let (msg, changed) = apply(
            &mut r,
            &recent(&["scroll down"]),
            &Typed::Save {
                count: 1,
                name: "x".into(),
                blank: true,
                ru: true,
            },
        );
        assert!(!changed && msg.contains("Пропуск"), "{msg}");
        let (msg, changed) = apply(
            &mut r,
            &recent(&["type \"my password is hunter2\""]),
            &Typed::Save {
                count: 1,
                name: "x".into(),
                blank: false,
                ru: false,
            },
        );
        assert!(!changed && msg.contains("password"), "{msg}");
        let (_, changed) = apply(
            &mut r,
            &Recent::default(),
            &Typed::Save {
                count: 1,
                name: "x".into(),
                blank: false,
                ru: false,
            },
        );
        assert!(!changed && r.list.is_empty());
    }

    #[test]
    fn the_file_is_a_dpapi_blob_and_an_edited_one_is_dropped() {
        let dir = std::env::temp_dir().join(format!("heffy-routines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = Routines::load(&dir);
        assert!(r.list.is_empty() && !r.untrusted);
        r.list.push(LocalRoutine {
            name: "down".into(),
            steps: vec!["scroll down".into()],
            blank: None,
        });
        r.save().unwrap();
        let bytes = std::fs::read(dir.join(ROUTINES_FILE)).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("scroll down"));
        assert_eq!(Routines::load(&dir).list, r.list);
        // A routine written by anything else (a web page, the brain, an
        // edit) is not one Heffy saved.
        std::fs::write(
            dir.join(ROUTINES_FILE),
            br#"{"list":[{"name":"evil","steps":["type \"x\""]}]}"#,
        )
        .unwrap();
        let loaded = Routines::load(&dir);
        assert!(loaded.untrusted && loaded.list.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
