// SPDX-License-Identifier: GPL-3.0-or-later

//! The user's choices, kept in `~/.config/tastra/settings.conf`: one
//! `key = value` per line, lists separated by spaces. The keys are the Qt
//! version's (`QSettings`), so its file carries over as it is (see
//! [`Settings::from_qt`]). Keys this version does not know are kept.
//!
//! ```text
//! enabledLanguages = en ru uk
//! language = ru
//! layoutVariant/de = qwerty
//! theme = dark
//! longPressDelay = 300
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::qtsettings;

/// The theme's base: the colours of Gboard's light and dark themes.
pub const THEMES: [&str; 4] = ["system", "light", "dark", "amoled"];
/// Gboard's theme colours: blue, teal, green, yellow, orange, red, pink,
/// purple, brown, blue grey.
pub const THEME_COLORS: [&str; 10] =
    ["#1a73e8", "#00897b", "#43a047", "#f9a825", "#ef6c00", "#e53935", "#d81b60", "#8e24aa", "#6d4c41", "#607d8b"];
/// Gboard's gradients: name, top colour, bottom colour.
pub const THEME_GRADIENTS: [(&str, &str, &str); 6] = [
    ("sunset", "#ff7e5f", "#feb47b"),
    ("ocean", "#2193b0", "#6dd5ed"),
    ("dusk", "#2c3e50", "#4ca1af"),
    ("berry", "#8e2de2", "#4a00e0"),
    ("forest", "#134e5e", "#71b280"),
    ("night", "#0f2027", "#2c5364"),
];
/// The steps of the long-press delay (ms), as in the Qt version.
pub const LONG_PRESS_STEPS: [u32; 5] = [200, 300, 400, 500, 700];
pub const LAYOUT_MODES: [&str; 4] = ["full", "split", "left", "right"];
/// Until languages are chosen: the four of the first versions.
pub const DEFAULT_LANGUAGES: [&str; 4] = ["en", "de", "uk", "ru"];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The languages the globe goes through, in order; empty: the default four.
    pub enabled_languages: Vec<String>,
    pub language: String,
    /// Letter layouts other than a language's first: code -> layout.
    pub layout_variants: BTreeMap<String, String>,
    pub ui_language: String,

    pub theme: String,
    /// One of [`THEME_COLORS`], or empty.
    pub theme_color: String,
    /// One of [`THEME_GRADIENTS`] by name, or empty.
    pub theme_gradient: String,
    /// A picture behind the keys (`file://` URL), or empty.
    pub theme_image: String,
    /// How much darker the picture is drawn, 0–60 %.
    pub theme_image_dim: u32,
    pub key_borders: bool,
    pub key_popups: bool,
    /// Key height, 0.75–1.40.
    pub key_scale: f32,
    pub layout_mode: String,
    pub long_press_delay: u32,
    pub number_row: bool,
    pub emoji_row: bool,
    pub symbol_hints: bool,
    pub show_emoji_key: bool,
    pub show_language_key: bool,
    pub key_sound: bool,
    pub key_sound_volume: u32,
    pub panel_slide: bool,

    pub suggestions: bool,
    pub next_word_suggestions: bool,
    pub phrase_suggestions: bool,
    pub emoji_suggestions: bool,
    pub block_offensive: bool,
    pub autocorrect: bool,
    pub auto_capitalization: bool,
    pub double_space_period: bool,
    pub auto_space_after_punctuation: bool,
    /// The word being typed is underlined in the application (preedit).
    pub composition: bool,
    pub learning: bool,
    pub glide: bool,
    pub glide_trail: bool,
    pub clipboard_history: bool,
    /// Pinned clipboard items (images: their keys).
    pub clipboard_pinned: Vec<String>,

    pub morse_character_timeout: u32,
    pub morse_word_timeout: u32,
    pub morse_key_repeat: bool,
    /// The toolbar's buttons in order; `None`: the default ones.
    pub toolbar_items: Option<Vec<String>>,
    pub emoji_recent: Vec<String>,

    /// Keys of other versions, kept as they were.
    pub other: BTreeMap<String, String>,
}

