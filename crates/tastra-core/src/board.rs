// SPDX-License-Identifier: GPL-3.0-or-later

//! The keyboard as the user touches it: fingers down and up, keys held for
//! their long-press choices, Backspace repeating, Shift coming on by itself
//! at the start of a sentence, the strip of suggestions above the keys. What
//! the keys do to the text is the typing engine's work. A backend feeds the
//! board touches and the clock and takes what to send and what to redraw.

use std::collections::HashMap;

use crate::engine::{Engine, GlideCase};
pub use crate::engine::{Key, Op};
use crate::geometry::{Metrics, Placement, Rect};
use crate::glide::Point;
use crate::i18n::{self, Texts};
use crate::lexicon::{Lexicon, Paths};
use crate::model::{Action, Arrangement, Model, Shift, LANGUAGES};
use crate::settings::Settings;
use crate::settings_screen::{self, Outcome, SettingsScreen};

/// X11 keysyms, as `zwp_input_method_context_v1.keysym` wants them.
pub const KEYSYM_BACKSPACE: u32 = 0xff08;
pub const KEYSYM_RETURN: u32 = 0xff0d;

/// Backspace held: every 75 ms, after twelve times every 40 ms.
const REPEAT_MS: u64 = 75;
const FAST_REPEAT_MS: u64 = 40;
const FAST_REPEAT_AFTER: u32 = 12;

/// What the backend has to draw again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Dirty {
    #[default]
    Nothing,
    Keys(Vec<usize>),
    All,
    /// The panel's height changed (key size): lay out and draw it again.
    Resize,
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
    /// Where the finger is.
    at: (f32, f32),
    /// The letter key the finger came down on and where: it may still
    /// become a glide.
    origin: Option<(usize, (f32, f32))>,
    /// The finger's path, once it glides.
    glide: Option<Vec<Point>>,
}

/// A glided path is kept up to this many points.
const GLIDE_POINTS: usize = 1200;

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

/// A word or phrase in the strip above the keys.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub text: String,
    pub rect: Rect,
    /// What Space would put in place of the typed word.
    pub correction: bool,
    /// "＋ Add “word” to dictionary".
    pub save: bool,
}

#[derive(Default)]
pub struct Board {
    pub model: Model,
    pub engine: Engine,
    placement: Option<Placement>,
    held: Option<Held>,
    popup: Option<Popup>,
    dirty: Dirty,
    chips: Vec<Chip>,
    chips_dirty: bool,
    /// A finger on a chip.
    held_chip: Option<HeldChip>,
    /// A word kept as typed that the dictionary does not know: the strip
    /// offers to add it until the next key.
    save_candidate: Option<String>,
    /// Shift is on because a sentence starts, not because it was pressed.
    auto_shift: bool,
    /// Where in its key the letter about to be typed was touched.
    touch: Option<Point>,
    /// When a key was last typed (ms), for the glide start threshold.
    last_tap: u64,
    /// Glide typing is off (settings).
    pub glide_disabled: bool,
    /// The user's choices; change them with `apply_settings`.
    settings: Settings,
    /// The settings changed from the keyboard: the backend saves them.
    settings_changed: bool,
    /// The sizes of the screen, before the key size setting.
    base_metrics: Option<Metrics>,
    /// The settings screen, when open.
    screen: Option<SettingsScreen>,
    /// A finger on the gear that opens the settings.
    held_gear: Option<i32>,
    /// Pieces of the gesture trail not drawn yet.
    trail: Vec<TrailSegment>,
}

#[derive(Clone, Copy, Debug)]
struct HeldChip {
    pointer: i32,
    chip: usize,
    since: u64,
    /// The long press removed the suggestion: the release chooses nothing.
    done: bool,
}

/// A piece of the gesture trail: from, to (logical pixels).
pub type TrailSegment = ((f32, f32), (f32, f32));

impl Board {
    /// A keyboard that reads its words from these places and keeps what it
    /// learns there (`Board::default()` knows the built-in words only).
    pub fn new(paths: Paths) -> Board {
        let mut board = Board { engine: Engine::with_lexicon(Lexicon::new(paths)), ..Board::default() };
        board.language_changed();
        board
    }

    /// The language or its layout changed: the engine gets the language,
    /// the rows of its keys, and what the other enabled languages are for.
    pub fn language_changed(&mut self) {
        let language = self.model.language();
        let rows = self.model.rows_of(language);
        self.engine.set_language(language.code);
        self.engine.set_keyboard_rows(&rows);
        let mut layouts = Vec::new();
        let mut companions = Vec::new();
        for other in self.model.languages().iter().filter(|other| other.code != language.code) {
            let mut map = HashMap::new();
            for (here, there) in rows.iter().zip(self.model.rows_of(other)) {
                map.extend(here.chars().zip(there.chars()).filter(|(a, b)| a != b));
            }
            // Same-script languages (en/de, ru/uk) share most keys: only a
            // different script makes a meaningful wrong-layout reading;
            // typed words of a same-script language are left alone.
            if map.len() >= 15 {
                layouts.push((other.code.to_string(), map));
            } else {
                companions.push(other.code);
            }
        }
        self.engine.set_foreign_layouts(layouts);
        self.engine.set_companion_languages(&companions);
    }

    /// Lays the keys out for a panel of this width; `metrics` are the
    /// screen's, the key size setting is applied here.
    pub fn resize(&mut self, width: u32, metrics: Metrics) {
        self.base_metrics = Some(metrics);
        let placement = Placement::new(&self.model.layout(), width, metrics.scaled(self.settings.key_scale));
        if self.placement.as_ref() != Some(&placement) {
            self.placement = Some(placement);
            self.cancel();
            self.redraw_all();
            self.chips.clear();
            self.update_chips();
            if self.screen.is_some() {
                let scroll = self.screen.as_ref().map_or(0.0, |screen| screen.scroll);
                self.open_settings();
                let portrait = self.portrait();
                if let Some(screen) = &mut self.screen {
                    screen.scroll = scroll;
                    screen.rebuild(&self.settings, &self.model, portrait);
                }
            }
        }
    }

    /// The user's choices.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The settings were changed on the keyboard since the last call.
    pub fn take_settings_changed(&mut self) -> bool {
        std::mem::take(&mut self.settings_changed)
    }

