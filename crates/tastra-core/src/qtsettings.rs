// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the settings file the Qt version wrote (QSettings, INI format), so
//! that the switch keeps the user's choices and what was learned. Only
//! reading: the Qt version's file is never changed.
//!
//! What QSettings writes (Qt 6, checked against `QSettings::setValue`):
//!
//! ```text
//! [General]                       keys without a group
//! language=ru
//! enabledLanguages=en, ru, uk     a list: ", " between the items
//! themeImage="file:///a, b.png"   quoted when it has a comma, a quote, ; or =
//! weird="@@at"                    a text starting with @ gets a second @
//! emptyList=@Invalid()
//!
//! [learning]                      "learning/ru/words": the first part is
//! ru\words=@Variant(\0\0\0\b...)  the group, the rest joined with \
//! ```
//!
//! `@Variant(...)` is a `QVariant` in a `QDataStream` of version Qt 4.0, its
//! bytes escaped as in C (`\0`, `\x4`, `\b`, …). The learned words are a
//! `QVariantMap` of word -> count.

/// One value of the file.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    List(Vec<String>),
    /// `@Variant(...)`: a serialised `QVariant`.
    Variant(Vec<u8>),
    /// `@Invalid()`: an empty list or a removed value.
    Invalid,
}

impl Value {
    /// As a list of texts: a single text is a list of one (QSettings writes
    /// a list of one item as just the item).
    pub fn list(&self) -> Vec<String> {
        match self {
            Value::Text(text) if text.is_empty() => Vec::new(),
            Value::Text(text) => vec![text.clone()],
            Value::List(items) => items.clone(),
            Value::Variant(_) | Value::Invalid => Vec::new(),
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    /// A `QVariantMap` of numbers (the learned words and pairs).
    pub fn counts(&self) -> Vec<(String, i64)> {
        match self {
            Value::Variant(bytes) => decode_count_map(bytes).unwrap_or_default(),
            _ => Vec::new(),
        }
    }
}

/// The keys of a file with their values, in the order of the file; keys are
/// as given to `QSettings::value` ("learning/ru/words").
pub fn parse(text: &str) -> Vec<(String, Value)> {
    let mut entries = Vec::new();
    let mut group = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            let name = unescape_key(name);
            group = if name == "General" { String::new() } else { name + "/" };
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = unescape_key(key.trim());
        if key.is_empty() {
            continue;
        }
        entries.push((group.clone() + &key, parse_value(value.trim())));
    }
    entries
}

/// `%XX` and `%UXXXX` stand for characters outside letters and digits; `\`
/// for `/`.
fn unescape_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut chars = key.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push('/'),
            '%' => {
                let width = if chars.peek() == Some(&'U') {
                    chars.next();
                    4
                } else {
                    2
                };
                let digits: String = (0..width).filter_map(|_| chars.next()).collect();
                match u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32) {
                    Some(decoded) if digits.len() == width => out.push(decoded),
                    _ => {
                        out.push('%');
                        out.push_str(&digits);
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

fn parse_value(raw: &str) -> Value {
    let mut items: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut is_list = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                is_list = true;
                items.push(std::mem::take(&mut current).trim().to_string());
            }
            '\\' => match chars.next() {
                Some('x') => {
                    let mut value = 0u32;
                    while let Some(digit) = chars.peek().and_then(|d| d.to_digit(16)) {
                        value = value.wrapping_mul(16).wrapping_add(digit);
                        chars.next();
                    }
                    current.extend(char::from_u32(value));
                }
                Some(d @ '0'..='7') => {
                    let mut value = d.to_digit(8).unwrap_or(0);
                    while let Some(digit) = chars.peek().and_then(|d| d.to_digit(8)) {
                        value = value * 8 + digit;
                        chars.next();
                    }
                    current.extend(char::from_u32(value));
                }
                Some('a') => current.push('\x07'),
                Some('b') => current.push('\x08'),
                Some('f') => current.push('\x0c'),
                Some('n') => current.push('\n'),
                Some('r') => current.push('\r'),
                Some('t') => current.push('\t'),
                Some('v') => current.push('\x0b'),
                Some(other) => current.push(other),
                None => {}
            },
            // Spaces outside quotes only separate; inside they are kept.
            ' ' if !quoted && current.is_empty() => {}
            _ => current.push(c),
        }
    }
    if is_list {
        items.push(current.trim().to_string());
        return Value::List(items.into_iter().map(|item| unescape_at(&item)).collect());
    }
    let text = current;
    if let Some(rest) = text.strip_prefix('@') {
        if let Some(rest) = rest.strip_prefix('@') {
            return Value::Text(format!("@{rest}"));
        }
        if rest == "Invalid()" {
            return Value::Invalid;
        }
        if let Some(inner) = rest.strip_prefix("Variant(").and_then(|inner| inner.strip_suffix(')')) {
            // Each character is one byte.
            return Value::Variant(inner.chars().map(|c| c as u32 as u8).collect());
        }
        if let Some(inner) = rest.strip_prefix("ByteArray(").and_then(|inner| inner.strip_suffix(')')) {
            return Value::Text(String::from_utf8_lossy(&inner.chars().map(|c| c as u32 as u8).collect::<Vec<_>>()).into_owned());
        }
    }
    Value::Text(text)
}

