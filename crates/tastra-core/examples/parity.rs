// SPDX-License-Identifier: GPL-3.0-or-later

//! Writes typing cases and this port's answers to them, in the format a
//! small Qt program around the original `locallexicon.cpp` answers in, so
//! that `diff` shows every case where the two versions differ:
//!
//! ```text
//! cargo run --release -p tastra-core --example parity -- glide cases.tsv > rust.tsv
//! TASTRA_DICTIONARY_DIRS=… cargo run --release -p tastra-core --example parity -- typing cases.tsv > rust.tsv
//! ```

#[path = "../tests/common/mod.rs"]
mod common;

use std::fmt::Write as _;
use std::path::PathBuf;

use common::{centres, human_path_for, repo, rows, Random, KEY_WIDTH};
use tastra_core::glide::Point;
use tastra_core::lexicon::{Lexicon, Paths};

fn points(list: &[Point]) -> String {
    list.iter().map(|p| format!("{:.4},{:.4}", p.0, p.1)).collect::<Vec<_>>().join(";")
}

/// The points as the other program reads them back.
fn parsed(text: &str) -> Vec<Point> {
    let number = |field: Option<&str>| field.unwrap().parse::<f64>().unwrap();
    text.split(';').filter(|p| !p.is_empty()).map(|p| p.split(',')).map(|mut xy| (number(xy.next()), number(xy.next()))).collect()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mode, out) = (args.next().unwrap(), args.next().unwrap());
    let typing = mode == "typing";
    let mut cases = String::new();
    for language in ["en", "de", "ru", "uk"] {
        let dictionaries = std::env::var("TASTRA_DICTIONARY_DIRS").unwrap_or_default();
        let paths = Paths {
            dictionaries: if typing { dictionaries.split(':').map(PathBuf::from).collect() } else { Vec::new() },
            frequency: vec![repo("data/frequency")],
            bigrams: if typing { vec![repo("data/bigrams")] } else { Vec::new() },
            blocklist: vec![repo("data/blocklist")],
            ..Paths::default()
        };
        let mut lexicon = Lexicon::new(paths);
        lexicon.set_language(language);
        lexicon.wait_for_dictionary(None);
        lexicon.set_keyboard_rows(&rows(language));
        let centres = centres(language);
        let list = std::fs::read_to_string(repo(&format!("data/frequency/{language}.txt"))).unwrap();
        let words: Vec<&str> =
            list.lines().filter(|word| word.chars().count() >= 2 && word.chars().all(|c| centres.contains_key(&c))).collect();
        let mut random = Random::new(7);
        if !typing {
            let mut keys: Vec<(char, Point)> = centres.iter().map(|(key, centre)| (*key, *centre)).collect();
            keys.sort_by_key(|key| key.0);
            let layout: String = keys.iter().map(|(key, c)| format!("{key},{:.1},{:.1};", c.0, c.1)).collect();
            for (i, word) in words.iter().take(400).chain(words.iter().skip(5000).step_by(40).take(200)).enumerate() {
                let (sigma, cut) = [(0.15, 0.3), (0.25, 0.5), (0.0, 0.0)][i % 3];
                let path = points(&human_path_for(word, &centres, sigma, cut, i as u32));
                let _ = writeln!(cases, "G\t{language}\t{word}\t{path}\t{layout}");
                println!("{word}\t{}", lexicon.decode_glide_path(&parsed(&path), &centres, KEY_WIDTH, "", 4).join(","));
            }
            continue;
        }
        let keys: Vec<(char, Point)> = {
            // The geometry of `Lexicon::set_keyboard_rows`.
            let mut keys = Vec::new();
            for (r, row) in rows(language).iter().enumerate() {
                let n = row.chars().count() as f64;
                for (i, letter) in row.chars().enumerate() {
                    let x = if r < 2 { (i as f64 + 0.5) * (10.0 / n) } else { 1.25 + (i as f64 + 0.5) * (7.5 / n) };
                    keys.push((letter, (x, r as f64)));
                }
            }
            keys
        };
        let ask = |typed: &str, previous: &str, offsets: &[Point], lexicon: &mut Lexicon, cases: &mut String| {
            let written = points(offsets);
            let _ = writeln!(cases, "C\t{language}\t{typed}\t{previous}\t{written}");
            lexicon.set_touch_offsets(&parsed(&written));
            println!(
                "{typed}\t{}\t{}\t{}",
                lexicon.best_correction(typed, previous).unwrap_or_default(),
                lexicon.correction_preview(typed, previous).unwrap_or_default(),
                lexicon.suggestions(typed, previous, 3).join(",")
            );
        };
        for (i, word) in words.iter().take(1500).enumerate() {
            let previous = if i % 3 == 0 { words[(i * 7) % 200] } else { "" };
            // Typed exactly, as a prefix, with noisy taps, and with one edit.
            ask(word, previous, &[], &mut lexicon, &mut cases);
            let prefix: String = word.chars().take(1 + i % 4).collect();
            ask(&prefix, previous, &[], &mut lexicon, &mut cases);
            let (mut typed, mut offsets) = (String::new(), Vec::new());
            for letter in word.chars() {
                let centre = keys.iter().find(|key| key.0 == letter).unwrap().1;
                let touch = (centre.0 + random.gaussian() * 0.3, centre.1 + random.gaussian() * 0.3);
                let distance = |key: &(char, Point)| (key.1 .0 - touch.0).powi(2) + (key.1 .1 - touch.1).powi(2);
                let (key, at) = keys.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap();
                typed.push(*key);
                offsets.push(((touch.0 - at.0).clamp(-0.5, 0.5), (touch.1 - at.1).clamp(-0.5, 0.5)));
            }
            ask(&typed, previous, &offsets, &mut lexicon, &mut cases);
            let mut letters: Vec<char> = word.chars().collect();
            let at = (random.unit() * letters.len() as f64) as usize;
            match i % 4 {
                0 if at + 1 < letters.len() => letters.swap(at, at + 1),
                1 => drop(letters.remove(at)),
                2 => letters.insert(at, letters[at]),
                _ => letters[at] = keys[(random.unit() * keys.len() as f64) as usize].0,
            }
            ask(&letters.into_iter().collect::<String>(), previous, &[], &mut lexicon, &mut cases);
            // Two words run together.
            ask(&format!("{word}{}", words[(i * 13) % 1500]), "", &[], &mut lexicon, &mut cases);
            let _ = writeln!(cases, "N\t{language}\t{word}\t");
            println!("{word}\t{}", lexicon.next_words(word, 3).join(","));
        }
    }
    std::fs::write(out, cases).unwrap();
}
