// SPDX-License-Identifier: GPL-3.0-or-later

//! What the keyboard knows about words, for one language at a time (port of
//! `locallexicon.cpp`). So far: the built-in core words and typos and what
//! the user typed (words and word pairs, kept in memory). The frequency
//! lists, bundled pairs, spelling dictionary, corrections by key distance
//! and the glide decoder from the finger's path are not ported yet.

use std::collections::{HashMap, HashSet};

/// An unknown word becomes the user's own after this many uses, so one
/// accidental typo is never legitimised (Gboard / LatinIME).
pub const PROMOTION_COUNT: u32 = 3;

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

/// The languages added in 0.7.19 have no list of their own: their frequency
/// list and dictionary are the words (and never English ones).
fn builtin(code: &str) -> (&'static str, &'static [(&'static str, &'static str)]) {
    match code {
        "en" => (CORE_EN, TYPOS_EN),
        "de" => (CORE_DE, TYPOS_DE),
        "uk" => (CORE_UK, TYPOS_UK),
        "ru" => (CORE_RU, TYPOS_RU),
        _ => ("", &[]),
    }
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

pub struct Lexicon {
    language: String,
    core: Vec<&'static str>,
    core_set: HashSet<&'static str>,
    typos: HashMap<&'static str, &'static str>,
    personal: HashMap<String, u32>,
    /// previous word -> next word -> how often.
    pairs: HashMap<String, HashMap<String, u32>>,
    forgotten: HashSet<String>,
    /// lowercase -> as entered.
    user_words: HashMap<String, String>,
}

impl Default for Lexicon {
    fn default() -> Self {
        let mut lexicon = Lexicon {
            language: String::new(),
            core: Vec::new(),
            core_set: HashSet::new(),
            typos: HashMap::new(),
            personal: HashMap::new(),
            pairs: HashMap::new(),
            forgotten: HashSet::new(),
            user_words: HashMap::new(),
        };
        lexicon.set_language("en");
        lexicon
    }
}

impl Lexicon {
    pub fn set_language(&mut self, code: &str) {
        if self.language == code {
            return;
        }
        self.language = code.to_string();
        let (core, typos) = builtin(code);
        self.core = core.split_whitespace().collect();
        self.core_set = self.core.iter().copied().collect();
        self.typos = typos.iter().copied().collect();
        // What was learned belongs to the language (stored per language once
        // settings are ported).
        self.clear_learning();
        self.forgotten.clear();
        self.user_words.clear();
    }

    pub fn language(&self) -> &str {
        &self.language
    }

    /// "You," -> "you": the word as the lexicon keeps it.
    pub fn normalize(word: &str) -> String {
        word.trim().to_lowercase().trim_matches(|c: char| !c.is_alphabetic()).to_string()
    }

    fn is_core(&self, word: &str) -> bool {
        self.core_set.contains(word)
    }

    fn is_user_word(&self, word: &str) -> bool {
        self.user_words.contains_key(word) || self.personal.get(word).copied().unwrap_or(0) >= PROMOTION_COUNT
    }

    fn known_cheaply(&self, word: &str) -> bool {
        !word.is_empty() && (self.is_user_word(word) || self.is_core(word))
    }

    pub fn has_word(&self, word: &str) -> bool {
        self.known_cheaply(&Self::normalize(word))
    }

    pub fn has_word_cheaply(&self, word: &str) -> bool {
        self.has_word(word)
    }

    fn suggestible(&self, word: &str) -> bool {
        !self.forgotten.contains(word)
    }

    /// English words that only exist capitalized ("i" -> "I").
    fn english_capital_form(&self, typed: &str) -> Option<String> {
        (self.language == "en" && typed == "i").then(|| "I".to_string())
    }

    /// The spelling the user or the dictionary uses.
    fn dictionary_form(&self, word: &str) -> String {
        self.user_words.get(word).cloned().unwrap_or_else(|| word.to_string())
    }

    fn pair_count(&self, previous: &str, word: &str) -> u32 {
        self.pairs.get(previous).and_then(|next| next.get(word)).copied().unwrap_or(0)
    }

    fn prior_score(&self, candidate: &str, previous: &str) -> i32 {
        let mut score = 0;
        if self.user_words.contains_key(candidate) {
            score += 400;
        }
        if self.is_core(candidate) {
            score += 150;
        }
        let personal = self.personal.get(candidate).copied().unwrap_or(0) as i32;
        if personal > 0 {
            // Personal use outweighs the core list after a few repetitions.
            score += (100 + personal * 40).min(450);
            if !previous.is_empty() {
                score += (self.pair_count(previous, candidate) as i32 * 60).min(600);
            }
        }
        score
    }

    /// Completions of the word being typed, best first.
    pub fn suggestions(&self, word: &str, previous: &str, limit: usize) -> Vec<String> {
        let typed = Self::normalize(word);
        if typed.is_empty() || limit == 0 {
            return Vec::new();
        }
        let previous = Self::normalize(previous);
        let length = typed.chars().count() as i32;
        let score = |candidate: &str| {
            let mut score = 1200 + self.prior_score(candidate, &previous) - (candidate.chars().count() as i32 - length).abs() * 8;
            // The typed fragment itself only leads when it is a real word
            // of the user's, not an abbreviation-like fragment ("h", "пр").
            if candidate == typed {
                score += if length > 2 || self.personal.contains_key(candidate) { 500 } else { -300 };
            }
            score
        };
        // A once-typed unknown word (likely a typo) is not offered back.
        let learned = self.personal.keys().filter(|word| self.is_user_word(word) || self.is_core(word)).map(String::as_str);
        let own = self.user_words.keys().map(String::as_str);
        let mut scored: HashMap<&str, i32> = HashMap::new();
        for candidate in learned.chain(own).chain(self.core.iter().copied()) {
            // What the user typed is always offered; the rest is filtered.
            if candidate.starts_with(&typed) && (candidate == typed || self.suggestible(candidate)) {
                scored.entry(candidate).or_insert_with(|| score(candidate));
            }
        }
        let mut ordered: Vec<(&str, i32)> = scored.into_iter().collect();
        ordered.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.chars().count().cmp(&b.0.chars().count())).then(a.0.cmp(b.0)));
        ordered.into_iter().take(limit).map(|(word, _)| self.dictionary_form(word)).collect()
    }

    fn pick_correction(&self, word: &str) -> Option<String> {
        let typed = Self::normalize(word);
        // Words the user has kept are never rewritten, not even from the
        // curated typo list.
        if typed.is_empty() || self.is_user_word(&typed) {
            return None;
        }
        if let Some(capital) = self.english_capital_form(&typed) {
            return Some(capital);
        }
        if typed.chars().count() >= 3 {
            if let Some(word) = self.typos.get(typed.as_str()) {
                return Some(word.to_string());
            }
        }
        // Without a real dictionary there is no way to know that the typed
        // word is wrong; rewriting "knows" or "form" would corrupt valid text.
        None
    }

    /// What Space puts in place of the typed word, if anything.
    pub fn best_correction(&self, word: &str, _previous: &str) -> Option<String> {
        self.pick_correction(word)
    }

    /// The same, cheap enough for every keystroke.
    pub fn correction_preview(&self, word: &str, _previous: &str) -> Option<String> {
        self.pick_correction(word)
    }

    fn form(&self, word: &str) -> String {
        self.english_capital_form(word).unwrap_or_else(|| self.dictionary_form(word))
    }

    /// The words the user typed after this one, most often first.
    pub fn next_words(&self, previous: &str, limit: usize) -> Vec<String> {
        let previous = Self::normalize(previous);
        let Some(next) = self.pairs.get(&previous) else { return Vec::new() };
        let mut scored: Vec<(&String, u32)> = next.iter().map(|(word, count)| (word, *count)).collect();
        scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let mut result: Vec<String> = Vec::new();
        for (word, _) in scored {
            if result.len() >= limit {
                break;
            }
            let form = self.form(word);
            if self.suggestible(word) && !result.iter().any(|have| have.to_lowercase() == form.to_lowercase()) {
                result.push(form);
            }
        }
        result
    }

    /// Gboard Smart Compose, as a chip in the strip: the words the user
    /// habitually types after `word` (at least three times, and at least
    /// 60 % of what followed that word), at most `max_words`.
    pub fn phrase_after(&self, word: &str, max_words: usize) -> Vec<String> {
        const HABIT_COUNT: u32 = 3;
        const HABIT_SHARE: f64 = 0.6;
        let mut phrase = Vec::new();
        let mut current = Self::normalize(word);
        let mut seen: HashSet<String> = HashSet::from([current.clone()]);
        while !current.is_empty() && phrase.len() < max_words {
            let (mut total, mut top, mut next) = (0, 0, "");
            for (candidate, &n) in self.pairs.get(&current).into_iter().flatten() {
                total += n;
                if n > top || (n == top && candidate.as_str() < next) {
                    top = n;
                    next = candidate;
                }
            }
            if top < HABIT_COUNT || f64::from(top) < f64::from(total) * HABIT_SHARE || !self.suggestible(next) || seen.contains(next) {
                break;
            }
            seen.insert(next.to_string());
            phrase.push(self.form(next));
            current = next.to_string();
        }
        phrase
    }

    /// A glide from the keys the finger passed (no geometry).
    pub fn decode_glide(&self, trace: &[char], previous: &str) -> Option<String> {
        let letters: String = trace.iter().flat_map(|c| c.to_lowercase()).filter(|c| c.is_alphabetic()).collect();
        let sequence = collapsed(&letters);
        if sequence.len() < 2 {
            return None;
        }
        let previous = Self::normalize(previous);
        let fits = |word: &str| {
            let length = word.chars().count();
            word.chars().next() == sequence.first().copied()
                && word.chars().last() == sequence.last().copied()
                && length.abs_diff(sequence.len()) <= (sequence.len() / 2).max(3)
        };
        let candidates: HashSet<&str> =
            self.personal.keys().map(String::as_str).chain(self.core.iter().copied()).filter(|word| fits(word)).collect();
        let mut best: Option<(&str, i32)> = None;
        for word in candidates {
            let distance = levenshtein(&collapsed(word), &sequence) as i32;
            let mut score = 1000 - distance * 120 - (word.chars().count() as i32 - sequence.len() as i32).abs() * 12;
            score += (self.personal.get(word).copied().unwrap_or(0) as i32 * 20).min(240);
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
        take_back(&mut self.personal, &word);
        let previous = Self::normalize(previous);
        if let Some(next) = self.pairs.get_mut(&previous) {
            take_back(next, &word);
            if next.is_empty() {
                self.pairs.remove(&previous);
            }
        }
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
    }

    /// `next` is no longer learned after `word` (both stay words).
    pub fn forget_pair(&mut self, word: &str, next: &str) {
        let (word, next) = (Self::normalize(word), Self::normalize(next));
        if let Some(followers) = self.pairs.get_mut(&word) {
            followers.remove(&next);
            if followers.is_empty() {
                self.pairs.remove(&word);
            }
        }
    }

    pub fn add_user_word(&mut self, word: &str) -> bool {
        let display = word.trim();
        let key = Self::normalize(display);
        if key.is_empty() || key.chars().count() > 48 || display.contains(' ') {
            return false;
        }
        self.forgotten.remove(&key);
        self.user_words.insert(key, display.to_string());
        true
    }

    pub fn remove_user_word(&mut self, word: &str) {
        self.user_words.remove(&Self::normalize(word));
    }

    pub fn clear_learning(&mut self) {
        self.personal.clear();
        self.pairs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_words_complete_and_curated_typos_correct() {
        let lexicon = Lexicon::default();
        assert_eq!(lexicon.suggestions("th", "", 3), ["the", "that", "this"]);
        assert_eq!(lexicon.best_correction("teh", "").as_deref(), Some("the"));
        assert_eq!(lexicon.best_correction("i", "").as_deref(), Some("I"));
        assert_eq!(lexicon.best_correction("knows", ""), None, "no dictionary: nothing is called wrong");
        let mut ru = Lexicon::default();
        ru.set_language("ru");
        assert_eq!(ru.best_correction("првиет", "").as_deref(), Some("привет"));
        assert_eq!(ru.best_correction("i", ""), None);
    }

    #[test]
    fn a_word_becomes_the_users_own_after_three_uses() {
        let mut lexicon = Lexicon::default();
        lexicon.learn_word_with_context("Tastra", "");
        lexicon.learn_word_with_context("tastra", "");
        assert!(!lexicon.has_word("tastra"));
        assert!(lexicon.suggestions("tas", "", 3).is_empty(), "a likely typo is not offered back");
        lexicon.learn_word_with_context("tastra", "");
        assert!(lexicon.has_word("Tastra"));
        assert_eq!(lexicon.suggestions("tas", "", 3), ["tastra"]);
        lexicon.forget_word("tastra");
        assert!(lexicon.suggestions("tas", "", 3).is_empty());
        // An undone correction is kept at once, and never corrected again.
        lexicon.promote_word("teh");
        assert_eq!(lexicon.best_correction("teh", ""), None);
        assert!(lexicon.add_user_word("KWin"));
        assert_eq!(lexicon.suggestions("kw", "", 3), ["KWin"]);
        assert!(!lexicon.add_user_word("two words"));
    }

    #[test]
    fn pairs_give_next_words_and_phrases() {
        let mut lexicon = Lexicon::default();
        for _ in 0..3 {
            lexicon.learn_word_with_context("see", "");
            lexicon.learn_word_with_context("you", "see");
            lexicon.learn_word_with_context("soon", "you");
        }
        lexicon.learn_word_with_context("it", "see");
        assert_eq!(lexicon.next_words("see", 3), ["you", "it"]);
        assert_eq!(lexicon.phrase_after("See", 3), ["you", "soon"]);
        assert_eq!(lexicon.phrase_after("see", 1), ["you"]);
        // Less than 60 % of what followed: no habit.
        lexicon.learn_word_with_context("it", "see");
        lexicon.learn_word_with_context("it", "see");
        assert!(lexicon.phrase_after("see", 3).is_empty());
        lexicon.forget_pair("see", "it");
        assert_eq!(lexicon.phrase_after("see", 3), ["you", "soon"]);
        lexicon.unlearn_word_with_context("you", "see");
        assert!(lexicon.phrase_after("see", 3).is_empty(), "typed only twice now");
        lexicon.learn_word_with_context("i", "and");
        lexicon.learn_word_with_context("am", "and");
        assert_eq!(lexicon.next_words("and", 3), ["am"], "one letter is not learned");
    }

    #[test]
    fn a_glide_over_keys_gives_the_nearest_word() {
        let lexicon = Lexicon::default();
        assert_eq!(lexicon.decode_glide(&['t', 'h', 'e'], "").as_deref(), Some("the"));
        assert_eq!(lexicon.decode_glide(&['h', 'e', 'l', 'l', 'o'], "").as_deref(), Some("hello"));
        assert_eq!(lexicon.decode_glide(&['t'], ""), None);
        assert_eq!(lexicon.decode_glide(&['q', 'x', 'z'], ""), None);
    }
}
