// SPDX-License-Identifier: GPL-3.0-or-later

//! The keyboard's own texts in German, Russian and Ukrainian: the Qt
//! version's translations (`data/i18n/<lang>.tsv`, "English<TAB>text"),
//! built into the program.

use std::collections::HashMap;

/// Languages the interface is translated to.
pub const TRANSLATED: [&str; 3] = ["de", "ru", "uk"];
/// The "Interface language" setting's steps.
pub const UI_LANGUAGES: [&str; 5] = ["system", "en", "de", "ru", "uk"];

fn table(code: &str) -> &'static str {
    match code {
        "de" => include_str!("../../../data/i18n/de.tsv"),
        "ru" => include_str!("../../../data/i18n/ru.tsv"),
        "uk" => include_str!("../../../data/i18n/uk.tsv"),
        _ => "",
    }
}

/// The interface language a setting means: "system" follows `LANGUAGE`,
/// `LC_ALL`, `LC_MESSAGES` and `LANG`, as Qt's `uiLanguages` does; English
/// when none of them is translated.
pub fn resolve(setting: &str) -> &'static str {
    if let Some(code) = UI_LANGUAGES[1..].iter().find(|code| **code == setting) {
        return code;
    }
    for name in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let Ok(value) = std::env::var(name) else { continue };
        for part in value.split(':').filter(|part| !part.is_empty() && *part != "C" && *part != "POSIX") {
            let code = part.get(..2).unwrap_or_default().to_lowercase();
            if code == "en" {
                return "en";
            }
            if let Some(code) = TRANSLATED.iter().find(|have| **have == code) {
                return code;
            }
        }
    }
    "en"
}

/// The name of an interface language in itself.
pub fn language_name(code: &str) -> &'static str {
    match code {
        "de" => "Deutsch",
        "ru" => "Русский",
        "uk" => "Українська",
        _ => "English",
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Texts {
    code: &'static str,
    map: HashMap<&'static str, &'static str>,
}

impl Texts {
    pub fn new(code: &str) -> Texts {
        let code = TRANSLATED.iter().find(|have| **have == code).copied().unwrap_or("en");
        let map = table(code)
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('\t'))
            .filter(|(english, text)| !english.is_empty() && !text.is_empty())
            .collect();
        Texts { code, map }
    }

    /// The language the texts are in.
    pub fn code(&self) -> &'static str {
        self.code
    }

    /// The text in the interface language; the English one if there is no
    /// translation.
    pub fn tr<'a>(&self, english: &'a str) -> &'a str {
        self.map.get(english).copied().unwrap_or(english)
    }

    /// With `%1` replaced.
    pub fn tr1(&self, english: &str, argument: &str) -> String {
        self.map.get(english).copied().unwrap_or(english).replace("%1", argument)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_of_the_qt_version() {
        let ru = Texts::new("ru");
        assert_eq!(ru.tr("Settings"), "Настройки");
        assert_eq!(ru.tr1("%1 ms", "300"), "300 мс");
        assert_eq!(ru.tr("No such text"), "No such text");
        assert_eq!(Texts::new("uk").tr("Languages"), "Мови");
        assert_eq!(Texts::new("de").tr("Languages"), "Sprachen");
        assert_eq!(Texts::new("fr").tr("Languages"), "Languages");
        assert_eq!(resolve("uk"), "uk");
        assert_eq!(resolve("xx").len(), 2);
    }
}
