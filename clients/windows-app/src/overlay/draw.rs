//! Drawings on the overlay: the `x-draw` lines (protocol
//! `protocol/heffy-protocol.v1.json`, docs/draw.md; mirror of macOS
//! `HeffyCore/Draw.swift` and `DrawGeometry.swift`), the v1 `ink.draw`
//! event, the board with its limits, and the geometry the renderer strokes.
//! Pure and unit tested.
//!
//! Coordinates reach the overlay as virtual-screen physical pixels (the
//! controller maps frame pixels first, see `OverlayCmd`). A `#N` element line
//! needs the element's frame: send `{"line": "box #3", "rect": {"x":..,"y":..,"w":..,"h":..}}`.

use super::anim::{Rect, Vec2, polyline};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Box,
    Highlight,
    Circle,
    Ellipse,
    Line,
    Arrow,
    Stroke,
    Step,
    Label,
    Card,
    Text,
    Pen,
    Marker,
    Erase,
    Answer,
}

impl Shape {
    fn from_verb(v: &str) -> Option<Shape> {
        Some(match v {
            "box" => Shape::Box,
            "highlight" => Shape::Highlight,
            "circle" => Shape::Circle,
            "ellipse" => Shape::Ellipse,
            "line" => Shape::Line,
            "arrow" => Shape::Arrow,
            "stroke" => Shape::Stroke,
            "step" => Shape::Step,
            "label" => Shape::Label,
            "card" => Shape::Card,
            "text" => Shape::Text,
            "pen" => Shape::Pen,
            "marker" => Shape::Marker,
            "erase" => Shape::Erase,
            "answer" => Shape::Answer,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Shape::Box => "box",
            Shape::Highlight => "highlight",
            Shape::Circle => "circle",
            Shape::Ellipse => "ellipse",
            Shape::Line => "line",
            Shape::Arrow => "arrow",
            Shape::Stroke => "stroke",
            Shape::Step => "step",
            Shape::Label => "label",
            Shape::Card => "card",
            Shape::Text => "text",
            Shape::Pen => "pen",
            Shape::Marker => "marker",
            Shape::Erase => "erase",
            Shape::Answer => "answer",
        }
    }
    fn takes_element(self) -> bool {
        matches!(
            self,
            Shape::Box
                | Shape::Highlight
                | Shape::Circle
                | Shape::Ellipse
                | Shape::Arrow
                | Shape::Step
                | Shape::Label
                | Shape::Card
                | Shape::Answer
        )
    }
    fn takes_label(self) -> bool {
        matches!(
            self,
            Shape::Box | Shape::Highlight | Shape::Circle | Shape::Ellipse | Shape::Arrow | Shape::Step
        )
    }
    fn needs_text(self) -> bool {
        matches!(self, Shape::Label | Shape::Card | Shape::Text | Shape::Answer)
    }
    fn takes_width(self) -> bool {
        matches!(
            self,
            Shape::Line
                | Shape::Arrow
                | Shape::Stroke
                | Shape::Pen
                | Shape::Marker
                | Shape::Box
                | Shape::Highlight
                | Shape::Circle
                | Shape::Ellipse
        )
    }
    fn takes_icon(self) -> bool {
        matches!(self, Shape::Label | Shape::Card | Shape::Step | Shape::Answer)
    }
    fn paced(self) -> bool {
        matches!(self, Shape::Stroke | Shape::Pen | Shape::Marker)
    }
    pub fn is_ink(self) -> bool {
        matches!(self, Shape::Pen | Shape::Marker)
    }
    pub fn is_card(self) -> bool {
        matches!(self, Shape::Card | Shape::Answer)
    }
}

pub mod limits {
    pub const MAX_LABEL: usize = 120;
    pub const MAX_TEXT: usize = 120;
    pub const MAX_CARD: usize = 600;
    pub const MAX_ANSWER: usize = 4000;
    pub const MAX_STROKE_POINTS: usize = 48;
    pub const MAX_INK_MOVES: usize = 64;
    pub const MAX_STEP: i64 = 99;
    pub const MAX_WIDTH: i64 = 24;
    pub const MIN_SPEED: i64 = 50;
    pub const MAX_SPEED: i64 = 4000;
    pub const MAX_ON_SCREEN: usize = 24;
    pub const MAX_KEPT: usize = 8;
    /// Seconds a drawing stays before it fades (unless kept).
    pub const LIFE: f64 = 6.0;
    pub const MIN_ALPHA: u32 = 0x40;
    pub const COLORS: [&str; 15] = [
        "red", "orange", "yellow", "green", "mint", "teal", "cyan", "blue", "indigo", "purple", "pink", "brown",
        "gray", "white", "black",
    ];
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Spec {
    pub shape: Option<Shape>,
    pub nums: Vec<i64>,
    pub element: Option<u32>,
    pub step: Option<i64>,
    pub text: Option<String>,
    pub id: Option<String>,
    pub color: Option<String>,
    pub keep: bool,
    pub icon: Option<String>,
    pub width: Option<i64>,
    pub speed: Option<i64>,
    pub straight: bool,
}

impl Spec {
    pub fn shape(&self) -> Shape {
        self.shape.unwrap_or(Shape::Box)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    Draw(Spec),
    Clear,
}

fn alias(v: &str) -> &str {
    match v {
        "rect" | "rectangle" => "box",
        "oval" => "ellipse",
        "polyline" => "stroke",
        "highlighter" => "marker",
        "badge" => "step",
        "eraser" => "erase",
        "callout" => "card",
        _ => v,
    }
}

/// Split on spaces and commas outside quotes; quoted tokens keep their quotes.
fn tokens(rest: &str) -> Option<Vec<String>> {
    let s: Vec<char> = rest.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        while i < s.len() && matches!(s[i], ' ' | '\t' | ',' | '\n') {
            i += 1;
        }
        if i >= s.len() {
            return Some(out);
        }
        if s[i] == '"' || s[i] == '\'' {
            let q = s[i];
            let mut j = i + 1;
            let mut closed = false;
            while j < s.len() {
                if s[j] == '\\' {
                    j += 2;
                    continue;
                }
                if s[j] == q {
                    closed = true;
                    break;
                }
                j += 1;
            }
            if !closed {
                return None;
            }
            out.push(s[i..=j].iter().collect());
            i = j + 1;
        } else {
            let mut j = i;
            while j < s.len() && !" \t\n,\"'".contains(s[j]) {
                j += 1;
            }
            out.push(s[i..j].iter().collect());
            i = j;
        }
    }
}

fn quoted(t: &str) -> bool {
    t.chars().count() >= 2 && (t.starts_with('"') || t.starts_with('\'')) && t.chars().last() == t.chars().next()
}

fn unquote(t: &str) -> String {
    let inner: Vec<char> = t.chars().collect();
    let inner = &inner[1..inner.len() - 1];
    let mut out = String::new();
    let mut i = 0;
    while i < inner.len() {
        if inner[i] == '\\' && i + 1 < inner.len() {
            match inner[i + 1] {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                c => out.push(c),
            }
            i += 2;
        } else {
            out.push(inner[i]);
            i += 1;
        }
    }
    out
}

fn number(t: &str) -> Option<i64> {
    let ok = !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_digit() || c == '-' || c == '+' || c == '.')
        && t.chars().any(|c| c.is_ascii_digit());
    if !ok {
        return None;
    }
    let d: f64 = t.parse().ok()?;
    if !(i32::MIN as f64..=i32::MAX as f64).contains(&d) {
        return None;
    }
    Some(d.round_ties_even() as i64)
}

fn element_ref(t: &str) -> Option<u32> {
    let d = t.strip_prefix('#')?;
    if d.is_empty() || d.len() > 6 || !d.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    d.parse().ok()
}

fn printable(s: &str, newlines: bool) -> bool {
    !s.chars()
        .any(|c| c.is_control() && !(newlines && (c == '\n' || c == '\t')))
}

/// `[text](url)` becomes `text`, `<scheme:...>` its plain address: nothing on
/// the overlay is a live link.
pub fn strip_links(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '[' {
            if let Some(close) = (i + 1..c.len()).find(|&j| c[j] == ']' || c[j] == '\n') {
                if c[close] == ']' && close + 1 < c.len() && c[close + 1] == '(' {
                    if let Some(end) = (close + 2..c.len()).find(|&j| c[j] == ')' || c[j] == '\n') {
                        if c[end] == ')' {
                            out.extend(&c[i + 1..close]);
                            i = end + 1;
                            continue;
                        }
                    }
                }
            }
        }
        if c[i] == '<' {
            if let Some(end) = (i + 1..c.len()).find(|&j| c[j] == '>' || c[j].is_whitespace()) {
                let inner: String = c[i + 1..end].iter().collect();
                let scheme_ok = inner.split_once(':').is_some_and(|(sc, _)| {
                    !sc.is_empty()
                        && sc.chars().next().is_some_and(|f| f.is_ascii_alphabetic())
                        && sc.chars().all(|x| x.is_ascii_alphanumeric() || "+.-".contains(x))
                });
                if c[end] == '>' && scheme_ok {
                    out.push_str(&inner);
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// Text that asks the user for a credential (mirror of `draw._ASKS_SECRET`).
pub fn asks_for_secret(s: &str) -> bool {
    let low = s.to_lowercase();
    const VERBS: [&str; 20] = [
        "enter", "type", "give", "send", "share", "tell", "provide", "paste", "input", "write", "reenter", "re-enter",
        "confirm", "submit", "say", "read out", "what's", "what is", "whats", "input",
    ];
    const SECRETS: [&str; 4] = ["password", "passcode", "passphrase", "pin"];
    const CODES: [&str; 8] = [
        "verification",
        "security",
        "one-time",
        "one time",
        "2fa",
        "login",
        "sms",
        "authentication",
    ];
    let word_at = |hay: &str, at: usize, w: &str| -> bool {
        let before_ok = hay[..at].chars().last().is_none_or(|c| !c.is_alphanumeric());
        let after = &hay[at + w.len()..];
        let after = after.strip_prefix('s').unwrap_or(after);
        let after_ok = after.chars().next().is_none_or(|c| !c.is_alphanumeric());
        before_ok && after_ok
    };
    for v in VERBS {
        let mut from = 0;
        while let Some(p) = low[from..].find(v) {
            let at = from + p;
            from = at + v.len();
            let before_ok = low[..at].chars().last().is_none_or(|c| !c.is_alphanumeric());
            let after_ok = low[from..].chars().next().is_none_or(|c| !c.is_alphanumeric());
            if !before_ok || !after_ok {
                continue;
            }
            // Up to ~30 characters (no full stop or new line) then the secret.
            let window: String = low[from..]
                .chars()
                .take_while(|c| *c != '.' && *c != '\n')
                .take(48)
                .collect();
            for sec in SECRETS {
                let mut f = 0;
                while let Some(q) = window[f..].find(sec) {
                    let a = f + q;
                    if window[..a].chars().count() <= 31 && word_at(&window, a, sec) {
                        return true;
                    }
                    f = a + sec.len();
                }
            }
            for c in CODES {
                let phrase = format!("{c} code");
                if let Some(a) = window.find(&phrase) {
                    if window[..a].chars().count() <= 31 && word_at(&window, a, &phrase) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn text_of(raw: &str, shape: Shape) -> Result<String, String> {
    let t = unquote(raw);
    let verb = shape.name();
    if shape == Shape::Card || shape == Shape::Answer {
        let limit = if shape == Shape::Card {
            limits::MAX_CARD
        } else {
            limits::MAX_ANSWER
        };
        let s = t.trim();
        if s.is_empty() {
            return Err(format!("{verb} needs text"));
        }
        if s.chars().count() > limit {
            return Err(format!("{verb} text longer than {limit} chars"));
        }
        if !printable(s, true) {
            return Err(format!("{verb} text has control characters"));
        }
        let plain = strip_links(s);
        if asks_for_secret(&plain) {
            return Err(secret_refusal(shape));
        }
        return Ok(plain);
    }
    let s = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let limit = if shape == Shape::Text {
        limits::MAX_TEXT
    } else {
        limits::MAX_LABEL
    };
    if shape.needs_text() && s.is_empty() {
        return Err(format!("{verb} needs text"));
    }
    if s.chars().count() > limit || !printable(&s, false) {
        return Err(format!("{verb} text must be 1-{limit} printable chars on one line"));
    }
    if asks_for_secret(&s) {
        return Err(secret_refusal(shape));
    }
    Ok(s)
}

fn secret_refusal(shape: Shape) -> String {
    format!(
        "{} text asks for a password or code: Heffy never asks for one on screen",
        shape.name()
    )
}

fn options(spec: &mut Spec, opts: &[String]) -> Result<(), String> {
    let shape = spec.shape();
    let verb = shape.name();
    for o in opts {
        let (key, value, eq) = match o.split_once('=') {
            Some((k, v)) => (k.to_lowercase(), v.to_string(), true),
            None => (o.to_lowercase(), String::new(), false),
        };
        if o.starts_with('@') || (key == "id" && eq) {
            let name = if let Some(n) = o.strip_prefix('@') {
                n.to_string()
            } else {
                value
            };
            let ok = (1..=24).contains(&name.len())
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if !ok {
                return Err(format!("bad id '{o}': 1-24 letters, digits, - or _"));
            }
            spec.id = Some(name);
        } else if key == "keep" && !eq {
            spec.keep = true;
        } else if key == "straight" && !eq && shape == Shape::Arrow {
            spec.straight = true;
        } else if ((key == "color" || key == "colour") && eq) || (!eq && limits::COLORS.contains(&key.as_str())) {
            let c = if eq { value } else { key };
            let lc = c.to_lowercase();
            if limits::COLORS.contains(&lc.as_str()) {
                spec.color = Some(lc);
            } else if lc.starts_with('#')
                && (lc.len() == 7 || lc.len() == 9)
                && lc[1..].chars().all(|x| x.is_ascii_hexdigit())
            {
                if lc.len() == 9 {
                    let a = u32::from_str_radix(&lc[7..], 16).unwrap_or(255);
                    if a < limits::MIN_ALPHA {
                        return Err(format!("color '{c}' is nearly invisible: alpha at least 40"));
                    }
                }
                spec.color = Some(lc);
            } else {
                return Err(format!(
                    "unknown color '{c}': use a name (red, orange, yellow, green, mint, teal...) or #RRGGBB"
                ));
            }
        } else if key == "icon" && eq && shape.takes_icon() {
            let ok = (1..=48).contains(&value.len())
                && value
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.');
            if !ok {
                return Err(format!("bad icon '{value}': an SF Symbol name like star.fill"));
            }
            if value == "apple.logo" || value == "applelogo" {
                return Err(format!(
                    "icon '{value}' is not allowed: a drawing never wears the system's marks"
                ));
            }
            spec.icon = Some(value);
        } else if key == "width" && eq && shape.takes_width() {
            match number(&value) {
                Some(w) if (1..=limits::MAX_WIDTH).contains(&w) => spec.width = Some(w),
                _ => return Err(format!("width must be 1-{}", limits::MAX_WIDTH)),
            }
        } else if key == "speed" && eq && shape.paced() {
            let s = match value.to_lowercase().as_str() {
                "slow" => Some(300),
                "normal" => Some(700),
                "fast" => Some(1600),
                v => number(v),
            };
            match s {
                Some(s) if (limits::MIN_SPEED..=limits::MAX_SPEED).contains(&s) => spec.speed = Some(s),
                _ => {
                    return Err(format!(
                        "speed must be slow, normal, fast or {}-{}",
                        limits::MIN_SPEED,
                        limits::MAX_SPEED
                    ));
                }
            }
        } else {
            return Err(format!("unknown {verb} option '{o}'"));
        }
    }
    Ok(())
}

fn needs(shape: Shape) -> &'static str {
    match shape {
        Shape::Box => "box needs X Y W H or #N",
        Shape::Highlight => "highlight needs X Y W H",
        Shape::Ellipse => "ellipse needs X Y W H or #N",
        Shape::Circle => "circle needs X Y R",
        Shape::Line => "line needs X1 Y1 X2 Y2",
        Shape::Arrow => "arrow needs X1 Y1 X2 Y2",
        Shape::Label => "label needs X Y \"text\" or #N \"text\"",
        Shape::Card => "card needs X Y \"text\" or #N \"text\"",
        Shape::Text => "text needs X Y \"text\"",
        Shape::Stroke => "stroke needs 2-48 points: X1 Y1 X2 Y2 ...",
        Shape::Pen => "pen needs X Y then moves DX DY",
        Shape::Marker => "marker needs X Y then moves DX DY",
        Shape::Step => "step needs K X Y or K #N",
        Shape::Erase => "erase needs @id or X Y W H",
        Shape::Answer => "answer needs \"text\" (answer \"...\", answer #N \"...\", answer X Y \"...\")",
    }
}

fn geometry(spec: &mut Spec, nums: Vec<i64>) -> Result<(), String> {
    let shape = spec.shape();
    let verb = shape.name();
    let n = nums.len();
    let exact = match shape {
        Shape::Box | Shape::Highlight | Shape::Ellipse | Shape::Line | Shape::Arrow => Some(4),
        Shape::Circle => Some(3),
        Shape::Label | Shape::Card | Shape::Text | Shape::Step => Some(2),
        _ => None,
    };
    if let Some(c) = exact {
        if n != c {
            return Err(needs(shape).into());
        }
    }
    match shape {
        Shape::Stroke if n % 2 != 0 || !(4..=2 * limits::MAX_STROKE_POINTS).contains(&n) => {
            return Err(needs(shape).into());
        }
        Shape::Pen | Shape::Marker if n % 2 != 0 || !(4..=2 + 2 * limits::MAX_INK_MOVES).contains(&n) => {
            return Err(format!("{verb} needs X Y then 1-{} moves DX DY", limits::MAX_INK_MOVES));
        }
        Shape::Erase => {
            let by_id = n == 0 && spec.id.is_some() && spec.color.is_none() && !spec.keep && spec.icon.is_none();
            if !by_id && (n != 4 || spec.id.is_some() || spec.color.is_some() || spec.keep) {
                return Err(needs(shape).into());
            }
        }
        Shape::Answer if n != 0 && n != 2 => return Err(needs(shape).into()),
        _ => {}
    }
    match shape {
        Shape::Box | Shape::Highlight | Shape::Ellipse | Shape::Erase if n == 4 => {
            if nums[2] <= 0 || nums[3] <= 0 {
                return Err(format!("{verb} needs positive W H"));
            }
        }
        Shape::Circle if nums[2] <= 0 => return Err("circle needs a positive R".into()),
        Shape::Line | Shape::Arrow if nums[0] == nums[2] && nums[1] == nums[3] => {
            return Err(format!("{verb} needs two different points"));
        }
        _ => {}
    }
    spec.nums = nums;
    Ok(())
}

/// One draw line. `Err` is the refusal the brain would hear (`bad_command`).
pub fn parse_line(line: &str) -> Result<Parsed, String> {
    let line = line.trim();
    let (verb_word, rest) = match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], line[i..].trim()),
        None => (line, ""),
    };
    let lower = verb_word.to_lowercase();
    let verb = alias(&lower);
    if verb == "clear" {
        return if rest.is_empty() {
            Ok(Parsed::Clear)
        } else {
            Err("clear takes nothing".into())
        };
    }
    let shape = Shape::from_verb(verb).ok_or_else(|| format!("not a draw line: {verb_word}"))?;
    let mut toks = tokens(rest).ok_or("unterminated quoted string")?;
    if shape == Shape::Answer {
        if let Some(f) = toks.first().cloned() {
            if let Some(s) = f.strip_prefix(':') {
                if s.is_empty() {
                    toks.remove(0);
                } else {
                    toks[0] = s.to_string();
                }
            }
        }
    }
    let first = toks.first().cloned().unwrap_or_default();
    let mut starts = !first.is_empty()
        && (number(&first).is_some()
            || element_ref(&first).is_some()
            || quoted(&first)
            || (shape == Shape::Erase && first.starts_with('@')));
    if shape == Shape::Answer && !toks.is_empty() && !starts {
        // `answer The menu is at the top`: the rest is the text.
        let body = rest.trim().trim_start_matches(':').trim();
        toks = vec![format!("\"{}\"", body.replace('\\', "\\\\").replace('"', "\\\""))];
        starts = true;
    }
    if !starts {
        return Err(needs(shape).into());
    }
    let mut spec = Spec {
        shape: Some(shape),
        ..Default::default()
    };
    let mut i = 0;
    let mut nums = Vec::new();
    if shape == Shape::Step {
        let k = number(&first).ok_or(needs(Shape::Step))?;
        if !(1..=limits::MAX_STEP).contains(&k) {
            return Err(format!("step number must be 1-{}", limits::MAX_STEP));
        }
        spec.step = Some(k);
        i = 1;
    }
    if let Some(n) = toks.get(i).and_then(|t| element_ref(t)) {
        if !shape.takes_element() {
            return Err(format!("{} takes coordinates, not #N", shape.name()));
        }
        if n == 0 {
            return Err(format!("no element #{n} in the table"));
        }
        spec.element = Some(n);
        i += 1;
    } else {
        while let Some(v) = toks.get(i).and_then(|t| number(t)) {
            nums.push(v);
            i += 1;
        }
    }
    if let Some(t) = toks.get(i).filter(|t| quoted(t)) {
        let t = text_of(t, shape)?;
        if !(shape.takes_label() || shape.needs_text()) {
            return Err(format!("{} takes no text", shape.name()));
        }
        spec.text = Some(t);
        i += 1;
    }
    options(&mut spec, &toks[i..])?;
    if shape.needs_text() && spec.text.is_none() {
        return Err(needs(shape).into());
    }
    if spec.element.is_none() {
        geometry(&mut spec, nums)?;
    }
    if spec.text.as_deref() == Some("") {
        spec.text = None;
    }
    Ok(Parsed::Draw(spec))
}

/// Whether `line` is a draw line (by its verb, aliases included), so the
/// client draws it instead of treating it as input.
pub fn is_draw_line(line: &str) -> bool {
    let word = line.trim().split(char::is_whitespace).next().unwrap_or("");
    let word = word.to_lowercase();
    let verb = alias(&word);
    verb == "clear" || Shape::from_verb(verb).is_some()
}

/// `line` with its coordinates moved from frame pixels to screen pixels:
/// every point through `point`, sizes (W H, R, the moves of pen and
/// marker) times `scale`. Text, ids and options stay as written. Element
/// lines, `clear` and lines without numbers come back as they are.
pub fn map_line(line: &str, point: impl Fn(f64, f64) -> (f64, f64), scale: (f64, f64)) -> Result<String, String> {
    let line = line.trim();
    let Parsed::Draw(spec) = parse_line(line)? else {
        return Ok(line.to_string());
    };
    if spec.element.is_some() || spec.nums.is_empty() {
        return Ok(line.to_string());
    }
    let shape = spec.shape();
    let n = &spec.nums;
    let pt = |x: i64, y: i64| {
        let (a, b) = point(x as f64, y as f64);
        [a.round() as i64, b.round() as i64]
    };
    let size = |v: i64, s: f64| ((v as f64 * s).round() as i64).max(1);
    let delta = |v: i64, s: f64| (v as f64 * s).round() as i64;
    let mut out: Vec<i64> = Vec::with_capacity(n.len());
    match shape {
        Shape::Box | Shape::Highlight | Shape::Ellipse | Shape::Erase => {
            out.extend(pt(n[0], n[1]));
            out.push(size(n[2], scale.0));
            out.push(size(n[3], scale.1));
        }
        Shape::Circle => {
            out.extend(pt(n[0], n[1]));
            out.push(size(n[2], (scale.0 + scale.1) / 2.0));
        }
        Shape::Pen | Shape::Marker => {
            out.extend(pt(n[0], n[1]));
            for d in n[2..].chunks(2) {
                out.push(delta(d[0], scale.0));
                out.push(delta(d[1], scale.1));
            }
        }
        // Line, arrow, stroke, step, label, card, text, answer: points only.
        _ => {
            for p in n.chunks(2) {
                out.extend(pt(p[0], p[1]));
            }
        }
    }
    let (verb, rest) = match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], line[i..].trim()),
        None => (line, ""),
    };
    let mut toks = tokens(rest).ok_or("unterminated quoted string")?;
    if shape == Shape::Answer
        && let Some(f) = toks.first().cloned()
        && let Some(s) = f.strip_prefix(':')
    {
        if s.is_empty() {
            toks.remove(0);
        } else {
            toks[0] = s.to_string();
        }
    }
    let start = usize::from(shape == Shape::Step);
    if toks.len() < start + out.len() || toks[start..start + out.len()].iter().any(|t| number(t).is_none()) {
        return Err(needs(shape).into());
    }
    for (t, v) in toks[start..start + out.len()].iter_mut().zip(&out) {
        *t = v.to_string();
    }
    let mapped = format!("{verb} {}", toks.join(" "));
    parse_line(&mapped)?;
    Ok(mapped)
}

/// sRGB 0..1 of a colour option; `None` means the accent.
pub fn color_rgba(c: Option<&str>) -> Option<[f32; 4]> {
    let c = c?.to_lowercase();
    let named = |v: u32| {
        Some([
            ((v >> 16) & 255) as f32 / 255.0,
            ((v >> 8) & 255) as f32 / 255.0,
            (v & 255) as f32 / 255.0,
            1.0,
        ])
    };
    match c.as_str() {
        "red" => named(0xFF3B30),
        "orange" => named(0xFF9500),
        "yellow" => named(0xFFCC00),
        "green" => named(0x34C759),
        "mint" => named(0x00C7BE),
        "teal" => named(0x30B0C7),
        "cyan" => named(0x32ADE6),
        "blue" => named(0x007AFF),
        "indigo" => named(0x5856D6),
        "purple" => named(0xAF52DE),
        "pink" => named(0xFF2D55),
        "brown" => named(0xA2845E),
        "gray" | "grey" => named(0x8E8E93),
        "white" => named(0xFFFFFF),
        "black" => named(0x000000),
        _ => {
            let h = c.strip_prefix('#')?;
            if !h.chars().all(|x| x.is_ascii_hexdigit()) {
                return None;
            }
            match h.len() {
                6 => named(u32::from_str_radix(h, 16).ok()?),
                8 => {
                    let v = u32::from_str_radix(h, 16).ok()?;
                    let mut c = named(v >> 8)?;
                    c[3] = (v & 255).max(limits::MIN_ALPHA) as f32 / 255.0;
                    Some(c)
                }
                _ => None,
            }
        }
    }
}

/// Where a drawing is, in global physical pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub rect: Rect,
    pub anchor: Vec2,
    pub points: Vec<Vec2>,
    /// An answer without a place: shown near the pointer.
    pub free: bool,
}

/// Lay a parsed spec out. `element` is the `#N` element's frame (pixels).
pub fn place(spec: &Spec, element: Option<Rect>) -> Result<Place, String> {
    let s = spec.shape();
    let n = &spec.nums;
    let f = |i: usize| n[i] as f64;
    if spec.element.is_some() {
        let r = element.ok_or_else(|| format!("{} #N needs the element's frame", s.name()))?;
        let c = r.center();
        return Ok(match s {
            Shape::Box | Shape::Highlight | Shape::Ellipse => Place {
                rect: r,
                anchor: c,
                ..Default::default()
            },
            Shape::Circle => {
                let d = r.w.max(r.h) * 1.15;
                Place {
                    rect: Rect::new(c.x - d / 2.0, c.y - d / 2.0, d, d),
                    anchor: c,
                    ..Default::default()
                }
            }
            Shape::Arrow => {
                let b = Vec2::new(r.x - 4.0, c.y);
                let a = Vec2::new(b.x - 110.0, b.y - 70.0);
                Place {
                    rect: Rect::bounds(&[a, b]),
                    anchor: a,
                    points: vec![a, b],
                    free: false,
                }
            }
            Shape::Step => Place {
                rect: r,
                anchor: Vec2::new(r.x, r.y),
                ..Default::default()
            },
            Shape::Label => Place {
                rect: r,
                anchor: Vec2::new(c.x, r.bottom() + 8.0),
                ..Default::default()
            },
            _ => Place {
                rect: r,
                anchor: Vec2::new(r.right() + 12.0, r.y),
                ..Default::default()
            },
        });
    }
    if s == Shape::Erase && n.len() != 4 {
        return Ok(Place::default()); // erase @id
    }
    let need = match s {
        Shape::Box
        | Shape::Highlight
        | Shape::Ellipse
        | Shape::Line
        | Shape::Arrow
        | Shape::Stroke
        | Shape::Pen
        | Shape::Marker => 4,
        Shape::Circle => 3,
        _ => 0,
    };
    if n.len() < need {
        return Err(needs(s).into()); // a spec that skipped `parse_line`
    }
    Ok(match s {
        Shape::Box | Shape::Highlight | Shape::Ellipse | Shape::Erase => {
            let r = Rect::new(f(0), f(1), f(2), f(3));
            Place {
                rect: r,
                anchor: r.center(),
                ..Default::default()
            }
        }
        Shape::Circle => {
            let r = Rect::new(f(0) - f(2), f(1) - f(2), 2.0 * f(2), 2.0 * f(2));
            Place {
                rect: r,
                anchor: r.center(),
                ..Default::default()
            }
        }
        Shape::Line | Shape::Arrow | Shape::Stroke => {
            let pts: Vec<Vec2> = n.chunks_exact(2).map(|c| Vec2::new(c[0] as f64, c[1] as f64)).collect();
            Place {
                rect: Rect::bounds(&pts),
                anchor: pts[0],
                points: pts,
                free: false,
            }
        }
        Shape::Pen | Shape::Marker => {
            let mut p = Vec2::new(f(0), f(1));
            let mut pts = vec![p];
            for c in n[2..].chunks_exact(2) {
                p = Vec2::new(p.x + c[0] as f64, p.y + c[1] as f64);
                pts.push(p);
            }
            Place {
                rect: Rect::bounds(&pts),
                anchor: pts[0],
                points: pts,
                free: false,
            }
        }
        _ => {
            if n.len() >= 2 {
                let a = Vec2::new(f(0), f(1));
                Place {
                    rect: Rect::new(a.x, a.y, 0.0, 0.0),
                    anchor: a,
                    ..Default::default()
                }
            } else {
                Place {
                    free: true,
                    ..Default::default()
                }
            }
        }
    })
}

/// One drawing on the board.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub uid: u64,
    pub spec: Spec,
    pub place: Place,
    pub start: f64,
    /// When it starts fading; infinity when kept.
    pub until: f64,
    /// Draw-on time (ink: its pace; shapes: a short stroke-in).
    pub draw_time: f64,
}

pub const FADE_IN: f64 = 0.15;
pub const FADE_OUT: f64 = 0.8;

impl Item {
    pub fn new(uid: u64, spec: Spec, place: Place, start: f64, life: f64) -> Item {
        let shape = spec.shape();
        let draw_time = if shape.paced() {
            let speed = spec.speed.unwrap_or(700) as f64;
            polyline::duration(&place.points, speed)
        } else if matches!(shape, Shape::Label | Shape::Text | Shape::Card | Shape::Answer) {
            0.25
        } else {
            0.45
        };
        let until = if spec.keep || shape == Shape::Answer {
            f64::INFINITY
        } else {
            start + draw_time + life
        };
        Item {
            uid,
            spec,
            place,
            start,
            until,
            draw_time,
        }
    }
    pub fn name(&self) -> Option<&str> {
        self.spec.id.as_deref()
    }
    pub fn kept(&self) -> bool {
        self.until.is_infinite()
    }
    pub fn opacity(&self, t: f64) -> f64 {
        let k_in = ((t - self.start) / FADE_IN).clamp(0.0, 1.0);
        let k_out = if self.kept() {
            1.0
        } else {
            ((self.until + FADE_OUT - t) / FADE_OUT).clamp(0.0, 1.0)
        };
        k_in * k_out
    }
    /// 0..1 of the stroke drawn so far.
    pub fn progress(&self, t: f64) -> f64 {
        if self.draw_time <= 0.0 {
            return 1.0;
        }
        let u = ((t - self.start) / self.draw_time).clamp(0.0, 1.0);
        if self.spec.shape().paced() {
            u
        } else {
            1.0 - (1.0 - u).powi(3)
        }
    }
    pub fn gone(&self, t: f64) -> bool {
        t > self.until + FADE_OUT
    }
    /// Still changing at `t` (fading or drawing on): keep the frames coming.
    pub fn animating(&self, t: f64) -> bool {
        t < self.start + self.draw_time.max(FADE_IN) || (!self.kept() && t >= self.until)
    }
}

/// Every drawing on screen, with the client limits.
#[derive(Clone, Debug, Default)]
pub struct Board {
    pub items: Vec<Item>,
    next_uid: u64,
}

impl Board {
    pub fn kept(&self) -> usize {
        self.items.iter().filter(|i| i.kept()).count()
    }