    /// Puts the settings into effect: languages and layouts, what the
    /// engine and the lexicon do, the keys and their size.
    pub fn apply_settings(&mut self, settings: Settings) {
        let old_scale = self.settings.key_scale;
        self.settings = settings;
        let s = &self.settings;
        let before = (self.model.languages().iter().map(|l| l.code).collect::<Vec<_>>(), self.model.language().code, self.model.layout());

        self.model.set_languages(&s.languages());
        for language in LANGUAGES.iter() {
            self.model.set_variant(language.code, s.layout_variants.get(language.code).map_or("", String::as_str));
        }
        let current = self.model.languages().iter().position(|language| language.code == s.language);
        if let Some(at) = current.filter(|at| self.model.language().code != self.model.languages()[*at].code) {
            self.model.set_current_language(at);
        }
        self.model.show_language_key = s.show_language_key;
        self.model.symbol_hints = s.symbol_hints;
        self.model.number_row = s.number_row;
        self.model.arrangement = Arrangement::from_setting(&s.layout_mode);

        let engine = &mut self.engine;
        engine.suggestions_enabled = s.suggestions;
        engine.next_word_suggestions = s.next_word_suggestions;
        engine.phrase_suggestions = s.phrase_suggestions;
        engine.autocorrect = s.autocorrect;
        engine.learning = s.learning;
        engine.auto_capitalization = s.auto_capitalization;
        engine.double_space_period = s.double_space_period;
        engine.auto_space_after_punctuation = s.auto_space_after_punctuation;
        engine.set_composition_enabled(s.composition);
        engine.lexicon.set_block_offensive(s.block_offensive);
        self.glide_disabled = !s.glide;

        let after = (self.model.languages().iter().map(|l| l.code).collect::<Vec<_>>(), self.model.language().code, self.model.layout());
        if before.0 != after.0 || before.1 != after.1 || self.engine.language() != self.model.language().code {
            self.language_changed();
        } else if before.2 != after.2 {
            // Another layout of the same language: the rows changed.
            let rows = self.model.rows_of(self.model.language());
            self.engine.set_keyboard_rows(&rows);
        }
        if (self.settings.key_scale - old_scale).abs() > 0.001 && self.placement.is_some() {
            self.dirty = Dirty::Resize;
        } else if before.2 != after.2 {
            self.relayout();
        }
        if let Some(mut screen) = self.screen.take() {
            screen.rebuild(&self.settings, &self.model, self.portrait());
            self.screen = Some(screen);
            self.redraw_all();
        }
        self.after_engine();
    }

    fn long_press_ms(&self) -> u64 {
        u64::from(self.settings.long_press_delay)
    }

    fn portrait(&self) -> bool {
        self.placement.as_ref().is_some_and(|p| p.metrics.content_width_ratio == Metrics::PORTRAIT.content_width_ratio)
    }

    /// The content column: left edge and width.
    fn column(&self) -> Option<(f32, f32)> {
        let placement = self.placement.as_ref()?;
        let m = &placement.metrics;
        let content = (placement.width as f32 * m.content_width_ratio).min(m.max_content_width);
        Some(((placement.width as f32 - content) / 2.0, content))
    }

    /// The gear at the left of the strip that opens the settings (the
    /// arrow back while they are open).
    pub fn gear(&self) -> Option<Rect> {
        let (left, _) = self.column()?;
        let h = self.placement.as_ref()?.metrics.strip_height;
        Some(Rect { x: left, y: 0.0, w: h * 1.1, h })
    }

    /// The settings screen, when open.
    pub fn settings_screen(&self) -> Option<&SettingsScreen> {
        self.screen.as_ref()
    }

    pub fn open_settings(&mut self) {
        let (Some(placement), Some((left, width)), Some(back)) = (&self.placement, self.column(), self.gear()) else { return };
        self.engine.commit_composition();
        let strip = placement.metrics.strip_height;
        let view = Rect { x: 0.0, y: strip, w: placement.width as f32, h: placement.height as f32 - strip };
        let mut screen = SettingsScreen::new(view, back, left, width);
        screen.rebuild(&self.settings, &self.model, self.portrait());
        self.cancel();
        self.screen = Some(screen);
        self.redraw_all();
        self.after_engine();
    }

    pub fn close_settings(&mut self) {
        if self.screen.take().is_some() {
            self.redraw_all();
            self.chips_dirty = true;
        }
    }

