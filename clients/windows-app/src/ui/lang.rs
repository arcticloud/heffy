//! Which language a page opens in: the person's choice, or the Windows display language.

use std::borrow::Cow;

const EXACT: &[(&str, &str)] = &[
    ("Answer the question...", "Ответить на вопрос..."),
    ("Stop", "Остановить"),
    ("Open Heffy", "Открыть Heffy"),
    ("Settings...", "Настройки..."),
    ("History...", "История..."),
    ("Quit Heffy", "Выйти из Heffy"),
    ("Check for updates...", "Проверить обновления..."),
    ("Checking for updates...", "Проверяю обновления..."),
    ("Installing the update...", "Устанавливаю обновление..."),
    ("The brain isn't running", "Мозг Heffy не запущен"),
    ("Waiting for you", "Жду вашего ответа"),
    ("Listening", "Слушаю"),
    ("Ready", "Готово"),
    ("Starting the brain", "Запускаю мозг"),
    ("Starting", "Запускаю мозг"),
    ("Thinking", "Думаю"),
    ("Working", "Работаю"),
    ("Not running", "Мозг Heffy не запущен"),
    ("Key not accepted", "Ключ не принят"),
    ("No model connected", "Модель не подключена"),
    ("Port taken by another program", "Порт занят другой программой"),
    ("Heffy stopped", "Работа Heffy остановилась"),
    ("Heffy is not running", "Heffy не запущен"),
    ("Heffy: Listening, just talk.", "Heffy: Слушаю, говорите."),
];

const SHAPES: &[(&str, &str, &str, &str)] = &[
    ("Fix: ", "", "Исправить: ", ""),
    ("Downloading Heffy ", "", "Скачиваю Heffy ", ""),
    ("Restart to update to ", "...", "Перезапустить и обновить до ", "..."),
    ("\u{25cf} ", "", "\u{25cf} ", ""),
    ("Heffy \u{2013} update ", " ready", "Heffy: обновление ", " готово"),
    ("Heffy \u{2013} version ", " is out", "Heffy: вышла версия ", ""),
];

/// The Russian for a native English string, or the English itself. Exact strings first; then the few
/// shapes with a changing part (a version, a percent, a reason), written with `{}` for the part.
pub fn tr<'a>(lang: &str, en: &'a str) -> Cow<'a, str> {
    if lang != "ru" {
        return Cow::Borrowed(en);
    }
    if let Some((_, ru)) = EXACT.iter().find(|(e, _)| *e == en) {
        return Cow::Borrowed(ru);
    }
    for (head, tail, ru_head, ru_tail) in SHAPES {
        if let Some(mid) = en.strip_prefix(head).and_then(|r| r.strip_suffix(tail)) {
            return Cow::Owned(format!("{ru_head}{}{ru_tail}", tr(lang, mid)));
        }
    }
    Cow::Borrowed(en)
}

/// The tray tooltip in `lang`: the state word is translated, `talk` and `name` are inserted as given.
/// `name` is `Some` while the microphone is open for the wake word.
pub fn tr_tip(lang: &str, state: &str, talk: &str, name: Option<&str>) -> String {
    let state = tr(lang, state);
    if lang != "ru" {
        return match name {
            Some(name) => {
                format!("Heffy: {state}. Microphone on: listening for \u{201c}{name}\u{201d}, or hold {talk} to talk.")
            }
            None => format!("Heffy: {state}. Hold {talk} to talk."),
        };
    }
    match name {
        Some(name) => {
            format!("Heffy: {state}. Микрофон включён: слушаю «{name}», либо удерживайте {talk}, чтобы поговорить.")
        }
        None => format!("Heffy: {state}. Чтобы поговорить, удерживайте {talk}."),
    }
}

pub const AUTO: &str = "auto";

/// A known `ui_language` value, or `auto` for anything else.
pub fn known_or_auto(value: &str) -> &'static str {
    match value {
        "en" => "en",
        "ru" => "ru",
        _ => AUTO,
    }
}

