// SPDX-License-Identifier: GPL-3.0-or-later

//! What is on the keys.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Types this character (upper-cased while Shift is on).
    Char(char),
    Shift,
    Backspace,
    Enter,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub action: Action,
    /// Width in letter keys.
    pub weight: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub rows: Vec<Vec<Key>>,
}

fn letters(row: &str) -> impl Iterator<Item = Key> + '_ {
    row.chars().map(|c| Key { action: Action::Char(c), weight: 1.0 })
}

impl Layout {
    /// English QWERTY, the Gboard arrangement.
    pub fn english() -> Self {
        let key = |action, weight| Key { action, weight };
        let mut third = vec![key(Action::Shift, 1.5)];
        third.extend(letters("zxcvbnm"));
        third.push(key(Action::Backspace, 1.5));
        Layout {
            rows: vec![
                letters("qwertyuiop").collect(),
                letters("asdfghjkl").collect(),
                third,
                vec![key(Action::Char(','), 1.25), key(Action::Char(' '), 6.0), key(Action::Char('.'), 1.25), key(Action::Enter, 1.5)],
            ],
        }
    }

    /// The widest row, in letter keys.
    pub fn columns(&self) -> f32 {
        self.rows.iter().map(|row| row.iter().map(|k| k.weight).sum::<f32>()).fold(0.0, f32::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_has_every_letter_once() {
        let layout = Layout::english();
        let mut found: Vec<char> = layout
            .rows
            .iter()
            .flatten()
            .filter_map(|k| match k.action {
                Action::Char(c) if c.is_ascii_lowercase() => Some(c),
                _ => None,
            })
            .collect();
        found.sort_unstable();
        assert_eq!(found, ('a'..='z').collect::<Vec<_>>());
        assert_eq!(layout.columns(), 10.0);
    }
}
