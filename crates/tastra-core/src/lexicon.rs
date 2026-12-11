// SPDX-License-Identifier: GPL-3.0-or-later

//! What the keyboard knows about words, for one language at a time (port of
//! `locallexicon.cpp`).
//!
//! * Whether something is a word comes from libhunspell, which understands
//!   affix rules, so inflected forms (wants, делаешь, gehst) are words.
//! * Completions and the sureness of a correction come from the bundled
//!   frequency list; next words from the bundled word pairs and, first,
//!   from what the user typed.
//! * Only the active language is in memory. It loads on another thread;
//!   until then the built-in core words and learned words still work.

mod data;
mod store;

use std::cell::{Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::glide::{self, Point};
pub use data::Paths;
use data::{Data, WordHashes};

/// An unknown word becomes the user's own after this many uses, so one
/// accidental typo is never legitimised (Gboard / LatinIME).
pub const PROMOTION_COUNT: u32 = 3;
/// Learned words and word pairs kept per language, as in LatinIME's user
/// history: at 1.2 times this many, the rarest are dropped down to it.
pub const MAX_LEARNED_WORDS: usize = 10000;
pub const MAX_LEARNED_PAIRS: usize = 30000;

const CORE_EN: &str = "a about after all also and are as at be because but can do for from good have hello here how i if in is it \
                       just know like me more my need no not now of on one or please so thank that the there this time to today \
                       want was we what when where will with yes you your";
const CORE_DE: &str = "aber alle auch auf aus bei bin bitte danke das dein der die du ein eine für gut hallo haben heute hier ich \
                       ist ja kann machen mein mit morgen nicht noch oder schon sehr sein sie so und uns was wenn wie wir wo \
                       wollen zeit zu";
const CORE_UK: &str = "але без буде бути вам вас вже він вона вони все гарно де для добре дякую є зараз і його коли може можна ми \
                       мене на нам не ні потрібно привіт про так тебе тепер ти тут у хочу це цей час що як я який якщо";
const CORE_RU: &str = "а без будет быть вам вас всё вы где да для добро есть ещё здесь и как когда может можно мы мне на нам не \
                       нет но он она они очень по пока потом привет про сейчас спасибо так тебя ты у хочу что это я если";

// Only strings that are never valid words: without a dictionary they are the
// sole autocorrections, so they must be unambiguous.
const TYPOS_EN: &[(&str, &str)] = &[
    ("teh", "the"),
    ("hte", "the"),
    ("adn", "and"),
    ("taht", "that"),
    ("waht", "what"),
    ("thier", "their"),
    ("recieve", "receive"),
    ("becuase", "because"),
    ("wiht", "with"),
    ("thsi", "this"),
];
const TYPOS_DE: &[(&str, &str)] =
    &[("dsa", "das"), ("udn", "und"), ("nciht", "nicht"), ("ncith", "nicht"), ("hlalo", "hallo"), ("danek", "danke"), ("iwe", "wie")];
const TYPOS_UK: &[(&str, &str)] = &[("првиіт", "привіт"), ("дяукю", "дякую"), ("щоо", "що"), ("якщко", "якщо")];
const TYPOS_RU: &[(&str, &str)] =
    &[("првиет", "привет"), ("пирвет", "привет"), ("спаисбо", "спасибо"), ("сапсибо", "спасибо"), ("сейчса", "сейчас"), ("очнеь", "очень")];

/// What the lexicon needs to know of a language.
struct Language {
    code: &'static str,
    /// Letters corrections may use.
    alphabet: &'static str,
    /// Hunspell names, best first.
    dictionaries: &'static [&'static str],
    /// Single letters that are words of their own.
    one_letter_words: &'static str,
    /// Accented letters per base letter ("aáà eé"), as Gboard offers them
    /// on a long press.
    accents: &'static str,
    /// Words with an inner apostrophe (don't, п'ять, c'est, zo'n).
    apostrophes: bool,
    core: &'static str,
    typos: &'static [(&'static str, &'static str)],
}

// The languages added in 0.7.19 have no core list of their own: their
// frequency list and dictionary are the words (and never English ones).
const LANGUAGES: [Language; 10] = [
    Language {
        code: "en",
        alphabet: "abcdefghijklmnopqrstuvwxyz",
        dictionaries: &["en_US", "en_GB"],
        one_letter_words: "ai",
        accents: "",
        apostrophes: true,
        core: CORE_EN,
        typos: TYPOS_EN,
    },
    Language {
        code: "de",
        alphabet: "abcdefghijklmnopqrstuvwxyzäöüß",
        dictionaries: &["de_DE", "de_DE_frami", "de_AT", "de_CH"],
        one_letter_words: "",
        accents: "aä oö uü sß",
        apostrophes: false,
        core: CORE_DE,
        typos: TYPOS_DE,
    },
    Language {
        code: "uk",
        alphabet: "абвгґдеєжзиіїйклмнопрстуфхцчшщьюя'",
        dictionaries: &["uk_UA"],
        one_letter_words: "авзійоуяє",
        accents: "гґ",
        apostrophes: true,
        core: CORE_UK,
        typos: TYPOS_UK,
    },
    Language {
        code: "ru",
        alphabet: "абвгдеёжзийклмнопрстуфхцчшщъыьэюя",
        dictionaries: &["ru_RU"],
        one_letter_words: "авикосуя",
        accents: "её",
        apostrophes: false,
        core: CORE_RU,
        typos: TYPOS_RU,
    },
    Language {
        code: "es",
        alphabet: "abcdefghijklmnopqrstuvwxyzñáéíóúü",
        dictionaries: &["es_ES", "es_MX", "es_AR", "es_CO", "es_US", "es_ANY"],
        one_letter_words: "aeouy",
        accents: "aáàäâ eéèëê iíïìî oóòöô uúüùû nñ cç",
        apostrophes: false,
        core: "",
        typos: &[],
    },
    Language {
        code: "fr",
        alphabet: "abcdefghijklmnopqrstuvwxyzàâæçéèêëîïôœùûüÿ'",
        dictionaries: &["fr_FR", "fr", "fr-classique", "fr_CA", "fr_BE", "fr_CH"],
        one_letter_words: "aày",
        // Without the ligatures æ and œ: they stand for two letters ("coeur").
        accents: "aàâáä eéèêë iîïí oôö uùûü cç yÿ",
        apostrophes: true,
        core: "",
        typos: &[],
    },
    Language {
        code: "it",
        alphabet: "abcdefghijklmnopqrstuvwxyzàèéìíòóùú'",
        dictionaries: &["it_IT", "it_CH"],
        one_letter_words: "aeèio",
        accents: "aàá eèé iìí oòó uùú",
        apostrophes: true,
        core: "",
        typos: &[],
    },
    Language {
        code: "pt",
        alphabet: "abcdefghijklmnopqrstuvwxyzáâãàçéêíóôõú",
        dictionaries: &["pt_BR", "pt_PT"],
        one_letter_words: "aeoàé",
        accents: "aáãàâ eéê ií oóõô uúü cç",
        apostrophes: false,
        core: "",
        typos: &[],
    },
    Language {
        code: "pl",
        alphabet: "aąbcćdeęfghijklłmnńoópqrsśtuvwxyzźż",
        dictionaries: &["pl_PL"],
        one_letter_words: "aiouwz",
        accents: "aą cć eę lł nń oó sś zżź",
        apostrophes: false,
        core: "",
        typos: &[],
    },
    Language {
        code: "nl",
        alphabet: "abcdefghijklmnopqrstuvwxyzéëïöüèáóúíàäâêîôû'",
        dictionaries: &["nl_NL", "nl"],
        one_letter_words: "u",
        accents: "aáäàâ eéëèê iïíìî oóöòô uüúùû",
        apostrophes: true,
        core: "",
        typos: &[],
    },
];

/// An unknown code is treated as English, as in the Qt version.
fn language_info(code: &str) -> &'static Language {
    LANGUAGES.iter().find(|language| language.code == code).unwrap_or(&LANGUAGES[0])
}

pub(crate) fn capitalize_first(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => {
            let mut upper = first.to_uppercase();
            // "ß" has no single capital: left as it is, as Qt does.
            let first = match (upper.next(), upper.next()) {
                (Some(c), None) => c,
                _ => first,
            };
            std::iter::once(first).chain(chars).collect()
        }
        None => String::new(),
    }
}

fn collapsed(word: &str) -> Vec<char> {
    let mut result: Vec<char> = Vec::new();
    for c in word.chars() {
        if result.last() != Some(&c) {
            result.push(c);
        }
    }
    result
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != cb)).min(above + 1).min(row[j] + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

fn is_adjacent_transposition(a: &[char], b: &[char]) -> bool {
    if a.len() != b.len() || a.len() < 2 {
        return false;
    }
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(first) if first + 1 < a.len() => a[first] == b[first + 1] && a[first + 1] == b[first] && a[first + 2..] == b[first + 2..],
        _ => false,
    }
}