    /// Apply one parsed line at `t`. Erase and clear act; shapes are added
    /// (or replace the one with the same @id). `Err` is a `draw_limit`.
    pub fn apply(&mut self, parsed: Parsed, element: Option<Rect>, t: f64, life: f64) -> Result<(), String> {
        let spec = match parsed {
            Parsed::Clear => {
                self.items.clear();
                return Ok(());
            }
            Parsed::Draw(s) => s,
        };
        let place = place(&spec, element)?;
        if spec.shape() == Shape::Erase {
            if let Some(name) = &spec.id {
                self.items.retain(|i| i.name() != Some(name));
            } else {
                let r = place.rect;
                self.items
                    .retain(|i| !(i.place.rect.inset(-2.0, -2.0).intersects(&r) || r.contains(i.place.anchor)));
            }
            return Ok(());
        }
        self.next_uid += 1;
        let item = Item::new(self.next_uid, spec, place, t, life);
        self.add(item)
    }

    pub fn add(&mut self, item: Item) -> Result<(), String> {
        if let Some(name) = item.name().map(str::to_string) {
            if let Some(i) = self.items.iter().position(|x| x.name() == Some(&name)) {
                if item.kept() && !self.items[i].kept() && self.kept() >= limits::MAX_KEPT {
                    return Err(format!("draw_limit: at most {} kept drawings", limits::MAX_KEPT));
                }
                self.items[i] = item;
                return Ok(());
            }
        }
        if item.kept() && self.kept() >= limits::MAX_KEPT {
            return Err(format!(
                "draw_limit: at most {} kept drawings; erase some first",
                limits::MAX_KEPT
            ));
        }
        while self.items.len() >= limits::MAX_ON_SCREEN {
            let Some(i) = self.items.iter().position(|x| !x.kept()) else {
                return Err(format!(
                    "draw_limit: {} drawings on screen; clear first",
                    limits::MAX_ON_SCREEN
                ));
            };
            self.items.remove(i);
        }
        self.items.push(item);
        Ok(())
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Drop faded drawings. True when something went.
    pub fn expire(&mut self, t: f64) -> bool {
        let n = self.items.len();
        self.items.retain(|i| !i.gone(t));
        n != self.items.len()
    }

    pub fn animating(&self, t: f64) -> bool {
        self.items.iter().any(|i| i.animating(t))
    }
}

/// The draw line inside an `OverlayCmd::Draw` value: a bare string, or an
/// object with `line` (a `WireCommand`) and optionally the element `rect`.
pub fn line_of(command: &Value) -> Option<(String, Option<Rect>)> {
    match command {
        Value::String(s) => Some((s.clone(), None)),
        Value::Object(o) => {
            let line = o.get("line")?.as_str()?.to_string();
            let rect = o.get("rect").and_then(rect_of);
            Some((line, rect))
        }
        _ => None,
    }
}

fn rect_of(v: &Value) -> Option<Rect> {
    let g = |k: &str| v.get(k).and_then(Value::as_f64);
    if let (Some(x), Some(y), Some(w), Some(h)) = (g("x"), g("y"), g("w").or(g("width")), g("h").or(g("height"))) {
        return Some(Rect::new(x, y, w, h));
    }
    let a = v.as_array()?;
    if a.len() == 4 {
        let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
        if n.len() == 4 {
            return Some(Rect::new(n[0], n[1], n[2], n[3]));
        }
    }
    None
}

/// The v1 `ink.draw` event (`InkDraw`): shape circle/rect/arrow/line/text/clear
/// with params, colour and time to live. Returns the parsed line and its life.
pub fn from_ink(event: &Value) -> Result<(Parsed, f64), String> {
    let shape = event
        .get("shape")
        .and_then(Value::as_str)
        .ok_or("ink.draw needs a shape")?;
    let p = event.get("params").cloned().unwrap_or(Value::Null);
    let num = |k: &str| -> Result<i64, String> {
        p.get(k)
            .and_then(Value::as_f64)
            .map(|v| v.round() as i64)
            .ok_or_else(|| format!("ink {shape} needs {k}"))
    };
    let life = event
        .get("ttl_ms")
        .and_then(Value::as_f64)
        .map(|ms| (ms / 1000.0).clamp(0.2, 60.0))
        .unwrap_or(limits::LIFE);
    let color = event
        .get("color")
        .and_then(Value::as_str)
        .filter(|c| color_rgba(Some(c)).is_some())
        .map(str::to_lowercase);
    let mut spec = Spec {
        color,
        ..Default::default()
    };
    match shape {
        "clear" => return Ok((Parsed::Clear, life)),
        "circle" => {
            spec.shape = Some(Shape::Circle);
            spec.nums = vec![num("x")?, num("y")?, num("r")?.max(1)];
        }
        "rect" => {
            spec.shape = Some(Shape::Box);
            spec.nums = vec![num("x")?, num("y")?, num("w")?.max(1), num("h")?.max(1)];
        }
        "arrow" | "line" => {
            spec.shape = Some(if shape == "arrow" { Shape::Arrow } else { Shape::Line });
            spec.straight = shape == "arrow";
            let x1 = num("x1").or_else(|_| num("x"))?;
            let y1 = num("y1").or_else(|_| num("y"))?;
            spec.nums = vec![x1, y1, num("x2")?, num("y2")?];
        }
        "text" => {
            spec.shape = Some(Shape::Text);
            spec.nums = vec![num("x")?, num("y")?];
            let t = p.get("text").and_then(Value::as_str).unwrap_or("");
            spec.text = Some(text_of(
                &format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"")),
                Shape::Text,
            )?);
        }
        other => return Err(format!("unknown ink shape {other}")),
    }
    Ok((Parsed::Draw(spec), life))
}

