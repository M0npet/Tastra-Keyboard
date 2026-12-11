// SPDX-License-Identifier: GPL-3.0-or-later

//! What is on the keys: languages, letter layouts, Shift, the symbol pages
//! and the long-press choices. The arrangement is Gboard's.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Types this text (letters in the case Shift asks for).
    Text(String),
    Space,
    Shift,
    Backspace,
    Enter,
    /// "?123" and back to "ABC".
    Symbols,
    /// Between the symbol pages "?123" and "=\<".
    SymbolPage,
    /// The globe: the next language.
    Language,
    /// An emoji of the fast-access row.
    Emoji(String),
    /// Opens the emoji panel.
    EmojiPanel,
    /// The Morse layout's dot and dash.
    MorseDot,
    MorseDash,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub action: Action,
    /// Width in letter keys.
    pub weight: f32,
    /// What the key shows; empty for keys with an icon.
    pub label: String,
    /// The first long-press choice, shown small in the corner.
    pub hint: Option<String>,
    /// How many rows high the key is (the Morse keys stand three high).
    pub rows: usize,
}

/// How the keys sit on the panel (Gboard's one-handed and split modes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arrangement {
    #[default]
    Full,
    /// Two halves apart for the thumbs; the space bar spans the gap.
    Split,
    /// A narrower keyboard at one side, for one hand.
    Left,
    Right,
}