fn differs_by_repeated_letter(shorter: &[char], longer: &[char]) -> bool {
    if longer.len() != shorter.len() + 1 {
        return false;
    }
    for i in 0..longer.len() {
        if longer[..i] == shorter[..i] && longer[i + 1..] == shorter[i..] {
            return (i > 0 && longer[i - 1] == longer[i]) || (i + 1 < longer.len() && longer[i + 1] == longer[i]);
        }
    }
    false
}

/// An accented Latin letter without its accent.
fn bare_letter(c: char) -> Option<char> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'å' | 'ą' => 'a',
        'ç' | 'ć' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ę' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' | 'ń' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' => 'o',
        'ù' | 'ú' | 'û' => 'u',
        'ý' | 'ÿ' => 'y',
        'ś' => 's',
        'ź' | 'ż' => 'z',
        _ => return None,
    })
}

/// What an accented spelling looks like typed without accents, both ways a
/// German writes it: "über" -> "uber" and "ueber", "Straße" -> "strasse".
fn unaccented_spellings(word: &str) -> Vec<String> {
    let (mut plain, mut digraph) = (String::new(), String::new());
    for c in word.chars() {
        let (p, d) = match c {
            'ä' => ("a", "ae"),
            'ö' => ("o", "oe"),
            'ü' => ("u", "ue"),
            'ß' => ("ss", "ss"),
            'ё' => ("е", "е"),
            'ґ' => ("г", "г"),
            'ł' => ("l", "l"),
            'ø' => ("o", "o"),
            'æ' => ("ae", "ae"),
            'œ' => ("oe", "oe"),
            _ => {
                let bare = bare_letter(c).unwrap_or(c);
                plain.push(bare);
                digraph.push(bare);
                continue;
            }
        };
        plain.push_str(p);
        digraph.push_str(d);
    }
    let mut forms = vec![plain];
    if digraph != forms[0] {
        forms.push(digraph);
    }
    // "ß" is also typed as a single "s" ("gros").
    if word.contains('ß') {
        forms.push(word.replace('ß', "s"));
    }
    forms
}

fn is_accent_variant(typed: &str, candidate: &str) -> bool {
    if candidate == typed {
        return false;
    }
    let typed_forms = unaccented_spellings(typed);
    unaccented_spellings(candidate).iter().any(|form| form == typed || typed_forms.contains(form))
}

fn string(chars: &[char]) -> String {
    chars.iter().collect()
}

/// LatinIME's error model: an omitted apostrophe ("dont") is an intentional
/// omission and nearly free, a base letter for its accented form ("uber",
/// "ueber", "strasse") almost free.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Edit {
    Other,
    RepeatedLetter,
    Transposition,
    /// A slip to the next key, at this letter.
    NeighbourKey(usize),
    Apostrophe,
    Accent,
    NeighbourKeys,
    Split,
}

struct Candidate {
    word: String,
    score: i32,
    edit: Edit,
}

#[derive(Default)]
struct Foreign {
    sets: HashMap<String, WordHashes>,
    loading: HashSet<String>,
}

pub struct Lexicon {
    language: &'static Language,
    paths: Paths,
    companions: Vec<String>,
    load_started: bool,
    pending: RefCell<Option<Receiver<Box<Data>>>>,
    data: RefCell<Option<Box<Data>>>,
    core: Vec<&'static str>,
    core_set: HashSet<&'static str>,
    typos: HashMap<&'static str, &'static str>,
    personal: HashMap<String, u32>,
    /// previous word -> next word -> how often.
    pairs: HashMap<String, HashMap<String, u32>>,
    unsaved: u32,
    block_offensive: bool,
    offensive: HashSet<String>,
    forgotten: HashSet<String>,
    /// Key centres in key widths (x) and rows (y).
    key_centres: HashMap<char, Point>,
    /// Where each letter of the current word was touched, relative to the
    /// key centre in key sizes (x right, y down; (0,0) = centre / unknown).
    touch_offsets: Vec<Point>,
    /// lowercase -> as entered.
    user_words: HashMap<String, String>,
    /// From the user's dictionary file (all languages).
    file_words: HashMap<String, String>,
    /// Other languages' word lists, read in the background on first use.
    foreign: Arc<Mutex<Foreign>>,
    writer: store::Writer,
}

impl Default for Lexicon {
    /// Knows the built-in words only and keeps what it learns in memory.
    fn default() -> Self {
        Lexicon::new(Paths::default())
    }
}

impl Drop for Lexicon {
    fn drop(&mut self) {
        self.flush_learning();
    }
}

impl Lexicon {
    pub fn new(paths: Paths) -> Lexicon {
        let mut lexicon = Lexicon {
            language: &LANGUAGES[0],
            paths,
            companions: Vec::new(),
            load_started: false,
            pending: RefCell::new(None),
            data: RefCell::new(None),
            core: Vec::new(),
            core_set: HashSet::new(),
            typos: HashMap::new(),
            personal: HashMap::new(),
            pairs: HashMap::new(),
            unsaved: 0,
            block_offensive: true,
            offensive: HashSet::new(),
            forgotten: HashSet::new(),
            key_centres: HashMap::new(),
            touch_offsets: Vec::new(),
            user_words: HashMap::new(),
            file_words: HashMap::new(),
            foreign: Arc::default(),
            writer: store::Writer::default(),
        };
        lexicon.core = lexicon.language.core.split_whitespace().collect();
        lexicon.core_set = lexicon.core.iter().copied().collect();
        lexicon.typos = lexicon.language.typos.iter().copied().collect();
        lexicon
    }

    /// Nothing is read before the first call: until then (and without
    /// `Paths`) the lexicon knows the built-in words and what it is taught.
    pub fn set_language(&mut self, code: &str) {
        let language = language_info(code);
        let in_memory = self.paths.dictionaries.is_empty() && self.paths.frequency.is_empty() && self.paths.learning.is_none();
        if language.code == self.language.code && (self.load_started || in_memory) {
            return;
        }
        self.flush_learning();
        self.language = language;
        self.core = language.core.split_whitespace().collect();
        self.core_set = self.core.iter().copied().collect();
        self.typos = language.typos.iter().copied().collect();
        self.load_learning();
        self.offensive = self.paths.block_list(language.code).unwrap_or_default().lines().map(|line| line.trim().to_string()).collect();
        self.start_loading();
    }

    pub fn language(&self) -> &str {
        self.language.code
    }