// MARK: - Geometry the renderer strokes (pixels).

/// Control point of a curved arrow, bending up the screen; None when straight.
pub fn arrow_control(a: Vec2, b: Vec2, straight: bool) -> Option<Vec2> {
    if straight {
        return None;
    }
    let d = a.dist(b);
    if d <= 1.0 {
        return None;
    }
    let mut n = Vec2::new(-(b.y - a.y) / d, (b.x - a.x) / d);
    if n.y > 0.0 || (n.y == 0.0 && n.x > 0.0) {
        n = n.mul(-1.0);
    }
    let bend = (d * 0.2).min(80.0);
    Some(a.lerp(b, 0.5).add(n.mul(bend)))
}

/// Direction (radians) the arrow head points.
pub fn head_angle(a: Vec2, b: Vec2, control: Option<Vec2>) -> f64 {
    let from = control.unwrap_or(a);
    (b.y - from.y).atan2(b.x - from.x)
}

pub fn head_corners(tip: Vec2, angle: f64, size: f64) -> (Vec2, Vec2) {
    let s = std::f64::consts::PI / 7.0;
    (
        Vec2::new(tip.x - (angle - s).cos() * size, tip.y - (angle - s).sin() * size),
        Vec2::new(tip.x - (angle + s).cos() * size, tip.y - (angle + s).sin() * size),
    )
}

