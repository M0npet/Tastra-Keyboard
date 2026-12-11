// SPDX-License-Identifier: GPL-3.0-or-later

//! The keyboard as the user touches it: fingers down and up, keys held for
//! their long-press choices, Backspace repeating, Shift coming on by itself
//! at the start of a sentence, the strip of suggestions above the keys. What
//! the keys do to the text is the typing engine's work. A backend feeds the
//! board touches and the clock and takes what to send and what to redraw.

use std::collections::HashMap;
use std::rc::Rc;

use crate::clipboard::{self, Content, History, Request};
use crate::clipboard_panel::{self, ClipboardPanel};
use crate::editing_panel::{self, Abilities, Button, EditingPanel};
use crate::emoji::{self, Catalog};
use crate::emoji_panel::{self, EmojiPanel};
pub use crate::engine::{Chord, ChordKey, Key, Op};
use crate::engine::{Engine, GlideCase};
use crate::geometry::{Metrics, Placement, Rect};
use crate::glide::Point;
use crate::i18n::{self, Texts};
use crate::lexicon::{Lexicon, Paths};
use crate::model::{Action, Arrangement, Model, Shift, LANGUAGES, MORSE};
use crate::morse::{self, Keyer};
use crate::settings::Settings;
use crate::settings_screen::{self, Item, Lists, Outcome, SettingsScreen};
use crate::shortcuts::Shortcuts;

/// X11 keysyms, as `zwp_input_method_context_v1.keysym` wants them.
pub const KEYSYM_BACKSPACE: u32 = 0xff08;
pub const KEYSYM_RETURN: u32 = 0xff0d;

/// Backspace held: every 75 ms, after twelve times every 40 ms.
const REPEAT_MS: u64 = 75;
const FAST_REPEAT_MS: u64 = 40;
const FAST_REPEAT_AFTER: u32 = 12;
/// A Morse key held with "Key repeat" on keys again every 220 ms (the Qt
/// version's).
const MORSE_REPEAT_MS: u64 = 220;
/// The strip shows up to this many signs a Morse code can still become.
const MORSE_HINTS: usize = 8;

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
    /// Backspace: where the finger came down (x), and how many steps it
    /// has slid to the left since.
    delete_slide: Option<(f32, usize)>,
}

/// Where a touch is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Down,
    Move,
    Up,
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
    /// The comma's choices (Gboard): emoji, settings, one-handed; they do
    /// that rather than type.
    pub actions: bool,
}

/// The comma's long-press choices.
const COMMA_ACTIONS: [&str; 3] = ["\u{1F60A}", "\u{2699}", "\u{270B}"];

/// Gboard's emoji search: the query typed on the keyboard's own letters and
/// the matching emoji, in place of the strip.
#[derive(Clone, Debug, PartialEq)]
pub struct EmojiSearch {
    pub query: String,
    /// "Search emoji", shown while the query is empty.
    pub label: String,
    /// The cross that ends the search.
    pub close: Rect,
    /// The field with the query.
    pub field: Rect,
    pub results: Vec<(String, Rect)>,
}

/// Gboard "Resize" (the toolbar's ⇕): a frame over the keys whose top bar
/// is dragged to make them taller or lower (the Qt version's).
#[derive(Clone, Debug, PartialEq)]
pub struct Resize {
    /// The frame: the keys' place below the strip.
    pub frame: Rect,
    /// The bar to drag, and the band of the frame's top where a drag starts.
    pub bar: Rect,
    pub band: Rect,
    /// "Drag the bar to change the height".
    pub hint: String,
    /// "Reset" (key size 100 %) and ✓ (done).
    pub reset: Rect,
    pub reset_label: String,
    pub done: Rect,
    /// A finger dragging: its pointer, its distance from the panel's
    /// bottom and the key size when it came down.
    drag: Option<(i32, f32, f32)>,
    /// A finger on Reset (false) or ✓ (true).
    held: Option<(i32, bool)>,
}

/// Gboard "add word" (Settings → Dictionary → Add word): the word, then an
/// optional shortcut, typed on the keyboard's own keys in place of the strip.
#[derive(Clone, Debug, PartialEq)]
pub struct WordEntry {
    /// The shortcut is asked for now (the word is `word`).
    pub shortcut_step: bool,
    /// What is typed so far.
    pub text: String,
    pub word: String,
    /// "New word" or "Shortcut (optional)".
    pub prompt: String,
    /// ✕: nothing is added.
    pub close: Rect,
    pub field: Rect,
    /// ✓ (or Enter): on to the shortcut, then done.
    pub confirm: Rect,
    /// Where the settings were scrolled to: they come back there.
    scroll: f32,
}

impl WordEntry {
    /// ✓ does something: a word was typed, or the shortcut is optional.
    pub fn ready(&self) -> bool {
        self.shortcut_step || !self.text.is_empty()
    }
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
    /// What was just copied (the first), or a part of it: tap pastes it.
    pub clipboard: bool,
    /// An image copied just now (the chip pastes it with Ctrl+V).
    pub image: Option<Rc<Vec<u8>>>,
    /// The Morse code being keyed (tap sends it) or a sign it can still
    /// become (tap types that sign, `text`).
    pub morse: Option<MorseChip>,
}

/// What a Morse chip of the strip shows.
#[derive(Clone, Debug, PartialEq)]
pub struct MorseChip {
    /// The sign, capital with Shift; "?" while the code is no sign.
    pub label: String,
    /// The code keyed so far, as • and —.
    pub keyed: String,
    /// What is left to key for this sign (empty for the keyed one).
    pub rest: String,
    /// The keyed code itself, not a sign it can become.
    pub now: bool,
}

/// A button of the toolbar in the strip (when it has no words).
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    /// "clipboard", "emoji", "text-editing", "settings", "one-handed" (the
    /// Qt version's ids); "more" (•••) shows the toolbar in place of the
    /// words, "less" (‹) brings the words back.
    pub id: &'static str,
    pub rect: Rect,
}

/// How long a copy is offered in the strip.
const FRESH_CLIPBOARD_MS: u64 = 60 * 1000;

/// The toolbar's buttons this version has, in the Qt version's order.
const TOOLS: [&str; 6] = ["clipboard", "emoji", "text-editing", "resize", "one-handed", "settings"];
/// The toolbar without a choice in the settings (the gear opens the
/// settings already).
const DEFAULT_TOOLS: [&str; 4] = ["clipboard", "emoji", "text-editing", "resize"];

/// What the field and the compositor let the keyboard do beyond typing.
#[derive(Clone, Debug, Default)]
struct FieldState {
    /// A password or PIN: no copying, no undo.
    secure: bool,
    /// A terminal: Ctrl+C would interrupt its program.
    terminal: bool,
    /// The field reports its text (and so its selection).
    surrounding_known: bool,
    /// The text selected in the field.
    selected: String,
    /// The arrows extend the selection (Shift).
    select_mode: bool,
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
    /// The emoji the keyboard offers.
    pub emoji: Catalog,
    /// The emoji panel, when open.
    emoji_panel: Option<EmojiPanel>,
    /// The category the panel shows, kept between openings.
    emoji_category: &'static str,
    emoji_search: Option<EmojiSearch>,
    /// A finger on the search bar: on a result, or on the cross (`None`).
    held_search: Option<(i32, Option<usize>)>,
    pub clipboard: History,
    clipboard_dirs: Vec<std::path::PathBuf>,
    clipboard_loaded: bool,
    /// What the clipboard holds now.
    clip: Content,
    /// A text copied just now (and when): the strip offers to paste it.
    clip_fresh: Option<(String, u64)>,
    clip_requests: Vec<Request>,
    clipboard_panel: Option<ClipboardPanel>,
    tools: Vec<Tool>,
    held_tool: Option<(i32, usize)>,
    /// The toolbar shown in place of the words (•••).
    toolbar_expanded: bool,
    /// Shortcuts reach applications (the compositor's fake keyboard).
    chords: bool,
    field: FieldState,
    editing_panel: Option<EditingPanel>,
    /// An image copied just now (its key, when): the strip offers it.
    fresh_image: Option<(String, u64)>,
    /// The image the keyboard itself put on the clipboard last.
    pasted_image: Option<String>,
    /// The user's shortcuts ("omw" -> "on my way").
    pub shortcuts: Shortcuts,
    /// The dots and dashes of the Morse layout, until the sign is sent.
    morse: Keyer,
    /// When a pause sends the keyed sign (the character timeout).
    morse_send_at: Option<u64>,
    /// When a pause after a sent sign ends the word (the word timeout).
    morse_space_at: Option<u64>,
    word_entry: Option<WordEntry>,
    /// A finger on the word entry's ✓ (true) or ✕.
    held_entry: Option<(i32, bool)>,
    /// The backend can play the key sounds (the settings offer them).
    pub can_play_sound: bool,
    /// Key sounds to play: "click", "delete", "space", "return".
    sounds: Vec<&'static str>,
    /// Places a key preview covered: drawn again under it.
    areas: Vec<Rect>,
    /// Where pictures for the background are looked for (the user's
    /// pictures folder when `None`).
    pub pictures_folder: Option<std::path::PathBuf>,
    resize: Option<Resize>,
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
        let emoji = Catalog::load(paths.emoji_test.as_deref(), paths.emoji.clone());
        let clipboard_dirs = paths.clipboard_images.clone();
        let shortcuts = Shortcuts::load(paths.shortcuts.clone());
        let clipboard = History::new(true, &[], clipboard_dirs.clone());
        let mut board =
            Board { engine: Engine::with_lexicon(Lexicon::new(paths)), emoji, clipboard, clipboard_dirs, shortcuts, ..Board::default() };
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
        self.emoji.set_keyword_language(language.code);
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
            if self.emoji_panel.is_some() {
                self.open_emoji();
            }
            if self.clipboard_panel.is_some() {
                self.open_clipboard();
            }
            if self.emoji_search.is_some() {
                self.update_search();
            }
            if self.screen.is_some() {
                let scroll = self.screen.as_ref().map_or(0.0, |screen| screen.scroll);
                self.open_settings_at(scroll);
            }
            if self.word_entry.is_some() {
                self.layout_word_entry();
            }
            if self.resize.is_some() {
                self.layout_resize();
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
        self.model.show_emoji_key = s.show_emoji_key;
        if !self.clipboard_loaded {
            self.clipboard = History::new(s.clipboard_history, &s.clipboard_pinned, self.clipboard_dirs.clone());
            self.clipboard_loaded = true;
        }
        self.clipboard.set_enabled(s.clipboard_history);
        self.emoji.set_recent(s.emoji_recent.clone());
        self.model.emoji_row = if s.emoji_row { self.emoji.row() } else { Vec::new() };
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
        if before.1 != after.1 || self.model.variant(after.1) != MORSE {
            self.drop_morse(); // another language or layout: the keyed code is forgotten
        }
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
            screen.rebuild(&self.settings, &self.model, &self.lists(), self.portrait());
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
        screen.rebuild(&self.settings, &self.model, &self.lists(), self.portrait());
        self.cancel();
        self.close_emoji();
        self.close_clipboard();
        self.close_editing();
        self.screen = Some(screen);
        self.redraw_all();
        self.after_engine();
    }

    /// The settings, scrolled as they were.
    fn open_settings_at(&mut self, scroll: f32) {
        self.open_settings();
        let (lists, portrait) = (self.lists(), self.portrait());
        if let Some(screen) = &mut self.screen {
            screen.scroll = scroll;
            screen.rebuild(&self.settings, &self.model, &lists, portrait);
        }
    }

    /// The personal dictionary and the shortcuts, for the settings.
    fn lists(&self) -> Lists {
        let folder = self.pictures_folder.clone().unwrap_or_else(crate::settings::pictures_folder);
        Lists {
            can_play_sound: self.can_play_sound,
            pictures: crate::settings::picture_files(&folder),
            pictures_folder: folder.display().to_string(),
            words: self.engine.lexicon.user_words(),
            shortcuts: self.shortcuts.list(),
        }
    }

    /// The word entry, while a word is being added.
    pub fn word_entry(&self) -> Option<&WordEntry> {
        self.word_entry.as_ref()
    }

    /// Gboard "add word", from the settings: the word, then an optional
    /// shortcut, typed on the keys.
    pub fn start_word_entry(&mut self) {
        let scroll = self.screen.as_ref().map_or(0.0, |screen| screen.scroll);
        self.close_settings();
        self.stop_emoji_search();
        self.engine.commit_composition();
        self.word_entry = Some(WordEntry {
            shortcut_step: false,
            text: String::new(),
            word: String::new(),
            prompt: String::new(),
            close: Rect::default(),
            field: Rect::default(),
            confirm: Rect::default(),
            scroll,
        });
        self.layout_word_entry();
        self.after_engine();
    }