    fn start_loading(&mut self) {
        self.load_started = true;
        // Release the previous language right away: one dictionary in memory.
        *self.data.get_mut() = None;
        *self.pending.get_mut() = None;
        if self.paths.dictionaries.is_empty() && self.paths.frequency.is_empty() {
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let (language, paths) = (self.language, self.paths.clone());
        std::thread::spawn(move || {
            let data = Box::new(data::load(language.code, language.dictionaries, &paths));
            // The load's temporaries are freed by now; hand the pages back
            // here, off the typing thread.
            release_freed_memory();
            let _ = sender.send(data);
        });
        *self.pending.get_mut() = Some(receiver);
    }

    fn adopt(&self, loaded: Box<Data>) {
        if loaded.language == self.language.code {
            *self.data.borrow_mut() = Some(loaded);
        }
    }

    /// The language's data once it has loaded. Every public method takes it
    /// here once and hands it down, so that nothing looks while it changes.
    fn data(&self) -> Ref<'_, Option<Box<Data>>> {
        let mut pending = self.pending.borrow_mut();
        if let Some(receiver) = pending.as_ref() {
            match receiver.try_recv() {
                Ok(loaded) => {
                    *pending = None;
                    self.adopt(loaded);
                }
                Err(TryRecvError::Disconnected) => *pending = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        self.data.borrow()
    }

    /// Waits for the language to load (forever without a timeout).
    pub fn wait_for_dictionary(&self, timeout: Option<Duration>) -> bool {
        let Some(receiver) = self.pending.borrow_mut().take() else { return true };
        let loaded = match timeout {
            Some(timeout) => receiver.recv_timeout(timeout).map_err(|_| ()),
            None => receiver.recv().map_err(|_| ()),
        };
        match loaded {
            Ok(loaded) => self.adopt(loaded),
            Err(()) if timeout.is_some() => {
                *self.pending.borrow_mut() = Some(receiver);
                return false;
            }
            Err(()) => {}
        }
        true
    }

    pub fn has_system_dictionary(&self) -> bool {
        self.data().as_ref().is_some_and(|data| data.speller.is_some())
    }

    pub fn dictionary_size(&self) -> usize {
        self.core.len() + self.data().as_ref().map_or(0, |data| data.stems.len())
    }

    pub fn set_block_offensive(&mut self, enabled: bool) {
        self.block_offensive = enabled;
    }

    /// Rows of the on-screen layout. Like LatinIME's ProximityInfo, a typo on
    /// a neighbouring key is a cheaper (more likely) error than a distant one.
    pub fn set_keyboard_rows(&mut self, rows: &[&str]) {
        // Key centres in key widths: the first two rows span the full width,
        // the third sits between Shift and Backspace.
        self.key_centres.clear();
        for (r, row) in rows.iter().enumerate() {
            let letters: Vec<char> = row.to_lowercase().chars().collect();
            let n = letters.len() as f64;
            for (i, letter) in letters.into_iter().enumerate() {
                let x = if r < 2 { (i as f64 + 0.5) * (10.0 / n) } else { 1.25 + (i as f64 + 0.5) * (7.5 / n) };
                self.key_centres.insert(letter, (x, r as f64));
            }
        }
    }

    pub fn set_touch_offsets(&mut self, offsets: &[Point]) {
        self.touch_offsets = offsets.to_vec();
    }

    /// A slip to a neighbouring key is likelier when the finger landed near
    /// the edge facing that key (LatinIME scores by the distance from the
    /// touch point to key centres). 100 without touch data, 0..200 with it.
    fn neighbour_bonus(&self, typed: char, intended: char, index: usize) -> i32 {
        let (Some(touch), Some(from), Some(to)) =
            (self.touch_offsets.get(index), self.key_centres.get(&typed), self.key_centres.get(&intended))
        else {
            return 100;
        };
        let direction = (to.0 - from.0, to.1 - from.1);
        let length = direction.0.hypot(direction.1);
        if length <= 0.0 {
            return 100;
        }
        let towards = ((touch.0 * direction.0 + touch.1 * direction.1) / length).clamp(-0.5, 0.5);
        (100.0 + 200.0 * towards) as i32
    }

    fn neighbours(&self, a: char, b: char) -> bool {
        match (self.key_centres.get(&a), self.key_centres.get(&b)) {
            (Some(pa), Some(pb)) => (pa.0 - pb.0).powi(2) + (pa.1 - pb.1).powi(2) <= 1.5 * 1.5,
            _ => false,
        }
    }

    /// "You," -> "you": the word as the lexicon keeps it.
    pub fn normalize(word: &str) -> String {
        word.trim().to_lowercase().trim_matches(|c: char| !c.is_alphabetic()).to_string()
    }

    fn is_core(&self, word: &str) -> bool {
        self.core_set.contains(word)
    }

    fn personal_count(&self, word: &str) -> u32 {
        self.personal.get(word).copied().unwrap_or(0)
    }

    fn is_user_word(&self, word: &str) -> bool {
        self.user_words.contains_key(word) || self.file_words.contains_key(word) || self.personal_count(word) >= PROMOTION_COUNT
    }

    /// Known without Hunspell (frequency list, stems, user and core words).
    fn known_cheaply(&self, data: Option<&Data>, word: &str) -> bool {
        if word.is_empty() {
            return false;
        }
        self.is_user_word(word)
            || self.is_core(word)
            || data.is_some_and(|data| data.freq.find(word).is_some() || data.stems.find(word).is_some())
    }

    fn is_valid_word(&self, data: Option<&Data>, word: &str) -> bool {
        // Hunspell is case-sensitive: German nouns and names are stored
        // capitalized, so a lowercase "haus" is still a real word.
        self.known_cheaply(data, word) || data.is_some_and(|data| data.spell(word) || data.spell(&capitalize_first(word)))
    }

    pub fn has_word(&self, word: &str) -> bool {
        self.is_valid_word(self.data().as_deref(), &Self::normalize(word))
    }

    pub fn has_word_cheaply(&self, word: &str) -> bool {
        self.known_cheaply(self.data().as_deref(), &Self::normalize(word))
    }

    /// A word of the frequency list that the Hunspell dictionary lacks.
    pub fn listed_but_not_in_dictionary(&self, word: &str) -> bool {
        self.data().as_ref().is_some_and(|data| data.is_listed_only(&Self::normalize(word)))
    }

    fn suggestible(&self, word: &str) -> bool {
        !self.forgotten.contains(word) && !(self.block_offensive && self.offensive.contains(word))
    }

    fn rank(&self, data: Option<&Data>, word: &str) -> u32 {
        data.map_or(0, |data| data.rank(word))
    }

    /// English words that only exist capitalized ("i" -> "I", "monday").
    fn english_capital_form(&self, data: Option<&Data>, typed: &str) -> Option<String> {
        if self.language.code != "en" || typed.is_empty() {
            return None;
        }
        // Hunspell's en_US also accepts a lowercase "i" (the letter); as a
        // word it is always "I" (AOSP's English dictionary: "i" is
        // not_a_word with the shortcut "I").
        if typed == "i" {
            return Some("I".to_string());
        }
        let data = data.filter(|data| data.speller.is_some())?;
        if data.spell(typed) {
            return None;
        }
        Some(capitalize_first(typed)).filter(|capital| data.spell(capital))
    }

    /// The spelling the user or the dictionary uses (capital for "I'm",
    /// German nouns).
    fn dictionary_form(&self, data: Option<&Data>, word: &str) -> String {
        if let Some((first, second)) = word.split_once(' ') {
            // "i like" -> "I like"
            return format!("{} {}", self.form(data, first), self.form(data, second));
        }
        if let Some(own) = self.user_words.get(word).or_else(|| self.file_words.get(word)) {
            return own.clone();
        }
        let Some(data) = data else { return word.to_string() };
        let capital = if let Some(i) = data.freq.find(word) {
            data.freq.capital(i)
        } else if let Some(i) = data.stems.find(word) {
            data.stems.capital(i)
        } else {
            data.speller.is_some() && !data.spell(word) && data.spell(&capitalize_first(word))
        };
        if capital {
            capitalize_first(word)
        } else {
            word.to_string()
        }
    }

    fn form(&self, data: Option<&Data>, word: &str) -> String {
        self.english_capital_form(data, word).unwrap_or_else(|| self.dictionary_form(data, word))
    }

    fn pair_count(&self, previous: &str, word: &str) -> u32 {
        self.pairs.get(previous).and_then(|next| next.get(word)).copied().unwrap_or(0)
    }

    fn prior_score(&self, data: Option<&Data>, candidate: &str, previous: &str) -> i32 {
        let mut score = 0;
        if self.user_words.contains_key(candidate) || self.file_words.contains_key(candidate) {
            score += 400;
        }
        // The small built-in core list is only a prior when no frequency data exists.
        if self.is_core(candidate) && data.is_none_or(|data| data.freq.is_empty()) {
            score += 150;
        }
        let rank = self.rank(data, candidate);
        if rank > 0 {
            // 360 for the most common word, falling logarithmically to 0 at 50k.
            score += ((360.0 * (1.0 - f64::from(rank).ln() / 50001f64.ln())) as i32).max(0);
        }
        let personal = self.personal_count(candidate) as i32;
        if personal > 0 {
            // Personal use outweighs the core list after a few repetitions.
            score += (100 + personal * 40).min(450);
            if !previous.is_empty() {
                score += (self.pair_count(previous, candidate) as i32 * 60).min(600);
            }
        }
        // The bundled pairs: "i hvae" -> "have", glides after "thank" ->
        // "you". Measured on held-out text of the corpora (typos from noisy
        // taps, human-like glides; en/de/ru/uk): 30 per doubling lifted
        // glides from 88.4 to 89.7 % and left autocorrect even (76.5 ->
        // 76.8 % right, 0.65 -> 0.72 % wrong); 60 and 100 added wrong
        // corrections.
        if let (false, Some(data)) = (previous.is_empty(), data.filter(|data| data.has_pairs())) {
            let n = data.pair_count(previous, candidate);
            if n > 0 {
                score += ((30.0 * (1.0 + f64::from(n)).log2()) as i32).min(300);
            }
        }
        score
    }

    fn apostrophe_variants(&self, typed: &[char]) -> Vec<String> {
        // English contractions and Ukrainian words such as "п'ять" (LatinIME:
        // intentional omission of an apostrophe or hyphen).
        if !self.language.apostrophes || typed.len() < 2 || typed.contains(&'\'') {
            return Vec::new();
        }
        (1..typed.len()).map(|i| typed[..i].iter().chain(&['\'']).chain(&typed[i..]).collect()).collect()
    }

    fn accents_for(&self, base: char) -> impl Iterator<Item = char> {
        let group = self.language.accents.split(' ').find(|group| group.starts_with(base)).unwrap_or("");
        group.chars().skip(1)
    }

    fn accent_variants(&self, typed: &[char]) -> Vec<String> {
        // One step: a base letter becomes its accented form, a German
        // digraph (ae/oe/ue) its umlaut, "ss" a "ß". Up to two steps
        // ("grusse" -> "grüße").
        let step = |word: &[char]| -> Vec<Vec<char>> {
            let mut out = Vec::new();
            for i in 0..word.len() {
                for accented in self.accents_for(word[i]) {
                    let mut variant = word.to_vec();
                    variant[i] = accented;
                    out.push(variant);
                }
                if self.language.code != "de" || i + 1 >= word.len() {
                    continue;
                }
                let joined = match (word[i], word[i + 1]) {
                    ('s', 's') => 'ß',
                    ('a', 'e') => 'ä',
                    ('o', 'e') => 'ö',
                    ('u', 'e') => 'ü',
                    _ => continue,
                };
                out.push(word[..i].iter().chain(&[joined]).chain(&word[i + 2..]).copied().collect());
            }
            out
        };
        let mut variants: Vec<String> = Vec::new();
        let mut add = |variant: &[char]| {
            let variant = string(variant);
            if !variants.contains(&variant) {
                variants.push(variant);
            }
        };
        for once in step(typed) {
            add(&once);
            for twice in step(&once) {
                add(&twice);
            }
        }
        variants
    }

    fn correction_candidates(&self, data: Option<&Data>, typed_word: &str, previous: &str, full: bool) -> Vec<Candidate> {
        // Variants in order of likelihood (LatinIME-style error model):
        // adjacent transpositions, dropped letters, doubled letters,
        // neighbouring keys, then everything else. The Hunspell budget below
        // is spent on the likely ones first, so long unknown words (German
        // compounds) cannot stall Space.
        let typed: Vec<char> = typed_word.chars().collect();
        let alphabet: Vec<char> = self.language.alphabet.chars().collect();
        let mut ordered: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::with_capacity((typed.len() + 1) * alphabet.len() * 2 + 64);
        seen.insert(typed_word.to_string());
        let mut add = |variant: String| {
            if !seen.contains(&variant) {
                seen.insert(variant.clone());
                ordered.push(variant);
            }
        };
        let with = |at: usize, remove: usize, insert: &[char]| -> String {
            typed[..at].iter().chain(insert).chain(&typed[at + remove..]).collect()
        };
        // The nearly free edits first (LatinIME intentional omission, accents).
        self.apostrophe_variants(&typed).into_iter().for_each(&mut add);
        self.accent_variants(&typed).into_iter().for_each(&mut add);
        for i in 0..typed.len().saturating_sub(1) {
            add(with(i, 2, &[typed[i + 1], typed[i]]));
        }
        for i in 0..typed.len() {
            add(with(i, 1, &[]));
        }
        for (i, &letter) in typed.iter().enumerate() {
            add(with(i, 0, &[letter]));
        }
        for (i, &letter) in typed.iter().enumerate() {
            for &c in alphabet.iter().filter(|&&c| c != letter && self.neighbours(c, letter)) {
                add(with(i, 1, &[c]));
            }
        }
        for (i, &letter) in typed.iter().enumerate() {
            for &c in alphabet.iter().filter(|&&c| c != letter) {
                add(with(i, 1, &[c]));
            }
        }
        for i in 0..=typed.len() {
            for &c in &alphabet {
                add(with(i, 0, &[c]));
            }
        }

        let mut hunspell_budget = 250;
        let capital_nouns = self.language.code == "de";
        let has_frequency_list = data.is_some_and(|data| !data.freq.is_empty());
        let mut result: Vec<Candidate> = Vec::new();
        for variant in &ordered {
            if variant.is_empty() || !self.suggestible(variant) {
                continue;
            }
            let mut valid = self.known_cheaply(data, variant);
            if let (false, true, Some(data)) = (valid, full && hunspell_budget > 0, data.filter(|data| data.speller.is_some())) {
                hunspell_budget -= 1;
                valid = data.spell(variant) || (capital_nouns && data.spell(&capitalize_first(variant)));
            }
            if !valid {
                continue;
            }
            let letters: Vec<char> = variant.chars().collect();
            let edit = if letters.len() == typed.len() + 1 && variant.replace('\'', "") == typed_word {
                Edit::Apostrophe
            } else if is_accent_variant(typed_word, variant) {
                Edit::Accent
            } else if is_adjacent_transposition(&typed, &letters) {
                Edit::Transposition
            } else if differs_by_repeated_letter(&typed, &letters) || differs_by_repeated_letter(&letters, &typed) {
                Edit::RepeatedLetter
            } else if letters.len() == typed.len() {
                match letters.iter().zip(&typed).position(|(a, b)| a != b) {
                    Some(k) if self.neighbours(letters[k], typed[k]) => Edit::NeighbourKey(k),
                    _ => Edit::Other,
                }
            } else {
                Edit::Other
            };
            let mut score = 800 + self.prior_score(data, variant, previous) - letters.len().abs_diff(typed.len()) as i32 * 8;
            // A word the frequency list lacks is rarer than its last entry
            // (its wordfreq rank is beyond 50 000), not as common: "ohers" is
            // "others", not Hunspell's "hoers". Measured on seeded typos of
            // frequent words and of wordfreq words outside the list (en, de,
            // ru, uk): right 80.1 -> 82.3 %, wrong 4.5 -> 3.9 %; typos of the
            // outside words, 3-15 % of what is typed, are corrected wrongly
            // 2.4 -> 3.1 %.
            let ranked_or_own =
                self.rank(data, variant) > 0 || self.is_core(variant) || self.is_user_word(variant) || self.personal_count(variant) > 0;
            if has_frequency_list && !ranked_or_own {
                score -= 70;
            }
            score += match edit {
                Edit::Apostrophe => 260,
                Edit::Accent => 220,
                Edit::Transposition => 150,
                Edit::RepeatedLetter => 100,
                Edit::NeighbourKey(k) => self.neighbour_bonus(typed[k], letters[k], k),
                _ => 0,
            };
            result.push(Candidate { word: variant.clone(), score, edit });
        }
        if let Some(data) = data.filter(|_| has_frequency_list) {
            self.add_neighbour_key_candidates(data, &typed, previous, &seen, &mut result);
            self.add_split_candidates(data, &typed, previous, &mut result);
        }
        result.sort_by(|a, b| b.score.cmp(&a.score).then(a.word.chars().count().cmp(&b.word.chars().count())).then(a.word.cmp(&b.word)));
        result
    }

    /// Words of the frequency list that differ from the typed one only by
    /// two or more neighbouring keys (LatinIME's proximity search).
    fn add_neighbour_key_candidates(
        &self,
        data: &Data,
        typed: &[char],
        previous: &str,
        seen: &HashSet<String>,
        result: &mut Vec<Candidate>,
    ) {
        // Measured on taps with Gaussian noise around the key centres (sigma
        // 0.25 key widths, 3000 frequent words per language, en/de/ru/uk):
        // typos corrected 71.8 -> 93.1 %, wrong 0.83 -> 0.35 %; at sigma
        // 0.35 36 -> 80 %. Each slip after the first costs 260 (a single slip
        // scores 0..200 by where the finger landed). Seeded single-edit
        // typos (no touch data) stay as before: right 82.4 -> 81.9 %, wrong
        // 3.9 -> 4.0 %.
        const EXTRA_SLIP_COST: i32 = 260;
        let n = typed.len();
        let max_slips = match n {
            9.. => 4,
            6.. => 3,
            4.. => 2,
            _ => return,
        };
        if self.key_centres.is_empty() {
            return;
        }
        // The keys each typed letter may have been meant as: itself first,
        // then its neighbours.
        let mut options: Vec<Vec<char>> = Vec::with_capacity(n);
        for &typed_letter in typed {
            if !self.key_centres.contains_key(&typed_letter) {
                return;
            }
            let mut near: Vec<char> =
                self.key_centres.keys().copied().filter(|&key| key != typed_letter && self.neighbours(key, typed_letter)).collect();
            near.sort_unstable();
            near.insert(0, typed_letter);
            options.push(near);
        }
        struct Walk<'a> {
            data: &'a Data,
            typed: &'a [char],
            options: &'a [Vec<char>],
            max_slips: usize,
            found: Vec<(usize, usize)>,
        }
        impl Walk<'_> {
            fn step(&mut self, lo: usize, hi: usize, k: usize, prefix: usize, slips: usize) {
                if k == self.typed.len() {
                    // The words sharing all the letters: the one that ends here comes first.
                    if lo < hi && self.data.freq.word(lo).len() == prefix && slips >= 2 && self.found.len() < 256 {
                        self.found.push((lo, slips));
                    }
                    return;
                }
                for &letter in &self.options[k] {
                    let slips = slips + usize::from(letter != self.typed[k]);
                    if slips > self.max_slips {
                        continue;
                    }
                    let (first, last) = self.data.freq.narrow(lo, hi, prefix, letter);
                    if first < last {
                        self.step(first, last, k + 1, prefix + letter.len_utf8(), slips);
                    }
                }
            }
        }
        let mut walk = Walk { data, typed, options: &options, max_slips, found: Vec::new() };
        walk.step(0, data.freq.len(), 0, 0, 0);
        for (entry, slips) in walk.found {
            let word = data.freq.word(entry);
            if seen.contains(word) || !self.suggestible(word) {
                continue;
            }
            // Each slip scores like a single one (by where the finger
            // landed); every slip after the first is one more error.
            let mut score = 800 + self.prior_score(Some(data), word, previous) - EXTRA_SLIP_COST * (slips as i32 - 1);
            for (k, letter) in word.chars().enumerate() {
                if letter != typed[k] {
                    score += self.neighbour_bonus(typed[k], letter, k);
                }
            }
            result.push(Candidate { word: word.to_string(), score, edit: Edit::NeighbourKeys });
        }
    }

