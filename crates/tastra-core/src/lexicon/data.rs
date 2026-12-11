// SPDX-License-Identifier: GPL-3.0-or-later

//! One language's word data: the spelling dictionary, its stems, the
//! frequency list and the bundled word pairs. Built on a loader thread,
//! never changed afterwards.

use std::path::{Path, PathBuf};

use crate::hunspell::Speller;

use super::capitalize_first;

/// FNV-1a: stable, seedless, good enough here.
pub(super) fn word_hash(word: &str) -> u64 {
    hash_more(0xcbf2_9ce4_8422_2325, word)
}

fn hash_more(mut hash: u64, text: &str) -> u64 {
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn pair_hash(previous: &str, word: &str) -> u64 {
    hash_more(hash_more(word_hash(previous), "\x1f"), word)
}

const CAPITAL: u32 = 0x8000_0000;

/// Sorted words in one string, an offset each (bit 31: the dictionary
/// writes the word with a capital). A fifth of the memory of a string each.
#[derive(Default)]
pub(super) struct Words {
    blob: String,
    starts: Vec<u32>,
}

impl Words {
    /// From (lowercase word, capital) sorted by word; the first of equal words wins.
    fn from_sorted(items: impl Iterator<Item = (String, bool)>) -> Words {
        let mut words = Words::default();
        let mut previous = String::new();
        for (word, capital) in items {
            if !words.starts.is_empty() && previous == word {
                continue;
            }
            words.starts.push(words.blob.len() as u32 | if capital { CAPITAL } else { 0 });
            words.blob.push_str(&word);
            previous = word;
        }
        words.blob.shrink_to_fit();
        words.starts.shrink_to_fit();
        words
    }

    pub fn len(&self) -> usize {
        self.starts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    pub fn word(&self, i: usize) -> &str {
        let start = (self.starts[i] & !CAPITAL) as usize;
        let end = self.starts.get(i + 1).map_or(self.blob.len(), |next| (next & !CAPITAL) as usize);
        &self.blob[start..end]
    }

    pub fn capital(&self, i: usize) -> bool {
        self.starts[i] & CAPITAL != 0
    }

    fn first_not_below(&self, lo: usize, hi: usize, below: impl Fn(&str) -> bool) -> usize {
        let (mut lo, mut hi) = (lo, hi);
        while lo < hi {
            let middle = (lo + hi) / 2;
            if below(self.word(middle)) {
                lo = middle + 1;
            } else {
                hi = middle;
            }
        }
        lo
    }

    /// The words that start with `prefix`.
    pub fn range(&self, prefix: &str) -> (usize, usize) {
        let lo = self.first_not_below(0, self.len(), |word| word < prefix);
        let hi = self.first_not_below(lo, self.len(), |word| word.starts_with(prefix));
        (lo, hi)
    }

    pub fn find(&self, word: &str) -> Option<usize> {
        let (lo, hi) = self.range(word);
        (lo < hi && self.word(lo) == word).then_some(lo)
    }

    /// Within `lo..hi`, whose words share their first `prefix` bytes: those
    /// whose next letter is `letter`. The list is sorted, so that is a range
    /// too: a trie walk by binary search, with no index to build.
    pub fn narrow(&self, lo: usize, hi: usize, prefix: usize, letter: char) -> (usize, usize) {
        let next = |word: &str| word[prefix..].chars().next();
        let first = self.first_not_below(lo, hi, |word| next(word) < Some(letter));
        let last = self.first_not_below(first, hi, |word| next(word) <= Some(letter));
        (first, last)
    }
}

pub(super) struct Follower {
    previous: u64,
    pub word: u32,
    count: u16,
    pub capital: bool,
}

/// Each previous word's most common followers kept for the strip.
const FOLLOWERS_KEPT: usize = 6;

#[derive(Default)]
pub(super) struct Data {
    pub language: String,
    pub speller: Option<Speller>,
    /// The dictionary's stems: completions when there is no frequency list.
    pub stems: Words,
    /// The frequency list, sorted by word, and each word's rank (1 = most
    /// common).
    pub freq: Words,
    ranks: Vec<u32>,
    /// Words of the frequency list that Hunspell does not know: chat words
    /// ("окей", "naja", "ok"), names, British spellings, subtitle noise.
    /// Never offered, but not "corrected" away either (sorted hashes).
    listed_only: Vec<u64>,
    /// Bundled word pairs (data/bigrams, tools/build-bigrams.py): sorted
    /// pair hashes with their counts (10 bytes a pair) for scoring.
    pair_hashes: Vec<u64>,
    pair_counts: Vec<u16>,
    followers: Vec<Follower>,
}

impl Data {
    pub fn spell(&self, word: &str) -> bool {
        self.speller.as_ref().is_some_and(|speller| speller.spell(word))
    }

    pub fn rank(&self, word: &str) -> u32 {
        self.freq.find(word).map_or(0, |i| self.ranks[i])
    }

    pub fn rank_at(&self, i: usize) -> u32 {
        self.ranks[i]
    }

    pub fn is_listed_only(&self, word: &str) -> bool {
        self.listed_only.binary_search(&word_hash(word)).is_ok()
    }

    pub fn has_pairs(&self) -> bool {
        !self.pair_hashes.is_empty()
    }

    pub fn pair_count(&self, previous: &str, word: &str) -> u32 {
        self.pair_hashes.binary_search(&pair_hash(previous, word)).map_or(0, |i| u32::from(self.pair_counts[i]))
    }

    pub fn followers(&self, previous: &str) -> &[Follower] {
        let hash = word_hash(previous);
        let lo = self.followers.partition_point(|follower| follower.previous < hash);
        let hi = lo + self.followers[lo..].iter().take_while(|follower| follower.previous == hash).count();
        &self.followers[lo..hi]
    }

    fn load_frequency(&mut self, text: &str) {
        let mut items: Vec<(String, bool, u32)> = Vec::new();
        let mut rank = 0;
        for word in text.lines().map(str::trim).filter(|word| !word.is_empty()) {
            rank += 1;
            let mut capital = false;
            // Keep only real words; German nouns and names are valid only
            // capitalized, so remember that for display.
            if self.speller.is_some() && !self.spell(word) {
                if !self.spell(&capitalize_first(word)) {
                    // Below 20 000 the list's unknown words turn into typos
                    // people make too ("realy"): measured, keeping 50 000
                    // left 0.4 % more typos uncorrected.
                    if rank <= 20000 {
                        self.listed_only.push(word_hash(word));
                    }
                    continue;
                }
                capital = true;
            }
            items.push((word.to_string(), capital, rank));
        }
        self.listed_only.sort_unstable();
        self.listed_only.shrink_to_fit();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        items.dedup_by(|later, first| later.0 == first.0);
        self.ranks = items.iter().map(|item| item.2).collect();
        self.freq = Words::from_sorted(items.into_iter().map(|(word, capital, _)| (word, capital)));
    }

    /// After the frequency list: followers point into it.
    fn load_bigrams(&mut self, text: &str) {
        if self.freq.is_empty() {
            return;
        }
        let mut pairs: Vec<(u64, u16)> = Vec::new();
        let mut kept = ""; // the previous word whose followers are being taken
        let mut taken = 0;
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let mut fields = line.split(' ');
            let (Some(previous), Some(shown), Some(count)) = (fields.next(), fields.next(), fields.next()) else { continue };
            let count = count.trim().parse::<u32>().unwrap_or(0).min(65535) as u16;
            let Some(first) = shown.chars().next() else { continue };
            if count == 0 {
                continue;
            }
            let capital = first.is_uppercase();
            let word = if capital { shown.to_lowercase() } else { shown.to_string() };
            pairs.push((pair_hash(previous, &word), count));
            // The file lists each previous word's followers most common first.
            if previous != kept {
                kept = previous;
                taken = 0;
            }
            if taken >= FOLLOWERS_KEPT {
                continue;
            }
            if let Some(index) = self.freq.find(&word) {
                self.followers.push(Follower { previous: word_hash(previous), word: index as u32, count, capital });
                taken += 1;
            }
        }
        pairs.sort_unstable();
        self.pair_hashes = pairs.iter().map(|pair| pair.0).collect();
        self.pair_counts = pairs.iter().map(|pair| pair.1).collect();
        self.followers.sort_by(|a, b| a.previous.cmp(&b.previous).then(b.count.cmp(&a.count)));
        self.followers.shrink_to_fit();
    }

    fn load_stems(&mut self, dic: &Path) {
        let (Some(speller), Ok(raw)) = (&self.speller, std::fs::read(dic)) else { return };
        let text = speller.decode(raw);
        let mut items: Vec<(String, bool)> = Vec::new();
        for line in text.lines().skip(1) {
            // The first line is the entry count; indented lines are comments.
            let Some(first) = line.chars().next() else { continue };
            if first.is_whitespace() || first == '#' {
                continue;
            }
            let mut cut = line.len();
            let mut previous = ' ';
            for (at, c) in line.char_indices() {
                if (c == '/' && (at == 0 || previous != '\\')) || c.is_whitespace() {
                    cut = at;
                    break;
                }
                previous = c;
            }
            let word = &line[..cut];
            let letters = word.chars().count();
            if letters == 0 || letters > 48 || !word.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '-') {
                continue;
            }
            if letters > 1 && word.to_uppercase() == word {
                continue; // acronyms
            }
            items.push((word.to_lowercase(), first.is_uppercase()));
        }
        // Of equal words, the lowercase spelling first: it wins.
        items.sort();
        self.stems = Words::from_sorted(items.into_iter());
    }
}

