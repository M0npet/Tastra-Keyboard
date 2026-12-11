// SPDX-License-Identifier: GPL-3.0-or-later

//! The settings screen: a list over the keys, scrolled with a finger, that
//! the gear at the left of the strip opens and the arrow in its place closes
//! (the Qt version's `SettingsPanel.qml`). Only settings this version acts
//! on are listed; the others are kept in the file untouched.

use crate::geometry::Rect;
use crate::i18n::{self, Texts, UI_LANGUAGES};
use crate::model::{Language, Model, MORSE};
use crate::settings::{Settings, LAYOUT_MODES, LONG_PRESS_STEPS, THEMES, THEME_COLORS, THEME_GRADIENTS};

/// What a row of the list changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Language(&'static str),
    LetterLayout,
    LongPressDelay,
    KeySize,
    LanguageKey,
    SymbolHints,
    PanelSlide,
    Theme,
    ThemeColor,
    ThemeGradient,
    KeyBorders,
    Suggestions,
    NextWord,
    Phrases,
    BlockOffensive,
    Autocorrect,
    AutoCapitalization,
    DoubleSpacePeriod,
    AutoSpace,
    Glide,
    Learning,
    ClearLearning,
    Composition,
    InterfaceLanguage,
    NumberRow,
    KeyboardLayout,
    EmojiKey,
    EmojiRow,
    EmojiSuggestions,
    GlideTrail,
    ClipboardHistory,
    MorseCharacterTimeout,
    MorseWordTimeout,
    MorseKeyRepeat,
    /// Gboard "add word": the word, then a shortcut, typed on the keys.
    AddWord,
    KeyPopups,
    KeySound,
    KeySoundVolume,
    PhotoBrightness,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    Section,
    Setting(Item),
    /// A line of text (the heading of a list).
    Label,
    /// Words or shortcuts side by side, each removed with a tap.
    Chips(Vec<ListChip>),
    /// "None" and the pictures for the background, side by side.
    Photos(Vec<PhotoChip>),
    /// The version and the licence.
    Footer,
}

/// What a row shows besides its label.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    None,
    /// A button with text ("On", "300 ms").
    Button(String),
    /// "−  100 %  +".
    Stepper(String),
    /// A colour swatch (`#rrggbb`), with a text when there is none.
    Swatch(Option<String>, String),
    /// Two colours of a gradient, with a text when there is none.
    Gradient(Option<(String, String)>, String),
    /// A button as wide as the row, with this text (the row has no label).
    Action(String),
}

/// A word of the personal dictionary or a shortcut, in a list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListChip {
    /// What it shows ("word  ×", "omw → on my way  ×").
    pub label: String,
    /// Place in the list, before scrolling (y from the list's top).
    pub rect: Rect,
    /// A shortcut, not a word.
    pub shortcut: bool,
    /// Its place in `Lists::words` or `Lists::shortcuts`.
    pub at: usize,
}

/// A choice of background picture (`path` `None`: no picture).
#[derive(Clone, Debug, PartialEq)]
pub struct PhotoChip {
    pub path: Option<std::path::PathBuf>,
    /// Place in the list, before scrolling (y from the list's top).
    pub rect: Rect,
    /// The picture behind the keys now.
    pub chosen: bool,
    /// "None" in the interface language (for `path` `None`).
    pub label: String,
}

/// What the screen shows besides the settings: the dictionary section's
/// lists, and whether sounds can be played.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    /// The backend can play the key sounds.
    pub can_play_sound: bool,
    /// Pictures for the background, and the folder they are from.
    pub pictures: Vec<std::path::PathBuf>,
    pub pictures_folder: String,
    /// The personal dictionary.
    pub words: Vec<String>,
    /// "shortcut = expansion".
    pub shortcuts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    pub label: String,
    pub value: Value,
    /// Place in the list, before scrolling (logical pixels from the list's top).
    pub y: f32,
    pub h: f32,
    /// The button or swatch, before scrolling (y from the list's top).
    pub button: Option<Rect>,
    /// Dimmed: does nothing now (the last language cannot be turned off).
    pub dimmed: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Drag {
    pointer: i32,
    start_y: f32,
    start_scroll: f32,
    x: f32,
    moved: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsScreen {
    /// "Settings" in the interface language.
    pub title: String,
    pub rows: Vec<Row>,
    /// How far the list is scrolled.
    pub scroll: f32,
    /// The list's area on the panel (below the strip).
    pub view: Rect,
    /// The back arrow in the strip.
    pub back: Rect,
    /// The content column: left edge and width.
    pub left: f32,
    pub width: f32,
    content_height: f32,
    drag: Option<Drag>,
    /// The finger is on the back arrow.
    back_held: Option<i32>,
}

/// What the screen asks the board to do after a touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    /// Scrolled or pressed: draw again.
    Redraw,
    Close,
    Activate(Item, Side),
    /// A word (`shortcut` false) or shortcut of the lists is to go: its
    /// place in `Lists`.
    Remove {
        shortcut: bool,
        at: usize,
    },
    /// A background picture was chosen: its place in `Lists::pictures`, or
    /// `None` for no picture.
    Photo(Option<usize>),
}

