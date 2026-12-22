//! `open "..."`: an app, a folder, a web link or a mail draft.
//!
//! Links are checked here, OS-neutral, with the brain's rules
//! (`heffy/open_links.py`) and the macOS client's (`OpenTarget.linkURL`):
//! only http, https and mailto, never a user name or password in a link, a
//! mail draft with only a subject and a body. Everything else with a
//! `scheme:` (file:, javascript:, ms-settings:, shell:) is refused before a
//! backend sees it, so no app lookup ever turns it into a launch. Apps and
//! folders are the backend's to resolve (`Input::open`).

use crate::privacy::TargetBinding;
use crate::protocol::Mode;

pub const REFUSED: &str = "open_scheme_refused: use an HTTP or HTTPS link or a mailto draft";
pub const INVALID: &str = "open_invalid_url: check the address and encode spaces as %20";
pub const NOT_FOUND: &str = "open_not_found";
pub const OFF_TARGET: &str = "off_target_app";
/// What a backend without a launcher says when asked to act.
pub const UNSUPPORTED: &str = "bad_command: this client cannot open apps or folders yet";
/// The longest `open` text (the line grammar allows 800 characters).
pub const MAX_CHARS: usize = 800;
/// A launch the launch step does not allow (`OpenRequest::launch`).
pub const LAUNCH_REFUSED: &str = "open_launch_refused: with no app picked, Heffy opens only an installed app by its \
     name, a home folder or a web link, and only when you ask for it yourself";
/// The longest app or folder name the launch step looks up.
pub const MAX_LAUNCH_NAME: usize = 60;
/// What an `open` line opened, as `observed.open` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    App,
    Folder,
    Url,
    /// A mailto link: a draft, never sent.
    Draft,
}

impl OpenKind {
    pub fn as_str(self) -> &'static str {
        match self {
            OpenKind::App => "app",
            OpenKind::Folder => "folder",
            OpenKind::Url => "url",
            OpenKind::Draft => "draft",
        }
    }
}

/// A checked link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    pub mailto: bool,
}

/// One `open` line as the session hands it to the backend.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenRequest<'a> {
    /// The text between the quotes, trimmed.
    pub text: &'a str,
    /// Some when the text is a link (already checked).
    pub link: Option<&'a Link>,
    /// Dry-run resolves only; Background never brings anything forward;
    /// Drive brings what it opened forward.
    pub mode: Mode,
    /// The Private-mode target and its name: only that app may be opened
    /// (or, when it is a browser, a web link in it).
    pub target: Option<(TargetBinding, &'a str)>,
    /// The launch step (dry-run session, no target): open it for real, but
    /// only an installed app by its name, a home folder or a web link
    /// ([`launch_name`] and an http or https [`Link`]), never a path, a file
    /// or a mail draft. The session checks this before a backend sees it.
    pub launch: bool,
}

/// What the backend did.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenOutcome {
    pub kind: OpenKind,
    /// `observed.via`: "dry-run" when nothing was opened.
    pub via: &'static str,
    /// The opened app's name, for the brain to check that it came forward
    /// (Drive only).
    pub opened_app: Option<String>,
    /// A launch only: the program file's name without `.exe` of the window
    /// that came up (`msedge`), the name Private mode picks an app by.
    pub exe: Option<String>,
}

/// A name the launch step may look up (TASK-OPEN-APP): an app or a home
/// folder by its plain name. Never a path (`C:\...`, `\\server`, `~`), a
/// scheme, a file with a program or shortcut suffix, a switch (`-x`, `/x`)
/// or anything with quotes, wildcards, `%` or control characters.
pub fn launch_name(text: &str) -> bool {
    const SUFFIXES: [&str; 23] = [
        "exe",
        "com",
        "bat",
        "cmd",
        "ps1",
        "psm1",
        "vbs",
        "vbe",
        "js",
        "jse",
        "wsf",
        "wsh",
        "hta",
        "msi",
        "msc",
        "msp",
        "scr",
        "pif",
        "cpl",
        "lnk",
        "url",
        "reg",
        "appref-ms",
    ];
    let t = text.trim();
    if t.is_empty()
        || t.chars().count() > MAX_LAUNCH_NAME
        || t.starts_with(['-', '.'])
        || t.ends_with('.')
        || !printable(t)
    {
        return false;
    }
    if t.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\\' | '/' | ':' | '~' | '"' | '<' | '>' | '|' | '*' | '?' | '%' | '^' | '`' | '$' | ';' | '=' | ','
            )
    }) {
        return false;
    }
    let lower = t.to_lowercase();
    let first = lower.split('.').next().unwrap_or_default().trim_end();
    if matches!(first, "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|prefix| {
            first
                .strip_prefix(prefix)
                .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
        })
    {
        return false;
    }
    !SUFFIXES.iter().any(|s| lower.ends_with(&format!(".{s}")))
}