    /// Two words run together ("ofthe") or with a letter next to the space
    /// bar for the space ("thisnis"): LatinIME's space omission and mistyped
    /// space.
    fn add_split_candidates(&self, data: &Data, typed: &[char], previous: &str, result: &mut Vec<Candidate>) {
        // Measured on 1500 random pairs of frequent words per language, typed
        // without the space or with a letter above the space bar for it
        // (en/de/ru/uk): Space now gives the two words in 95/97, 60/64, 92/97
        // and 89/93 % (wrong 0.2-2.3 %; German keeps its compounds together).
        // Single-word typos: right 81.9 -> 81.7 %, wrong 3.98 -> 4.00 %.
        const SPLIT_COST: i32 = 100;
        const MISTYPED_SPACE_COST: i32 = 150;
        const STRAY_LETTER_SPLIT_COST: i32 = -60;
        const PART_RANK_LIMIT: u32 = 20000;
        let n = typed.len();
        if n < 4 {
            return;
        }
        // A part must be a listed word; a single letter only a word of its
        // own ("a", "в", "і"; the lists also rank fragments such as German
        // "s" from "geht's"), so "ofthe" never becomes "o f the".
        let part_ok = |part: &str| {
            let rank = data.rank(part);
            rank > 0 && rank <= PART_RANK_LIMIT && (part.chars().nth(1).is_some() || self.language.one_letter_words.contains(part))
        };
        // German writes compounds as one word: "Tastaturtest" is not two
        // words, so there the second part may not be a noun.
        let compounds = self.language.code == "de";
        let valid_split = |first: &str, second: &str| {
            part_ok(first)
                && part_ok(second)
                && self.suggestible(first)
                && self.suggestible(second)
                && !(compounds && self.dictionary_form(Some(data), second).chars().next().is_some_and(char::is_uppercase))
        };
        // The letters right above the space bar (the middle of the bottom row).
        let above_space = |c: char| self.key_centres.get(&c).is_some_and(|centre| centre.1 == 2.0 && centre.0 > 3.3 && centre.0 < 7.4);
        for i in 1..n {
            let (first, second) = (string(&typed[..i]), string(&typed[i..]));
            let mut add_split = |second: &str, cost: i32| {
                let score = 800 + self.prior_score(Some(data), &first, previous).min(self.prior_score(Some(data), second, &first)) - cost;
                result.push(Candidate { word: format!("{first} {second}"), score, edit: Edit::Split });
            };
            let joined = valid_split(&first, &second);
            // A one-letter word run into the next ("вобщем", "ihave") rather
            // than a stray first letter, unless that letter is next to the
            // second one (a slip while hitting it).
            let stray_one_letter = i == 1 && !self.neighbours(typed[0], typed[1]);
            if joined {
                add_split(&second, if stray_one_letter { STRAY_LETTER_SPLIT_COST } else { SPLIT_COST });
            }
            // "infront" is "in front", not "I front" with "n" for the space.
            if i + 1 < n && above_space(typed[i]) && !joined && !valid_split(&string(&typed[..=i]), &string(&typed[i + 1..])) {
                let rest = string(&typed[i + 1..]);
                if valid_split(&first, &rest) {
                    add_split(&rest, MISTYPED_SPACE_COST);
                }
            }
        }
    }