/// Which half of a stepper was touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Minus,
    Plus,
}

/// A finger that moves more than this is scrolling, not tapping.
const SLOP: f32 = 10.0;

fn on_off(t: &Texts, on: bool) -> Value {
    Value::Button(t.tr(if on { "On" } else { "Off" }).into())
}

impl SettingsScreen {
    /// `view`: the list's area; `left`, `width`: the column of the keys.
    pub fn new(view: Rect, back: Rect, left: f32, width: f32) -> SettingsScreen {
        SettingsScreen {
            title: "Settings".into(),
            rows: Vec::new(),
            scroll: 0.0,
            view,
            back,
            left,
            width,
            content_height: 0.0,
            drag: None,
            back_held: None,
        }
    }

    /// The rows for these settings, kept where they are scrolled to.
    pub fn rebuild(&mut self, settings: &Settings, model: &Model, lists: &Lists, portrait: bool) {
        let row_h = if portrait { 58.0 } else { 52.0 };
        let section_h = if portrait { 46.0 } else { 42.0 };
        let button_w = if portrait { 170.0 } else { 150.0 };
        let button_h = row_h - 12.0;
        let t = Texts::new(i18n::resolve(&settings.ui_language));
        let t = &t;
        let mut rows: Vec<Row> = Vec::new();
        let mut y = 4.0;
        let section = |rows: &mut Vec<Row>, y: &mut f32, title: &str| {
            rows.push(Row {
                kind: RowKind::Section,
                label: title.into(),
                value: Value::None,
                y: *y,
                h: section_h,
                button: None,
                dimmed: false,
            });
            *y += section_h;
        };
        let right = self.left + self.width - 8.0;
        let left = self.left;
        let setting = |rows: &mut Vec<Row>, y: &mut f32, item: Item, label: String, value: Value, dimmed: bool| {
            let button = match value {
                Value::Action(_) => Rect { x: left + 16.0, y: *y + (row_h - button_h) / 2.0, w: right - left - 16.0, h: button_h },
                _ => Rect { x: right - button_w, y: *y + (row_h - button_h) / 2.0, w: button_w, h: button_h },
            };
            rows.push(Row { kind: RowKind::Setting(item), label, value, y: *y, h: row_h, button: Some(button), dimmed });
            *y += row_h;
        };

        section(&mut rows, &mut y, t.tr("Languages"));
        let enabled = settings.languages();
        for language in crate::model::LANGUAGES.iter() {
            let on = enabled.contains(&language.code);
            let last = on && enabled.len() == 1;
            setting(&mut rows, &mut y, Item::Language(language.code), language.label.into(), on_off(t, on), last);
        }
        let current = model.language();
        let variants = Model::variants_of(current.code);
        let chosen = model.variant(current.code);
        let name = variants.iter().find(|(id, _)| *id == chosen).map_or("", |(_, name)| name);
        let name = if chosen == MORSE { t.tr("Morse code") } else { name };
        setting(
            &mut rows,
            &mut y,
            Item::LetterLayout,
            t.tr1("Letter layout (%1)", current.label),
            Value::Button(name.into()),
            variants.len() < 2,
        );
        if chosen == MORSE {
            // Gboard's Morse settings: how long a pause sends the keyed
            // sign, and ends the word.
            let seconds = |ms: u32, zero: &str| {
                if ms == 0 {
                    t.tr(zero).to_string()
                } else {
                    t.tr1("%1 s", &format!("{:.1}", f64::from(ms) / 1000.0))
                }
            };
            let character = seconds(settings.morse_character_timeout, "Never");
            let word = seconds(settings.morse_word_timeout, "Off");
            setting(
                &mut rows,
                &mut y,
                Item::MorseCharacterTimeout,
                t.tr("Morse: character timeout").into(),
                Value::Button(character),
                false,
            );
            setting(&mut rows, &mut y, Item::MorseWordTimeout, t.tr("Morse: word timeout").into(), Value::Button(word), false);
            setting(&mut rows, &mut y, Item::MorseKeyRepeat, t.tr("Morse: key repeat").into(), on_off(t, settings.morse_key_repeat), false);
        }

        let shown = i18n::language_name(t.code());
        let interface = if settings.ui_language == "system" { t.tr1("System (%1)", shown) } else { shown.to_string() };
        setting(&mut rows, &mut y, Item::InterfaceLanguage, t.tr("Interface language").into(), Value::Button(interface), false);

        section(&mut rows, &mut y, t.tr("Preferences"));
        setting(&mut rows, &mut y, Item::NumberRow, t.tr("Number row").into(), on_off(t, settings.number_row), false);
        setting(&mut rows, &mut y, Item::EmojiKey, t.tr("Show emoji switch key").into(), on_off(t, settings.show_emoji_key), false);
        // Gboard: greyed out while the emoji key is shown.
        setting(
            &mut rows,
            &mut y,
            Item::LanguageKey,
            t.tr("Show language switch key").into(),
            on_off(t, settings.show_language_key),
            settings.show_emoji_key,
        );
        setting(
            &mut rows,
            &mut y,
            Item::SymbolHints,
            t.tr("Long-press symbols (key hints)").into(),
            on_off(t, settings.symbol_hints),
            false,
        );
        setting(&mut rows, &mut y, Item::EmojiRow, t.tr("Emoji fast-access row").into(), on_off(t, settings.emoji_row), false);
        if lists.can_play_sound {
            setting(&mut rows, &mut y, Item::KeySound, t.tr("Sound on keypress").into(), on_off(t, settings.key_sound), false);
            if settings.key_sound {
                let volume = Value::Button(t.tr1("%1 %", &settings.key_sound_volume.to_string()));
                setting(&mut rows, &mut y, Item::KeySoundVolume, t.tr("Volume on keypress").into(), volume, false);
            }
        }
        setting(&mut rows, &mut y, Item::KeyPopups, t.tr("Key popups").into(), on_off(t, settings.key_popups), false);
        setting(
            &mut rows,
            &mut y,
            Item::LongPressDelay,
            t.tr("Long-press delay").into(),
            Value::Button(t.tr1("%1 ms", &settings.long_press_delay.to_string())),
            false,
        );
        setting(
            &mut rows,
            &mut y,
            Item::KeySize,
            t.tr("Key size").into(),
            Value::Stepper(format!("{} %", (settings.key_scale * 100.0).round())),
            false,
        );
        let arrangement = match settings.layout_mode.as_str() {
            "split" => t.tr("Split"),
            "left" => t.tr("Compact left"),
            "right" => t.tr("Compact right"),
            _ => t.tr("Full width"),
        };
        setting(&mut rows, &mut y, Item::KeyboardLayout, t.tr("Keyboard layout").into(), Value::Button(arrangement.into()), false);

        section(&mut rows, &mut y, t.tr("Theme"));
        let theme = match settings.theme.as_str() {
            "light" => t.tr("Light"),
            "dark" => t.tr("Dark"),
            "amoled" => "AMOLED",
            _ => t.tr("System"),
        };
        setting(&mut rows, &mut y, Item::Theme, t.tr("Theme").into(), Value::Button(theme.into()), false);
        let color = (!settings.theme_color.is_empty()).then(|| settings.theme_color.clone());
        setting(&mut rows, &mut y, Item::ThemeColor, t.tr("Colour").into(), Value::Swatch(color, t.tr("None").into()), false);
        let gradient = THEME_GRADIENTS
            .iter()
            .find(|(name, _, _)| *name == settings.theme_gradient)
            .map(|(_, top, bottom)| (top.to_string(), bottom.to_string()));
        setting(&mut rows, &mut y, Item::ThemeGradient, t.tr("Gradients").into(), Value::Gradient(gradient, t.tr("None").into()), false);
        // Gboard "My themes": a picture of one's own, from the pictures folder.
        let label_h = section_h;
        rows.push(Row {
            kind: RowKind::Label,
            label: t.tr("Background photo").into(),
            value: Value::None,
            y,
            h: label_h,
            button: None,
            dimmed: false,
        });
        y += label_h;
        let chosen = crate::settings::url_path(&settings.theme_image);
        let (photo_w, photo_h, gap) = if portrait { (110.0, 62.0, 10.0) } else { (96.0, 54.0, 10.0) };
        let (start, end) = (left + 16.0, right);
        let (mut x, mut line) = (start, 0.0);
        let mut photos = Vec::new();
        let entries = std::iter::once(None).chain(lists.pictures.iter().cloned().map(Some));
        for path in entries {
            if x + photo_w > end && x > start {
                x = start;
                line += photo_h + gap;
            }
            let is_chosen = match &path {
                Some(path) => chosen.as_ref() == Some(path),
                None => settings.theme_image.is_empty(),
            };
            photos.push(PhotoChip {
                path,
                rect: Rect { x, y: y + gap / 2.0 + line, w: photo_w, h: photo_h },
                chosen: is_chosen,
                label: t.tr("None").into(),
            });
            x += photo_w + gap;
        }
        let h = line + photo_h + gap;
        rows.push(Row { kind: RowKind::Photos(photos), label: String::new(), value: Value::None, y, h, button: None, dimmed: false });
        y += h;
        if lists.pictures.is_empty() {
            rows.push(Row {
                kind: RowKind::Label,
                label: t.tr1("No pictures in %1", &lists.pictures_folder),
                value: Value::None,
                y,
                h: label_h,
                button: None,
                dimmed: false,
            });
            y += label_h;
        }
        if !settings.theme_image.is_empty() {
            let brightness = Value::Button(t.tr1("%1 %", &(100 - settings.theme_image_dim.min(100)).to_string()));
            setting(&mut rows, &mut y, Item::PhotoBrightness, t.tr("Photo brightness").into(), brightness, false);
        }
        setting(&mut rows, &mut y, Item::KeyBorders, t.tr("Key borders").into(), on_off(t, settings.key_borders), false);

        section(&mut rows, &mut y, t.tr("Text correction"));
        setting(&mut rows, &mut y, Item::Suggestions, t.tr("Suggestions").into(), on_off(t, settings.suggestions), false);
        setting(&mut rows, &mut y, Item::NextWord, t.tr("Next-word suggestions").into(), on_off(t, settings.next_word_suggestions), false);
        setting(&mut rows, &mut y, Item::Phrases, t.tr("Phrase suggestions").into(), on_off(t, settings.phrase_suggestions), false);
        setting(&mut rows, &mut y, Item::EmojiSuggestions, t.tr("Emoji suggestions").into(), on_off(t, settings.emoji_suggestions), false);
        setting(&mut rows, &mut y, Item::BlockOffensive, t.tr("Block offensive words").into(), on_off(t, settings.block_offensive), false);
        setting(&mut rows, &mut y, Item::Autocorrect, t.tr("Autocorrect").into(), on_off(t, settings.autocorrect), false);
        setting(
            &mut rows,
            &mut y,
            Item::AutoCapitalization,
            t.tr("Auto-capitalization").into(),
            on_off(t, settings.auto_capitalization),
            false,
        );
        setting(
            &mut rows,
            &mut y,
            Item::DoubleSpacePeriod,
            t.tr("Double-space period").into(),
            on_off(t, settings.double_space_period),
            false,
        );
        setting(
            &mut rows,
            &mut y,
            Item::AutoSpace,
            t.tr("Auto-space after punctuation").into(),
            on_off(t, settings.auto_space_after_punctuation),
            false,
        );

        section(&mut rows, &mut y, t.tr("Glide typing"));
        setting(&mut rows, &mut y, Item::Glide, t.tr("Glide typing engine").into(), on_off(t, settings.glide), false);
        setting(&mut rows, &mut y, Item::GlideTrail, t.tr("Gesture trail").into(), on_off(t, settings.glide_trail), false);
        setting(&mut rows, &mut y, Item::PanelSlide, t.tr("Slide in and out").into(), on_off(t, settings.panel_slide), false);

        section(&mut rows, &mut y, t.tr("Clipboard"));
        setting(&mut rows, &mut y, Item::ClipboardHistory, t.tr("Clipboard history").into(), on_off(t, settings.clipboard_history), false);

        section(&mut rows, &mut y, t.tr("Dictionary"));
        setting(&mut rows, &mut y, Item::Learning, t.tr("Local learning").into(), on_off(t, settings.learning), false);
        setting(&mut rows, &mut y, Item::ClearLearning, String::new(), Value::Action(t.tr("Clear learned words").into()), false);
        // The personal dictionary and the shortcuts (the Qt version's).
        let chip_h = if portrait { 40.0 } else { 34.0 };
        let char_w = row_h * 0.17; // about a letter of the chips' text
        let flow = |rows: &mut Vec<Row>, y: &mut f32, labels: Vec<String>, shortcut: bool| {
            if labels.is_empty() {
                return;
            }
            let (start, end, gap) = (left + 16.0, right, 8.0);
            let (mut x, mut line) = (start, 0.0);
            let mut chips = Vec::new();
            for (at, label) in labels.into_iter().enumerate() {
                let w = (24.0 + char_w * label.chars().count() as f32).min(end - start);
                if x + w > end && x > start {
                    x = start;
                    line += chip_h + gap;
                }
                chips.push(ListChip { label, rect: Rect { x, y: *y + gap / 2.0 + line, w, h: chip_h }, shortcut, at });
                x += w + gap;
            }
            let h = line + chip_h + gap;
            rows.push(Row { kind: RowKind::Chips(chips), label: String::new(), value: Value::None, y: *y, h, button: None, dimmed: false });
            *y += h;
        };
        let label = |rows: &mut Vec<Row>, y: &mut f32, text: String| {
            rows.push(Row { kind: RowKind::Label, label: text, value: Value::None, y: *y, h: section_h, button: None, dimmed: false });
            *y += section_h;
        };
        label(&mut rows, &mut y, t.tr1("Personal dictionary (%1) — tap a word to remove it", &lists.words.len().to_string()));
        flow(&mut rows, &mut y, lists.words.iter().map(|word| format!("{word}  \u{D7}")).collect(), false);
        setting(&mut rows, &mut y, Item::AddWord, String::new(), Value::Action(t.tr("＋ Add word").into()), false);
        if !lists.shortcuts.is_empty() {
            label(&mut rows, &mut y, t.tr1("Shortcuts (%1) — tap one to remove it", &lists.shortcuts.len().to_string()));
            let shown = lists.shortcuts.iter().map(|line| format!("{}  \u{D7}", line.replacen(" = ", " \u{2192} ", 1))).collect();
            flow(&mut rows, &mut y, shown, true);
        }

        section(&mut rows, &mut y, t.tr("Advanced"));
        setting(&mut rows, &mut y, Item::Composition, t.tr("Underline word while typing").into(), on_off(t, settings.composition), false);

        rows.push(Row {
            kind: RowKind::Footer,
            label: t.tr1("Tastra %1 · GPL-3.0-or-later · works offline", env!("CARGO_PKG_VERSION")),
            value: Value::None,
            y,
            h: section_h * 1.4,
            button: None,
            dimmed: false,
        });
        y += section_h * 1.4;
        self.rows = rows;
        self.title = t.tr("Settings").into();
        self.content_height = y;
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn max_scroll(&self) -> f32 {
        (self.content_height - self.view.h).max(0.0)
    }

    /// The row at a point of the panel.
    fn row_at(&self, x: f32, y: f32) -> Option<&Row> {
        if y < self.view.y || x < self.left || x > self.left + self.width {
            return None;
        }
        let list_y = y - self.view.y + self.scroll;
        self.rows.iter().find(|row| list_y >= row.y && list_y < row.y + row.h)
    }

    pub fn down(&mut self, pointer: i32, x: f32, y: f32) -> Outcome {
        if self.back.distance(x, y) == 0.0 {
            self.back_held = Some(pointer);
            return Outcome::Nothing;
        }
        if y >= self.view.y {
            self.drag = Some(Drag { pointer, start_y: y, start_scroll: self.scroll, x, moved: false });
        }
        Outcome::Nothing
    }

    pub fn moved(&mut self, pointer: i32, x: f32, y: f32) -> Outcome {
        if self.back_held == Some(pointer) && self.back.distance(x, y) > SLOP {
            self.back_held = None;
        }
        let max = self.max_scroll();
        let Some(drag) = self.drag.as_mut().filter(|drag| drag.pointer == pointer) else { return Outcome::Nothing };
        let dy = y - drag.start_y;
        if !drag.moved && dy.abs() < SLOP && (x - drag.x).abs() < SLOP {
            return Outcome::Nothing;
        }
        drag.moved = true;
        let scroll = (drag.start_scroll - dy).clamp(0.0, max);
        if scroll != self.scroll {
            self.scroll = scroll;
            return Outcome::Redraw;
        }
        Outcome::Nothing
    }

    pub fn up(&mut self, pointer: i32) -> Outcome {
        if self.back_held.take_if(|held| *held == pointer).is_some() {
            return Outcome::Close;
        }
        let Some(drag) = self.drag.take_if(|drag| drag.pointer == pointer) else { return Outcome::Nothing };
        if drag.moved {
            return Outcome::Nothing;
        }
        let Some(row) = self.row_at(drag.x, drag.start_y) else { return Outcome::Nothing };
        if let RowKind::Photos(photos) = &row.kind {
            let list_y = drag.start_y - self.view.y + self.scroll;
            let Some(at) = photos.iter().position(|photo| photo.rect.distance(drag.x, list_y) == 0.0) else { return Outcome::Nothing };
            return Outcome::Photo(at.checked_sub(1)); // the first is "None"
        }
        if let RowKind::Chips(chips) = &row.kind {
            let list_y = drag.start_y - self.view.y + self.scroll;
            return chips
                .iter()
                .find(|chip| chip.rect.distance(drag.x, list_y) == 0.0)
                .map_or(Outcome::Nothing, |chip| Outcome::Remove { shortcut: chip.shortcut, at: chip.at });
        }
        let RowKind::Setting(item) = row.kind else { return Outcome::Nothing };
        if row.dimmed {
            return Outcome::Nothing;
        }
        let side = match (&row.value, row.button) {
            (Value::Stepper(_), Some(button)) if drag.x < button.x + button.w / 2.0 => Side::Minus,
            _ => Side::Plus,
        };
        Outcome::Activate(item, side)
    }

    pub fn cancel(&mut self) {
        self.drag = None;
        self.back_held = None;
    }
}

/// The next of a list, after `current` (the first if it is not in it).
fn next<'a>(list: &[&'a str], current: &str) -> &'a str {
    let at = list.iter().position(|item| *item == current);
    list[at.map_or(0, |at| (at + 1) % list.len())]
}

