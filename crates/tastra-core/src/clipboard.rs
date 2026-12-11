// SPDX-License-Identifier: GPL-3.0-or-later

//! The clipboard history as on Gboard (the Qt version's
//! `clipboardhistory.cpp`): copied texts and images are kept for an hour,
//! pinned ones until unpinned; only pinned ones are written to disk (their
//! texts in the settings, their images as files). And Gboard's "paste
//! sections of text": the addresses, numbers and dates found in a copy.

use std::path::{Path, PathBuf};
use std::rc::Rc;

/// An item that is an image: this mark, its SHA-1, an extension.
pub const IMAGE_MARK: &str = "\u{E000}image:";
const IMAGE_TYPES: [(&str, &str); 5] =
    [("image/png", "png"), ("image/jpeg", "jpg"), ("image/webp", "webp"), ("image/gif", "gif"), ("image/bmp", "bmp")];
/// Unpinned images kept, and the largest kept.
pub const MAX_IMAGES: usize = 5;
pub const MAX_IMAGE_BYTES: usize = 24 * 1024 * 1024;
const LIFETIME_MS: u64 = 60 * 60 * 1000;
const LIMIT: usize = 20;

/// What the clipboard holds, as the backend reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Content {
    #[default]
    Empty,
    Text(String),
    /// A copied image or screenshot and its type.
    Image(Rc<Vec<u8>>, String),
    /// A password manager's secret: pasted on request, never kept or shown.
    Secret(String),
}

/// What the keyboard asks of the clipboard.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    SetText(String),
    SetImage(Rc<Vec<u8>>, String),
}

#[derive(Clone, Debug)]
struct Item {
    text: String,
    captured: u64,
    pinned: bool,
    /// Images only; a pinned one from disk is read when needed.
    image: Option<Rc<Vec<u8>>>,
}

#[derive(Debug, Default)]
pub struct History {
    enabled: bool,
    items: Vec<Item>,
    /// Where pinned images are kept (the first is written to).
    image_dirs: Vec<PathBuf>,
}

pub fn is_image(item: &str) -> bool {
    item.starts_with(IMAGE_MARK)
}

pub fn image_key(data: &[u8], mime: &str) -> String {
    let extension = IMAGE_TYPES.iter().find(|(type_, _)| *type_ == mime).map_or("png", |(_, extension)| extension);
    format!("{IMAGE_MARK}{}.{extension}", sha1_hex(data))
}

pub fn image_mime(key: &str) -> &'static str {
    let extension = key.rsplit('.').next().unwrap_or_default();
    IMAGE_TYPES.iter().find(|(_, have)| *have == extension).map_or("image/png", |(mime, _)| mime)
}

/// The file name of an image key, only if it is "<40 hex>.<ext>".
fn image_file_name(key: &str) -> Option<&str> {
    let name = key.strip_prefix(IMAGE_MARK)?;
    let (hash, extension) = name.split_once('.')?;
    let ok = hash.len() == 40
        && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && (3..=4).contains(&extension.len())
        && extension.bytes().all(|b| b.is_ascii_lowercase());
    ok.then_some(name)
}

impl History {
    /// `pinned`: the pinned items of the settings; `image_dirs`: where their
    /// images are (the first is where new pins are written).
    pub fn new(enabled: bool, pinned: &[String], image_dirs: Vec<PathBuf>) -> History {
        let mut history = History { enabled, items: Vec::new(), image_dirs };
        for text in pinned.iter().filter(|text| !text.is_empty()) {
            if is_image(text) && history.image_path(text).is_none() {
                continue; // its file is gone
            }
            history.items.push(Item { text: text.clone(), captured: 0, pinned: true, image: None });
        }
        history
    }