    fn screen_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Redraw => self.dirty = Dirty::All,
            Outcome::Close => self.close_settings(),
            Outcome::Activate(item, side) => {
                let mut settings = self.settings.clone();
                if settings_screen::activate(&mut settings, &self.model, item, side) {
                    self.engine.clear_learning();
                }
                self.apply_settings(settings);
                self.settings_changed = true;
            }
        }
    }

    /// The globe or a chosen word switched the language: it is kept.
    fn remember_language(&mut self) {
        let code = self.model.language().code;
        if self.settings.language != code {
            self.settings.language = code.to_string();
            self.settings_changed = true;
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

    /// The strip of suggestions.
    pub fn chips(&self) -> &[Chip] {
        &self.chips
    }

    /// What to send since the last call.
    pub fn take_outputs(&mut self) -> Vec<Op> {
        self.engine.take_ops()
    }

    /// New pieces of the gesture trail, to be drawn over the keys.
    pub fn take_trail(&mut self) -> Vec<TrailSegment> {
        std::mem::take(&mut self.trail)
    }

    /// The strip changed since the last call (and not everything with it).
    pub fn take_chips_dirty(&mut self) -> bool {
        std::mem::take(&mut self.chips_dirty)
    }

    /// What to redraw since the last call.
    pub fn take_dirty(&mut self) -> Dirty {
        std::mem::take(&mut self.dirty)
    }

    /// Everything is drawn again (a pending resize draws everything anyway).
    fn redraw_all(&mut self) {
        if self.dirty != Dirty::Resize {
            self.dirty = Dirty::All;
        }
    }

    fn mark(&mut self, key: usize) {
        match &mut self.dirty {
            Dirty::All | Dirty::Resize => {}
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
            let new = Placement::new(&self.model.layout(), old.width, old.metrics);
            let taller = new.height != old.height;
            self.placement = Some(new);
            if taller {
                // The number row came or went: the backend lays out anew.
                self.dirty = Dirty::Resize;
            } else {
                self.redraw_all();
            }
        }
    }

    fn action(&self, key: usize) -> Option<Action> {
        self.placement.as_ref()?.keys.get(key).map(|placed| placed.key.action.clone())
    }

    /// The words for the strip, in the Qt version's order: with a
    /// correction, what was typed (kept on tap), the correction in the
    /// middle, the best other word; a word the dictionary does not know
    /// comes first; the phrase takes the last place.
    fn strip_words(&self) -> Vec<String> {
        let engine = &self.engine;
        let target = engine.autocorrect_target();
        let typed = engine.current_word();
        let mut list: Vec<String> = engine.suggestions().to_vec();
        let unknown = !engine.sensitive() && typed.chars().count() >= 2 && !engine.current_word_known();
        if !target.is_empty() {
            let mut ordered = vec![typed.to_string(), target.to_string()];
            for word in list {
                if ordered.len() >= 3 {
                    break;
                }
                if !ordered.contains(&word) {
                    ordered.push(word);
                }
            }
            list = ordered;
        } else if unknown {
            list.retain(|word| word != typed);
            list.insert(0, typed.to_string());
            list.truncate(3);
        }
        let phrase = engine.phrase_suggestion();
        if !phrase.is_empty() && !list.iter().any(|word| word == phrase) {
            list.truncate(2);
            list.push(phrase.to_string());
        }
        list.truncate(3);
        list
    }

    /// The strip shows what the engine offers now.
    fn update_chips(&mut self) {
        let Some(placement) = &self.placement else { return };
        let target = self.engine.autocorrect_target().to_string();
        let m = &placement.metrics;
        let content = (placement.width as f32 * m.content_width_ratio).min(m.max_content_width);
        // The gear takes the strip's left end.
        let gear = m.strip_height * 1.1;
        let left = (placement.width as f32 - content) / 2.0 + gear;
        let content = content - gear;
        let chips: Vec<Chip> = if let Some(word) = &self.save_candidate {
            let texts = Texts::new(i18n::resolve(&self.settings.ui_language));
            let text = texts.tr1("＋ Add “%1” to dictionary", word);
            vec![Chip { text, rect: Rect { x: left, y: 0.0, w: content, h: m.strip_height }, correction: false, save: true }]
        } else {
            let words = self.strip_words();
            // Gboard: what Space will make of the word stands in the middle.
            let cell = content / words.len().max(3) as f32;
            words
                .into_iter()
                .enumerate()
                .map(|(index, text)| {
                    let rect = Rect { x: left + index as f32 * cell, y: 0.0, w: cell, h: m.strip_height };
                    Chip { correction: !target.is_empty() && text == target, text, rect, save: false }
                })
                .collect()
        };
        if chips != self.chips {
            self.chips = chips;
            self.chips_dirty = true;
            self.held_chip = None;
        }
    }

    /// After anything that may have changed the text or the cursor.
    fn after_engine(&mut self) {
        self.update_auto_shift();
        self.update_chips();
    }

    fn chip_at(&self, x: f32, y: f32) -> Option<usize> {
        self.chips.iter().position(|chip| chip.rect.distance(x, y) == 0.0)
    }

    pub fn down(&mut self, pointer: i32, x: f32, y: f32, now: u64) {
        self.engine.now = now as i64;
        if let Some(screen) = &mut self.screen {
            let outcome = screen.down(pointer, x, y);
            return self.screen_outcome(outcome);
        }
        if self.gear().is_some_and(|gear| gear.distance(x, y) == 0.0) {
            self.finish();
            self.held_gear = Some(pointer);
            return;
        }
        // A second finger before the first has left: the first key is typed
        // now, as when typing fast with two thumbs.
        self.finish();
        if let Some(chip) = self.chip_at(x, y) {
            self.held_chip = Some(HeldChip { pointer, chip, since: now, done: false });
            return;
        }
        // Any key ends the offer to add the word.
        if self.save_candidate.take().is_some() {
            self.update_chips();
        }
        let Some(key) = self.placement.as_ref().and_then(|p| p.hit(x, y)) else { return };
        let origin = self.glide_letter(key).map(|_| (key, (x, y)));
        let mut held = Held { pointer, key, since: now, repeat: None, done: false, asked: false, at: (x, y), origin, glide: None };
        if self.action(key) == Some(Action::Backspace) {
            self.engine.backspace();
            self.after_engine();
            held.repeat = Some((now + self.long_press_ms(), 0));
            held.done = true;
        }
        self.held = Some(held);
        self.mark(key);
    }

    pub fn moved(&mut self, pointer: i32, x: f32, y: f32, now: u64) {
        self.engine.now = now as i64;
        if let Some(screen) = &mut self.screen {
            let outcome = screen.moved(pointer, x, y);
            return self.screen_outcome(outcome);
        }
        if self.held_gear == Some(pointer) && self.gear().is_none_or(|gear| gear.distance(x, y) > 10.0) {
            self.held_gear = None;
        }
        if let Some(held) = self.held_chip.filter(|held| held.pointer == pointer) {
            // Sliding off a chip takes the tap back.
            if self.chip_at(x, y) != Some(held.chip) {
                self.held_chip = None;
            }
            return;
        }
        let Some(held) = self.held.as_mut().filter(|held| held.pointer == pointer) else { return };
        if let Some(popup) = &mut self.popup {
            // Sliding along the choices picks one.
            let index = ((x - popup.rect.x) / popup.cell).floor().clamp(0.0, popup.choices.len() as f32 - 1.0) as usize;
            if index != popup.selected {
                popup.selected = index;
                self.redraw_all();
            }
            return;
        }
        held.at = (x, y);
        let (old, origin) = (held.key, held.origin);
        let new = self.placement.as_ref().and_then(|p| p.hit(x, y));
        if held.glide.is_some() {
            return self.glide_on(new, x, y);
        }
        if let Some((start_key, start)) = origin {
            if (x - start.0).hypot(y - start.1) > self.glide_start_distance(start_key, now) {
                return self.begin_glide(start_key, start, new, x, y);
            }
        }
        if new == Some(old) {
            return;
        }
        // On another key: that one counts, from now.
        self.held =
            new.map(|key| Held { pointer, key, since: now, repeat: None, done: false, asked: false, at: (x, y), origin, glide: None });
        self.mark(old);
        if let Some(key) = new {
            self.mark(key);
        }
    }

    pub fn up(&mut self, pointer: i32, now: u64) {
        self.engine.now = now as i64;
        if let Some(screen) = &mut self.screen {
            let outcome = screen.up(pointer);
            return self.screen_outcome(outcome);
        }
        if self.held_gear.take_if(|held| *held == pointer).is_some() {
            return self.open_settings();
        }
        if let Some(held) = self.held_chip.take_if(|held| held.pointer == pointer) {
            if held.done {
                return;
            }
            let chip = self.chips[held.chip].clone();
            if chip.save {
                if let Some(word) = self.save_candidate.take() {
                    self.engine.add_user_word(&word);
                }
                return self.after_engine();
            }
            let text = chip.text;
            // A word kept as typed that the dictionary does not know: it
            // can be added.
            let keep_unknown = text == self.engine.current_word()
                && !self.engine.sensitive()
                && text.chars().count() >= 2
                && !self.engine.current_word_known();
            // A word read in another layout ("ghbdtn" -> "привет"): typing
            // goes on in the language that was meant.
            let switch_to = self.engine.layout_suggestion().filter(|(word, _)| *word == text).map(|(_, language)| language.to_string());
            self.engine.choose_suggestion(&text);
            if keep_unknown {
                self.save_candidate = Some(text.clone());
            }
            if let Some(position) = switch_to.and_then(|code| self.model.languages().iter().position(|language| language.code == code)) {
                self.engine.commit_composition(); // the held space stays
                self.model.set_current_language(position);
                self.language_changed();
                self.relayout();
                self.remember_language();
            }
            self.after_engine();
        } else if self.held.as_ref().is_some_and(|held| held.pointer == pointer) {
            self.finish();
        }
    }

    /// The touch was taken away (a gesture of the compositor): nothing is typed.
    pub fn cancel(&mut self) {
        if self.held.as_ref().is_some_and(|held| held.glide.is_some()) {
            self.trail.clear();
            self.redraw_all();
        }
        self.held_chip = None;
        self.held_gear = None;
        if let Some(screen) = &mut self.screen {
            screen.cancel();
        }
        if let Some(held) = self.held.take() {
            self.mark(held.key);
        }
        if self.popup.take().is_some() {
            self.redraw_all();
        }
    }

    /// The held key is let go: it is typed, or the chosen long-press choice.
    fn finish(&mut self) {
        let Some(held) = self.held.take() else { return };
        self.mark(held.key);
        self.last_tap = self.engine.now as u64;
        if let Some(popup) = self.popup.take() {
            self.redraw_all();
            self.type_text(&popup.choices[popup.selected]);
        } else if let (Some(path), Some((start_key, start))) = (&held.glide, held.origin) {
            // The trail goes with the finger.
            self.trail.clear();
            if self.settings.glide_trail {
                self.redraw_all();
            }
            self.end_glide(path, start_key, start);
        } else if !held.done {
            self.touch = self.touch_offset(held.key, held.at);
            self.type_key(held.key);
            self.touch = None;
        }
    }

    /// Where in the key the finger was, relative to its centre in key sizes.
    fn touch_offset(&self, key: usize, at: (f32, f32)) -> Option<Point> {
        let rect = self.placement.as_ref()?.keys.get(key)?.rect;
        let offset = |at: f32, start: f32, size: f32| f64::from(((at - start) / size - 0.5).clamp(-0.5, 0.5));
        Some((offset(at.0, rect.x, rect.w), offset(at.1, rect.y, rect.h)))
    }

    /// The letter of a key a glide can pass.
    fn glide_letter(&self, key: usize) -> Option<char> {
        if self.glide_disabled || self.model.symbols_active() {
            return None;
        }
        let Action::Text(text) = self.action(key)? else { return None };
        let mut letters = text.chars().flat_map(char::to_lowercase);
        letters.next().filter(|letter| letter.is_alphabetic() && letters.next().is_none())
    }

    /// A glide starts after the finger moved half a key (nearly a whole one
    /// right after typing, as LatinIME's dynamic gesture threshold): a tap
    /// that rolls a little on the key stays a tap.
    fn glide_start_distance(&self, key: usize, now: u64) -> f32 {
        let width = self.placement.as_ref().and_then(|p| p.keys.get(key)).map_or(0.0, |placed| placed.rect.w);
        let recent = now.saturating_sub(self.last_tap) < 500;
        (width * if recent { 0.9 } else { 0.5 }).max(18.0)
    }

    fn begin_glide(&mut self, start_key: usize, start: (f32, f32), over: Option<usize>, x: f32, y: f32) {
        let Some(letter) = self.glide_letter(start_key) else { return };
        self.engine.begin_glide(letter);
        if self.popup.take().is_some() {
            self.redraw_all();
        }
        if let Some(held) = &mut self.held {
            let shown = std::mem::replace(&mut held.key, start_key);
            held.asked = true; // no long press while gliding
            held.glide = Some(vec![(f64::from(start.0), f64::from(start.1))]);
            self.mark(shown);
            self.mark(start_key);
        }
        self.glide_on(over, x, y);
    }

    fn glide_on(&mut self, over: Option<usize>, x: f32, y: f32) {
        let trail = self.settings.glide_trail;
        if let Some(path) = self.held.as_mut().and_then(|held| held.glide.as_mut()).filter(|path| path.len() < GLIDE_POINTS) {
            if let (Some(last), true) = (path.last(), trail) {
                self.trail.push(((last.0 as f32, last.1 as f32), (x, y)));
            }
            path.push((f64::from(x), f64::from(y)));
        }
        if let Some(letter) = over.and_then(|key| self.glide_letter(key)) {
            self.engine.glide_through(letter);
        }
    }

    fn end_glide(&mut self, path: &[Point], start_key: usize, start: (f32, f32)) {
        let Some(placement) = &self.placement else { return };
        // Centres of the letter keys, in the path's coordinates.
        let mut centres = HashMap::new();
        let mut key_width = f64::INFINITY;
        for (index, placed) in placement.keys.iter().enumerate() {
            if let Some(letter) = self.glide_letter(index) {
                let rect = placed.rect;
                centres.insert(letter, (f64::from(rect.x + rect.w / 2.0), f64::from(rect.y + rect.h / 2.0)));
                key_width = key_width.min(f64::from(rect.w));
            }
        }
        // Shift before the glide capitalizes the word, Caps Lock writes it
        // in capitals (as for tapped letters); otherwise sentence case.
        let case = match self.model.shift {
            Shift::Lock => GlideCase::AllCaps,
            Shift::Once if !self.auto_shift => GlideCase::Capitalized,
            _ => GlideCase::Auto,
        };
        // The path decides (LatinIME-style); the keys passed are the fallback.
        if self.engine.end_glide_path(path, &centres, key_width, case).is_some() {
            if self.model.shift == Shift::Once {
                self.model.consume_shift_after_letter();
                self.auto_shift = false;
                self.relayout();
            }
            self.after_engine();
        } else if crate::glide::length(path) < key_width * 1.2 {
            // Nothing read from a short stroke: it was a tap that rolled.
            self.touch = self.touch_offset(start_key, start);
            self.type_key(start_key);
            self.touch = None;
        } else {
            self.after_engine();
        }
    }

    /// A key's text, or a long-press choice: letters build the word, the
    /// rest ends it.
    fn type_text(&mut self, text: &str) {
        if text.chars().next().is_some_and(char::is_alphabetic) {
            self.engine.type_letter_at(text, self.touch.take().unwrap_or((0.0, 0.0)));
        } else {
            self.engine.type_text(text);
        }
        if self.model.shift == Shift::Once {
            self.model.consume_shift_after_letter();
            self.auto_shift = false;
            self.relayout();
        }
        self.after_engine();
    }

    fn type_key(&mut self, key: usize) {
        let Some(action) = self.action(key) else { return };
        match action {
            Action::Text(text) => return self.type_text(&self.model.cased(&text)),
            Action::Space => self.engine.space(),
            Action::Backspace => self.engine.backspace(),
            Action::Enter => self.engine.enter(),
            Action::Shift => {
                self.model.press_shift();
                self.auto_shift = false;
                return self.relayout();
            }
            Action::Symbols => {
                self.model.toggle_symbols();
                self.relayout();
            }
            Action::SymbolPage => {
                self.model.toggle_symbol_page();
                return self.relayout();
            }
            Action::Language => {
                // The word being typed stays, as on a focus change.
                self.engine.commit_composition();
                self.model.next_language();
                self.language_changed();
                self.relayout();
                self.remember_language();
            }
        }
        self.after_engine();
    }

    /// Moves time on: Backspace repeats, a held key opens its choices.
    pub fn tick(&mut self, now: u64) {
        self.engine.now = now as i64;
        let long_press = self.long_press_ms();
        if let Some(held) = self.held_chip.filter(|held| !held.done && now >= held.since + long_press) {
            // Gboard: a long press removes a suggestion (a word, not a sign).
            let chip = self.chips[held.chip].clone();
            if !chip.save && chip.text.chars().next().is_some_and(char::is_alphabetic) {
                if chip.text == self.engine.phrase_suggestion() {
                    self.engine.forget_phrase(&chip.text);
                } else {
                    self.engine.forget_word(&chip.text);
                }
                self.after_engine();
            }
            // The release chooses nothing (the chips may have changed).
            self.held_chip = Some(HeldChip { done: true, ..held });
            return;
        }
        let Some(held) = &mut self.held else { return };
        if let Some((at, count)) = held.repeat {
            if now >= at {
                let count = count + 1;
                let step = if count >= FAST_REPEAT_AFTER { FAST_REPEAT_MS } else { REPEAT_MS };
                held.repeat = Some((now + step, count));
                self.engine.backspace();
                self.after_engine();
            }
            return;
        }
        if held.asked || now < held.since + long_press {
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
        self.redraw_all();
    }

    /// When `tick` has work next, if a key is held.
    pub fn deadline(&self) -> Option<u64> {
        if let Some(chip) = self.held_chip.filter(|held| !held.done) {
            return Some(chip.since + self.long_press_ms());
        }
        let held = self.held.as_ref()?;
        match held.repeat {
            Some((at, _)) => Some(at),
            None if !held.asked => Some(held.since + self.long_press_ms()),
            None => None,
        }
    }

    /// A new text field: nothing is known about it yet.
    pub fn new_field(&mut self) {
        self.cancel();
        self.engine.set_sensitive(false);
        self.engine.reset_input_context();
        self.after_engine();
    }

    /// The text field is gone (its text input was switched off).
    pub fn leave_field(&mut self, now: u64) {
        self.engine.now = now as i64;
        self.close_settings();
        self.engine.remember_composition_before_deactivation();
        self.new_field();
    }

    /// The compositor dropped the composition (the user touched the text or
    /// focus moved): the text is unknown until the field reports it.
    pub fn reset(&mut self) {
        self.engine.reset_composition();
        self.after_engine();
    }

    /// The field's text with the cursor and the other end of the selection
    /// in it (byte offsets).
    pub fn set_surrounding(&mut self, text: &str, cursor: usize, anchor: usize, now: u64) {
        self.engine.now = now as i64;
        self.engine.sync_surrounding(text, cursor, anchor);
        self.after_engine();
    }

    /// The field's kind, as `content_type` of text-input-v1 tells it (KWin
    /// maps a PIN to a password).
    pub fn set_content_type(&mut self, hint: u32, purpose: u32) {
        const LOWERCASE: u32 = 0x8;
        const HIDDEN_TEXT: u32 = 0x40;
        const SENSITIVE_DATA: u32 = 0x80;
        const PASSWORD: u32 = 8;
        let secure = hint & (HIDDEN_TEXT | SENSITIVE_DATA) != 0 || purpose == PASSWORD;
        // digits, number, phone, url, email; date, time, datetime, terminal:
        // not secrets, but never autocorrected, capitalized or learned from.
        let restricted = matches!(purpose, 2..=6 | 9..=12);
        self.engine.set_sensitive(secure || restricted);
        self.engine.auto_capitalization_allowed = hint & LOWERCASE == 0 && !restricted;
        self.after_engine();
    }

    /// Shift comes on at the start of a sentence and goes off again when the
    /// cursor leaves it, unless the user set Shift.
    fn update_auto_shift(&mut self) {
        let wanted = !self.model.symbols_active() && self.engine.wants_auto_uppercase();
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
        board.up(0, now);
    }

    fn text(s: &str) -> Op {
        Op::Commit(s.into())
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
        b.up(1, 0);
        b.up(2, 0);
        // A short slide over letters is a tap that rolled (it reads as no
        // word): the key it began on is typed, as in the Qt version.
        b.down(0, z.0, z.1, 20);
        b.moved(0, x.0, x.1, 30);
        b.up(0, 0);
        assert_eq!(b.take_outputs(), [text("i"), text("z")]);
        // Without glide typing the key under the finger counts.
        b.glide_disabled = true;
        b.down(0, z.0, z.1, 20);
        b.moved(0, x.0, x.1, 30);
        b.up(0, 0);
        assert_eq!(b.take_outputs(), [text("x")]);
        b.glide_disabled = false;
        // A cancelled touch types nothing.
        b.down(0, z.0, z.1, 40);
        b.cancel();
        b.up(0, 0);
        assert!(b.take_outputs().is_empty());
    }

    #[test]
    fn redraws_only_what_changed() {
        let mut b = board();
        let q = letter(&b, "q");
        b.down(0, q.0, q.1, 0);
        assert_eq!(b.take_dirty(), Dirty::Keys(vec![0]));
        b.up(0, 0);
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
        assert_eq!(b.take_outputs(), [Op::Key(Key::Backspace)]);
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
        b.up(0, 0);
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
        b.up(0, 0);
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
        b.up(0, 0);
        // A field that tells nothing about its text: after "3" a sentence
        // still starts, as in the Qt version.
        assert_eq!(b.take_outputs(), [text("Ë")]);
    }

    #[test]
    fn long_press_without_choices_types_the_key() {
        let mut b = board();
        let space = centre(&b, |a| *a == Action::Space);
        b.down(0, space.0, space.1, 0);
        b.tick(400);
        assert!(b.popup().is_none());
        b.up(0, 0);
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
        assert_eq!(b.take_outputs(), [text("1"), text("π"), text("Z"), text("ü")], "the first letter of the field");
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
        b.new_field();
        assert_eq!(b.model.shift, Shift::Once, "a new field starts a sentence");
        b.set_surrounding("", 0, 0, 0);
        assert_eq!(b.model.shift, Shift::Once);
        let q = letter(&b, "q");
        tap(&mut b, q, 0);
        assert_eq!(b.take_outputs(), [text("Q")]);
        b.set_surrounding("Q", 1, 1, 5);
        assert_eq!(b.model.shift, Shift::Lower);
        // The user puts the cursor elsewhere: KWin resets the keyboard, the
        // field reports where the cursor is.
        b.reset();
        b.set_surrounding("Qed. ", 5, 5, 1000);
        assert_eq!(b.model.shift, Shift::Once);
        // The cursor goes back into the word: the capital is withdrawn.
        b.set_surrounding("Qed. ", 2, 2, 2000);
        assert_eq!(b.model.shift, Shift::Lower);
        // A Shift the user set stays.
        let shift = centre(&b, |a| *a == Action::Shift);
        tap(&mut b, shift, 2000);
        b.set_surrounding("Qed. ", 3, 3, 3000);
        assert_eq!(b.model.shift, Shift::Once);
        // Caps lock is left alone.
        tap(&mut b, shift, 3000);
        b.set_surrounding("Qed. ", 5, 5, 4000);
        assert_eq!(b.model.shift, Shift::Lock);
        // A cursor inside a multi-byte letter does not break anything.
        b.set_surrounding("Її", 1, 1, 5000);
    }

    #[test]
    fn no_capitals_by_themselves_in_special_fields() {
        for (hint, purpose) in [(0, 8), (0, 5), (0, 6), (0, 12), (0x8, 0), (0x40, 0), (0x80, 0)] {
            let mut b = board();
            b.set_content_type(hint, purpose);
            b.set_surrounding("", 0, 0, 0);
            assert_eq!(b.model.shift, Shift::Lower, "hint {hint:#x} purpose {purpose}");
        }
        let mut b = board();
        b.set_surrounding("", 0, 0, 0);
        b.set_content_type(0, 8);
        assert_eq!(b.model.shift, Shift::Lower, "withdrawn when the field turns out to be a password");
        b.new_field();
        b.set_surrounding("", 0, 0, 0);
        assert_eq!(b.model.shift, Shift::Once);
    }
}

#[cfg(test)]
mod typing_tests {
    use super::*;

    fn board() -> Board {
        let mut board = Board::default();
        board.resize(1707, Metrics::LANDSCAPE);
        board.new_field();
        board.set_surrounding("", 0, 0, 0);
        board.take_dirty();
        board.take_chips_dirty();
        board
    }

    fn tap(board: &mut Board, find: impl Fn(&Action) -> bool, now: u64) {
        let rect = board.placement().unwrap().keys.iter().find(|placed| find(&placed.key.action)).unwrap().rect;
        board.down(0, rect.x + rect.w / 2.0, rect.y + rect.h / 2.0, now);
        board.up(0, now);
    }

    fn type_keys(board: &mut Board, keys: &str, now: &mut u64) {
        for c in keys.chars() {
            *now += 200;
            match c {
                ' ' => tap(board, |a| *a == Action::Space, *now),
                c => tap(board, |a| matches!(a, Action::Text(text) if text.to_lowercase() == c.to_string()), *now),
            }
        }
    }

    fn commit(s: &str) -> Op {
        Op::Commit(s.into())
    }

    fn preedit(s: &str) -> Op {
        Op::Preedit(s.into())
    }

    #[test]
    fn a_word_is_composed_corrected_and_followed_by_a_held_space() {
        let mut b = board();
        let mut now = 0;
        type_keys(&mut b, "teh", &mut now);
        // The first letter of an empty paragraph is committed, the rest composed.
        assert_eq!(b.take_outputs(), [commit("T"), preedit("e"), preedit("eh")]);
        let chips: Vec<&str> = b.chips().iter().map(|chip| chip.text.as_str()).collect();
        // As in the Qt version: what was typed, then the correction in the middle.
        assert_eq!(chips, ["Teh", "The"], "what Space will make of it");
        assert!(b.chips()[1].correction && !b.chips()[0].correction);
        assert!(b.take_chips_dirty());
        type_keys(&mut b, " ", &mut now);
        assert_eq!(b.take_outputs(), [preedit("he ")], "corrected, still revertible");
        type_keys(&mut b, " ", &mut now);
        assert_eq!(b.take_outputs(), [commit("he"), preedit(". ")], "two spaces make a full stop");
        assert_eq!(b.model.shift, Shift::Once, "and a capital follows");
        type_keys(&mut b, "a", &mut now);
        assert_eq!(b.take_outputs(), [commit(". "), preedit("A")]);
        assert_eq!(b.model.shift, Shift::Lower);
    }

    #[test]
    fn a_chip_is_typed_when_tapped() {
        let mut b = board();
        let mut now = 0;
        type_keys(&mut b, "th", &mut now);
        b.take_outputs();
        let chip = b.chips().iter().find(|chip| chip.text == "That").expect("completions of the core words").rect;
        let (x, y) = (chip.x + chip.w / 2.0, chip.y + chip.h / 2.0);
        // Sliding off the chip takes the tap back.
        b.down(0, x, y, 1000);
        b.moved(0, x, y + 200.0, 1010);
        b.up(0, 1020);
        assert!(b.take_outputs().is_empty());
        b.down(0, x, y, 2000);
        b.up(0, 2010);
        assert_eq!(b.take_outputs(), [commit("hat"), preedit(" ")]);
        assert_eq!(b.engine.previous_word(), "that");
    }

    #[test]
    fn passwords_are_typed_plainly() {
        let mut b = board();
        b.set_content_type(0, 8);
        let mut now = 0;
        type_keys(&mut b, "teh ", &mut now);
        assert_eq!(b.take_outputs(), [commit("t"), commit("e"), commit("h"), commit(" ")]);
        assert!(b.chips().is_empty());
    }

    /// The bundled word lists (no Hunspell), loaded.
    fn board_with_words() -> Board {
        let data = |name: &str| vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).join(name)];
        let mut board = Board::new(Paths { frequency: data("frequency"), blocklist: data("blocklist"), ..Paths::default() });
        assert!(board.engine.lexicon.wait_for_dictionary(None));
        board.resize(1707, Metrics::LANDSCAPE);
        board.new_field();
        board.set_surrounding("", 0, 0, 0);
        board.take_outputs();
        board
    }

    fn key_centre(board: &Board, letter: char) -> (f32, f32) {
        let placed = &board.placement().unwrap().keys;
        let rect = placed
            .iter()
            .find(|placed| matches!(&placed.key.action, Action::Text(text) if text.to_lowercase() == letter.to_string()))
            .unwrap()
            .rect;
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    /// The finger goes from key to key in small steps.
    fn glide(board: &mut Board, word: &str, now: &mut u64) {
        let corners: Vec<(f32, f32)> = word.chars().map(|letter| key_centre(board, letter)).collect();
        *now += 1000;
        board.down(0, corners[0].0, corners[0].1, *now);
        for pair in corners.windows(2) {
            for step in 1..=12 {
                let t = step as f32 / 12.0;
                *now += 8;
                board.moved(0, pair[0].0 + (pair[1].0 - pair[0].0) * t, pair[0].1 + (pair[1].1 - pair[0].1) * t, *now);
            }
        }
        board.up(0, *now);
    }

    #[test]
    fn a_glide_writes_a_word_and_offers_its_other_readings() {
        let mut b = board_with_words();
        let mut now = 0;
        glide(&mut b, "hello", &mut now);
        // The sentence starts with a capital; the space after it is held.
        assert_eq!(b.take_outputs(), [commit("Hello"), preedit(" ")]);
        assert_eq!(b.model.shift, Shift::Lower, "the capital was used");
        glide(&mut b, "to", &mut now);
        assert_eq!(b.take_outputs(), [commit(" "), commit("to"), preedit(" ")]);
        assert!(b.chips().iter().any(|chip| chip.text == "too"), "{:?}", b.chips());
        // One Backspace takes the glided word back.
        tap(&mut b, |a| *a == Action::Backspace, now + 500);
        // (The empty commit makes GTK read its text again before deleting.)
        assert_eq!(b.take_outputs(), [preedit(""), commit(""), Op::Delete { before: 2, after: 0 }]);
        // Caps Lock writes the glided word in capitals.
        tap(&mut b, |a| *a == Action::Shift, now + 1000);
        tap(&mut b, |a| *a == Action::Shift, now + 1100);
        now += 2000;
        glide(&mut b, "you", &mut now);
        assert_eq!(b.take_outputs(), [commit("YOU"), preedit(" ")]);
    }

    #[test]
    fn a_tap_that_rolls_is_still_a_tap_and_the_touch_point_is_passed_on() {
        let mut b = board_with_words();
        let (h, width) = (key_centre(&b, 'h'), b.placement().unwrap().keys[0].rect.w);
        // A third of a key: not a glide yet.
        b.down(0, h.0, h.1, 1000);
        b.moved(0, h.0 + width * 0.33, h.1, 1010);
        b.up(0, 1020);
        assert_eq!(b.take_outputs(), [commit("H")]);
        // Right after a key the finger must move further for a glide (0.9
        // of a key): this slide stays on the key and types it.
        b.down(0, h.0 - width * 0.3, h.1, 1100);
        b.moved(0, h.0 + width * 0.4, h.1, 1110);
        b.up(0, 1120);
        assert_eq!(b.take_outputs(), [preedit("h")]);
    }

    #[test]
    fn a_word_typed_in_the_wrong_layout_is_offered_in_the_right_one() {
        let mut b = board_with_words();
        b.engine.lexicon.preload_foreign_words("ru");
        // Not at the start of an empty paragraph: there the first letter is
        // committed at once and only words beginning with it are offered.
        b.set_surrounding("ok ", 3, 3, 0);
        let mut now = 0;
        type_keys(&mut b, "ghbdtn", &mut now);
        assert_eq!(b.take_outputs().last(), Some(&preedit("ghbdtn")));
        let chip = b.chips().iter().find(|chip| chip.text == "привет").unwrap_or_else(|| panic!("{:?}", b.chips())).rect;
        b.down(0, chip.x + chip.w / 2.0, chip.y + chip.h / 2.0, now + 500);
        b.up(0, now + 510);
        // The word replaces what was typed; typing goes on in Russian.
        assert_eq!(b.take_outputs(), [commit("привет"), preedit(" "), commit(" ")]);
        assert_eq!(b.model.language().code, "ru");
        assert_eq!(b.engine.language(), "ru");
    }
}

#[cfg(test)]
mod settings_tests {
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
        board.up(0, now);
    }

    #[test]
    fn settings_take_effect() {
        let mut b = board();
        let mut settings = Settings {
            enabled_languages: vec!["ru".into(), "en".into()],
            language: "ru".into(),
            show_language_key: false,
            long_press_delay: 500,
            glide: false,
            autocorrect: false,
            ..Settings::default()
        };
        b.apply_settings(settings.clone());
        assert_eq!(b.model.language().code, "ru");
        assert_eq!(b.engine.language(), "ru");
        assert!(!b.engine.autocorrect && b.glide_disabled);
        let placement = b.placement().unwrap();
        assert!(!placement.keys.iter().any(|placed| placed.key.action == Action::Language), "no globe");
        let e = letter(&b, "е");
        b.down(0, e.0, e.1, 1000);
        assert_eq!(b.deadline(), Some(1500));
        b.cancel();
        assert!(!b.take_settings_changed(), "applying is not changing");

        // Another key size: the panel is laid out again by the backend.
        b.take_dirty();
        settings.key_scale = 1.2;
        b.apply_settings(settings.clone());
        assert_eq!(b.take_dirty(), Dirty::Resize);
        let height = b.placement().unwrap().height;
        b.resize(1707, Metrics::LANDSCAPE);
        assert!(b.placement().unwrap().height > height);

        // Another layout of the language in use.
        settings.language = "en".into();
        settings.layout_variants.insert("en".into(), "colemak".into());
        b.apply_settings(settings);
        assert_eq!(b.placement().unwrap().keys[1].key.label.to_lowercase(), "w");
    }

    #[test]
    fn the_gear_opens_settings_and_a_tap_changes_one() {
        let mut b = board();
        let gear = b.gear().unwrap();
        tap(&mut b, (gear.x + gear.w / 2.0, gear.y + gear.h / 2.0), 0);
        let screen = b.settings_screen().expect("open");
        let row = screen.rows.iter().find(|row| row.kind == settings_screen::RowKind::Setting(settings_screen::Item::LanguageKey)).unwrap();
        let (button, view) = (row.button.unwrap(), screen.view);
        // Scrolled up by a finger until the row is at the top of the list.
        let middle = view.y + view.h / 2.0;
        b.down(0, 300.0, middle, 0);
        b.moved(0, 300.0, middle - (button.y - 10.0), 10);
        b.up(0, 20);
        let scroll = b.settings_screen().unwrap().scroll;
        assert!((scroll - (button.y - 10.0)).abs() < 0.5, "{scroll}");
        let at = (button.x + button.w / 2.0, view.y + button.y + button.h / 2.0 - scroll);
        tap(&mut b, at, 30);
        assert!(!b.settings().show_language_key);
        assert!(b.take_settings_changed());
        assert!(b.take_outputs().is_empty(), "nothing typed");
        // The arrow closes them; the keys are back, without the globe.
        tap(&mut b, (gear.x + gear.w / 2.0, gear.y + gear.h / 2.0), 0);
        assert!(b.settings_screen().is_none());
        assert!(!b.placement().unwrap().keys.iter().any(|placed| placed.key.action == Action::Language));
    }

    #[test]
    fn the_globe_keeps_the_language() {
        let mut b = board();
        let globe = centre(&b, |a| *a == Action::Language);
        tap(&mut b, globe, 0);
        assert!(b.take_settings_changed());
        assert_eq!(b.settings().language, b.model.language().code);
        assert_ne!(b.settings().language, "en");
    }

    #[test]
    fn the_gesture_trail_follows_the_finger() {
        let mut b = board();
        let (h, e, l) = (letter(&b, "h"), letter(&b, "e"), letter(&b, "l"));
        b.down(0, h.0, h.1, 0);
        b.moved(0, e.0, e.1, 50);
        b.moved(0, l.0, l.1, 100);
        let trail = b.take_trail();
        assert!(!trail.is_empty());
        assert_eq!(trail.last().unwrap().1, l);
        b.take_dirty();
        b.up(0, 150);
        assert_eq!(b.take_dirty(), Dirty::All, "the trail is wiped");
        assert!(b.take_trail().is_empty());

        let settings = Settings { glide_trail: false, ..Settings::default() };
        b.apply_settings(settings);
        b.down(0, h.0, h.1, 1000);
        b.moved(0, e.0, e.1, 1050);
        b.moved(0, l.0, l.1, 1100);
        assert!(b.take_trail().is_empty());
        b.up(0, 1150);
    }

    #[test]
    fn an_unknown_word_kept_can_be_added_and_a_suggestion_removed() {
        let mut b = board();
        b.new_field();
        b.set_surrounding("", 0, 0, 0);
        for c in "qzx".chars() {
            let at = letter(&b, &c.to_string());
            tap(&mut b, at, 0);
        }
        b.take_outputs();
        let typed = b.chips().iter().find(|chip| chip.text.to_lowercase() == "qzx").expect("the typed word is offered").clone();
        tap(&mut b, (typed.rect.x + 5.0, typed.rect.y + 5.0), 10);
        let save = b.chips()[0].clone();
        assert!(save.save && save.text.to_lowercase().contains("qzx"), "{save:?}");
        tap(&mut b, (save.rect.x + 5.0, save.rect.y + 5.0), 20);
        assert!(b.engine.lexicon.has_word("qzx"));
        assert!(b.chips().iter().all(|chip| !chip.save));

        // A long press on a suggestion removes it; the release types nothing.
        let mut b = board();
        b.new_field();
        b.set_surrounding("", 0, 0, 0);
        for c in "th".chars() {
            let at = letter(&b, &c.to_string());
            tap(&mut b, at, 0);
        }
        b.take_outputs();
        let chip = b.chips().iter().find(|chip| chip.text.to_lowercase() == "the").expect("\"the\" offered").clone();
        b.down(0, chip.rect.x + 5.0, chip.rect.y + 5.0, 100);
        assert_eq!(b.deadline(), Some(400));
        b.tick(400);
        b.up(0, 450);
        assert!(b.take_outputs().is_empty());
        assert!(b.chips().iter().all(|other| other.text.to_lowercase() != "the"), "{:?}", b.chips());
    }
}