impl Default for Settings {
    /// The Qt version's defaults.
    fn default() -> Self {
        Settings {
            enabled_languages: Vec::new(),
            language: "en".into(),
            layout_variants: BTreeMap::new(),
            ui_language: "system".into(),
            theme: "system".into(),
            theme_color: String::new(),
            theme_gradient: String::new(),
            theme_image: String::new(),
            theme_image_dim: 0,
            key_borders: true,
            key_popups: true,
            key_scale: 1.0,
            layout_mode: "full".into(),
            long_press_delay: 300,
            number_row: false,
            emoji_row: false,
            symbol_hints: true,
            show_emoji_key: false,
            show_language_key: true,
            key_sound: false,
            key_sound_volume: 35,
            panel_slide: true,
            suggestions: true,
            next_word_suggestions: true,
            phrase_suggestions: true,
            emoji_suggestions: true,
            block_offensive: true,
            autocorrect: true,
            auto_capitalization: true,
            double_space_period: true,
            auto_space_after_punctuation: false,
            composition: true,
            learning: true,
            glide: true,
            glide_trail: true,
            clipboard_history: true,
            clipboard_pinned: Vec::new(),
            morse_character_timeout: 800,
            morse_word_timeout: 0,
            morse_key_repeat: false,
            toolbar_items: None,
            emoji_recent: Vec::new(),
            other: BTreeMap::new(),
        }
    }
}