    /// The entry's prompt in the interface language and its parts in the strip.
    fn layout_word_entry(&mut self) {
        let (Some(placement), Some((left, width))) = (&self.placement, self.column()) else { return };
        let h = placement.metrics.strip_height;
        let text_size = placement.metrics.font_size * 0.6;
        let texts = Texts::new(i18n::resolve(&self.settings.ui_language));
        let Some(entry) = &mut self.word_entry else { return };
        entry.prompt = texts.tr(if entry.shortcut_step { "Shortcut (optional)" } else { "New word" }).to_string();
        let size = h - 10.0;
        entry.close = Rect { x: left + 4.0, y: 5.0, w: size, h: size };
        entry.confirm = Rect { x: left + width - 4.0 - size, y: 5.0, w: size, h: size };
        // The prompt takes about its text's width (the drawing fits it in).
        let prompt = (text_size * 0.55 * entry.prompt.chars().count() as f32 + 14.0).min(width * 0.35);
        let x = entry.close.x + size + 14.0 + prompt;
        entry.field = Rect { x, y: 5.0, w: (entry.confirm.x - 14.0 - x).max(40.0), h: size };
        self.chips_dirty = true;
    }

    /// ✕: nothing is added; back to the settings.
    fn stop_word_entry(&mut self) {
        let Some(entry) = self.word_entry.take() else { return };
        self.held_entry = None;
        self.open_settings_at(entry.scroll);
    }

    /// ✓ or Enter: the word, then the shortcut; the word goes into the
    /// personal dictionary, the shortcut into the shortcuts file.
    fn confirm_word_entry(&mut self) {
        let Some(entry) = &mut self.word_entry else { return };
        if !entry.shortcut_step {
            if entry.text.is_empty() {
                return;
            }
            entry.word = std::mem::take(&mut entry.text);
            entry.shortcut_step = true;
            self.layout_word_entry();
            return self.after_engine();
        }
        let (word, shortcut) = (entry.word.clone(), entry.text.to_lowercase());
        self.engine.add_user_word(&word);
        if !shortcut.is_empty() {
            self.shortcuts.add(&shortcut, &word);
        }
        self.stop_word_entry();
    }

    /// A key typed into the word entry: a word keeps the capitals typed with
    /// Shift ("Oldenburg"), a shortcut is matched in lowercase.
    fn type_into_entry(&mut self, text: &str) -> bool {
        let Some(entry) = &mut self.word_entry else { return false };
        if text == "\u{8}" {
            entry.text.pop();
        } else if !text.trim().is_empty() {
            entry.text.push_str(&if entry.shortcut_step { text.to_lowercase() } else { text.to_string() });
        }
        if self.model.shift == Shift::Once {
            self.model.consume_shift_after_letter();
            self.auto_shift = false;
            self.relayout();
        }
        self.chips_dirty = true;
        true
    }

    /// The emoji search or the word entry takes what is typed.
    fn inline_field(&self) -> bool {
        self.emoji_search.is_some() || self.word_entry.is_some()
    }

    /// The resize frame, while the keyboard's height is being changed.
    pub fn resize_frame(&self) -> Option<&Resize> {
        self.resize.as_ref()
    }

    /// The toolbar's ⇕: the resize frame over the keys, or away again.
    pub fn toggle_resize(&mut self) {
        if self.resize.take().is_none() {
            self.cancel();
            self.close_emoji();
            self.close_clipboard();
            self.close_editing();
            self.resize = Some(Resize {
                frame: Rect::default(),
                bar: Rect::default(),
                band: Rect::default(),
                hint: String::new(),
                reset: Rect::default(),
                reset_label: String::new(),
                done: Rect::default(),
                drag: None,
                held: None,
            });
            self.layout_resize();
        }
        self.redraw_all();
    }

    fn layout_resize(&mut self) {
        let (Some(placement), Some((left, width))) = (&self.placement, self.column()) else { return };
        let m = &placement.metrics;
        let texts = Texts::new(i18n::resolve(&self.settings.ui_language));
        let portrait = self.portrait();
        let Some(resize) = &mut self.resize else { return };
        let frame = Rect { x: 0.0, y: m.strip_height, w: placement.width as f32, h: placement.height as f32 - m.strip_height };
        resize.frame = frame;
        resize.bar = Rect { x: frame.x + frame.w / 2.0 - 48.0, y: frame.y + 10.0, w: 96.0, h: 8.0 };
        resize.band = Rect { x: frame.x, y: frame.y, w: frame.w, h: 56.0_f32.max(m.key_height) };
        resize.hint = texts.tr("Drag the bar to change the height").to_string();
        resize.reset_label = texts.tr("Reset").to_string();
        let (button_w, button_h) = (if portrait { 150.0 } else { 130.0 }, m.key_height * 0.8);
        let (cx, cy) = (left + width / 2.0, (frame.y + frame.h / 2.0).max(resize.band.y + resize.band.h + button_h / 2.0));
        resize.reset = Rect { x: cx - 8.0 - button_w, y: cy - button_h / 2.0, w: button_w, h: button_h };
        resize.done = Rect { x: cx + 8.0, y: cy - button_h / 2.0, w: button_w, h: button_h };
    }

    /// A touch on the resize frame; true when it was one (nothing under
    /// the frame reacts).
    fn resize_touch(&mut self, pointer: i32, x: f32, y: f32, phase: Phase) -> bool {
        let Some(resize) = &mut self.resize else { return false };
        let height = self.placement.as_ref().map_or(0.0, |p| p.height as f32);
        let rows = self.model.layout().height_rows.max(1) as f32;
        match phase {
            Phase::Down => {
                if y < resize.frame.y {
                    return false; // the strip works as before
                }
                if resize.reset.distance(x, y) == 0.0 || resize.done.distance(x, y) == 0.0 {
                    resize.held = Some((pointer, resize.done.distance(x, y) == 0.0));
                } else if resize.band.distance(x, y) == 0.0 {
                    resize.drag = Some((pointer, height - y, self.settings.key_scale));
                }
                true
            }
            Phase::Move => {
                let Some((_, start, start_scale)) = resize.drag.filter(|(held, _, _)| *held == pointer) else {
                    return resize.held.is_some_and(|(held, _)| held == pointer);
                };
                // The keys grow or shrink by what the finger moved, measured
                // from the bottom edge, which KWin keeps fixed.
                let key_height = self.base_metrics.map_or(58.0, |m| m.key_height) * start_scale;
                let grown = key_height + (height - y - start) / rows;
                let scale = (start_scale * grown / key_height * 100.0).round() / 100.0;
                self.set_key_scale(scale);
                true
            }
            Phase::Up => {
                if resize.drag.take_if(|(held, _, _)| *held == pointer).is_some() {
                    return true;
                }
                let Some((_, done)) = resize.held.take_if(|(held, _)| *held == pointer) else { return false };
                if done {
                    self.resize = None;
                    self.redraw_all();
                } else {
                    self.set_key_scale(1.0);
                }
                true
            }
        }
    }

    /// The "Key size" setting (0.75–1.40), as the settings screen changes it.
    fn set_key_scale(&mut self, scale: f32) {
        let scale = scale.clamp(0.75, 1.40);
        if (scale - self.settings.key_scale).abs() < 0.001 {
            return;
        }
        let mut settings = self.settings.clone();
        settings.key_scale = scale;
        self.apply_settings(settings);
        self.settings_changed = true;
    }

    pub fn close_settings(&mut self) {
        if self.screen.take().is_some() {
            self.redraw_all();
            self.chips_dirty = true;
        }
    }

    /// The emoji panel, when open.
    pub fn emoji_panel(&self) -> Option<&EmojiPanel> {
        self.emoji_panel.as_ref()
    }

    /// The emoji search, while the query is typed.
    pub fn emoji_search(&self) -> Option<&EmojiSearch> {
        self.emoji_search.as_ref()
    }

    /// Opens the emoji panel in place of the keys.
    pub fn open_emoji(&mut self) {
        let (Some(placement), Some((left, width)), Some(back)) = (&self.placement, self.column(), self.gear()) else { return };
        let m = placement.metrics;
        let view = Rect { x: 0.0, y: m.strip_height, w: placement.width as f32, h: placement.height as f32 - m.strip_height };
        let mut panel = EmojiPanel::new(view, back, left, width, m.key_gap, self.portrait());
        let texts = Texts::new(i18n::resolve(&self.settings.ui_language));
        panel.title = texts.tr("Emoji").into();
        panel.search_label = texts.tr("Search emoji").into();
        panel.show(self.emoji_category, &self.emoji);
        self.engine.commit_composition();
        self.cancel();
        self.close_settings();
        self.close_clipboard();
        self.close_editing();
        self.emoji_search = None;
        self.emoji_panel = Some(panel);
        self.redraw_all();
        self.after_engine();
    }

    pub fn close_emoji(&mut self) {
        if self.emoji_panel.take().is_some() {
            self.redraw_all();
            self.chips_dirty = true;
        }
    }

    fn panel_outcome(&mut self, outcome: emoji_panel::Outcome) {
        use emoji_panel::Outcome as O;
        match outcome {
            O::Nothing => {}
            O::Redraw => self.redraw_all(),
            O::Close => self.close_emoji(),
            O::Insert(glyph) => {
                self.insert_emoji(&glyph);
                self.redraw_all();
            }
            O::Backspace => self.backspace(),
            O::StartSearch => self.start_emoji_search(),
            O::Category(category) => {
                self.emoji_category = category;
                if let Some(panel) = &mut self.emoji_panel {
                    panel.show(category, &self.emoji);
                }
                self.redraw_all();
            }
        }
    }

    /// Types an emoji (from the panel, the row, the strip or the search) and
    /// keeps it among the recent ones.
    fn insert_emoji(&mut self, glyph: &str) {
        self.stop_emoji_search();
        self.engine.type_text(glyph);
        self.emoji.note_used(glyph);
        self.settings.emoji_recent = self.emoji.recent().to_vec();
        self.settings_changed = true;
        if self.settings.emoji_row {
            let row = self.emoji.row();
            if row != self.model.emoji_row {
                self.model.emoji_row = row;
                self.relayout();
            }
        }
        self.after_engine();
    }

    /// Gboard: the search field brings the letters back, and they type into it.
    pub fn start_emoji_search(&mut self) {
        self.engine.commit_composition();
        self.close_emoji();
        let label = Texts::new(i18n::resolve(&self.settings.ui_language)).tr("Search emoji").to_string();
        self.emoji_search =
            Some(EmojiSearch { query: String::new(), label, close: Rect::default(), field: Rect::default(), results: Vec::new() });
        self.update_search();
        self.redraw_all();
        self.after_engine();
    }

    pub fn stop_emoji_search(&mut self) {
        if self.emoji_search.take().is_some() {
            self.held_search = None;
            self.redraw_all();
            self.chips_dirty = true;
        }
    }

    /// The search bar's parts and the emoji matching the query.
    fn update_search(&mut self) {
        let (Some(placement), Some((left, width))) = (&self.placement, self.column()) else { return };
        let h = placement.metrics.strip_height;
        let Some(search) = &mut self.emoji_search else { return };
        let query = search.query.trim();
        let results = if query.is_empty() {
            let recent = self.emoji.glyphs(emoji::RECENT, "", 30);
            if recent.is_empty() {
                self.emoji.glyphs("Smileys", "", 30)
            } else {
                recent
            }
        } else {
            self.emoji.glyphs(emoji::ALL, query, 40)
        };
        let size = h - 10.0;
        search.close = Rect { x: left + 4.0, y: 5.0, w: size, h: size };
        search.field = Rect { x: search.close.x + size + 7.0, y: 5.0, w: (width * 0.32).min(320.0), h: size };
        let start = search.field.x + search.field.w + 7.0;
        let end = left + width;
        search.results = results
            .into_iter()
            .enumerate()
            .map(|(at, glyph)| (glyph, Rect { x: start + at as f32 * h, y: 0.0, w: h, h }))
            .take_while(|(_, rect)| rect.x + rect.w <= end + 0.5)
            .collect();
        self.chips_dirty = true;
    }

    /// A key typed while the emoji search is on: into the query.
    fn type_into_search(&mut self, text: &str) -> bool {
        if self.type_into_entry(text) {
            return true;
        }
        let Some(search) = &mut self.emoji_search else { return false };
        match text {
            "\u{8}" => {
                search.query.pop();
            }
            " " => {
                if !search.query.is_empty() && !search.query.ends_with(' ') {
                    search.query.push(' ');
                }
            }
            _ => search.query.push_str(&text.to_lowercase()),
        }
        if self.model.shift == Shift::Once {
            self.model.consume_shift_after_letter();
            self.auto_shift = false;
            self.relayout();
        }
        self.update_search();
        true
    }

    fn backspace(&mut self) {
        self.morse_space_at = None;
        if self.morse.backspace() {
            // A dot or dash taken back; the pause counts from now.
            let timeout = self.settings.morse_character_timeout;
            self.morse_send_at = (self.morse.pending() && timeout > 0).then(|| self.engine.now.max(0) as u64 + u64::from(timeout));
            return self.update_chips();
        }
        if !self.type_into_search("\u{8}") {
            self.engine.backspace();
        }
        self.after_engine();
    }

