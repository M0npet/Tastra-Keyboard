// SPDX-License-Identifier: GPL-3.0-or-later

//! Gboard's Morse code layout (support.google.com/gboard/answer/9011881),
//! which Gboard has for English (US) only; here every language has it, with
//! its letters (the Qt version's `morsecode.cpp`). The signs are
//! International Morse (ITU-R M.1677-1) and the common non-ITU ones
//! (! & ; _ $), plus the national letters of the keyboard's other languages:
//!  - de: ä .-.-, ö ---., ü ..--, "ch" ----; ß has no sign (sent as "ss");
//!  - ru: the Russian table (ё is sent as е; ъ has no sign there);
//!  - uk: the Ukrainian letters (и -.--, і .., є ..-.., ї .---.); ґ has no
//!    sign.

/// One sign: what it types and its code ('.' and '-').
pub type Sign = (&'static str, &'static str);

/// ITU-R M.1677-1 letters (en.wikipedia.org/wiki/Morse_code).
const LATIN: [Sign; 26] = [
    ("a", ".-"),
    ("b", "-..."),
    ("c", "-.-."),
    ("d", "-.."),
    ("e", "."),
    ("f", "..-."),
    ("g", "--."),
    ("h", "...."),
    ("i", ".."),
    ("j", ".---"),
    ("k", "-.-"),
    ("l", ".-.."),
    ("m", "--"),
    ("n", "-."),
    ("o", "---"),
    ("p", ".--."),
    ("q", "--.-"),
    ("r", ".-."),
    ("s", "..."),
    ("t", "-"),
    ("u", "..-"),
    ("v", "...-"),
    ("w", ".--"),
    ("x", "-..-"),
    ("y", "-.--"),
    ("z", "--.."),
];

/// DARC usage (qsl.net/dk5ke/morsezeichen.html): CH has a sign of its own.
const GERMAN: [Sign; 4] = [("ä", ".-.-"), ("ö", "---."), ("ü", "..--"), ("ch", "----")];

/// The Russian national table (en.wikipedia.org/wiki/Morse_code_for_non-Latin_alphabets).
const RUSSIAN: [Sign; 31] = [
    ("а", ".-"),
    ("б", "-..."),
    ("в", ".--"),
    ("г", "--."),
    ("д", "-.."),
    ("е", "."),
    ("ж", "...-"),
    ("з", "--.."),
    ("и", ".."),
    ("й", ".---"),
    ("к", "-.-"),
    ("л", ".-.."),
    ("м", "--"),
    ("н", "-."),
    ("о", "---"),
    ("п", ".--."),
    ("р", ".-."),
    ("с", "..."),
    ("т", "-"),
    ("у", "..-"),
    ("ф", "..-."),
    ("х", "...."),
    ("ц", "-.-."),
    ("ч", "---."),
    ("ш", "----"),
    ("щ", "--.-"),
    ("ы", "-.--"),
    ("ь", "-..-"),
    ("э", "..-.."),
    ("ю", "..--"),
    ("я", ".-.-"),
];

/// Ukrainian: и is Russian ы's sign, і is Russian и's, є is э's.
const UKRAINIAN: [Sign; 32] = [
    ("а", ".-"),
    ("б", "-..."),
    ("в", ".--"),
    ("г", "--."),
    ("д", "-.."),
    ("е", "."),
    ("є", "..-.."),
    ("ж", "...-"),
    ("з", "--.."),
    ("и", "-.--"),
    ("і", ".."),
    ("ї", ".---."),
    ("й", ".---"),
    ("к", "-.-"),
    ("л", ".-.."),
    ("м", "--"),
    ("н", "-."),
    ("о", "---"),
    ("п", ".--."),
    ("р", ".-."),
    ("с", "..."),
    ("т", "-"),
    ("у", "..-"),
    ("ф", "..-."),
    ("х", "...."),
    ("ц", "-.-."),
    ("ч", "---."),
    ("ш", "----"),
    ("щ", "--.-"),
    ("ь", "-..-"),
    ("ю", "..--"),
    ("я", ".-.-"),
];

const DIGITS: [Sign; 10] = [
    ("1", ".----"),
    ("2", "..---"),
    ("3", "...--"),
    ("4", "....-"),
    ("5", "....."),
    ("6", "-...."),
    ("7", "--..."),
    ("8", "---.."),
    ("9", "----."),
    ("0", "-----"),
];

/// ITU, then the common non-ITU signs (! & ; _ $).
const PUNCTUATION: [Sign; 18] = [
    (".", ".-.-.-"),
    (",", "--..--"),
    ("?", "..--.."),
    ("'", ".----."),
    ("/", "-..-."),
    ("(", "-.--."),
    (")", "-.--.-"),
    (":", "---..."),
    ("=", "-...-"),
    ("+", ".-.-."),
    ("-", "-....-"),
    ("\"", ".-..-."),
    ("@", ".--.-."),
    ("!", "-.-.--"),
    ("&", ".-..."),
    (";", "-.-.-."),
    ("_", "..--.-"),
    ("$", "...-..-"),
];