fn unescape_at(item: &str) -> String {
    item.strip_prefix("@@").map_or_else(|| item.to_string(), |rest| format!("@{rest}"))
}

/// Reads big-endian numbers and Qt strings from a `QDataStream`.
struct Stream<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Stream<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n).filter(|end| *end <= self.bytes.len())?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Some(taken)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    /// A `QString`: its length in bytes (all ones: a null string), UTF-16BE.
    fn string(&mut self) -> Option<String> {
        let length = self.u32()?;
        if length == u32::MAX {
            return Some(String::new());
        }
        let units: Vec<u16> = self.take(length as usize)?.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect();
        Some(String::from_utf16_lossy(&units))
    }

    /// A `QVariant` holding a number, as an integer.
    fn number(&mut self) -> Option<i64> {
        // QMetaType ids of Qt 6 (and Qt 5).
        Some(match self.u32()? {
            1 => i64::from(self.take(1)?[0]),
            2 => i64::from(self.u32()? as i32),
            3 => i64::from(self.u32()?),
            4 | 5 => self.u64()? as i64,
            6 => f64::from_bits(self.u64()?) as i64,
            10 => self.string()?.trim().parse().ok()?,
            _ => return None,
        })
    }
}

/// A `QVariant` holding a `QVariantMap` of numbers. `None` if it holds
/// something else or is cut short.
pub fn decode_count_map(bytes: &[u8]) -> Option<Vec<(String, i64)>> {
    let mut stream = Stream { bytes, at: 0 };
    // QMetaType::QVariantMap; a stream of version 4.0 has no "is null" byte.
    if stream.u32()? != 8 {
        return None;
    }
    let count = stream.u32()?;
    let mut entries = Vec::with_capacity(count.min(100_000) as usize);
    for _ in 0..count {
        let key = stream.string()?;
        let value = stream.number()?;
        entries.push((key, value));
    }
    Some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written by QSettings of Qt 6.4 (`tools/qtsettings-fixture.cpp`).
    const FIXTURE: &str = include_str!("../tests/data/qt-tastra.conf");

    fn value(key: &str) -> Value {
        parse(FIXTURE).into_iter().find(|(k, _)| k == key).map(|(_, v)| v).unwrap_or_else(|| panic!("no {key}"))
    }

    #[test]
    fn texts_lists_and_escapes() {
        assert_eq!(value("language"), Value::Text("ru".into()));
        assert_eq!(value("enabledLanguages").list(), ["en", "ru", "uk"]);
        assert_eq!(value("enabledLanguages1").list(), ["de"]);
        assert_eq!(value("emptyList"), Value::Invalid);
        assert_eq!(value("keyScale"), Value::Text("1.15".into()));
        assert_eq!(value("glideEnabled"), Value::Text("false".into()));
        assert_eq!(value("themeImage"), Value::Text("file:///home/mk/Bilder/a, b.png".into()));
        assert_eq!(value("weird"), Value::Text("@at \"q\" ; x=y".into()));
        assert_eq!(value("layoutVariant/de"), Value::Text("qwerty".into()));
        assert_eq!(value("dictionary/ru").list(), ["Ольденбург"]);
        assert_eq!(value("learning/ru/forgotten").list(), ["превет", "x, y"]);
        assert_eq!(value("learning/ru/schema"), Value::Text("2".into()));
        assert_eq!(value("path"), Value::Text("C:\\dir\\file\ttab\nline".into()));
    }

    #[test]
    fn learned_counts() {
        let mut words = value("learning/ru/words").counts();
        words.sort();
        assert_eq!(words, [("don't".to_string(), 1), ("hello".to_string(), 12), ("привет".to_string(), 3)]);
        let mut pairs = value("learning/ru/bigrams").counts();
        pairs.sort();
        assert_eq!(pairs, [("как\tдела".to_string(), 5), ("я\u{1f}тебя".to_string(), 2)]);
        let mut big = value("learning/en/words").counts();
        big.sort();
        assert_eq!(big, [("a".to_string(), 7), ("b".to_string(), 5_000_000_000)]);
        assert_eq!(value("unicodeKey/ключ"), Value::Text("x".into()));
    }

    #[test]
    fn broken_data_is_no_data() {
        assert_eq!(decode_count_map(&[0, 0, 0, 8, 0, 0, 0, 2, 0, 0]), None);
        assert_eq!(decode_count_map(&[0, 0, 0, 10]), None);
        assert_eq!(Value::Variant(vec![1, 2]).counts(), Vec::new());
    }
}
