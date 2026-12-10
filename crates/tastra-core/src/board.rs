// SPDX-License-Identifier: GPL-3.0-or-later

//! The keyboard as the user touches it: fingers down and up, keys held for
//! their long-press choices, Backspace repeating, Shift coming on by itself
//! at the start of a sentence. A backend feeds it touches and the clock and
//! takes what to send and what to redraw.

use crate::capsmode::sentence_caps;
use crate::geometry::{Metrics, Placement, Rect};
use crate::model::{Action, Model, Shift};

/// X11 keysyms, as `zwp_input_method_context_v1.keysym` wants them.
pub const KEYSYM_BACKSPACE: u32 = 0xff08;
pub const KEYSYM_RETURN: u32 = 0xff0d;

/// How long a key is held before its choices open (the Qt version's default).
pub const LONG_PRESS_MS: u64 = 300;
/// Backspace held: every 75 ms, after twelve times every 40 ms.
const REPEAT_MS: u64 = 75;
const FAST_REPEAT_MS: u64 = 40;
const FAST_REPEAT_AFTER: u32 = 12;

/// What the backend sends to the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    Text(String),
    Keysym(u32),
}

/// What the backend has to draw again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Dirty {
    #[default]
    Nothing,
    Keys(Vec<usize>),
    All,
}

struct Held {
    pointer: i32,
    key: usize,
    since: u64,
    /// Backspace: when it deletes next, and how often it has repeated.
    repeat: Option<(u64, u32)>,
    /// The key has done its work already (Backspace deletes on touch).
    done: bool,
    /// The long press has been looked at.
    asked: bool,
}

/// The long-press choices of a key, open above it.
#[derive(Clone, Debug, PartialEq)]
pub struct Popup {
    pub key: usize,
    pub choices: Vec<String>,
    pub selected: usize,
    pub rect: Rect,
    /// Width of one choice.
    pub cell: f32,
}

#[derive(Default)]
pub struct Board {
    pub model: Model,
    placement: Option<Placement>,
    held: Option<Held>,
    popup: Option<Popup>,
    outputs: Vec<Output>,
    dirty: Dirty,
    /// The text before the cursor, once the application has told it.
    before_cursor: Option<String>,
    /// The field is one where capitals must not come by themselves.
    no_auto_caps: bool,
    /// Shift is on because a sentence starts, not because it was pressed.
    auto_shift: bool,
}

impl Board {
    /// Lays the keys out for a panel of this width.
    pub fn resize(&mut self, width: u32, metrics: Metrics) {
        let placement = Placement::new(&self.model.layout(), width, metrics);
        if self.placement.as_ref() != Some(&placement) {
            self.placement = Some(placement);
            self.cancel();
            self.dirty = Dirty::All;
        }
    }

    pub fn placement(&self) -> Option<&Placement> {
        self.placement.as_ref()
    }

    pub fn pressed(&self) -> Option<usize> {
        self.held.as_ref().map(|held| held.key)
    }

    pub fn popup(&self) -> Option<&Popup> {
        self.popup.as_ref()
    }

    /// What to send since the last call.
    pub fn take_outputs(&mut self) -> Vec<Output> {
        std::mem::take(&mut self.outputs)
    }

    /// What to redraw since the last call.
    pub fn take_dirty(&mut self) -> Dirty {
        std::mem::take(&mut self.dirty)
    }