/// Same root-zone list and bare-domain exclusions as heffy/open_links.py.
/// An app name must not be turned into an address by the brain.
fn bare_web_name(name: &str) -> bool {
    let host = name.split(['/', '?', '#']).next().unwrap_or_default();
    let (domain, port) = host.split_once(':').unwrap_or((host, ""));
    let domain = domain.to_ascii_lowercase();
    let Some((_, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    if ["com.", "org.", "net.", "io."].iter().any(|p| domain.starts_with(p)) && domain.matches('.').count() >= 2
        || [".app", ".exe", ".txt", ".md", ".pdf", ".docx", ".xlsx"]
            .iter()
            .any(|s| domain.ends_with(s))
        || !port.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let tlds = include_str!("../../../src/heffy/tlds.py")
        .split("\"\"\"")
        .nth(3)
        .unwrap_or_default();
    tld.bytes().all(|b| b.is_ascii_alphabetic())
        && tlds.split_ascii_whitespace().any(|t| t == tld)
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Check the actual words the client sent (or showed for a spoken request)
/// against the one open the brain asks it to run. Never infer a different
/// site, a second command or a target from the task's metadata.
pub fn launch_matches(request: &str, target: &str) -> bool {
    let mut request = request.trim();
    loop {
        let lower = request.to_lowercase();
        let prefix = [
            "please ",
            "can you ",
            "could you ",
            "hey heffy ",
            "heffy ",
            "hey heffy,",
            "heffy,",
            "пожалуйста ",
            "пожалуйста, ",
            "хеффи ",
            "хэффи ",
            "хеффи,",
            "хэффи,",
        ]
        .iter()
        .find(|p| lower.starts_with(**p));
        match prefix {
            Some(p) => request = request[p.len()..].trim_start(),
            None => break,
        }
    }
    if let Some((first, second)) = request.split_once(',') {
        if matches!(
            target.to_ascii_lowercase().as_str(),
            "edge" | "microsoft edge" | "chrome" | "google chrome" | "firefox" | "notepad" | "calculator" | "paint"
        ) && !second.contains(',')
        {
            let normalized = |s: &str| {
                let s = s.trim();
                if s.contains(['"', '\'', '“', '”', '‘', '’', '„']) {
                    return None;
                }
                Some(s.trim_end_matches(['.', '!', '?']).trim_end().to_lowercase())
            };
            if let (Some(a), Some(b)) = (normalized(first), normalized(second)) {
                if a == b && !a.is_empty() && launch_matches_single(&a, target) && launch_matches_single(&b, target) {
                    return true;
                }
            }
        }
    }
    launch_matches_single(request, target)
}

fn launch_matches_single(request: &str, target: &str) -> bool {
    let mut request = request.trim();
    let polite = request.trim_end_matches(['.', '!']);
    if polite.to_ascii_lowercase().ends_with(" please") {
        request = polite[..polite.len() - " please".len()]
            .trim_end_matches(',')
            .trim_end();
    }
    if polite.to_lowercase().ends_with(" пожалуйста") {
        request = polite[..polite.len() - " пожалуйста".len()]
            .trim_end_matches(',')
            .trim_end();
    }
    if let Ok(Some(link)) = link(target)
        && !link.mailto
        && sites()
            .iter()
            .any(|site| search_query(site, target).is_some_and(|query| search_matches(site, request, &query)))
    {
        return true;
    }
    let Some((russian, words)) = open_words(request) else {
        return false;
    };
    if let Ok(Some(link)) = link(target) {
        if link.mailto {
            return false;
        }
        let quoted = [("\"", "\""), ("'", "'"), ("“", "”")]
            .iter()
            .find_map(|(a, b)| words.strip_prefix(a)?.strip_suffix(b));
        let name = quoted.unwrap_or(words);
        if quoted.is_none()
            && sites()
                .iter()
                .any(|site| site["url"].as_str() == Some(target) && site_name(site, sentence_name(name)))
        {
            return true;
        }
        return target == name
            || target.strip_prefix("https://").is_some_and(|host| {
                bare_web_name(host)
                    && (host == name
                        || (quoted.is_none()
                            && !name.contains(['/', '?', '#'])
                            && name.strip_suffix('.') == Some(host)))
            });
    }
    let mut name = words.trim_end_matches(['.', '!']).trim_end();
    if russian {
        return launch_name(target) && russian_open_name(name, target);
    }
    for prefix in ["the ", "my "] {
        if name.to_ascii_lowercase().starts_with(prefix) {
            name = name[prefix.len()..].trim_start();
            break;
        }
    }
    for suffix in [" app", " application", " folder"] {
        if name.to_ascii_lowercase().ends_with(suffix) {
            name = name[..name.len() - suffix.len()].trim_end();
            break;
        }
    }
    launch_name(target) && name.replace('’', "'").eq_ignore_ascii_case(target)
}

fn open_words(request: &str) -> Option<(bool, &str)> {
    let (first, rest) = request.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let first = first.to_lowercase();
    if let Some((second, tail)) = rest.split_once(char::is_whitespace) {
        let second = second.to_lowercase();
        let tail = tail.trim_start();
        match (first.as_str(), second.as_str()) {
            ("open", "up") | ("go" | "switch", "to") => return Some((false, tail)),
            ("открой", "мне") | ("зайди" | "перейди" | "заходи", "на" | "в") | ("переключись", "на") =>
            {
                return Some((true, without_site(tail)));
            }
            _ => {}
        }
    }
    match first.as_str() {
        "open" | "launch" | "start" | "visit" => Some((false, rest)),
        "открой" | "открыть" | "запусти" | "запустить" => Some((true, without_site(rest))),
        _ => None,
    }
}

fn without_site(words: &str) -> &str {
    if let Some((first, rest)) = words.split_once(char::is_whitespace)
        && first.to_lowercase() == "сайт"
    {
        return rest.trim_start();
    }
    words
}

fn sentence_name(spoken: &str) -> &str {
    spoken
        .strip_suffix('.')
        .or_else(|| spoken.strip_suffix('!'))
        .unwrap_or(spoken)
}

fn sites() -> &'static [serde_json::Value] {
    static SITES: std::sync::OnceLock<Vec<serde_json::Value>> = std::sync::OnceLock::new();
    SITES.get_or_init(|| {
        let catalog: serde_json::Value =
            serde_json::from_str(include_str!("../../../src/heffy/sites.json")).expect("bundled spoken sites");
        catalog["sites"].as_array().expect("site catalog").clone()
    })
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

fn site_name(site: &serde_json::Value, name: &str) -> bool {
    let name = normalized(name);
    ["names", "in"].iter().any(|key| {
        site[key]
            .as_array()
            .is_some_and(|names| names.iter().any(|alias| alias.as_str() == Some(&name)))
    })
}

fn search_query(site: &serde_json::Value, target: &str) -> Option<String> {
    let encoded = target.strip_prefix(site["search"].as_str()?)?;
    // The brain appends a percent-encoded query, never URL syntax.
    let bytes = encoded.as_bytes();
    let unreserved = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let h = bytes.get(i + 1)?;
            let l = bytes.get(i + 2)?;
            let b = hex(h)? << 4 | hex(l)?;
            decoded.push(b);
            i += 3;
        } else if unreserved(bytes[i]) {
            decoded.push(bytes[i]);
            i += 1;
        } else {
            return None;
        }
    }
    let query = String::from_utf8(decoded).ok()?;
    (query.chars().count() <= 120 && !query.trim().is_empty() && printable(&query)).then_some(query)
}

/// The fixed front pages and search URLs in the shared spoken-site catalog.
pub fn known_site(url: &str) -> bool {
    sites()
        .iter()
        .any(|site| site["url"].as_str() == Some(url) || search_query(site, url).is_some())
}

fn query_in_words(query: &str, spoken: &str) -> bool {
    let query = normalized(query);
    let spoken = normalized(spoken);
    let word_break = |c: char| !c.is_alphanumeric() && c != '_';
    let mut words = spoken.split(word_break).filter(|w| !w.is_empty());
    let mut query_words = query.split(word_break).filter(|w| !w.is_empty()).peekable();
    if query_words.peek().is_none() {
        return spoken.contains(&query);
    }
    query_words.all(|word| words.any(|w| w == word))
}

fn search_matches(site: &serde_json::Value, request: &str, query: &str) -> bool {
    let request = normalized(request);
    let id = site["id"].as_str().unwrap_or_default();
    if id == "google"
        && let Some(spoken) = request
            .strip_prefix("google ")
            .or_else(|| request.strip_prefix("загугли "))
    {
        return query_in_words(query, spoken);
    }
    if let Some(rest) = request.strip_prefix("search ")
        && let Some((name, spoken)) = rest.split_once(" for ")
        && site_name(site, name)
    {
        return query_in_words(query, spoken);
    }
    if let Some(rest) = request
        .strip_prefix("найди на ")
        .or_else(|| request.strip_prefix("найди в "))
    {
        // The longest site name wins when one includes another.
        for (index, _) in rest.match_indices(' ').rev() {
            let name = &rest[..index];
            if let Some(named) = sites().iter().find(|s| site_name(s, name)) {
                return named["id"] == site["id"] && query_in_words(query, &rest[index + 1..]);
            }
        }
    }
    for (prefix, separators) in [
        ("search for ", &[" on ", " in "][..]),
        ("find ", &[" on ", " in "][..]),
        ("найди ", &[" на ", " в "][..]),
        ("поищи ", &[" на ", " в "][..]),
        ("включи ", &[" на ", " в "][..]),
    ] {
        if prefix == "включи " && id != "youtube" {
            continue;
        }
        if let Some(rest) = request.strip_prefix(prefix) {
            for sep in separators {
                if let Some((spoken, name)) = rest.rsplit_once(*sep)
                    && site_name(site, sentence_name(name))
                {
                    return query_in_words(query, spoken);
                }
            }
        }
    }
    false
}

/// Use the Russian aliases the instant parser uses. An alias authorizes
/// just its fixed target; an unlisted name must match the person's words.
fn russian_open_name(name: &str, target: &str) -> bool {
    static PHRASES: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    let phrases = PHRASES.get_or_init(|| {
        serde_json::from_str(include_str!("../../../src/heffy/instant_phrases/ru.json"))
            .expect("bundled Russian instant phrases")
    });
    let mut name = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е");
    if let Some(prefixes) = phrases["strip"]["lead"].as_array() {
        for prefix in prefixes.iter().filter_map(|p| p.as_str()) {
            if let Some(rest) = name
                .strip_prefix(&prefix.replace('ё', "е"))
                .and_then(|s| s.strip_prefix(' '))
            {
                name = rest.to_string();
            }
        }
    }
    phrases["names"][&name].as_str().map_or_else(
        || name == target.to_lowercase().replace('ё', "е"),
        |alias| alias == target,
    )
}

/// The link `text` names, None for a plain app or folder name, or why it is
/// refused ([`REFUSED`], [`INVALID`]).
pub fn link(text: &str) -> Result<Option<Link>, &'static str> {
    let text = text.trim();
    let Some(colon) = scheme_end(text) else {
        return Ok(None);
    };
    let scheme = text[..colon].to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "mailto") {
        return Err(REFUSED);
    }
    if text.chars().count() > MAX_CHARS || has_bad_char(text) || !printable(&unquote(text)) {
        return Err(INVALID);
    }
    let rest = &text[colon + 1..];
    let ok = if scheme == "mailto" {
        mailto_ok(rest)
    } else {
        web_ok(rest)
    };
    if !ok {
        return Err(INVALID);
    }
    Ok(Some(Link {
        url: text.to_string(),
        mailto: scheme == "mailto",
    }))
}

