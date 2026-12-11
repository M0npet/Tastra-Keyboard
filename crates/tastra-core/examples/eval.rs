// SPDX-License-Identifier: GPL-3.0-or-later

//! Measures autocorrection on synthetic typing with the bundled lists and
//! real Hunspell dictionaries, the way the Qt version was measured
//! (docs/ledger.md, 2026-10-07):
//!
//! ```text
//! TASTRA_DICTIONARY_DIRS=/usr/share/hunspell cargo run --release -p tastra-core --example eval -- en de ru uk
//! ```
//!
//! * taps: frequent words typed with Gaussian noise around the key centres;
//! * edits: one seeded typo a word (neighbouring key, swap, missing letter,
//!   extra neighbouring letter), no touch data;
//! * joined: two frequent words without the space, or with a letter above
//!   the space bar for it;
//! * valid: frequent and rare words typed exactly must stay as they are.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use tastra_core::lexicon::{Lexicon, Paths};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gaussian(&mut self) -> f64 {
        (-2.0 * self.unit().max(1e-12).ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
}

fn rows(language: &str) -> [&'static str; 3] {
    match language {
        "de" => ["qwertzuiopü", "asdfghjklöä", "yxcvbnm"],
        "uk" => ["йцукенгшщзхї", "фівапролджє", "ячсмитьбю"],
        "ru" => ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю"],
        _ => ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
    }
}

/// The same geometry as `Lexicon::set_keyboard_rows`.
fn centres(rows: &[&str]) -> HashMap<char, (f64, f64)> {
    let mut centres = HashMap::new();
    for (r, row) in rows.iter().enumerate() {
        let n = row.chars().count() as f64;
        for (i, letter) in row.chars().enumerate() {
            let x = if r < 2 { (i as f64 + 0.5) * (10.0 / n) } else { 1.25 + (i as f64 + 0.5) * (7.5 / n) };
            centres.insert(letter, (x, r as f64));
        }
    }
    centres
}

#[derive(Default)]
struct Tally {
    typos: u32,
    right: u32,
    wrong: u32,
}

impl Tally {
    fn add(&mut self, got: Option<String>, intended: &str) {
        self.typos += 1;
        match got {
            Some(word) if word.to_lowercase() == intended => self.right += 1,
            Some(_) => self.wrong += 1,
            None => {}
        }
    }
    fn report(&self, name: &str) -> String {
        let share = |n: u32| 100.0 * f64::from(n) / f64::from(self.typos.max(1));
        format!("{name}: right {:.1} %, wrong {:.2} % of {}", share(self.right), share(self.wrong), self.typos)
    }
}