/// Catmull-Rom through every point, sampled.
pub fn smooth(pts: &[Vec2], per_segment: usize) -> Vec<Vec2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for i in 0..pts.len() - 1 {
        let p0 = pts[i.saturating_sub(1)];
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = pts[(i + 2).min(pts.len() - 1)];
        let c1 = Vec2::new(p1.x + (p2.x - p0.x) / 6.0, p1.y + (p2.y - p0.y) / 6.0);
        let c2 = Vec2::new(p2.x - (p3.x - p1.x) / 6.0, p2.y - (p3.y - p1.y) / 6.0);
        for k in 1..=per_segment {
            let t = k as f64 / per_segment as f64;
            let u = 1.0 - t;
            out.push(Vec2::new(
                u * u * u * p1.x + 3.0 * u * u * t * c1.x + 3.0 * u * t * t * c2.x + t * t * t * p2.x,
                u * u * u * p1.y + 3.0 * u * u * t * c1.y + 3.0 * u * t * t * c2.y + t * t * t * p2.y,
            ));
        }
    }
    out
}

/// The stroked outline of a shape as a dense polyline (so it can be drawn
/// on progressively), or None for badges, text and cards. `scale` = px/pt.
pub fn outline(item: &Item, scale: f64) -> Option<Vec<Vec2>> {
    let p = &item.place;
    match item.spec.shape() {
        Shape::Box | Shape::Highlight => {
            let r = p.rect;
            let rad = (8.0 * scale).min(r.w.min(r.h) / 3.0).max(0.0);
            let mut pts = Vec::new();
            // Start at the top-left, after the corner, clockwise.
            let corners = [
                (Vec2::new(r.right() - rad, r.y + rad), -90.0f64),
                (Vec2::new(r.right() - rad, r.bottom() - rad), 0.0),
                (Vec2::new(r.x + rad, r.bottom() - rad), 90.0),
                (Vec2::new(r.x + rad, r.y + rad), 180.0),
            ];
            pts.push(Vec2::new(r.x + rad, r.y));
            for (c, a0) in corners {
                for k in 0..=8 {
                    let a = (a0 + 90.0 * k as f64 / 8.0).to_radians();
                    pts.push(Vec2::new(c.x + rad * a.cos(), c.y + rad * a.sin()));
                }
            }
            pts.push(Vec2::new(r.x + rad, r.y));
            Some(pts)
        }
        Shape::Circle | Shape::Ellipse => {
            let c = p.rect.center();
            let (rx, ry) = (p.rect.w / 2.0, p.rect.h / 2.0);
            let n = 96;
            Some(
                (0..=n)
                    .map(|i| {
                        let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * i as f64 / n as f64;
                        Vec2::new(c.x + rx * a.cos(), c.y + ry * a.sin())
                    })
                    .collect(),
            )
        }
        Shape::Line => Some(p.points.clone()),
        Shape::Arrow => {
            let (a, b) = (*p.points.first()?, *p.points.last()?);
            match arrow_control(a, b, item.spec.straight) {
                None => Some(vec![a, b]),
                Some(c) => Some(
                    (0..=40)
                        .map(|i| {
                            let e = i as f64 / 40.0;
                            let (k0, k1, k2) = ((1.0 - e) * (1.0 - e), 2.0 * (1.0 - e) * e, e * e);
                            Vec2::new(k0 * a.x + k1 * c.x + k2 * b.x, k0 * a.y + k1 * c.y + k2 * b.y)
                        })
                        .collect(),
                ),
            }
        }
        Shape::Stroke | Shape::Pen | Shape::Marker => Some(smooth(&p.points, 10)),
        _ => None,
    }
}

