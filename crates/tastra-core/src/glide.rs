// SPDX-License-Identifier: GPL-3.0-or-later

//! Geometry of glide typing (port of `glidegeometry.cpp`): the finger's path
//! against the path a word would ideally take over the key centres.

use std::collections::HashMap;

pub type Point = (f64, f64);

pub fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

pub fn length(path: &[Point]) -> f64 {
    path.windows(2).map(|pair| distance(pair[0], pair[1])).sum()
}

/// `n` points evenly spaced along the path.
pub fn resample(path: &[Point], n: usize) -> Vec<Point> {
    let (Some(&first), Some(&last)) = (path.first(), path.last()) else { return Vec::new() };
    match n {
        0 => return Vec::new(),
        1 => return vec![first],
        _ => {}
    }
    let mut cumulative = vec![0.0; path.len()];
    for i in 1..path.len() {
        cumulative[i] = cumulative[i - 1] + distance(path[i - 1], path[i]);
    }
    let total = cumulative[path.len() - 1];
    if total <= 0.0 {
        return vec![first; n];
    }
    let mut out = Vec::with_capacity(n);
    let mut segment = 1;
    for k in 0..n {
        let target = total * k as f64 / (n - 1) as f64;
        while segment < path.len() - 1 && cumulative[segment] < target {
            segment += 1;
        }
        let start = cumulative[segment - 1];
        let span = cumulative[segment] - start;
        let t = if span > 0.0 { ((target - start) / span).clamp(0.0, 1.0) } else { 0.0 };
        let (a, b) = (path[segment - 1], path[segment]);
        out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
    }
    out[n - 1] = last;
    out
}

/// A letter without its own key is typed on its base letter's key
/// (long press): ё on е, ß on s, ü on u, ґ on г.
fn base_letter(c: char) -> char {
    match c {
        'ё' => 'е',
        'ґ' => 'г',
        'ß' => 's',
        'ä' | 'à' | 'á' | 'â' => 'a',
        'ö' | 'ò' | 'ó' | 'ô' => 'o',
        'ü' | 'ù' | 'ú' | 'û' => 'u',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'ï' | 'î' | 'í' | 'ì' => 'i',
        'ç' => 'c',
        'ñ' => 'n',
        _ => c,
    }
}

/// The key centres a glide of the word passes; empty if a letter has no key.
pub fn ideal_path(word: &str, centres: &HashMap<char, Point>) -> Vec<Point> {
    let mut path = Vec::new();
    let mut previous = None;
    for c in word.chars().flat_map(char::to_lowercase) {
        if matches!(c, '\'' | '-' | '\u{2019}' | '\u{02BC}') {
            continue;
        }
        let Some(&centre) = centres.get(&c).or_else(|| centres.get(&base_letter(c))) else { return Vec::new() };
        if previous == Some(c) {
            continue; // a doubled letter is one key
        }
        previous = Some(c);
        path.push(centre);
    }
    path
}

/// How different two paths of the same number of points are in shape:
/// position and size are taken out first.
pub fn shape_distance(a: &[Point], b: &[Point]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return f64::INFINITY;
    }
    let normalised = |points: &[Point]| -> Vec<Point> {
        let n = points.len() as f64;
        let centre = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
        let span = |of: fn(&Point) -> f64| {
            let (low, high) = points.iter().map(of).fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| (low.min(v), high.max(v)));
            high - low
        };
        let scale = span(|p| p.0).max(span(|p| p.1)).max(1e-9);
        points.iter().map(|p| ((p.0 - centre.0) / scale, (p.1 - centre.1) / scale)).collect()
    };
    let (na, nb) = (normalised(a), normalised(b));
    na.iter().zip(&nb).map(|(p, q)| distance(*p, *q)).sum::<f64>() / na.len() as f64
}

pub fn distance_to_path(point: Point, path: &[Point]) -> f64 {
    match path {
        [] => f64::INFINITY,
        [only] => distance(point, *only),
        _ => path
            .windows(2)
            .map(|pair| {
                let (a, b) = (pair[0], pair[1]);
                let ab = (b.0 - a.0, b.1 - a.1);
                let squared = ab.0 * ab.0 + ab.1 * ab.1;
                let t = if squared > 0.0 { (((point.0 - a.0) * ab.0 + (point.1 - a.1) * ab.1) / squared).clamp(0.0, 1.0) } else { 0.0 };
                distance(point, (a.0 + ab.0 * t, a.1 + ab.1 * t))
            })
            .fold(f64::INFINITY, f64::min),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_the_ends_and_spaces_points_evenly() {
        let path = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
        let sampled = resample(&path, 5);
        assert_eq!(sampled, [(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (10.0, 5.0), (10.0, 10.0)]);
        assert_eq!(resample(&[(3.0, 4.0)], 3), [(3.0, 4.0); 3]);
        assert!(resample(&[], 3).is_empty());
    }

    #[test]
    fn a_word_passes_its_keys_once_and_base_letters_stand_in() {
        let centres: HashMap<char, Point> =
            [('h', (5.0, 1.0)), ('e', (2.0, 0.0)), ('l', (8.0, 1.0)), ('o', (8.5, 0.0)), ('u', (6.0, 0.0))].into();
        assert_eq!(ideal_path("Hello", &centres), [(5.0, 1.0), (2.0, 0.0), (8.0, 1.0), (8.5, 0.0)]);
        assert_eq!(ideal_path("hü", &centres), [(5.0, 1.0), (6.0, 0.0)]);
        assert!(ideal_path("hex", &centres).is_empty());
    }

    #[test]
    fn shape_ignores_place_and_size_and_distance_is_to_the_nearest_segment() {
        let a = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)];
        let moved: Vec<Point> = a.iter().map(|p| (p.0 * 3.0 + 7.0, p.1 * 3.0 - 2.0)).collect();
        assert!(shape_distance(&a, &moved) < 1e-12);
        assert!(shape_distance(&a, &[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)]) > 0.2);
        assert_eq!(distance_to_path((5.0, 3.0), &[(0.0, 0.0), (10.0, 0.0)]), 3.0);
        assert_eq!(distance_to_path((13.0, 4.0), &[(0.0, 0.0), (10.0, 0.0)]), 5.0);
    }
}