impl Arrangement {
    pub fn from_setting(mode: &str) -> Arrangement {
        match mode {
            "split" => Arrangement::Split,
            "left" => Arrangement::Left,
            "right" => Arrangement::Right,
            _ => Arrangement::Full,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub rows: Vec<Vec<Key>>,
    pub arrangement: Arrangement,
    /// The panel is as high as this many rows: with the number row on, the
    /// symbol pages keep the height of the letters (taller keys), so the
    /// panel's edge never moves under a finger.
    pub height_rows: usize,
}

impl Layout {
    /// The widest row, in letter keys.
    pub fn columns(&self) -> f32 {
        self.rows.iter().map(|row| row.iter().map(|k| k.weight).sum::<f32>()).fold(0.0, f32::max)
    }
}

#[derive(Debug, PartialEq)]
pub struct Language {
    pub code: &'static str,
    pub label: &'static str,
    rows: [&'static str; 3],
    currency: &'static str,
    /// Long-press letters: groups of a base letter and its accented forms.
    accents: &'static str,
}

/// The languages of the Qt version, with Gboard's default layouts.
pub const LANGUAGES: [Language; 10] = [
    Language {
        code: "en",
        label: "English",
        rows: ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
        currency: "$",
        accents: "aàáâäãåæ eèéêë iìíîï oòóôöõøœ uùúûü cç nñ yýÿ sß",
    },
    Language { code: "de", label: "Deutsch", rows: ["qwertzuiopü", "asdfghjklöä", "yxcvbnm"], currency: "€", accents: "" },
    Language {
        code: "uk", label: "Українська", rows: ["йцукенгшщзхї", "фівапролджє", "ячсмитьбю"], currency: "₴", accents: ""
    },
    Language {
        code: "ru", label: "Русский", rows: ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю"], currency: "₽", accents: ""
    },
    Language {
        code: "es",
        label: "Español",
        rows: ["qwertyuiop", "asdfghjklñ", "zxcvbnm"],
        currency: "€",
        accents: "aáàäâ eéèëê iíïìî oóòöô uúüùû nñ cç",
    },
    Language {
        code: "fr",
        label: "Français",
        rows: ["azertyuiop", "qsdfghjklm", "wxcvbn'"],
        currency: "€",
        accents: "aàâæáä eéèêë iîïí oôœö uùûü cç yÿ",
    },
    Language {
        code: "it", label: "Italiano", rows: ["qwertyuiop", "asdfghjkl", "zxcvbnm"], currency: "€", accents: "aàá eèé iìí oòó uùú"
    },
    Language {
        code: "pt",
        label: "Português",
        rows: ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
        currency: "€",
        accents: "aáãàâ eéê ií oóõô uúü cç",
    },
    Language {
        code: "pl",
        label: "Polski",
        rows: ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
        currency: "zł",
        accents: "aą cć eę lł nń oó sś zżź",
    },
    Language {
        code: "nl",
        label: "Nederlands",
        rows: ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
        currency: "€",
        accents: "aáäàâ eéëèê iïíìî oóöòô uüúùû",
    },
];

/// The id of the Morse code layout.
pub const MORSE: &str = "morse";

/// Gboard "Select a layout": other letter layouts of a language
/// (code, layout, its three rows).
const VARIANTS: [(&str, &str, [&str; 3]); 6] = [
    ("en", "qwertz", ["qwertzuiop", "asdfghjkl", "yxcvbnm"]),
    ("en", "azerty", ["azertyuiop", "qsdfghjklm", "wxcvbn"]),
    ("en", "dvorak", ["',.pyfgcrl", "aoeuidhtns", "qjkxbmwvz"]),
    ("en", "colemak", ["qwfpgjluy", "arstdhneio", "zxcvbkm"]),
    ("de", "qwerty", ["qwertyuiopü", "asdfghjklöä", "zxcvbnm"]),
    ("fr", "qwerty", ["qwertyuiop", "asdfghjkl", "zxcvbnm'"]),
];

impl Language {
    pub fn by_code(code: &str) -> Option<&'static Language> {
        LANGUAGES.iter().find(|language| language.code == code)
    }

    /// Closing quotes belong to the sentence ("Word." He said).
    pub fn american_typography(&self) -> bool {
        self.code == "en"
    }

    pub fn german_rules(&self) -> bool {
        self.code == "de"
    }

    fn accents_of(&self, base: char) -> impl Iterator<Item = char> + '_ {
        self.accents.split(' ').filter(move |group| group.starts_with(base)).flat_map(|group| group.chars().skip(1))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shift {
    #[default]
    Lower,
    /// For the next letter only.
    Once,
    Lock,
}

fn upper(text: &str) -> String {
    // The capital of ß is ẞ on a keyboard, not "SS".
    text.chars().flat_map(|c| if c == 'ß' { vec!['ẞ'] } else { c.to_uppercase().collect() }).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// The languages the globe goes through.
    languages: Vec<&'static Language>,
    current: usize,
    /// Chosen layouts other than a language's first: (code, layout).
    variants: Vec<(&'static str, &'static str)>,
    pub shift: Shift,
    /// The symbol page shown, if any: 0 "?123", 1 "=\<".
    symbols: Option<u8>,
    /// The globe key is there (settings); without it Space is wider.
    pub show_language_key: bool,
    /// Letters show their long-press symbol in the corner (settings).
    pub symbol_hints: bool,
    /// A row of digits above the letters (settings).
    pub number_row: bool,
    /// The emoji key beside the globe (settings).
    pub show_emoji_key: bool,
    /// The fast-access row of emoji above the keys; empty when it is off.
    pub emoji_row: Vec<String>,
    pub arrangement: Arrangement,
}

impl Default for Model {
    fn default() -> Self {
        // The first four are on until a choice is made, as in the Qt version.
        Model {
            languages: LANGUAGES[..4].iter().collect(),
            current: 0,
            variants: Vec::new(),
            shift: Shift::Lower,
            symbols: None,
            show_language_key: true,
            symbol_hints: true,
            number_row: false,
            show_emoji_key: false,
            emoji_row: Vec::new(),
            arrangement: Arrangement::Full,
        }
    }
}

impl Model {
    pub fn language(&self) -> &'static Language {
        self.languages[self.current]
    }

    /// Turns on these languages, in this order; unknown codes are skipped.
    pub fn set_languages(&mut self, codes: &[&str]) {
        let chosen: Vec<_> = codes.iter().filter_map(|code| Language::by_code(code)).collect();
        if !chosen.is_empty() {
            let current = self.language().code;
            self.current = chosen.iter().position(|language| language.code == current).unwrap_or(0);
            self.languages = chosen;
            self.shift = Shift::Lower;
        }
    }

    /// Chooses another letter layout for a language ("qwertz" for "en" …).
    pub fn set_variant(&mut self, code: &str, variant: &str) {
        self.variants.retain(|(c, _)| *c != code);
        if let Some((c, v, _)) = VARIANTS.iter().find(|(c, v, _)| *c == code && *v == variant) {
            self.variants.push((c, v));
        } else if variant == MORSE {
            if let Some(language) = Language::by_code(code) {
                self.variants.push((language.code, MORSE));
            }
        }
    }

    /// A language's letter layouts: (id, name), the first is its own.
    pub fn variants_of(code: &str) -> Vec<(&'static str, &'static str)> {
        let first = match code {
            "de" => ("qwertz", "QWERTZ"),
            "ru" | "uk" => ("jcuken", "ЙЦУКЕН"),
            "fr" => ("azerty", "AZERTY"),
            _ => ("qwerty", "QWERTY"),
        };
        let mut all = vec![first];
        for (_, v, _) in VARIANTS.iter().filter(|(c, _, _)| *c == code) {
            let name = match *v {
                "qwertz" => "QWERTZ",
                "azerty" => "AZERTY",
                "qwerty" => "QWERTY",
                "dvorak" => "Dvorak",
                "colemak" => "Colemak",
                other => other,
            };
            all.push((v, name));
        }
        // Gboard's Morse code layout (English US there; every language
        // here, with its letters). Its rows are the first layout's, for the
        // lexicon; the keyboard shows the dot and dash keys instead.
        all.push((MORSE, "Morse"));
        all
    }

    /// The current language is keyed in Morse code (letters, not symbols).
    pub fn morse(&self) -> bool {
        self.symbols.is_none() && self.variant(self.language().code) == MORSE
    }

    /// The layout chosen for a language (its id).
    pub fn variant(&self, code: &str) -> &'static str {
        self.variants.iter().find(|(c, _)| *c == code).map_or_else(|| Self::variants_of(code)[0].0, |(_, v)| v)
    }

    /// Goes to the language at this place among the enabled ones.
    pub fn set_current_language(&mut self, index: usize) {
        if index < self.languages.len() {
            self.current = index;
            self.shift = Shift::Lower;
        }
    }

    pub fn next_language(&mut self) {
        self.current = (self.current + 1) % self.languages.len();
        self.shift = Shift::Lower;
    }

    pub fn press_shift(&mut self) {
        if self.symbols.is_none() {
            self.shift = match self.shift {
                Shift::Lower => Shift::Once,
                Shift::Once => Shift::Lock,
                Shift::Lock => Shift::Lower,
            };
        }
    }

    pub fn consume_shift_after_letter(&mut self) {
        if self.shift == Shift::Once {
            self.shift = Shift::Lower;
        }
    }

    pub fn toggle_symbols(&mut self) {
        self.symbols = if self.symbols.is_some() { None } else { Some(0) };
        self.shift = Shift::Lower;
    }

    pub fn toggle_symbol_page(&mut self) {
        if let Some(page) = &mut self.symbols {
            *page ^= 1;
        }
    }

    pub fn uppercase(&self) -> bool {
        self.symbols.is_none() && self.shift != Shift::Lower
    }

    pub fn symbols_active(&self) -> bool {
        self.symbols.is_some()
    }

    /// A key's text in the case Shift asks for.
    pub fn cased(&self, text: &str) -> String {
        if self.uppercase() {
            upper(text)
        } else {
            text.to_string()
        }
    }

    /// The languages the globe goes through.
    pub fn languages(&self) -> &[&'static Language] {
        &self.languages
    }

    fn letter_rows(&self) -> [&'static str; 3] {
        self.rows_of(self.language())
    }

    /// The three letter rows of a language in its chosen layout.
    pub fn rows_of(&self, language: &Language) -> [&'static str; 3] {
        self.variants
            .iter()
            .find(|(code, _)| *code == language.code)
            .and_then(|(code, variant)| VARIANTS.iter().find(|(c, v, _)| c == code && v == variant))
            .map_or(language.rows, |(_, _, rows)| *rows)
    }

    fn symbol_rows(&self, page: u8) -> [Vec<String>; 3] {
        let chars = |text: &str| text.chars().map(String::from).collect::<Vec<_>>();
        if page == 0 {
            let mut second = chars("@#$_&-+()");
            second[2] = self.language().currency.to_string();
            [chars("1234567890"), second, chars("*\"':;!?/")]
        } else {
            [chars("~`|•√π÷×¶§"), chars("£€¥^°={}\\"), chars("%©®™[]<>")]
        }
    }

    /// Gboard's long-press choices of a key; the first is preselected (a
    /// language letter such as ß, ё or ґ, otherwise the key's symbol).
    pub fn alternates(&self, text: &str) -> Vec<String> {
        let chars = |text: &str| text.chars().map(String::from).collect::<Vec<_>>();
        if text == "." && self.symbols.is_none() {
            return chars(",?!'\":;-()@&%/#*");
        }
        if self.symbols.is_some() {
            const CURRENCIES: &str = "$€₴₽£¥¢";
            if text == "zł" {
                return chars(CURRENCIES);
            }
            if text.chars().count() == 1 && CURRENCIES.contains(text) {
                return chars(CURRENCIES).into_iter().filter(|c| c != text).collect();
            }
            const EXTRAS: [(&str, &str); 20] = [
                ("\"", "«»„“”"),
                ("'", "‘’‚"),
                ("-", "–—"),
                ("_", "—"),
                ("!", "¡"),
                ("?", "¿"),
                ("%", "‰"),
                ("*", "★•"),
                ("=", "≠≈±"),
                ("<", "≤«"),
                (">", "≥»"),
                ("(", "[{<"),
                (")", "]}>"),
                ("/", "\\"),
                ("&", "§"),
                ("#", "№"),
                ("0", "°∅"),
                ("1", "¹½⅓¼"),
                ("2", "²⅔"),
                ("3", "³¾"),
            ];
            return EXTRAS.iter().find(|(key, _)| *key == text).map_or(Vec::new(), |(_, extra)| chars(extra));
        }

        let lower = text.to_lowercase();
        let mut letters = lower.chars();
        let (Some(letter), None) = (letters.next(), letters.next()) else { return Vec::new() };
        let language = self.language();
        let mut result: Vec<String> = Vec::new();
        let mut add = |choice: String| {
            if !result.contains(&choice) {
                result.push(choice);
            }
        };
        // The language's own extra letter first.
        let special = match (language.code, letter) {
            ("de", 's') => Some('ß'),
            ("uk", 'г') => Some('ґ'),
            ("ru", 'е') => Some('ё'),
            ("pl", _) => language.accents_of(letter).next(),
            _ => None,
        };
        if let Some(special) = special {
            add(self.cased(&special.to_string()));
        }
        // Then the symbol at the key's place: digits on the top row, then
        // "@#$_&-+()" and "*\"':;!?".
        let rows = self.letter_rows();
        let place = |row: &str| row.chars().position(|c| c == letter);
        let symbol = if let Some(i) = place(rows[0]).filter(|i| *i < 10) {
            char::from_digit((i as u32 + 1) % 10, 10)
        } else if let Some(i) = place(rows[1]) {
            "@#$_&-+()".chars().nth(i)
        } else {
            place(rows[2]).and_then(|i| "*\"':;!?".chars().nth(i))
        };
        if let Some(symbol) = symbol {
            add(symbol.to_string());
        }
        // Then the accented forms (AOSP LatinIME's "more keys").
        for accent in language.accents_of(letter) {
            add(self.cased(&accent.to_string()));
        }
        result
    }

    /// The keys to show now.
    pub fn layout(&self) -> Layout {
        let text_key = |text: String, hint: bool| Key {
            hint: if hint && self.symbol_hints { self.alternates(&text).into_iter().next() } else { None },
            label: self.cased(&text),
            action: Action::Text(text),
            weight: 1.0,
            rows: 1,
        };
        let key = |action: Action, weight: f32, label: &str| Key { action, weight, label: label.to_string(), hint: None, rows: 1 };

        let (first, second, third, left): (Vec<Key>, Vec<Key>, Vec<Key>, Key) = match self.symbols {
            None => {
                let rows = self.letter_rows();
                let row = |letters: &str| letters.chars().map(|c| text_key(c.to_string(), true)).collect();
                (row(rows[0]), row(rows[1]), row(rows[2]), key(Action::Shift, 1.0, ""))
            }
            Some(page) => {
                let rows = self.symbol_rows(page);
                let row = |symbols: &Vec<String>| symbols.iter().map(|s| text_key(s.clone(), false)).collect();
                (row(&rows[0]), row(&rows[1]), row(&rows[2]), key(Action::SymbolPage, 1.0, if page == 0 { "=\\<" } else { "?123" }))
            }
        };
        // Room for Shift and Backspace beside the third row: at least 1.25
        // keys each beside letters, one key each beside symbols.
        let sides = if self.symbols.is_some() { 2.0 } else { 2.5 };
        let columns = (first.len().max(second.len()) as f32).max(third.len() as f32 + sides);
        // Shift (or the page key) and Backspace share what the third row leaves.
        let side = (columns - third.len() as f32) / 2.0;
        let mut third_row = vec![Key { weight: side, ..left }];
        third_row.extend(third);
        third_row.push(key(Action::Backspace, side, ""));

        let mut comma = text_key(",".into(), false);
        let mut period = text_key(".".into(), false);
        period.hint = None;
        comma.label = ",".into();
        period.label = ".".into();
        // A hidden globe leaves its room to Space.
        let (globe, emoji) = (self.show_language_key, self.show_emoji_key);
        let mut bottom = vec![key(Action::Symbols, 1.5, if self.symbols.is_some() { "ABC" } else { "?123" }), comma];
        if globe {
            bottom.push(key(Action::Language, 1.0, ""));
        }
        if emoji {
            bottom.push(key(Action::EmojiPanel, 1.0, "\u{1F60A}"));
        }
        let space = columns - 5.0 - f32::from(u8::from(globe)) - f32::from(u8::from(emoji));
        bottom.push(key(Action::Space, space, self.language().label));
        bottom.push(period);
        bottom.push(key(Action::Enter, 1.5, ""));
        let mut rows = if self.morse() {
            // Gboard's Morse layout: a big dot and dash, Backspace beside
            // them, three rows high; the bottom row stays (Space sends).
            let side = 1.5;
            let half = (columns - side) / 2.0;
            let tall = |action: Action, weight: f32, label: &str| Key { rows: 3, ..key(action, weight, label) };
            vec![
                vec![
                    tall(Action::MorseDot, half, "\u{2022}"),
                    tall(Action::MorseDash, half, "\u{2014}"),
                    tall(Action::Backspace, side, ""),
                ],
                bottom,
            ]
        } else {
            vec![first, second, third_row, bottom]
        };
        if self.number_row && self.symbols.is_none() {
            rows.insert(0, "1234567890".chars().map(|c| text_key(c.to_string(), false)).collect());
        }
        let mut height_rows = if self.number_row { 5 } else { 4 };
        if !self.emoji_row.is_empty() {
            // Gboard's fast-access row, above all, on letters and symbols.
            let weight = columns / self.emoji_row.len() as f32;
            rows.insert(0, self.emoji_row.iter().map(|e| key(Action::Emoji(e.clone()), weight, e)).collect());
            height_rows += 1;
        }
        Layout { rows, arrangement: self.arrangement, height_rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letters(layout: &Layout, row: usize) -> String {
        layout.rows[row].iter().filter_map(|k| if let Action::Text(_) = k.action { Some(k.label.as_str()) } else { None }).collect()
    }

    #[test]
    fn english_layout_is_gboards() {
        let model = Model::default();
        let layout = model.layout();
        assert_eq!(letters(&layout, 0), "qwertyuiop");
        assert_eq!(letters(&layout, 1), "asdfghjkl");
        assert_eq!(letters(&layout, 2), "zxcvbnm");
        assert_eq!(layout.columns(), 10.0);
        for row in &layout.rows {
            assert!(row.iter().map(|k| k.weight).sum::<f32>() <= 10.0);
        }
        assert_eq!(layout.rows[2][0].weight, 1.5);
        let bottom: Vec<_> = layout.rows[3].iter().map(|k| k.label.as_str()).collect();
        assert_eq!(bottom, ["?123", ",", "", "English", ".", ""]);
        // Hints: digits on the top row, symbols below.
        assert_eq!(layout.rows[0][0].hint.as_deref(), Some("1"));
        assert_eq!(layout.rows[0][9].hint.as_deref(), Some("0"));
        assert_eq!(layout.rows[1][0].hint.as_deref(), Some("@"));
        assert_eq!(layout.rows[2][1].hint.as_deref(), Some("*"));
    }

    #[test]
    fn every_language_fills_its_rows() {
        let mut model = Model::default();
        model.set_languages(&["en", "de", "uk", "ru", "es", "fr", "it", "pt", "pl", "nl"]);
        for expected in ["en", "de", "uk", "ru", "es", "fr", "it", "pt", "pl", "nl"] {
            assert_eq!(model.language().code, expected);
            let layout = model.layout();
            let columns = layout.columns();
            for row in [2, 3] {
                let width: f32 = layout.rows[row].iter().map(|k| k.weight).sum();
                assert_eq!(width, columns, "{expected} row {row}");
            }
            assert!(layout.rows[2][0].weight >= 1.25, "{expected}: Shift is wide enough");
            model.next_language();
        }
        assert_eq!(model.language().code, "en");
        assert_eq!(Model::default().languages.len(), 4);
    }

    #[test]
    fn shift_goes_once_lock_off() {
        let mut model = Model::default();
        model.press_shift();
        assert_eq!(letters(&model.layout(), 0), "QWERTYUIOP");
        model.consume_shift_after_letter();
        assert!(!model.uppercase());
        model.press_shift();
        model.press_shift();
        assert_eq!(model.shift, Shift::Lock);
        model.consume_shift_after_letter();
        assert!(model.uppercase());
        model.press_shift();
        assert_eq!(model.shift, Shift::Lower);
    }

    #[test]
    fn symbol_pages() {
        let mut model = Model::default();
        model.press_shift();
        model.toggle_symbols();
        let layout = model.layout();
        assert_eq!(letters(&layout, 0), "1234567890");
        assert_eq!(letters(&layout, 1), "@#$_&-+()");
        assert_eq!(letters(&layout, 2), "*\"':;!?/");
        assert_eq!(layout.rows[2][0].label, "=\\<");
        assert_eq!(layout.rows[3][0].label, "ABC");
        model.toggle_symbol_page();
        assert_eq!(letters(&model.layout(), 1), "£€¥^°={}\\");
        assert_eq!(model.layout().rows[2][0].label, "?123");
        model.toggle_symbols();
        assert!(!model.uppercase(), "back on letters without Shift");
        model.toggle_symbols();
        assert_eq!(letters(&model.layout(), 0), "1234567890", "always opens on the first page");
        // The currency follows the language.
        model.toggle_symbols();
        model.set_languages(&["uk", "pl"]);
        model.toggle_symbols();
        assert_eq!(letters(&model.layout(), 1), "@#₴_&-+()");
        assert_eq!(model.alternates("₴"), ["$", "€", "₽", "£", "¥", "¢"]);
        model.toggle_symbols();
        model.next_language();
        model.toggle_symbols();
        assert_eq!(model.layout().rows[1][2].label, "zł");
        assert_eq!(model.alternates("zł").len(), 7);
        assert_eq!(model.alternates("\""), ["«", "»", "„", "“", "”"]);
        assert!(model.alternates("@").is_empty());
    }

    #[test]
    fn long_press_choices() {
        let mut model = Model::default();
        assert_eq!(model.alternates("e"), ["3", "è", "é", "ê", "ë"]);
        assert_eq!(model.alternates("s"), ["#", "ß"]);
        assert_eq!(model.alternates(".").len(), 16);
        model.press_shift();
        assert_eq!(model.alternates("e"), ["3", "È", "É", "Ê", "Ë"]);
        model.next_language(); // de
        assert_eq!(model.alternates("s"), ["ß", "#"]);
        model.press_shift();
        assert_eq!(model.alternates("s")[0], "ẞ");
        assert_eq!(model.alternates("ü"), Vec::<String>::new(), "the eleventh key has no digit");
        model.next_language(); // uk
        assert_eq!(model.alternates("г"), ["ґ", "7"]);
        model.next_language(); // ru
        assert_eq!(model.alternates("е"), ["ё", "5"]);
        model.set_languages(&["pl", "fr"]);
        assert_eq!(model.alternates("z"), ["ż", "*", "ź"]);
        model.next_language();
        assert_eq!(model.alternates("a"), ["1", "à", "â", "æ", "á", "ä"]);
    }

    #[test]
    fn layout_variants() {
        let mut model = Model::default();
        model.set_variant("en", "dvorak");
        assert_eq!(letters(&model.layout(), 0), "',.pyfgcrl");
        model.set_variant("en", "nonsense");
        assert_eq!(letters(&model.layout(), 0), "qwertyuiop");
    }
}