fn read_list(dirs: &[PathBuf], language: &str) -> Option<String> {
    dirs.iter().find_map(|dir| std::fs::read_to_string(dir.join(format!("{language}.txt"))).ok())
}

/// Where the word data is looked for.
#[derive(Clone, Default)]
pub struct Paths {
    /// Hunspell's `<name>.aff` / `<name>.dic`.
    pub dictionaries: Vec<PathBuf>,
    /// `<lang>.txt` word-frequency lists, most frequent word first.
    pub frequency: Vec<PathBuf>,
    /// `<lang>.txt` word pairs for next-word suggestions.
    pub bigrams: Vec<PathBuf>,
    /// `<lang>.txt` offensive words, used only to filter suggestions.
    pub blocklist: Vec<PathBuf>,
    /// A plain-text file of the user's that adds words for every language.
    pub user_dictionary: Option<PathBuf>,
    /// Where what was learned is kept (`<lang>.tsv`); nowhere if `None`.
    pub learning: Option<PathBuf>,
    /// `<lang>.tsv` emoji keywords.
    pub emoji: Vec<PathBuf>,
    /// Unicode's `emoji-test.txt`; the built-in short list if `None`.
    pub emoji_test: Option<PathBuf>,
    /// Where pinned clipboard images are kept (the first is written to).
    pub clipboard_images: Vec<PathBuf>,
    /// The user's shortcuts ("omw = on my way"), shared with the Qt version.
    pub shortcuts: Option<PathBuf>,
}

