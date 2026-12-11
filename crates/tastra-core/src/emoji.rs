// SPDX-License-Identifier: GPL-3.0-or-later

//! The emoji the keyboard offers (the Qt version's `emojicatalog.cpp`): the
//! system's Unicode `emoji-test.txt` in its order, sorted into categories by
//! name, skin tones as long-press choices of their base emoji, the recently
//! used ones first, and CLDR keywords (`emoji/<lang>.tsv`) for the search
//! and for the emoji suggested for a typed word.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where Unicode's list is installed (Arch: the `unicode-emoji` package).
const SYSTEM_FILES: [&str; 3] =
    ["/usr/share/unicode/emoji/emoji-test.txt", "/usr/share/unicode/emoji-test.txt", "/usr/share/emoji/emoji-test.txt"];

/// The categories in Gboard's order ("All" and "Recent" are not names of
/// entries; ":-)" is the tab of text faces).
const ORDER: [&str; 9] = ["All", "Smileys", "People", "Nature", "Food", "Travel", "Activities", "Symbols", "Flags"];
pub const RECENT: &str = "Recent";
pub const ALL: &str = "All";
pub const EMOTICONS: &str = ":-)";

/// How many recently used emoji are kept.
const RECENT_MAX: usize = 30;

/// The system's `emoji-test.txt`, if installed.
pub fn system_file() -> Option<PathBuf> {
    SYSTEM_FILES.iter().map(PathBuf::from).find(|path| path.exists())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub glyph: String,
    pub name: String,
    pub category: &'static str,
}

/// One language's keywords: glyph (without U+FE0F) -> "kw|kw|…", and each
/// keyword -> the first emoji in catalog order that has it.
#[derive(Default)]
struct Keywords {
    by_glyph: HashMap<String, String>,
    exact: HashMap<String, String>,
}

#[derive(Default)]
pub struct Catalog {
    entries: Vec<Entry>,
    /// Base (no tone, no U+FE0F) -> its skin-tone forms, light to dark.
    tones: HashMap<String, Vec<String>>,
    recent: Vec<String>,
    /// Directories with `<lang>.tsv` keyword files.
    keyword_dirs: Vec<PathBuf>,
    keyword_language: String,
    /// Loaded on first use: English always, the keyboard's language besides.
    english: RefCell<Option<Keywords>>,
    language: RefCell<Option<Keywords>>,
}

fn is_tone(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

/// The glyph without skin tones and emoji variation selectors, and its tones.
fn tone_free(glyph: &str) -> (String, Vec<char>) {
    let mut tones = Vec::new();
    let key = glyph
        .chars()
        .filter(|c| {
            if is_tone(*c) {
                tones.push(*c);
            }
            !is_tone(*c) && *c != '\u{FE0F}'
        })
        .collect();
    (key, tones)
}

fn without_selector(glyph: &str) -> String {
    glyph.chars().filter(|c| *c != '\u{FE0F}').collect()
}

/// The Qt version's sorting by name.
fn category_for_name(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| n.contains(word));
    if any(&["face", "smil", "heart"]) {
        "Smileys"
    } else if any(&["hand", "person", "man", "woman"]) {
        "People"
    } else if any(&["animal", "cat", "dog", "plant", "flower"]) {
        "Nature"
    } else if any(&["food", "drink", "fruit"]) {
        "Food"
    } else if any(&["car", "train", "airplane", "travel"]) {
        "Travel"
    } else if any(&["ball", "sport", "game"]) {
        "Activities"
    } else if any(&["flag"]) {
        "Flags"
    } else {
        "Symbols"
    }
}

