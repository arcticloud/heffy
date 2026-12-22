//! The pages' side of the WebView2 bridge, pure: the HTML each window loads
//! (one template, `style.css` and `app.js` inlined under a strict CSP with a
//! per-load nonce), the JSON the shell posts, and what the page posts back.
//!
//! Page to shell: a [`UiAction`] as JSON (`{"type":"ask","text":"..."}`), or
//! one of the shell's own `ui_*` messages ([`PageMsg`]). Shell to page:
//! `{"type":"view", ...AppView, "ui": {...}}`, `{"type":"ui_shown"}` when the
//! panel opens, `{"type":"ui_nav", ...}` to open a tab or step.

use crate::contracts::{AppView, UiAction};
use serde::Serialize;

const TEMPLATE: &str = include_str!("../../ui/index.html");
const CSS: &str = include_str!("../../ui/style.css");
const JS: &str = include_str!("../../ui/app.js");
const I18N_JS: &str = include_str!("../../ui/i18n.js");

/// The Russian table, one file per area (so tasks never edit the same file): a flat
/// object, the exact English text to its Russian text.
const RU_FILES: [&str; 10] = [
    include_str!("../../ui/i18n/ru/common.json"),
    include_str!("../../ui/i18n/ru/onboarding.json"),
    include_str!("../../ui/i18n/ru/brain.json"),
    include_str!("../../ui/i18n/ru/consent.json"),
    include_str!("../../ui/i18n/ru/notices.json"),
    include_str!("../../ui/i18n/ru/panel.json"),
    include_str!("../../ui/i18n/ru/messages.json"),
    include_str!("../../ui/i18n/ru/models.json"),
    include_str!("../../ui/i18n/ru/settings.json"),
    include_str!("../../ui/i18n/ru/voice.json"),
];

/// The page languages: `en` (the text in the code) and `ru`.
pub fn page_language(lang: &str) -> &'static str {
    if lang == "ru" { "ru" } else { "en" }
}

/// The merged Russian table as JSON for the page's data element: `<` escaped so
/// no text can end the element. A file that is not a JSON object adds nothing
/// (a test pins that none is broken).
fn ru_table_json() -> String {
    let mut all = serde_json::Map::new();
    for src in RU_FILES {
        if let Ok(serde_json::Value::Object(m)) = serde_json::from_str(src) {
            all.extend(m);
        }
    }
    serde_json::Value::Object(all).to_string().replace('<', "\\u003c")
}

/// The fonts of Settings > Appearance (SIL OFL 1.1, the licence next to each
/// family in `fonts/`), cut to the weights and letters the pages use
/// (`fonts/web-subset.py`). Only the panel and Settings carry them. The cut
/// of Source Sans 3 is renamed "Heffy Sans Narrow", because its OFL reserves
/// the name 'Source' for unmodified copies; Appearance still says which face
/// it is.
const FONTS: [(&str, &[u8]); 3] = [
    (
        "Atkinson Hyperlegible Next",
        include_bytes!("../../fonts/atkinson-hyperlegible/web/atkinson-hyperlegible.woff2"),
    ),
    ("Lexend", include_bytes!("../../fonts/lexend/web/lexend.woff2")),
    (
        "Heffy Sans Narrow",
        include_bytes!("../../fonts/source-sans-3/web/source-sans-3.woff2"),
    ),
];

fn with_fonts(kind: PageKind) -> bool {
    matches!(kind, PageKind::Panel | PageKind::Settings)
}

/// `@font-face` rules with each font inline as a `data:` URL.
fn font_faces() -> String {
    let mut out = String::new();
    for (family, bytes) in FONTS {
        out.push_str(&format!(
            "@font-face{{font-family:\"{family}\";src:url(data:font/woff2;base64,{}) format(\"woff2\");font-weight:400 700;font-style:normal;font-display:block}}\n",
            base64(bytes)
        ));
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() {
                A[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageKind {
    Panel,
    Settings,
    History,
    Onboarding,
}

impl PageKind {
    pub const ALL: [PageKind; 4] = [
        PageKind::Panel,
        PageKind::Settings,
        PageKind::History,
        PageKind::Onboarding,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PageKind::Panel => "panel",
            PageKind::Settings => "settings",
            PageKind::History => "history",
            PageKind::Onboarding => "onboarding",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            PageKind::Panel => "Heffy",
            PageKind::Settings => "Heffy Settings",
            PageKind::History => "Heffy History",
            PageKind::Onboarding => "Welcome to Heffy",
        }
    }
}

/// The English page for `kind` (what the tests and the first start use).
pub fn html(kind: PageKind, nonce: &str, backdrop: bool) -> String {
    html_for(kind, nonce, backdrop, "en")
}

/// The page for `kind` in `lang` (`en` or `ru`; anything else is `en`).
pub fn html_for(kind: PageKind, nonce: &str, backdrop: bool, lang: &str) -> String {
    let lang = page_language(lang);
    // Fonts come only inline, and only where a page has them.
    let fonts = if with_fonts(kind) { "data:" } else { "'none'" };
    let csp = format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; img-src data:; \
         font-src {fonts}; connect-src 'none'; media-src 'none'; object-src 'none'; frame-src 'none'; \
         worker-src 'none'; manifest-src 'none'; base-uri 'none'; form-action 'none'"
    );
    TEMPLATE
        .replace("{{CSP}}", &csp)
        .replace("{{PAGE}}", kind.name())
        .replace("{{BACKDROP}}", if backdrop { "1" } else { "0" })
        .replace("{{TITLE}}", kind.title())
        .replace("{{NONCE}}", nonce)
        .replace("{{LANG}}", lang)
        // The companions' drawings (Settings, onboarding) and the app mark,
        // as data the script reads; built in, `<` escaped.
        .replacen(
            "{{DATA}}",
            &crate::companion::page_json(matches!(kind, PageKind::Settings | PageKind::Onboarding)),
            1,
        )
        // The Russian table (an empty object in English); before the last three.
        .replacen("{{I18N}}", &if lang == "ru" { ru_table_json() } else { "{}".into() }, 1)
        // Last: the fonts, stylesheet and script are inserted whole, never
        // scanned for placeholders.
        .replacen(
            "{{FONTS}}",
            &if with_fonts(kind) { font_faces() } else { String::new() },
            1,
        )
        .replacen("{{CSS}}", CSS, 1)
        .replacen("{{JS}}", &format!("{I18N_JS}\n{JS}"), 1)
}

/// A fresh nonce: 128 random bits from the OS-seeded hasher keys, hex.
pub fn nonce() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// What the shell knows that the view does not: the shortcuts as they are
/// registered, running apps for Private mode, installed voices, the
/// microphone privacy switch.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UiExtras {
    pub talk: String,
    pub open: String,
    /// The talk or open shortcut could not be set as asked.
    pub shortcut_error: Option<String>,
    /// Why the talk default is not Ctrl+Space on this PC.
    pub talk_note: Option<String>,
    pub apps: Vec<String>,
    pub voices: Vec<String>,
    /// `allowed`, `denied` or `unknown` (Settings > Privacy > Microphone).
    pub mic_access: String,
    /// The talk-key hook is running.
    pub hook_ok: bool,
}

/// A developer switch from the environment (`HEFFY_DEVTOOLS`,
/// `HEFFY_UI_DEBUG`): it counts in a debug build only (S4i).
pub fn dev_value(value: Option<String>, debug: bool) -> Option<String> {
    value.filter(|_| debug)
}

/// [`dev_value`] of the variable `name` in this build.
pub fn dev_env(name: &str) -> Option<String> {
    dev_value(std::env::var(name).ok(), cfg!(debug_assertions))
}

pub fn view_message(view: &AppView, ui: &UiExtras) -> String {
    let mut v = serde_json::to_value(view).unwrap_or_else(|_| serde_json::json!({}));
    if let Some(o) = v.as_object_mut() {
        o.insert("type".into(), "view".into());
        // S15: never more than the app keeps, whatever the view holds.
        if let Some(a) = view
            .answer
            .as_deref()
            .filter(|a| a.len() > crate::contracts::MAX_ANSWER_CHARS)
        {
            o.insert("answer".into(), crate::contracts::clamp_answer(a).into());
        }
        o.insert("ui".into(), serde_json::to_value(ui).unwrap_or_default());
    }
    v.to_string()
}

/// What a page posted.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum PageMsg {
    Action(UiAction),
    /// The page's script is running; send it the view.
    Ready,
    /// The page has drawn its first view: the window may show.
    Painted,
    /// The panel's natural height in CSS pixels.
    Size(f64),
    /// A shortcut recorder is listening (every key must reach the page).
    Record(bool),
    Copy(String),
    OpenUrl(String),
    /// Open the folder the last diagnostics export was saved in (026-L6).
    /// The shell allows only that one folder, never a path the page names.
    OpenFolder,
    /// Open the licences of Heffy and what it includes ([`licences_file`]).
    OpenLicences,
    /// Close this window (onboarding finished, a Done button).
    Close,
    /// Refresh the running apps for the Private mode picker.
    RefreshApps,
    /// Send the drawings of the built-in companion with this id
    /// ([`crate::companion::art_message`]).
    Companion(String),
    /// Send the plane's pose with this name ([`crate::companion::pose_message`]).
    Pose(String),
    /// A script error in the page, for the log.
    Error(String),
    Unknown(String),
}

pub fn parse_message(json: &str) -> PageMsg {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return PageMsg::Unknown(json.chars().take(200).collect());
    };
    let t = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    match t {
        "ui_ready" => PageMsg::Ready,
        "ui_painted" => PageMsg::Painted,
        "ui_size" => PageMsg::Size(v.get("height").and_then(|h| h.as_f64()).unwrap_or(0.0)),
        "ui_record" => PageMsg::Record(v.get("on").and_then(|b| b.as_bool()).unwrap_or(false)),
        "ui_copy" => PageMsg::Copy(s("text")),
        "ui_open_url" => PageMsg::OpenUrl(s("url")),
        "ui_open_folder" => PageMsg::OpenFolder,
        "ui_open_licences" => PageMsg::OpenLicences,
        "ui_close" => PageMsg::Close,
        "ui_apps" => PageMsg::RefreshApps,
        "ui_companion" => PageMsg::Companion(s("id")),
        "ui_pose" => PageMsg::Pose(s("name")),
        "ui_error" => PageMsg::Error(s("message")),
        _ => match serde_json::from_value::<UiAction>(v) {
            Ok(a) => PageMsg::Action(a),
            Err(_) => PageMsg::Unknown(json.chars().take(200).collect()),
        },
    }
}

/// The WebView2 navigation filter. The first navigation is the page the
/// shell loads (`NavigateToString`, an `about:blank` or `data:text/html`
/// document): it is allowed and its URI kept in `ours`. Every later one is
/// refused: a link, a form, a reload, a dropped link, a `data:` URI a
/// script or the agent made.
pub fn first_navigation(ours: &mut Option<String>, uri: &str) -> bool {
    if ours.is_some() {
        return false;
    }
    if !(uri == "about:blank" || uri.starts_with("data:text/html")) {
        return false;
    }
    *ours = Some(uri.to_string());
    true
}

/// A message counts only from the document the shell loaded. WebView2
/// starts a `NavigateToString` page as a `data:text/html` navigation and
/// then reports its source as `about:blank`; no other navigation is ever
/// allowed after it ([`first_navigation`]), so that is still ours.
pub fn same_source(ours: &str, source: &str) -> bool {
    !source.is_empty() && (source == ours || ours.starts_with("data:text/html") && source == "about:blank")
}

/// Links a page may open in the browser: where to get each provider's key,
/// the project, local model servers, and the microphone privacy page.
pub fn allowed_url(url: &str) -> bool {
    const EXACT: &[&str] = &[
        "ms-settings:privacy-microphone",
        "ms-settings:sound",
        "ms-settings:startupapps",
    ];
    if EXACT.contains(&url) {
        return true;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.contains('@') || host.contains(':') {
        return false;
    }
    const HOSTS: &[&str] = &[
        // 026-L8-crash-client: the site's privacy page ("Privacy" in Settings).
        "heffy.dev",
        "openrouter.ai",
        "platform.openai.com",
        "console.anthropic.com",
        // Anthropic's key page moved here (console.anthropic.com redirects).
        "platform.claude.com",
        "aistudio.google.com",
        "platform.deepseek.com",
        "console.groq.com",
        // The model step: how to install Codex (the ChatGPT plan), and
        // Anthropic's page on the API credits of Claude plans.
        "learn.chatgpt.com",
        "support.claude.com",
        "ollama.com",
        "lmstudio.ai",
        "github.com",
        // Speech to text: each service's own prices page and key page.
        "groq.com",
        "console.groq.com",
        "www.assemblyai.com",
        "deepgram.com",
        "console.deepgram.com",
        "ai.google.dev",
        "developers.openai.com",
    ];
    // S4d: on GitHub only the owner's repository (releases, source,
    // licences), never another repository's release page.
    let path = &rest[host.len()..];
    // U3-9 (N6): no dot segments, escapes or backslashes, which a browser
    // folds into another path (`/arcticloud/heffy/../../x/y`).
    let lower = path.to_ascii_lowercase();
    if path.contains('\\') || lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return false;
    }
    if path.split(['/', '?', '#']).any(|seg| seg == "." || seg == "..") {
        return false;
    }
    // 026-L8-crash-client: the site's own privacy page, and nothing else there.
    if host == "heffy.dev" {
        return path == "/src/privacy.html";
    }
    let github_ok = host != "github.com" || path == "/arcticloud/heffy" || path.starts_with("/arcticloud/heffy/");
    HOSTS.contains(&host) && github_ok && url.chars().all(|c| !c.is_control() && c != ' ')
}

/// The licences of Heffy's parts that come from others (the project it
/// started from, Python, the brain's packages), next to Heffy's own
/// LICENSE.txt in the install folder. build-msi.ps1 stages it from
/// `clients/windows/packaging/THIRD-PARTY-NOTICES.txt`.
pub const LICENCES_NAME: &str = "THIRD-PARTY-NOTICES.txt";
/// The same file in the repository, for a build that is not installed.
pub const LICENCES_URL: &str =
    "https://github.com/arcticloud/heffy/blob/main/clients/windows/packaging/THIRD-PARTY-NOTICES.txt";