/// `^[a-zA-Z][a-zA-Z0-9+.-]*:`: the index of the colon. A drive path
/// (`C:\Users`) is not a scheme: one letter then `:\` or `:/`.
fn scheme_end(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    if !b.first()?.is_ascii_alphabetic() {
        return None;
    }
    let i = 1 + b[1..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-'))
        .count();
    if b.get(i) != Some(&b':') {
        return None;
    }
    if i == 1 && matches!(b.get(2), None | Some(b'\\' | b'/')) {
        return None; // C:\ or C:/ or C:
    }
    Some(i)
}

/// Whitespace, `\`, `"`, `<`, `>`, or a `%` not followed by two hex digits.
fn has_bad_char(text: &str) -> bool {
    let b = text.as_bytes();
    text.char_indices().any(|(i, c)| {
        c.is_whitespace()
            || matches!(c, '\\' | '"' | '<' | '>')
            || c == '%'
                && !(b.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit))
    })
}

/// %XX escapes decoded (invalid UTF-8 becomes U+FFFD, as in Python).
fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (b.get(i + 1).and_then(hex), b.get(i + 2).and_then(hex))
        {
            out.push(h << 4 | l);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: &u8) -> Option<u8> {
    (*b as char).to_digit(16).map(|d| d as u8)
}