/// When the system has no `emoji-test.txt`: the Qt version's small list.
const FALLBACK: [(&str, &str, &str); 55] = [
    ("😀", "grinning face", "Smileys"),
    ("😃", "smiling face", "Smileys"),
    ("😄", "smile", "Smileys"),
    ("😁", "beaming face", "Smileys"),
    ("😂", "tears of joy", "Smileys"),
    ("🤣", "rolling laughing", "Smileys"),
    ("🥹", "holding back tears", "Smileys"),
    ("😊", "smiling eyes", "Smileys"),
    ("😍", "heart eyes", "Smileys"),
    ("🥰", "smiling hearts", "Smileys"),
    ("😎", "sunglasses", "Smileys"),
    ("🤔", "thinking face", "Smileys"),
    ("😴", "sleeping face", "Smileys"),
    ("😭", "crying face", "Smileys"),
    ("😡", "angry face", "Smileys"),
    ("❤️", "red heart", "Smileys"),
    ("🧡", "orange heart", "Smileys"),
    ("💛", "yellow heart", "Smileys"),
    ("💚", "green heart", "Smileys"),
    ("💙", "blue heart", "Smileys"),
    ("💜", "purple heart", "Smileys"),
    ("👍", "thumbs up", "People"),
    ("👎", "thumbs down", "People"),
    ("👏", "clapping hands", "People"),
    ("🙏", "folded hands", "People"),
    ("💪", "flexed biceps", "People"),
    ("👀", "eyes", "People"),
    ("🐶", "dog face", "Nature"),
    ("🐱", "cat face", "Nature"),
    ("🐭", "mouse face", "Nature"),
    ("🦊", "fox", "Nature"),
    ("🐻", "bear", "Nature"),
    ("🌸", "flower blossom", "Nature"),
    ("🌻", "sunflower", "Nature"),
    ("🌲", "tree", "Nature"),
    ("🍎", "red apple", "Food"),
    ("🍌", "banana", "Food"),
    ("🍕", "pizza", "Food"),
    ("🍔", "hamburger", "Food"),
    ("🍟", "fries", "Food"),
    ("☕", "coffee", "Food"),
    ("🚗", "car", "Travel"),
    ("🚆", "train", "Travel"),
    ("✈️", "airplane", "Travel"),
    ("🚀", "rocket", "Travel"),
    ("⚽", "soccer ball", "Activities"),
    ("🏀", "basketball", "Activities"),
    ("🎮", "video game", "Activities"),
    ("🎉", "party popper", "Activities"),
    ("🔥", "fire", "Symbols"),
    ("💯", "hundred points", "Symbols"),
    ("✨", "sparkles", "Symbols"),
    ("✅", "check mark", "Symbols"),
    ("❌", "cross mark", "Symbols"),
    ("⚡", "high voltage", "Symbols"),
];

/// Text faces of Gboard's ":-)" tab, most common first (the Qt version's).
pub const EMOTICONS_LIST: [&str; 58] = [
    ":-)",
    ";-)",
    ":-D",
    ":-P",
    ":-(",
    ":'-(",
    ":-O",
    ":-*",
    "<3",
    "</3",
    ":-|",
    ":-/",
    "B-)",
    "XD",
    ":3",
    ">:-(",
    "O:-)",
    "^_^",
    "^^",
    "-_-",
    "o_O",
    "T_T",
    ">_<",
    "^o^",
    "\\(^o^)/",
    "(^_~)",
    "(•_•)",
    "(•‿•)",
    "(◕‿◕)",
    "(≧▽≦)",
    "(*^‿^*)",
    "(¬‿¬)",
    "(⌐■_■)",
    "( •_•)>⌐■-■",
    "ಠ_ಠ",
    "ʕ•ᴥ•ʔ",
    "(ᵔᴥᵔ)",
    "¯\\_(ツ)_/¯",
    "¯\\(°_o)/¯",
    "(╯°□°)╯︵ ┻━┻",
    "┬─┬ノ( º _ ºノ)",
    "( ͡° ͜ʖ ͡°)",
    "(づ◕‿◕)づ",
    "٩(◕‿◕)۶",
    "\\(•‿•)/",
    "(ʘ‿ʘ)",
    "♥‿♥",
    "(✿◠‿◠)",
    "(•́︿•̀)",
    "(ง'̀-'́)ง",
    "ᕕ( ᐛ )ᕗ",
    "(っ˘ڡ˘ς)",
    "(=^.^=)",
    "(⊙_⊙)",
    "♪~ ᕕ(ᐛ)ᕗ",
    "(-‿-)",
    "(^▽^)",
    "(T_T)",
];