impl Paths {
    /// The installed data and the user's own files.
    pub fn system() -> Paths {
        let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let home = env("HOME").unwrap_or_default();
        let user_data = env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")).join("tastra");
        let config = env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")).join("tastra");
        // TASTRA_DATA_DIR first (a checkout's data/), then next to the
        // program (~/.local/bin -> ~/.local/share/tastra), then the package's.
        let mut data: Vec<PathBuf> = env("TASTRA_DATA_DIR").into_iter().collect();
        if let Some(prefix) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.to_path_buf())) {
            data.push(prefix.join("share/tastra"));
        }
        data.push(user_data.clone());
        data.push(PathBuf::from("/usr/share/tastra"));
        let dictionaries = match std::env::var("TASTRA_DICTIONARY_DIRS") {
            Ok(dirs) if !dirs.is_empty() => dirs.split(':').filter(|dir| !dir.is_empty()).map(PathBuf::from).collect(),
            _ => vec![user_data.join("dictionaries"), PathBuf::from("/usr/share/hunspell"), PathBuf::from("/usr/share/myspell/dicts")],
        };
        let in_data = |name: &str| data.iter().map(|dir| dir.join(name)).collect();
        Paths {
            dictionaries,
            frequency: in_data("frequency"),
            bigrams: in_data("bigrams"),
            blocklist: in_data("blocklist"),
            user_dictionary: Some(env("TASTRA_DICTIONARY_FILE").unwrap_or_else(|| config.join("dictionary.txt"))),
            learning: Some(user_data.join("learned")),
            emoji: in_data("emoji"),
            emoji_test: crate::emoji::system_file(),
            // Ours, then the Qt version's (QStandardPaths' AppLocalDataLocation).
            clipboard_images: vec![user_data.join("clipboard-images"), user_data.join("tastra/clipboard-images")],
            shortcuts: Some(env("TASTRA_SHORTCUTS_FILE").unwrap_or_else(|| config.join("shortcuts.txt"))),
        }
    }

    pub(super) fn frequency_list(&self, language: &str) -> Option<String> {
        read_list(&self.frequency, language)
    }

    pub(super) fn block_list(&self, language: &str) -> Option<String> {
        read_list(&self.blocklist, language)
    }
}

pub(super) fn load(language: &str, names: &[&str], paths: &Paths) -> Data {
    let mut data = Data { language: language.to_string(), ..Data::default() };
    let files = names.iter().find_map(|name| {
        let found = paths.dictionaries.iter().map(|dir| (dir.join(format!("{name}.aff")), dir.join(format!("{name}.dic"))));
        found.into_iter().find(|(aff, dic)| aff.is_file() && dic.is_file())
    });
    if let Some((aff, dic)) = files {
        data.speller = Speller::open(&aff, &dic);
        data.load_stems(&dic);
    }
    if let Some(text) = paths.frequency_list(language) {
        data.load_frequency(&text);
    }
    if let Some(text) = read_list(&paths.bigrams, language) {
        data.load_bigrams(&text);
    }
    data
}

/// A language's word list kept only to answer "is this a word there?":
/// 64-bit hashes in a sorted vector instead of the strings. Two different
/// words sharing a hash among 50 000 is a ~1e-10 chance and would only cost
/// an extra layout offer.
#[derive(Default)]
pub(super) struct WordHashes(Vec<u64>);

impl WordHashes {
    pub fn read(language: &str, paths: &Paths) -> WordHashes {
        let hashes = |text: Option<String>| -> Vec<u64> {
            let text = text.unwrap_or_default().to_lowercase();
            text.lines().map(str::trim).filter(|line| !line.is_empty()).map(word_hash).collect()
        };
        let mut words = hashes(paths.frequency_list(language));
        words.sort_unstable();
        words.dedup();
        // Never offer that language's offensive words either.
        for blocked in hashes(paths.block_list(language)) {
            if let Ok(at) = words.binary_search(&blocked) {
                words.remove(at);
            }
        }
        words.shrink_to_fit();
        WordHashes(words)
    }

    pub fn contains(&self, word: &str) -> bool {
        !word.is_empty() && self.0.binary_search(&word_hash(word)).is_ok()
    }
}