/// No control or format characters and no whitespace but the plain space.
fn printable(s: &str) -> bool {
    s.chars().all(|c| {
        !(c.is_control()
            || (c.is_whitespace() && c != ' ')
            || crate::session::is_format_char(c)
            || crate::safety::is_blank_char(c))
    })
}

/// `//host[:port][/path][?query][#fragment]` with a host, no user name or
/// password, no `%` in the host and a port of 1-65535.
fn web_ok(rest: &str) -> bool {
    let Some(after) = rest.strip_prefix("//") else {
        return false;
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let netloc = &after[..end];
    if netloc.is_empty() || netloc.contains(['@', '%']) || netloc.ends_with(':') {
        return false;
    }
    let (host, port) = if let Some(inner) = netloc.strip_prefix('[') {
        // [IPv6]: hex digits, colons and dots only.
        let Some((h, after)) = inner.split_once(']') else {
            return false;
        };
        if h.matches(':').count() < 2 || !h.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.') {
            return false;
        }
        match after {
            "" => (h, ""),
            p => match p.strip_prefix(':') {
                Some(p) => (h, p),
                None => return false,
            },
        }
    } else {
        if netloc.contains([']', '[']) {
            return false;
        }
        netloc.split_once(':').unwrap_or((netloc, ""))
    };
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '_' | ':'))
    {
        return false;
    }
    port.is_empty()
        || (port.len() <= 5
            && port.bytes().all(|b| b.is_ascii_digit())
            && (1..=65535).contains(&port.parse::<u32>().unwrap_or(0)))
}