    fn image_path(&self, key: &str) -> Option<PathBuf> {
        let name = image_file_name(key)?;
        self.image_dirs.iter().map(|dir| dir.join(name)).find(|path| path.exists())
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Off: the unpinned items go.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.items.retain(|item| item.pinned);
        }
    }

    /// The pinned items, for the settings.
    pub fn pinned(&self) -> Vec<String> {
        self.items.iter().filter(|item| item.pinned).map(|item| item.text.clone()).collect()
    }

    fn expire(&mut self, now: u64) {
        self.items.retain(|item| item.pinned || item.captured + LIFETIME_MS > now);
    }

    fn put_first(&mut self, text: String, image: Option<Rc<Vec<u8>>>, now: u64) {
        let pinned = self.items.iter().position(|item| item.text == text).map(|at| self.items.remove(at).pinned);
        self.items.insert(0, Item { text, captured: now, pinned: pinned.unwrap_or(false), image });
        self.expire(now);
        let mut images = 0;
        let mut unpinned = 0;
        self.items.retain(|item| {
            if item.pinned {
                return true;
            }
            if is_image(&item.text) {
                images += 1;
                if images > MAX_IMAGES {
                    return false;
                }
            }
            unpinned += 1;
            unpinned <= LIMIT
        });
    }

    /// A copied text (trimmed, at most 4000 characters).
    pub fn capture(&mut self, text: &str, now: u64) {
        if !self.enabled {
            return;
        }
        let value: String = text.replace('\0', "\u{FFFD}").trim().chars().take(4000).collect();
        if !value.is_empty() {
            self.put_first(value, None, now);
        }
    }

    /// A copied image or screenshot.
    pub fn capture_image(&mut self, data: &[u8], mime: &str, now: u64) {
        if !self.enabled || data.is_empty() || data.len() > MAX_IMAGE_BYTES {
            return;
        }
        self.put_first(image_key(data, mime), Some(Rc::new(data.to_vec())), now);
    }

    /// Pinned items first, then the newest unpinned ones.
    pub fn items(&mut self, now: u64) -> Vec<String> {
        self.expire(now);
        let pinned = self.items.iter().filter(|item| item.pinned);
        let recent = self.items.iter().filter(|item| !item.pinned);
        pinned.chain(recent).map(|item| item.text.clone()).collect()
    }

    /// An image's bytes (read from disk for a pin of an earlier session).
    pub fn image_data(&mut self, key: &str) -> Option<Rc<Vec<u8>>> {
        let path = self.image_path(key);
        let item = self.items.iter_mut().find(|item| item.text == key && is_image(key))?;
        if item.image.is_none() {
            let data = std::fs::read(path?).ok().filter(|data| data.len() <= MAX_IMAGE_BYTES)?;
            item.image = Some(Rc::new(data));
        }
        item.image.clone()
    }

    pub fn is_pinned(&self, text: &str) -> bool {
        self.items.iter().any(|item| item.text == text && item.pinned)
    }

    /// Pins or unpins; unpinning restarts the hour. A pinned image is written
    /// to disk, an unpinned one's file removed.
    pub fn set_pinned(&mut self, text: &str, pinned: bool, now: u64) {
        if is_image(text) && !pinned {
            self.image_data(text); // read before the file goes
            if let Some(path) = self.image_path(text) {
                let _ = std::fs::remove_file(path);
            }
        }
        let Some(item) = self.items.iter_mut().find(|item| item.text == text) else { return };
        if item.pinned == pinned {
            return;
        }
        if pinned && is_image(text) {
            if let (Some(data), Some(dir), Some(name)) = (&item.image, self.image_dirs.first(), image_file_name(text)) {
                write_file(dir, name, data);
            }
        }
        item.pinned = pinned;
        item.captured = now;
    }

    pub fn remove(&mut self, text: &str) {
        let Some(at) = self.items.iter().position(|item| item.text == text) else { return };
        if self.items.remove(at).pinned && is_image(text) {
            if let Some(path) = self.image_path(text) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    pub fn clear(&mut self) {
        for item in std::mem::take(&mut self.items) {
            if item.pinned && is_image(&item.text) {
                if let Some(path) = self.image_path(&item.text) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
}

fn write_file(dir: &Path, name: &str, data: &[u8]) {
    let path = dir.join(name);
    if path.exists() || std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let temporary = dir.join(format!(".{name}.part"));
    if std::fs::write(&temporary, data).is_ok() {
        let _ = std::fs::rename(&temporary, &path);
    }
}

/// SHA-1 (FIPS 180-4) as 40 hex digits: the Qt version's image keys.
pub fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        for (have, add) in h.iter_mut().zip([a, b, c, d, e]) {
            *have = have.wrapping_add(add);
        }
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

/// Gboard's "paste sections of text": the e-mail addresses, web addresses,
/// phone numbers, numeric dates and times and other numbers of a copied
/// text, at most `limit`, in that order, none twice, none inside an earlier
/// one, never the whole text (the Qt version's regular expressions, by hand).
pub fn parts(text: &str, limit: usize) -> Vec<String> {
    let whole = text.trim();
    let mut parts: Vec<String> = Vec::new();
    if whole.is_empty() || limit == 0 {
        return parts;
    }
    let chars: Vec<char> = whole.chars().take(20000).collect();
    let consider = |part: String, parts: &mut Vec<String>| {
        let part = part.trim().to_string();
        if part.chars().count() < 3 || part == whole || parts.len() >= limit || parts.iter().any(|kept| kept.contains(&part)) {
            return;
        }
        parts.push(part);
    };
    let found: [Vec<String>; 6] = [emails(&chars), urls(&chars), phones(&chars), dates(&chars), times(&chars), numbers(&chars)];
    for list in found {
        for part in list {
            if parts.len() >= limit {
                return parts;
            }
            consider(part, &mut parts);
        }
    }
    parts
}

fn ascii_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn at(chars: &[char], i: isize) -> Option<char> {
    usize::try_from(i).ok().and_then(|i| chars.get(i).copied())
}

fn emails(chars: &[char]) -> Vec<String> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    let mut next = 0;
    for (i, c) in chars.iter().enumerate() {
        if *c != '@' || i < next {
            continue;
        }
        let mut start = i;
        while start > next && (word(chars[start - 1]) || ".%+-".contains(chars[start - 1])) {
            start -= 1;
        }
        if start == i {
            continue;
        }
        let mut end = i + 1;
        while end < chars.len() && (word(chars[end]) || chars[end] == '.' || chars[end] == '-') {
            end += 1;
        }
        // The domain ends with a dot and two letters or more.
        let domain = &chars[i + 1..end];
        let mut best = None;
        for (dot, c) in domain.iter().enumerate() {
            if *c != '.' || dot == 0 || domain[dot - 1] == '.' {
                continue;
            }
            let letters = domain[dot + 1..].iter().take_while(|c| c.is_alphabetic()).count();
            if letters >= 2 {
                best = Some(dot + 1 + letters);
            }
        }
        if let Some(length) = best {
            if domain[0] != '.' && !domain[..length].windows(2).any(|pair| pair == ['.', '.']) {
                found.push(chars[start..i + 1 + length].iter().collect());
                next = i + 1 + length;
            }
        }
    }
    found
}

fn urls(chars: &[char]) -> Vec<String> {
    let mut found = Vec::new();
    let mut i = 0;
    let lower: Vec<char> = chars.iter().flat_map(|c| c.to_lowercase()).collect();
    if lower.len() != chars.len() {
        return found; // a letter that changes length in lowercase: rare, skipped
    }
    while i < chars.len() {
        let rest: String = lower[i..chars.len().min(i + 8)].iter().collect();
        let prefix = ["https://", "http://", "www."].iter().find(|prefix| rest.starts_with(**prefix));
        let Some(prefix) = prefix else {
            i += 1;
            continue;
        };
        let mut end = i + prefix.len();
        while end < chars.len() && !chars[end].is_whitespace() && !"<>\"'«»".contains(chars[end]) {
            end += 1;
        }
        if end == i + prefix.len() {
            i += 1;
            continue;
        }
        let mut url: String = chars[i..end].iter().collect();
        while url.ends_with(|c| ".,;:!?)]}".contains(c)) {
            url.pop();
        }
        found.push(url);
        i = end;
    }
    found
}

fn phones(chars: &[char]) -> Vec<String> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let before = at(chars, i as isize - 1);
        let starts = (c == '+' && at(chars, i as isize + 1).is_some_and(|d| d.is_ascii_digit())) || c.is_ascii_digit();
        if !starts || before.is_some_and(|b| ascii_word(b) || b == '+') {
            i += 1;
            continue;
        }
        let first = if c == '+' { i + 1 } else { i };
        let mut end = first + 1;
        while end < chars.len() && (chars[end].is_ascii_digit() || " ()./-".contains(chars[end])) {
            end += 1;
        }
        // The last digit with no word character after it, at least five
        // characters after the first digit.
        let last = (first + 6..end).rev().find(|k| chars[*k].is_ascii_digit() && !at(chars, *k as isize + 1).is_some_and(ascii_word));
        match last {
            Some(last) => {
                let number: String = chars[i..=last].iter().collect();
                let digits = number.chars().filter(char::is_ascii_digit).count();
                let date = dates(&number.trim().chars().collect::<Vec<_>>()).first().is_some_and(|d| *d == number.trim());
                if (7..=15).contains(&digits) && !date {
                    found.push(number);
                }
                i = last + 1;
            }
            None => i += 1,
        }
    }
    found
}

/// Digits from `i`: how many (at most `max`).
fn digits_at(chars: &[char], i: usize, max: usize) -> usize {
    chars[i.min(chars.len())..].iter().take(max).take_while(|c| c.is_ascii_digit()).count()
}

fn dates(chars: &[char]) -> Vec<String> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() || at(chars, i as isize - 1).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
            continue;
        }
        let end = date_at(chars, i);
        match end {
            Some(end) => {
                found.push(chars[i..end].iter().collect());
                i = end;
            }
            None => i += 1,
        }
    }
    found
}

