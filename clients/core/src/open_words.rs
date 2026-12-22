//! The words around the name of what to open, in every language the brain
//! matches without a model.
//!
//! [`launch_matches`](crate::open::launch_matches) compares a launch with the
//! person's own words. Both sides read those words with the same lists:
//! `instant_phrases/<language>.json` says how "open X" sounds and what a
//! language calls the folders and apps ("öffne {x}", "{x}を開いて"), and
//! `instant_tidy.json` which words around a command ask for nothing ("а
//! теперь", "for me"). Nothing else comes off a request, so what is left has
//! to be the target alone: with a word the lists do not have ("don't", a
//! second name, a second task) no target matches.

use crate::open::{launch_matches_single, launch_name, web_name};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

/// A folded character, and where in the request the one it came from starts.
type Mark = (char, usize);

/// The longest request the words around a name are taken off (`MAX_CHARS` in
/// instant_tidy.py).
const MAX_TIDY: usize = 160;
/// Marks at the ends of an utterance, never part of a name (`_EDGE` in
/// instant_lang.py).
const EDGE: &str =
    " .!?,;:\u{2026}\u{3002}\u{ff01}\u{ff1f}\u{3001}\u{ff0c}\u{ff1b}\u{ff1a}\u{a1}\u{bf}\u{61f}\u{60c}\u{61b}\u{964}";

/// What a language writes in more than one way (`_fold_char` in
/// instant_lang.py). Letter case and ё are folded in all of them.
#[derive(Clone, Copy)]
enum Fold {
    Plain,
    Accents,
    Arabic,
    Hindi,
}

fn folded(c: char, how: Fold) -> Option<char> {
    const LATIN: [(char, &str); 8] = [
        ('a', "àáâãäåāăą"),
        ('c', "çćĉċč"),
        ('e', "èéêëēĕėęě"),
        ('i', "ìíîïĩīĭį"),
        ('n', "ñńņň"),
        ('o', "òóôõöōŏő"),
        ('u', "ùúûüũūŭůűų"),
        ('y', "ýÿŷ"),
    ];
    Some(match (how, c) {
        (_, 'ё') => 'е',
        (_, '\u{2019}' | '\u{2bc}' | '`') => '\'',
        (Fold::Accents, '\u{300}'..='\u{36f}') => return None,
        (Fold::Accents, c) => LATIN
            .iter()
            .find(|(_, all)| all.contains(c))
            .map_or(c, |(plain, _)| *plain),
        // Vowel signs and tatweel; the forms of alef, yeh, teh marbuta and hamza.
        (Fold::Arabic, '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{640}') => return None,
        (Fold::Arabic, '\u{622}' | '\u{623}' | '\u{625}' | '\u{671}') => '\u{627}',
        (Fold::Arabic, '\u{649}' | '\u{626}') => '\u{64a}',
        (Fold::Arabic, '\u{629}') => '\u{647}',
        (Fold::Arabic, '\u{624}') => '\u{648}',
        // Nukta, also inside a letter; candrabindu as anusvara.
        (Fold::Hindi, '\u{93c}') => return None,
        (Fold::Hindi, '\u{901}') => '\u{902}',
        (Fold::Hindi, '\u{958}'..='\u{95f}') => [
            '\u{915}', '\u{916}', '\u{917}', '\u{91c}', '\u{921}', '\u{922}', '\u{92b}', '\u{92f}',
        ][c as usize - 0x958],
        _ => c,
    })
}

/// `text` as it is compared: one space between words, none in a language
/// written without them, and an elided word apart ("l' onglet").
fn fold(text: &str, how: Fold, spaces: bool) -> Vec<Mark> {
    let mut out: Vec<Mark> = Vec::new();
    for (at, c) in text.char_indices() {
        if c.is_whitespace() {
            if spaces && out.last().is_some_and(|m| m.0 != ' ') {
                out.push((' ', at));
            }
            continue;
        }
        for c in c.to_lowercase().filter_map(|c| folded(c, how)) {
            out.push((c, at));
            if c == '\'' && spaces {
                out.push((' ', at));
            }
        }
    }
    while out.last().is_some_and(|m| m.0 == ' ') {
        out.pop();
    }
    out
}

fn key(text: &str, how: Fold, spaces: bool) -> Vec<char> {
    fold(text, how, spaces).into_iter().map(|m| m.0).collect()
}