/// `user@host[?subject=...&body=...]`: one address, only a subject and a body.
fn mailto_ok(rest: &str) -> bool {
    if rest.starts_with("//") || rest.contains('#') {
        return false;
    }
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let Some((user, host)) = path.split_once('@') else {
        return false;
    };
    let user_ok = !user.is_empty() && !user.contains(['@', '/', ':', ',', ';', '?', '&', '%']);
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if !user_ok || !host_ok {
        return false;
    }
    query.is_empty()
        || query.split('&').all(|f| {
            f.split_once('=')
                .is_some_and(|(k, _)| matches!(k.to_ascii_lowercase().as_str(), "subject" | "body"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_and_drive_paths_are_not_links() {
        for name in [
            "Notepad",
            "Downloads",
            r"C:\Users",
            "C:/Users",
            "C:",
            "Google Chrome",
            "~",
        ] {
            assert_eq!(link(name), Ok(None), "{name}");
        }
    }

    #[test]
    fn only_http_https_and_mail_drafts() {
        for ok in [
            "https://example.com",
            "https://example.org/a?b=c#d",
            "HTTP://example.org:8080",
            "https://[::1]/",
            "https://example.org/%C3%A9",
            "mailto:a@example.org",
            "mailto:a@example.org?subject=Hi%20there&body=x",
        ] {
            let l = link(ok).unwrap().unwrap();
            assert_eq!(l.mailto, ok.starts_with("mailto"), "{ok}");
        }
        for (bad, why) in [
            ("file:///C:/Windows/System32/calc.exe", REFUSED),
            ("javascript:alert(1)", REFUSED),
            ("ms-settings:display", REFUSED),
            ("shell:AppsFolder", REFUSED),
            ("ms-msdt:/id", REFUSED),
            ("https://a b", INVALID),
            ("https://example.org/%zz", INVALID),
            ("https://example.org/%00", INVALID),
            ("https://example.org/%E2%80%AE", INVALID),
            ("https://", INVALID),
            ("https:example.org", INVALID),
            ("https://u@example.org", INVALID),
            ("https://u:p@example.org", INVALID),
            ("https://example.org:0", INVALID),
            ("https://example.org:65536", INVALID),
            ("https://example.org:", INVALID),
            ("https://ex\\ample.org", INVALID),
            ("https://[1.2.3.4/", INVALID),
            ("mailto://a@example.org", INVALID),
            ("mailto:a@example.org#x", INVALID),
            ("mailto:a@example.org?cc=b@example.org", INVALID),
            ("mailto:a@example.org?subject", INVALID),
            ("mailto:a,b@example.org", INVALID),
            ("mailto:example.org", INVALID),
        ] {
            assert_eq!(link(bad), Err(why), "{bad}");
        }
        let prefix = "https://example.org/";
        let max = format!("{prefix}{}", "a".repeat(800 - prefix.len()));
        assert!(link(&max).unwrap().is_some());
        let long = format!("{max}a");
        assert_eq!(link(&long), Err(INVALID));
    }

    #[test]
    fn kinds_have_the_wire_names() {
        let names: Vec<_> = [OpenKind::App, OpenKind::Folder, OpenKind::Url, OpenKind::Draft]
            .map(OpenKind::as_str)
            .to_vec();
        assert_eq!(names, ["app", "folder", "url", "draft"]);
    }

    #[test]
    fn the_launch_step_looks_up_plain_names_only() {
        for ok in [
            "Microsoft Edge",
            "Notepad",
            "Notepad++",
            "Paint.NET",
            "Visual Studio Code",
            "Downloads",
        ] {
            assert!(launch_name(ok), "{ok}");
        }
        for bad in [
            "notepad.exe",
            "NOTEPAD.EXE",
            "notepad.exe.",
            "notepad.exe\u{200b}",
            "NUL",
            "COM1.txt",
            "setup.lnk",
            "run.bat",
            "x.cmd",
            "script.ps1",
            "app.appref-ms",
            "C:\\Windows\\notepad.exe",
            "\\\\server\\share",
            "~",
            "~/Documents",
            "notepad /p secret.txt",
            "-s",
            ".hidden",
            "ms-settings:",
            "a\"b",
            "%windir%",
            "x*",
            "",
            &"x".repeat(61),
        ] {
            assert!(!launch_name(bad), "{bad}");
        }
    }

    #[test]
    fn launch_matches_preserves_the_actual_request() {
        for (request, target) in [
            ("Please open the Downloads folder!", "Downloads"),
            ("open example.com.", "https://example.com"),
            ("open \"https://example.com/A?a=B\"", "https://example.com/A?a=B"),
            ("Открой Эдж, открой Эдж.", "Microsoft Edge"),
            ("open Edge, open Edge.", "Edge"),
            ("open edge", "edge"),
            ("open Edge, please", "Edge"),
            ("open Chrome, open Chrome?", "Chrome"),
        ] {
            assert!(launch_matches(request, target), "{request} {target}");
        }
        for (request, target) in [
            ("open Notepad", "https://Notepad"),
            ("open notepad.exe", "https://notepad.exe"),
            ("open Browser\u{061c}", "Browser\u{061c}"),
            ("open https://example.com/\u{2800}", "https://example.com/\u{2800}"),
            ("open https://example.com/A", "https://example.com/a"),
            ("open Edge", "Notepad"),
            ("search for example.com", "https://example.com"),
            ("open Terminal, open Terminal.", "Terminal"),
            ("open Terminal, open Terminal?", "Terminal"),
            ("open Edge, open Notepad.", "Edge"),
            ("open Edge, open Edge.", "Notepad"),
            (
                "open https://example.com, open https://example.com.",
                "https://example.com",
            ),
            ("open Edge, open Edge, open Edge.", "Edge"),
            ("open \"Edge\", open \"Edge\".", "Edge"),
        ] {
            assert!(!launch_matches(request, target), "{request} {target}");
        }
    }

    #[test]
    fn spoken_pinterest_names_open_only_the_fixed_site() {
        for (request, target) in [
            ("open Pinterest", "https://www.pinterest.com"),
            ("Open pinterest.", "https://www.pinterest.com"),
            ("OPEN PINTEREST!", "https://www.pinterest.com"),
            ("Открой Пинтерес", "https://www.pinterest.com"),
            ("открой Пинтерес.", "https://www.pinterest.com"),
            ("Открыть ПИНТЕРЕСТ!", "https://www.pinterest.com"),
            ("Запусти Пинтерест", "https://www.pinterest.com"),
            ("Please open Pinterest, please.", "https://www.pinterest.com"),
            ("Хеффи, открой Пинтерес", "https://www.pinterest.com"),
            ("Пожалуйста, открой пинтерес", "https://www.pinterest.com"),
            ("Открой Пинтерес, пожалуйста", "https://www.pinterest.com"),
            ("Открой сайт Пинтерес", "https://www.pinterest.com"),
            ("open www.pinterest.com", "https://www.pinterest.com"),
        ] {
            assert!(launch_matches(request, target), "{request} {target}");
        }
        for (request, target) in [
            ("open Pinterest", "http://www.pinterest.com"),
            ("Открой Пинтерес", "http://www.pinterest.com"),
            ("open Pinterest", "https://pinterest.com"),
            ("open Pinterest", "https://www.pinterest.com/"),
            ("open Pinterest", "https://www.pinterest.com/pin/123"),
            ("open Pinterest", "https://www.pinterest.com?x=1"),
            ("open Pinterest", "https://www.pinterest.com:443"),
            ("open Pinterest", "https://pinterest@www.pinterest.com"),
            ("open Pinterest", "https://www.pinterest.com.evil.com"),
            ("open Pinterest", "https://example.com"),
            ("open Пинтерес", "https://www.google.com"),
            ("open Instagram", "https://www.pinterest.com"),
            ("open Пинтерес", "https://example.com"),
            ("open pinterest.com", "https://www.pinterest.com"),
            ("open \"Pinterest\"", "https://www.pinterest.com"),
            ("open 'Pinterest'", "https://www.pinterest.com"),
            ("open Pinterest app", "https://www.pinterest.com"),
            ("open the Pinterest", "https://www.pinterest.com"),
            ("open Pinterest сайт", "https://www.pinterest.com"),
            ("open Pinterests", "https://www.pinterest.com"),
            ("open Пинтерес..", "https://www.pinterest.com"),
            ("open Pinterest?", "https://www.pinterest.com"),
            ("search Pinterest", "https://www.pinterest.com"),
            ("Открой Пинтерес, открой Пинтерес.", "https://www.pinterest.com"),
        ] {
            assert!(!launch_matches(request, target), "{request} {target}");
        }
    }

    #[test]
    fn catalog_names_authorize_their_front_pages() {
        for site in sites() {
            let url = site["url"].as_str().unwrap();
            assert!(known_site(url));
            for name in site["names"].as_array().unwrap() {
                let name = name.as_str().unwrap();
                assert!(launch_matches(&format!("Open up {name}."), url), "{name}");
                assert!(launch_matches(&format!("Открой мне {name}"), url), "{name}");
            }
        }
        for (request, target) in [
            ("open up Notepad", "Notepad"),
            ("launch Notepad", "Notepad"),
            ("start Notepad", "Notepad"),
            ("switch to Notepad", "Notepad"),
            ("go to Notepad", "Notepad"),
            ("открой мне Хром", "Google Chrome"),
            ("переключись на Хром", "Google Chrome"),
            ("перейди в Хром", "Google Chrome"),
            ("зайди на Ютуб", "https://www.youtube.com"),
            ("заходи на YouTube", "https://www.youtube.com"),
            ("перейди на Ютуб", "https://www.youtube.com"),
            ("зайди в ютуб", "https://www.youtube.com"),
            ("зайди в телеграм", "Telegram"),
            ("зайди на сайт ютуб", "https://www.youtube.com"),
            ("перейди на сайт ютуб", "https://www.youtube.com"),
            ("открой мне сайт ютуб", "https://www.youtube.com"),
            ("заходи в телеграм", "Telegram"),
            ("открой википедию", "https://ru.wikipedia.org"),
            ("open wikipedia", "https://en.wikipedia.org"),
        ] {
            assert!(launch_matches(request, target), "{request} {target}");
        }
    }

    #[test]
    fn site_search_launch_matches_spoken_query() {
        let youtube = "https://www.youtube.com/results?search_query=";
        let google = "https://www.google.com/search?q=";
        let query = "как приготовить настоящий украинский борщ с чесноком и пампушками";
        let encoded: String = query.bytes().map(|byte| format!("%{byte:02X}")).collect();
        let target = format!("{youtube}{encoded}");
        assert!(target.len() > 200 && target.len() <= MAX_CHARS);
        assert!(known_site(&target));
        assert!(launch_matches(&format!("найди на ютубе {query}"), &target));
        assert!(crate::lines::parse(&format!("open \"{target}\"")).is_ok());
        for (request, target) in [
            ("search youtube for funny cats", format!("{youtube}funny%20cats")),
            ("search for funny cats on Youtube", format!("{youtube}funny%20cats")),
            ("search for funny cats in Youtube", format!("{youtube}funny%20cats")),
            ("find funny cats on Youtube", format!("{youtube}funny%20cats")),
            ("google funny cats", format!("{google}funny%20cats")),
            ("загугли кота", format!("{google}%D0%BA%D0%BE%D1%82%D0%B0")),
            ("найди на ютубе кота", format!("{youtube}%D0%BA%D0%BE%D1%82%D0%B0")),
            ("найди кота на ютубе", format!("{youtube}%D0%BA%D0%BE%D1%82%D0%B0")),
            ("поищи кота в ютубе", format!("{youtube}%D0%BA%D0%BE%D1%82%D0%B0")),
            ("включи кота на ютубе", format!("{youtube}%D0%BA%D0%BE%D1%82%D0%B0")),
            (
                "найди статьи в википедии",
                "https://ru.wikipedia.org/w/index.php?search=%D1%81%D1%82%D0%B0%D1%82%D1%8C%D0%B8".into(),
            ),
        ] {
            assert!(known_site(&target), "{target}");
            assert!(launch_matches(request, &target), "{request} {target}");
        }
        for (request, target) in [
            ("search youtube for cats", format!("{youtube}cats%20dogs")),
            ("search youtube for funny cats", format!("{youtube}cats%20funny")),
            ("search youtube for cats", format!("{google}cats")),
            ("search for youtube cats on google", format!("{youtube}cats")),
            ("search youtube for cats", format!("{youtube}cats&extra=dogs")),
            ("search youtube for cats", format!("{youtube}")),
            (
                "search youtube for cats",
                "https://example.com/results?search_query=cats".into(),
            ),
            ("search for cats", format!("{youtube}cats")),
            ("do not open youtube", "https://www.youtube.com".into()),
            ("open youtube", "https://www.youtube.com/extra".into()),
            ("open youtube", "https://www.youtube.com.evil.example".into()),
            ("open google maps", "https://www.google.com".into()),
            ("search google maps for cafe", format!("{google}cafe")),
            ("найди в гугл картах кафе", format!("{google}%D0%BA%D0%B0%D1%84%D0%B5")),
            (
                "найди на яндекс маркете телефон",
                "https://ya.ru/search/?text=%D1%82%D0%B5%D0%BB%D0%B5%D1%84%D0%BE%D0%BD".into(),
            ),
        ] {
            assert!(!launch_matches(request, &target), "{request} {target}");
        }
        for target in [
            format!("{youtube}cats&extra=dogs"),
            format!("{youtube}%0A"),
            format!("{youtube}%FF"),
            format!("{youtube}"),
            "https://www.youtube.com/extra".into(),
            "https://www.youtube.com.evil.example".into(),
        ] {
            assert!(!known_site(&target), "{target}");
        }
    }
}