/// Frequent emoji for the fast-access row until some were used (Qt's list).
pub const FREQUENT: [&str; 10] = ["😂", "❤️", "👍", "😊", "🙏", "😭", "😍", "🔥", "😅", "👌"];

impl Catalog {
    /// The system's list (or the small built-in one), keywords from these
    /// directories.
    pub fn system(keyword_dirs: Vec<PathBuf>) -> Catalog {
        Catalog::load(system_file().as_deref(), keyword_dirs)
    }

    /// `emoji-test.txt` from `file`; the built-in list if it has too few.
    pub fn load(file: Option<&Path>, keyword_dirs: Vec<PathBuf>) -> Catalog {
        let mut catalog = Catalog { keyword_dirs, ..Catalog::default() };
        if let Some(text) = file.and_then(|file| std::fs::read_to_string(file).ok()) {
            catalog.read_test_file(&text);
        }
        if catalog.entries.len() < 50 {
            for (glyph, name, category) in FALLBACK {
                catalog.add(glyph, name, category);
            }
        }
        catalog
    }

    fn add(&mut self, glyph: &str, name: &str, category: &'static str) {
        if glyph.is_empty() || self.entries.iter().any(|entry| entry.glyph == glyph) {
            return;
        }
        self.entries.push(Entry { glyph: glyph.into(), name: name.into(), category });
    }