/// The person's own words `marks` came from.
fn said<'r>(request: &'r str, marks: &[Mark]) -> &'r str {
    match marks {
        [first, .., last] => &request[first.1..last.1 + request[last.1..].chars().next().map_or(0, char::len_utf8)],
        [one] => &request[one.1..one.1 + request[one.1..].chars().next().map_or(0, char::len_utf8)],
        [] => "",
    }
}

fn is(marks: &[Mark], word: &[char]) -> bool {
    marks.len() == word.len() && marks.iter().zip(word).all(|(m, c)| m.0 == *c)
}

fn edges(mut marks: &[Mark]) -> &[Mark] {
    while let [first, rest @ ..] = marks
        && EDGE.contains(first.0)
    {
        marks = rest;
    }
    while let [rest @ .., last] = marks
        && EDGE.contains(last.0)
    {
        marks = rest;
    }
    marks
}

/// What follows `word` at the start of `marks`, when the word ends there.
fn after<'m>(marks: &'m [Mark], word: &[char], spaces: bool) -> Option<&'m [Mark]> {
    let (head, rest) = marks.split_at_checked(word.len())?;
    let apart = !spaces || rest.first().is_none_or(|m| EDGE.contains(m.0));
    (is(head, word) && apart).then(|| edges(rest))
}

/// What comes before `word` at the end of `marks`, when the word starts there.
fn before<'m>(marks: &'m [Mark], word: &[char], spaces: bool) -> Option<&'m [Mark]> {
    let (rest, tail) = marks.split_at_checked(marks.len().checked_sub(word.len())?)?;
    let apart = !spaces || rest.last().is_none_or(|m| EDGE.contains(m.0));
    (is(tail, word) && apart).then(|| edges(rest))
}

/// Every phrase a template stands for: `(a|b)` is a choice, `[a]` may be left
/// out, `{x}` stays (`expand` in instant_lang.py).
fn expand(template: &str) -> Vec<String> {
    fn phrases(rest: &mut std::str::Chars<'_>) -> (Vec<String>, Option<char>) {
        let mut out = vec![String::new()];
        while let Some(c) = rest.next() {
            match c {
                '(' | '[' => {
                    let mut choices = Vec::new();
                    loop {
                        let (more, end) = phrases(rest);
                        choices.extend(more);
                        if end != Some('|') {
                            break;
                        }
                    }
                    if c == '[' {
                        choices.push(String::new());
                    }
                    out = out
                        .iter()
                        .flat_map(|a| choices.iter().map(move |b| format!("{a}{b}")))
                        .collect();
                }
                '|' | ')' | ']' => return (out, Some(c)),
                c => out.iter_mut().for_each(|phrase| phrase.push(c)),
            }
        }
        (out, None)
    }
    phrases(&mut template.chars()).0
}

fn strings(list: &Value) -> impl Iterator<Item = &str> {
    list.as_array().into_iter().flatten().filter_map(Value::as_str)
}

/// The longest first: "in my browser" before "browser".
fn longest_first(mut words: Vec<Vec<char>>) -> Vec<Vec<char>> {
    words.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    words.dedup();
    words
}

/// How one language asks to open something, and what it calls things.
struct Table {
    how: Fold,
    spaces: bool,
    /// Polite words before and after a command.
    lead: Vec<Vec<char>>,
    trail: Vec<Vec<char>>,
    /// "the", "my", "folder": around a name.
    strip_lead: Vec<Vec<char>>,
    strip_trail: Vec<Vec<char>>,
    names: HashMap<Vec<char>, String>,
    /// What is said before and after the name.
    open: Vec<(Vec<char>, Vec<char>)>,
}