    fn screen_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Redraw => self.dirty = Dirty::All,
            Outcome::Close => self.close_settings(),
            Outcome::Activate(Item::AddWord, _) => self.start_word_entry(),
            Outcome::Activate(Item::KeySoundVolume, side) => {
                let mut settings = self.settings.clone();
                settings_screen::activate(&mut settings, &self.model, Item::KeySoundVolume, side);
                self.apply_settings(settings);
                self.settings_changed = true;
                self.sounds.push("click"); // the new volume is heard
            }
            Outcome::Photo(at) => {
                let mut settings = self.settings.clone();
                settings.theme_image = match at {
                    Some(at) => self.lists().pictures.get(at).map(|path| crate::settings::file_url(path)).unwrap_or_default(),
                    None => String::new(),
                };
                if !settings.theme_image.is_empty() {
                    settings.theme_gradient.clear(); // one background at a time
                }
                self.apply_settings(settings);
                self.settings_changed = true;
            }
            Outcome::Remove { shortcut, at } => {
                let lists = self.lists();
                if shortcut {
                    if let Some(key) = lists.shortcuts.get(at).and_then(|line| line.split(" = ").next()) {
                        self.shortcuts.remove(key);
                    }
                } else if let Some(word) = lists.words.get(at) {
                    self.engine.lexicon.remove_user_word(word);
                }
                let (lists, portrait) = (self.lists(), self.portrait());
                if let Some(screen) = &mut self.screen {
                    screen.rebuild(&self.settings, &self.model, &lists, portrait);
                }
                self.redraw_all();
            }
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