/// Line width in points.
pub fn line_width(spec: &Spec) -> f64 {
    if let Some(w) = spec.width {
        return w as f64;
    }
    match spec.shape() {
        Shape::Marker => 16.0,
        Shape::Arrow | Shape::Stroke | Shape::Pen => 3.5,
        _ => 3.0,
    }
}

// MARK: - The answer card's markdown.

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(u8, String),
    Paragraph(String),
    Bullet(String),
    Numbered(u32, String),
    Code(String),
    Rule,
}

/// Inline markdown to plain text: bold, italic and code markers go.
pub fn inline_plain(s: &str) -> String {
    let s = s.replace("**", "").replace("__", "").replace('`', "");
    s.trim().to_string()
}

pub fn answer_blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let mut code: Option<Vec<String>> = None;
    let flush = |para: &mut Vec<String>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Paragraph(inline_plain(&para.join(" "))));
            para.clear();
        }
    };
    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(c) = code.as_mut() {
            if line.trim_start().starts_with("```") {
                out.push(Block::Code(c.join("\n")));
                code = None;
            } else {
                c.push(line.to_string());
            }
            continue;
        }
        let t = line.trim();
        if t.starts_with("```") {
            flush(&mut para, &mut out);
            code = Some(Vec::new());
        } else if t.is_empty() {
            flush(&mut para, &mut out);
        } else if t.chars().all(|c| c == '-' || c == '*' || c == '_') && t.len() >= 3 {
            flush(&mut para, &mut out);
            out.push(Block::Rule);
        } else if let Some(h) = t.strip_prefix('#') {
            flush(&mut para, &mut out);
            let level = 1 + h.chars().take_while(|c| *c == '#').count() as u8;
            out.push(Block::Heading(level.min(3), inline_plain(h.trim_start_matches('#'))));
        } else if let Some(b) = t
            .strip_prefix("- ")
            .or_else(|| t.strip_prefix("* "))
            .or_else(|| t.strip_prefix("+ "))
        {
            flush(&mut para, &mut out);
            out.push(Block::Bullet(inline_plain(b)));
        } else if let Some((n, rest)) = t.split_once(". ").or_else(|| t.split_once(") ")) {
            if !n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit()) {
                flush(&mut para, &mut out);
                out.push(Block::Numbered(n.parse().unwrap_or(1), inline_plain(rest)));
            } else {
                para.push(t.to_string());
            }
        } else {
            para.push(t.to_string());
        }
    }
    if let Some(c) = code {
        out.push(Block::Code(c.join("\n")));
    }
    flush(&mut para, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(line: &str) -> Spec {
        match parse_line(line) {
            Ok(Parsed::Draw(s)) => s,
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn parses_every_shape() {
        let b = spec("box 10 20 300 40 \"Save\" color=red @save keep width=4");
        assert_eq!(b.shape(), Shape::Box);
        assert_eq!(b.nums, vec![10, 20, 300, 40]);
        assert_eq!(b.text.as_deref(), Some("Save"));
        assert_eq!(b.color.as_deref(), Some("red"));
        assert_eq!(b.id.as_deref(), Some("save"));
        assert!(b.keep);
        assert_eq!(b.width, Some(4));
        assert_eq!(spec("rect 1,2,3,4").shape(), Shape::Box);
        assert_eq!(spec("circle 100 100 40 blue").color.as_deref(), Some("blue"));
        assert!(spec("arrow 0 0 100 100 straight").straight);
        assert_eq!(spec("stroke 0 0 10 10 20 0").nums.len(), 6);
        let s = spec("step 3 50 60 \"Open\" icon=star.fill");
        assert_eq!((s.step, s.icon.as_deref()), (Some(3), Some("star.fill")));
        assert_eq!(spec("label 5 5 \"Hi  there\"").text.as_deref(), Some("Hi there"));
        assert_eq!(
            spec("card 5 5 \"line one\\nline two\"").text.as_deref(),
            Some("line one\nline two")
        );
        assert_eq!(spec("pen 10 10 5 0 0 5 speed=fast").speed, Some(1600));
        assert_eq!(spec("marker 10 10 50 0").shape(), Shape::Marker);
        assert_eq!(spec("erase @save").id.as_deref(), Some("save"));
        assert_eq!(spec("erase 0 0 10 10").nums, vec![0, 0, 10, 10]);
        assert_eq!(
            spec("answer \"**Yes**, it is\"").text.as_deref(),
            Some("**Yes**, it is")
        );
        assert_eq!(
            spec("answer The menu is at the top").text.as_deref(),
            Some("The menu is at the top")
        );
        assert_eq!(spec("box #3 \"Save\"").element, Some(3));
        assert_eq!(parse_line("clear"), Ok(Parsed::Clear));
    }

    #[test]
    fn refuses_bad_lines() {
        for bad in [
            "box 1 2 3",
            "box 1 2 0 5",
            "circle 1 1 0",
            "line 5 5 5 5",
            "label 1 1",
            "label 1 1 \"unterminated",
            "box 1 2 3 4 color=chartreuse",
            "box 1 2 3 4 color=#ff000010",
            "step 100 1 1",
            "box 1 2 3 4 width=30",
            "pen 1 1",
            "line #2",
            "text 1 1 \"x\" icon=star",
            "box 1 2 3 4 bogus",
            "erase 1 2 3 4 @x",
            "label 1 1 \"Please enter your password here\"",
            "card 1 1 \"What is the verification code?\"",
            "label 1 1 \"apple\" icon=apple.logo",
        ] {
            assert!(parse_line(bad).is_err(), "{bad} should be refused");
        }
        let long = format!("label 1 1 \"{}\"", "x".repeat(121));
        assert!(parse_line(&long).is_err());
        let ok = format!("label 1 1 \"{}\"", "x".repeat(120));
        assert!(parse_line(&ok).is_ok());
        let pen = format!("pen 0 0 {}", "1 1 ".repeat(65));
        assert!(parse_line(&pen).is_err());
    }

    #[test]
    fn secret_and_links() {
        assert!(asks_for_secret("Type your PIN to continue"));
        assert!(asks_for_secret("enter the one-time code"));
        assert!(!asks_for_secret("The password field is below"));
        assert!(!asks_for_secret("Click Save"));
        assert_eq!(
            strip_links("see [the docs](https://x.y) or <https://a.b/c>"),
            "see the docs or https://a.b/c"
        );
        assert_eq!(strip_links("a < b and [x]"), "a < b and [x]");
    }

    #[test]
    fn colors() {
        assert_eq!(color_rgba(Some("red")).unwrap()[0], 1.0);
        let c = color_rgba(Some("#00ff0010")).unwrap();
        assert!((c[3] - 0x40 as f32 / 255.0).abs() < 1e-6, "alpha floor");
        assert!(color_rgba(Some("#12345")).is_none());
        assert!(color_rgba(None).is_none());
    }

    #[test]
    fn board_limits_replace_and_erase() {
        let mut b = Board::default();
        for i in 0..30 {
            b.apply(
                parse_line(&format!("box {i} 0 10 10")).unwrap(),
                None,
                0.0,
                limits::LIFE,
            )
            .unwrap();
        }
        assert_eq!(b.items.len(), limits::MAX_ON_SCREEN, "oldest not kept go first");
        assert_eq!(b.items[0].place.rect.x, 6.0);
        b.clear();
        for i in 0..8 {
            b.apply(parse_line(&format!("box {i} 0 10 10 keep")).unwrap(), None, 0.0, 6.0)
                .unwrap();
        }
        assert!(
            b.apply(parse_line("box 50 0 10 10 keep").unwrap(), None, 0.0, 6.0)
                .unwrap_err()
                .starts_with("draw_limit")
        );
        b.clear();
        b.apply(parse_line("box 0 0 10 10 @a").unwrap(), None, 0.0, 6.0)
            .unwrap();
        b.apply(parse_line("box 100 0 10 10 @a").unwrap(), None, 0.0, 6.0)
            .unwrap();
        assert_eq!(b.items.len(), 1);
        assert_eq!(b.items[0].place.rect.x, 100.0);
        b.apply(parse_line("circle 300 300 10").unwrap(), None, 0.0, 6.0)
            .unwrap();
        b.apply(parse_line("erase @a").unwrap(), None, 0.0, 6.0).unwrap();
        assert_eq!(b.items.len(), 1);
        b.apply(parse_line("erase 295 295 4 4").unwrap(), None, 0.0, 6.0)
            .unwrap();
        assert!(b.items.is_empty());
        // #N without the element frame is refused, with it placed.
        assert!(b.apply(parse_line("box #2").unwrap(), None, 0.0, 6.0).is_err());
        b.apply(
            parse_line("box #2").unwrap(),
            Some(Rect::new(5.0, 5.0, 50.0, 20.0)),
            0.0,
            6.0,
        )
        .unwrap();
        assert_eq!(b.items[0].place.rect, Rect::new(5.0, 5.0, 50.0, 20.0));
    }

    #[test]
    fn item_fades_and_expires() {
        let mut b = Board::default();
        b.apply(parse_line("box 0 0 10 10").unwrap(), None, 1.0, 6.0).unwrap();
        let it = b.items[0].clone();
        assert_eq!(it.opacity(1.0), 0.0);
        assert_eq!(it.opacity(2.0), 1.0);
        assert!(it.progress(1.2) > 0.5 && it.progress(1.2) < 1.0);
        assert_eq!(it.progress(5.0), 1.0);
        let end = 1.0 + it.draw_time + 6.0;
        assert!(it.opacity(end + 0.4) < 1.0);
        assert!(!b.expire(end + 0.5));
        assert!(b.expire(end + 0.9));
        assert!(b.items.is_empty());
    }

    #[test]
    fn ink_events() {
        let (p, life) = from_ink(
            &serde_json::json!({"shape":"rect","params":{"x":10,"y":10,"w":40,"h":20},"color":"#4285ff","ttl_ms":1200}),
        )
        .unwrap();
        assert!((life - 1.2).abs() < 1e-9);
        match p {
            Parsed::Draw(s) => {
                assert_eq!(s.shape(), Shape::Box);
                assert_eq!(s.color.as_deref(), Some("#4285ff"));
            }
            _ => panic!(),
        }
        assert_eq!(
            from_ink(&serde_json::json!({"shape":"clear","params":{}})).unwrap().0,
            Parsed::Clear
        );
        assert!(from_ink(&serde_json::json!({"shape":"circle","params":{"x":1}})).is_err());
        assert!(from_ink(&serde_json::json!({"shape":"text","params":{"x":1,"y":2,"text":"Hi"}})).is_ok());
    }

    #[test]
    fn command_values() {
        assert_eq!(line_of(&serde_json::json!("box 1 2 3 4")).unwrap().0, "box 1 2 3 4");
        let (l, r) =
            line_of(&serde_json::json!({"cmd_id":"1","line":"box #1","rect":{"x":1,"y":2,"w":3,"h":4}})).unwrap();
        assert_eq!(l, "box #1");
        assert_eq!(r, Some(Rect::new(1.0, 2.0, 3.0, 4.0)));
    }

    #[test]
    fn outlines() {
        let mut b = Board::default();
        b.apply(parse_line("box 0 0 100 50").unwrap(), None, 0.0, 6.0).unwrap();
        b.apply(parse_line("arrow 0 100 200 100").unwrap(), None, 0.0, 6.0)
            .unwrap();
        b.apply(parse_line("circle 50 50 20").unwrap(), None, 0.0, 6.0).unwrap();
        let bx = outline(&b.items[0], 1.0).unwrap();
        let r = Rect::bounds(&bx);
        assert!((r.w - 100.0).abs() < 1e-6 && (r.h - 50.0).abs() < 1e-6);
        let ar = outline(&b.items[1], 1.0).unwrap();
        assert!(ar.iter().any(|p| p.y < 90.0), "curved up");
        let c = outline(&b.items[2], 1.0).unwrap();
        assert!((c[0].y - 30.0).abs() < 1e-6, "circle starts at the top");
        assert!(smooth(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(20.0, 0.0)], 4).len() == 9);
    }

    #[test]
    fn answer_markdown() {
        let b = answer_blocks("# Title\nSome **bold** text\nmore\n\n- one\n2. two\n```\ncode\n```\n---");
        assert_eq!(
            b,
            vec![
                Block::Heading(1, "Title".into()),
                Block::Paragraph("Some bold text more".into()),
                Block::Bullet("one".into()),
                Block::Numbered(2, "two".into()),
                Block::Code("code".into()),
                Block::Rule,
            ]
        );
    }

    #[test]
    fn draw_lines_are_told_apart_from_input_lines() {
        for l in [
            "box 1 2 3 4",
            "rect 1 2 3 4",
            "clear",
            "answer \"x\"",
            "Answer hi",
            "pen 1 1 2 2",
            "text 1 2 \"a\"",
        ] {
            assert!(is_draw_line(l), "{l}");
        }
        for l in [
            "click 10 20",
            "type \"box\"",
            "point 3 4",
            "press enter",
            "",
            "boxes 1 2",
        ] {
            assert!(!is_draw_line(l), "{l}");
        }
    }

    #[test]
    fn frame_pixels_map_to_screen_pixels() {
        // Frame 1000 px wide showing a 2000 px region that starts at x = -1920.
        let point = |x: f64, y: f64| (-1920.0 + x * 2.0, 100.0 + y * 2.0);
        let m = |l: &str| map_line(l, point, (2.0, 2.0)).unwrap();
        assert_eq!(
            m("box 10 20 30 40 \"Save, now\" color=red keep @a"),
            "box -1900 140 60 80 \"Save, now\" color=red keep @a"
        );
        assert_eq!(m("circle 5 5 10"), "circle -1910 110 20");
        assert_eq!(
            m("arrow 0 0 10, 10 \"here\" straight"),
            "arrow -1920 100 -1900 120 \"here\" straight"
        );
        assert_eq!(m("step 3 10 10 \"Open\""), "step 3 -1900 120 \"Open\"");
        assert_eq!(m("pen 10 10 5 -5 0 3"), "pen -1900 120 10 -10 0 6");
        assert_eq!(m("stroke 0 0 1 1 2 0"), "stroke -1920 100 -1918 102 -1916 100");
        assert_eq!(m("answer :4 4 \"Hi\""), "answer -1912 108 \"Hi\"");
        // Nothing to move: as written.
        assert_eq!(m("box #3 \"Save\""), "box #3 \"Save\"");
        assert_eq!(m("answer The menu is at the top"), "answer The menu is at the top");
        assert_eq!(m("erase @a"), "erase @a");
        assert_eq!(m("clear"), "clear");
        // A size never maps to nothing.
        assert_eq!(
            map_line("box 1 1 1 1", |x, y| (x, y), (0.4, 0.4)).unwrap(),
            "box 1 1 1 1"
        );
        assert!(map_line("box 1 2", point, (2.0, 2.0)).is_err());
    }
}
