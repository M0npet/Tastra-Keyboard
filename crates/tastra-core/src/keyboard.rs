// SPDX-License-Identifier: GPL-3.0-or-later

//! What a key press does.

use crate::layout::Action;

/// X11 keysyms, as `zwp_input_method_context_v1.keysym` wants them.
pub const KEYSYM_BACKSPACE: u32 = 0xff08;
pub const KEYSYM_RETURN: u32 = 0xff0d;

/// What the backend sends to the application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Text(char),
    Keysym(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keyboard {
    /// Shift for the next letter only.
    pub shift: bool,
}

impl Keyboard {
    /// Presses a key. Returns what to send, if anything.
    pub fn press(&mut self, action: Action) -> Option<Output> {
        match action {
            Action::Char(c) => {
                let c = self.shown(c);
                self.shift = false;
                Some(Output::Text(c))
            }
            Action::Shift => {
                self.shift = !self.shift;
                None
            }
            Action::Backspace => Some(Output::Keysym(KEYSYM_BACKSPACE)),
            Action::Enter => Some(Output::Keysym(KEYSYM_RETURN)),
        }
    }

    /// The character a letter key shows and types right now.
    pub fn shown(&self, c: char) -> char {
        if self.shift {
            c.to_uppercase().next().unwrap_or(c)
        } else {
            c
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_applies_to_one_letter() {
        let mut kb = Keyboard::default();
        assert_eq!(kb.press(Action::Char('q')), Some(Output::Text('q')));
        assert_eq!(kb.press(Action::Shift), None);
        assert_eq!(kb.shown('q'), 'Q');
        assert_eq!(kb.press(Action::Char('q')), Some(Output::Text('Q')));
        assert_eq!(kb.press(Action::Char('q')), Some(Output::Text('q')));
        assert_eq!(kb.press(Action::Shift), None);
        assert_eq!(kb.press(Action::Shift), None);
        assert_eq!(kb.press(Action::Char('a')), Some(Output::Text('a')));
    }

    #[test]
    fn editing_keys_are_keysyms() {
        let mut kb = Keyboard::default();
        assert_eq!(kb.press(Action::Backspace), Some(Output::Keysym(0xff08)));
        assert_eq!(kb.press(Action::Enter), Some(Output::Keysym(0xff0d)));
        assert_eq!(kb.press(Action::Char(' ')), Some(Output::Text(' ')));
    }
}