    /// Key sounds to play since the last call (Gboard "Sound on keypress").
    pub fn take_sounds(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.sounds)
    }

    /// The pressed key shown bigger above it (Gboard "Key popups"): its
    /// label and where.
    pub fn preview(&self) -> Option<(String, Rect)> {
        if self.popup.is_some() {
            return None;
        }
        let held = self.held.as_ref().filter(|held| held.glide.is_none() && held.delete_slide.is_none())?;
        self.preview_of(held.key)
    }

    fn preview_of(&self, key: usize) -> Option<(String, Rect)> {
        let placement = self.placement.as_ref()?;
        let placed = placement.keys.get(key)?;
        if !self.settings.key_popups || !matches!(placed.key.action, Action::Text(_) | Action::Emoji(_)) || placed.key.label.is_empty() {
            return None;
        }
        // The Qt version's: 82 % of the key, at least 58 wide, above it.
        let r = placed.rect;
        let (w, h) = ((r.w * 0.82).max(58.0), placement.metrics.popup_height);
        Some((placed.key.label.clone(), Rect { x: r.x + r.w / 2.0 - w / 2.0, y: (r.y - h - 7.0).max(2.0), w, h }))
    }

    /// Places to draw again since the last call: where a key preview was
    /// (the keys and the strip under it).
    pub fn take_areas(&mut self) -> Vec<Rect> {
        std::mem::take(&mut self.areas)
    }

    /// A key is drawn again, and what its preview covered.
    fn mark(&mut self, key: usize) {
        self.mark_key(key);
        if let Some((_, r)) = self.preview_of(key) {
            if !self.areas.contains(&r) {
                self.areas.push(r);
            }
        }
    }

    fn mark_key(&mut self, key: usize) {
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
        // A shortcut's expansion owns the strip (the Qt version).
        if let Some(expansion) = self.shortcuts.expansion(typed).filter(|_| !engine.sensitive()) {
            list.retain(|word| word != expansion);
            list.insert(0, expansion.to_string());
            list.truncate(3);
            return list;
        }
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
        if self.settings.emoji_suggestions && !typed.is_empty() && !engine.sensitive() {
            if let Some(emoji) = self.emoji.emoji_for_word(typed) {
                list.truncate(2);
                list.push(emoji);
            }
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
        let portrait = m.content_width_ratio == Metrics::PORTRAIT.content_width_ratio;
        let (tool_w, spacing) = if portrait { (52.0, 18.0) } else { (46.0, 14.0) };
        let more_w = tool_w + 8.0;
        let chips: Vec<Chip> = if self.inline_field() {
            Vec::new()
        } else if self.morse.pending() {
            self.morse_chips(left, content, m.strip_height, m.font_size * 0.78, portrait)
        } else if let Some(word) = &self.save_candidate {
            let texts = Texts::new(i18n::resolve(&self.settings.ui_language));
            let text = texts.tr1("＋ Add “%1” to dictionary", word);
            vec![Chip {
                text,
                rect: Rect { x: left, y: 0.0, w: content, h: m.strip_height },
                correction: false,
                save: true,
                clipboard: false,
                image: None,
                morse: None,
            }]
        } else if self.toolbar_expanded {
            Vec::new()
        } else {
            let words = self.strip_words();
            // Gboard: what Space will make of the word stands in the middle;
            // ••• at the right shows the toolbar.
            let content = if words.is_empty() { content } else { content - more_w };
            let cell = content / words.len().max(3) as f32;
            words
                .into_iter()
                .enumerate()
                .map(|(index, text)| {
                    let rect = Rect { x: left + index as f32 * cell, y: 0.0, w: cell, h: m.strip_height };
                    Chip {
                        correction: !target.is_empty() && text == target,
                        text,
                        rect,
                        save: false,
                        clipboard: false,
                        image: None,
                        morse: None,
                    }
                })
                .collect()
        };
        let chips = if chips.is_empty() && !self.toolbar_expanded { self.clipboard_chips(left, content, m.strip_height) } else { chips };
        let words = chips.iter().any(|chip| !chip.clipboard && !chip.save && chip.morse.is_none());
        let mut tools = Vec::new();
        if words {
            let rect = Rect { x: left + content - more_w, y: 5.0, w: more_w, h: m.strip_height - 10.0 };
            tools.push(Tool { id: "more", rect });
        } else if chips.is_empty() && !self.inline_field() {
            // No words: the toolbar (‹ first when it stands in for words).
            let mut ids: Vec<&'static str> = match &self.settings.toolbar_items {
                Some(ids) => ids.iter().filter_map(|id| TOOLS.into_iter().find(|have| *have == id.as_str())).collect(),
                None => DEFAULT_TOOLS.to_vec(),
            };
            if self.toolbar_expanded && !self.strip_words().is_empty() {
                ids.insert(0, "less");
            }
            let total = ids.len() as f32 * (tool_w + spacing) - spacing;
            let start = left + (content - total) / 2.0;
            tools = ids
                .into_iter()
                .enumerate()
                .map(|(at, id)| Tool {
                    id,
                    rect: Rect { x: start + at as f32 * (tool_w + spacing), y: 5.0, w: tool_w, h: m.strip_height - 10.0 },
                })
                .collect();
        }
        if tools != self.tools {
            self.tools = tools;
            self.chips_dirty = true;
            self.held_tool = None;
        }
        if chips != self.chips {
            self.chips = chips;
            self.chips_dirty = true;
            self.held_chip = None;
        }
    }

    /// The Morse strip (the Qt version's): the keyed dots and dashes and
    /// what they type now, then the signs they can still become, a chart to
    /// learn from while keying.
    fn morse_chips(&self, left: f32, room: f32, height: f32, size: f32, portrait: bool) -> Vec<Chip> {
        let language = self.model.language().code;
        let code = self.morse.code();
        let keyed = morse::glyphs(code);
        let label = |text: &str| {
            let mut chars = text.chars();
            match chars.next() {
                Some(first) if self.model.uppercase() => first.to_uppercase().chain(chars).collect(),
                _ => text.to_string(),
            }
        };
        let now_text = morse::text(code, language);
        let now_label = now_text.map_or_else(|| "?".to_string(), label);
        // About as wide as its text: • is narrow, — a whole em.
        let dashes = code.chars().filter(|c| *c == '-').count() as f32;
        let dots = code.len() as f32 - dashes;
        let now_w = 32.0 + size * (0.45 * dots + 1.0 * dashes + 0.6 * (3.0 + now_label.chars().count() as f32));
        let (hint_w, spacing) = (if portrait { 104.0 } else { 96.0 }, 6.0);
        let fit = ((room - now_w - 40.0) / (hint_w + spacing)).floor().max(0.0) as usize;
        let hints = morse::continuations(code, language, MORSE_HINTS.min(fit));
        let total = now_w + hints.len() as f32 * (hint_w + spacing);
        let mut x = left + (room - total).max(0.0) / 2.0;
        let chip = |text: String, x: f32, w: f32, morse: MorseChip| Chip {
            text,
            rect: Rect { x, y: 5.0, w, h: height - 10.0 },
            correction: false,
            save: false,
            clipboard: false,
            image: None,
            morse: Some(morse),
        };
        let mut chips = vec![chip(
            now_text.unwrap_or_default().to_string(),
            x,
            now_w,
            MorseChip { label: now_label, keyed: keyed.clone(), rest: String::new(), now: true },
        )];
        x += now_w + spacing;
        for (text, sign) in hints {
            let rest = morse::glyphs(&sign[code.len()..]);
            chips.push(chip(text.to_string(), x, hint_w, MorseChip { label: label(text), keyed: keyed.clone(), rest, now: false }));
            x += hint_w + spacing;
        }
        chips
    }

    /// A dot or a dash of the Morse layout; a pause sends the sign.
    fn key_morse(&mut self, dash: bool) {
        self.morse_space_at = None;
        if !self.morse.key(dash) {
            return; // longer than any sign
        }
        let timeout = self.settings.morse_character_timeout;
        self.morse_send_at = (timeout > 0).then(|| self.engine.now.max(0) as u64 + u64::from(timeout));
        self.update_chips();
    }

    /// Types the keyed sign; false when nothing was keyed.
    fn send_morse(&mut self) -> bool {
        self.morse_send_at = None;
        if !self.morse.pending() {
            return false;
        }
        let text = self.morse.take(self.model.language().code);
        self.type_morse(text.unwrap_or_default());
        true
    }

    /// A sign of the Morse layout: letters build the word (German "ch" is
    /// two), the rest is typed as a key's text.
    fn type_morse(&mut self, text: &str) {
        if text.is_empty() {
            return self.update_chips(); // no sign: nothing is typed
        }
        if text.chars().next().is_some_and(char::is_alphabetic) {
            for letter in text.chars() {
                let cased = self.model.cased(&letter.to_string());
                self.type_text(&cased);
            }
        } else {
            self.type_text(text);
        }
        let timeout = self.settings.morse_word_timeout;
        self.morse_space_at = (timeout > 0).then(|| self.engine.now.max(0) as u64 + u64::from(timeout));
    }

    /// Another key: what was keyed is typed first.
    fn flush_morse(&mut self) {
        self.morse_space_at = None;
        self.send_morse();
    }

    /// The language or layout changed: what was keyed is forgotten.
    fn drop_morse(&mut self) {
        self.morse_send_at = None;
        self.morse_space_at = None;
        if self.morse.pending() {
            self.morse.clear();
            self.update_chips();
        }
    }

    /// Dot (false) or dash (true), if the key is one.
    fn morse_key(&self, key: usize) -> Option<bool> {
        match self.action(key)? {
            Action::MorseDot => Some(false),
            Action::MorseDash => Some(true),
            _ => None,
        }
    }

    /// Gboard: what was copied in the last minute, and the addresses and
    /// numbers in it, while nothing is being typed.
    fn clipboard_chips(&self, left: f32, room: f32, height: f32) -> Vec<Chip> {
        if let Some(chip) = self.image_chip(left, room, height) {
            return vec![chip];
        }
        let Some((text, since)) = &self.clip_fresh else { return Vec::new() };
        let fresh = self.engine.now.max(0) as u64 <= since + FRESH_CLIPBOARD_MS;
        if !fresh || self.engine.sensitive() || !self.engine.current_word().is_empty() || self.save_candidate.is_some() {
            return Vec::new();
        }
        let parts = clipboard::parts(text, 3);
        let gap = 8.0;
        let whole = room * if parts.is_empty() { 0.6 } else { 0.34 };
        let part = if parts.is_empty() { 0.0 } else { (room * 0.64 - gap * parts.len() as f32) / parts.len() as f32 };
        let total = whole + parts.len() as f32 * (part + gap);
        let mut x = left + (room - total) / 2.0;
        let mut chips = Vec::new();
        let preview: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        for (text, w) in std::iter::once((preview, whole)).chain(parts.into_iter().map(|p| (p, part))) {
            chips.push(Chip {
                text,
                rect: Rect { x, y: 5.0, w, h: height - 10.0 },
                correction: false,
                save: false,
                clipboard: true,
                image: None,
                morse: None,
            });
            x += w + gap;
        }
        chips
    }

    /// Gboard: an image copied in the last minute, pasted with Ctrl+V
    /// (only where shortcuts reach the application).
    fn image_chip(&self, left: f32, room: f32, height: f32) -> Option<Chip> {
        let (key, since) = self.fresh_image.as_ref()?;
        let fresh = self.engine.now.max(0) as u64 <= since + FRESH_CLIPBOARD_MS;
        if !fresh || !self.chords || self.field.secure || !self.engine.current_word().is_empty() || self.save_candidate.is_some() {
            return None;
        }
        let Content::Image(data, _) = &self.clip else { return None };
        let w = (room * 0.34).min(220.0);
        Some(Chip {
            text: key.clone(),
            rect: Rect { x: left + (room - w) / 2.0, y: 5.0, w, h: height - 10.0 },
            correction: false,
            save: false,
            clipboard: true,
            image: Some(data.clone()),
            morse: None,
        })
    }

    /// The toolbar's buttons, while the strip has no words (and ••• while
    /// it has).
    pub fn tools(&self) -> &[Tool] {
        &self.tools
    }

    /// The clipboard holds something new (the backend read it).
    pub fn clipboard_changed(&mut self, content: Content, now: u64) {
        self.engine.now = now as i64;
        match &content {
            Content::Text(text) => {
                self.clipboard.capture(text, now);
                let trimmed = text.trim();
                self.clip_fresh = (!trimmed.is_empty()).then(|| (trimmed.to_string(), now));
            }
            Content::Image(data, mime) => {
                self.clipboard.capture_image(data, mime, now);
                self.clip_fresh = None;
            }
            Content::Secret(_) | Content::Empty => self.clip_fresh = None,
        }
        self.fresh_image = match &content {
            // Not the one the keyboard just put there itself.
            Content::Image(data, mime) => {
                let key = clipboard::image_key(data, mime);
                (self.pasted_image.as_ref() != Some(&key)).then_some((key, now))
            }
            _ => None,
        };
        self.clip = content;
        self.refresh_clipboard_panel();
        self.refresh_editing_panel();
        self.update_chips();
    }

    /// What to do with the clipboard since the last call.
    pub fn take_clipboard_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.clip_requests)
    }

    pub fn clipboard_panel(&self) -> Option<&ClipboardPanel> {
        self.clipboard_panel.as_ref()
    }

    /// Opens the clipboard panel in place of the keys.
    pub fn open_clipboard(&mut self) {
        let (Some(placement), Some((left, width)), Some(back)) = (&self.placement, self.column(), self.gear()) else { return };
        let m = placement.metrics;
        let view = Rect { x: 0.0, y: m.strip_height, w: placement.width as f32, h: placement.height as f32 - m.strip_height };
        let scroll = self.clipboard_panel.as_ref().map_or(0.0, |panel| panel.scroll);
        let mut panel = ClipboardPanel::new(view, back, left, width, m.key_gap, self.portrait());
        let texts = Texts::new(i18n::resolve(&self.settings.ui_language));
        panel.title = texts.tr("Clipboard").into();
        panel.paste_label = texts.tr("Paste").into();
        panel.clear_label = texts.tr("Clear history").into();
        panel.scroll = scroll;
        self.engine.commit_composition();
        self.cancel();
        self.close_settings();
        self.close_emoji();
        self.close_editing();
        self.stop_emoji_search();
        self.clipboard_panel = Some(panel);
        self.refresh_clipboard_panel();
        self.redraw_all();
        self.after_engine();
    }

    pub fn close_clipboard(&mut self) {
        if self.clipboard_panel.take().is_some() {
            self.redraw_all();
            self.chips_dirty = true;
        }
    }

    fn refresh_clipboard_panel(&mut self) {
        let Some(gap) = self.placement.as_ref().map(|p| p.metrics.key_gap) else { return };
        let now = self.engine.now.max(0) as u64;
        let items = self.clipboard.items(now);
        let entries = items
            .into_iter()
            .map(|text| {
                let pinned = self.clipboard.is_pinned(&text);
                let image = if clipboard::is_image(&text) { self.clipboard.image_data(&text) } else { None };
                (text, pinned, image)
            })
            .collect();
        let texts = Texts::new(i18n::resolve(&self.settings.ui_language));
        let Some(panel) = &mut self.clipboard_panel else { return };
        panel.set_entries(entries, gap);
        (panel.current_text, panel.current_image, panel.can_paste) = match &self.clip {
            Content::Empty => (texts.tr("Clipboard is empty").to_string(), None, false),
            Content::Text(text) => (text.chars().take(200).collect(), None, !text.is_empty()),
            Content::Secret(_) => ("\u{2022}".repeat(8), None, true),
            Content::Image(data, _) => (String::new(), Some(data.clone()), false),
        };
        self.redraw_all();
    }

    fn clipboard_outcome(&mut self, outcome: clipboard_panel::Outcome) {
        use clipboard_panel::Outcome as O;
        let now = self.engine.now.max(0) as u64;
        match outcome {
            O::Nothing => {}
            O::Redraw => self.redraw_all(),
            O::Close => self.close_clipboard(),
            O::Paste => {
                if let Content::Text(text) | Content::Secret(text) = &self.clip {
                    let text = text.clone();
                    self.engine.paste(&text);
                    self.after_engine();
                }
            }
            O::Clear => {
                self.clipboard.clear();
                self.pins_changed();
            }
            O::PasteEntry(text) => {
                if clipboard::is_image(&text) {
                    // An input method sends text only: the image goes on the
                    // clipboard, for the application to paste.
                    if let Some(data) = self.clipboard.image_data(&text) {
                        if self.field.secure {
                            return;
                        }
                        self.clip_requests.push(Request::SetImage(data, clipboard::image_mime(&text).into()));
                        self.fresh_image = None;
                        self.pasted_image = Some(text);
                        self.paste_chord();
                    }
                } else {
                    self.engine.paste(&text);
                    self.after_engine();
                }
            }
            O::Remove(text) => {
                self.clipboard.remove(&text);
                self.pins_changed();
            }
            O::TogglePin(text) => {
                let pinned = self.clipboard.is_pinned(&text);
                self.clipboard.set_pinned(&text, !pinned, now);
                self.pins_changed();
            }
        }
    }

    /// The pinned items are kept in the settings.
    fn pins_changed(&mut self) {
        let pinned = self.clipboard.pinned();
        if pinned != self.settings.clipboard_pinned {
            self.settings.clipboard_pinned = pinned;
            self.settings_changed = true;
        }
        self.refresh_clipboard_panel();
    }

    /// The compositor sends shortcuts to applications (KWin's fake input).
    pub fn set_chords(&mut self, available: bool) {
        self.chords = available;
        self.refresh_editing_panel();
        self.update_chips();
    }

    pub fn editing_panel(&self) -> Option<&EditingPanel> {
        self.editing_panel.as_ref()
    }

    fn can_select(&self) -> bool {
        self.chords && !self.field.terminal
    }

    /// The Qt version's canCopy and canCut: the selection the field reports,
    /// or Ctrl+C where the field reports nothing.
    fn abilities(&self) -> Abilities {
        let f = &self.field;
        let copy = !f.secure && (!f.selected.is_empty() || (self.chords && !f.surrounding_known));
        Abilities {
            select: self.can_select(),
            select_mode: f.select_mode,
            copy,
            cut: copy && !f.terminal,
            paste: matches!(&self.clip, Content::Text(text) | Content::Secret(text) if !text.is_empty()),
        }
    }

    /// Opens the text-editing panel in place of the keys.
    pub fn open_editing(&mut self) {
        let (Some(placement), Some((left, width)), Some(back)) = (&self.placement, self.column(), self.gear()) else { return };
        let m = placement.metrics;
        let view = Rect { x: 0.0, y: m.strip_height, w: placement.width as f32, h: placement.height as f32 - m.strip_height };
        let mut panel = EditingPanel::new(view, back, left, width, m.key_gap, self.portrait());
        panel.title = Texts::new(i18n::resolve(&self.settings.ui_language)).tr("Text editing").into();
        self.engine.commit_composition();
        self.cancel();
        self.close_settings();
        self.close_emoji();
        self.close_clipboard();
        self.stop_emoji_search();
        self.editing_panel = Some(panel);
        self.refresh_editing_panel();
        self.after_engine();
    }

    pub fn close_editing(&mut self) {
        if self.editing_panel.take().is_some() {
            self.field.select_mode = false;
            self.redraw_all();
            self.chips_dirty = true;
        }
    }

    fn refresh_editing_panel(&mut self) {
        if self.editing_panel.is_none() {
            return;
        }
        let can = self.abilities();
        let texts = Texts::new(i18n::resolve(&self.settings.ui_language));
        let Some(panel) = &mut self.editing_panel else { return };
        let old = panel.buttons.clone();
        panel.set_abilities(can, |text| texts.tr(text).to_string());
        if panel.buttons != old {
            self.redraw_all();
        }
    }

    fn editing_outcome(&mut self, outcome: editing_panel::Outcome) {
        use editing_panel::Outcome as O;
        match outcome {
            O::Nothing => {}
            O::Redraw => self.redraw_all(),
            O::Close => self.close_editing(),
            O::Press(button) => {
                self.edit(button);
                self.redraw_all();
            }
        }
    }

    /// A shortcut to the application, after the word being typed.
    fn chord(&mut self, chord: Chord) {
        if self.chords {
            self.engine.chord(chord);
        }
    }

    /// Ctrl+V: the application pastes what is on the clipboard (an image).
    fn paste_chord(&mut self) {
        if !self.field.secure {
            self.chord(Chord::ctrl(ChordKey::V));
        }
    }

    /// A button of the text-editing panel (the Qt version's bridge).
    fn edit(&mut self, button: Button) {
        let arrow = |key: Key, chord_key: ChordKey| (key, chord_key);
        let movement = match button {
            Button::Up => Some(arrow(Key::Up, ChordKey::Up)),
            Button::Down => Some(arrow(Key::Down, ChordKey::Down)),
            Button::Left => Some(arrow(Key::Left, ChordKey::Left)),
            Button::Right => Some(arrow(Key::Right, ChordKey::Right)),
            Button::Home => Some(arrow(Key::Home, ChordKey::Home)),
            Button::End => Some(arrow(Key::End, ChordKey::End)),
            _ => None,
        };
        if let Some((key, chord_key)) = movement {
            // Selecting: Shift+arrow extends the selection.
            if self.field.select_mode && self.can_select() {
                self.chord(Chord::shift(chord_key));
            } else {
                self.engine.edit_key(key);
            }
            return self.after_engine();
        }
        let can = self.abilities();
        match button {
            Button::Select if can.select => self.field.select_mode = !self.field.select_mode,
            Button::SelectAll if can.select => self.chord(Chord::ctrl(ChordKey::A)),
            Button::Undo if can.select && !self.field.secure => self.chord(Chord::ctrl(ChordKey::Z)),
            Button::Redo if can.select && !self.field.secure => self.chord(Chord::ctrl_shift(ChordKey::Z)),
            Button::Copy if !self.field.secure => {
                if self.chords {
                    // The application copies its own selection; in a
                    // terminal Ctrl+C would interrupt its program.
                    let terminal = self.field.terminal;
                    self.chord(if terminal { Chord::ctrl_shift(ChordKey::C) } else { Chord::ctrl(ChordKey::C) });
                } else if !self.field.selected.is_empty() {
                    self.clip_requests.push(Request::SetText(self.field.selected.clone()));
                }
            }
            Button::Cut if can.cut => {
                if self.chords {
                    self.chord(Chord::ctrl(ChordKey::X));
                    self.field.select_mode = false;
                } else if !self.field.selected.is_empty() {
                    let selected = std::mem::take(&mut self.field.selected);
                    self.clip_requests.push(Request::SetText(selected));
                    self.engine.edit_key(Key::Backspace); // deletes the selection
                }
            }
            Button::Paste => match &self.clip {
                Content::Text(text) | Content::Secret(text) if !text.is_empty() => {
                    let text = text.clone();
                    self.engine.paste(&text);
                }
                Content::Image(..) => self.paste_chord(),
                _ => {}
            },
            Button::Delete => self.engine.edit_key(Key::Delete),
            Button::Backspace => self.backspace(),
            _ => {}
        }
        self.refresh_editing_panel();
        self.after_engine();
    }

    /// The slide from Backspace reached `step` (from `done`). With shortcuts
    /// it selects whole words before the cursor (Ctrl+Shift+Left), sliding
    /// back takes them out again, the release deletes the selection
    /// (LatinIME's delete pointer, as in the Qt version); otherwise each step
    /// deletes a character.
    fn delete_slide(&mut self, pointer: i32, step: usize, done: usize) {
        let selects = self.can_select() && !self.field.secure && !self.inline_field();
        let step = step.min(64);
        if selects {
            if done == 0 && step > 0 {
                self.engine.commit_composition();
                self.engine.reset_composition();
            }
            for _ in done..step {
                self.engine.chord(Chord::ctrl_shift(ChordKey::Left));
            }
            for _ in step..done {
                self.engine.chord(Chord::ctrl_shift(ChordKey::Right));
            }
        } else if step > done {
            self.engine.backspace_repeated(step - done);
            self.after_engine();
        } else {
            return;
        }
        if let Some(held) = self.held.as_mut().filter(|held| held.pointer == pointer) {
            held.delete_slide = held.delete_slide.map(|(start, _)| (start, step));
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
        if let Some(panel) = &mut self.emoji_panel {
            let outcome = panel.down(pointer, x, y, now);
            return self.panel_outcome(outcome);
        }
        if let Some(panel) = &mut self.clipboard_panel {
            let outcome = panel.down(pointer, x, y, now);
            return self.clipboard_outcome(outcome);
        }
        if let Some(panel) = &mut self.editing_panel {
            let outcome = panel.down(pointer, x, y);
            return self.editing_outcome(outcome);
        }
        if let Some(at) = self.tools.iter().position(|tool| tool.rect.distance(x, y) == 0.0) {
            self.finish();
            self.held_tool = Some((pointer, at));
            return;
        }
        if self.resize_touch(pointer, x, y, Phase::Down) {
            return;
        }
        let strip = self.placement.as_ref().map_or(0.0, |p| p.metrics.strip_height);
        if let Some(entry) = self.word_entry.as_ref().filter(|_| y < strip) {
            let (close, confirm) = (entry.close.distance(x, y) < 8.0, entry.confirm.distance(x, y) < 8.0);
            self.finish();
            if close || confirm {
                self.held_entry = Some((pointer, confirm));
            }
            return;
        }
        if let Some(search) = self.emoji_search.as_ref().filter(|_| y < strip) {
            let result = search.results.iter().position(|(_, rect)| rect.distance(x, y) == 0.0);
            let close = search.close.distance(x, y) < 8.0;
            self.finish();
            if result.is_some() || close {
                self.held_search = Some((pointer, result));
            }
            return;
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
        let mut held =
            Held { pointer, key, since: now, repeat: None, done: false, asked: false, at: (x, y), origin, glide: None, delete_slide: None };
        if self.settings.key_sound && self.can_play_sound {
            self.sounds.push(match self.action(key) {
                Some(Action::Backspace) => "delete",
                Some(Action::Space) => "space",
                Some(Action::Enter) => "return",
                _ => "click",
            });
        }
        if self.action(key) == Some(Action::Backspace) {
            self.backspace();
            held.repeat = Some((now + self.long_press_ms(), 0));
            held.done = true;
            held.delete_slide = Some((x, 0));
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
        if let Some(panel) = &mut self.emoji_panel {
            let outcome = panel.moved(pointer, x, y);
            return self.panel_outcome(outcome);
        }
        if let Some(panel) = &mut self.clipboard_panel {
            let outcome = panel.moved(pointer, x, y);
            return self.clipboard_outcome(outcome);
        }
        if let Some(panel) = &mut self.editing_panel {
            let outcome = panel.moved(pointer, x, y);
            return self.editing_outcome(outcome);
        }
        if self.resize_touch(pointer, x, y, Phase::Move) {
            return;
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
        if let Some((start, done)) = held.delete_slide {
            // Gboard: sliding left from Backspace deletes word by word.
            let width = self.placement.as_ref().map_or(60.0, |p| p.keys[held.key].rect.w);
            let step = ((start - x) / (width * 0.2).max(18.0)).floor().max(0.0) as usize;
            if step != done {
                held.repeat = None;
                return self.delete_slide(pointer, step, done);
            }
            return;
        }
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
        self.held = new.map(|key| Held {
            pointer,
            key,
            since: now,
            repeat: None,
            done: false,
            asked: false,
            at: (x, y),
            origin,
            glide: None,
            delete_slide: None,
        });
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
        if let Some(panel) = &mut self.emoji_panel {
            let outcome = panel.up(pointer);
            return self.panel_outcome(outcome);
        }
        if let Some(panel) = &mut self.clipboard_panel {
            let outcome = panel.up(pointer);
            return self.clipboard_outcome(outcome);
        }
        if let Some(panel) = &mut self.editing_panel {
            let outcome = panel.up(pointer);
            return self.editing_outcome(outcome);
        }
        if let Some((_, at)) = self.held_tool.take_if(|(held, _)| *held == pointer) {
            let id = self.tools.get(at).map(|tool| tool.id);
            self.toolbar_expanded = id == Some("more");
            self.chips_dirty = true;
            return match id {
                Some("clipboard") => self.open_clipboard(),
                Some("emoji") => self.open_emoji(),
                Some("text-editing") => self.open_editing(),
                Some("settings") => self.open_settings(),
                Some("one-handed") => self.comma_action(2),
                Some("resize") => {
                    self.update_chips();
                    self.toggle_resize()
                }
                _ => self.update_chips(),
            };
        }
        if self.resize_touch(pointer, 0.0, 0.0, Phase::Up) {
            return;
        }
        if let Some((_, confirm)) = self.held_entry.take_if(|(held, _)| *held == pointer) {
            return if confirm { self.confirm_word_entry() } else { self.stop_word_entry() };
        }
        if let Some((_, result)) = self.held_search.take_if(|(held, _)| *held == pointer) {
            let glyph = result.and_then(|at| self.emoji_search.as_ref()?.results.get(at).map(|(glyph, _)| glyph.clone()));
            match glyph {
                Some(glyph) => self.insert_emoji(&glyph),
                None => self.stop_emoji_search(),
            }
            return;
        }
        if self.held_gear.take_if(|held| *held == pointer).is_some() {
            return self.open_settings();
        }
        if let Some(held) = self.held_chip.take_if(|held| held.pointer == pointer) {
            if held.done {
                return;
            }
            let chip = self.chips[held.chip].clone();
            if let Some(morse) = &chip.morse {
                if morse.now {
                    self.send_morse();
                } else {
                    // A sign the code can become: typed in its place.
                    self.morse_send_at = None;
                    self.morse.clear();
                    self.type_morse(&chip.text);
                }
                return self.after_engine();
            }
            if chip.save {
                if let Some(word) = self.save_candidate.take() {
                    self.engine.add_user_word(&word);
                }
                return self.after_engine();
            }
            if chip.image.is_some() {
                // It is on the clipboard already: the application pastes it.
                self.pasted_image = self.fresh_image.take().map(|(key, _)| key);
                self.paste_chord();
                return self.after_engine();
            }
            if chip.clipboard {
                let whole = held.chip == 0;
                let text = if whole { self.clip_fresh.take().map(|(text, _)| text).unwrap_or_default() } else { chip.text.clone() };
                self.clip_fresh = None;
                self.engine.paste(&text);
                return self.after_engine();
            }
            let text = chip.text;
            if emoji::is_emoji(&text) {
                // An emoji for the word: the word stays, the emoji after it.
                self.engine.commit_composition();
                self.engine.type_text(" ");
                return self.insert_emoji(&text);
            }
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
        self.held_search = None;
        self.held_entry = None;
        if let Some(resize) = &mut self.resize {
            resize.drag = None;
            resize.held = None;
        }
        if let Some(screen) = &mut self.screen {
            screen.cancel();
        }
        if let Some(panel) = &mut self.emoji_panel {
            panel.cancel();
        }
        if let Some(panel) = &mut self.clipboard_panel {
            panel.cancel();
        }
        if let Some(panel) = &mut self.editing_panel {
            panel.cancel();
        }
        self.held_tool = None;
        if let Some((_, words)) = self.held.as_ref().and_then(|held| held.delete_slide) {
            // A taken-away slide deletes nothing: the selection goes back.
            let pointer = self.held.as_ref().map_or(0, |held| held.pointer);
            self.delete_slide(pointer, 0, words);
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
        if let Some((_, words)) = held.delete_slide {
            // The words the slide selected go.
            if words > 0 && self.can_select() && !self.field.secure && !self.inline_field() {
                self.engine.chord(Chord::plain(ChordKey::Backspace));
            }
            self.mark(held.key);
            return self.after_engine();
        }
        self.mark(held.key);
        self.last_tap = self.engine.now as u64;
        if let Some(popup) = self.popup.take() {
            self.redraw_all();
            if popup.actions {
                return self.comma_action(popup.selected);
            }
            self.flush_morse();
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
        if self.glide_disabled || self.model.symbols_active() || self.inline_field() {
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
        self.clip_fresh = None;
        if self.type_into_search(text) {
            return self.after_engine();
        }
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

    /// A choice of the comma's long press.
    fn comma_action(&mut self, choice: usize) {
        match choice {
            0 => self.open_emoji(),
            1 => self.open_settings(),
            _ => {
                // Gboard's hand: one-handed on, or back to the full width.
                let mut settings = self.settings.clone();
                let one_handed = matches!(settings.layout_mode.as_str(), "left" | "right");
                settings.layout_mode = if one_handed { "full" } else { "right" }.into();
                self.apply_settings(settings);
                self.settings_changed = true;
            }
        }
    }

    fn type_key(&mut self, key: usize) {
        let Some(action) = self.action(key) else { return };
        self.clip_fresh = None; // typing dismisses the paste offer
        match action {
            Action::MorseDot => return self.key_morse(false),
            Action::MorseDash => return self.key_morse(true),
            // Gboard: Space sends the keyed sign (and types no space).
            Action::Space if self.send_morse() => return self.after_engine(),
            Action::Space | Action::Backspace | Action::Shift => self.morse_space_at = None,
            Action::Language => self.drop_morse(),
            _ => self.flush_morse(),
        }
        match action {
            Action::Text(text) => return self.type_text(&self.model.cased(&text)),
            Action::Space if self.type_into_search(" ") => {}
            Action::Space => self.engine.space(),
            Action::Backspace => return self.backspace(),
            Action::Enter if self.word_entry.is_some() => return self.confirm_word_entry(),
            Action::Enter if self.emoji_search.is_some() => self.stop_emoji_search(),
            Action::Enter => self.engine.enter(),
            Action::Emoji(glyph) => return self.insert_emoji(&glyph),
            Action::EmojiPanel => return self.open_emoji(),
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
            Action::MorseDot | Action::MorseDash => {}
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
        if self.morse_send_at.is_some_and(|at| now >= at) {
            self.send_morse();
            self.after_engine();
        }
        if self.morse_space_at.take_if(|at| now >= *at).is_some() && !self.morse.pending() && !self.engine.current_word().is_empty() {
            // Gboard "Word timeout": a pause after the letters ends the word.
            if !self.type_into_search(" ") {
                self.engine.space();
            }
            self.after_engine();
        }
        let long_press = self.long_press_ms();
        if let Some(panel) = &mut self.emoji_panel {
            let outcome = panel.tick(now, long_press, &self.emoji);
            return self.panel_outcome(outcome);
        }
        if let Some(panel) = &mut self.clipboard_panel {
            let outcome = panel.tick(now, long_press);
            return self.clipboard_outcome(outcome);
        }
        if let Some(held) = self.held_chip.filter(|held| !held.done && now >= held.since + long_press) {
            // Gboard: a long press removes a suggestion (a word, not a sign).
            let chip = self.chips[held.chip].clone();
            if !chip.save && chip.morse.is_none() && chip.text.chars().next().is_some_and(char::is_alphabetic) {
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
        let Some(held) = &self.held else { return };
        let key = held.key;
        let morse = self.morse_key(key);
        let Some(held) = &mut self.held else { return };
        if let Some((at, count)) = held.repeat {
            if now >= at {
                let count = count + 1;
                let step = match morse {
                    Some(_) => MORSE_REPEAT_MS,
                    None if count >= FAST_REPEAT_AFTER => FAST_REPEAT_MS,
                    None => REPEAT_MS,
                };
                held.repeat = Some((now + step, count));
                match morse {
                    Some(dash) => self.key_morse(dash),
                    None => self.backspace(),
                }
            }
            return;
        }
        if held.asked || now < held.since + long_press {
            return;
        }
        held.asked = true; // without choices the key is simply typed on release
        if let Some(dash) = morse.filter(|_| self.settings.morse_key_repeat) {
            // Gboard "Key repeat": a held Morse key keys again and again.
            held.done = true;
            held.repeat = Some((now + MORSE_REPEAT_MS, 0));
            return self.key_morse(dash);
        }
        let Some(placement) = &self.placement else { return };
        let Action::Text(text) = &placement.keys[key].key.action else { return };
        // The comma of the bottom row: Gboard's emoji, settings, one hand.
        let bottom = placement.keys.last().map_or(0.0, |last| last.rect.y);
        let actions = text == "," && placement.keys[key].rect.y == bottom;
        let choices = if actions { COMMA_ACTIONS.iter().map(|c| c.to_string()).collect() } else { self.model.alternates(text) };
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
        self.popup = Some(Popup { key, choices, selected: 0, rect: Rect { x, y, w, h: m.popup_height }, cell, actions });
        self.redraw_all();
    }

    /// When `tick` has work next: a key held, a Morse pause.
    pub fn deadline(&self) -> Option<u64> {
        [self.held_deadline(), self.morse_send_at, self.morse_space_at].into_iter().flatten().min()
    }

    fn held_deadline(&self) -> Option<u64> {
        if let Some(panel) = &self.emoji_panel {
            return panel.deadline(self.long_press_ms());
        }
        if let Some(panel) = &self.clipboard_panel {
            return panel.deadline(self.long_press_ms());
        }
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
        self.field = FieldState::default();
        self.toolbar_expanded = false;
        self.shortcuts.reload(); // edits count without a restart
        self.refresh_editing_panel();
        self.engine.set_sensitive(false);
        self.engine.reset_input_context();
        self.after_engine();
    }

    /// The text field is gone (its text input was switched off).
    pub fn leave_field(&mut self, now: u64) {
        self.engine.now = now as i64;
        self.close_settings();
        self.close_emoji();
        self.close_clipboard();
        self.close_editing();
        self.stop_emoji_search();
        if self.word_entry.take().is_some() || self.resize.take().is_some() {
            self.redraw_all();
        }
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
        // The selection, for Copy and Cut.
        let (from, to) = (cursor.min(anchor).min(text.len()), cursor.max(anchor).min(text.len()));
        self.field.selected = text.get(from..to).unwrap_or_default().to_string();
        self.field.surrounding_known = true;
        self.engine.sync_surrounding(text, cursor, anchor);
        self.refresh_editing_panel();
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
        self.field.secure = secure;
        self.field.terminal = purpose == 12;
        self.refresh_editing_panel();
        self.after_engine();
    }

    /// Shift comes on at the start of a sentence and goes off again when the
    /// cursor leaves it, unless the user set Shift.
    fn update_auto_shift(&mut self) {
        // The emoji search is typed in lowercase.
        let wanted = !self.model.symbols_active() && !self.inline_field() && self.engine.wants_auto_uppercase();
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

#[cfg(test)]
mod emoji_tests {
    use super::*;

    fn data(name: &str) -> Vec<std::path::PathBuf> {
        vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data").join(name)]
    }

    /// The built-in short list of emoji, the CLDR keywords of the repository.
    fn board(settings: Settings) -> Board {
        let mut board = Board::new(Paths { emoji: data("emoji"), frequency: data("frequency"), ..Paths::default() });
        board.apply_settings(Settings { ui_language: "en".into(), ..settings });
        board.resize(1707, Metrics::LANDSCAPE);
        board.take_dirty();
        board
    }

    fn centre(board: &Board, find: impl Fn(&Action) -> bool) -> (f32, f32) {
        let rect = board.placement().unwrap().keys.iter().find(|placed| find(&placed.key.action)).unwrap().rect;
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    fn mid(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    fn tap(board: &mut Board, at: (f32, f32), now: u64) {
        board.down(0, at.0, at.1, now);
        board.up(0, now);
    }

    /// All that was sent, as one text (commits only).
    fn sent(board: &mut Board) -> String {
        board.take_outputs().into_iter().filter_map(|op| if let Op::Commit(text) = op { Some(text) } else { None }).collect()
    }

    fn type_word(board: &mut Board, word: &str) {
        for letter in word.chars() {
            let at = centre(board, |action| *action == Action::Text(letter.to_string()));
            tap(board, at, 0);
        }
    }

    #[test]
    fn the_emoji_key_opens_the_panel() {
        let mut b = board(Settings { show_emoji_key: true, ..Settings::default() });
        let key = centre(&b, |action| *action == Action::EmojiPanel);
        let space = b.placement().unwrap().keys.iter().find(|placed| placed.key.action == Action::Space).unwrap().rect;
        let globe = b.placement().unwrap().keys.iter().find(|placed| placed.key.action == Action::Language).unwrap().rect;
        assert!((space.w - 3.0 * globe.w).abs() < 30.0, "Space gives the emoji key its room");
        tap(&mut b, key, 0);
        let panel = b.emoji_panel().expect("open");
        assert_eq!(panel.title, "Emoji");
        assert_eq!(panel.category, "All");
        let (cell, glyph) = (panel.cell(0), panel.glyphs[0].clone());
        tap(&mut b, mid(cell), 10);
        assert_eq!(sent(&mut b), glyph);
        assert_eq!(b.emoji.recent(), std::slice::from_ref(&glyph));
        assert!(b.take_settings_changed());
        assert_eq!(b.settings().emoji_recent, [glyph]);
        // "Recent" comes first now; a category is chosen by its tab.
        let panel = b.emoji_panel().unwrap();
        let food = panel.categories.iter().find(|(name, _)| *name == "Food").unwrap().1;
        tap(&mut b, mid(food), 20);
        assert_eq!(b.emoji_panel().unwrap().glyphs[0], "🍎");
        // Backspace deletes, "ABC" goes back to the letters.
        let backspace = b.emoji_panel().unwrap().backspace;
        tap(&mut b, mid(backspace), 30);
        assert_eq!(b.take_outputs(), [Op::Key(Key::Backspace)]);
        let abc = b.emoji_panel().unwrap().abc;
        tap(&mut b, mid(abc), 40);
        assert!(b.emoji_panel().is_none());
        // Opened again: the category stays.
        tap(&mut b, key, 50);
        assert_eq!(b.emoji_panel().unwrap().category, "Food");
    }

    #[test]
    fn the_fast_access_row() {
        let mut b = board(Settings::default());
        let plain = b.placement().unwrap().height;
        let mut settings = b.settings().clone();
        settings.emoji_row = true;
        b.apply_settings(settings);
        assert_eq!(b.take_dirty(), Dirty::Resize);
        b.resize(1707, Metrics::LANDSCAPE);
        let placement = b.placement().unwrap();
        assert_eq!(placement.height, plain + 58 + 7);
        let row: Vec<_> = placement.keys.iter().take(10).map(|placed| placed.key.action.clone()).collect();
        assert_eq!(row[0], Action::Emoji("😂".into()));
        assert!(matches!(&placement.keys[10].key.action, Action::Text(q) if q == "q"));
        let second = centre(&b, |action| *action == Action::Emoji("❤️".into()));
        tap(&mut b, second, 0);
        assert_eq!(sent(&mut b), "❤️");
        // Used emoji come first.
        assert_eq!(b.placement().unwrap().keys[0].key.action, Action::Emoji("❤️".into()));
        assert_eq!(b.placement().unwrap().keys[1].key.action, Action::Emoji("😂".into()));
    }

    #[test]
    fn an_emoji_for_the_typed_word() {
        let mut b = board(Settings::default());
        type_word(&mut b, "pizza");
        let chip = b.chips().iter().find(|chip| chip.text == "🍕").expect("suggested").rect;
        tap(&mut b, mid(chip), 100);
        assert_eq!(sent(&mut b), "Pizza 🍕", "the word stays, the emoji after it");
        // Not when switched off.
        let mut settings = b.settings().clone();
        settings.emoji_suggestions = false;
        b.apply_settings(settings);
        type_word(&mut b, "pizza");
        assert!(b.chips().iter().all(|chip| chip.text != "🍕"));
    }

    #[test]
    fn the_comma_holds_emoji_settings_and_one_hand() {
        let mut b = board(Settings::default());
        let comma = centre(&b, |action| *action == Action::Text(",".into()));
        b.down(0, comma.0, comma.1, 0);
        b.tick(300);
        let popup = b.popup().unwrap().clone();
        assert!(popup.actions);
        assert_eq!(popup.choices.len(), 3);
        b.up(0, 400);
        assert!(b.emoji_panel().is_some(), "the first choice is the emoji panel");
        assert!(b.take_outputs().is_empty());
        let back = b.emoji_panel().unwrap().back;
        tap(&mut b, mid(back), 500);
        // The hand: one-handed, and back.
        b.down(0, comma.0, comma.1, 1000);
        b.tick(1300);
        let popup = b.popup().unwrap().clone();
        b.moved(0, popup.rect.x + popup.cell * 2.5, comma.1, 1400);
        b.up(0, 1500);
        assert_eq!(b.settings().layout_mode, "right");
        assert!(b.take_settings_changed());
    }

    #[test]
    fn searching_with_the_letters() {
        let mut b = board(Settings::default());
        b.open_emoji();
        let search = b.emoji_panel().unwrap().search;
        tap(&mut b, mid(search), 0);
        assert!(b.emoji_panel().is_none(), "the letters are back");
        assert_eq!(b.emoji_search().unwrap().results[0].0, "😀", "smileys before anything was used");
        type_word(&mut b, "pizz");
        assert!(b.take_outputs().is_empty(), "the letters go into the search");
        let search = b.emoji_search().unwrap();
        assert_eq!(search.query, "pizz");
        assert_eq!(search.results[0].0, "🍕");
        let back = centre(&b, |action| *action == Action::Backspace);
        tap(&mut b, back, 0);
        assert_eq!(b.emoji_search().unwrap().query, "piz");
        let result = b.emoji_search().unwrap().results[0].1;
        tap(&mut b, mid(result), 0);
        assert_eq!(sent(&mut b), "🍕");
        assert!(b.emoji_search().is_none(), "a result ends the search");
        // Enter ends it too, typing nothing.
        b.start_emoji_search();
        let enter = centre(&b, |action| *action == Action::Enter);
        tap(&mut b, enter, 0);
        assert!(b.emoji_search().is_none());
        assert!(b.take_outputs().is_empty());
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use crate::editing_panel::Button;

    fn board() -> Board {
        let dir = std::env::temp_dir().join(format!("tastra-board-clip-{}", std::process::id()));
        let mut board = Board::new(Paths { clipboard_images: vec![dir], ..Paths::default() });
        board.apply_settings(Settings { ui_language: "en".into(), ..Settings::default() });
        board.resize(1707, Metrics::LANDSCAPE);
        board.take_dirty();
        board
    }

    fn mid(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    fn tap(board: &mut Board, at: (f32, f32), now: u64) {
        board.down(0, at.0, at.1, now);
        board.up(0, now);
    }

    fn sent(board: &mut Board) -> String {
        board.take_outputs().into_iter().filter_map(|op| if let Op::Commit(text) = op { Some(text) } else { None }).collect()
    }

    #[test]
    fn the_toolbar_opens_the_clipboard() {
        let mut b = board();
        let tools: Vec<_> = b.tools().iter().map(|tool| tool.id).collect();
        assert_eq!(tools, ["clipboard", "emoji", "text-editing", "resize"]);
        let clip = b.tools()[0].rect;
        tap(&mut b, mid(clip), 0);
        let panel = b.clipboard_panel().expect("open");
        assert_eq!(panel.current_text, "Clipboard is empty");
        assert!(!panel.can_paste);
        // Something is copied: it is shown, kept, pasted.
        b.clipboard_changed(Content::Text("hello world".into()), 10);
        let panel = b.clipboard_panel().unwrap();
        assert_eq!(panel.current_text, "hello world");
        assert_eq!(panel.entries.len(), 1);
        let paste = panel.paste;
        tap(&mut b, mid(paste), 20);
        assert_eq!(sent(&mut b), "hello world");
        // A long press pins an entry; the pins are in the settings.
        let entry = b.clipboard_panel().unwrap().entry_rect(0);
        b.down(0, entry.x + 20.0, entry.y + 10.0, 100);
        b.tick(500);
        b.up(0, 600);
        assert!(b.take_outputs().is_empty(), "a long press pastes nothing");
        assert_eq!(b.settings().clipboard_pinned, ["hello world"]);
        assert!(b.take_settings_changed());
        assert!(b.clipboard_panel().unwrap().entries[0].pinned);
        // A tap on an entry pastes it; the cross removes it.
        tap(&mut b, (entry.x + 20.0, entry.y + 10.0), 700);
        assert_eq!(sent(&mut b), "hello world");
        let remove = b.clipboard_panel().unwrap().remove_rect(0);
        tap(&mut b, mid(remove), 800);
        assert!(b.clipboard_panel().unwrap().entries.is_empty());
        assert!(b.settings().clipboard_pinned.is_empty());
        let back = b.clipboard_panel().unwrap().back;
        tap(&mut b, mid(back), 900);
        assert!(b.clipboard_panel().is_none());
    }

    #[test]
    fn a_fresh_copy_and_its_parts_in_the_strip() {
        let mut b = board();
        b.clipboard_changed(Content::Text("Call +49 151 2345 6789 today".into()), 1000);
        let chips: Vec<_> = b.chips().iter().map(|chip| (chip.text.as_str(), chip.clipboard)).collect();
        assert_eq!(chips, [("Call +49 151 2345 6789 today", true), ("+49 151 2345 6789", true)]);
        assert!(b.tools().is_empty());
        let part = b.chips()[1].rect;
        tap(&mut b, mid(part), 2000);
        assert_eq!(sent(&mut b), "+49 151 2345 6789");
        assert!(b.chips().is_empty(), "offered once");
        // A secret is pasted from the panel but never kept or offered.
        b.clipboard_changed(Content::Secret("hunter2".into()), 3000);
        assert!(b.chips().is_empty());
        b.open_clipboard();
        let panel = b.clipboard_panel().unwrap();
        assert_eq!(panel.current_text, "••••••••");
        assert_eq!(panel.entries.len(), 1, "only the earlier copy");
        // An image goes on the clipboard when chosen from the history.
        let png = std::rc::Rc::new(vec![1u8, 2, 3]);
        b.clipboard_changed(Content::Image(png.clone(), "image/png".into()), 4000);
        let entry = b.clipboard_panel().unwrap().entry_rect(0);
        assert!(b.clipboard_panel().unwrap().entries[0].image.is_some());
        tap(&mut b, (entry.x + 20.0, entry.y + 10.0), 5000);
        assert_eq!(b.take_clipboard_requests(), [Request::SetImage(png, "image/png".into())]);
    }

    fn chords(board: &mut Board) -> Vec<Op> {
        board.take_outputs().into_iter().filter(|op| matches!(op, Op::Chord(_) | Op::Key(_))).collect()
    }

    fn press(board: &mut Board, which: Button, now: u64) {
        let at = mid(board.editing_panel().unwrap().buttons.iter().find(|b| b.button == which).expect("shown").rect);
        tap(board, at, now);
    }

    #[test]
    fn the_editing_panel_moves_selects_and_copies_with_shortcuts() {
        let mut b = board();
        b.set_chords(true);
        let edit = b.tools().iter().find(|tool| tool.id == "text-editing").unwrap().rect;
        tap(&mut b, mid(edit), 0);
        let panel = b.editing_panel().expect("open");
        assert_eq!(panel.title, "Text editing");
        assert_eq!(panel.buttons.len(), 15);
        press(&mut b, Button::Left, 10);
        assert_eq!(chords(&mut b), [Op::Key(Key::Left)]);
        // Select: the arrows extend the selection with Shift.
        press(&mut b, Button::Select, 20);
        assert!(b.editing_panel().unwrap().buttons.iter().any(|b| b.button == Button::Select && b.accent));
        press(&mut b, Button::Right, 30);
        assert_eq!(chords(&mut b), [Op::Chord(Chord::shift(ChordKey::Right))]);
        press(&mut b, Button::Copy, 40);
        press(&mut b, Button::Cut, 50);
        press(&mut b, Button::SelectAll, 60);
        press(&mut b, Button::Undo, 70);
        press(&mut b, Button::Redo, 80);
        press(&mut b, Button::Delete, 90);
        assert_eq!(
            chords(&mut b),
            [
                Op::Chord(Chord::ctrl(ChordKey::C)),
                Op::Chord(Chord::ctrl(ChordKey::X)),
                Op::Chord(Chord::ctrl(ChordKey::A)),
                Op::Chord(Chord::ctrl(ChordKey::Z)),
                Op::Chord(Chord::ctrl_shift(ChordKey::Z)),
                Op::Key(Key::Delete),
            ]
        );
        // Cut ends the selecting.
        assert!(!b.editing_panel().unwrap().buttons.iter().any(|b| b.accent));
        // A terminal: Copy is Ctrl+Shift+C, no Cut, no Select.
        b.set_content_type(0, 12);
        assert!(!b.editing_panel().unwrap().buttons.iter().any(|b| b.button == Button::Select));
        press(&mut b, Button::Copy, 100);
        assert_eq!(chords(&mut b), [Op::Chord(Chord::ctrl_shift(ChordKey::C))]);
        assert!(!b.editing_panel().unwrap().buttons.iter().find(|b| b.button == Button::Cut).unwrap().enabled);
        // A password: nothing is copied.
        b.set_content_type(0, 8);
        press(&mut b, Button::Copy, 110);
        assert!(chords(&mut b).is_empty());
        let back = b.editing_panel().unwrap().back;
        tap(&mut b, mid(back), 120);
        assert!(b.editing_panel().is_none());
    }

    #[test]
    fn without_shortcuts_copy_and_cut_take_the_reported_selection() {
        let mut b = board();
        b.open_editing();
        assert!(!b.editing_panel().unwrap().buttons.iter().any(|b| b.button == Button::Select || b.button == Button::Undo));
        let copy = b.editing_panel().unwrap().buttons.iter().find(|b| b.button == Button::Copy).unwrap().clone();
        assert!(!copy.enabled, "nothing selected");
        b.set_surrounding("Hello wörld", 6, 12, 0);
        press(&mut b, Button::Copy, 10);
        assert_eq!(b.take_clipboard_requests(), [Request::SetText("wörld".into())]);
        press(&mut b, Button::Cut, 20);
        assert_eq!(b.take_clipboard_requests(), [Request::SetText("wörld".into())]);
        assert_eq!(chords(&mut b), [Op::Key(Key::Backspace)]);
        // Paste: the clipboard's text.
        b.clipboard_changed(Content::Text("pasted".into()), 30);
        press(&mut b, Button::Paste, 40);
        assert_eq!(sent(&mut b), "pasted");
    }

    #[test]
    fn dots_show_the_toolbar_in_place_of_the_words() {
        let mut b = board();
        let at = b.placement().unwrap().keys.iter().find(|k| k.key.action == Action::Text("t".into())).unwrap().rect;
        tap(&mut b, mid(at), 0);
        assert!(!b.chips().is_empty(), "words");
        let tools: Vec<_> = b.tools().iter().map(|tool| tool.id).collect();
        assert_eq!(tools, ["more"]);
        let more = b.tools()[0].rect;
        assert!(b.chips().iter().all(|chip| chip.rect.x + chip.rect.w <= more.x + 0.5), "the words leave room");
        tap(&mut b, mid(more), 10);
        assert!(b.chips().is_empty());
        let tools: Vec<_> = b.tools().iter().map(|tool| tool.id).collect();
        assert_eq!(tools, ["less", "clipboard", "emoji", "text-editing", "resize"]);
        let less = b.tools()[0].rect;
        tap(&mut b, mid(less), 20);
        assert!(!b.chips().is_empty(), "the words are back");
        // A tool closes the toolbar again.
        let first = b.tools()[0].rect;
        tap(&mut b, mid(first), 30);
        let edit = b.tools().iter().find(|tool| tool.id == "text-editing").unwrap().rect;
        tap(&mut b, mid(edit), 40);
        assert!(b.editing_panel().is_some());
    }

    #[test]
    fn a_fresh_image_is_pasted_with_ctrl_v() {
        let mut b = board();
        let png = std::rc::Rc::new(vec![9u8, 8, 7]);
        b.clipboard_changed(Content::Image(png.clone(), "image/png".into()), 1000);
        assert!(b.chips().is_empty(), "no shortcuts: no chip");
        b.set_chords(true);
        b.clipboard_changed(Content::Image(png.clone(), "image/png".into()), 1000);
        let chip = b.chips().first().expect("the image chip").clone();
        assert!(chip.image.is_some());
        tap(&mut b, mid(chip.rect), 2000);
        assert_eq!(chords(&mut b), [Op::Chord(Chord::ctrl(ChordKey::V))]);
        assert!(b.chips().is_empty(), "offered once");
        // An image pasted from the history goes on the clipboard, then Ctrl+V;
        // the clipboard telling of it again offers nothing.
        b.open_clipboard();
        let entry = b.clipboard_panel().unwrap().entry_rect(0);
        tap(&mut b, (entry.x + 20.0, entry.y + 10.0), 3000);
        assert_eq!(b.take_clipboard_requests(), [Request::SetImage(png.clone(), "image/png".into())]);
        assert_eq!(chords(&mut b), [Op::Chord(Chord::ctrl(ChordKey::V))]);
        b.close_clipboard();
        b.clipboard_changed(Content::Image(png, "image/png".into()), 3100);
        assert!(b.chips().is_empty());
    }

    #[test]
    fn sliding_left_from_backspace_deletes_words() {
        let mut b = board();
        b.set_chords(true);
        let back = b.placement().unwrap().keys.iter().find(|k| k.key.action == Action::Backspace).unwrap().rect;
        let (x, y) = mid(back);
        b.down(0, x, y, 0);
        assert_eq!(chords(&mut b), [Op::Key(Key::Backspace)], "a touch deletes");
        let step = (back.w * 0.2).max(18.0);
        b.moved(0, x - step * 2.0 - 1.0, y, 10);
        assert_eq!(chords(&mut b), vec![Op::Chord(Chord::ctrl_shift(ChordKey::Left)); 2]);
        b.moved(0, x - step - 1.0, y, 20);
        assert_eq!(chords(&mut b), [Op::Chord(Chord::ctrl_shift(ChordKey::Right))]);
        b.up(0, 30);
        assert_eq!(chords(&mut b), [Op::Chord(Chord::plain(ChordKey::Backspace))]);
        assert!(b.chips().iter().all(|chip| chip.text != "m"), "no key typed");
        // Without shortcuts: a character a step.
        b.set_chords(false);
        b.down(0, x, y, 100);
        chords(&mut b);
        b.moved(0, x - step * 3.0 - 1.0, y, 110);
        b.up(0, 120);
        assert_eq!(chords(&mut b), vec![Op::Key(Key::Backspace); 3]);
    }

    #[test]
    fn a_shortcut_offers_its_expansion_first() {
        let file = std::env::temp_dir().join(format!("tastra-board-shortcuts-{}.txt", std::process::id()));
        std::fs::write(&file, "omw = on my way\n").unwrap();
        let mut b = Board::new(Paths { shortcuts: Some(file.clone()), ..Paths::default() });
        b.resize(1707, Metrics::LANDSCAPE);
        for letter in ["o", "m", "w"] {
            let at = b.placement().unwrap().keys.iter().find(|k| k.key.action == Action::Text(letter.into())).unwrap().rect;
            tap(&mut b, mid(at), 0);
        }
        assert_eq!(b.chips()[0].text, "on my way");
        let first = b.chips()[0].rect;
        tap(&mut b, mid(first), 10);
        let text: String = b
            .take_outputs()
            .into_iter()
            .filter_map(|op| match op {
                Op::Commit(text) => Some(text),
                _ => None,
            })
            .collect();
        assert!(text.contains("on my way"), "{text:?}");
        std::fs::remove_file(file).unwrap();
    }
}

#[cfg(test)]
mod morse_tests {
    use super::*;

    fn board(change: impl FnOnce(&mut Settings)) -> Board {
        let mut board = Board::default();
        let mut settings = Settings::default();
        settings.layout_variants.insert("en".into(), MORSE.into());
        change(&mut settings);
        board.apply_settings(settings);
        board.resize(1707, Metrics::LANDSCAPE);
        board.new_field();
        board.set_surrounding("", 0, 0, 0);
        board
    }

    fn press(board: &mut Board, action: Action, now: u64) {
        let rect = board.placement().unwrap().keys.iter().find(|placed| placed.key.action == action).unwrap().rect;
        board.down(0, rect.x + rect.w / 2.0, rect.y + rect.h / 2.0, now);
    }

    fn tap(board: &mut Board, action: Action, now: u64) {
        press(board, action, now);
        board.up(0, now);
    }

    /// Keys a code: '.' dot, '-' dash, 100 ms apart from `now`.
    fn key(board: &mut Board, code: &str, now: &mut u64) {
        for c in code.chars() {
            *now += 100;
            tap(board, if c == '.' { Action::MorseDot } else { Action::MorseDash }, *now);
        }
    }

    /// Lets the clock run to `now`, as the backend does at each deadline.
    fn run(board: &mut Board, now: u64) {
        while let Some(at) = board.deadline().filter(|at| *at <= now) {
            board.tick(at);
        }
        board.tick(now);
    }

    fn text(board: &mut Board) -> String {
        board.engine.known_text_before_cursor().to_string()
    }

    #[test]
    fn the_morse_layout_has_a_big_dot_and_dash() {
        let b = board(|_| {});
        let keys = &b.placement().unwrap().keys;
        assert_eq!(keys[0].key.action, Action::MorseDot);
        assert_eq!(keys[1].key.action, Action::MorseDash);
        assert_eq!(keys[2].key.action, Action::Backspace);
        assert_eq!(keys.len(), 3 + 6, "and the bottom row");
        assert_eq!(b.engine.language(), "en", "the words are still English");
    }

    #[test]
    fn a_pause_sends_the_sign_and_the_strip_shows_what_it_can_become() {
        let mut b = board(|_| {});
        let mut now = 1000;
        key(&mut b, ".-", &mut now);
        let chips = b.chips();
        let first = chips[0].morse.as_ref().unwrap();
        assert!(first.now);
        assert_eq!(first.keyed, "\u{2022}\u{2014}");
        assert_eq!(first.label, "A", "Shift is on at the start");
        assert_eq!(chips.len(), 1 + 8);
        assert_eq!(chips[1].text, "r");
        assert_eq!(chips[1].morse.as_ref().unwrap().rest, "\u{2022}");
        assert!(b.tools().is_empty(), "no toolbar beside the code");
        assert_eq!(b.deadline(), Some(now + 800));
        run(&mut b, now + 799);
        assert_eq!(text(&mut b), "");
        run(&mut b, now + 800);
        assert_eq!(text(&mut b), "A");
        assert!(b.chips().iter().all(|chip| chip.morse.is_none()));
        // A code that is no sign types nothing.
        now += 1000;
        key(&mut b, "........", &mut now);
        key(&mut b, "-", &mut now); // longer than any sign: ignored
        assert_eq!(b.chips()[0].morse.as_ref().unwrap().label, "?");
        run(&mut b, now + 800);
        assert_eq!(text(&mut b), "A");
    }

    #[test]
    fn space_backspace_and_the_strip_send_or_take_back() {
        let mut b = board(|s| s.morse_character_timeout = 0);
        let mut now = 1000;
        key(&mut b, "....", &mut now);
        assert_eq!(b.deadline(), None, "\"Never\": only Space sends");
        tap(&mut b, Action::Space, now + 100);
        assert_eq!(text(&mut b), "H", "Space sends the sign and types no space");
        key(&mut b, "..", &mut now);
        tap(&mut b, Action::Backspace, now + 100);
        assert_eq!(b.chips()[0].morse.as_ref().unwrap().label, "e", "Backspace takes back a dot");
        tap(&mut b, Action::Backspace, now + 200);
        assert!(b.chips().iter().all(|chip| chip.morse.is_none()));
        assert_eq!(text(&mut b), "H", "nothing of the text was deleted");
        // Tapping a sign the code can become types that sign.
        key(&mut b, ".", &mut now);
        let i = b.chips().iter().find(|chip| chip.text == "i").unwrap().rect;
        b.down(0, i.x + i.w / 2.0, i.y + i.h / 2.0, now + 300);
        b.up(0, now + 300);
        assert_eq!(text(&mut b), "Hi");
        // Another key types what was keyed first.
        key(&mut b, "-", &mut now);
        tap(&mut b, Action::Text(".".into()), now + 400);
        assert!(text(&mut b).starts_with("Hit"), "{}", text(&mut b));
    }

    #[test]
    fn the_word_timeout_ends_the_word_and_german_ch_is_two_letters() {
        let mut b = board(|s| {
            s.enabled_languages = vec!["de".into()];
            s.language = "de".into();
            s.layout_variants.insert("de".into(), MORSE.into());
            s.morse_word_timeout = 1000;
        });
        let mut now = 1000;
        key(&mut b, "----", &mut now);
        run(&mut b, now + 800);
        assert_eq!(b.engine.current_word(), "Ch");
        assert_eq!(b.deadline(), Some(now + 800 + 1000));
        run(&mut b, now + 1800);
        assert_eq!(b.engine.current_word(), "", "the pause ended the word");
        assert!(text(&mut b).starts_with("Ch"));
    }

    #[test]
    fn a_held_key_repeats_only_with_key_repeat() {
        let mut b = board(|_| {});
        press(&mut b, Action::MorseDash, 1000);
        run(&mut b, 2000);
        b.up(0, 2000);
        assert_eq!(b.chips()[0].morse.as_ref().unwrap().keyed, "\u{2014}", "without repeat: once, on release");
        let mut b = board(|s| s.morse_key_repeat = true);
        press(&mut b, Action::MorseDot, 1000);
        let long = 1000 + u64::from(b.settings().long_press_delay);
        run(&mut b, long + 2 * MORSE_REPEAT_MS);
        b.up(0, long + 2 * MORSE_REPEAT_MS);
        assert_eq!(b.chips()[0].morse.as_ref().unwrap().keyed, "\u{2022}".repeat(3));
    }

    #[test]
    fn the_settings_list_the_morse_options() {
        let mut b = board(|_| {});
        b.open_settings();
        let screen = b.settings_screen().unwrap();
        let row = |item| screen.rows.iter().find(|row| row.kind == settings_screen::RowKind::Setting(item)).map(|row| row.value.clone());
        assert_eq!(row(settings_screen::Item::LetterLayout), Some(settings_screen::Value::Button("Morse code".into())));
        assert_eq!(row(settings_screen::Item::MorseCharacterTimeout), Some(settings_screen::Value::Button("0.8 s".into())));
        assert_eq!(row(settings_screen::Item::MorseWordTimeout), Some(settings_screen::Value::Button("Off".into())));
        let mut settings = b.settings().clone();
        settings_screen::activate(&mut settings, &b.model, settings_screen::Item::MorseCharacterTimeout, settings_screen::Side::Plus);
        assert_eq!(settings.morse_character_timeout, 1200);
        settings_screen::activate(&mut settings, &b.model, settings_screen::Item::LetterLayout, settings_screen::Side::Plus);
        assert!(!settings.layout_variants.contains_key("en"), "Morse is the last layout: back to QWERTY");
    }
}

#[cfg(test)]
mod word_entry_tests {
    use super::*;

    fn board() -> Board {
        let mut board = Board::default();
        board.apply_settings(Settings { ui_language: "en".into(), ..Settings::default() });
        board.resize(1707, Metrics::LANDSCAPE);
        board.new_field();
        board.set_surrounding("", 0, 0, 0);
        board
    }

    fn tap(board: &mut Board, action: Action) {
        let rect = board.placement().unwrap().keys.iter().find(|placed| placed.key.action == action).unwrap().rect;
        board.down(0, rect.x + rect.w / 2.0, rect.y + rect.h / 2.0, 0);
        board.up(0, 0);
    }

    fn type_letters(board: &mut Board, letters: &str) {
        for letter in letters.chars() {
            if letter.is_uppercase() {
                tap(board, Action::Shift);
            }
            tap(board, Action::Text(letter.to_lowercase().to_string()));
        }
    }

    fn mid(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    #[test]
    fn a_word_and_its_shortcut_are_added_from_the_settings() {
        let mut b = board();
        b.open_settings();
        b.screen_outcome(Outcome::Activate(Item::AddWord, settings_screen::Side::Plus));
        assert!(b.settings_screen().is_none(), "the keys come back for typing");
        let entry = b.word_entry().unwrap();
        assert_eq!(entry.prompt, "New word");
        assert!(!entry.ready());
        assert!(!b.model.uppercase(), "no capital by itself");
        type_letters(&mut b, "Oldenbur");
        tap(&mut b, Action::Text("g".into()));
        tap(&mut b, Action::Space);
        assert_eq!(b.word_entry().unwrap().text, "Oldenburg");
        assert!(b.take_outputs().iter().all(|op| !matches!(op, Op::Commit(text) if !text.is_empty())), "nothing reaches the field");
        tap(&mut b, Action::Enter);
        let entry = b.word_entry().unwrap();
        assert_eq!(entry.prompt, "Shortcut (optional)");
        assert!(entry.ready());
        type_letters(&mut b, "OLx");
        tap(&mut b, Action::Backspace);
        assert_eq!(b.word_entry().unwrap().text, "ol", "a shortcut is lowercase");
        let ok = mid(b.word_entry().unwrap().confirm);
        b.down(0, ok.0, ok.1, 0);
        b.up(0, 0);
        assert!(b.word_entry().is_none());
        assert!(b.settings_screen().is_some(), "back in the settings");
        assert_eq!(b.engine.lexicon.user_words(), ["Oldenburg"]);
        assert_eq!(b.shortcuts.expansion("ol"), Some("Oldenburg"));
        let rows = &b.settings_screen().unwrap().rows;
        assert!(rows.iter().any(|row| row.label == "Personal dictionary (1) — tap a word to remove it"));
        // A tap on a chip removes it.
        b.screen_outcome(Outcome::Remove { shortcut: true, at: 0 });
        assert_eq!(b.shortcuts.expansion("ol"), None);
        b.screen_outcome(Outcome::Remove { shortcut: false, at: 0 });
        assert!(b.engine.lexicon.user_words().is_empty());
    }

    #[test]
    fn the_cross_adds_nothing() {
        let mut b = board();
        b.open_settings();
        b.screen_outcome(Outcome::Activate(Item::AddWord, settings_screen::Side::Plus));
        tap(&mut b, Action::Enter);
        assert!(!b.word_entry().unwrap().shortcut_step, "no word: Enter waits");
        type_letters(&mut b, "abc");
        let close = mid(b.word_entry().unwrap().close);
        b.down(0, close.0, close.1, 0);
        b.up(0, 0);
        assert!(b.word_entry().is_none());
        assert!(b.engine.lexicon.user_words().is_empty());
        assert!(b.settings_screen().is_some());
    }
}

#[cfg(test)]
mod feedback_tests {
    use super::*;

    fn tap(board: &mut Board, action: Action) {
        let rect = board.placement().unwrap().keys.iter().find(|placed| placed.key.action == action).unwrap().rect;
        board.down(0, rect.x + rect.w / 2.0, rect.y + rect.h / 2.0, 0);
        board.up(0, 0);
    }

    #[test]
    fn key_sounds_and_previews_follow_the_settings() {
        let mut b = Board::default();
        b.resize(1707, Metrics::LANDSCAPE);
        tap(&mut b, Action::Space);
        assert!(b.take_sounds().is_empty(), "off by default");
        b.can_play_sound = true;
        b.apply_settings(Settings { key_sound: true, ..Settings::default() });
        for action in [Action::Text("a".into()), Action::Space, Action::Backspace, Action::Enter] {
            tap(&mut b, action);
        }
        assert_eq!(b.take_sounds(), ["click", "space", "delete", "return"]);
        // The preview: letters, not Space; none with the setting off.
        let a = b.placement().unwrap().keys.iter().position(|k| k.key.action == Action::Text("a".into())).unwrap();
        let rect = b.placement().unwrap().keys[a].rect;
        b.down(0, rect.x + 5.0, rect.y + 5.0, 0);
        let (label, r) = b.preview().unwrap();
        assert_eq!(label.to_lowercase(), "a");
        assert!(r.y + r.h <= rect.y && (r.x + r.w / 2.0 - (rect.x + rect.w / 2.0)).abs() < 0.01);
        b.take_areas();
        b.up(0, 0);
        assert!(b.preview().is_none());
        assert!(b.take_areas().contains(&r), "where it was is drawn again");
        let space = b.placement().unwrap().keys.iter().find(|k| k.key.action == Action::Space).unwrap().rect;
        b.down(0, space.x + 5.0, space.y + 5.0, 0);
        assert!(b.preview().is_none());
        b.up(0, 0);
        b.apply_settings(Settings { key_popups: false, ..b.settings().clone() });
        b.down(0, rect.x + 5.0, rect.y + 5.0, 0);
        assert!(b.preview().is_none());
    }
}

#[cfg(test)]
mod photo_tests {
    use super::*;

    #[test]
    fn a_picture_from_the_folder_goes_behind_the_keys() {
        let dir = std::env::temp_dir().join(format!("tastra-board-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Urlaub 1.png"), b"x").unwrap();
        let mut b = Board { pictures_folder: Some(dir.clone()), ..Board::default() };
        b.apply_settings(Settings { theme_gradient: "ocean".into(), ui_language: "en".into(), ..Settings::default() });
        b.resize(1707, Metrics::LANDSCAPE);
        b.open_settings();
        let photos = b.settings_screen().unwrap().rows.iter().find_map(|row| match &row.kind {
            settings_screen::RowKind::Photos(photos) => Some(photos.clone()),
            _ => None,
        });
        let photos = photos.unwrap();
        assert_eq!(photos.len(), 2, "None and the picture");
        assert!(photos[0].chosen && photos[0].path.is_none());
        b.screen_outcome(Outcome::Photo(Some(0)));
        assert_eq!(b.settings().theme_image, crate::settings::file_url(&dir.join("Urlaub 1.png")));
        assert!(b.settings().theme_gradient.is_empty(), "one background at a time");
        assert!(b.take_settings_changed());
        let rows = &b.settings_screen().unwrap().rows;
        assert!(rows.iter().any(|row| row.kind == settings_screen::RowKind::Setting(Item::PhotoBrightness)));
        b.screen_outcome(Outcome::Activate(Item::PhotoBrightness, settings_screen::Side::Plus));
        assert_eq!(b.settings().theme_image_dim, 20);
        b.screen_outcome(Outcome::Photo(None));
        assert!(b.settings().theme_image.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod resize_tests {
    use super::*;

    fn mid(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    #[test]
    fn the_frame_drags_the_height_and_takes_the_touches() {
        let mut b = Board::default();
        b.resize(1707, Metrics::LANDSCAPE);
        b.new_field();
        let tool = b.tools().iter().find(|tool| tool.id == "resize").expect("⇕ is in the toolbar").rect;
        b.down(0, mid(tool).0, mid(tool).1, 0);
        b.up(0, 0);
        let frame = b.resize_frame().unwrap().clone();
        assert_eq!(b.take_dirty(), Dirty::All);
        // Keys under the frame do nothing.
        let q = b.placement().unwrap().keys[0].rect;
        b.down(0, mid(q).0, mid(q).1, 10);
        b.up(0, 10);
        assert!(b.take_outputs().is_empty());
        // Dragging the bar 40 px up makes the four rows 10 px taller each.
        let start = mid(frame.bar);
        b.down(0, start.0, start.1, 20);
        b.moved(0, start.0, start.1 - 40.0, 30);
        b.up(0, 30);
        assert!((b.settings().key_scale - (58.0 + 10.0) / 58.0).abs() < 0.011, "{}", b.settings().key_scale);
        assert!(b.take_settings_changed());
        assert_eq!(b.take_dirty(), Dirty::Resize);
        let (reset, done) = (mid(b.resize_frame().unwrap().reset), mid(b.resize_frame().unwrap().done));
        b.down(0, reset.0, reset.1, 40);
        b.up(0, 40);
        assert_eq!(b.settings().key_scale, 1.0);
        b.down(0, done.0, done.1, 50);
        b.up(0, 50);
        assert!(b.resize_frame().is_none());
    }
}