/// `en` or `ru` for a page. `setting` is `Settings::ui_language`, `windows_ui_langid` the Windows
/// display language (a LANGID, see `os_langid`). `auto` is Russian only when the primary language of
/// the display language is Russian (0x19); everything else, and "unknown", is English.
pub fn resolve(setting: &str, windows_ui_langid: Option<u16>) -> &'static str {
    match known_or_auto(setting) {
        "ru" => "ru",
        "en" => "en",
        _ => match windows_ui_langid {
            Some(id) if id & 0x3ff == 0x19 => "ru",
            _ => "en",
        },
    }
}

/// The Windows display language of the signed-in user (not the keyboard, not the region).
#[cfg(windows)]
pub fn os_langid() -> Option<u16> {
    // GetUserDefaultUILanguage is in the already enabled `Win32_Globalization` feature of the
    // `windows` crate; check the exact name and return type with `cargo doc`/the compiler.
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    (id != 0).then_some(id)
}
#[cfg(not(windows))]
pub fn os_langid() -> Option<u16> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_follows_a_russian_windows() {
        assert_eq!(resolve("auto", Some(0x0419)), "ru");
        assert_eq!(resolve("auto", Some(0x0819)), "ru");
    }

    #[test]
    fn auto_is_english_for_every_other_language_and_for_unknown() {
        assert_eq!(resolve("auto", Some(0x0409)), "en");
        assert_eq!(resolve("auto", Some(0x0422)), "en", "Ukrainian");
        assert_eq!(resolve("auto", Some(0x0407)), "en");
        assert_eq!(resolve("auto", None), "en");
    }

    #[test]
    fn a_choice_wins_over_windows() {
        assert_eq!(resolve("ru", Some(0x0409)), "ru");
        assert_eq!(resolve("en", Some(0x0419)), "en");
    }

    #[test]
    fn an_unknown_setting_is_auto() {
        assert_eq!(known_or_auto("RU"), AUTO);
        assert_eq!(known_or_auto(""), AUTO);
        assert_eq!(known_or_auto("klingon"), AUTO);
        assert_eq!(resolve("klingon", Some(0x0419)), "ru", "klingon behaves like auto");
        assert_eq!(resolve("klingon", Some(0x0409)), "en");
    }

    #[test]
    fn tr_is_the_identity_for_english_and_for_unknown_text() {
        for (en, _) in EXACT {
            assert_eq!(tr("en", en), *en);
        }
        assert_eq!(tr("ru", "Some text nobody translated"), "Some text nobody translated");
        assert_eq!(tr("de", "Stop"), "Stop");
    }

    #[test]
    fn every_tray_string_has_a_russian_one() {
        let tray = [
            ("Answer the question...", "Ответить на вопрос..."),
            ("Stop", "Остановить"),
            ("Open Heffy", "Открыть Heffy"),
            ("Settings...", "Настройки..."),
            ("History...", "История..."),
            ("Quit Heffy", "Выйти из Heffy"),
            ("Check for updates...", "Проверить обновления..."),
            ("Checking for updates...", "Проверяю обновления..."),
            ("Installing the update...", "Устанавливаю обновление..."),
            ("The brain isn't running", "Мозг Heffy не запущен"),
            ("Waiting for you", "Жду вашего ответа"),
            ("Listening", "Слушаю"),
            ("Ready", "Готово"),
            ("Starting the brain", "Запускаю мозг"),
            ("Starting", "Запускаю мозг"),
            ("Thinking", "Думаю"),
            ("Working", "Работаю"),
            ("Not running", "Мозг Heffy не запущен"),
            ("Key not accepted", "Ключ не принят"),
            ("No model connected", "Модель не подключена"),
            ("Port taken by another program", "Порт занят другой программой"),
            ("Heffy stopped", "Работа Heffy остановилась"),
            ("Heffy is not running", "Heffy не запущен"),
            ("Heffy: Listening, just talk.", "Heffy: Слушаю, говорите."),
        ];
        for (en, ru) in tray {
            assert_eq!(tr("ru", en), ru, "{en}");
        }
        assert_eq!(EXACT.len(), tray.len(), "every exact string is pinned here");
    }

    #[test]
    fn shapes_translate_the_changing_part() {
        assert_eq!(tr("ru", "Fix: Key not accepted"), "Исправить: Ключ не принят");
        assert_eq!(tr("ru", "Fix: Something new"), "Исправить: Something new");
        assert_eq!(tr("en", "Fix: Key not accepted"), "Fix: Key not accepted");
        assert_eq!(
            tr("ru", "Restart to update to 0.2.8..."),
            "Перезапустить и обновить до 0.2.8..."
        );
        assert_eq!(tr("ru", "\u{25cf} Listening"), "\u{25cf} Слушаю");
        assert_eq!(tr("ru", "Downloading Heffy 1.2.3 (40%)"), "Скачиваю Heffy 1.2.3 (40%)");
        assert_eq!(tr("ru", "Downloading Heffy 1.2.3"), "Скачиваю Heffy 1.2.3");
        assert_eq!(
            tr("ru", "Heffy \u{2013} update 0.2.8 ready"),
            "Heffy: обновление 0.2.8 готово"
        );
        assert_eq!(
            tr("ru", "Heffy \u{2013} version 0.2.8 is out"),
            "Heffy: вышла версия 0.2.8"
        );
    }

    #[test]
    fn russian_native_text_has_no_dash_and_is_really_russian() {
        let has_dash = |s: &str| s.contains('\u{2014}') || s.contains('\u{2013}');
        let has_cyrillic = |s: &str| s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
        for (_, ru) in EXACT {
            assert!(!has_dash(ru), "{ru}");
            assert!(has_cyrillic(ru), "{ru}");
        }
        for (_, _, ru_head, ru_tail) in SHAPES {
            assert!(!has_dash(ru_head) && !has_dash(ru_tail));
        }
        for en in [
            "Fix: Key not accepted",
            "Restart to update to 0.2.8...",
            "\u{25cf} Listening",
            "Downloading Heffy 1.2.3 (40%)",
        ] {
            let ru = tr("ru", en);
            assert!(!has_dash(&ru), "{ru}");
            assert!(has_cyrillic(&ru), "{ru}");
        }
        let name = "a".repeat(20);
        for tip in [
            tr_tip("ru", "Ready", "Ctrl+Space", None),
            tr_tip("ru", "Ready", "Ctrl+Space", Some(&name)),
        ] {
            assert!(!has_dash(&tip), "{tip}");
            assert!(has_cyrillic(&tip), "{tip}");
        }
    }

    #[test]
    fn the_tooltip_fits_windows() {
        let name = "a".repeat(20);
        let tip = tr_tip("ru", "Not running", "Ctrl+Space", Some(&name));
        assert_eq!(
            tip,
            format!(
                "Heffy: Мозг Heffy не запущен. Микрофон включён: слушаю «{name}», либо удерживайте Ctrl+Space, чтобы поговорить."
            )
        );
        assert!(
            tip.encode_utf16().count() < 127,
            "{} UTF-16 units",
            tip.encode_utf16().count()
        );
        assert_eq!(
            tr_tip("ru", "Ready", "Ctrl+Space", None),
            "Heffy: Готово. Чтобы поговорить, удерживайте Ctrl+Space."
        );
        assert_eq!(
            tr_tip("en", "Ready", "Ctrl+Space", None),
            "Heffy: Ready. Hold Ctrl+Space to talk."
        );
        assert_eq!(
            tr_tip("en", "Ready", "Ctrl+Space", Some("Heffy")),
            "Heffy: Ready. Microphone on: listening for \u{201c}Heffy\u{201d}, or hold Ctrl+Space to talk."
        );
    }
}
