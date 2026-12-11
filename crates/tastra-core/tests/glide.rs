// SPDX-License-Identifier: GPL-3.0-or-later

//! Glide typing from the finger's path (SHARK2 / LatinIME gesture style;
//! port of `tests/tst_glide.cpp`): the path is compared with each candidate
//! word's ideal path through its key centres, so keys the finger merely
//! crosses cost little. Paths here are synthetic, generated from the same
//! key geometry with seeded noise.

mod common;

use common::{centres, human_path_for, lexicon, path_for, rows, KEY_WIDTH};
use tastra_core::glide::{ideal_path, Point};
use tastra_core::lexicon::Lexicon;

const ENGLISH: [&str; 40] = [
    "hello", "world", "the", "and", "you", "that", "have", "with", "this", "what", "great", "thanks", "please", "people", "because",
    "really", "think", "about", "would", "there", "right", "going", "little", "make", "time", "good", "know", "just", "like", "want",
    "work", "home", "today", "night", "love", "friend", "school", "water", "money", "phone",
];
const RUSSIAN: [&str; 16] = [
    "привет",
    "спасибо",
    "хорошо",
    "сейчас",
    "сегодня",
    "может",
    "когда",
    "потому",
    "работа",
    "человек",
    "время",
    "дома",
    "завтра",
    "вопрос",
    "деньги",
    "понимаю",
];

fn decode(lexicon: &Lexicon, path: &[Point], language: &str) -> String {
    lexicon.decode_glide_path(path, &centres(language), KEY_WIDTH, "", 1).pop().unwrap_or_default()
}

/// The share of the words read back over five differently seeded rounds,
/// and the misses. The Qt tests ran one round with Qt's random generator
/// and one round of 16 words swings by several words, so the limits here
/// are for the mean with this generator. The decoder itself answers exactly
/// as the Qt one does: 2400 paths gave the same four readings in both
/// (`examples/parity.rs`, tools/parity).
fn accuracy(lexicon: &Lexicon, language: &str, words: &[&str], path: impl Fn(&str, u32) -> Vec<Point>) -> (f64, Vec<String>) {
    const ROUNDS: u32 = 5;
    let mut misses = Vec::new();
    for round in 0..ROUNDS {
        for (i, word) in words.iter().enumerate() {
            let decoded = decode(lexicon, &path(word, round * 1000 + i as u32 + 8), language);
            if decoded.to_lowercase() != *word {
                misses.push(format!("{word}->{decoded}"));
            }
        }
    }
    let rate = 1.0 - misses.len() as f64 / (words.len() as u32 * ROUNDS) as f64;
    (rate, misses)
}

#[test]
fn ideal_path_skips_repeats_and_apostrophes() {
    let centres = centres("en");
    assert_eq!(ideal_path("hello", &centres).len(), 4); // h e l o
    assert_eq!(ideal_path("don't", &centres).len(), 4); // d o n t
                                                        // A letter without a key is glided over its base letter's key.
    assert_eq!(ideal_path("hällo", &centres), ideal_path("hallo", &centres));
    assert!(ideal_path("h2o", &centres).is_empty()); // no 2 key
}

#[test]
fn crossing_extra_keys_does_not_lose_the_word() {
    // The path that failed with the key-sequence decoder: straight strokes
    // h -> e -> l -> o cross g, r, t, j and k on the way.
    let lexicon = lexicon("en");
    let mut path = path_for("hello", &centres("en"), 0.0, 1);
    assert_eq!(decode(&lexicon, &path, "en"), "hello");
    // A start or end slightly off the key still counts.
    let last = path.len() - 1;
    path[0] = (path[0].0 + 0.4 * KEY_WIDTH, path[0].1 - 0.3 * KEY_WIDTH);
    path[last] = (path[last].0 - 0.4 * KEY_WIDTH, path[last].1 + 0.3 * KEY_WIDTH);
    assert_eq!(decode(&lexicon, &path, "en"), "hello");
}

#[test]
fn common_words_from_clean_and_shaky_paths() {
    let english = lexicon("en");
    let (clean, misses) = accuracy(&english, "en", &ENGLISH, |word, seed| path_for(word, &centres("en"), 0.12, seed));
    assert!(clean >= 0.95, "{clean} {misses:?}");
    let (shaky, misses) = accuracy(&english, "en", &ENGLISH, |word, seed| path_for(word, &centres("en"), 0.32, seed));
    assert!(shaky >= 0.85, "{shaky} {misses:?}");
    // Cyrillic words too.
    let russian = lexicon("ru");
    let (rate, misses) = accuracy(&russian, "ru", &RUSSIAN, |word, seed| path_for(word, &centres("ru"), 0.25, seed));
    assert!(rate >= 0.85, "{rate} {misses:?}");
}

#[test]
fn corners_cut_as_real_fingers_do() {
    // A finger turns before it reaches the middle keys and draws a curve,
    // not straight strokes: the keys of "the" or "привет" can lie most of a
    // key away from the path. Such words used to be dropped before scoring
    // (a key more than one key width off), or lost to their letters'
    // distance alone.
    let english = lexicon("en");
    let (tidy, misses) = accuracy(&english, "en", &ENGLISH, |word, seed| human_path_for(word, &centres("en"), 0.15, 0.3, seed));
    assert!(tidy >= 0.95, "{tidy} {misses:?}");
    let (sloppy, misses) = accuracy(&english, "en", &ENGLISH, |word, seed| human_path_for(word, &centres("en"), 0.25, 0.5, seed));
    assert!(sloppy >= 0.82, "{sloppy} {misses:?}");
    let russian = lexicon("ru");
    let (rate, misses) = accuracy(&russian, "ru", &RUSSIAN, |word, seed| human_path_for(word, &centres("ru"), 0.25, 0.5, seed));
    // Measured 0.775 (Qt's own round happened to read all 16; over many
    // rounds both versions read about four in five of these).
    assert!(rate >= 0.7, "{rate} {misses:?}");
}

#[test]
fn a_short_slide_is_not_a_long_word() {
    // A slide from one key to its neighbour, as a sloppy tap can be: its
    // keys lie near the slide, but a word whose path runs far longer
    // ("jk" -> "junk", "ва" -> "вывеска") was not glided.
    for language in ["en", "de", "ru", "uk"] {
        let lexicon = lexicon(language);
        let centres = centres(language);
        for row in rows(language) {
            let letters: Vec<char> = row.chars().collect();
            for pair in letters.windows(2) {
                let (a, b) = (centres[&pair[0]], centres[&pair[1]]);
                let path: Vec<Point> =
                    (0..=10).map(|step| (a.0 + (b.0 - a.0) * f64::from(step) / 10.0, a.1 + (b.1 - a.1) * f64::from(step) / 10.0)).collect();
                let decoded = decode(&lexicon, &path, language);
                assert!(decoded.chars().count() <= 3, "{language} {pair:?} -> {decoded}");
            }
        }
    }
}

#[test]
fn nothing_for_a_tiny_or_missing_path() {
    let lexicon = lexicon("en");
    let centres = centres("en");
    assert!(lexicon.decode_glide_path(&[], &centres, KEY_WIDTH, "", 1).is_empty());
    assert!(lexicon.decode_glide_path(&[centres[&'h']], &centres, KEY_WIDTH, "", 1).is_empty());
    assert!(lexicon.decode_glide_path(&path_for("hello", &centres, 0.0, 1), &Default::default(), KEY_WIDTH, "", 1).is_empty());
}