    fn read_test_file(&mut self, text: &str) {
        let mut seen = std::collections::HashSet::new();
        // Unicode's groups sort better than names ("flag: Germany" has "man"
        // in it); the Qt version's sorting by name is kept for lines
        // without a group.
        let mut group: Option<&'static str> = None;
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix("# group:") {
                group = match name.trim() {
                    "Smileys & Emotion" => Some("Smileys"),
                    "People & Body" | "Component" => Some("People"),
                    "Animals & Nature" => Some("Nature"),
                    "Food & Drink" => Some("Food"),
                    "Travel & Places" => Some("Travel"),
                    "Activities" => Some("Activities"),
                    "Flags" => Some("Flags"),
                    _ => Some("Symbols"),
                };
                continue;
            }
            if line.is_empty() || line.starts_with('#') || !line.contains("; fully-qualified") {
                continue;
            }
            let (Some(semi), Some(hash)) = (line.find(';'), line.find('#')) else { continue };
            if semi == 0 || hash <= semi {
                continue;
            }
            let glyph: Option<String> =
                line[..semi].split_whitespace().map(|part| u32::from_str_radix(part, 16).ok().and_then(char::from_u32)).collect();
            let Some(glyph) = glyph else { continue };
            // "😀 E1.0 grinning face": the glyph, the version, the name.
            let annotation = line[hash + 1..].trim();
            let mut parts = annotation.splitn(3, char::is_whitespace);
            let name = match (parts.next(), parts.next(), parts.next()) {
                (Some(_), Some(version), Some(name)) if version.starts_with('E') => name.trim(),
                _ => annotation,
            };
            let (key, tones) = tone_free(&glyph);
            if !tones.is_empty() {
                // One tone throughout: a long-press choice of the base;
                // mixed tones (two people) are left out of the picker.
                if tones.iter().all(|tone| *tone == tones[0]) {
                    self.tones.entry(key).or_default().push(glyph);
                }
                continue;
            }
            if seen.insert(glyph.clone()) {
                self.entries.push(Entry { glyph, name: name.to_string(), category: group.unwrap_or_else(|| category_for_name(name)) });
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The tabs: "Recent" once something was used, the categories that have
    /// emoji, the text faces.
    pub fn categories(&self) -> Vec<&'static str> {
        let mut result = Vec::new();
        if !self.recent.is_empty() {
            result.push(RECENT);
        }
        for category in ORDER {
            if category == ALL || self.entries.iter().any(|entry| entry.category == category) {
                result.push(category);
            }
        }
        result.push(EMOTICONS);
        result
    }

    /// The skin tones of an emoji (light to dark); empty if it has none.
    pub fn skin_tones(&self, glyph: &str) -> &[String] {
        self.tones.get(&tone_free(glyph).0).map_or(&[], Vec::as_slice)
    }

    pub fn recent(&self) -> &[String] {
        &self.recent
    }

    pub fn set_recent(&mut self, recent: Vec<String>) {
        self.recent = recent;
        self.recent.truncate(RECENT_MAX);
    }

    /// An emoji was typed: it goes to the front of the recent ones.
    pub fn note_used(&mut self, glyph: &str) {
        if glyph.is_empty() {
            return;
        }
        self.recent.retain(|have| have != glyph);
        self.recent.insert(0, glyph.to_string());
        self.recent.truncate(RECENT_MAX);
    }

    /// The fast-access row: recent emoji, filled up with frequent ones.
    pub fn row(&self) -> Vec<String> {
        let mut row: Vec<String> = self.recent.iter().take(10).cloned().collect();
        for emoji in FREQUENT {
            if row.len() >= 10 {
                break;
            }
            if !row.iter().any(|have| have == emoji) {
                row.push(emoji.to_string());
            }
        }
        row
    }

    /// The keyboard's language: its keywords are used besides English.
    pub fn set_keyword_language(&mut self, code: &str) {
        if code != self.keyword_language {
            self.keyword_language = code.to_string();
            *self.language.borrow_mut() = None; // one extra language in memory
        }
    }

    fn read_keywords(&self, code: &str) -> Keywords {
        let mut keywords = Keywords::default();
        let Some(text) = self.keyword_dirs.iter().find_map(|dir| std::fs::read_to_string(dir.join(format!("{code}.tsv"))).ok()) else {
            return keywords;
        };
        for line in text.lines() {
            if let Some((glyph, list)) = line.split_once('\t').filter(|(glyph, _)| !glyph.is_empty()) {
                keywords.by_glyph.insert(glyph.to_string(), list.to_string());
            }
        }
        // An emoji's name first ("pizza" is 🍕, not the brown mushroom that
        // lists it among its keywords), then the other keywords in catalog
        // order. The Qt version takes the first in catalog order only.
        for names_only in [true, false] {
            for entry in &self.entries {
                let Some(list) = keywords.by_glyph.get(&without_selector(&entry.glyph)) else { continue };
                let words = list.split('|').take(if names_only { 1 } else { usize::MAX });
                for keyword in words.map(|keyword| keyword.trim().to_lowercase()).filter(|keyword| !keyword.is_empty()) {
                    keywords.exact.entry(keyword).or_insert_with(|| entry.glyph.clone());
                }
            }
        }
        keywords
    }

    fn ensure_keywords(&self) {
        if self.english.borrow().is_none() {
            *self.english.borrow_mut() = Some(self.read_keywords("en"));
        }
        let code = self.keyword_language.as_str();
        if self.language.borrow().is_none() && !code.is_empty() && code != "en" {
            *self.language.borrow_mut() = Some(self.read_keywords(code));
        }
    }

    /// The emoji whose keyword is exactly `word` (keyboard language first,
    /// then English): "pizza" -> 🍕. None for shorter than two letters.
    pub fn emoji_for_word(&self, word: &str) -> Option<String> {
        let word = word.trim().to_lowercase();
        if word.chars().count() < 2 {
            return None;
        }
        self.ensure_keywords();
        let find = |keywords: &RefCell<Option<Keywords>>| keywords.borrow().as_ref().and_then(|k| k.exact.get(&word).cloned());
        find(&self.language).or_else(|| find(&self.english))
    }

    /// The emoji of a category ("All" for every one), those matching `query`
    /// first by how well (a keyword equal to it, starting with it, containing
    /// it), at most `limit`.
    pub fn glyphs(&self, category: &str, query: &str, limit: usize) -> Vec<String> {
        let q = query.trim().to_lowercase();
        let category = if category.is_empty() { ALL } else { category };
        if category == RECENT && q.is_empty() {
            return self.recent.iter().take(limit).cloned().collect();
        }
        if category == EMOTICONS {
            let faces = EMOTICONS_LIST.iter().filter(|face| q.is_empty() || face.to_lowercase().contains(&q));
            return faces.take(limit).map(|face| face.to_string()).collect();
        }
        if !q.is_empty() {
            self.ensure_keywords();
        }
        let english = self.english.borrow();
        let language = self.language.borrow();
        let (mut exact, mut strong, mut weak) = (Vec::new(), Vec::new(), Vec::new());
        for entry in &self.entries {
            if category != ALL && entry.category != category {
                continue;
            }
            if q.is_empty() {
                strong.push(entry.glyph.clone());
            } else {
                let key = without_selector(&entry.glyph);
                let name = entry.name.to_lowercase();
                let by_name = if name.starts_with(&q) {
                    2
                } else if name.contains(&q) {
                    1
                } else {
                    0
                };
                let words =
                    |keywords: &Option<Keywords>| keywords.as_ref().and_then(|k| k.by_glyph.get(&key)).map_or(0, |list| matches(list, &q));
                match by_name.max(words(&english)).max(words(&language)) {
                    3 => exact.push(entry.glyph.clone()),
                    2 => strong.push(entry.glyph.clone()),
                    1 => weak.push(entry.glyph.clone()),
                    _ if entry.glyph.contains(&q) => weak.push(entry.glyph.clone()),
                    _ => {}
                }
            }
            if exact.len() >= limit {
                break;
            }
        }
        exact.extend(strong);
        exact.extend(weak);
        exact.truncate(limit);
        exact
    }
}

/// 3: a keyword equals the query, 2: one starts with it, 1: one contains it.
fn matches(keywords: &str, query: &str) -> u8 {
    let mut best = 0;
    for keyword in keywords.split('|') {
        if keyword == query {
            return 3;
        }
        if keyword.starts_with(query) {
            best = best.max(2);
        } else if keyword.contains(query) {
            best = best.max(1);
        }
    }
    best
}

/// Whether a text is one emoji or a row of them, to be drawn in colour (not a
/// text face, not a letter).
pub fn is_emoji(text: &str) -> bool {
    let mut any = false;
    for c in text.chars() {
        let u = c as u32;
        let pictograph = (0x1F000..=0x1FAFF).contains(&u) || (0x2600..=0x27BF).contains(&u) || (0x2B00..=0x2BFF).contains(&u);
        let joiner = matches!(u, 0x200D | 0xFE0F | 0x20E3 | 0xE0020..=0xE007F);
        let other = matches!(u, 0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21AA | 0x231A..=0x23FF | 0x25AA..=0x25FE | 0x2934 | 0x2935 | 0x3030 | 0x303D | 0x3297 | 0x3299);
        // A keycap: a digit, # or * with U+20E3.
        let keycap_base = (c.is_ascii_digit() || c == '#' || c == '*') && text.contains('\u{20E3}');
        if pictograph || other {
            any = true;
        } else if !(joiner || keycap_base) {
            return false;
        }
    }
    any || text.contains('\u{20E3}')
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST: &str = "\
# group: Smileys & Emotion
1F600                                                  ; fully-qualified     # 😀 E1.0 grinning face
2764 FE0F                                              ; fully-qualified     # ❤️ E0.6 red heart
2764                                                   ; unqualified         # ❤ E0.6 red heart
# group: People & Body
1F44D                                                  ; fully-qualified     # 👍 E0.6 thumbs up
1F44D 1F3FB                                            ; fully-qualified     # 👍🏻 E1.0 thumbs up: light skin tone
1F44D 1F3FF                                            ; fully-qualified     # 👍🏿 E1.0 thumbs up: dark skin tone
1F9D1 1F3FB 200D 1F91D 200D 1F9D1 1F3FF                ; fully-qualified     # 🧑🏻‍🤝‍🧑🏿 E12.1 people holding hands: light skin tone, dark skin tone
# group: Food & Drink
1F344 200D 1F7EB                                       ; fully-qualified     # 🍄‍🟫 E15.1 brown mushroom
1F355                                                  ; fully-qualified     # 🍕 E0.6 pizza
# group: Flags
1F1E9 1F1EA                                            ; fully-qualified     # 🇩🇪 E2.0 flag: Germany
";

    fn data() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/emoji")
    }