    /// The rank that decides how sure a correction is; for two words, the
    /// rarer one's.
    fn correction_rank(&self, data: Option<&Data>, word: &str) -> u32 {
        match word.split_once(' ') {
            None => self.rank(data, word),
            Some((first, second)) => match (self.rank(data, first), self.rank(data, second)) {
                (0, _) | (_, 0) => 0,
                (first, second) => first.max(second),
            },
        }
    }

    /// Completions of the word being typed, best first.
    pub fn suggestions(&self, word: &str, previous: &str, limit: usize) -> Vec<String> {
        let typed = Self::normalize(word);
        if typed.is_empty() || limit == 0 {
            return Vec::new();
        }
        let previous = Self::normalize(previous);
        let data = self.data();
        let data = data.as_deref();
        let letters: Vec<char> = typed.chars().collect();
        let length = letters.len() as i32;

        let mut scored: HashMap<String, i32> = HashMap::new();
        let mut capitalized: HashSet<String> = HashSet::new();
        let mut consider = |candidate: &str, capital: bool| {
            // What the user typed is always offered; the rest is filtered.
            if scored.contains_key(candidate) || (candidate != typed && !self.suggestible(candidate)) {
                return;
            }
            let mut score = 1200 + self.prior_score(data, candidate, &previous) - (candidate.chars().count() as i32 - length).abs() * 8;
            // The typed fragment itself only leads when it is a real, common
            // word ("he"), not an abbreviation-like fragment ("h", "пр").
            if candidate == typed {
                let rank = self.rank(data, candidate);
                score += if length > 2 || (rank > 0 && rank <= 300) || self.personal_count(candidate) > 0 { 500 } else { -300 };
            }
            if capital {
                score -= 60;
                capitalized.insert(candidate.to_string());
            }
            scored.insert(candidate.to_string(), score);
        };

        for word in self.personal.keys().filter(|word| word.starts_with(&typed)) {
            // A once-typed unknown word (likely a typo) is not offered back.
            if self.known_cheaply(data, word) {
                consider(word, false);
            }
        }
        for word in self.file_words.keys().chain(self.user_words.keys()).filter(|word| word.starts_with(&typed)) {
            consider(word, false);
        }
        for core in self.core.iter().filter(|core| core.starts_with(&typed)) {
            consider(core, false);
        }
        if let Some(data) = data.filter(|data| !data.freq.is_empty()) {
            // Only the most frequent completions can win; pick them by rank
            // with a cheap integer pass before the full scoring.
            let (lo, hi) = data.freq.range(&typed);
            let mut picks: Vec<usize> = (lo..hi).collect();
            let keep = picks.len().min(12);
            if keep < picks.len() {
                picks.select_nth_unstable_by_key(keep, |&i| data.rank_at(i));
                picks.truncate(keep);
            }
            for i in picks {
                consider(data.freq.word(i), data.freq.capital(i));
            }
        } else if let Some(data) = data.filter(|_| length >= 2) {
            // Dictionary stems carry no frequency, so single-letter prefixes
            // would only produce alphabetical noise at a high scan cost.
            let (lo, hi) = data.stems.range(&typed);
            for i in lo..hi.min(lo + 400) {
                consider(data.stems.word(i), data.stems.capital(i));
            }
        }
        // "cant" is a word, but "can't" is what most people mean: offer it;
        // the same for a listed word with the accents left out ("tres" ->
        // "très", "esta" -> "está", "fur" -> "für"), as Gboard does.
        if let Some(data) = data {
            let accents = if length >= 2 { self.accent_variants(&letters) } else { Vec::new() };
            for variant in self.apostrophe_variants(&letters).into_iter().chain(accents) {
                if let Some(i) = data.freq.find(&variant) {
                    consider(&variant, data.freq.capital(i));
                }
            }
        }

        let mut ordered: Vec<(String, i32)> = scored.into_iter().collect();
        ordered.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.chars().count().cmp(&b.0.chars().count())).then(a.0.cmp(&b.0)));
        let mut result: Vec<String> = Vec::new();
        for (word, _) in ordered.into_iter().take(limit) {
            let own = self.user_words.get(&word).or_else(|| self.file_words.get(&word));
            result.push(match own {
                Some(own) => own.clone(),
                None if capitalized.contains(&word) => capitalize_first(&word),
                None => word,
            });
        }
        if result.len() < limit && length >= 3 && !self.is_valid_word(data, &typed) {
            for candidate in self.correction_candidates(data, &typed, &previous, false) {
                if result.len() >= limit {
                    break;
                }
                let form = self.dictionary_form(data, &candidate.word);
                if !result.contains(&form) {
                    result.push(form);
                }
            }
        }
        result
    }

    fn pick_correction(&self, word: &str, previous: &str, full: bool) -> Option<String> {
        let typed = Self::normalize(word);
        // Words the user has kept (typed and committed, or restored by
        // undoing a correction) are never rewritten, not even from the
        // curated typo list.
        if typed.is_empty() || self.is_user_word(&typed) {
            return None;
        }
        let data = self.data();
        let data = data.as_deref();
        // A word of another enabled language ("danke" on the English layout)
        // is that language's word, not a typo (Gboard multilingual typing).
        // Only a nearly free fix in the active language still wins below.
        // ... and a listed word Hunspell lacks ("окей", "naja", "honour") is
        // the user's word too.
        let other_language_word = self.known_in_companion(&typed) || data.is_some_and(|data| data.is_listed_only(&typed));
        // "i" -> "I", "monday" -> "Monday": only the capital is a word.
        if let Some(capital) = self.english_capital_form(data, &typed).filter(|_| !other_language_word) {
            return Some(capital);
        }
        let length = typed.chars().count();
        if let Some(word) = self.typos.get(typed.as_str()).filter(|_| length >= 3 && !other_language_word) {
            return Some(word.to_string());
        }
        // Without a real dictionary there is no way to know that the typed
        // word is wrong; rewriting "knows" or "form" would corrupt valid text.
        if !data.is_some_and(|data| data.speller.is_some()) || self.is_valid_word(data, &typed) {
            return None;
        }
        // Two-character tokens are too ambiguous, except for a left-out
        // apostrophe ("im" -> "I'm").
        if length < 2 {
            return None;
        }
        let candidates = self.correction_candidates(data, &typed, &Self::normalize(previous), full);
        let best = candidates.first()?;
        if length < 3 && best.edit != Edit::Apostrophe {
            return None;
        }
        // "пять" with Russian enabled: still "п'ять" on the Ukrainian layout,
        // whose apostrophe was left out; "привет" stays Russian.
        if other_language_word && best.edit != Edit::Apostrophe && best.edit != Edit::Accent {
            return None;
        }
        let rank = self.correction_rank(data, &best.word);
        let personal = self.personal_count(&best.word);
        let margin = candidates.get(1).map_or(1000, |second| best.score - second.score);
        if margin == 0 {
            return None;
        }
        // LatinIME normalises its score by length: a different letter in a
        // short word is a big change ("щас" is not a typo of "вас").
        let short_distant_substitution = length <= 4 && best.edit == Edit::Other && best.word.chars().count() == length;
        if short_distant_substitution && personal < 2 {
            return None;
        }
        let core = self.is_core(&best.word);
        let known = rank > 0 || core || personal > 0 || self.is_user_word(&best.word);
        let listed = |limit: u32| rank > 0 && rank <= limit;
        // A swap in three letters changes two of them: "omg" is not "mog".
        let confident = (best.edit == Edit::Transposition && (known || length >= 4))
            || (best.edit == Edit::Apostrophe && known)
            || (best.edit == Edit::Accent && (core || listed(20000)))
            || core
            || personal >= 2
            || (listed(3000) && margin >= 60)
            // One wrong letter in a long word: still clearly that word.
            || (length >= 6 && listed(20000) && margin >= 60);
        confident.then(|| self.dictionary_form(data, &best.word))
    }

    /// What Space puts in place of the typed word, if anything.
    pub fn best_correction(&self, word: &str, previous: &str) -> Option<String> {
        self.pick_correction(word, previous, true)
    }

    /// The same, cheap enough for every keystroke: candidates are checked
    /// against the frequency list, stems, learned and core words only (no
    /// Hunspell), so a long unknown word cannot stall typing.
    pub fn correction_preview(&self, word: &str, previous: &str) -> Option<String> {
        self.pick_correction(word, previous, false)
    }

    fn learned_followers(&self, previous: &str) -> Vec<(&str, u32)> {
        let mut followers: Vec<(&str, u32)> =
            self.pairs.get(previous).into_iter().flatten().map(|(word, count)| (word.as_str(), *count)).collect();
        followers.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        followers
    }

    /// The likely next words: the user's own pairs first (each use counts),
    /// then the bundled ones, most common first: what was typed after a word
    /// beats the corpora.
    pub fn next_words(&self, previous: &str, limit: usize) -> Vec<String> {
        let previous = Self::normalize(previous);
        if previous.is_empty() || limit == 0 {
            return Vec::new();
        }
        let data = self.data();
        let data = data.as_deref();
        // "das Unternehmen", but "wir unternehmen": the capital comes with the pair.
        let learned = self.learned_followers(&previous).into_iter().map(|(word, _)| (word, false));
        let bundled =
            data.into_iter().flat_map(|data| data.followers(&previous).iter().map(|f| (data.freq.word(f.word as usize), f.capital)));
        let mut result: Vec<String> = Vec::new();
        for (word, capital_here) in learned.chain(bundled) {
            if result.len() >= limit {
                break;
            }
            if !self.suggestible(word) {
                continue;
            }
            let form = if capital_here { capitalize_first(word) } else { self.form(data, word) };
            if !result.iter().any(|have| have.to_lowercase() == form.to_lowercase()) {
                result.push(form);
            }
        }
        result
    }

    /// Gboard Smart Compose, as a chip in the strip: the words the user
    /// habitually types after `word` (at least three times, and at least
    /// 60 % of what followed that word), at most `max_words`. Only the
    /// user's own pairs: on held-out text the bundled ones guessed the next
    /// word right in 30 % of offers (60-90 % only for a few pairs).
    pub fn phrase_after(&self, word: &str, max_words: usize) -> Vec<String> {
        const HABIT_COUNT: u32 = 3;
        const HABIT_SHARE: f64 = 0.6;
        let data = self.data();
        let data = data.as_deref();
        let mut phrase = Vec::new();
        let mut current = Self::normalize(word);
        let mut seen: HashSet<String> = HashSet::from([current.clone()]);
        while !current.is_empty() && phrase.len() < max_words {
            let followers = self.learned_followers(&current);
            let total: u32 = followers.iter().map(|follower| follower.1).sum();
            let Some(&(next, top)) = followers.first() else { break };
            if top < HABIT_COUNT || f64::from(top) < f64::from(total) * HABIT_SHARE || !self.suggestible(next) || seen.contains(next) {
                break;
            }
            seen.insert(next.to_string());
            phrase.push(self.form(data, next));
            current = next.to_string();
        }
        phrase
    }

    /// A glide from the keys the finger passed (no geometry).
    pub fn decode_glide(&self, trace: &[char], previous: &str) -> Option<String> {
        let letters: String = trace.iter().flat_map(|c| c.to_lowercase()).filter(|c| c.is_alphabetic()).collect();
        let sequence = collapsed(&letters);
        let (&first, &last) = (sequence.first()?, sequence.last()?);
        if sequence.len() < 2 {
            return None;
        }
        let data = self.data();
        let data = data.as_deref();
        let previous = Self::normalize(previous);
        let fits = |word: &str| {
            word.starts_with(first) && word.ends_with(last) && word.chars().count().abs_diff(sequence.len()) <= (sequence.len() / 2).max(3)
        };
        let mut candidates: HashSet<&str> =
            self.personal.keys().map(String::as_str).chain(self.core.iter().copied()).filter(|word| fits(word)).collect();
        if let Some(data) = data {
            let (lo, hi) = data.stems.range(first.encode_utf8(&mut [0; 4]));
            candidates.extend((lo..hi).map(|i| data.stems.word(i)).filter(|word| fits(word)));
        }
        let mut best: Option<(&str, i32)> = None;
        for word in candidates {
            let distance = levenshtein(&collapsed(word), &sequence) as i32;
            let mut score = 1000 - distance * 120 - (word.chars().count() as i32 - sequence.len() as i32).abs() * 12;
            score += (self.personal_count(word) as i32 * 20).min(240);
            if self.is_core(word) {
                score += 60;
            }
            if !previous.is_empty() {
                score += (self.pair_count(&previous, word) as i32 * 60).min(480);
            }
            if best.is_none_or(|(have, top)| score > top || (score == top && word < have)) {
                best = Some((word, score));
            }
        }
        best.filter(|(_, score)| *score >= 520).map(|(word, _)| word.to_string())
    }

    /// Glide typing from the finger's path and the key centres of the
    /// current layout (the same coordinates): SHARK2 / LatinIME-style
    /// comparison of the path with each candidate word's ideal path, plus
    /// the word's frequency. The best readings, best first (Gboard shows the
    /// others in the strip after a glide).
    pub fn decode_glide_path(
        &self,
        path: &[Point],
        key_centres: &HashMap<char, Point>,
        key_width: f64,
        previous: &str,
        limit: usize,
    ) -> Vec<String> {
        if path.len() < 2 || key_centres.is_empty() || key_width <= 0.0 || limit == 0 {
            return Vec::new();
        }
        let length = glide::length(path);
        if length < key_width * 0.5 {
            return Vec::new(); // a wobble on one key, not a glide
        }
        let data = self.data();
        let data = data.as_deref();
        let previous = Self::normalize(previous);

        // Where the finger came down and lifted: that key, and any whose
        // centre is close enough to have been meant.
        let keys_near = |point: Point| -> HashSet<char> {
            let mut keys: HashSet<char> =
                key_centres.iter().filter(|(_, centre)| glide::distance(point, **centre) <= key_width * 0.9).map(|(key, _)| *key).collect();
            let nearest =
                key_centres.iter().min_by(|a, b| glide::distance(point, *a.1).total_cmp(&glide::distance(point, *b.1)).then(a.0.cmp(b.0)));
            keys.extend(nearest.map(|(key, _)| *key));
            keys
        };
        let (starts, ends) = (keys_near(path[0]), keys_near(path[path.len() - 1]));

        let fits = |word: &str| {
            let mut letters = word.chars();
            match (letters.next(), letters.next_back()) {
                (Some(first), Some(last)) => starts.contains(&first) && ends.contains(&last) && self.suggestible(word),
                _ => false,
            }
        };
        let mut all: Vec<&str> = self.personal.keys().map(String::as_str).filter(|word| self.known_cheaply(data, word)).collect();
        all.extend(self.file_words.keys().chain(self.user_words.keys()).map(String::as_str));
        all.extend(&self.core);
        if let Some(data) = data {
            let words = if data.freq.is_empty() { &data.stems } else { &data.freq };
            let mut sorted: Vec<char> = starts.iter().copied().collect();
            sorted.sort_unstable();
            for start in sorted {
                let (lo, hi) = words.range(start.encode_utf8(&mut [0; 4]));
                all.extend((lo..hi).map(|i| words.word(i)));
            }
        }
        let mut seen: HashSet<&str> = HashSet::new();
        let candidates: Vec<&str> = all.into_iter().filter(|word| fits(word) && seen.insert(word)).collect();

        // SHARK2-style channels on evenly resampled paths: location (point
        // by point, in key widths), shape (position and size normalised),
        // and how close each of the word's keys comes to the finger's path.
        const SAMPLES: usize = 32;
        let sampled = glide::resample(path, SAMPLES);
        let dense = glide::resample(path, 96);
        struct Reading<'a> {
            word: &'a str,
            score: f64,
            location: f64,
        }
        let mut readings: Vec<Reading> = Vec::new();
        for word in candidates {
            let ideal = glide::ideal_path(word, key_centres);
            if ideal.len() < 2 {
                continue;
            }
            let distances: Vec<f64> = ideal.iter().map(|key| glide::distance_to_path(*key, &dense) / key_width).collect();
            // A key may lie a key and a half from the path: real fingers cut
            // the corners of a word ("the" passes between t, h and e rather
            // than over h), and a narrower limit dropped the word before
            // scoring.
            if distances.iter().any(|d| *d > 1.5) {
                continue;
            }
            // Nor may the word's path be far longer than the finger's: a
            // short slide from j to k is not "junk" (its keys all lie near
            // the slide).
            if glide::length(&ideal) > 1.6 * length + key_width {
                continue;
            }
            let letters = distances.iter().sum::<f64>() / ideal.len() as f64;
            let ideal_sampled = glide::resample(&ideal, SAMPLES);
            let location =
                sampled.iter().zip(&ideal_sampled).map(|(a, b)| glide::distance(*a, *b)).sum::<f64>() / (SAMPLES as f64 * key_width);
            if location > 1.5 {
                continue;
            }
            let shape = glide::shape_distance(&sampled, &ideal_sampled);
            // Weights from grid searches on synthetic glides (docs/ledger.md):
            // first on exact paths of the 200 most frequent words per
            // language, then on human-like ones (key noise, corners cut,
            // smoothed) of frequent and rarer words. The letters weight was
            // 260; 180 keeps exact paths as they were and lifts cut and
            // sloppy ones. The misses left are mostly ambiguous paths
            // ("too"/"to", "dass"/"das"), which the strip offers as
            // alternatives.
            let score =
                1000.0 - 420.0 * location - 180.0 * letters - 200.0 * shape + 0.6 * f64::from(self.prior_score(data, word, &previous));
            readings.push(Reading { word, score, location });
        }
        readings.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.word.cmp(b.word)));
        // Nothing if even the best reading strays far from the path; the
        // others only while they are close to the best one.
        let Some(best) = readings.first().filter(|best| best.location <= 1.2).map(|best| best.score) else { return Vec::new() };
        let mut result: Vec<String> = Vec::new();
        for reading in &readings {
            if result.len() >= limit || reading.score < best - 220.0 {
                break;
            }
            if reading.location > 1.2 {
                continue;
            }
            let form = self.dictionary_form(data, reading.word);
            if !result.contains(&form) {
                result.push(form);
            }
        }
        result
    }

    // --- Other languages ---------------------------------------------------

    /// Whether `word` is in another language's bundled frequency list
    /// (wrong-layout detection, companions). Never blocks: the first call
    /// starts a background load and returns false.
    pub fn known_in_language(&self, language: &str, word: &str) -> bool {
        {
            let mut foreign = self.foreign.lock().unwrap();
            if let Some(words) = foreign.sets.get(language) {
                return words.contains(&word.to_lowercase());
            }
            if !foreign.loading.insert(language.to_string()) {
                return false;
            }
        }
        // Load off the typing path (measured in the Qt version: ~115 ms for
        // two lists); offers start once the list is there.
        let (shared, paths, language) = (Arc::clone(&self.foreign), self.paths.clone(), language.to_string());
        std::thread::spawn(move || {
            let words = WordHashes::read(&language, &paths);
            let mut foreign = shared.lock().unwrap();
            foreign.loading.remove(&language);
            foreign.sets.insert(language, words);
            drop(foreign);
            release_freed_memory();
        });
        false
    }

    /// The same list, read now (tests and measurements).
    pub fn preload_foreign_words(&self, language: &str) {
        let words = WordHashes::read(language, &self.paths);
        self.foreign.lock().unwrap().sets.insert(language.to_string(), words);
    }

    /// Gboard's multilingual typing: the other enabled languages written in
    /// the same script (en/de, uk/ru). A word one of them knows is never
    /// "corrected" into this language.
    pub fn set_companion_languages(&mut self, codes: &[&str]) {
        self.companions.clear();
        for code in codes {
            if *code != self.language.code && !self.companions.iter().any(|have| have == code) {
                self.companions.push(code.to_string());
            }
        }
        // Start the background loads now, before the first word needs them.
        for code in &self.companions {
            self.known_in_language(code, "");
        }
    }

    fn known_in_companion(&self, word: &str) -> bool {
        !word.is_empty() && self.companions.iter().any(|code| code != self.language.code && self.known_in_language(code, word))
    }

    pub fn known_in_companion_language(&self, word: &str) -> bool {
        self.known_in_companion(&Self::normalize(word))
    }

    // --- Learning ------------------------------------------------------------

    pub fn learn_word_with_context(&mut self, word: &str, previous: &str) {
        let word = Self::normalize(word);
        if !(2..=48).contains(&word.chars().count()) {
            return;
        }
        let count = self.personal.entry(word.clone()).or_insert(0);
        *count = (*count + 1).min(1000);
        if *count >= PROMOTION_COUNT {
            self.forgotten.remove(&word);
        }
        let previous = Self::normalize(previous);
        if !previous.is_empty() {
            let count = self.pairs.entry(previous).or_default().entry(word).or_insert(0);
            *count = (*count + 1).min(1000);
        }
        self.prune_learned();
        // Batch disk writes: one save per 16 words (and on leaving a field,
        // a language change or shutdown) instead of one per word.
        self.unsaved += 1;
        if self.unsaved >= 16 {
            self.flush_learning();
        }
    }

    /// LatinIME's user history dictionary holds at most 10 000 words and
    /// 30 000 word pairs; once it reaches 1.2 times that, the lowest-ranked
    /// entries are removed down to the maximum. Here the rank is the count;
    /// LatinIME also lets entries fade with time, which these counts do not.
    fn prune_learned(&mut self) {
        /// The count below which entries go, and how many at it may stay.
        fn threshold(counts: impl Iterator<Item = u32>, max: usize) -> Option<(u32, usize)> {
            let mut values: Vec<u32> = counts.collect();
            if values.len() < max + max / 5 {
                return None;
            }
            let cut = values.len() - max;
            let threshold = *values.select_nth_unstable(cut).1; // the max-th largest count
            let above = values.iter().filter(|&&count| count > threshold).count();
            Some((threshold, max - above))
        }
        // Everything above the threshold stays; of the entries at it, as
        // many as fit.
        fn stays(count: u32, threshold: u32, room: &mut usize) -> bool {
            count > threshold || (count == threshold && std::mem::replace(room, room.saturating_sub(1)) > 0)
        }
        if let Some((threshold, mut room)) = threshold(self.personal.values().copied(), MAX_LEARNED_WORDS) {
            self.personal.retain(|_, count| stays(*count, threshold, &mut room));
        }
        if let Some((threshold, mut room)) = threshold(self.pairs.values().flat_map(|next| next.values().copied()), MAX_LEARNED_PAIRS) {
            self.pairs.retain(|_, next| {
                next.retain(|_, count| stays(*count, threshold, &mut room));
                !next.is_empty()
            });
        }
    }

    /// Takes back one `learn_word_with_context` (a glided word the user replaced).
    pub fn unlearn_word_with_context(&mut self, word: &str, previous: &str) {
        fn take_back(counts: &mut HashMap<String, u32>, word: &str) {
            match counts.get_mut(word) {
                Some(count) if *count > 1 => *count -= 1,
                Some(_) => drop(counts.remove(word)),
                None => {}
            }
        }
        let word = Self::normalize(word);
        if word.is_empty() {
            return;
        }
        take_back(&mut self.personal, &word);
        let previous = Self::normalize(previous);
        if let Some(next) = self.pairs.get_mut(&previous) {
            take_back(next, &word);
            if next.is_empty() {
                self.pairs.remove(&previous);
            }
        }
        self.unsaved += 1;
    }

    /// An explicit "this is my word", e.g. an undone autocorrection.
    pub fn promote_word(&mut self, word: &str) {
        let word = Self::normalize(word);
        if word.is_empty() {
            return;
        }
        self.forgotten.remove(&word);
        let count = self.personal.entry(word).or_insert(0);
        *count = (*count).max(PROMOTION_COUNT);
        self.save_now();
    }

    /// Gboard's "remove suggestion": unlearned and never suggested again.
    pub fn forget_word(&mut self, word: &str) {
        let word = Self::normalize(word);
        if word.is_empty() {
            return;
        }
        self.personal.remove(&word);
        self.pairs.remove(&word);
        self.pairs.retain(|_, next| {
            next.remove(&word);
            !next.is_empty()
        });
        self.user_words.remove(&word);
        self.forgotten.insert(word);
        self.save_now();
    }

    /// `next` is no longer learned after `word` (both stay words).
    pub fn forget_pair(&mut self, word: &str, next: &str) {
        let (word, next) = (Self::normalize(word), Self::normalize(next));
        let Some(followers) = self.pairs.get_mut(&word) else { return };
        if followers.remove(&next).is_none() {
            return;
        }
        if followers.is_empty() {
            self.pairs.remove(&word);
        }
        self.save_now();
    }

    /// Personal dictionary (Gboard / LatinIME): explicit words are always
    /// valid, keep their case and are suggested.
    pub fn add_user_word(&mut self, word: &str) -> bool {
        let display = word.trim();
        let key = Self::normalize(display);
        if key.is_empty() || key.chars().count() > 48 || display.contains(' ') {
            return false;
        }
        self.forgotten.remove(&key);
        self.user_words.insert(key, display.to_string());
        self.save_now();
        true
    }

    pub fn remove_user_word(&mut self, word: &str) {
        if self.user_words.remove(&Self::normalize(word)).is_some() {
            self.save_now();
        }
    }

    pub fn user_words(&self) -> Vec<String> {
        let mut words: Vec<String> = self.user_words.values().cloned().collect();
        words.sort_by_key(|word| word.to_lowercase());
        words
    }

    /// The user's dictionary file: one word a line, for every language.
    pub fn reload_user_dictionary_file(&mut self) {
        self.file_words.clear();
        let Some(text) = self.paths.user_dictionary.as_ref().and_then(|path| std::fs::read_to_string(path).ok()) else { return };
        for word in text.lines().map(str::trim) {
            if !word.is_empty() && !word.starts_with('#') && !word.contains(' ') {
                self.file_words.insert(Self::normalize(word), word.to_string());
            }
        }
    }

    fn learning_file(&self) -> Option<std::path::PathBuf> {
        Some(self.paths.learning.as_ref()?.join(format!("{}.tsv", self.language.code)))
    }

    fn load_learning(&mut self) {
        self.personal.clear();
        self.pairs.clear();
        self.forgotten.clear();
        self.user_words.clear();
        self.unsaved = 0;
        self.reload_user_dictionary_file();
        let Some(file) = self.learning_file() else { return };
        self.writer.wait(); // what was learned last is on disk
        let Ok(text) = std::fs::read_to_string(file) else { return };
        let learned = store::parse(&text);
        for (word, count) in learned.words {
            let word = Self::normalize(&word);
            if !word.is_empty() {
                self.personal.insert(word, count.min(1000));
            }
        }
        for (previous, word, count) in learned.pairs {
            self.pairs.entry(previous).or_default().insert(word, count.min(1000));
        }
        self.forgotten = learned.forgotten.into_iter().collect();
        for word in learned.user_words {
            let key = Self::normalize(&word);
            if !key.is_empty() {
                self.user_words.insert(key, word);
            }
        }
        self.prune_learned();
    }

    fn save_now(&mut self) {
        self.unsaved += 1;
        self.flush_learning();
    }

    /// Saves what was learned, in the background (one writer; a save still
    /// waiting is replaced by the newer one).
    pub fn flush_learning(&mut self) {
        if std::mem::take(&mut self.unsaved) == 0 {
            return;
        }
        if let Some(file) = self.learning_file() {
            let text = store::format(&self.personal, &self.pairs, &self.forgotten, &self.user_words);
            self.writer.save(file, text);
        }
    }

    /// Blocks until every save started so far is on disk.
    pub fn wait_for_learning_writes(&self) {
        self.writer.wait();
    }

    /// Forgets the learned words and pairs of this language (not the
    /// personal dictionary).
    pub fn clear_learning(&mut self) {
        self.personal.clear();
        self.pairs.clear();
        self.unsaved = 0;
        if let Some(file) = self.learning_file() {
            let text = store::format(&self.personal, &self.pairs, &self.forgotten, &self.user_words);
            self.writer.save(file, text);
            self.writer.wait();
        }
    }
}