/// A date starting at `i`: where it ends.
fn date_at(chars: &[char], i: usize) -> Option<usize> {
    let not_digit_at = |end: usize| !chars.get(end).is_some_and(char::is_ascii_digit);
    // 2026-10-08
    if digits_at(chars, i, 5) == 4 && chars.get(i + 4) == Some(&'-') {
        let month = digits_at(chars, i + 5, 3);
        if (1..=2).contains(&month) && chars.get(i + 5 + month) == Some(&'-') {
            let day = digits_at(chars, i + 6 + month, 3);
            let end = i + 6 + month + day;
            if (1..=2).contains(&day) && not_digit_at(end) {
                return Some(end);
            }
        }
    }
    // 12.03.2027, 12/3/27, 1-2-2026
    let day = digits_at(chars, i, 3);
    if !(1..=2).contains(&day) {
        return None;
    }
    let separator = *chars.get(i + day)?;
    if !"./-".contains(separator) {
        return None;
    }
    let month = digits_at(chars, i + day + 1, 3);
    if !(1..=2).contains(&month) {
        return None;
    }
    let second = *chars.get(i + day + 1 + month)?;
    if !"./-".contains(second) {
        return None;
    }
    let start = i + day + 2 + month;
    let year = digits_at(chars, start, 5);
    for length in [4, 2] {
        if year >= length && not_digit_at(start + length) {
            return Some(start + length);
        }
    }
    None
}