impl Table {
    fn read(json: &str) -> Self {
        let data: Value = serde_json::from_str(json).expect("bundled phrases");
        let how = match data["fold"].as_str() {
            Some("accents") => Fold::Accents,
            Some("arabic") => Fold::Arabic,
            Some("hindi") => Fold::Hindi,
            _ => Fold::Plain,
        };
        let spaces = data["spaces"].as_bool() != Some(false);
        let key = |text: &str| key(text, how, spaces);
        let words = |list: &Value| longest_first(strings(list).map(key).collect());
        let mut open = Vec::new();
        for phrase in strings(&data["args"]["open"]).flat_map(expand) {
            let (left, right) = phrase.split_once("{x}").expect("a place for the name");
            let (mut a, mut b) = (key(left), key(right));
            if spaces && left.ends_with(' ') {
                a.push(' ');
            }
            if spaces && right.starts_with(' ') {
                b.insert(0, ' ');
            }
            open.push((a, b));
        }
        Self {
            how,
            spaces,
            lead: words(&data["polite"]["lead"]),
            trail: words(&data["polite"]["trail"]),
            strip_lead: words(&data["strip"]["lead"]),
            strip_trail: words(&data["strip"]["trail"]),
            names: (data["names"].as_object().into_iter().flatten())
                .filter_map(|(name, known)| Some((key(name), known.as_str()?.to_string())))
                .collect(),
            open,
        }
    }

    /// `marks` without the words of `lead` before them and of `trail` after.
    fn peeled<'m>(&self, mut marks: &'m [Mark], lead: &[Vec<char>], trail: &[Vec<char>]) -> &'m [Mark] {
        loop {
            let was = marks.len();
            let left = lead.iter().find_map(|w| after(marks, w, self.spaces));
            marks = left.filter(|rest| !rest.is_empty()).unwrap_or(marks);
            let left = trail.iter().find_map(|w| before(marks, w, self.spaces));
            marks = left.filter(|rest| !rest.is_empty()).unwrap_or(marks);
            if marks.len() == was {
                return marks;
            }
        }
    }

    fn opens(&self, request: &str, target: &str) -> bool {
        let all = fold(request, self.how, self.spaces);
        let marks = self.peeled(edges(&all), &self.lead, &self.trail);
        self.open.iter().any(|(a, b)| {
            marks.len() > a.len() + b.len()
                && is(&marks[..a.len()], a)
                && is(&marks[marks.len() - b.len()..], b)
                && self.names(request, &marks[a.len()..marks.len() - b.len()], target)
        })
    }

    /// `name` says `target`: a site, a folder or an app this language has a
    /// word for, else the app's own name.
    fn names(&self, request: &str, name: &[Mark], target: &str) -> bool {
        let bare = self.peeled(name, &self.strip_lead, &self.strip_trail);
        if web_name(said(request, name), target) || web_name(said(request, bare), target) {
            return true;
        }
        let word: Vec<char> = bare.iter().map(|m| m.0).collect();
        // A comma heard inside a name ("Edge, Microsoft").
        let plain = || {
            key(
                &word.iter().collect::<String>().replace(',', " "),
                self.how,
                self.spaces,
            )
        };
        let known = self.names.get(&word).or_else(|| self.names.get(&plain()));
        launch_name(target) && known.map_or_else(|| word == key(target, self.how, self.spaces), |known| known == target)
    }
}

/// Russian first: [`app_name`] reads its names.
fn tables() -> &'static [Table] {
    static TABLES: OnceLock<Vec<Table>> = OnceLock::new();
    TABLES.get_or_init(|| {
        [
            include_str!("../../../src/heffy/instant_phrases/ru.json"),
            include_str!("../../../src/heffy/instant_phrases/es.json"),
            include_str!("../../../src/heffy/instant_phrases/pt.json"),
            include_str!("../../../src/heffy/instant_phrases/de.json"),
            include_str!("../../../src/heffy/instant_phrases/fr.json"),
            include_str!("../../../src/heffy/instant_phrases/zh.json"),
            include_str!("../../../src/heffy/instant_phrases/ja.json"),
            include_str!("../../../src/heffy/instant_phrases/ko.json"),
            include_str!("../../../src/heffy/instant_phrases/ar.json"),
            include_str!("../../../src/heffy/instant_phrases/hi.json"),
        ]
        .map(Table::read)
        .into()
    })
}

/// instant_tidy.json: the words that ask for nothing.
struct Tidy {
    leads: Vec<Vec<char>>,
    please: Vec<Vec<char>>,
    /// "open": an app, a folder or a site. "go to": a site only.
    open: Vec<Vec<char>>,
    go: Vec<Vec<char>>,
    /// Around the name.
    front: Vec<Vec<char>>,
    back: Vec<Vec<char>>,
    /// The person's own browser, whichever it is.
    browser: Vec<Vec<char>>,
}