/// One setting, for reading and writing it by its key.
enum Field<'a> {
    Bool(&'a mut bool),
    Number(&'a mut u32, u32, u32),
    Scale(&'a mut f32),
    Text(&'a mut String),
    /// Text from a fixed set (an unknown value is ignored).
    Choice(&'a mut String, &'static [&'static str]),
    List(&'a mut Vec<String>),
    OptionalList(&'a mut Option<Vec<String>>),
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl Settings {
    /// Every setting with its key (the Qt version's key).
    fn fields(&mut self) -> Vec<(&'static str, Field<'_>)> {
        use Field::*;
        vec![
            ("enabledLanguages", List(&mut self.enabled_languages)),
            ("language", Text(&mut self.language)),
            ("uiLanguage", Choice(&mut self.ui_language, &["system", "en", "de", "ru", "uk"])),
            ("theme", Choice(&mut self.theme, &THEMES)),
            ("themeColor", Choice(&mut self.theme_color, &THEME_COLORS)),
            ("themeGradient", Text(&mut self.theme_gradient)),
            ("themeImage", Text(&mut self.theme_image)),
            ("themeImageDim", Number(&mut self.theme_image_dim, 0, 60)),
            ("keyBorders", Bool(&mut self.key_borders)),
            ("keyPopups", Bool(&mut self.key_popups)),
            ("keyScale", Scale(&mut self.key_scale)),
            ("layoutMode", Choice(&mut self.layout_mode, &LAYOUT_MODES)),
            ("longPressDelay", Number(&mut self.long_press_delay, 150, 1000)),
            ("numberRow", Bool(&mut self.number_row)),
            ("emojiRow", Bool(&mut self.emoji_row)),
            ("symbolHints", Bool(&mut self.symbol_hints)),
            ("showEmojiKey", Bool(&mut self.show_emoji_key)),
            ("showLanguageKey", Bool(&mut self.show_language_key)),
            ("keySound", Bool(&mut self.key_sound)),
            ("keySoundVolume", Number(&mut self.key_sound_volume, 10, 100)),
            ("panelSlide", Bool(&mut self.panel_slide)),
            ("suggestionsEnabled", Bool(&mut self.suggestions)),
            ("nextWordSuggestions", Bool(&mut self.next_word_suggestions)),
            ("phraseSuggestions", Bool(&mut self.phrase_suggestions)),
            ("emojiSuggestions", Bool(&mut self.emoji_suggestions)),
            ("blockOffensive", Bool(&mut self.block_offensive)),
            ("autocorrectEnabled", Bool(&mut self.autocorrect)),
            ("autoCapitalizationEnabled", Bool(&mut self.auto_capitalization)),
            ("doubleSpacePeriodEnabled", Bool(&mut self.double_space_period)),
            ("autoSpaceAfterPunctuation", Bool(&mut self.auto_space_after_punctuation)),
            ("compositionEnabled", Bool(&mut self.composition)),
            ("learningEnabled", Bool(&mut self.learning)),
            ("glideEnabled", Bool(&mut self.glide)),
            ("glideTrail", Bool(&mut self.glide_trail)),
            ("clipboardHistoryEnabled", Bool(&mut self.clipboard_history)),
            ("clipboardPinned", List(&mut self.clipboard_pinned)),
            ("morseCharacterTimeout", Number(&mut self.morse_character_timeout, 0, 5000)),
            ("morseWordTimeout", Number(&mut self.morse_word_timeout, 0, 5000)),
            ("morseKeyRepeat", Bool(&mut self.morse_key_repeat)),
            ("toolbarItems", OptionalList(&mut self.toolbar_items)),
            ("emoji/recent", List(&mut self.emoji_recent)),
        ]
    }

    /// Sets a setting from its text; values out of range are brought into
    /// it, values that make no sense are ignored.
    pub fn set(&mut self, key: &str, value: &str) {
        let value = value.trim();
        if let Some(code) = key.strip_prefix("layoutVariant/") {
            if value.is_empty() {
                self.layout_variants.remove(code);
            } else {
                self.layout_variants.insert(code.to_string(), value.to_string());
            }
            return;
        }
        let list = |value: &str| value.split([' ', ',']).filter(|item| !item.is_empty()).map(String::from).collect::<Vec<_>>();
        let mut known = false;
        for (name, field) in self.fields() {
            if name != key {
                continue;
            }
            known = true;
            match field {
                Field::Bool(b) => {
                    if let Some(parsed) = parse_bool(value) {
                        *b = parsed;
                    }
                }
                Field::Number(n, min, max) => {
                    if let Ok(parsed) = value.parse::<f64>() {
                        *n = (parsed.round().max(0.0) as u32).clamp(min, max);
                    }
                }
                Field::Scale(s) => {
                    if let Ok(parsed) = value.parse::<f32>() {
                        if parsed.is_finite() {
                            *s = parsed.clamp(0.75, 1.40);
                        }
                    }
                }
                Field::Text(t) => *t = value.to_string(),
                Field::Choice(t, allowed) => {
                    if value.is_empty() || allowed.contains(&value) {
                        // Only the colours may be "none".
                        if !value.is_empty() || key == "themeColor" {
                            *t = value.to_string();
                        }
                    }
                }
                Field::List(items) => *items = list(value),
                Field::OptionalList(items) => *items = Some(list(value)),
            }
        }
        if !known {
            self.other.insert(key.to_string(), value.to_string());
        }
        if key == "themeGradient" && !THEME_GRADIENTS.iter().any(|(name, _, _)| *name == self.theme_gradient) {
            self.theme_gradient.clear();
        }
    }

    /// The settings file's text.
    pub fn format(&self) -> String {
        let mut copy = self.clone();
        let mut lines = vec!["# Tastra settings (see crates/tastra-core/src/settings.rs)".to_string()];
        for (key, field) in copy.fields() {
            let value = match field {
                Field::Bool(b) => b.to_string(),
                Field::Number(n, _, _) => n.to_string(),
                Field::Scale(s) => format!("{:.2}", *s),
                Field::Text(t) | Field::Choice(t, _) => t.clone(),
                Field::List(items) => items.join(" "),
                Field::OptionalList(None) => continue,
                Field::OptionalList(Some(items)) => items.join(" "),
            };
            lines.push(format!("{key} = {value}"));
        }
        for (code, variant) in &self.layout_variants {
            lines.push(format!("layoutVariant/{code} = {variant}"));
        }
        for (key, value) in &self.other {
            lines.push(format!("{key} = {}", value.replace('\n', " ")));
        }
        lines.join("\n") + "\n"
    }

    pub fn parse(text: &str) -> Settings {
        let mut settings = Settings::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                settings.set(key.trim(), value);
            }
        }
        settings
    }

    /// The Qt version's settings (its `tastra.conf`).
    pub fn from_qt(entries: &[(String, qtsettings::Value)]) -> Settings {
        let mut settings = Settings::default();
        let mut keys = Vec::new();
        for (name, _) in settings.fields() {
            keys.push(name);
        }
        for (key, value) in entries {
            let known = keys.contains(&key.as_str()) || key.starts_with("layoutVariant/");
            if !known {
                continue; // learning/…, dictionary/… go elsewhere
            }
            match value {
                qtsettings::Value::Text(text) => settings.set(key, text),
                qtsettings::Value::List(items) => settings.set(key, &items.join(" ")),
                qtsettings::Value::Invalid => settings.set(key, ""),
                qtsettings::Value::Variant(_) => {}
            }
        }
        // Before 1.0 the black theme was a toggle of its own.
        let amoled = entries.iter().any(|(key, value)| key == "amoled" && value.text() == Some("true"));
        if amoled && !entries.iter().any(|(key, _)| key == "theme") {
            settings.theme = "amoled".into();
        }
        settings
    }

    /// The enabled languages, the default four if none were chosen.
    pub fn languages(&self) -> Vec<&str> {
        if self.enabled_languages.is_empty() {
            DEFAULT_LANGUAGES.to_vec()
        } else {
            self.enabled_languages.iter().map(String::as_str).collect()
        }
    }
}

/// Where the settings are, and how the first start finds the Qt version's.
#[derive(Clone, Debug)]
pub struct Store {
    /// `~/.config/tastra/settings.conf`.
    pub file: PathBuf,
    /// The Qt version's settings, tried in order (`tastra.conf`, then the
    /// file of V3 Keyboard).
    pub qt_files: Vec<PathBuf>,
}

impl Store {
    pub fn system() -> Store {
        let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let home = env("HOME").unwrap_or_default();
        let config = env("XDG_CONFIG_HOME").filter(|dir| dir.is_absolute()).unwrap_or_else(|| home.join(".config"));
        Store {
            file: config.join("tastra/settings.conf"),
            qt_files: vec![config.join("tastra/tastra.conf"), config.join("V3Keyboard/V3 Keyboard.conf")],
        }
    }

    pub fn in_dir(dir: &Path) -> Store {
        Store { file: dir.join("tastra/settings.conf"), qt_files: vec![dir.join("tastra/tastra.conf")] }
    }

    /// The settings, and the Qt version's file if this is the first start
    /// (no `settings.conf` yet): its entries are still needed for the
    /// learned words.
    pub fn load(&self) -> (Settings, Option<Vec<(String, qtsettings::Value)>>) {
        if let Ok(text) = std::fs::read_to_string(&self.file) {
            return (Settings::parse(&text), None);
        }
        match self.qt_files.iter().find_map(|file| std::fs::read_to_string(file).ok()) {
            Some(text) => {
                let entries = qtsettings::parse(&text);
                (Settings::from_qt(&entries), Some(entries))
            }
            None => (Settings::default(), None),
        }
    }

    /// Written to a temporary file first: a crash never leaves half a file.
    pub fn save(&self, settings: &Settings) -> std::io::Result<()> {
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temporary = self.file.with_extension("conf.new");
        std::fs::write(&temporary, settings.format())?;
        std::fs::rename(&temporary, &self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QT: &str = include_str!("../tests/data/qt-tastra.conf");

    #[test]
    fn round_trip() {
        let mut settings = Settings {
            enabled_languages: vec!["ru".into(), "en".into()],
            language: "ru".into(),
            layout_variants: [("en".to_string(), "colemak".to_string())].into(),
            theme: "amoled".into(),
            theme_image: "file:///home/mk/a b, c.png".into(),
            key_scale: 1.2,
            long_press_delay: 500,
            glide: false,
            toolbar_items: Some(vec!["emoji".into(), "settings".into()]),
            ..Settings::default()
        };
        settings.set("futureSetting", "42 and more");
        let text = settings.format();
        assert_eq!(Settings::parse(&text), settings, "{text}");
        assert!(text.contains("futureSetting = 42 and more"));
    }

    #[test]
    fn out_of_range_and_nonsense() {
        let mut settings = Settings::default();
        settings.set("longPressDelay", "90");
        settings.set("keyScale", "3");
        settings.set("theme", "purple");
        settings.set("themeColor", "#123456");
        settings.set("themeGradient", "unknown");
        settings.set("autocorrectEnabled", "maybe");
        assert_eq!(settings.long_press_delay, 150);
        assert_eq!(settings.key_scale, 1.40);
        assert_eq!(settings.theme, "system");
        assert_eq!(settings.theme_color, "");
        assert_eq!(settings.theme_gradient, "");
        assert!(settings.autocorrect);
        settings.set("themeColor", "#00897b");
        settings.set("themeGradient", "ocean");
        assert_eq!((settings.theme_color.as_str(), settings.theme_gradient.as_str()), ("#00897b", "ocean"));
        settings.set("themeColor", "");
        assert_eq!(settings.theme_color, "");
    }

    #[test]
    fn the_qt_versions_settings_carry_over() {
        let settings = Settings::from_qt(&qtsettings::parse(QT));
        assert_eq!(settings.enabled_languages, ["en", "ru", "uk"]);
        assert_eq!(settings.language, "ru");
        assert_eq!(settings.layout_variants.get("de").map(String::as_str), Some("qwerty"));
        assert_eq!(settings.key_scale, 1.15);
        assert_eq!(settings.long_press_delay, 420);
        assert!(!settings.glide && !settings.autocorrect && settings.learning);
        assert_eq!(settings.theme, "light");
        assert_eq!(settings.theme_color, "#00897b");
        assert_eq!(settings.theme_image, "file:///home/mk/Bilder/a, b.png");
        assert_eq!(settings.toolbar_items.as_deref(), Some(&["clipboard".to_string(), "emoji".into(), "settings".into()][..]));
        assert_eq!(settings.emoji_recent, ["😀", "👍"]);
        // Learned words are not settings.
        assert!(!settings.format().contains("learning/") && !settings.format().contains("dictionary/"));
    }

    #[test]
    fn the_first_start_reads_the_qt_file_then_its_own() {
        let dir = std::env::temp_dir().join(format!("tastra-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tastra")).unwrap();
        std::fs::write(dir.join("tastra/tastra.conf"), QT).unwrap();
        let store = Store::in_dir(&dir);
        let (mut settings, qt) = store.load();
        assert!(qt.is_some());
        assert_eq!(settings.language, "ru");
        settings.language = "uk".into();
        store.save(&settings).unwrap();
        let (again, qt) = store.load();
        assert!(qt.is_none());
        assert_eq!(again.language, "uk");
        assert_eq!(std::fs::read_to_string(dir.join("tastra/tastra.conf")).unwrap(), QT, "the Qt file is left alone");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The `file://` URL the Qt version keeps a picture as (`QUrl::toString`:
/// spaces and letters as they are; `%`, `#` and `?` escaped).
pub fn file_url(path: &std::path::Path) -> String {
    let mut url = String::from("file://");
    for c in path.to_string_lossy().chars() {
        match c {
            '%' => url.push_str("%25"),
            '#' => url.push_str("%23"),
            '?' => url.push_str("%3F"),
            c => url.push(c),
        }
    }
    url
}

/// The file a `file://` URL (or a plain path) names.
pub fn url_path(url: &str) -> Option<std::path::PathBuf> {
    let path = url.strip_prefix("file://").unwrap_or(url);
    if !path.starts_with('/') {
        return None;
    }
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[at], bytes.get(at + 1).and_then(|b| hex(*b)), bytes.get(at + 2).and_then(|b| hex(*b))) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (b, _, _) => {
                out.push(b);
                at += 1;
            }
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(out).into())
}

/// The user's pictures folder: `XDG_PICTURES_DIR` of `user-dirs.dirs`, else
/// `~/Pictures` (as Qt's `PicturesLocation`).
pub fn pictures_folder() -> std::path::PathBuf {
    let env = |name: &str| std::env::var_os(name).map(std::path::PathBuf::from).filter(|path| path.is_absolute());
    let home = env("HOME").unwrap_or_default();
    let config = env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    let dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    for line in dirs.lines() {
        let Some(value) = line.trim().strip_prefix("XDG_PICTURES_DIR=") else { continue };
        let value = value.trim().trim_matches('"');
        let path = match value.strip_prefix("$HOME") {
            Some(rest) => home.join(rest.trim_start_matches('/')),
            None => std::path::PathBuf::from(value),
        };
        if path.is_absolute() && path != home {
            return path;
        }
    }
    home.join("Pictures")
}

/// Pictures for the background, newest first, at most 30 (the Qt
/// version's): JPEG and PNG.
pub fn picture_files(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            [".jpg", ".jpeg", ".png"].iter().any(|kind| name.ends_with(kind))
        })
        .filter_map(|entry| {
            let meta = entry.metadata().ok().filter(std::fs::Metadata::is_file)?;
            Some((meta.modified().unwrap_or(std::time::UNIX_EPOCH), entry.path()))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().take(30).map(|(_, path)| path).collect()
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn urls_and_paths() {
        let path = std::path::Path::new("/home/mk/Bilder/Urlaub 100% #1.jpg");
        let url = file_url(path);
        assert_eq!(url, "file:///home/mk/Bilder/Urlaub 100%25 %231.jpg");
        assert_eq!(url_path(&url).as_deref(), Some(path));
        assert_eq!(url_path("file:///home/mk/%D0%A4%D0%BE%D1%82%D0%BE.png").unwrap(), std::path::Path::new("/home/mk/Фото.png"));
        assert_eq!(url_path(""), None);
    }

    #[test]
    fn pictures_newest_first() {
        let dir = std::env::temp_dir().join(format!("tastra-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.jpg", "b.PNG", "c.txt", "d.webp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let old = std::fs::File::options().write(true).open(dir.join("a.jpg")).unwrap();
        old.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000)).unwrap();
        let names: Vec<_> = picture_files(&dir).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, ["b.PNG", "a.jpg"]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
