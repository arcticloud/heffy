//! Which language a page opens in: the person's choice, or the Windows display language.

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
}