    fn catalog() -> Catalog {
        let dir = std::env::temp_dir().join(format!("tastra-emoji-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("emoji-test.txt");
        // Enough lines that the built-in list is not added.
        let mut text = TEST.to_string() + "# group: Objects\n";
        for n in 0..60 {
            text += &format!("{:X} ; fully-qualified # x E1.0 symbol {n}\n", 0x1F300 + n);
        }
        text += "1F4F1 ; fully-qualified # 📱 E0.6 mobile phone\n";
        std::fs::write(&file, text).unwrap();
        Catalog::load(Some(&file), vec![data()])
    }

    #[test]
    fn reads_the_unicode_list() {
        let c = catalog();
        assert_eq!(c.len(), 6 + 60 + 1);
        assert_eq!(c.glyphs("Symbols", "", 100).last().map(String::as_str), Some("📱"), "objects among the symbols");
        let all = c.glyphs(ALL, "", 5);
        assert_eq!(all, ["😀", "❤️", "👍", "🍄‍🟫", "🍕"]);
        assert_eq!(c.skin_tones("👍"), ["👍🏻", "👍🏿"]);
        assert!(c.skin_tones("😀").is_empty());
        assert_eq!(c.glyphs("Flags", "", 10), ["🇩🇪"]);
        assert_eq!(c.categories(), ["All", "Smileys", "People", "Food", "Symbols", "Flags", ":-)"]);
    }

    #[test]
    fn recent_and_the_row() {
        let mut c = catalog();
        assert_eq!(c.row()[..2], ["😂", "❤️"]);
        c.note_used("🍕");
        c.note_used("👍");
        c.note_used("🍕");
        assert_eq!(c.recent(), ["🍕", "👍"]);
        assert_eq!(c.categories()[0], RECENT);
        assert_eq!(c.row()[..3], ["🍕", "👍", "😂"]);
        assert_eq!(c.row().len(), 10);
    }

    #[test]
    fn keywords_search_and_suggest() {
        let mut c = catalog();
        assert_eq!(c.emoji_for_word("Pizza").as_deref(), Some("🍕"), "its name, not a keyword of the mushroom before it");
        assert_eq!(c.emoji_for_word("toppings").as_deref(), Some("🍄‍🟫"));
        assert_eq!(c.emoji_for_word("p"), None);
        c.set_keyword_language("ru");
        assert_eq!(c.emoji_for_word("пицца").as_deref(), Some("🍕"));
        assert_eq!(c.emoji_for_word("pizza").as_deref(), Some("🍕"), "English as well");
        assert_eq!(c.glyphs(ALL, "pizz", 10), ["🍄‍🟫", "🍕"]);
        assert_eq!(c.glyphs(ALL, "сердце", 10)[0], "❤️");
        assert_eq!(c.glyphs(EMOTICONS, "", 3), [":-)", ";-)", ":-D"]);
    }

    #[test]
    fn falls_back_to_the_built_in_list() {
        let c = Catalog::load(None, Vec::new());
        assert_eq!(c.len(), FALLBACK.len());
        assert_eq!(c.emoji_for_word("pizza"), None, "no keyword files");
    }

    #[test]
    fn what_is_an_emoji() {
        for yes in ["😀", "❤️", "👍🏻", "🇩🇪", "1️⃣", "🧑🏻‍🤝‍🧑🏿", "✋", "⚙"] {
            assert!(is_emoji(yes), "{yes}");
        }
        for no in ["a", ":-)", "¯\\_(ツ)_/¯", "1", "", "пицца 🍕"] {
            assert!(!is_emoji(no), "{no}");
        }
    }
}