    fn mark(&mut self, key: usize) {
        match &mut self.dirty {
            Dirty::All => {}
            Dirty::Keys(keys) => {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            Dirty::Nothing => self.dirty = Dirty::Keys(vec![key]),
        }
    }

    /// The model changed what the keys show.
    fn relayout(&mut self) {
        if let Some(old) = &self.placement {
            self.placement = Some(Placement::new(&self.model.layout(), old.width, old.metrics));
            self.dirty = Dirty::All;
        }
    }

    fn action(&self, key: usize) -> Option<Action> {
        self.placement.as_ref()?.keys.get(key).map(|placed| placed.key.action.clone())
    }

    pub fn down(&mut self, pointer: i32, x: f32, y: f32, now: u64) {
        // A second finger before the first has left: the first key is typed
        // now, as when typing fast with two thumbs.
        self.finish();
        let Some(key) = self.placement.as_ref().and_then(|p| p.hit(x, y)) else { return };
        let mut held = Held { pointer, key, since: now, repeat: None, done: false, asked: false };
        if self.action(key) == Some(Action::Backspace) {
            self.outputs.push(Output::Keysym(KEYSYM_BACKSPACE));
            held.repeat = Some((now + LONG_PRESS_MS, 0));
            held.done = true;
        }
        self.held = Some(held);
        self.mark(key);
    }

    pub fn moved(&mut self, pointer: i32, x: f32, y: f32, now: u64) {
        let Some(held) = self.held.as_mut().filter(|held| held.pointer == pointer) else { return };
        if let Some(popup) = &mut self.popup {
            // Sliding along the choices picks one.
            let index = ((x - popup.rect.x) / popup.cell).floor().clamp(0.0, popup.choices.len() as f32 - 1.0) as usize;
            if index != popup.selected {
                popup.selected = index;
                self.dirty = Dirty::All;
            }
            return;
        }
        let old = held.key;
        let new = self.placement.as_ref().and_then(|p| p.hit(x, y));
        if new == Some(old) {
            return;
        }
        // On another key: that one counts, from now.
        self.held = new.map(|key| Held { pointer, key, since: now, repeat: None, done: false, asked: false });
        self.mark(old);
        if let Some(key) = new {
            self.mark(key);
        }
    }

    pub fn up(&mut self, pointer: i32) {
        if self.held.as_ref().is_some_and(|held| held.pointer == pointer) {
            self.finish();
        }
    }

    /// The touch was taken away (a gesture of the compositor): nothing is typed.
    pub fn cancel(&mut self) {
        if let Some(held) = self.held.take() {
            self.mark(held.key);
        }
        if self.popup.take().is_some() {
            self.dirty = Dirty::All;
        }
    }

    /// The held key is let go: it is typed, or the chosen long-press choice.
    fn finish(&mut self) {
        let Some(held) = self.held.take() else { return };
        self.mark(held.key);
        if let Some(popup) = self.popup.take() {
            self.dirty = Dirty::All;
            self.outputs.push(Output::Text(popup.choices[popup.selected].clone()));
            self.after_text();
        } else if !held.done {
            self.type_key(held.key);
        }
    }

    fn after_text(&mut self) {
        if self.model.shift == Shift::Once {
            self.model.consume_shift_after_letter();
            self.auto_shift = false;
            self.relayout();
        }
    }

    fn type_key(&mut self, key: usize) {
        let Some(action) = self.action(key) else { return };
        match action {
            Action::Text(text) => {
                self.outputs.push(Output::Text(self.model.cased(&text)));
                self.after_text();
            }
            Action::Space => self.outputs.push(Output::Text(" ".into())),
            Action::Backspace => self.outputs.push(Output::Keysym(KEYSYM_BACKSPACE)),
            Action::Enter => self.outputs.push(Output::Keysym(KEYSYM_RETURN)),
            Action::Shift => {
                self.model.press_shift();
                self.auto_shift = false;
                self.relayout();
            }
            Action::Symbols => {
                self.model.toggle_symbols();
                self.relayout();
                self.update_auto_shift();
            }
            Action::SymbolPage => {
                self.model.toggle_symbol_page();
                self.relayout();
            }
            Action::Language => {
                self.model.next_language();
                self.relayout();
                self.update_auto_shift();
            }
        }
    }

    /// Moves time on: Backspace repeats, a held key opens its choices.
    pub fn tick(&mut self, now: u64) {
        let Some(held) = &mut self.held else { return };
        if let Some((at, count)) = held.repeat {
            if now >= at {
                let count = count + 1;
                let step = if count >= FAST_REPEAT_AFTER { FAST_REPEAT_MS } else { REPEAT_MS };
                held.repeat = Some((now + step, count));
                self.outputs.push(Output::Keysym(KEYSYM_BACKSPACE));
            }
            return;
        }
        if held.asked || now < held.since + LONG_PRESS_MS {
            return;
        }
        held.asked = true; // without choices the key is simply typed on release
        let key = held.key;
        let Some(placement) = &self.placement else { return };
        let Action::Text(text) = &placement.keys[key].key.action else { return };
        let choices = self.model.alternates(text);
        if choices.is_empty() {
            return;
        }
        // A row of choices above the key, kept inside the panel.
        let m = &placement.metrics;
        let rect = placement.keys[key].rect;
        let cell = rect.w.clamp(44.0, 64.0).min((placement.width as f32 - 8.0) / choices.len() as f32);
        let w = cell * choices.len() as f32;
        let x = (rect.x + rect.w / 2.0 - w / 2.0).clamp(4.0, (placement.width as f32 - w - 4.0).max(4.0));
        let y = (rect.y - m.popup_height - 4.0).max(0.0);
        self.popup = Some(Popup { key, choices, selected: 0, rect: Rect { x, y, w, h: m.popup_height }, cell });
        self.dirty = Dirty::All;
    }

    /// When `tick` has work next, if a key is held.
    pub fn deadline(&self) -> Option<u64> {
        let held = self.held.as_ref()?;
        match held.repeat {
            Some((at, _)) => Some(at),
            None if !held.asked => Some(held.since + LONG_PRESS_MS),
            None => None,
        }
    }

    /// A new text field: nothing is known about it yet.
    pub fn new_field(&mut self) {
        self.before_cursor = None;
        self.no_auto_caps = false;
        self.cancel();
        self.update_auto_shift();
    }

    /// The field's text and the cursor's place in it (a byte offset).
    pub fn set_surrounding(&mut self, text: &str, cursor: usize) {
        let mut end = cursor.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.before_cursor = Some(text[..end].to_string());
        self.update_auto_shift();
    }

    /// The field's kind, as `content_type` of text-input-v1 tells it.
    pub fn set_content_type(&mut self, hint: u32, purpose: u32) {
        const LOWERCASE: u32 = 0x8;
        const HIDDEN_TEXT: u32 = 0x40;
        const SENSITIVE_DATA: u32 = 0x80;
        // digits, number, phone, url, email; password; date, time, datetime, terminal
        let restricted = matches!(purpose, 2..=6 | 8..=12);
        self.no_auto_caps = restricted || hint & (LOWERCASE | HIDDEN_TEXT | SENSITIVE_DATA) != 0;
        self.update_auto_shift();
    }

    /// Shift comes on at the start of a sentence and goes off again when the
    /// cursor leaves it, unless the user set Shift.
    fn update_auto_shift(&mut self) {
        let language = self.model.language();
        let wanted = !self.no_auto_caps
            && !self.model.symbols_active()
            && self
                .before_cursor
                .as_ref()
                .is_some_and(|text| sentence_caps(text, false, language.american_typography(), language.german_rules()));
        if wanted && self.model.shift == Shift::Lower {
            self.model.shift = Shift::Once;
            self.auto_shift = true;
            self.relayout();
        } else if !wanted && self.auto_shift && self.model.shift == Shift::Once {
            self.model.shift = Shift::Lower;
            self.auto_shift = false;
            self.relayout();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Board {
        let mut board = Board::default();
        board.resize(1707, Metrics::LANDSCAPE);
        board.take_dirty();
        board
    }

    fn centre(board: &Board, find: impl Fn(&Action) -> bool) -> (f32, f32) {
        let rect = board.placement().unwrap().keys.iter().find(|placed| find(&placed.key.action)).unwrap().rect;
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    fn letter(board: &Board, text: &str) -> (f32, f32) {
        centre(board, |action| *action == Action::Text(text.into()))
    }

    fn tap(board: &mut Board, at: (f32, f32), now: u64) {
        board.down(0, at.0, at.1, now);
        board.up(0);
    }

    fn text(s: &str) -> Output {
        Output::Text(s.into())
    }

    #[test]
    fn letters_shift_and_caps_lock() {
        let mut b = board();
        let (q, shift) = (letter(&b, "q"), centre(&b, |a| *a == Action::Shift));
        tap(&mut b, q, 0);
        tap(&mut b, shift, 0);
        tap(&mut b, q, 0);
        tap(&mut b, q, 0);
        tap(&mut b, shift, 0);
        tap(&mut b, shift, 0);
        tap(&mut b, q, 0);
        tap(&mut b, q, 0);
        assert_eq!(b.take_outputs(), [text("q"), text("Q"), text("q"), text("Q"), text("Q")]);
    }

    #[test]
    fn two_thumbs_and_sliding() {
        let mut b = board();
        let (h, i, z, x) = (letter(&b, "h"), letter(&b, "i"), letter(&b, "z"), letter(&b, "x"));
        b.down(1, h.0, h.1, 0);
        b.down(2, i.0, i.1, 10);
        assert_eq!(b.take_outputs(), [text("h")], "typed when the second thumb lands");
        b.up(1);
        b.up(2);
        b.down(0, z.0, z.1, 20);
        b.moved(0, x.0, x.1, 30);
        b.up(0);
        assert_eq!(b.take_outputs(), [text("i"), text("x")]);
        // A cancelled touch types nothing.
        b.down(0, z.0, z.1, 40);
        b.cancel();
        b.up(0);
        assert!(b.take_outputs().is_empty());
    }

    #[test]
    fn redraws_only_what_changed() {
        let mut b = board();
        let q = letter(&b, "q");
        b.down(0, q.0, q.1, 0);
        assert_eq!(b.take_dirty(), Dirty::Keys(vec![0]));
        b.up(0);
        assert_eq!(b.take_dirty(), Dirty::Keys(vec![0]));
        let shift = centre(&b, |a| *a == Action::Shift);
        tap(&mut b, shift, 0);
        assert_eq!(b.take_dirty(), Dirty::All, "every letter changes case");
    }

    #[test]
    fn backspace_deletes_at_once_and_repeats() {
        let mut b = board();
        let back = centre(&b, |a| *a == Action::Backspace);
        b.down(0, back.0, back.1, 1000);
        assert_eq!(b.take_outputs(), [Output::Keysym(KEYSYM_BACKSPACE)]);
        assert_eq!(b.deadline(), Some(1300));
        b.tick(1299);
        assert!(b.take_outputs().is_empty());
        let mut now = 1300;
        let mut times = Vec::new();
        for _ in 0..14 {
            b.tick(now);
            assert_eq!(b.take_outputs().len(), 1);
            times.push(b.deadline().unwrap() - now);
            now = b.deadline().unwrap();
        }
        assert_eq!(times[..11], [75; 11]);
        assert_eq!(times[11..], [40; 3]);
        b.up(0);
        assert!(b.take_outputs().is_empty(), "nothing more on release");
        assert_eq!(b.deadline(), None);
    }

    #[test]
    fn long_press_opens_choices() {
        let mut b = board();
        let e = letter(&b, "e");
        b.down(0, e.0, e.1, 0);
        assert_eq!(b.deadline(), Some(300));
        b.tick(299);
        assert!(b.popup().is_none());
        b.tick(300);
        let popup = b.popup().unwrap().clone();
        assert_eq!(popup.choices, ["3", "è", "é", "ê", "ë"]);
        assert_eq!(popup.selected, 0);
        assert!(popup.rect.y >= 0.0 && popup.rect.y + popup.rect.h <= e.1);
        assert_eq!(b.deadline(), None);
        // Lifting at once takes the first choice.
        b.up(0);
        assert_eq!(b.take_outputs(), [text("3")]);
        assert!(b.popup().is_none());
        // Sliding along the row picks another; past its end, the last.
        b.down(0, e.0, e.1, 1000);
        b.tick(1300);
        let popup = b.popup().unwrap().clone();
        b.moved(0, popup.rect.x + popup.cell * 2.5, e.1, 1400);
        assert_eq!(b.popup().unwrap().selected, 2);
        b.moved(0, popup.rect.x + 5000.0, e.1, 1500);
        assert_eq!(b.popup().unwrap().selected, 4);
        b.up(0);
        assert_eq!(b.take_outputs(), [text("ë")]);
    }

    #[test]
    fn long_press_without_choices_types_the_key() {
        let mut b = board();
        let space = centre(&b, |a| *a == Action::Space);
        b.down(0, space.0, space.1, 0);
        b.tick(400);
        assert!(b.popup().is_none());
        b.up(0);
        assert_eq!(b.take_outputs(), [text(" ")]);
        // The full stop has the punctuation of Gboard.
        let stop = letter(&b, ".");
        b.down(0, stop.0, stop.1, 1000);
        b.tick(1300);
        let popup = b.popup().unwrap();
        assert_eq!(popup.choices.len(), 16);
        let width = b.placement().unwrap().width as f32;
        assert!(popup.rect.x >= 0.0 && popup.rect.x + popup.rect.w <= width, "inside the panel");
    }

    #[test]
    fn symbols_and_languages() {
        let mut b = board();
        let symbols = centre(&b, |a| *a == Action::Symbols);
        tap(&mut b, symbols, 0);
        let (one, page) = (letter(&b, "1"), centre(&b, |a| *a == Action::SymbolPage));
        tap(&mut b, one, 0);
        tap(&mut b, page, 0);
        let pi = letter(&b, "π");
        tap(&mut b, pi, 0);
        let symbols = centre(&b, |a| *a == Action::Symbols);
        tap(&mut b, symbols, 0);
        let globe = centre(&b, |a| *a == Action::Language);
        tap(&mut b, globe, 0);
        assert_eq!(b.model.language().code, "de");
        let (z, sharp) = (letter(&b, "z"), letter(&b, "ü"));
        tap(&mut b, z, 0);
        tap(&mut b, sharp, 0);
        assert_eq!(b.take_outputs(), [text("1"), text("π"), text("z"), text("ü")]);
        // Three more presses of the globe come back to English.
        for _ in 0..3 {
            let globe = centre(&b, |a| *a == Action::Language);
            tap(&mut b, globe, 0);
        }
        assert_eq!(b.model.language().code, "en");
    }

    #[test]
    fn shift_comes_on_at_the_start_of_a_sentence() {
        let mut b = board();
        assert_eq!(b.model.shift, Shift::Lower, "nothing known about the field: no capital");
        b.set_surrounding("", 0);
        assert_eq!(b.model.shift, Shift::Once);
        let q = letter(&b, "q");
        tap(&mut b, q, 0);
        assert_eq!(b.take_outputs(), [text("Q")]);
        b.set_surrounding("Q", 1);
        assert_eq!(b.model.shift, Shift::Lower);
        b.set_surrounding("Qed. ", 5);
        assert_eq!(b.model.shift, Shift::Once);
        // The cursor goes back into the word: the capital is withdrawn.
        b.set_surrounding("Qed. ", 2);
        assert_eq!(b.model.shift, Shift::Lower);
        // A Shift the user set stays.
        let shift = centre(&b, |a| *a == Action::Shift);
        tap(&mut b, shift, 0);
        b.set_surrounding("Qed. ", 3);
        assert_eq!(b.model.shift, Shift::Once);
        // Caps lock is left alone.
        tap(&mut b, shift, 0);
        b.set_surrounding("Qed. ", 5);
        assert_eq!(b.model.shift, Shift::Lock);
        // A cursor inside a multi-byte letter does not break anything.
        b.set_surrounding("Її", 1);
    }

    #[test]
    fn no_capitals_by_themselves_in_special_fields() {
        for (hint, purpose) in [(0, 8), (0, 5), (0, 6), (0, 12), (0x8, 0), (0x40, 0), (0x80, 0)] {
            let mut b = board();
            b.set_content_type(hint, purpose);
            b.set_surrounding("", 0);
            assert_eq!(b.model.shift, Shift::Lower, "hint {hint:#x} purpose {purpose}");
        }
        let mut b = board();
        b.set_surrounding("", 0);
        b.set_content_type(0, 8);
        assert_eq!(b.model.shift, Shift::Lower, "withdrawn when the field turns out to be a password");
        b.new_field();
        b.set_surrounding("", 0);
        assert_eq!(b.model.shift, Shift::Once);
    }
}