/// A language's signs: letters first, then digits, then punctuation.
pub fn table(language: &str) -> impl Iterator<Item = Sign> {
    let letters: &[Sign] = match language {
        "ru" => &RUSSIAN,
        "uk" => &UKRAINIAN,
        _ => &LATIN,
    };
    let national: &[Sign] = if language == "de" { &GERMAN } else { &[] };
    letters.iter().chain(national).chain(&DIGITS).chain(&PUNCTUATION).copied()
}

/// What a finished code types; `None` when it is no sign.
pub fn text(code: &str, language: &str) -> Option<&'static str> {
    table(language).find(|(_, c)| *c == code).map(|(text, _)| text)
}

/// The signs a code can still become (longer codes that start with it),
/// shortest first: shown in the strip as a guide while a sign is keyed.
pub fn continuations(code: &str, language: &str, limit: usize) -> Vec<Sign> {
    if code.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<Sign> = table(language).filter(|(_, c)| c.len() > code.len() && c.starts_with(code)).collect();
    found.sort_by_key(|(_, c)| c.len()); // stable: the table's order stays
    found.truncate(limit);
    found
}

/// The code drawn as the keys show it: • and —.
pub fn glyphs(code: &str) -> String {
    code.chars().map(|c| if c == '.' { '\u{2022}' } else { '\u{2014}' }).collect()
}

/// Keys a sign: dots and dashes until it is sent (by a pause, by Space, or
/// by tapping it in the strip). No timers here; the board keeps the time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keyer {
    code: String,
}

impl Keyer {
    pub const MAX_LENGTH: usize = 8;

    /// A dot or a dash; false when the code is already longer than any sign.
    pub fn key(&mut self, dash: bool) -> bool {
        if self.code.len() >= Self::MAX_LENGTH {
            return false;
        }
        self.code.push(if dash { '-' } else { '.' });
        true
    }

    /// Takes back the last dot or dash; false when nothing is keyed.
    pub fn backspace(&mut self) -> bool {
        self.code.pop().is_some()
    }

    /// The keyed sign's text (`None` for no sign); the code is cleared.
    pub fn take(&mut self, language: &str) -> Option<&'static str> {
        let result = text(&self.code, language);
        self.code.clear();
        result
    }

    pub fn clear(&mut self) {
        self.code.clear();
    }

    pub fn pending(&self) -> bool {
        !self.code.is_empty()
    }

    pub fn code(&self) -> &str {
        &self.code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_of_each_language() {
        assert_eq!(text(".-", "en"), Some("a"));
        assert_eq!(text("...-..-", "en"), Some("$"));
        assert_eq!(text("----", "en"), None);
        assert_eq!(text("----", "de"), Some("ch"));
        assert_eq!(text("..--", "de"), Some("ü"));
        assert_eq!(text("-.--", "ru"), Some("ы"));
        assert_eq!(text("-.--", "uk"), Some("и"));
        assert_eq!(text("..", "uk"), Some("і"));
        assert_eq!(text(".----", "ru"), Some("1"));
        assert_eq!(text("", "en"), None);
        // Every code is a sign once per language.
        for language in ["en", "de", "ru", "uk"] {
            let codes: Vec<_> = table(language).map(|(_, c)| c).collect();
            let mut unique = codes.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(codes.len(), unique.len(), "{language}");
            assert!(codes.iter().all(|c| c.len() <= Keyer::MAX_LENGTH));
        }
    }

    #[test]
    fn continuations_are_shortest_first() {
        let next: Vec<_> = continuations(".-", "en", 8).into_iter().map(|(t, _)| t).collect();
        assert_eq!(next, ["r", "w", "j", "l", "p", "1", "+", "&"]);
        assert_eq!(continuations("", "en", 8), []);
        assert_eq!(continuations(".-", "en", 2).len(), 2);
        assert!(continuations("...-..-", "en", 8).is_empty());
    }

    #[test]
    fn the_keyer_keys_takes_back_and_sends() {
        let mut keyer = Keyer::default();
        assert!(!keyer.backspace());
        for _ in 0..Keyer::MAX_LENGTH {
            assert!(keyer.key(false));
        }
        assert!(!keyer.key(true), "longer than any sign");
        keyer.clear();
        keyer.key(true);
        keyer.key(false);
        assert_eq!(glyphs(keyer.code()), "\u{2014}\u{2022}");
        assert!(keyer.backspace());
        assert_eq!(keyer.take("en"), Some("t"));
        assert!(!keyer.pending());
    }
}