/// Changes the settings as a row asks. Returns whether learned words are to
/// be cleared (that is the lexicon's work, not a setting).
pub fn activate(settings: &mut Settings, model: &Model, item: Item, side: Side) -> bool {
    let flip = |b: &mut bool| *b = !*b;
    match item {
        Item::Language(code) => {
            let mut enabled: Vec<String> = settings.languages().iter().map(|code| code.to_string()).collect();
            if let Some(at) = enabled.iter().position(|have| have == code) {
                if enabled.len() > 1 {
                    enabled.remove(at);
                }
            } else if Language::by_code(code).is_some() {
                enabled.push(code.to_string());
            }
            settings.enabled_languages = enabled;
        }
        Item::LetterLayout => {
            let code = model.language().code;
            let ids: Vec<&str> = Model::variants_of(code).iter().map(|(id, _)| *id).collect();
            let chosen = next(&ids, model.variant(code));
            if chosen == ids[0] {
                settings.layout_variants.remove(code);
            } else {
                settings.layout_variants.insert(code.to_string(), chosen.to_string());
            }
        }
        Item::LongPressDelay => {
            let at = LONG_PRESS_STEPS.iter().position(|step| *step == settings.long_press_delay);
            settings.long_press_delay = LONG_PRESS_STEPS[at.map_or(1, |at| (at + 1) % LONG_PRESS_STEPS.len())];
        }
        Item::KeySize => {
            let step = if side == Side::Minus { -0.05 } else { 0.05 };
            settings.key_scale = ((settings.key_scale + step) * 20.0).round() / 20.0;
            settings.key_scale = settings.key_scale.clamp(0.75, 1.40);
        }
        Item::LanguageKey => flip(&mut settings.show_language_key),
        Item::SymbolHints => flip(&mut settings.symbol_hints),
        Item::KeyPopups => flip(&mut settings.key_popups),
        Item::PhotoBrightness => settings.theme_image_dim = (settings.theme_image_dim + 20) % 80, // 0, 20, 40, 60 % darker
        Item::KeySound => flip(&mut settings.key_sound),
        Item::KeySoundVolume => {
            const STEPS: [u32; 4] = [15, 35, 60, 100];
            let at = STEPS.iter().position(|step| *step == settings.key_sound_volume);
            settings.key_sound_volume = STEPS[at.map_or(1, |at| (at + 1) % STEPS.len())];
        }
        Item::PanelSlide => flip(&mut settings.panel_slide),
        Item::Theme => settings.theme = next(&THEMES, &settings.theme).to_string(),
        Item::ThemeColor => {
            let mut colors = vec![""];
            colors.extend(THEME_COLORS);
            settings.theme_color = next(&colors, &settings.theme_color).to_string();
        }
        Item::ThemeGradient => {
            let mut names = vec![""];
            names.extend(THEME_GRADIENTS.iter().map(|(name, _, _)| *name));
            settings.theme_gradient = next(&names, &settings.theme_gradient).to_string();
            if !settings.theme_gradient.is_empty() {
                settings.theme_image.clear(); // one background at a time
            }
        }
        Item::KeyBorders => flip(&mut settings.key_borders),
        Item::Suggestions => flip(&mut settings.suggestions),
        Item::NextWord => flip(&mut settings.next_word_suggestions),
        Item::Phrases => flip(&mut settings.phrase_suggestions),
        Item::BlockOffensive => flip(&mut settings.block_offensive),
        Item::Autocorrect => flip(&mut settings.autocorrect),
        Item::AutoCapitalization => flip(&mut settings.auto_capitalization),
        Item::DoubleSpacePeriod => flip(&mut settings.double_space_period),
        Item::AutoSpace => flip(&mut settings.auto_space_after_punctuation),
        Item::Glide => flip(&mut settings.glide),
        Item::MorseCharacterTimeout => {
            const STEPS: [u32; 5] = [500, 800, 1200, 2000, 0];
            let at = STEPS.iter().position(|step| *step == settings.morse_character_timeout);
            settings.morse_character_timeout = STEPS[at.map_or(1, |at| (at + 1) % STEPS.len())];
        }
        Item::MorseWordTimeout => {
            const STEPS: [u32; 4] = [0, 1000, 2000, 3000];
            let at = STEPS.iter().position(|step| *step == settings.morse_word_timeout);
            settings.morse_word_timeout = STEPS[at.map_or(0, |at| (at + 1) % STEPS.len())];
        }
        Item::MorseKeyRepeat => flip(&mut settings.morse_key_repeat),
        Item::Learning => flip(&mut settings.learning),
        Item::ClearLearning => return true,
        Item::AddWord => {} // the board opens the word entry
        Item::Composition => flip(&mut settings.composition),
        Item::NumberRow => flip(&mut settings.number_row),
        Item::KeyboardLayout => settings.layout_mode = next(&LAYOUT_MODES, &settings.layout_mode).to_string(),
        Item::EmojiKey => flip(&mut settings.show_emoji_key),
        Item::EmojiRow => flip(&mut settings.emoji_row),
        Item::EmojiSuggestions => flip(&mut settings.emoji_suggestions),
        Item::GlideTrail => flip(&mut settings.glide_trail),
        Item::ClipboardHistory => flip(&mut settings.clipboard_history),
        Item::InterfaceLanguage => settings.ui_language = next(&UI_LANGUAGES, &settings.ui_language).to_string(),
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(settings: &Settings) -> SettingsScreen {
        let mut screen =
            SettingsScreen::new(Rect { x: 0.0, y: 50.0, w: 1000.0, h: 300.0 }, Rect { x: 0.0, y: 0.0, w: 50.0, h: 50.0 }, 0.0, 1000.0);
        screen.rebuild(settings, &Model::default(), &Lists::default(), false);
        screen
    }

    fn row(screen: &SettingsScreen, item: Item) -> &Row {
        screen.rows.iter().find(|row| row.kind == RowKind::Setting(item)).unwrap()
    }

    /// A tap at the middle of a row's button, scrolled into view first.
    fn tap(screen: &mut SettingsScreen, item: Item, settings: &mut Settings) -> bool {
        let (y, button) = {
            let row = row(screen, item);
            (row.y, row.button.unwrap())
        };
        screen.scroll = (y - 20.0).clamp(0.0, screen.max_scroll());
        let at = (button.x + button.w * 0.75, screen.view.y + button.y + button.h / 2.0 - screen.scroll);
        screen.down(0, at.0, at.1);
        match screen.up(0) {
            Outcome::Activate(item, side) => {
                let clear = activate(settings, &Model::default(), item, side);
                screen.rebuild(settings, &Model::default(), &Lists::default(), false);
                clear
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn toggles_cycles_and_steps() {
        let mut settings = Settings { ui_language: "en".into(), ..Settings::default() };
        let mut s = screen(&settings);
        tap(&mut s, Item::Autocorrect, &mut settings);
        assert!(!settings.autocorrect);
        assert_eq!(row(&s, Item::Autocorrect).value, Value::Button("Off".into()));
        tap(&mut s, Item::LongPressDelay, &mut settings);
        assert_eq!(settings.long_press_delay, 400);
        tap(&mut s, Item::KeySize, &mut settings);
        assert_eq!(settings.key_scale, 1.05);
        tap(&mut s, Item::Theme, &mut settings);
        assert_eq!(settings.theme, "light");
        tap(&mut s, Item::ThemeColor, &mut settings);
        assert_eq!(settings.theme_color, THEME_COLORS[0]);
        assert!(tap(&mut s, Item::ClearLearning, &mut settings));
    }

    #[test]
    fn languages_on_and_off_but_never_none() {
        let mut settings = Settings { enabled_languages: vec!["en".into()], ..Settings::default() };
        let mut s = screen(&settings);
        assert!(row(&s, Item::Language("en")).dimmed);
        tap(&mut s, Item::Language("pl"), &mut settings);
        assert_eq!(settings.enabled_languages, ["en", "pl"]);
        tap(&mut s, Item::Language("en"), &mut settings);
        assert_eq!(settings.enabled_languages, ["pl"]);
    }

    #[test]
    fn a_drag_scrolls_and_does_not_tap() {
        let settings = Settings::default();
        let mut s = screen(&settings);
        s.down(0, 500.0, 300.0);
        assert_eq!(s.moved(0, 500.0, 200.0), Outcome::Redraw);
        assert_eq!(s.scroll, 100.0);
        assert_eq!(s.up(0), Outcome::Nothing);
        s.down(0, 500.0, 60.0);
        s.moved(0, 500.0, 5000.0);
        assert_eq!(s.scroll, 0.0, "not above the top");
        s.up(0);
        s.down(1, 10.0, 10.0);
        assert_eq!(s.up(1), Outcome::Close);
    }

    #[test]
    fn words_and_shortcuts_are_listed_and_removed_with_a_tap() {
        let settings = Settings { ui_language: "en".into(), ..Settings::default() };
        let mut s = screen(&settings);
        let lists = Lists {
            can_play_sound: false,
            pictures: Vec::new(),
            pictures_folder: String::new(),
            words: (0..30).map(|n| format!("word{n}")).collect(),
            shortcuts: vec!["omw = on my way".into()],
        };
        s.rebuild(&settings, &Model::default(), &lists, false);
        let chips: Vec<&ListChip> =
            s.rows.iter().flat_map(|row| if let RowKind::Chips(c) = &row.kind { c.iter().collect() } else { Vec::new() }).collect();
        assert_eq!(chips.len(), 31);
        assert_eq!(chips[0].label, "word0  \u{D7}");
        assert_eq!(chips[30].label, "omw \u{2192} on my way  \u{D7}");
        assert!(chips.iter().all(|chip| chip.rect.x + chip.rect.w <= 1000.0), "they wrap inside the column");
        assert!(chips[29].rect.y > chips[0].rect.y, "more than one line");
        assert!(s.rows.iter().any(|row| row.kind == RowKind::Label && row.label == "Personal dictionary (30) — tap a word to remove it"));
        let target = chips[30].rect;
        s.scroll = (target.y - 20.0).clamp(0.0, s.max_scroll());
        s.down(0, target.x + 5.0, s.view.y + target.y + 5.0 - s.scroll);
        assert_eq!(s.up(0), Outcome::Remove { shortcut: true, at: 0 });
        assert!(row(&s, Item::AddWord).button.is_some());
    }
}