fn tidy() -> &'static Tidy {
    static TIDY: OnceLock<Tidy> = OnceLock::new();
    TIDY.get_or_init(|| {
        let data: Value =
            serde_json::from_str(include_str!("../../../src/heffy/instant_tidy.json")).expect("bundled words");
        let words = |names: &[&str]| {
            let phrases = names.iter().flat_map(|name| strings(&data[*name])).flat_map(expand);
            // "let's" and "lets" alike.
            longest_first(
                phrases
                    .flat_map(|p| [key(&p, Fold::Plain, true), key(&p.replace('\'', ""), Fold::Plain, true)])
                    .collect(),
            )
        };
        Tidy {
            leads: words(&["leads", "asks", "please"]),
            please: words(&["please"]),
            open: words(&["open_ru", "open_en"]),
            go: words(&["go_ru", "go_en"]),
            front: words(&["around", "before", "site", "app", "the"]),
            back: words(&["around", "after"]),
            browser: words(&["browser"]),
        }
    })
}

impl Tidy {
    /// "please" says nothing wherever it stands.
    fn without_please(&self, marks: Vec<Mark>) -> Vec<Mark> {
        let mut out: Vec<Mark> = Vec::with_capacity(marks.len());
        let mut rest = marks.as_slice();
        while let [first, tail @ ..] = rest {
            let starts = out.last().is_none_or(|m| EDGE.contains(m.0));
            if let Some(next) = self.please.iter().find_map(|w| after(rest, w, true)).filter(|_| starts) {
                while out.last().is_some_and(|m| matches!(m.0, ' ' | ',')) {
                    out.pop();
                }
                if !next.is_empty() && !out.is_empty() {
                    out.push((' ', first.1));
                }
                rest = next;
            } else {
                out.push(*first);
                rest = tail;
            }
        }
        out
    }

    fn without_leads<'m>(&self, marks: &'m [Mark]) -> &'m [Mark] {
        let mut marks = edges(marks);
        while let Some(rest) = (self.leads.iter().find_map(|w| after(marks, w, true))).filter(|r| !r.is_empty()) {
            marks = rest;
        }
        marks
    }

    /// The words around a name come off its ends until it says `target`.
    fn names(&self, request: &str, name: &[Mark], target: &str, site_only: bool) -> bool {
        let mut left = vec![name];
        let mut next = 0;
        while let Some(&name) = left.get(next) {
            next += 1;
            let browser = self.browser.iter().any(|w| is(name, w)) && web_name("browser", target);
            if browser || web_name(said(request, name), target) {
                return true;
            }
            if !site_only && tables()[0].names(request, name, target) {
                return true;
            }
            let fronts = self.front.iter().filter_map(|w| after(name, w, true));
            let backs = self.back.iter().filter_map(|w| before(name, w, true));
            for rest in fronts.chain(backs).filter(|r| !r.is_empty()) {
                if !left.iter().any(|seen| std::ptr::eq(*seen, rest)) {
                    left.push(rest);
                }
            }
        }
        false
    }
}

/// `request` without the words before the command ("Heffy, could you").
pub(crate) fn without_leads(request: &str) -> &str {
    let marks = fold(request, Fold::Plain, true);
    match tidy().without_leads(&marks).first() {
        Some(first) => &request[first.1..],
        None => request,
    }
}

/// `target` is the folder or app `name` says: by a name of the Russian table
/// (it has the short English ones too), else by its own.
pub(crate) fn app_name(name: &str, target: &str) -> bool {
    tables()[0].names(name, &fold(name, Fold::Plain, true), target)
}

/// "abre Chrome", "Chromeを開いて", "а теперь открой там, пожалуйста, Хром":
/// `request` asks to open `target` and nothing else.
pub(crate) fn opens(request: &str, target: &str) -> bool {
    if tables().iter().any(|table| table.opens(request, target)) {
        return true;
    }
    if request.chars().count() > MAX_TIDY || request.contains(['"', '«', '»', '“', '”', '„', '‘']) {
        return false;
    }
    let tidy = tidy();
    let marks = tidy.without_please(fold(request, Fold::Plain, true));
    let marks = tidy.without_leads(&marks);
    let after_a = |verbs: &[Vec<char>], site_only| {
        (verbs.iter().filter_map(|verb| after(marks, verb, true)))
            .any(|name| tidy.names(request, name, target, site_only))
    };
    launch_matches_single(said(request, marks), target) || after_a(&tidy.open, false) || after_a(&tidy.go, true)
}