fn times(chars: &[char]) -> Vec<String> {
    let mut found = Vec::new();
    for i in 0..chars.len() {
        if !chars[i].is_ascii_digit() || at(chars, i as isize - 1).is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        let hours = digits_at(chars, i, 3);
        if hours == 0 || hours > 2 || chars.get(i + hours) != Some(&':') {
            continue;
        }
        let h: u32 = chars[i..i + hours].iter().collect::<String>().parse().unwrap_or(99);
        let m = i + hours + 1;
        let ok_minutes = digits_at(chars, m, 3) == 2 && chars[m] <= '5';
        if h <= 23 && ok_minutes {
            found.push(chars[i..m + 2].iter().collect());
        }
    }
    found
}

fn numbers(chars: &[char]) -> Vec<String> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let count = digits_at(chars, i, usize::MAX);
        let before = at(chars, i as isize - 1);
        if count < 3 || before.is_some_and(|b| ascii_word(b) || b == '.' || b == ',') {
            i += count.max(1);
            continue;
        }
        let mut end = i + count;
        if chars.get(end).is_some_and(|c| *c == '.' || *c == ',') && digits_at(chars, end + 1, usize::MAX) > 0 {
            end += 1 + digits_at(chars, end + 1, usize::MAX);
        }
        if !chars.get(end).is_some_and(|c| ascii_word(*c)) {
            found.push(chars[i..end].iter().collect());
        }
        i = end;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_is_sha1() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let long = vec![b'a'; 1000];
        assert_eq!(sha1_hex(&long), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
    }

    #[test]
    fn parts_as_in_the_qt_version() {
        let p = |text: &str| parts(text, 3);
        assert_eq!(p("Write to anna.k@example.org or call +49 151 2345 6789."), ["anna.k@example.org", "+49 151 2345 6789"]);
        assert_eq!(
            p("See https://kde.org/plasma-desktop/, (www.archlinux.org)."),
            ["https://kde.org/plasma-desktop/", "www.archlinux.org"]
        );
        assert_eq!(p("Termin am 12.03.2027 um 14:30, Raum 4711"), ["12.03.2027", "14:30", "4711"]);
        assert_eq!(p("Ваш код: 583920"), ["583920"]);
        assert_eq!(p("Order 2026-10-08, total 149.90"), ["2026-10-08", "149.90"]);
        assert!(p("anna.k@example.org").is_empty());
        assert!(p("I have 2 cats and 12 fish").is_empty());
        assert!(p("").is_empty());
        assert_eq!(p("Ring 0441 123456 now"), ["0441 123456"]);
        assert_eq!(p("a https://x.org/item/123456 b"), ["https://x.org/item/123456"]);
        assert_eq!(parts("1111 2222 3333 4444 5555 x", 3).len(), 3);
    }

    #[test]
    fn an_hour_unless_pinned() {
        let dir = std::env::temp_dir().join(format!("tastra-clip-{}", std::process::id()));
        let mut h = History::new(true, &[], vec![dir.clone()]);
        h.capture("one", 0);
        h.capture("two", 0);
        h.capture(" one ", 0);
        assert_eq!(h.items(0), ["one", "two"]);
        h.set_pinned("two", true, 10);
        assert_eq!(h.items(10), ["two", "one"], "pinned first");
        assert_eq!(h.items(LIFETIME_MS + 5), ["two"]);
        assert_eq!(h.pinned(), ["two"]);
        // Images: kept under a key; a pinned one is written and read back.
        let png = b"\x89PNG fake".to_vec();
        h.capture_image(&png, "image/png", 100);
        let key = image_key(&png, "image/png");
        assert!(is_image(&key) && key.ends_with(".png"));
        assert_eq!(image_mime(&image_key(b"x", "image/jpeg")), "image/jpeg");
        h.set_pinned(&key, true, 200);
        let mut again = History::new(true, &h.pinned(), vec![dir.clone()]);
        assert_eq!(again.items(0), [key.as_str(), "two"]);
        assert_eq!(again.image_data(&key).as_deref(), Some(&png));
        again.remove(&key);
        assert!(History::new(true, std::slice::from_ref(&key), vec![dir.clone()]).items(0).is_empty(), "its file is gone");
        // At most five unpinned images, twenty items.
        for n in 0..30u8 {
            h.capture_image(&[n], "image/png", 300);
            h.capture(&format!("text {n}"), 300);
        }
        let items = h.items(300);
        assert_eq!(items.iter().filter(|item| is_image(item)).count(), 1 + MAX_IMAGES, "the pinned one too");
        assert_eq!(items.len(), 2 + LIMIT);
        h.set_enabled(false);
        h.capture("off", 400);
        assert_eq!(h.items(400).len(), 2, "only the pins stay");
        h.clear();
        let _ = std::fs::remove_dir_all(dir);
    }
}