/// Loading a language allocates far more temporaries (the word-list text,
/// parse buffers, Hunspell's affix tables while it builds) than it keeps, and
/// glibc keeps those freed pages mapped. Handing them back after a load
/// measured in the Qt version: en 31 -> 24 MB, ru 47 -> 35 MB, uk 80 -> 61 MB.
fn release_freed_memory() {
    #[cfg(target_env = "gnu")]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: malloc_trim only returns free heap pages to the system.
        unsafe {
            malloc_trim(0);
        }
    }
}

#[cfg(test)]
mod tests;

/// Brings what the Qt version learned (`learning/<lang>/…` and
/// `dictionary/<lang>` of its settings file) into `<dir>/<lang>.tsv`, merged
/// with what is there already (the higher count wins). Returns the
/// languages written. Counts of the oldest format (schema 1, every commit
/// counted, typos included) are capped below promotion and known typos are
/// dropped, as the Qt version itself did when it read them.
pub fn import_qt_learning(dir: &std::path::Path, entries: &[(String, crate::qtsettings::Value)]) -> Vec<String> {
    let mut languages: Vec<&str> = Vec::new();
    for (key, _) in entries {
        let code = key.strip_prefix("learning/").or_else(|| key.strip_prefix("dictionary/")).and_then(|rest| rest.split('/').next());
        if let Some(code) = code.filter(|code| LANGUAGES.iter().any(|language| language.code == *code)) {
            if !languages.contains(&code) {
                languages.push(code);
            }
        }
    }
    let value = |key: String| entries.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
    let mut written = Vec::new();
    for code in languages {
        let file = dir.join(format!("{code}.tsv"));
        let existing = std::fs::read_to_string(&file).map(|text| store::parse(&text)).unwrap_or_default();
        let mut words: HashMap<String, u32> = HashMap::new();
        let mut pairs: HashMap<String, HashMap<String, u32>> = HashMap::new();
        let mut forgotten: HashSet<String> = existing.forgotten.into_iter().collect();
        let mut user_words: HashMap<String, String> = HashMap::new();
        for (word, count) in existing.words {
            words.insert(word, count);
        }
        for (previous, word, count) in existing.pairs {
            pairs.entry(previous).or_default().insert(word, count);
        }
        for word in existing.user_words {
            user_words.insert(Lexicon::normalize(&word), word);
        }

        let legacy = value(format!("learning/{code}/schema")).and_then(|v| v.text()?.parse::<u32>().ok()).unwrap_or(1) < 2;
        let typos = language_info(code).typos;
        let clamp = |count: i64| count.clamp(0, 1000) as u32;
        for (word, count) in value(format!("learning/{code}/words")).map(|v| v.counts()).unwrap_or_default() {
            let word = Lexicon::normalize(&word);
            let mut count = clamp(count);
            if legacy {
                if typos.iter().any(|(typo, _)| *typo == word) {
                    continue;
                }
                count = count.min(PROMOTION_COUNT - 1);
            }
            if !word.is_empty() && count > 0 {
                let have = words.entry(word).or_default();
                *have = (*have).max(count);
            }
        }
        for (key, count) in value(format!("learning/{code}/bigrams")).map(|v| v.counts()).unwrap_or_default() {
            let Some((previous, word)) = key.split_once('\u{1f}') else { continue };
            let count = clamp(count);
            if !previous.is_empty() && !word.is_empty() && count > 0 {
                let have = pairs.entry(previous.to_string()).or_default().entry(word.to_string()).or_default();
                *have = (*have).max(count);
            }
        }
        if let Some(list) = value(format!("learning/{code}/forgotten")) {
            forgotten.extend(list.list().into_iter().filter(|word| !word.is_empty()));
        }
        if let Some(list) = value(format!("dictionary/{code}")) {
            for word in list.list() {
                let key = Lexicon::normalize(&word);
                if !key.is_empty() {
                    user_words.entry(key).or_insert(word);
                }
            }
        }
        if words.is_empty() && pairs.is_empty() && forgotten.is_empty() && user_words.is_empty() {
            continue;
        }
        store::write(&file, &store::format(&words, &pairs, &forgotten, &user_words));
        written.push(code.to_string());
    }
    written
}
