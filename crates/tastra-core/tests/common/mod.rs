// SPDX-License-Identifier: GPL-3.0-or-later

//! Synthetic glide paths for tests (port of `tests/glidepaths.h`): key
//! centres as laid out on screen and a finger path through a word's keys
//! with seeded noise.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use tastra_core::glide::Point;
use tastra_core::lexicon::{Lexicon, Paths};

pub const KEY_WIDTH: f64 = 80.0;

pub fn repo(path: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join(path)
}

/// The bundled frequency lists, no Hunspell, no personal words.
pub fn bundled_lists() -> Paths {
    Paths { frequency: vec![repo("data/frequency")], blocklist: vec![repo("data/blocklist")], ..Paths::default() }
}

pub fn lexicon(language: &str) -> Lexicon {
    let mut lexicon = Lexicon::new(bundled_lists());
    lexicon.set_language(language);
    assert!(lexicon.wait_for_dictionary(Some(Duration::from_secs(20))));
    lexicon
}

pub fn rows(language: &str) -> [&'static str; 3] {
    match language {
        "de" => ["qwertzuiopü", "asdfghjklöä", "yxcvbnm"],
        "uk" => ["йцукенгшщзхї", "фівапролджє", "ячсмитьбю"],
        "ru" => ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю"],
        _ => ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
    }
}

/// The middle row is shifted by half a key, the bottom row by one and a
/// half (Shift sits on its left).
pub fn centres(language: &str) -> HashMap<char, Point> {
    let mut centres = HashMap::new();
    for (r, (row, offset)) in rows(language).iter().zip([0.0, 0.5, 1.5]).enumerate() {
        for (i, letter) in row.chars().enumerate() {
            centres.insert(letter, ((offset + i as f64 + 0.5) * KEY_WIDTH, (r as f64 + 0.5) * KEY_WIDTH * 1.3));
        }
    }
    centres
}

/// Small and repeatable (xorshift64*).
pub struct Random(u64);

impl Random {
    pub fn new(seed: u32) -> Random {
        Random(u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn unit(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn gaussian(&mut self) -> f64 {
        (-2.0 * self.unit().max(1e-12).ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
}

fn base_letter(c: char) -> char {
    match c {
        'ё' => 'е',
        'ґ' => 'г',
        'ß' => 's',
        'ä' => 'a',
        'ö' => 'o',
        'ü' => 'u',
        _ => c,
    }
}

/// The keys a glide of the word turns at: a letter without a key is glided
/// over its base letter's key, a doubled letter is one key.
fn corners(word: &str, centres: &HashMap<char, Point>, mut scatter: impl FnMut() -> Point) -> Vec<Point> {
    let mut corners = Vec::new();
    let mut previous = None;
    for letter in word.chars() {
        let key = if centres.contains_key(&letter) { letter } else { base_letter(letter) };
        let Some(centre) = centres.get(&key).filter(|_| previous != Some(key)) else { continue };
        previous = Some(key);
        let (dx, dy) = scatter();
        corners.push((centre.0 + dx, centre.1 + dy));
    }
    corners
}

/// Each corner lands up to `jitter` key widths off the centre; segments are
/// sampled every few pixels with a little tremor.
pub fn path_for(word: &str, centres: &HashMap<char, Point>, jitter: f64, seed: u32) -> Vec<Point> {
    let mut random = Random::new(seed);
    let mut noise = |amount: f64| (random.unit() * 2.0 - 1.0) * amount * KEY_WIDTH;
    let corners = corners(word, centres, || (noise(jitter), noise(jitter)));
    let mut path = Vec::new();
    for pair in corners.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let steps = ((((b.0 - a.0).hypot(b.1 - a.1)) / 6.0) as usize).max(2);
        for s in 0..steps {
            let t = s as f64 / steps as f64;
            path.push((a.0 + (b.0 - a.0) * t + noise(0.02), a.1 + (b.1 - a.1) * t + noise(0.02)));
        }
    }
    path.extend(corners.last());
    path
}

/// A more human glide: each corner lands with Gaussian scatter (`sigma` key
/// widths), interior corners are cut toward their neighbours' midpoint by
/// `cut` (at most 0.6 key widths: the finger turns before reaching the
/// key), and the corners are joined by a smooth Catmull-Rom curve instead
/// of straight strokes.
pub fn human_path_for(word: &str, centres: &HashMap<char, Point>, sigma: f64, cut: f64, seed: u32) -> Vec<Point> {
    let mut random = Random::new(seed);
    let corners = corners(word, centres, || (random.gaussian() * sigma * KEY_WIDTH, random.gaussian() * sigma * KEY_WIDTH * 0.8));
    if corners.len() < 2 {
        return corners;
    }
    let mut turned = corners.clone();
    for i in 1..corners.len() - 1 {
        let mut shift = (
            ((corners[i - 1].0 + corners[i + 1].0) / 2.0 - corners[i].0) * cut,
            ((corners[i - 1].1 + corners[i + 1].1) / 2.0 - corners[i].1) * cut,
        );
        let length = shift.0.hypot(shift.1);
        if length > 0.6 * KEY_WIDTH {
            shift = (shift.0 * 0.6 * KEY_WIDTH / length, shift.1 * 0.6 * KEY_WIDTH / length);
        }
        turned[i] = (corners[i].0 + shift.0, corners[i].1 + shift.1);
    }
    let last = turned.len() - 1;
    let mut path = Vec::new();
    for i in 0..last {
        let (p0, p1, p2, p3) = (turned[i.saturating_sub(1)], turned[i], turned[i + 1], turned[(i + 2).min(last)]);
        let steps = (((p2.0 - p1.0).hypot(p2.1 - p1.1) / 5.0) as usize).max(4);
        for s in 0..steps {
            let t = s as f64 / steps as f64;
            let (t2, t3) = (t * t, t * t * t);
            let spline = |p0: f64, p1: f64, p2: f64, p3: f64| {
                0.5 * (2.0 * p1 + (p2 - p0) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t3)
            };
            path.push((spline(p0.0, p1.0, p2.0, p3.0), spline(p0.1, p1.1, p2.1, p3.1)));
        }
    }
    path.push(turned[last]);
    path
}