fn main() {
    let repo = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let dictionaries = std::env::var("TASTRA_DICTIONARY_DIRS").unwrap_or_else(|_| "/usr/share/hunspell".into());
    let languages: Vec<String> = std::env::args().skip(1).collect();
    let sigma: f64 = std::env::var("SIGMA").ok().and_then(|s| s.parse().ok()).unwrap_or(0.25);
    for language in if languages.is_empty() { vec!["en".to_string()] } else { languages } {
        let paths = Paths {
            dictionaries: dictionaries.split(':').map(PathBuf::from).collect(),
            frequency: vec![repo.join("data/frequency")],
            bigrams: vec![repo.join("data/bigrams")],
            blocklist: vec![repo.join("data/blocklist")],
            ..Paths::default()
        };
        let started = Instant::now();
        let mut lexicon = Lexicon::new(paths);
        lexicon.set_language(&language);
        lexicon.wait_for_dictionary(None);
        let load = started.elapsed();
        let memory = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let memory = memory.lines().find(|line| line.starts_with("VmRSS")).map_or("?", |line| line[6..].trim()).to_string();
        if !lexicon.has_system_dictionary() {
            println!("{language}: no Hunspell dictionary in {dictionaries}");
            continue;
        }
        let min_length: usize = std::env::var("MIN_LENGTH").ok().and_then(|s| s.parse().ok()).unwrap_or(3);
        let rows = rows(&language);
        lexicon.set_keyboard_rows(&rows);
        let centres = centres(&rows);
        let list = std::fs::read_to_string(repo.join(format!("data/frequency/{language}.txt"))).unwrap();
        let valid: Vec<&str> =
            list.lines().filter(|word| word.chars().all(|c| centres.contains_key(&c)) && lexicon.has_word(word)).collect();
        let frequent: Vec<&str> = valid.iter().copied().filter(|word| word.chars().count() >= min_length).take(3000).collect();
        let rare: Vec<&str> = valid.iter().copied().skip(valid.len() * 3 / 5).step_by(15).take(700).collect();
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let keys: Vec<(char, (f64, f64))> = centres.iter().map(|(key, centre)| (*key, *centre)).collect();
        let neighbours = |letter: char| -> Vec<char> {
            let at = centres[&letter];
            keys.iter()
                .filter(|(key, c)| *key != letter && (c.0 - at.0).powi(2) + (c.1 - at.1).powi(2) <= 2.25)
                .map(|(key, _)| *key)
                .collect()
        };

        // Taps with Gaussian noise; the offsets are passed on as from the screen.
        let mut taps = Tally::default();
        let mut slow = std::time::Duration::ZERO;
        for word in &frequent {
            let mut typed = String::new();
            let mut offsets = Vec::new();
            for letter in word.chars() {
                let centre = centres[&letter];
                let touch = (centre.0 + random.gaussian() * sigma, centre.1 + random.gaussian() * sigma);
                let (key, at) = keys
                    .iter()
                    .min_by(|a, b| {
                        let d = |k: &(char, (f64, f64))| (k.1 .0 - touch.0).powi(2) + (k.1 .1 - touch.1).powi(2);
                        d(a).total_cmp(&d(b))
                    })
                    .unwrap();
                typed.push(*key);
                offsets.push(((touch.0 - at.0).clamp(-0.5, 0.5), (touch.1 - at.1).clamp(-0.5, 0.5)));
            }
            // A slip that gives another word ("the" -> "they") cannot be
            // seen without the sentence: not counted, as in the Qt figures.
            if typed != *word && !lexicon.has_word(&typed) {
                lexicon.set_touch_offsets(&offsets);
                let timer = Instant::now();
                let got = lexicon.best_correction(&typed, "");
                slow = slow.max(timer.elapsed());
                taps.add(got, word);
            }
        }
        lexicon.set_touch_offsets(&[]);

        // One seeded edit a word, two rounds.
        let mut edits = Tally::default();
        for word in frequent.iter().take(1500).chain(frequent.iter().take(1500)) {
            let mut letters: Vec<char> = word.chars().collect();
            let at = random.below(letters.len());
            match random.below(4) {
                0 => match neighbours(letters[at]).as_slice() {
                    [] => continue,
                    near => letters[at] = near[random.below(near.len())],
                },
                1 if at + 1 < letters.len() => letters.swap(at, at + 1),
                2 => drop(letters.remove(at)),
                3 => match neighbours(letters[at]).as_slice() {
                    [] => continue,
                    near => letters.insert(at, near[random.below(near.len())]),
                },
                _ => continue,
            }
            let typed: String = letters.into_iter().collect();
            if typed != *word && !lexicon.has_word(&typed) {
                edits.add(lexicon.best_correction(&typed, ""), word);
            }
        }

        // Two words run together, and with a letter above the space bar.
        let above_space: Vec<char> = keys.iter().filter(|(_, c)| c.1 == 2.0 && c.0 > 3.3 && c.0 < 7.4).map(|(key, _)| *key).collect();
        let pairs = &valid[..2000];
        let (mut joined, mut mistyped) = (Tally::default(), Tally::default());
        for _ in 0..1500 {
            let (first, second) = (pairs[random.below(pairs.len())], pairs[random.below(pairs.len())]);
            let both = format!("{first} {second}");
            let run = format!("{first}{second}");
            if !lexicon.has_word(&run) {
                joined.add(lexicon.best_correction(&run, ""), &both);
            }
            let letter = above_space[random.below(above_space.len())];
            let slipped = format!("{first}{letter}{second}");
            // Ambiguous by construction ("thendark"): skipped.
            let ambiguous = lexicon.has_word(&format!("{first}{letter}")) || lexicon.has_word(&format!("{letter}{second}"));
            if !ambiguous && !lexicon.has_word(&slipped) {
                mistyped.add(lexicon.best_correction(&slipped, ""), &both);
            }
        }

        // A capital alone ("monday" -> "Monday") is not a change of the word.
        let changed = |words: &[&str]| {
            words.iter().filter(|word| lexicon.best_correction(word, "").is_some_and(|got| got.to_lowercase() != **word)).count()
        };
        let all = &valid[..2000];
        println!(
            "{language} (loaded in {load:.0?}, process {memory}, sigma {sigma}, slowest Space {slow:.1?})\n  {}\n  {}\n  {}\n  {}\n  valid words changed: {} of {} frequent, {} of {} rare",
            taps.report("noisy taps"),
            edits.report("single edits"),
            joined.report("two words, no space"),
            mistyped.report("two words, letter for space"),
            changed(all),
            all.len(),
            changed(&rare),
            rare.len(),
        );
    }
}