/// `<install>\THIRD-PARTY-NOTICES.txt` for the app at
/// `<install>\bin\heffy.exe`, when it is there as a file. The page only asks
/// for "the licences"; it never names a path.
pub fn licences_file(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let file = exe.parent()?.parent()?.join(LICENCES_NAME);
    std::fs::metadata(&file).ok().filter(|m| m.is_file()).map(|_| file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{Settings, Shortcut};

    /// A source as the repository stores it, with LF line ends, whatever a
    /// checkout gave it (Git for Windows with core.autocrlf writes CRLF), so
    /// the checks below that quote several lines hold on every checkout.
    fn lf(s: &'static str) -> &'static str {
        if s.contains('\r') {
            Box::leak(s.replace("\r\n", "\n").into_boxed_str())
        } else {
            s
        }
    }
    static JS: std::sync::LazyLock<&'static str> = std::sync::LazyLock::new(|| lf(super::JS));
    static CSS: std::sync::LazyLock<&'static str> = std::sync::LazyLock::new(|| lf(super::CSS));

    #[test]
    fn every_page_is_self_contained_under_a_strict_csp() {
        for k in PageKind::ALL {
            let h = html(k, "abc123", true);
            assert!(h.contains("script-src 'nonce-abc123'"));
            assert!(h.contains("default-src 'none'"));
            assert!(!h.contains("unsafe-inline") && !h.contains("unsafe-eval"));
            assert!(h.contains(&format!("data-page=\"{}\"", k.name())));
            assert!(!h.contains("{{"), "no placeholder left in {k:?}");
            assert!(
                !h.contains("src=\"http") && !h.contains("url(http") && !h.contains("url(\"http"),
                "nothing loads from the network"
            );
            assert!(h.contains("<script nonce=\"abc123\">") && h.contains("<style nonce=\"abc123\">"));
        }
        assert_ne!(nonce(), nonce());
        // The companion data is JSON that cannot end its script element.
        for k in PageKind::ALL {
            let h = html(k, "n", false);
            let open = "<script type=\"application/json\" id=\"companion-data\">";
            let start = h.find(open).expect("the data element") + open.len();
            let end = start + h[start..].find("</script>").unwrap();
            let v: serde_json::Value = serde_json::from_str(&h[start..end]).expect("valid JSON");
            assert!(v["mark"]["small"].is_array(), "the mark on {k:?}");
            let n = v["companions"].as_array().unwrap().len();
            if matches!(k, PageKind::Settings | PageKind::Onboarding) {
                assert_eq!(n, crate::companion::all().len());
                assert_eq!(v["companions"][0]["id"], crate::companion::DEFAULT_ID);
                // The drawings come over the bridge, never inside the page.
                for c in v["companions"].as_array().unwrap() {
                    assert!(c.get("states").is_none(), "{k:?} carries the drawings of {}", c["id"]);
                }
            } else {
                assert_eq!(n, 0, "{k:?} needs only the mark");
            }
        }
        assert_eq!(nonce().len(), 32);
    }

    /// Round 3, the graphite design the owner chose: the chrome has no accent
    /// colour. Primary buttons are ink-black (light) or near-white (dark),
    /// selection is neutral, and the cobalt companion is the only colour on
    /// the pages. So no page colour may be orange (the app Heffy was forked
    /// from), violet (the owner said no) or blue (no accent in the chrome);
    /// the green done, red error and listening dot and yellow waiting are
    /// other hues and stay. Text on the primary button reads at 4.5:1 in
    /// both themes, and so does the secondary text on the window.
    #[test]
    fn the_chrome_is_graphite_and_no_page_colour_is_orange_violet_or_blue() {
        fn rgb(h: &str) -> [f64; 3] {
            let v = u32::from_str_radix(h, 16).unwrap();
            [((v >> 16) & 255) as f64, ((v >> 8) & 255) as f64, (v & 255) as f64]
        }
        fn hue_sat(c: [f64; 3]) -> (f64, f64) {
            let [r, g, b] = c.map(|x| x / 255.0);
            let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
            let d = mx - mn;
            if d < 1e-9 {
                return (0.0, 0.0);
            }
            let l = (mx + mn) / 2.0;
            let sat = d / (1.0 - (2.0 * l - 1.0).abs());
            let h = if mx == r {
                ((g - b) / d).rem_euclid(6.0)
            } else if mx == g {
                (b - r) / d + 2.0
            } else {
                (r - g) / d + 4.0
            };
            (h * 60.0, sat)
        }
        fn lum(c: [f64; 3]) -> f64 {
            let f = |x: f64| {
                let x = x / 255.0;
                if x <= 0.04045 {
                    x / 12.92
                } else {
                    ((x + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
        }
        let ratio = |a: [f64; 3], b: [f64; 3]| {
            let (x, y) = (lum(a), lum(b));
            (x.max(y) + 0.05) / (x.min(y) + 0.05)
        };
        let mut colours = Vec::new();
        for src in [*CSS, *JS] {
            for (i, _) in src.match_indices('#') {
                let hex: String = src[i + 1..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
                if hex.len() == 6 {
                    colours.push((format!("#{hex}"), rgb(&hex)));
                }
            }
            for (i, _) in src.match_indices("rgba(") {
                let body = &src[i + 5..i + src[i..].find(')').unwrap()];
                // A colour built in code ('rgba(' + r + ...) is not a literal.
                let Ok(n) = body
                    .split(',')
                    .map(|t| t.trim().parse::<f64>())
                    .collect::<Result<Vec<_>, _>>()
                else {
                    continue;
                };
                colours.push((format!("rgba({body})"), [n[0], n[1], n[2]]));
            }
        }
        assert!(colours.len() > 60, "{}", colours.len());
        for (name, c) in &colours {
            let (h, sat) = hue_sat(*c);
            assert!(
                !(sat > 0.45 && (8.0..36.0).contains(&h)),
                "orange colour {name} (hue {h:.0})"
            );
            assert!(
                !(sat > 0.35 && (245.0..300.0).contains(&h)),
                "violet colour {name} (hue {h:.0})"
            );
            assert!(
                !(sat > 0.35 && (180.0..245.0).contains(&h)),
                "blue accent colour {name} (hue {h:.0}) in the chrome"
            );
        }
        // The light tokens are in :root, the dark ones in the media block.
        let dark_at = CSS.find("@media (prefers-color-scheme: dark)").expect("a dark theme");
        let var = |name: &str, dark: bool| {
            let (from, pre) = if dark {
                (dark_at, format!("    --{name}: #"))
            } else {
                (0, format!("  --{name}: #"))
            };
            let at = from
                + CSS[from..]
                    .find(&pre)
                    .unwrap_or_else(|| panic!("--{name} (dark {dark})"));
            rgb(&CSS[at + pre.len()..at + pre.len() + 6])
        };
        for dark in [false, true] {
            assert!(
                ratio(var("on-fill", dark), var("fill", dark)) >= 4.5,
                "text on the primary button (dark {dark})"
            );
            assert!(
                ratio(var("on-fill", dark), var("fill-hover", dark)) >= 4.5,
                "text on the hovered primary button (dark {dark})"
            );
            let (_, sat) = hue_sat(var("fill", dark));
            assert!(sat < 0.1, "the primary button is graphite, not a colour (dark {dark})");
        }
        assert!(ratio(var("ink", false), var("mica", false)) >= 7.0);
        for v in ["ink-2", "ink-3", "ok", "bad", "warn"] {
            assert!(
                ratio(var(v, false), var("mica", false)) >= 4.5,
                "--{v} on the light window"
            );
        }
        for v in ["ok", "bad", "warn"] {
            assert!(
                ratio(var(v, true), var("mica", true)) >= 4.5,
                "--{v} on the dark window"
            );
        }
        assert!(
            CSS.contains(":focus-visible { outline: 2px solid var(--ink);"),
            "the focus ring is ink, in both themes"
        );
        // The overlay (pill, drawings, confirmation) keeps the cobalt of the
        // companion it draws.
        let light = crate::overlay::theme::Palette::new(false);
        assert_eq!(
            [light.canopy.r, light.canopy.g, light.canopy.b].map(|x| (x * 255.0).round() as u8),
            [0x3D, 0x5B, 0xFF]
        );
        for dark in [false, true] {
            let p = crate::overlay::theme::Palette::new(dark);
            for c in [p.canopy, p.canopy_hi, p.canopy_deep] {
                let (h, _) = hue_sat([c.r as f64 * 255.0, c.g as f64 * 255.0, c.b as f64 * 255.0]);
                assert!((215.0..245.0).contains(&h), "overlay accent hue {h:.0}");
            }
        }
    }

    /// Two branches each added a helper called `checkLine`; in one script the
    /// later declaration silently replaces the earlier one, the onboarding
    /// threw on its first view and drew nothing. No two functions at the top
    /// of app.js may share a name.
    #[test]
    fn no_two_functions_in_the_page_script_share_a_name() {
        let mut seen = std::collections::HashMap::new();
        for (n, line) in JS.lines().enumerate() {
            let rest = line
                .strip_prefix("  function ")
                .or_else(|| line.strip_prefix("  async function "));
            let Some(rest) = rest else { continue };
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                .collect();
            if let Some(first) = seen.insert(name.clone(), n + 1) {
                panic!("app.js declares {name} twice, on lines {first} and {}", n + 1);
            }
        }
        assert!(
            seen.contains_key("checkLine") && seen.contains_key("sttCheckLine"),
            "{:?}",
            seen.len()
        );
    }

    /// Merge 3: voice added three keys to the controller's list, and the API
    /// keys tab showed them by their variable names with no place to get one.
    /// Every key the app can store has a plain name there, and the note no
    /// longer says only the OpenAI key goes along for voice.
    #[test]
    fn every_stored_key_has_a_name_in_the_api_keys_tab() {
        let at = JS.find("const KEY_NAMES = {").expect("KEY_NAMES");
        let names = &JS[at..at + JS[at..].find("};").unwrap()];
        for env in crate::contracts::KEY_ENVS {
            assert!(
                names.contains(&format!("{env}: '")),
                "{env} has no name in the API keys tab"
            );
        }
        assert!(!JS.contains("(and the OpenAI key, for voice)"));
        assert!(
            JS.contains("STT_SERVICES.find((x) => x.key === env)"),
            "speech keys link to where to get one"
        );
    }

    /// UX-1: the onboarding is four visible steps — the brain, what leaves
    /// the PC and the permissions, the mode and the voice (with the voice test
    /// and Advanced), and the companion, practice and summary with one Finish.
    /// Every turn (and every section folded into a step) belongs to a known
    /// step, the dots count the four tabs, and the step line says "of" that
    /// count, not a fixed three.
    #[test]
    fn the_onboarding_has_every_branchs_step_in_order_and_pills_for_each() {
        let ob = &JS[JS.find("function OnboardingPage()").unwrap()..];
        let ob = &ob[..ob.find("\n  }\n").or_else(|| ob.find("\n  }\r\n")).unwrap()];
        let list = |name: &str| -> Vec<String> {
            let at = ob.find(&format!("const {name} = ")).unwrap_or_else(|| panic!("{name}"));
            let line = &ob[at..at + ob[at..].find(';').unwrap()];
            line.split(['[', '{'])
                .nth(1)
                .unwrap()
                .split([',', ']', '}'])
                .map(|t| t.trim().trim_matches('\'').to_string())
                .filter(|t| !t.is_empty())
                .collect()
        };
        let steps = list("STEPS");
        assert_eq!(steps, ["agent", "share", "voice", "ready"]);
        let tabs = list("TABS");
        assert_eq!(tabs, ["Brain", "Share and access", "Voice and mode", "Ready"]);
        let tab_of = list("TAB_OF");
        let mut indices: Vec<i32> = tab_of
            .iter()
            .map(|kv| kv.split(':').nth(1).unwrap().trim().parse().unwrap())
            .collect();
        assert_eq!(tab_of.len(), steps.len(), "every step has a pill: {tab_of:?}");
        indices.retain(|i| *i >= 0);
        indices.dedup();
        assert_eq!(
            indices,
            (0..tabs.len() as i32).collect::<Vec<_>>(),
            "each pill is one step's or more, in order"
        );
        // Every step opens on a turn, and every turn is one step's.
        let first = list("FIRST");
        assert_eq!(first.len(), steps.len(), "{first:?}");
        for (kv, s) in first.iter().zip(&steps) {
            assert!(kv.starts_with(&format!("{s}:")), "FIRST is in step order: {kv} for {s}");
        }
        let turn_step = list("TURN_STEP");
        let mut owners: Vec<String> = Vec::new();
        for kv in &turn_step {
            let owner = kv.split(':').nth(1).unwrap().trim().trim_matches('\'').to_string();
            assert!(steps.contains(&owner), "the turn {kv} names a step");
            if owners.last() != Some(&owner) {
                owners.push(owner);
            }
        }
        assert_eq!(owners, steps, "the turns run through the steps in order");
        for kv in &first {
            let turn = kv.split(':').nth(1).unwrap().trim().trim_matches('\'');
            assert!(ob.contains(&format!("      {turn}: ")), "the turn {turn} is drawn");
        }
        // The sections of the steps are present: disclosure and permissions
        // together, the voice test and Advanced, the companion, practice and
        // the one Finish.
        for want in [
            "'What I share'",
            "'What I need'",
            "'Try your voice'",
            "'Advanced'",
            "'Try your voice', 'small primary'",
            "'Who flies next to your pointer?",
            "'A practice run, if you want to see me work first'",
            "'When you are all set'",
            "t: 'Finish'",
        ] {
            assert!(ob.contains(want), "the onboarding step lost: {want}");
        }
        assert_eq!(
            ob.matches("t: 'Finish'").count(),
            1,
            "one Finish button for the ready step"
        );
        assert!(
            ob.contains("' of ' + TABS.length") || ob.contains("LX.f('Step {0} of {1}: {2}'"),
            "the step line counts the pills"
        );
        assert!(!ob.contains("of 3"), "no fixed count of three");
        // The wake word is on for a new install, so the permission line says
        // it also listens for the name.
        assert!(JS.contains(
            "'Hears you while you hold the talk keys, and listens on this PC for its name while the wake word is on.'"
        ));
    }

    /// Round 3: the conversation keeps the locks of the steps it replaced.
    /// Continue waits for a model that passed its check, for speech to text
    /// and for the wake word to listen or be off; Skip on the brain step warns
    /// once; the wake word starts only from Start listening; the disclosure is
    /// agreed by its own button, and skipping never passes it.
    #[test]
    fn the_conversation_keeps_every_lock_of_the_setup() {
        let ob = &JS[JS.find("function OnboardingPage()").unwrap()..];
        let ob = &ob[..ob.find("\n  }\n").or_else(|| ob.find("\n  }\r\n")).unwrap()];
        for want in [
            "off: !connected()",
            "'Connect a brain to continue'",
            "skipArmed ? 'Skip anyway'",
            "'Heffy will not work until a brain is connected. You can connect one later from the Heffy panel.'",
            "if (!connected() && !skipArmed) { skipArmed = true; render(); return; }",
            "go('share', 'Set up later')",
            "off: !!problem || k === 'busy' || k === 'bad'",
            "'Set up speech to text first'",
            "'Setting up the wake word'",
            "'Continue without the wake word'",
            "remember(); send({ type: 'wake_setup' })",
            "send({ type: 'accept_disclosure' }); go('voice', 'I understand')",
            "off: S().capture_mode === 'private' && !S().private_app",
            "'Agree to what is sent first'",
            "if (!S().start_mode_chosen) send({ type: 'choose_start_mode', mode: S().mode === 'dry-run' ? 'dry-run' : 'drive' })",
            "send({ type: 'choose_start_mode', mode })",
            "save({ onboarded: true });",
            "send({ type: 'finish_onboarding' });",
        ] {
            assert!(ob.contains(want), "the onboarding lost: {want}");
        }
        assert_eq!(
            ob.matches("type: 'wake_setup'").count(),
            2,
            "Start listening and Try again only"
        );
        // A key goes only into a check with its provider, never saved first.
        assert!(!ob.contains("type: 'save_key'"));
    }

    /// Round 3, Settings > Appearance: four text sizes and four fonts for the
    /// panel. The fonts ride inline (no network, no files) in the panel and
    /// Settings only, each family has its SIL OFL licence next to it, and the
    /// page knows exactly the values the settings file takes.
    #[test]
    fn the_panel_and_settings_carry_the_appearance_fonts() {
        for k in PageKind::ALL {
            let h = html(k, "n", false);
            let faces = h.matches("@font-face{").count();
            if with_fonts(k) {
                assert_eq!(faces, FONTS.len(), "{k:?}");
                assert!(h.contains("font-src data:;"), "{k:?}");
                for (family, _) in FONTS {
                    assert!(
                        h.contains(&format!("font-family:\"{family}\";src:url(data:font/woff2;base64,")),
                        "{family} in {k:?}"
                    );
                    assert!(CSS.contains(&format!("\"{family}\"")), "the stylesheet names {family}");
                }
            } else {
                assert_eq!(faces, 0, "{k:?} needs no fonts");
                assert!(h.contains("font-src 'none';"), "{k:?}");
            }
        }
        for (_, bytes) in FONTS {
            assert_eq!(&bytes[..4], b"wOF2");
            assert!(bytes.len() < 64_000, "subset fonts stay small: {}", bytes.len());
        }
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
        for family in ["atkinson-hyperlegible", "lexend", "source-sans-3"] {
            let licence = std::fs::read_to_string(dir.join(family).join("OFL.txt")).unwrap_or_default();
            assert!(
                licence.contains("SIL OPEN FONT LICENSE Version 1.1"),
                "{family} ships with its licence"
            );
        }
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
        // The values of settings.text_size and settings.font, and a class for each.
        for (list, values, prefix) in [
            ("const TEXT_SIZES = [", ["small", "default", "large", "xlarge"], ".ts-"),
            (
                "const FONTS = [",
                ["system", "atkinson", "lexend", "source-sans"],
                ".pf-",
            ),
        ] {
            let at = JS.find(list).unwrap_or_else(|| panic!("{list}"));
            let body = &JS[at..at + JS[at..].find("];").unwrap()];
            for v in values {
                assert!(body.contains(&format!("v: '{v}'")), "{v} in {list}");
                assert!(CSS.contains(&format!("{prefix}{v} ")), "{prefix}{v} in the stylesheet");
            }
        }
        assert!(
            JS.contains("save({ text_size: ") && JS.contains("save({ font: "),
            "Appearance saves both"
        );
    }

    /// The pages' WOFF2 cuts are Modified Versions under the SIL OFL, so none
    /// may be known by a Reserved Font Name: Source Sans 3 reserves 'Source'
    /// (its cut is "Heffy Sans Narrow"), Lexend reserves "RevReading Lexend",
    /// Atkinson Hyperlegible Next reserves none. Every naming record but the
    /// copyright, trademark and licence ones is checked; the copyright and
    /// licence stay; the page's @font-face uses the cut's own family name; the
    /// full TTF the overlay embeds keeps its original name; and the person
    /// still reads "Source Sans 3" in Appearance, saved as `source-sans`.
    #[cfg(windows)]
    #[test]
    fn no_page_font_cut_carries_a_reserved_font_name() {
        use windows::Win32::Graphics::DirectWrite::*;
        // (name id, text) of the Windows Unicode records of an sfnt.
        fn names(sfnt: &[u8]) -> Vec<(u16, String)> {
            let be16 = |o: usize| u16::from_be_bytes([sfnt[o], sfnt[o + 1]]);
            let be32 = |o: usize| u32::from_be_bytes([sfnt[o], sfnt[o + 1], sfnt[o + 2], sfnt[o + 3]]) as usize;
            let dir = (0..be16(4) as usize)
                .map(|i| 12 + 16 * i)
                .find(|&o| &sfnt[o..o + 4] == b"name")
                .expect("a name table");
            let at = be32(dir + 8);
            let strings = at + be16(at + 4) as usize;
            let mut out = Vec::new();
            for i in 0..be16(at + 2) as usize {
                let r = at + 6 + 12 * i;
                let (platform, id, len, off) = (be16(r), be16(r + 6), be16(r + 8) as usize, be16(r + 10) as usize);
                if platform == 3 {
                    let s = &sfnt[strings + off..strings + off + len];
                    let units: Vec<u16> = s.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                    out.push((id, String::from_utf16_lossy(&units)));
                }
            }
            out
        }
        // DirectWrite decodes the WOFF2 the way the WebView does.
        fn unpack(woff2: &[u8]) -> Vec<u8> {
            unsafe {
                let f: IDWriteFactory5 =
                    DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED).expect("a DirectWrite factory");
                let stream = f
                    .UnpackFontFile(
                        DWRITE_CONTAINER_TYPE_WOFF2,
                        woff2.as_ptr() as *const _,
                        woff2.len() as u32,
                    )
                    .expect("DirectWrite unpacks the WOFF2");
                let size = stream.GetFileSize().expect("its size");
                let (mut start, mut ctx) = (std::ptr::null_mut(), std::ptr::null_mut());
                stream
                    .ReadFileFragment(&mut start, 0, size, &mut ctx)
                    .expect("its bytes");
                let bytes = std::slice::from_raw_parts(start as *const u8, size as usize).to_vec();
                stream.ReleaseFileFragment(ctx);
                bytes
            }
        }
        const KEEP: [u16; 4] = [0, 7, 13, 14]; // copyright, trademark, licence, licence URL
        const RESERVED: [&str; 2] = ["Source", "RevReading"];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
        let mut shipped = 0;
        for family in std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_dir()) {
            for file in std::fs::read_dir(family.path().join("web")).unwrap().flatten() {
                if file.path().extension().and_then(|e| e.to_str()) != Some("woff2") {
                    continue;
                }
                shipped += 1;
                let bytes = std::fs::read(file.path()).unwrap();
                assert!(
                    FONTS.iter().any(|(_, b)| *b == bytes.as_slice()),
                    "{:?} is one of the page fonts",
                    file.path()
                );
                let n = names(&unpack(&bytes));
                for (id, s) in n.iter().filter(|(id, _)| !KEEP.contains(id)) {
                    for r in RESERVED {
                        assert!(
                            !s.contains(r),
                            "{:?}: name {id} {s:?} carries the reserved {r:?}",
                            file.path()
                        );
                    }
                }
                assert!(
                    n.iter().any(|(id, s)| *id == 13 && s.contains("SIL Open Font License")),
                    "{:?} keeps its licence",
                    file.path()
                );
            }
        }
        assert_eq!(shipped, FONTS.len());
        for (family, bytes) in FONTS {
            let n = names(&unpack(bytes));
            assert!(
                n.iter().any(|(id, s)| *id == 1 && s == family),
                "{family} is the cut's own family name"
            );
        }
        // The renamed cut keeps Adobe's copyright, Reserved Font Name and trademark records.
        let cut = names(&unpack(FONTS[2].1));
        assert!(
            cut.contains(&(1, "Heffy Sans Narrow".to_string())) && cut.contains(&(16, "Heffy Sans Narrow".to_string()))
        );
        assert!(cut.contains(&(6, "HeffySansNarrow-Regular".to_string())));
        assert!(
            cut.iter()
                .any(|(id, s)| *id == 0 && s.contains("Adobe") && s.contains("Reserved Font Name"))
        );
        assert!(
            cut.iter()
                .any(|(id, s)| *id == 7 && s.starts_with("Source is a trademark of Adobe"))
        );
        // The full TTF the overlay embeds is the original file under its own name.
        let ttf = crate::overlay::fonts::FILES
            .iter()
            .find(|f| f.folder == "source-sans-3")
            .unwrap();
        assert!(names(ttf.bytes).contains(&(16, "Source Sans 3".to_string())));
        assert_eq!(
            crate::overlay::theme::FontChoice::SourceSans.family(),
            Some("Source Sans 3")
        );
        // The person reads the face's real name; the saved value is the contract.
        assert!(JS.contains("{ v: 'source-sans', t: 'Source Sans 3', d: 'Narrow, fits more words' }"));
        assert!(CSS.contains(".pf-source-sans { --pf: \"Heffy Sans Narrow\", var(--font); }"));
        assert!(!CSS.contains("\"Source Sans"), "no stack names the reserved family");
    }

    /// "How to get this key" (TASK-UI-HINTS): one table in app.js for setup
    /// and Settings. Every provider whose key setup or Settings asks for has
    /// an entry; each entry has three to five steps, the page its first step
    /// opens is https on that provider's own host and passes the shell's
    /// allowlist, and the source the steps were read from is on the same
    /// host, with the date. The hints never ask for the key anywhere but the
    /// field, and the advice after a failed check reads only how the typed
    /// key starts, never shows it back.
    #[test]
    fn every_offered_key_has_its_steps_on_its_own_host() {
        let start = JS.find("  const KEY_HINTS = ").expect("the table") + "  const KEY_HINTS = ".len();
        let end = start + JS[start..].find(";\n  // KEY_HINTS end").expect("the end mark");
        let table: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&JS[start..end]).expect("strict JSON");
        // The providers that ask for a key: the brain's and speech to text's.
        let vendors = |list: &str| -> Vec<(String, bool)> {
            let at = JS.find(list).unwrap_or_else(|| panic!("{list}"));
            let body = &JS[at..at + JS[at..].find("\n  ];").unwrap()];
            body.split("{ v: '")
                .skip(1)
                .map(|s| {
                    (
                        s[..s.find('\'').unwrap()].to_string(),
                        !s[..s.find('}').unwrap_or(s.len())].contains("key: null"),
                    )
                })
                .collect()
        };
        let mut offered: Vec<String> = vendors("const PROVIDERS = [")
            .into_iter()
            .filter(|(_, k)| *k)
            .map(|(v, _)| v)
            .collect();
        for (v, _) in vendors("const STT_SERVICES = [") {
            if !offered.contains(&v) {
                offered.push(v);
            }
        }
        assert_eq!(offered.len(), 8, "{offered:?}");
        let mut keys: Vec<&String> = table.keys().collect();
        keys.sort();
        let mut want: Vec<&String> = offered.iter().collect();
        want.sort();
        assert_eq!(keys, want, "one entry for each provider offered, and no other");
        let own = |v: &str| -> &[&str] {
            match v {
                "openrouter" => &["openrouter.ai"],
                "openai" => &["openai.com"],
                "anthropic" => &["claude.com", "anthropic.com"],
                "gemini" => &["google.com"],
                "deepseek" => &["deepseek.com"],
                "groq" => &["groq.com"],
                "assemblyai" => &["assemblyai.com"],
                "deepgram" => &["deepgram.com"],
                _ => panic!("no host for {v}"),
            }
        };
        let host = |url: &str| -> String {
            let rest = url
                .strip_prefix("https://")
                .unwrap_or_else(|| panic!("https only: {url}"));
            rest.split(['/', '?', '#']).next().unwrap().to_string()
        };
        let on_own = |v: &str, url: &str| {
            own(v)
                .iter()
                .any(|d| host(url) == *d || host(url).ends_with(&format!(".{d}")))
        };
        for (v, e) in &table {
            let s = |k: &str| {
                e.get(k)
                    .and_then(|x| x.as_str())
                    .unwrap_or_else(|| panic!("{v}.{k}"))
                    .to_string()
            };
            let page = s("page");
            assert!(
                on_own(v, &page) && allowed_url(&page),
                "{v}: {page} is the provider's own page and the shell opens it"
            );
            let source = s("source");
            assert!(
                on_own(v, &source),
                "{v}: the steps come from the provider's own documentation, {source}"
            );
            let checked = s("checked");
            assert!(
                checked.len() == 10 && checked.as_bytes()[4] == b'-' && checked.starts_with("20"),
                "{v}: checked {checked}"
            );
            let steps: Vec<String> = e["steps"]
                .as_array()
                .expect("steps")
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect();
            assert!((3..=5).contains(&steps.len()), "{v}: three to five steps");
            if let Some(p) = e.get("prefix").and_then(|x| x.as_str()) {
                assert!(!p.is_empty() && p.is_ascii() && !p.contains(' '), "{v}: prefix {p:?}");
            }
            let a = s("a");
            assert!(a.starts_with("a ") || a.starts_with("an "), "{v}: {a}");
            let mut texts = steps.clone();
            for k in ["open", "money", "credit", "list", "name"] {
                assert!(!s(k).is_empty(), "{v}.{k}");
                texts.push(s(k));
            }
            for t in &texts {
                let low = t.to_lowercase();
                for word in ["simply", "just "] {
                    assert!(!low.contains(word), "{v}: no {word:?} in {t:?}");
                }
                // A key is pasted into the field and nowhere else.
                for (i, _) in low.match_indices("paste") {
                    assert!(
                        low[i..].starts_with("paste it here") || low[i..].starts_with("paste the key here"),
                        "{v}: {t:?}"
                    );
                }
            }
        }
        // Anthropic's tile, from the owner's first run of 0.2.1.
        let anthropic = table["anthropic"]["steps"].to_string();
        assert!(anthropic.contains("Somewhere else"), "{anthropic}");
        // Setup's key step, the provider list, Settings > API keys and
        // Models, and speech to text all use the same block.
        assert!(
            JS.contains("'How to get this key'")
                && JS.contains("'How do I get a key?'")
                && JS.contains("'Show all steps'")
        );
        assert!(
            JS.matches("keyHelp(").count() >= 5,
            "the key step, API keys, Models and speech to text"
        );
        assert!(
            JS.contains("orow(x.t, (KEY_HINTS[x.v] || {}).list,")
                && JS.contains("orow('Your own server', CUSTOM_LIST,")
        );
        assert!(
            JS.contains("x.v === 'openrouter' ? h('span', { class: 'note' }, 'Recommended')"),
            "OpenRouter stays Recommended"
        );
        // The advice after a failed check: only how the text starts.
        let at = JS.find("function keyOwner(").unwrap();
        let advice = &JS[at..at + JS[at..].find("\n  }\n\n").unwrap()];
        let at2 = JS.find("function keyAdvice(").unwrap();
        let advice2 = &JS[at2..at2 + JS[at2..].find("\n  }\n").unwrap()];
        for body in [advice, advice2] {
            assert!(
                !body.contains("+ typed")
                    && !body.contains("typed +")
                    && !body.contains("typed.slice")
                    && !body.contains("typed.length"),
                "the key is never shown back"
            );
        }
        // Old key links are gone: the first step is the way to the page.
        assert!(
            !JS.contains("'Get a key at '")
                && !JS.contains("'Make a new key at '")
                && !JS.contains("link('Get one at '")
        );
    }

    /// The seam between the pages and the overlay: the Appearance page offers
    /// exactly the values the overlay and the controller accept
    /// (`overlay::theme`), in the same order, and an unknown value falls back
    /// to the same default on both sides.
    #[test]
    fn the_appearance_page_and_the_overlay_take_the_same_values_and_defaults() {
        use crate::overlay::theme::{FontChoice, TextSize};
        let values = |list: &str| -> Vec<String> {
            let at = JS.find(list).unwrap_or_else(|| panic!("{list}"));
            let body = &JS[at..at + JS[at..].find("];").unwrap()];
            body.split("v: '")
                .skip(1)
                .map(|s| s[..s.find('\'').unwrap()].to_string())
                .collect()
        };
        let sizes: Vec<String> = TextSize::ALL.iter().map(|t| t.key().to_string()).collect();
        let fonts: Vec<String> = FontChoice::ALL.iter().map(|f| f.key().to_string()).collect();
        assert_eq!(
            values("const TEXT_SIZES = ["),
            sizes,
            "the page's sizes are the overlay's"
        );
        assert_eq!(values("const FONTS = ["), fonts, "the page's fonts are the overlay's");
        // An unknown value: the page shows the default, the overlay and the
        // settings file use the same one.
        let (ds, df) = (TextSize::default().key(), FontChoice::default().key());
        assert_eq!((ds, df), ("default", "system"));
        assert!(
            JS.contains(&format!("? s.text_size : '{ds}')")),
            "the page falls back to {ds}"
        );
        assert!(
            JS.contains(&format!("? s.font : '{df}')")),
            "the page falls back to {df}"
        );
        let s = crate::contracts::Settings::default();
        assert_eq!(
            (s.text_size.as_str(), s.font.as_str()),
            (ds, df),
            "a new settings file starts on the same default"
        );
        let a = crate::overlay::theme::Appearance::of("huge", "comic-sans");
        assert_eq!(
            (a.size, a.font),
            (TextSize::default(), FontChoice::default()),
            "the overlay falls back too"
        );
    }

    /// G2-1: the tray's Quit and Check-for-updates count only a real click on
    /// their own item (its place read while the menu was on screen, and no
    /// place means no click counts) or a real Enter or Q, all from after the
    /// menu opened.
    #[test]
    fn g2_1_the_tray_menu_picks_count_only_input_from_after_the_menu_opened() {
        let win = include_str!("win.rs");
        let tray = &win[win.find("fn tray_menu(&mut self)").unwrap()..];
        let tray = &tray[..tray.find("fn cleanup(&mut self)").unwrap()];
        let reset = tray.find("super::clicks::reset();").expect("the clicks are forgotten");
        assert!(
            reset < tray.find("TrackPopupMenuEx(").unwrap(),
            "before the menu opens, not after"
        );
        assert!(tray.contains("MENU_ITEMS.with_borrow_mut(Vec::clear);"));
        assert!(
            !tray.contains("GetMenuItemRect"),
            "the menu is gone by then; the place is read while it is up"
        );
        assert!(win.contains("WM_MENUSELECT if role == ROLE_TRAY => note_menu_item(wp, lp)"));
        assert!(tray.contains("tray_pick_is_real(rect, crate::hotkeys::take_real_confirm_key(since)"));
        assert!(!tray.contains("recent_real_key"), "any key counts again");
        assert!(tray.contains("UiAction::CheckUpdates { injected: !real }"));
        assert!(tray.contains("UiAction::Quit { injected: !real }"));
    }

    /// G2-2: "Check now" is an answer button, the shell checks its click, and
    /// the controller drops a check a program asked for or one during a task.
    #[test]
    fn g2_2_check_now_answers_only_to_a_real_click() {
        assert!(!JS.contains("send({ type: 'check_updates' })"), "a bare check is back");
        assert!(JS.contains("answerButtons(() => 0, () => true)('Check now', '', () => ({ type: 'check_updates' }))"));
        let win = include_str!("win.rs");
        let arm = &win[win
            .find("if let UiAction::CheckUpdates { injected } = &mut a {")
            .unwrap()..];
        let arm = &arm[..arm.find("if let UiAction::RestartToUpdate").unwrap()];
        assert!(arm.contains("panel_click(self.hosts[i].hwnd, json)"));
    }

    /// A home folder access denial shows its own reason and a Repair button
    /// that takes a real click only (the shell checks it before one UAC).
    #[test]
    fn home_access_denial_offers_a_real_click_repair_button() {
        assert!(
            !JS.contains("send({ type: 'repair_home_access' })"),
            "a bare repair message is back"
        );
        assert!(
            JS.contains("answerButtons(() => V && V.brain.detail, () => V && V.brain.state === 'home_access_denied')")
        );
        assert!(JS.contains("'Repair access'") && JS.contains("Windows will ask for permission once."));
        assert!(JS.contains("b.state === 'home_access_denied'"));
        let win = include_str!("win.rs");
        let arm = &win[win
            .find("if let UiAction::RepairHomeAccess { injected } = &mut a {")
            .unwrap()..];
        let arm = &arm[..arm
            .find("if let UiAction::CheckUpdates { injected } = &mut a {")
            .unwrap()];
        assert!(arm.contains("self.view.brain.state != BrainState::HomeAccessDenied"));
        assert!(arm.contains("panel_click(self.hosts[i].hwnd, json)"));
        assert!(JS.contains("'repair_home_access'"));
    }

    /// UX-4: the error card speaks in Heffy's one voice: what happened ->
    /// what to do -> what still works. One main button by `fix`, a secondary
    /// "Pick another model" link, "Your request is saved" only when the
    /// controller keeps it, no update card competing with the error.
    #[test]
    fn the_error_card_speaks_in_one_voice_and_hides_the_update() {
        let panel = &JS[JS.find("function Panel()").unwrap()
            ..JS.find("// ---------------------------------------------------------------- History")
                .unwrap()];
        assert!(panel.contains("const connectBtn = button('Connect a model', 'primary'"));
        assert!(panel.contains("setText(probTitle, 'Heffy can\u{2019}t think right now.');"));
        assert!(panel.contains("Your request is saved."));
        assert!(panel.contains("Settings and History still work."));
        assert!(panel.contains("show(probSaved, !!ct && !!ct.saved);"));
        assert!(panel.contains("show(probWorks, !problem.classList.contains('slim'));"));
        assert!(panel.contains("show(updateCard, !problemShown);"));
        assert!(panel.contains("show(otherLink, ct ? !(ct.fix === 'connect' && !onPc) : onPc);"));
        assert!(!panel.contains("I can\u{2019}t think"));
        assert!(!panel.contains("My brain is not running"));
        assert!(!panel.contains("Connect a brain'"));
        let css = lf(include_str!("../../ui/style.css"));
        assert!(css.contains(".p-problem .p-saved {") && css.contains(".p-problem .p-works {"));
        let contracts = lf(include_str!("../contracts.rs"));
        assert!(
            contracts.contains("    pub saved: bool,"),
            "CantThink carries whether the request is kept"
        );
        let state = lf(include_str!("../controller/state.rs"));
        assert!(state.contains("self.saved_ask = Some(t.to_string());"));
        assert!(state.contains("if let Some(text) = self.saved_ask.take()"));
    }

    /// G8: the notice's two buttons are answer buttons (a real click with its
    /// proof), and the shell checks that click like a question's Yes.
    #[test]
    fn g8_the_update_notice_answers_only_to_a_real_click() {
        assert!(
            !JS.contains("send({ type: 'update_notice', keep"),
            "a bare notice answer is back"
        );
        let notice = JS.split("const noticeBtn = ").nth(1).unwrap().lines().next().unwrap();
        assert!(notice.contains("answerButtons(") && notice.contains("type: 'update_notice', keep"));
        assert_eq!(JS.matches("noticeBtn('").count(), 2);
        let win = include_str!("win.rs");
        let arm = &win[win
            .find("if let UiAction::UpdateNotice { injected, .. } = &mut a {")
            .unwrap()..];
        let arm = &arm[..arm.find("if let UiAction::RestartToUpdate").unwrap()];
        assert!(arm.contains("panel_click(self.hosts[i].hwnd, json)") && arm.contains("self.view.update.notice"));
    }

    /// G1: Restart (the card, the folded line, Settings) and the panel's Quit
    /// send the proof of a real click (`injected: false` and the two points),
    /// not a bare message, which the shell takes as made by a program.
    #[test]
    fn g1_restart_and_quit_buttons_carry_the_proof_of_a_real_click() {
        assert!(
            !JS.contains("send({ type: 'restart_to_update' })"),
            "a bare restart message is back"
        );
        assert!(
            !JS.contains("iconBtn('power'"),
            "the panel's Quit is a plain icon button again"
        );
        let restart = JS.split("const restartBtn = ").nth(1).unwrap().lines().next().unwrap();
        assert!(restart.contains("answerButtons(") && restart.contains("type: 'restart_to_update'"));
        let quit = &JS[JS.find("const quitBtn = ").unwrap()..];
        let quit = quit.split(";\n").next().unwrap();
        assert!(quit.contains("answerButtons(") && quit.contains("() => ({ type: 'quit' })"));
        // All three Restart places and the panel's Quit use them.
        assert_eq!(JS.matches("restartBtn('").count(), 3);
        assert!(
            JS.contains(
                "h('div', { class: 'p-foot-row' }, goes, iconBtn('clock', 'History', 'open_history'), quitBtn)"
            )
        );
        // The proof is what answerButtons adds to the action.
        assert!(JS.contains("send({ ...reply, injected: false, points: [...press.point, ...release] })"));
    }

    /// N4, round 3: a long question grows the panel up to what fits on a
    /// 1366x768 screen above the taskbar, then its text scrolls in its own
    /// box. Yes waits for the settle time and for the text read to the end,
    /// answers only a real mouse click, and goes with the question's own id.
    #[test]
    fn yes_waits_for_the_whole_question_to_be_read() {
        assert!(JS.contains("Math.min(696,"), "the panel stops at 696 px");
        assert!(JS.contains("readyAt = performance.now() + 1240"), "the settle time");
        assert!(
            JS.contains("(e, b) => settled(e) && (!b.classList.contains('yes') || readToEnd())"),
            "Yes waits for the end of the text"
        );
        assert!(JS.contains("send({ ...reply, injected: false, points: [...press.point, ...release] })"));
        assert!(JS.contains("e.isTrusted && e.isPrimary && e.pointerType === 'mouse' && e.button === 0"));
        assert!(
            JS.contains("type: 'confirm_reply', id: V.confirm.id"),
            "the reply carries the question's id"
        );
        let css = CSS
            .split(".c-actions.stack")
            .nth(1)
            .expect("the buttons stack when two do not fit");
        assert!(css.split('}').next().unwrap().contains("grid-template-columns: 1fr"));
    }

    /// UX-5: the confirmation's buttons read “Don’t send” and “Allow” in the
    /// panel, the Appearance preview and (in `overlay/layout.rs`) the pill.
    /// The card says that only a click can answer when voice cannot, and the
    /// countdown stepper goes up to 15 seconds.
    #[test]
    fn the_confirmation_offers_dont_send_and_allow() {
        assert!(JS.contains("confirmBtn('Don’t send', false, 'no')"));
        assert!(JS.contains("confirmBtn('Allow', true, 'primary yes')"));
        assert!(JS.contains("h('button', { class: 'btn no', type: 'button', tabindex: '-1' }, 'Don’t send')"));
        assert!(JS.contains("h('button', { class: 'btn primary yes', type: 'button', tabindex: '-1' }, 'Allow')"));
        assert!(JS.contains("Click Allow. Voice can’t approve this."));
        assert!(
            JS.contains("c.voice && !c.detail"),
            "a detail question shows click-only text"
        );
        assert!(JS.contains("'No answer counts as No.'"));
        assert!(JS.contains("Math.min(15, Math.max(1, Math.round(S().countdown) + d))"));
        let rule = CSS
            .split(".c-note")
            .nth(1)
            .expect("the note style")
            .split('}')
            .next()
            .unwrap();
        assert!(rule.contains("white-space: pre-line"), "{rule}");
    }

    /// Round 2's rule, kept in round 3: the panel is quiet. Idle shows the
    /// request line and the mode; everything else is one step away and still
    /// there. S20: while the microphone is open the header says so, with the
    /// red dot, whatever the panel shows (a task, a question). Where things
    /// go is one grey line whose click shows the whole sentence. History and
    /// Quit are icons, Recent lives in History and the last result shows as
    /// one line for a minute after a task ends, and Live is a small switch.
    #[test]
    fn the_panel_is_quiet_and_keeps_every_function() {
        let panel = &JS[JS.find("function Panel()").unwrap()
            ..JS.find("// ---------------------------------------------------------------- History")
                .unwrap()];
        // S20: the open microphone takes the header's words and its red dot.
        assert!(panel.contains("const micOpen = !!wk.listening || !!v.listening;"));
        assert!(panel.contains("statusText.classList.toggle('hot', micOpen);"));
        assert!(
            panel.contains("word = wk.heard ? 'Listening to you' : LX.f('Listening for \u{201C}{0}\u{201D}', name);")
        );
        assert!(CSS.contains(".p-status.hot .rec-dot { display: inline-block; }"));
        let head = &panel[..panel.find("const head").unwrap()];
        assert!(head.contains("role: 'status'"), "the header's words are read out");
        // Where things go: the short line, and the whole sentence behind it.
        assert!(
            panel.contains("setText(goesLine, goesText(v));")
                && panel.contains("setText(goesFull, sendingText(v) + '.');")
        );
        assert!(panel.contains("'aria-expanded': 'false', 'aria-controls': 'p-goes-full'"));
        let short = &JS[JS.find("function goesText").unwrap()..];
        let short = &short[..short.find("\n  }").unwrap()];
        assert!(
            short.contains("recipients(s, v.live_on)"),
            "the short line names the same companies"
        );
        // History, Quit, Live and the last result are still on the panel.
        assert!(
            panel.contains("iconBtn('clock', 'History', 'open_history')")
                && panel.contains("'Quit Heffy'")
                && panel.contains("quitBtn")
        );
        assert!(
            panel.contains("role: 'switch', 'aria-label': 'Live mode', onclick: () => {")
                && panel.contains("send({ type: 'live', on: !V.live_on });")
        );
        assert!(
            panel.contains("const LAST_FOR = 60;")
                && panel.contains("onclick: () => send({ type: 'open_history' }) }, lastGlyph")
        );
        // And idle carries nothing else: no Recent list, no rows of text.
        for gone in [
            "'Recent'",
            "'See all'",
            "p-wakemic",
            "p-sending",
            "p-heard",
            "'Talk while it watches and acts'",
            "modelLink",
        ] {
            assert!(!panel.contains(gone), "{gone} is back on the panel");
        }
        let top = &panel[panel.find("const top = ").unwrap()..];
        // UpdateCard shows only the notice before the first update check or an
        // update that is ready to install, and folds to one line after Later.
        // An error on screen puts it away until it is fixed.
        assert_eq!(
            &top[..top.find(';').unwrap()],
            "const top = h('div', { class: 'p-top' }, head, problem, askCard, confirmCard, ask, notices, updateCard, modeBox)"
        );
        assert!(panel.contains("const updateCard = UpdateCard();"));
        assert!(panel.contains("show(updateCard, !problemShown);"));
    }

    /// UX-3a, 0.2.5: the panel shows the two everyday modes as Show me
    /// (dry-run) and Do it (drive, whose first press is the one OK it needs),
    /// and folds Background and Guide into a compact More modes disclosure
    /// that opens itself while one of them is picked. Settings keeps its
    /// four-way Mode control, and the values sent stay dry-run, background,
    /// drive and guide.
    #[test]
    fn the_panel_shows_two_main_modes_and_folds_the_rest() {
        let panel = &JS[JS.find("function Panel()").unwrap()
            ..JS.find("// ---------------------------------------------------------------- History")
                .unwrap()];
        assert!(
            panel.contains("{ v: 'dry-run', t: 'Show me'"),
            "Show me is one of the two main choices"
        );
        assert!(
            panel.contains("{ v: 'drive', t: 'Do it'"),
            "Do it is one of the two main choices"
        );
        assert!(
            panel.contains("const PANEL_MORE_MODES = [")
                && panel.contains("{ v: 'background', t: 'Background'")
                && panel.contains("{ v: 'guide', t: 'Guide'")
        );
        assert!(
            panel.contains("'More modes'")
                && panel.contains("'aria-expanded': 'false'")
                && panel.contains("'aria-controls': 'p-more-modes'")
        );
        assert!(panel.contains("const extra = V.mode === 'background' || V.mode === 'guide';"));
        assert!(
            panel.contains("const open = moreOpen || extra;"),
            "Drive or Guide opens More modes"
        );
        assert!(panel.contains("moreBtn.setAttribute('aria-expanded', String(open));"));
        assert!(
            panel.contains("send({ type: 'set_mode', mode: m })"),
            "the mode values are unchanged"
        );
        assert!(
            panel.contains(
                "send(m === 'drive' ? { type: 'choose_start_mode', mode: m } : { type: 'set_mode', mode: m })"
            ),
            "pressing Do it is the one OK"
        );
        assert!(
            panel.contains("modeLine(Object.assign({}, v.settings, { mode: v.mode }))"),
            "the mode line stays"
        );
        assert!(panel.contains("const modeBox = h('div', { class: 'p-mode' }, modeSeg, moreBtn, moreModes"));
        // Settings still offers all four modes in its own control.
        assert!(JS.contains("segments('Mode', MODES, () => V.mode, (m) => { send({ type: 'set_mode', mode: m }); })"));
        let css = CSS.split(".p-mode {").nth(1).expect("the panel's mode styles");
        let css = &css[..css.find('}').unwrap()];
        assert!(!css.contains("repeat(4, 1fr)"), "no four equal modes on the panel");
        assert!(CSS.contains(".p-mode .segments { display: grid; grid-template-columns: repeat(2, 1fr); }"));
        assert!(CSS.contains(".p-more-modes .segments button[aria-checked=\"true\"]"));
    }

    /// A page goes to WebView2 through `NavigateToString`, which refuses more
    /// than 2 MB, and the page becomes a base64 `data:` URL (4/3 the size).
    /// The companions ride inline in Settings and the onboarding, so a heavy
    /// art set must fail here and not as a blank Settings window.
    #[test]
    fn every_page_fits_what_webview2_can_load() {
        const BUDGET: usize = 1_400_000;
        for k in PageKind::ALL {
            let n = html(k, "n", false).len();
            assert!(
                n < BUDGET,
                "{k:?} is {n} bytes; WebView2 loads at most about {BUDGET} (the companion assets are too heavy)"
            );
        }
    }

    #[test]
    fn the_licences_are_the_installed_file_next_to_bin() {
        let root = std::env::temp_dir().join(format!("heffy-licences-{}", std::process::id()));
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("heffy.exe");
        assert_eq!(licences_file(&exe), None, "a build that is not installed has no file");
        std::fs::create_dir_all(root.join(LICENCES_NAME)).unwrap();
        assert_eq!(licences_file(&exe), None, "a folder of that name is not the file");
        std::fs::remove_dir(root.join(LICENCES_NAME)).unwrap();
        std::fs::write(root.join(LICENCES_NAME), "notices").unwrap();
        assert_eq!(licences_file(&exe), Some(root.join(LICENCES_NAME)));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(allowed_url(LICENCES_URL));
        assert_eq!(parse_message(r#"{"type":"ui_open_licences"}"#), PageMsg::OpenLicences);
        assert_eq!(
            parse_message(r#"{"type":"ui_open_licences","path":"C:\\Windows\\x.exe"}"#),
            PageMsg::OpenLicences
        );
    }

    #[allow(clippy::field_reassign_with_default)]
    #[test]
    fn page_messages_are_actions_or_shell_requests() {
        assert_eq!(
            parse_message(r#"{"type":"ask","text":"hi"}"#),
            PageMsg::Action(UiAction::Ask { text: "hi".into() })
        );
        assert_eq!(parse_message(r#"{"type":"stop"}"#), PageMsg::Action(UiAction::Stop));
        assert_eq!(
            parse_message(r#"{"type":"set_mode","mode":"drive"}"#),
            PageMsg::Action(UiAction::SetMode { mode: "drive".into() })
        );
        assert_eq!(
            parse_message(r#"{"type":"ui_size","height":512.5}"#),
            PageMsg::Size(512.5)
        );
        assert_eq!(
            parse_message(r#"{"type":"ui_record","on":true}"#),
            PageMsg::Record(true)
        );
        assert_eq!(parse_message(r#"{"type":"ui_ready"}"#), PageMsg::Ready);
        assert_eq!(
            parse_message(r#"{"type":"ui_companion","id":"paw-cat"}"#),
            PageMsg::Companion("paw-cat".into())
        );
        assert_eq!(
            parse_message(r#"{"type":"ui_pose","name":"wave-hello"}"#),
            PageMsg::Pose("wave-hello".into())
        );
        assert!(matches!(parse_message("not json"), PageMsg::Unknown(_)));
        assert!(matches!(
            parse_message(r#"{"type":"format_disk"}"#),
            PageMsg::Unknown(_)
        ));
        // A whole settings object round-trips (the Settings page posts it).
        let mut s = Settings::default();
        s.talk_shortcut = Shortcut::CTRL_SHIFT_SPACE;
        let json = serde_json::to_string(&UiAction::SaveSettings { settings: s.clone() }).unwrap();
        assert_eq!(
            parse_message(&json),
            PageMsg::Action(UiAction::SaveSettings { settings: s })
        );
    }

    #[allow(clippy::field_reassign_with_default)]
    #[test]
    fn the_view_message_carries_type_and_extras() {
        let mut view = AppView::default();
        view.answer = Some("42".into());
        let ui = UiExtras {
            talk: "Ctrl+Space".into(),
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::from_str(&view_message(&view, &ui)).unwrap();
        assert_eq!(v["type"], "view");
        assert_eq!(v["answer"], "42");
        assert_eq!(v["ui"]["talk"], "Ctrl+Space");
        assert_eq!(v["settings"]["talk_shortcut"]["vk"], 32);
    }

    /// S4i: DevTools and the page trace are for debug builds only.
    #[test]
    fn developer_switches_count_in_debug_builds_only() {
        assert_eq!(dev_value(Some("1".into()), true).as_deref(), Some("1"));
        assert_eq!(dev_value(Some("1".into()), false), None);
        assert_eq!(dev_value(None, true), None);
    }

    /// S15: megabytes of model text never reach the page.
    #[allow(clippy::field_reassign_with_default)]
    #[test]
    fn the_view_message_clamps_the_answer() {
        let mut view = AppView::default();
        view.answer = Some("x".repeat(1_000_000));
        let v: serde_json::Value = serde_json::from_str(&view_message(&view, &UiExtras::default())).unwrap();
        let a = v["answer"].as_str().unwrap();
        assert!(a.chars().count() <= crate::contracts::MAX_ANSWER_CHARS, "{}", a.len());
        assert!(a.ends_with("characters not shown]"), "{}", &a[a.len() - 40..]);
    }

    /// N4: the card's whole text reaches the page, and the page writes it
    /// as text into a box that scrolls and keeps its lines.
    #[allow(clippy::field_reassign_with_default)]
    #[test]
    fn the_confirm_card_shows_the_whole_text_as_text() {
        let mut view = AppView::default();
        view.confirm = Some(crate::contracts::ConfirmView {
            id: "d1".into(),
            summary: "type: 851 characters".into(),
            seconds_left: 8.0,
            voice: false,
            detail: Some("<b>line one</b>\nline two".into()),
        });
        let v: serde_json::Value = serde_json::from_str(&view_message(&view, &UiExtras::default())).unwrap();
        assert_eq!(v["confirm"]["detail"], "<b>line one</b>\nline two");
        view.confirm.as_mut().unwrap().detail = None;
        let v: serde_json::Value = serde_json::from_str(&view_message(&view, &UiExtras::default())).unwrap();
        assert!(v["confirm"].get("detail").is_none());
        assert!(
            JS.contains("setText(cDetail, c.detail"),
            "the detail is set as text, never as markup"
        );
        assert!(!JS.contains("cDetail.innerHTML"));
        let css = lf(include_str!("../../ui/style.css"));
        let rule = css
            .split(".p-confirm .c-detail")
            .nth(1)
            .expect("a style for the box")
            .split('}')
            .next()
            .unwrap();
        for want in ["overflow-y: auto", "white-space: pre-wrap", "max-height"] {
            assert!(rule.contains(want), "{want} in {rule}");
        }
    }

    /// M2: a link dropped on the window or a `data:` page a script opens
    /// never loads, and its messages never count.
    #[test]
    fn only_the_first_page_loads_and_talks() {
        let mut ours = None;
        assert!(!first_navigation(&mut ours, "https://evil.example/"), "not even first");
        assert!(first_navigation(&mut ours, "data:text/html;charset=utf-8;base64,PCFk"));
        for later in [
            "data:text/html,<script>chrome.webview.postMessage(1)</script>",
            "about:blank",
            "https://openrouter.ai/",
            "file:///C:/x.html",
        ] {
            assert!(!first_navigation(&mut ours, later), "{later}");
        }
        let ours = ours.unwrap();
        assert!(same_source(&ours, "about:blank"));
        assert!(same_source(&ours, &ours));
        assert!(!same_source(&ours, ""));
        assert!(!same_source(&ours, "data:text/html,evil"));
        assert!(!same_source(&ours, "https://evil.example/"));
        let mut blank = None;
        assert!(first_navigation(&mut blank, "about:blank"));
        assert!(!same_source(blank.as_deref().unwrap(), "data:text/html,x"));
    }

    #[test]
    fn only_known_links_open() {
        assert!(allowed_url("https://openrouter.ai/keys"));
        assert!(allowed_url("https://platform.openai.com/api-keys"));
        assert!(allowed_url("ms-settings:privacy-microphone"));
        assert!(allowed_url("https://console.groq.com/keys"));
        assert!(allowed_url("https://learn.chatgpt.com/docs/codex/cli"));
        assert!(
            !allowed_url("https://chatgpt.com/codex/install.ps1"),
            "the page links to the guide, never to a script"
        );
        assert!(!allowed_url("http://openrouter.ai/keys"));
        assert!(!allowed_url("https://openrouter.ai.evil.com/"));
        assert!(!allowed_url("https://user@openrouter.ai/"));
        assert!(!allowed_url("https://openrouter.ai:444/"));
        assert!(!allowed_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!allowed_url("ms-settings:"));
        assert!(!allowed_url("https://github.com/a b"));
        // S4d: GitHub links go to the owner's repository, never to someone
        // else's releases, and never to the repository's name before the
        // rename or to upstream's. The old name is spelled in pieces.
        let old = concat!("free", "fall");
        assert!(allowed_url("https://github.com/arcticloud/heffy/releases"));
        assert!(allowed_url("https://github.com/arcticloud/heffy"));
        assert!(allowed_url(LICENCES_URL));
        assert!(!allowed_url(&format!("https://github.com/arcticloud/{old}")));
        assert!(!allowed_url(&format!("https://github.com/arcticloud/{old}/releases")));
        assert!(!allowed_url(&format!("https://github.com/walidboulanouar/{old}")));
        assert!(!allowed_url(&format!(
            "https://github.com/walidboulanouar/{old}/releases"
        )));
        assert!(!allowed_url("https://github.com/evil/heffy-installer/releases"));
        assert!(!allowed_url("https://github.com/arcticloud/heffy-evil"));
        assert!(!allowed_url("https://github.com/"));
        for url in [
            "https://github.com/arcticloud/heffy/../../anyone/repo/releases",
            "https://github.com/arcticloud/heffy/./../x",
            "https://github.com/arcticloud/heffy/%2e%2e/%2E%2E/x/releases",
            "https://github.com/arcticloud/heffy/..%2fx",
            "https://github.com/arcticloud/heffy/\\..\\x",
            "https://heffy.ai/download",
        ] {
            assert!(!allowed_url(url), "{url}");
        }
        // Speech-to-text services: their prices and key pages only.
        assert!(allowed_url("https://www.assemblyai.com/pricing"));
        assert!(allowed_url("https://console.groq.com/keys"));
        assert!(!allowed_url("https://groq.com.evil.net/pricing"));
        assert!(!allowed_url("https://assemblyai.com.evil.net/"));
        // The pages link only where this list lets them.
        let js = lf(include_str!("../../ui/app.js"));
        for url in js.split('\'').filter(|s| s.starts_with("https://")) {
            assert!(allowed_url(url), "{url}");
        }
        assert!(
            !js.contains("Check for updates once a day"),
            "no promise of an update check that does not exist"
        );
    }

    /// The JS between `from` and the next `to` after it.
    fn js_part<'a>(from: &str, to: &str) -> &'a str {
        let a = JS.find(from).unwrap_or_else(|| panic!("{from}"));
        let b = a + JS[a..].find(to).unwrap_or_else(|| panic!("{to} after {from}"));
        &JS[a..b]
    }

    /// First run, part 2 (A) and the controller's lines: setup asks once
    /// whether to act or only show and sends the answer as
    /// `choose_start_mode`, showing it picked only once the controller says
    /// it was chosen; "Do it for me" asks for no app, because with none the
    /// launch step opens apps and "Work in <app>" picks one; "All set" says
    /// what the mode will do; the panel shows the controller's Dry-run and
    /// "Opened" lines, and their one button goes only from a real mouse
    /// click, like Yes on a question.
    #[test]
    fn the_person_picks_the_mode_and_a_dry_run_says_so() {
        assert!(JS.contains("share: 'share', perm: 'share'"));
        assert!(JS.contains("act: 'voice', wake: 'voice'"));
        assert!(JS.contains("companion: 'ready', practice: 'ready', ready: 'ready'"));
        assert!(!JS.contains("actapp"));
        // The disclosure and its permissions are one step now, and its own
        // button is still the only way past the consent lock.
        let share = js_part("      share: (() => {", "      voice: (() => {");
        assert!(share.contains("go('voice', 'I understand')") && !share.contains("go('perm'"));
        assert!(share.contains("send({ type: 'accept_disclosure' })"));
        assert!(share.contains("off: S().capture_mode === 'private' && !S().private_app"));
        assert!(share.contains(
            "'Hears you while you hold the talk keys, and listens on this PC for its name while the wake word is on.'"
        ));
        // The mode question is the top of the voice step; its answer goes to
        // the controller, which saves it, and the page shows a pick only when
        // the controller says one was made.
        let voice = js_part("      voice: (() => {", "      ready: (() => {");
        let mode = js_part("        const choose = (mode) =>", "        const testable = () =>");
        assert!(voice.contains("say: () => 'Should I do things for you, or only show what I would do?'"));
        assert!(
            voice.contains("tile('hand', 'Do it for me'")
                && voice.contains("h('span', { class: 'note' }, 'Recommended')")
        );
        assert!(voice.contains("tile('eye', 'Only show me', 'I open apps, folders and links when you ask. For other tasks, I show what I would do.'"));
        assert!(voice.contains("I do the task on your whole screen") && voice.contains("I ask first only before something dangerous: deleting, sending, paying, passwords, system settings, installing or running a command."));
        assert!(mode.contains("const choose = (mode) => { send({ type: 'choose_start_mode', mode }); };"));
        assert!(mode.contains("choose('drive')") && mode.contains("choose('dry-run')"));
        assert!(voice.contains("const chosen = s.mode;"));
        assert!(voice.contains("doIt.setAttribute('aria-checked', String(chosen === 'drive'));"));
        assert!(!mode.contains("save(") && !mode.contains("set_mode"));
        assert!(voice.contains("'Try your voice'"));
        assert!(voice.contains("'Advanced'"));
        let contracts = lf(include_str!("../contracts.rs"));
        let flat = contracts.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains("ChooseStartMode { mode: String, }") && contracts.contains("pub start_mode_chosen: bool,")
        );
        let state = lf(include_str!("../controller/state.rs"));
        assert!(state.contains("if !matches!(mode, \"drive\" | \"background\" | \"dry-run\") {"));
        // The ready step holds the companion, the practice run, the switches
        // and the summary, and it no longer sets a mode on the side.
        let ready = js_part("      ready: (() => {", "\n    // ---- moving through the talk");
        assert!(ready.contains("practice.hero") && ready.contains("practice.run()"));
        assert!(ready.contains("'Show me'"));
        assert!(!ready.contains("set_mode") && !ready.contains("How should I help?"));
        assert!(
            ready.contains("sw('Open Heffy when I sign in'")
                && ready.contains("sw('Also speak replies'")
                && ready.contains("sw('Remember my recent tasks'")
        );
        assert_eq!(ready.matches("t: 'Finish'").count(), 1, "one Finish on the ready step");
        // The rule the page mirrors is the shell's.
        assert!(
            state.contains("Some(Mode::Background) if private_app(s).is_none() => (")
                && !state.contains("Some(Mode::Drive) if !s.drive_consent => (")
        );
        assert!(
            JS.contains("if (m === 'background' && !sharedApp(s)) return { mode: 'launch'")
                && !JS.contains("if (m === 'drive' && !s.drive_consent) return { mode: 'dry-run'")
        );
        assert!(JS.contains(
            "note: 'Opens apps and acts in the one you let it work in, while you keep working. Your pointer stays put.'"
        ));
        assert!(
            JS.contains("note: 'Shows what it would do. It still opens apps, folders and links you ask for directly.'")
        );
        // "All set" per mode.
        let ready = js_part("  function readyLine(s, talk) {", "\n  }\n");
        assert!(ready.contains("if (r.mode === 'launch') return ask + LX.tr('I open it, and Work in Notepad in the panel lets me act inside it.');"));
        assert!(ready.contains("if (r.mode === 'dry-run') return ask + LX.tr('I can open it for you. For other tasks, I’ll show what I would do.');"));
        assert!(ready.contains("if (r.mode === 'background') return s.wake_on ? LX.f('In {0}, say"));
        assert!(JS.contains("lede: () => readyLine(S().mode === 'drive' ? { ...S(), drive_consent: true } : S(), (V.ui && V.ui.talk) || fmtShortcut(S().talk_shortcut)),"));
        // The panel's last outcome: the controller's line, and its one button
        // only from a real click once the line has been seen, with the names
        // the controller and the shell read.
        let out = js_part("    let outGen = 0, outAt = Infinity;", "    function drawLast(v) {");
        assert!(out.contains("const oBtn = answerButtons(() => outGen, (e) => e.timeStamp >= outAt);"));
        assert!(
            out.contains("{ type: 'run_for_real', task_id: V.dry_run.task_id }")
                && out.contains("{ type: 'work_in', task_id: V.opened.task_id }")
        );
        assert_eq!(
            JS.matches("type: 'run_for_real'").count(),
            1,
            "sent from that button only"
        );
        assert_eq!(JS.matches("type: 'work_in'").count(), 1, "sent from that button only");
        assert!(!JS.contains("rerun_for_real"));
        assert!(
            contracts.contains("RunForReal {\n        task_id: String,")
                && contracts.contains("WorkIn {\n        task_id: String,")
        );
        assert!(
            out.contains("window.addEventListener('ff-shown', settleOut);")
                && out.contains("outAt = performance.now() + 600;")
        );
        assert!(out.contains("setText(outText, o ? (o.button && o.line.includes(PRESS) ? o.line.slice(0, o.line.indexOf(PRESS)) : o.line) : d.line);") && out.contains("setText(workBtn, (o && o.button) || '');"));
        // No button where it could not do it for real: no app (the
        // controller's needs_app), or the Demo model for anything but an open.
        assert!(
            out.contains("const why = !d || d.opens ? null")
                && out.contains(": d.needs_app ? ['To do it for real, I need one app to work in.'")
        );
        assert!(
            out.contains("show(realBtn, !!d && !why && !v.background_hint && !s.background_hint_dismissed);")
                && out.contains("show(workBtn, !!(o && o.button));")
        );
        assert!(JS.contains("const actInner = h('div', null, now, answer, last, lastHow, outcome);"));
        // A long app name wraps between words, never inside one.
        let css = lf(include_str!("../../ui/style.css"));
        assert!(css.contains(".p-out-act { display: flex; align-items: flex-end; justify-content: flex-end;"));
        assert!(css.contains("white-space: normal; overflow-wrap: anywhere; word-break: normal; text-wrap: balance;"));
        // The cant-think card says "Heffy can't think right now" once, then the cause.
        assert!(
            JS.contains("const CT = 'Heffy can\u{2019}t think right now: ';")
                && state.contains("line: format!(\"Heffy can\\u{2019}t think right now: {line}\")")
        );
        // The cant-think card's "brain" fix opens Settings on the brain.
        assert!(
            JS.contains("send({ type: 'open_settings_at', tab: 'models:brain' })")
                && JS.contains("h('div', { class: 'group', 'data-anchor': 'brain' }")
        );
    }

    /// Test the name (Settings > Voice): only a real mouse click starts it,
    /// with the message and field the controller and the shell read; Cancel
    /// is any click; the result and its hint are the brain's words; no block
    /// when this brain cannot test; the level bar runs from -60 to 0 dB.
    #[test]
    fn test_the_name_starts_only_from_a_real_click_and_shows_the_brains_words() {
        let wt = js_part("    const testable = () =>", "    const wakeGroup = group('Wake word',");
        assert!(wt.contains("answerButtons(() => wtGen, () => testable())('Test the name', 'small', () => (testable() ? { type: 'wake_test_start' } : null));"));
        assert_eq!(
            JS.matches("type: 'wake_test_start'").count(),
            2,
            "Settings and onboarding, from their own buttons only"
        );
        // The onboarding's Try your voice is the same brain test, also only
        // from a real mouse click, with the same Cancel and microphone meter.
        let ob = js_part(
            "function OnboardingPage()",
            "\n  }\n\n  // The voice step's wake word state",
        );
        assert!(ob.contains("answerButtons(() => wtGen, () => testable())('Try your voice', 'small primary', () => (testable() ? { type: 'wake_test_start' } : null));"));
        assert!(ob.contains("button('Cancel', 'small', () => send({ type: 'wake_test_stop' }))"));
        assert!(ob.contains("const db = t.on && t.level_db != null ? Math.max(-60, Math.min(0, t.level_db)) : -60;"));
        assert!(ob.contains("wtMeter.classList.toggle('open', !!t.gate_open);"));
        assert!(
            ob.contains("setText(wtMsg, t.error || r.message || '');")
                && ob.contains("setText(wtHint, (!t.error && r.hint_text) || '');")
        );
        assert!(wt.contains("button('Cancel', 'small', () => send({ type: 'wake_test_stop' }))"));
        let contracts = lf(include_str!("../contracts.rs"));
        assert!(
            contracts.contains("WakeTestStart {\n        #[serde(default = \"synthetic\")]\n        injected: bool,")
                && contracts.contains("    WakeTestStop,")
        );
        for f in [
            "pub available: bool,",
            "pub starting: bool,",
            "pub on: bool,",
            "pub word: Option<String>,",
            "pub seconds_left: Option<u32>,",
            "pub level_db: Option<f64>,",
            "pub gate_open: bool,",
            "pub hint_text: Option<String>,",
            "pub error: Option<String>,",
        ] {
            assert!(contracts.contains(f), "{f}");
        }
        let win = lf(include_str!("win.rs"));
        assert!(win.contains("if let UiAction::WakeTestStart { injected } = &mut a {"));
        assert!(wt.contains("'Not sure I hear you? Say the name and I will tell you what I hear.'"));
        assert!(wt.contains("show(testRow, !!(t.available || t.on || t.starting || t.error));"));
        assert!(
            wt.contains("setText(wtMsg, t.error || r.message || '');")
                && wt.contains("setText(wtHint, (!t.error && r.hint_text) || '');")
        );
        assert!(
            wt.contains("((wtShown + 60) / 60 * 100)")
                && wt.contains("wtMeter.classList.toggle('open', !!t.gate_open);")
        );
        assert!(JS.contains("row('Sensitivity', 'Normal is right for most rooms.',"));
    }

    /// B1 (owner bug 1): Live talk is its own extra, apart from the brain.
    /// In Settings it is one line ("Live talk needs a Gemini key.") with one
    /// button ("Add Gemini key") that opens the exact key field; the main
    /// panel hides Live unless its key is saved, and nothing there ever
    /// suggests another provider is needed for the brain to act.
    #[test]
    fn live_is_explained_apart_from_the_brain() {
        let models = js_part("  function Models() {", "\n  // A card whose first row opens the rest.");
        assert!(models.contains("h('h3', null, 'Live mode')"));
        assert!(models.contains("row(liveSays, liveDesc, liveKey, { icon: 'mic', cls: 'live-state' })"));
        assert!(models.contains("button('', 'small', () => window.dispatchEvent(new CustomEvent('ff-nav', { detail: 'models:' + (LIVE_KEY[providerOf(S().live_provider || '').vendor] || ['', ''])[0] })))"));
        assert!(models.contains("show(liveKey, !ls.ready && !!ls.button)"));
        assert!(
            models.contains("h('span', { class: 'mono live-id sel' })"),
            "the id only as small text"
        );
        assert!(
            JS.contains("const template = /^[AEIOU]/.test(vendor) ? 'Live talk needs an {0} key.' : 'Live talk needs a {0} key.';")
                && JS.contains("text: LX.f(template, vendor), button: LX.f('Add {0} key', vendor)")
        );
        assert!(JS.contains("text: 'Live talk is ready.'"));
        assert!(JS.contains("const LIVE_KEY = { 'gemini-live': ['GEMINI_API_KEY', 'Gemini'], 'gemini-duplex': ['GEMINI_API_KEY', 'Gemini'], 'openai-realtime': ['OPENAI_API_KEY', 'OpenAI'] };"));
        // The brain in words.
        assert!(
            models.contains("h('span', null, brainSays, ' It plans every step")
                && JS.contains("return LX.f('I think with {0} ({1}).', name, who);")
        );
        // Advanced: the Live model is gone from it, each field says what it is
        // for, and where the brain runs is folded for developers.
        let more = js_part(
            "    const dev = expander('For developers'",
            "    return h('div', null, main, live,",
        );
        assert!(
            more.contains("row('Brain URL', 'The address the app talks to its brain at. Local by default.'")
                && more.contains("'auto_start_brain'")
        );
        assert!(
            more.contains("expander('Safety check and the brain'")
                && more.contains("row('Safety decider', 'Decides whether a step is risky and must ask you first.'")
        );
        assert!(!more.contains("Live"));
        // The panel's switch: hidden unless Live has its key, never "not set up".
        let chip = js_part(
            "    const live = h('button', { class: 'p-livechip'",
            "/* 026-B1-messages end */",
        );
        assert!(chip.contains("if (!V.live_on && !ls.ready) return;"));
        assert!(chip.contains("send({ type: 'live', on: !V.live_on });"));
        assert!(JS.contains("show(live, ready && !asking && !busy && canLive);"));
        assert!(!JS.contains("Live is not set up"));
        assert!(!JS.contains("p-live-need"));
        assert!(JS.contains("detail: 'models:' + (LIVE_KEY[providerOf(S().live_provider || '').vendor]"));
        assert_eq!(
            parse_message(r#"{"type":"open_settings_at","tab":"models:GEMINI_API_KEY"}"#),
            PageMsg::Action(UiAction::OpenSettingsAt {
                tab: "models:GEMINI_API_KEY".into()
            })
        );
        // Models & keys opens the key a button sent the person for, and the
        // old `keys:` links still land there.
        assert!(
            JS.contains("const el = h('div', { class: 'r key-r', 'data-anchor': env }")
                && JS.contains("wantKey === env ||")
        );
    }

    /// 027-live-picker: the Live picker offers the faster Gemini Live model
    /// first, the full-duplex one, the older model and OpenAI Realtime, and
    /// every Gemini family asks for the Gemini key.
    #[test]
    fn the_live_picker_offers_the_faster_and_the_duplex_gemini_models() {
        let live = js_part("  const LIVE = [", "\n  ];");
        let ids: Vec<&str> = live
            .split('\'')
            .filter(|p| p.contains(':') && !p.contains(' ') && !p.contains('['))
            .collect();
        assert_eq!(
            ids,
            [
                "gemini-live:gemini-live-1",
                "gemini-duplex:gemini-live-duplex-1",
                "gemini-live:gemini-4-live",
                "openai-realtime:gpt-realtime",
            ],
            "the first entry is the faster default"
        );
        assert!(JS.contains("'gemini-duplex': ['GEMINI_API_KEY', 'Gemini']"));
        assert!(JS.contains("const LIVE_NOTE = {"));
        assert!(JS.contains("setText(liveNote, LIVE_NOTE[S().live_provider] || '');"));
    }

    /// Merge 6 seam: every message a page sends has a handler with that
    /// name (a `UiAction` variant, or a `ui_*` the shell reads in `parse`),
    /// every action is sent by a page or by the shell itself, and the
    /// panel reads the fields the controller fills for the first run: the
    /// wake header's reason, how a task was done, and each cant-think fix.
    #[test]
    fn every_page_message_has_its_handler_and_every_new_field_is_shown() {
        let contracts = lf(include_str!("../contracts.rs"));
        let snake = |v: &str| {
            let mut o = String::new();
            for (i, c) in v.chars().enumerate() {
                if c.is_ascii_uppercase() && i > 0 {
                    o.push('_');
                }
                o.push(c.to_ascii_lowercase());
            }
            o
        };
        let actions_src = &contracts[contracts.find("pub enum UiAction {").unwrap()..];
        let actions_src = &actions_src[..actions_src.find("\n}\n").unwrap()];
        let actions: Vec<String> = actions_src
            .lines()
            .filter_map(|l| l.strip_prefix("    "))
            .filter(|l| l.starts_with(|c: char| c.is_ascii_uppercase()))
            .map(|l| snake(l.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap()))
            .collect();
        assert!(actions.len() > 40, "{actions:?}");
        // What the pages send: `type: 'x'` outside the h() attributes that
        // set an input's type.
        let inputs = ["button", "password", "range", "search", "text", "checkbox"];
        let sent: std::collections::BTreeSet<&str> = JS
            .split("{ type: '")
            .skip(1)
            .filter_map(|r| r.split('\'').next())
            .filter(|t| !inputs.contains(t))
            .collect();
        let shell = include_str!("page.rs");
        for t in &sent {
            if t.starts_with("ui_") {
                assert!(
                    shell.contains(&format!("\"{t}\" => PageMsg::")),
                    "{t}: the shell does not read it"
                );
            } else {
                assert!(actions.iter().any(|a| a == t), "{t}: no UiAction has that name");
            }
        }
        // And back: an action no page sends is one the shell or the tray
        // sends itself.
        for a in &actions {
            assert!(
                sent.contains(a.as_str())
                    || ["confirm_shown", "open_panel", "quit", "update_notice_shown"].contains(&a.as_str()),
                "{a}: nothing sends it"
            );
        }
        // The wake header's reason, how a task was done.
        let state = lf(include_str!("../controller/state.rs"));
        assert!(
            contracts.contains("    pub off: Option<String>,")
                && state.contains("self.view.wake.off = self.wake_off_reason();")
        );
        assert!(JS.contains("} else if (wk.off && (!ready || word === 'Ready')) {"));
        assert!(contracts.contains("    pub how: Option<String>,") && JS.contains("setText(lastHow, r.how || '');"));
        // Each fix the controller names has its button on the card.
        let ct = &state[state.find("    fn cant_think(&self) -> Option<CantThink> {").unwrap()..];
        let ct = &ct[..ct.find("\n    }\n").unwrap()];
        let mut fixes = 0;
        for fix in ["connect", "retry", "brain"] {
            if ct.contains(&format!("\"{fix}\"),"))
                || ct.contains(&format!("\"{fix}\")"))
                || ct.contains(&format!("\"{fix}\",\n"))
            {
                fixes += 1;
                assert!(JS.contains(&format!("ct.fix === '{fix}'")), "{fix}");
            }
        }
        assert_eq!(fixes, 3, "the controller's fixes are connect, retry and brain");
    }

    /// Merge 7 seam: the Settings tabs of the alt wave do not collide, and
    /// every field the controller fills for them is read by a page. Settings
    /// has five tabs (UX-6): Updates live in System, "Keep it on this PC"
    /// (alt-offline) in Models & keys, the saved-routine and help answers
    /// (alt-instant) in the panel's answer and history lines; each is drawn
    /// once and no group is duplicated or hidden.
    #[test]
    fn the_alt_wave_settings_do_not_collide_and_every_new_field_is_shown() {
        let tabs = js_part(
            "    const TABS = [\n      { id: 'general'",
            "    ];\n    let tab = 'general';",
        );
        let ids: Vec<&str> = tabs
            .split("{ id: '")
            .skip(1)
            .filter_map(|r| r.split('\'').next())
            .collect();
        let unique: std::collections::BTreeSet<&&str> = ids.iter().collect();
        assert_eq!(ids.len(), unique.len(), "a Settings tab id twice: {ids:?}");
        assert_eq!(
            ids,
            ["general", "models", "voice", "companion", "privacy", "system"],
            "six Settings tabs"
        );
        let tempty = tabs;
        for label in ["General", "Models & keys", "Voice", "Companion", "Privacy", "System"] {
            assert!(tempty.contains(&format!("t: '{label}'")), "{label} tab label");
        }
        // One group each, in the tab it belongs to.
        assert_eq!(JS.matches("group('Updates',").count(), 1);
        assert_eq!(JS.matches("const updates = UpdatesGroup();").count(), 1);
        assert_eq!(JS.matches("function PcGroup(").count(), 1);
        assert_eq!(JS.matches("group('Setup',").count(), 1);
        assert_eq!(JS.matches("Run setup again").count(), 1);
        assert_eq!(JS.matches("group('Behaviour',").count(), 1);
        assert_eq!(JS.matches("group('What leaves your PC',").count(), 1);
        assert_eq!(JS.matches("group('Safety',").count(), 1);
        assert_eq!(JS.matches("group('Startup and memory',").count(), 1);
        assert_eq!(JS.matches("function ModelsAndKeys()").count(), 1);
        assert_eq!(JS.matches("function SystemPane()").count(), 1);
        let general = js_part("  function General() {", "\n  }\n");
        assert!(!general.contains("Run setup again"), "Setup moved to System");
        let system = js_part("  function SystemPane() {", "\n  }\n");
        assert!(system.contains("UpdatesGroup()"), "Updates is in System");
        assert!(system.contains("Appearance()") && system.contains("Shortcuts()") && system.contains("About()"));
        assert!(system.contains("Run setup again") && system.contains("open_onboarding"));
        let mk = js_part("  function ModelsAndKeys() {", "\n  }\n");
        assert!(mk.contains("Models()") && mk.contains("Keys()"));
        assert!(mk.contains("keys.dataset.anchor = 'keys'"), "the keys anchor stays");
        assert!(
            JS.contains(
                "const ALIAS = { keys: 'models', about: 'system', appearance: 'system', shortcuts: 'system' };"
            )
        );
        assert!(
            JS.contains("if ((tab === 'models' || tab === 'keys') && env)"),
            "old keys links still open the key"
        );
        // The update card asks for a decision: its text follows the person's text size.
        for rule in [".p-upd .u-title {", ".p-upd .u-text {", ".p-upd-line {"] {
            let at = CSS.find(rule).unwrap_or_else(|| panic!("{rule} is in the style"));
            let line = CSS[at..].lines().next().unwrap();
            assert!(line.contains("var(--p-body)"), "{rule} ignores the text size");
        }
        // A model this PC cannot run has no button: replaceChildren(null) would print the word "null".
        let pc = js_part(
            "  function PcGroup() {",
            "\n  // A card whose first row opens the rest.",
        );
        assert!(
            pc.contains("ctl.replaceChildren(...(control ? [control] : []))"),
            "no control, no child"
        );
        let about = js_part("  function About() {", "\n  }\n");
        assert!(
            !about.contains("UpdatesGroup()"),
            "Updates moved to System, not duplicated in About"
        );
        let models = js_part("  function Models() {", "\n  // A card whose first row opens the rest.");
        assert!(models.contains("PcGroup("), "Keep it on this PC is in Models");
        assert!(!models.contains("UpdatesGroup(") && !about.contains("PcGroup("));
        assert!(about.contains("Open on GitHub") && about.contains("Show licences") && about.contains("Version "));
        // Every field of the two new views, the saved-routine marks and the
        // update opt-in is read by the page.
        let contracts = lf(include_str!("../contracts.rs"));
        let fields = |s: &str| {
            let body = &contracts[contracts.find(&format!("pub struct {s} {{")).unwrap()..];
            let body = &body[..body.find("\n}\n").unwrap()];
            body.lines()
                .filter_map(|l| l.trim().strip_prefix("pub "))
                .filter(|l| !l.starts_with("struct"))
                .filter_map(|l| l.split(':').next())
                .map(String::from)
                .collect::<Vec<String>>()
        };
        for (view, fs) in [
            ("OnThisPcView", fields("OnThisPcView")),
            ("UpdateView", fields("UpdateView")),
        ] {
            assert!(fs.len() >= 12, "{view}: {fs:?}");
            for f in fs {
                assert!(
                    JS.contains(&format!(".{f}")) || JS.contains(&format!("{{ {f}")) || JS.contains(&format!(", {f}")),
                    "{view}.{f}: the controller fills it and no page reads it"
                );
            }
        }
        for f in ["answer_local", "update_auto", "on_this_pc", "update", "local"] {
            assert!(JS.contains(&format!(".{f}")), "{f}: no page reads it");
        }
        // Every update message the pages send is a real click's, and the
        // notice's answers carry the proof the shell reads.
        assert!(JS.contains("type: 'restart_to_update'") && JS.contains("type: 'check_updates'"));
        assert!(JS.contains("type: 'update_notice'") && JS.contains("type: 'on_this_pc_plan'"));
        assert!(JS.contains("type: 'keep_on_this_pc'") && JS.contains("type: 'remove_on_this_pc'"));
    }

    /// Settings > System offers the app language: one group above
    /// Appearance, a select of `auto` | `en` | `ru` that saves at once, the
    /// languages' own names never translated.
    #[test]
    fn the_system_tab_offers_the_app_language() {
        assert_eq!(JS.matches("function LanguageGroup(").count(), 1);
        assert!(JS.contains("save({ ui_language: x })"), "the pick saves at once");
        assert!(
            JS.contains("LX.raw('Русский')"),
            "a language's own name is never translated"
        );
        assert!(JS.contains("LX.raw('English')"));
        let group = js_part("  function LanguageGroup() {", "\n  }\n");
        assert!(group.contains("group('App language',"), "the group title");
        assert!(
            group.contains("S().ui_language || 'auto'"),
            "the select reads the saved setting"
        );
        let system = js_part("  function SystemPane() {", "\n  }\n");
        assert!(
            system.find("LanguageGroup()").unwrap() < system.find("Appearance()").unwrap(),
            "App language sits above Appearance in System"
        );
    }

    /// Task D: the Model field is a dropdown of the provider's ready models,
    /// the recommended one picked at once, with "Other…" last that opens a
    /// text field. The same control is in Settings > Models, the ChatGPT sign-in
    /// step, the key step and a custom server.
    #[test]
    fn the_model_field_is_a_dropdown_with_other_last_and_a_recommended_choice() {
        assert!(JS.contains("function modelChoices(vendor)") && JS.contains("c.provider_models"));
        assert!(JS.contains("function ModelDropdown(o)"));
        let dd = js_part("  function ModelDropdown(o) {", "\n  const GROUPS = [");
        assert!(dd.contains("const OTHER = '__other__'"));
        assert!(dd.contains("const otherText = o.otherText || 'Other…'"));
        assert!(dd.contains("const recommendedText = o.recommendedText || 'Recommended'"));
        assert!(
            dd.contains("opts.push(h('option', { value: OTHER }, otherText));"),
            "Other is the last option"
        );
        assert!(dd.contains("show(other, otherMode)"), "Other opens the text field");
        assert!(
            dd.contains("rows.find((m) => m.recommended)"),
            "the recommended model is picked first"
        );
        let models = js_part("  function Models() {", "\n  // A card whose first row opens the rest.");
        assert!(models.contains("row('Model'") && models.contains("brainModelSel"));
        let sub = js_part("      sub: (() => {", "      provider: (() => {");
        assert!(sub.contains("ModelDropdown(") && sub.contains("vendor: 'chatgpt'"));
        assert!(
            !sub.contains("placeholder: 'Codex’s default model'"),
            "no bare text field as the Model control"
        );
        let key = js_part("      key: (() => {", "      model: (() => {");
        assert!(
            key.contains("ModelDropdown("),
            "a key provider gets the same model list"
        );
        let custom = js_part("  function CustomCard(url) {", "  // The three models to offer first:");
        assert!(custom.contains("ModelDropdown(") && !custom.contains("aria-label': 'Model'"));
        assert!(!JS.contains("placeholder: 'Codex’s default model'"));
    }

    /// B1: the notice table is the one place every panel notice and error is
    /// described: one plain sentence for the person and a specific fix
    /// button (an action id) or none. This is the snapshot: any row added,
    /// removed or reworded changes the hash and must be looked at again.
    #[test]
    fn notice_table_snapshot() {
        // (The hash is over the table JSON without the `const` prefix, as
        // `json` below; recompute it with the same FNV-1a loop after a
        // reword.)
        let raw = format!("{}\n  ]", js_part("  const NOTICE_TABLE = ", "\n  ];"));
        assert!(raw.starts_with("  const NOTICE_TABLE = ["), "the table JSON is found");
        let json = raw.trim_start_matches("  const NOTICE_TABLE = ");
        let rows: Vec<serde_json::Value> = serde_json::from_str(json).expect("NOTICE_TABLE is valid JSON");
        assert!(rows.len() >= 70, "every known notice has a row: {}", rows.len());
        let mut h: u64 = 0xcbf29ce484222325;
        for b in json.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        assert_eq!((rows.len(), h), (105, 0xbea4cb2f9b113364), "snapshot: 105 rows");
        // Where a button goes: the tabs and anchors the pages build. A
        // button aimed at a screen that does not exist would leave the
        // person on the page they were on.
        let mut tabs: Vec<&str> = Vec::new();
        let tab_list = js_part("  const TABS = [", "\n  ];");
        let mut rest: &str = tab_list;
        while let Some(p) = rest.find("id: '") {
            rest = &rest[p + 5..];
            let id = rest.split('\'').next().unwrap_or_default();
            if !id.is_empty() {
                tabs.push(id);
            }
        }
        assert!(tabs.contains(&"models"), "the tabs app.js builds: {tabs:?}");
        let mut anchors: Vec<String> = Vec::new();
        for mark in ["anchor': '", "anchor\": '", "anchor = '"] {
            let mut rest: &str = &JS;
            while let Some(p) = rest.find(mark) {
                rest = &rest[p + mark.len()..];
                let a = rest.split('\'').next().unwrap_or_default();
                if !a.is_empty() {
                    anchors.push(a.to_string());
                }
            }
        }
        let key_line = js_part("  const KEY_NAMES = {", "};");
        let mut rest: &str = key_line;
        while let Some(p) = rest.find("_API_KEY") {
            let line = &rest[..p];
            let name = line
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or_default();
            if !name.is_empty() {
                anchors.push(format!("{name}_API_KEY"));
            }
            rest = &rest[p + "_API_KEY".len()..];
        }
        assert!(
            anchors.iter().any(|a| a == "brain"),
            "anchors app.js builds: {anchors:?}"
        );
        // Every row says what the person reads in one plain sentence ending
        // in a period, and gives a specific action id or none.
        for row in &rows {
            let re = row
                .get("re")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("re: {row}"));
            let text = row
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("text: {row}"));
            assert!(!re.is_empty(), "empty matcher: {row}");
            assert!(
                text.ends_with('.') || text.ends_with("$1") || text.ends_with("$2"),
                "text must end in a period: {row}"
            );
            let action = row.get("action").unwrap_or_else(|| panic!("action: {row}"));
            if let Some(a) = action.as_str() {
                assert!(!a.is_empty() && !a.contains(' '), "action id: {row}");
                let known = a.starts_with("settings:")
                    || matches!(
                        a,
                        "open_connect"
                            | "retry_brain"
                            | "repair_home_access"
                            | "stop"
                            | "wake_setup"
                            | "open_onboarding"
                            | "open_history"
                            | "mic_privacy"
                            | "mic_sound"
                    );
                assert!(known, "a specific action id, not a generic page: {row}");
                let label = row
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or_else(|| panic!("label for an action: {row}"));
                assert!(!label.trim().is_empty(), "button words: {row}");
                if let Some(rest) = a.strip_prefix("settings:") {
                    let mut parts = rest.split(':');
                    let tab = parts.next().unwrap_or("");
                    assert!(tabs.iter().any(|t| **t == *tab), "no Settings tab {tab:?}: {row}");
                    if let Some(anchor) = parts.next() {
                        assert!(
                            anchors.iter().any(|x| x == anchor),
                            "no Settings anchor {anchor:?}: {row}"
                        );
                    }
                }
            } else {
                assert!(action.is_null(), "action is a string or null: {row}");
            }
        }
    }

    /// B1: no notice text or button carries internal wording to the person.
    #[test]
    fn no_notice_text_has_internal_words() {
        let raw = format!("{}\n  ]", js_part("  const NOTICE_TABLE = ", "\n  ];"));
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(raw.trim_start_matches("  const NOTICE_TABLE = ")).unwrap();
        let bad = [
            "error audio",
            "characters",
            "dry-run",
            "None",
            "panicked",
            "Traceback",
            "Exception",
            " at ",
            "\n",
            "stack",
        ];
        for row in &rows {
            for key in ["text", "label"] {
                let s = row.get(key).and_then(|v| v.as_str()).unwrap_or("");
                for word in bad {
                    assert!(!s.contains(word), "{key} has internal word {word:?}: {row}");
                }
            }
        }
        // The panel renders notices through the table and never adds the old
        // generic "Change" link.
        let panel = js_part(
            "    /* 026-B1-messages start */\n      const ns = [];",
            "/* 026-B1-messages end */",
        );
        assert!(panel.contains("noticeView(") && panel.contains("runNoticeAction(nv.action)"));
        assert!(!panel.contains("'Change'") && !JS.contains("ns.push([n, 'Change'])"));
        assert!(!JS.contains("p-live-need"));
    }

    /// Sol review round 3, finding 2: a refused update shows its shared
    /// sentence on a status line and its one action on the button, in the
    /// panel card and Settings, inside the marked 026-L4-preflight blocks.
    #[test]
    fn the_refused_update_shows_its_sentence_and_action_button() {
        let panel = js_part("  function UpdateCard() {", "\n  function Panel() {");
        assert!(
            panel.contains("u.refusal_code")
                && panel.contains("u.refusal_sentence")
                && panel.contains("u.refusal_action")
        );
        assert!(panel.contains("h('div', { class: 'u-text preflight-sentence', role: 'status' })"));
        assert!(panel.contains("button('', 'primary preflight-act', () => send({ type: 'dismiss_update_refusal' }))"));
        assert!(panel.contains("show(refusedCard, !asking && refused)"));
        let settings = js_part(
            "  function UpdatesGroup() {",
            "\n  // ---------------------------------------------------------------- History",
        );
        assert!(settings.contains("u.refusal_sentence") && settings.contains("u.refusal_action"));
        assert!(settings.contains("class: 'd preflight-sentence', role: 'status'"));
        assert!(settings.contains("send({ type: 'dismiss_update_refusal' })"));
        assert!(settings.contains("show(pfRow, refused && !onlyRepair)"));
        assert!(JS.contains("/* 026-L4-preflight start */") && JS.contains("/* 026-L4-preflight end */"));
        assert!(CSS.contains("/* 026-L4-preflight start */") && CSS.contains("/* 026-L4-preflight end */"));
        let contracts = lf(include_str!("../contracts.rs"));
        assert!(
            contracts.contains("pub refusal_code: String")
                && contracts.contains("pub refusal_sentence: String")
                && contracts.contains("pub refusal_action: String")
        );
        assert!(contracts.contains("    DismissUpdateRefusal,"));
    }

    /// 026-L7-update-record: Settings shows the last update result in one
    /// plain sentence and, after a failed result, one Repair installation
    /// button, inside the marked blocks.
    #[test]
    fn the_last_update_result_and_repair_installation_are_shown_in_settings() {
        let settings = js_part(
            "  function UpdatesGroup() {",
            "\n  // ---------------------------------------------------------------- History",
        );
        assert!(settings.contains("u.last_result") && settings.contains("u.last_result_ok"));
        assert!(settings.contains("u.repair"));
        assert!(settings.contains("'Repair installation'"));
        assert!(settings.contains("() => ({ type: 'repair_installation' })"));
        assert!(settings.contains("show(lastRow, hasLast)"));
        assert!(settings.contains("const onlyRepair = hasLast && !!u.repair && !busy && !u.admin"));
        assert!(settings.contains("show(repairBtn, onlyRepair)"));
        assert!(settings.contains("if (onlyRepair && act !== 'open_releases') {"));
        assert!(settings.contains("show(check, false)") && settings.contains("show(again, false)"));
        // A failed last result that offers Repair hides the preflight row,
        // so Settings shows one recovery button, not two.
        assert!(settings.contains("show(pfRow, refused && !onlyRepair)"));
        assert!(JS.contains("/* 026-L7-update-record start */") && JS.contains("/* 026-L7-update-record end */"));
        assert!(CSS.contains("/* 026-L7-update-record start */") && CSS.contains("/* 026-L7-update-record end */"));
        let contracts = lf(include_str!("../contracts.rs"));
        assert!(
            contracts.contains("pub last_result: String")
                && contracts.contains("pub last_result_ok: bool")
                && contracts.contains("pub repair: bool")
        );
        assert!(contracts.contains("    RepairInstallation {"));
    }

    /// 026-update-glow: a new version lights up in three places. The panel's
    /// header pill says `Update {version}` (a ready update restarts with a
    /// real click, anything else opens Settings > System), Settings > System
    /// gets a dot, and both show only for the same cases as the tray.
    #[test]
    fn a_new_version_lights_up_the_panel_pill_and_the_settings_dot() {
        assert!(JS.contains("/* 026-update-glow start */") && JS.contains("/* 026-update-glow end */"));
        assert!(CSS.contains("/* 026-update-glow start */") && CSS.contains("/* 026-update-glow end */"));
        // The one rule: downloading, verifying or ready with a version, or an
        // idle view with a newer version found; never admin, never an error.
        let rule = js_part("  const updateGlow = (u) => {", "  /* 026-update-glow end */");
        assert!(rule.contains("if (!u || u.admin) return null;"));
        assert!(rule.contains("u.phase === 'downloading' || u.phase === 'verifying' || u.phase === 'ready'"));
        assert!(rule.contains("u.phase === 'idle' && u.available"));
        assert!(!rule.contains("u.error"));
        // The pill's words and its two clicks.
        assert!(JS.contains("const text = g ? LX.f('Update {0}', g.version) : '';"));
        assert!(JS.contains("{ base: 'upd-pill', attrs: { title: 'Restart Heffy to install the update' } }"));
        assert!(JS.contains("(pillA.label, '', () => ({ type: 'restart_to_update' }),"));
        assert!(JS.contains("send({ type: 'open_settings_at', tab: 'system:updates' })"));
        assert!(JS.contains("const restart = !!g && g.ready && !!v.update.can_install;"));
        assert!(JS.contains("show(pillRestart, restart);") && JS.contains("show(pillOpen, !!g && !restart);"));
        // The Settings dot sits on the System tab, which holds Updates.
        assert!(JS.contains("navs.system.append(navDot);"));
        assert!(JS.contains("on((v) => show(navDot, !!updateGlow(v.update)));"));
        // A pulsing dot that stops for people who ask for less motion.
        assert!(CSS.contains("animation: updglow") && CSS.contains("@keyframes updglow"));
        assert!(CSS.contains("@media (prefers-reduced-motion: reduce) { .upd-dot { animation: none; } }"));
        // The view carries the version a check found, and old views still parse.
        let contracts = lf(include_str!("../contracts.rs"));
        assert!(contracts.contains("pub available: String"));
    }

    /// Fix round 1: Repair installation can start the installer, so the
    /// Windows shell checks a native physical click in Settings while the
    /// button is offered, like Restart and Check now; a failed result with
    /// the kept update Ready offers Repair as the one recovery button.
    #[test]
    fn repair_installation_needs_a_native_click_in_settings_and_is_the_one_recovery_button() {
        let win = include_str!("win.rs");
        let arm = &win[win
            .find("if let UiAction::RepairInstallation { injected } = &mut a {")
            .unwrap()..];
        let arm = &arm[..arm.find("if let UiAction::Quit").unwrap()];
        assert!(arm.contains("kind != PageKind::Settings"), "{arm}");
        assert!(arm.contains("self.view.update.repair"), "{arm}");
        assert!(arm.contains("panel_click(self.hosts[i].hwnd, json)"), "{arm}");
        // The Repair button sends the proof of a real click.
        assert!(JS.contains("answerButtons(() => 0, () => true)('Repair installation'"));
        assert!(JS.contains("if (onlyRepair && act !== 'open_releases') show(restart, false);"));
        // Controller: failed Ready records offer Repair and accept it.
        let updates = lf(include_str!("../controller/updates.rs"));
        assert!(updates.contains("matches!(u.phase, Phase::Idle | Phase::Ready)"));
        assert!(updates.contains("if !matches!(self.upd.phase, Phase::Idle | Phase::Ready)"));
        // A bare message (no click proof) is taken as made by a program.
        let bare: crate::contracts::UiAction = serde_json::from_str(r#"{"type":"repair_installation"}"#).unwrap();
        assert_eq!(bare, crate::contracts::UiAction::RepairInstallation { injected: true });
    }

    /// 027-i18n-core: the page language and the inlined Russian table ride in
    /// every page; English gets an empty table, an unknown language is English.
    #[test]
    fn the_page_language_and_the_table_ride_in_the_page() {
        for k in PageKind::ALL {
            let en = html(k, "n", false);
            assert!(en.contains("<html lang=\"en\""), "{k:?}");
            assert!(en.contains("id=\"i18n-data\">{}</script>"), "{k:?}");
            assert!(!en.contains("{{"), "no placeholder left in {k:?}");
            assert_eq!(en.matches("function makeI18n(").count(), 1, "{k:?}");

            let ru = html_for(k, "n", false, "ru");
            assert!(ru.contains("<html lang=\"ru\""), "{k:?}");
            let open = "<script type=\"application/json\" id=\"i18n-data\">";
            let start = ru.find(open).expect("the table element") + open.len();
            let end = start + ru[start..].find("</script>").unwrap();
            let v: serde_json::Value = serde_json::from_str(&ru[start..end]).expect("valid JSON");
            assert!(v.is_object(), "the table of {k:?} is a JSON object");
            assert!(!ru.contains("{{"), "no placeholder left in {k:?}");
            assert_eq!(ru.matches("function makeI18n(").count(), 1, "{k:?}");

            let xx = html_for(k, "n", false, "xx");
            assert!(xx.contains("lang=\"en\""), "{k:?}");
            assert!(!xx.contains("lang=\"ru\""), "{k:?}");
            assert!(!xx.contains("{{"), "no placeholder left in {k:?}");
            assert_eq!(xx.matches("function makeI18n(").count(), 1, "{k:?}");
        }
    }

    /// 027-i18n-core: every Russian table file is a flat object of strings and
    /// no key lives in two files, so the merged table loses none.
    #[test]
    fn the_russian_files_are_flat_objects_with_no_shared_key() {
        let mut seen = std::collections::BTreeSet::new();
        let mut total = 0;
        for src in RU_FILES {
            let v: serde_json::Value = serde_json::from_str(src).expect("a Russian table file is valid JSON");
            let obj = v.as_object().expect("a Russian table file is a JSON object");
            for (k, val) in obj {
                assert!(val.is_string(), "the value of {k:?} is a string");
                assert!(seen.insert(k.clone()), "the key {k:?} is in two files");
            }
            total += obj.len();
        }
        let merged: serde_json::Value = serde_json::from_str(&ru_table_json()).expect("the merged table is JSON");
        assert_eq!(total, merged.as_object().expect("the merged table is an object").len());
    }
}
