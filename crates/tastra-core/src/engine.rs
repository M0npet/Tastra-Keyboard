// SPDX-License-Identifier: GPL-3.0-or-later

//! What typing does to the text (port of `typingengine.cpp`): the word being
//! typed lives in the application's preedit, Space corrects it and holds the
//! space, a second Space makes ". ", punctuation swaps with the held space,
//! Backspace takes each of these back. The engine keeps its own model of the
//! text before the cursor to tell the application's late answers to its own
//! edits from edits made by the user.
//!
//! Not ported yet: glides from the finger's path with their other readings,
//! wrong-layout detection, touch offsets for corrections.

use std::collections::HashMap;

use crate::capsmode::sentence_caps;
use crate::glide::Point;
use crate::lexicon::{capitalize_first, Lexicon};

const MODEL_TAIL: usize = 256;
const COMPARE_TAIL: usize = 64;
const MAX_HISTORY: usize = 64;
/// Echoes of our own edits arrive 2-6 ms later (p99, device trace 0.2.5; max
/// 36 ms). Unknown states inside this window are self-caused, not user edits.
const SETTLE_MS: i64 = 150;
const NEVER: i64 = i64::MIN / 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Backspace,
    Return,
    /// Deletes the character after the cursor.
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

impl Key {
    /// The X11 keysym (`zwp_input_method_context_v1.keysym`).
    pub fn keysym(self) -> u32 {
        match self {
            Key::Backspace => 0xff08,
            Key::Return => 0xff0d,
            Key::Delete => 0xffff,
            Key::Home => 0xff50,
            Key::Left => 0xff51,
            Key::Up => 0xff52,
            Key::Right => 0xff53,
            Key::Down => 0xff54,
            Key::End => 0xff57,
        }
    }
}

/// A key of a shortcut (the text-editing panel's Ctrl+C, Shift+Left, …).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordKey {
    A,
    C,
    V,
    X,
    Z,
    Backspace,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

impl ChordKey {
    /// The keysym; the compositor finds it in the user's layout, so Ctrl+Z
    /// is Undo with QWERTZ and AZERTY too.
    pub fn keysym(self) -> u32 {
        match self {
            ChordKey::A => 0x61,
            ChordKey::C => 0x63,
            ChordKey::V => 0x76,
            ChordKey::X => 0x78,
            ChordKey::Z => 0x7a,
            ChordKey::Backspace => 0xff08,
            ChordKey::Home => 0xff50,
            ChordKey::Left => 0xff51,
            ChordKey::Up => 0xff52,
            ChordKey::Right => 0xff53,
            ChordKey::Down => 0xff54,
            ChordKey::End => 0xff57,
        }
    }

    /// The evdev code (linux/input-event-codes.h), for compositors that
    /// take key codes only (US positions).
    pub fn evdev(self) -> u32 {
        match self {
            ChordKey::A => 30,
            ChordKey::C => 46,
            ChordKey::V => 47,
            ChordKey::X => 45,
            ChordKey::Z => 44,
            ChordKey::Backspace => 14,
            ChordKey::Home => 102,
            ChordKey::Up => 103,
            ChordKey::Left => 105,
            ChordKey::Right => 106,
            ChordKey::End => 107,
            ChordKey::Down => 108,
        }
    }
}

/// A key pressed with Ctrl and/or Shift held, sent as a real key press
/// (KWin's fake input): an input method's keysyms carry no modifiers that
/// applications honour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub key: ChordKey,
}

impl Chord {
    pub const fn ctrl(key: ChordKey) -> Chord {
        Chord { ctrl: true, shift: false, key }
    }
    pub const fn shift(key: ChordKey) -> Chord {
        Chord { ctrl: false, shift: true, key }
    }
    pub const fn ctrl_shift(key: ChordKey) -> Chord {
        Chord { ctrl: true, shift: true, key }
    }
    pub const fn plain(key: ChordKey) -> Chord {
        Chord { ctrl: false, shift: false, key }
    }
}

/// Keysyms and evdev codes of the modifiers.
pub const KEYSYM_CONTROL_L: u32 = 0xffe3;
pub const KEYSYM_SHIFT_L: u32 = 0xffe1;
pub const EVDEV_LEFTCTRL: u32 = 29;
pub const EVDEV_LEFTSHIFT: u32 = 42;

/// A request to the application, in the order the backend must send them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Replaces the preedit, if any, with this text. An empty commit only
    /// ends the preedit (and makes GTK read its text again).
    Commit(String),
    /// Shows this text as the composition; empty clears it.
    Preedit(String),
    /// Deletes this many bytes of UTF-8 before and after the cursor.
    Delete {
        before: usize,
        after: usize,
    },
    Key(Key),
    /// A shortcut through the compositor's fake keyboard.
    Chord(Chord),
}

fn len(text: &str) -> usize {
    text.chars().count()
}

fn chop(text: &mut String, chars: usize) {
    for _ in 0..chars {
        text.pop();
    }
}

fn right(text: &str, chars: usize) -> &str {
    if chars == 0 {
        return "";
    }
    text.char_indices().rev().nth(chars - 1).map_or(text, |(at, _)| &text[at..])
}

fn tail(text: &str) -> String {
    right(text, MODEL_TAIL).to_string()
}

fn same_text_state(a: &str, b: &str) -> bool {
    if len(a) >= COMPARE_TAIL && len(b) >= COMPARE_TAIL {
        right(a, COMPARE_TAIL) == right(b, COMPARE_TAIL)
    } else {
        a == b
    }
}

fn same_word(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.to_lowercase().starts_with(&prefix.to_lowercase())
}

fn first_is_upper(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_uppercase)
}

/// LatinIME's word connectors: inside a word they belong to it ("don't",
/// "кто-то", "E-Mail").
fn is_word_connector(c: char) -> bool {
    matches!(c, '\'' | '-' | '\u{2019}' | '\u{02BC}')
}

fn ends_sentence(c: char) -> bool {
    matches!(c, '.' | '!' | '?')
}

/// Punctuation as Unicode has it (categories P*), for the marks that follow
/// words in the languages of the keyboard.
fn is_punct(c: char) -> bool {
    matches!(c, '!' | '"' | '#' | '%' | '&' | '\'' | '(' | ')' | '*' | ',' | '-' | '.' | '/' | ':' | ';' | '?' | '@')
        || matches!(c, '[' | '\\' | ']' | '_' | '{' | '}' | '¡' | '§' | '«' | '¶' | '·' | '»' | '¿')
        || matches!(c, '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}' | '\u{3001}'..='\u{3003}')
}

/// A symbol such as an emoji (Qt: a surrogate pair or Symbol_Other).
fn is_symbol(c: char) -> bool {
    matches!(c, '\u{2190}'..='\u{2BFF}' | '\u{1F000}'..)
}

/// "you," -> "you".
fn bare_word(text: &str) -> String {
    text.trim_matches(|c: char| !c.is_alphabetic()).to_lowercase()
}

/// The word right before the cursor (letters, and connectors between
/// letters) and the word before that one, which is the context unless a
/// sentence end or a line break lies between them.
fn words_before_cursor(before: &str) -> (String, String) {
    let cs: Vec<char> = before.chars().collect();
    let in_word = |i: usize| {
        cs[i].is_alphabetic()
            || (is_word_connector(cs[i]) && i > 0 && i + 1 < cs.len() && cs[i - 1].is_alphabetic() && cs[i + 1].is_alphabetic())
    };
    let mut start = cs.len();
    while start > 0 && in_word(start - 1) {
        start -= 1;
    }
    let mut prev_end = start;
    while prev_end > 0 && !cs[prev_end - 1].is_alphabetic() {
        prev_end -= 1;
    }
    let mut prev_start = prev_end;
    while prev_start > 0 && in_word(prev_start - 1) {
        prev_start -= 1;
    }
    let between_sentences = cs[prev_end..start].iter().any(|&c| ends_sentence(c) || c == '\n' || c == '\u{2026}');
    let previous = if between_sentences { String::new() } else { cs[prev_start..prev_end].iter().collect::<String>().to_lowercase() };
    (cs[start..].iter().collect(), previous)
}

/// How a glided word is cased: Shift before the glide capitalizes it, Caps
/// Lock writes it in capitals (as for tapped letters); otherwise sentence case.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GlideCase {
    Auto,
    Capitalized,
    AllCaps,
}

pub struct Engine {
    pub lexicon: Lexicon,
    /// The clock, in milliseconds; the backend sets it before every call.
    pub now: i64,
    /// The application can show a composition.
    pub preedit_supported: bool,
    out: Vec<Op>,

    current_word: String,
    previous_word: String,
    /// Restored when a double-space period is undone.
    word_before_period: String,
    /// The last suggestion's space went out as text.
    space_committed_after_suggestion: bool,
    /// Taken up again after Backspace, and the context before that.
    resumed_word: String,
    previous_before_resume: String,
    /// Composed when the text input was switched off; its first letter, if
    /// that was committed.
    lost_word: String,
    lost_head: String,
    lost_at: i64,
    suggestions: Vec<String>,
    glide_trace: Vec<char>,
    /// The last glided word, as committed, and the context before it.
    glided_word: String,
    word_before_glide: String,
    /// Gboard: the other readings of the last glide, shown in the strip.
    glide_alternatives: Vec<String>,
    phrase_suggestion: String,
    /// Where each letter of `current_word` was touched, relative to the key
    /// centre in key sizes.
    touch_offsets: Vec<Point>,
    /// The enabled languages of another script: for each, this layout's
    /// letter -> the letter on the same key of that layout.
    foreign_layouts: Vec<(String, HashMap<char, char>)>,
    /// The word typed with the wrong layout ("ghbdtn" -> "привет") that
    /// leads the strip, and its language.
    layout_suggestion: Option<(String, String)>,

    pub suggestions_enabled: bool,
    pub next_word_suggestions: bool,
    pub phrase_suggestions: bool,
    pub autocorrect: bool,
    pub learning: bool,
    pub auto_capitalization: bool,
    pub double_space_period: bool,
    /// The field allows capitals to come by themselves.
    pub auto_capitalization_allowed: bool,
    /// Gboard "Auto-space after punctuation" (off by default).
    pub auto_space_after_punctuation: bool,
    composition_enabled: bool,

    sentence_start: bool,
    last_action_was_space: bool,
    sentence_punctuation_pending: bool,
    sensitive: bool,
    surrounding_supported: bool,
    /// `current_word` lives in the application's preedit.
    composing: bool,
    /// A space lives in the preedit; it was added by a suggestion; it
    /// directly follows a word; the held text is ". " from a double space.
    pending_space: bool,
    space_from_suggestion: bool,
    pending_space_after_word: bool,
    pending_period: bool,
    /// Swapped punctuation held before the space.
    pending_punct: String,
    /// Gboard re-correction: recent autocorrections (corrected, typed).
    recent_corrections: Vec<(String, String)>,
    recorrection_original: String,
    /// Letters right after the cursor, and what follows that word.
    word_after_cursor: String,
    char_after_word: Option<char>,
    /// Without composition: ". " was just inserted.
    last_was_double_period: bool,
    last_space: i64,
    previous_space: i64,
    /// The autocorrected word held with the pending space, and what was typed.
    pending_word: String,
    pending_original: String,
    /// The word the user just reverted.
    no_correction_for: String,
    autocorrect_target: String,
    /// Letters of the current word already committed: a word started in an
    /// empty paragraph commits its first letter before composing the rest,
    /// because rich web editors (ProseMirror: claude.ai, ChatGPT, …) re-render
    /// the empty paragraph's placeholder on the first input and break a
    /// composition started there (first letter lost / replaced).
    committed_head: String,
    current_word_known: bool,
    auto_space_pending: bool,
    preedit_rejected: bool,
    in_sync: bool,
    last_local_op: i64,
    /// Committed text before the cursor (its tail), and the recent states
    /// this keyboard produced or the application confirmed.
    model: String,
    history: Vec<String>,
}

impl Default for Engine {
    fn default() -> Self {
        let mut engine = Engine {
            lexicon: Lexicon::default(),
            now: 0,
            preedit_supported: true,
            out: Vec::new(),
            current_word: String::new(),
            previous_word: String::new(),
            word_before_period: String::new(),
            space_committed_after_suggestion: false,
            resumed_word: String::new(),
            previous_before_resume: String::new(),
            lost_word: String::new(),
            lost_head: String::new(),
            lost_at: 0,
            suggestions: Vec::new(),
            glide_trace: Vec::new(),
            glided_word: String::new(),
            word_before_glide: String::new(),
            glide_alternatives: Vec::new(),
            phrase_suggestion: String::new(),
            touch_offsets: Vec::new(),
            foreign_layouts: Vec::new(),
            layout_suggestion: None,
            suggestions_enabled: true,
            next_word_suggestions: true,
            phrase_suggestions: true,
            autocorrect: true,
            learning: true,
            auto_capitalization: true,
            double_space_period: true,
            auto_capitalization_allowed: true,
            auto_space_after_punctuation: false,
            composition_enabled: true,
            sentence_start: true,
            last_action_was_space: false,
            sentence_punctuation_pending: false,
            sensitive: false,
            surrounding_supported: false,
            composing: false,
            pending_space: false,
            space_from_suggestion: false,
            pending_space_after_word: false,
            pending_period: false,
            pending_punct: String::new(),
            recent_corrections: Vec::new(),
            recorrection_original: String::new(),
            word_after_cursor: String::new(),
            char_after_word: None,
            last_was_double_period: false,
            last_space: -1,
            previous_space: -1,
            pending_word: String::new(),
            pending_original: String::new(),
            no_correction_for: String::new(),
            autocorrect_target: String::new(),
            committed_head: String::new(),
            current_word_known: true,
            auto_space_pending: false,
            preedit_rejected: false,
            in_sync: false,
            last_local_op: NEVER,
            model: String::new(),
            history: Vec::new(),
        };
        engine.refresh_suggestions();
        engine
    }
}

impl Engine {
    /// The requests since the last call.
    pub fn take_ops(&mut self) -> Vec<Op> {
        std::mem::take(&mut self.out)
    }

    /// An engine with this lexicon (`Engine::default()` has an in-memory one).
    pub fn with_lexicon(lexicon: Lexicon) -> Engine {
        Engine { lexicon, ..Engine::default() }
    }

    pub fn set_language(&mut self, code: &str) {
        self.lexicon.set_language(code);
        self.reset_composition();
    }

    pub fn language(&self) -> &str {
        self.lexicon.language()
    }

    pub fn set_composition_enabled(&mut self, enabled: bool) {
        if !enabled {
            self.commit_composition();
        }
        self.composition_enabled = enabled;
    }

    /// Something of the keyboard's is in the application's preedit.
    pub fn composing(&self) -> bool {
        self.composing || self.pending_space
    }

    pub fn current_word(&self) -> &str {
        &self.current_word
    }

    pub fn previous_word(&self) -> &str {
        &self.previous_word
    }

    /// Up to three words for the strip: completions, or the next word.
    pub fn suggestions(&self) -> &[String] {
        &self.suggestions
    }

    /// The current word (or, after a Space, nothing) completed with the
    /// words the user habitually types next: "see you soon" while "se" is
    /// typed, "you soon" after "see ". Chosen with `choose_suggestion`.
    pub fn phrase_suggestion(&self) -> &str {
        &self.phrase_suggestion
    }

    /// What Space would put in place of the typed word.
    pub fn autocorrect_target(&self) -> &str {
        &self.autocorrect_target
    }

    pub fn current_word_known(&self) -> bool {
        self.current_word_known
    }

    pub fn sensitive(&self) -> bool {
        self.sensitive
    }

    pub fn surrounding_supported(&self) -> bool {
        self.surrounding_supported
    }

    fn composition_available(&self) -> bool {
        // A composition needs a text-input client and must never show
        // secrets in clear text.
        self.composition_enabled && self.surrounding_supported && !self.sensitive && !self.preedit_rejected
    }

    fn set_preedit_local(&mut self, text: &str) -> bool {
        self.last_local_op = self.now;
        if !self.preedit_supported {
            self.preedit_rejected = true;
            return false;
        }
        self.out.push(Op::Preedit(text.to_string()));
        // Clients such as Firefox include the preedit in their surrounding text.
        if !text.is_empty() {
            self.record_state(tail(&format!("{}{text}", self.model)));
        }
        true
    }

    fn corrected(&self, word: &str) -> String {
        if !self.autocorrect || word.is_empty() {
            return word.to_string();
        }
        // "dogs'" or "Ost-" (as in "Ost- und Westeuropa"): left as typed.
        if word.chars().last().is_some_and(is_word_connector) {
            return word.to_string();
        }
        if !self.no_correction_for.is_empty() && same_word(word, &self.no_correction_for) {
            return word.to_string();
        }
        match self.lexicon.best_correction(word, &self.context_word()) {
            Some(correction) if first_is_upper(word) => capitalize_first(&correction),
            Some(correction) => correction,
            None => word.to_string(),
        }
    }

    /// What is held in the preedit after a word (the corrected word, if any,
    /// and swapped punctuation, without the space); the caller commits it.
    fn take_pending_text(&mut self) -> String {
        let mut text = self.pending_word.clone();
        if !self.pending_word.is_empty() {
            let (typed, word) = (std::mem::take(&mut self.pending_original), std::mem::take(&mut self.pending_word));
            self.remember_correction(&typed, &word);
            self.current_word = word;
            self.finalize_current_word();
        }
        text = self.strip_head(&text).to_string();
        self.committed_head.clear();
        if self.pending_period {
            text.push('.');
        }
        text += &std::mem::take(&mut self.pending_punct);
        self.pending_original.clear();
        self.pending_space = false;
        self.pending_period = false;
        text
    }

    /// Recognized speech: commits any composition first, separates it from
    /// the text before, applies sentence case.
    pub fn insert_dictation(&mut self, text: &str) {
        self.drop_glided_word();
        let mut phrase = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if phrase.is_empty() {
            return;
        }
        let had_word = !self.current_word.is_empty();
        self.commit_composition();
        if !self.sensitive && self.sentence_start && self.auto_capitalization && self.auto_capitalization_allowed {
            phrase = capitalize_first(&phrase);
        }
        // A space before the phrase after a word or a mark ("Hi." + "Bye."),
        // not at the start of a line or before a mark the phrase begins with.
        let glued = self.model.chars().last().is_some_and(|c| !c.is_whitespace()) && !phrase.chars().next().is_some_and(is_punct);
        let separator = if had_word || glued { " " } else { "" };
        self.commit_local(&format!("{separator}{phrase} "));
        // The sentence ends at . ! ? or …, also inside closing quotes or brackets.
        let trimmed = phrase.trim_end_matches(['"', '\'', '»', '”', '’', ')', ']']);
        let last = trimmed.chars().last().or(phrase.chars().last()).unwrap_or(' ');
        self.sentence_start = ends_sentence(last) || last == '\u{2026}';
        self.sentence_punctuation_pending = false;
        self.previous_word = if self.sentence_start { String::new() } else { bare_word(phrase.rsplit(' ').next().unwrap_or("")) };
        self.current_word.clear();
        self.last_action_was_space = false;
        self.space_from_suggestion = false;
        self.refresh_suggestions();
    }

    /// Voice command: the last word with what sticks to it ("world."), and
    /// the spaces and line breaks after it.
    pub fn delete_last_word(&mut self) {
        self.commit_composition();
        let cs: Vec<char> = self.model.chars().collect();
        let mut end = cs.len();
        while end > 0 && cs[end - 1].is_whitespace() {
            end -= 1;
        }
        let mut start = end;
        while start > 0 && !cs[start - 1].is_whitespace() {
            start -= 1;
        }
        if start == cs.len() {
            return;
        }
        self.replace_before_cursor(&cs[start..].iter().collect::<String>(), "", true);
        self.after_voice_deletion();
    }

    /// Voice command: back over the sentence's own end mark, then to the
    /// previous one; the space after that mark goes too.
    pub fn delete_last_sentence(&mut self) {
        self.commit_composition();
        let cs: Vec<char> = self.model.chars().collect();
        let ends = |c: char| ends_sentence(c) || c == '\u{2026}' || c == '\n';
        let mut i = cs.len();
        while i > 0 && cs[i - 1].is_whitespace() && cs[i - 1] != '\n' {
            i -= 1;
        }
        while i > 0 && ends(cs[i - 1]) && cs[i - 1] != '\n' {
            i -= 1;
        }
        while i > 0 && !ends(cs[i - 1]) {
            i -= 1;
        }
        if i == cs.len() {
            return;
        }
        self.replace_before_cursor(&cs[i..].iter().collect::<String>(), "", true);
        self.after_voice_deletion();
    }

    pub fn delete_known_text(&mut self) {
        self.commit_composition();
        if self.model.is_empty() {
            return;
        }
        let all = self.model.clone();
        self.replace_before_cursor(&all, "", true);
        self.after_voice_deletion();
    }

    /// The text this keyboard knows before the cursor, after committing the
    /// composition (for Gboard's detailed voice edits).
    pub fn known_text_before_cursor(&mut self) -> &str {
        self.commit_composition();
        self.finalize_current_word();
        &self.model
    }

    /// That text replaced by `edited`: only the part after what they share
    /// is retyped.
    pub fn replace_known_text(&mut self, edited: &str) {
        self.commit_composition();
        let shared: usize = self.model.chars().zip(edited.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
        let (existing, replacement) = (self.model[shared..].to_string(), &edited[shared..]);
        if existing.is_empty() && replacement.is_empty() {
            return;
        }
        if existing.is_empty() {
            self.commit_local(replacement);
        } else {
            self.replace_before_cursor(&existing, replacement, true);
        }
        self.after_voice_deletion();
    }

    fn after_voice_deletion(&mut self) {
        self.current_word.clear();
        let (trailing, previous) = words_before_cursor(&self.model);
        self.previous_word = if trailing.is_empty() { previous } else { trailing.to_lowercase() };
        self.last_action_was_space = false;
        self.rearm_sentence_start_from_text();
        self.refresh_suggestions();
    }

    /// Voice command "new line": the space after the last word or dictation
    /// becomes the break.
    pub fn insert_line_break(&mut self, break_text: &str) {
        self.commit_composition();
        self.finalize_current_word();
        if !self.model.ends_with(' ') || !self.replace_before_cursor(" ", break_text, true) {
            self.commit_local(break_text);
        }
        self.sentence_start = true;
        self.previous_word.clear();
        self.last_action_was_space = false;
        self.refresh_suggestions();
    }

    /// Commits whatever is held in the preedit as it is (before cursor
    /// moves, paste, a language switch). `reset_composition` drops it.
    pub fn commit_composition(&mut self) {
        self.drop_glided_word();
        if self.composing && !self.current_word.is_empty() {
            let word = self.current_word.clone();
            self.finalize_current_word();
            let rest = self.strip_head(&word).to_string();
            self.commit_local(&rest);
            self.committed_head.clear();
        } else if self.pending_space {
            let held = self.take_pending_text();
            self.commit_local(&format!("{held} "));
        }
        self.composing = false;
        self.pending_space = false;
    }

    /// Shift should come on by itself for the next letter.
    pub fn wants_auto_uppercase(&self) -> bool {
        if self.sensitive
            || !self.auto_capitalization
            || !self.auto_capitalization_allowed
            || !self.current_word.is_empty()
            || self.lost_word_resumes()
        {
            return false;
        }
        if !self.surrounding_supported {
            return self.sentence_start; // the text before the cursor is unknown
        }
        // The client reports its text: decide like LatinIME (abbreviations,
        // quotes, paragraph starts, German rules) on what precedes the
        // cursor, including a space or ". " still held in the preedit.
        let mut before = self.model.clone();
        if self.pending_space {
            before += self.strip_head(&self.pending_word);
            if self.pending_period {
                before.push('.');
            }
            before.push(' ');
        }
        sentence_caps(&before, false, self.language() == "en", self.language() == "de")
    }

    /// The word before the cursor for predictions and corrections: the
    /// previous word, or a corrected word still held with its space (learned
    /// only when the next key comes, but already the word before the cursor).
    fn context_word(&self) -> String {
        if self.pending_space && !self.pending_word.is_empty() {
            let last = bare_word(self.pending_word.rsplit(' ').next().unwrap_or(""));
            if !last.is_empty() {
                return last;
            }
        }
        self.previous_word.clone()
    }

    fn format_for_sentence(&self, word: &str) -> String {
        if self.auto_capitalization && self.auto_capitalization_allowed && self.sentence_start {
            capitalize_first(word)
        } else {
            word.to_string()
        }
    }

    /// See `remember_composition_before_deactivation`: nothing typed since,
    /// the client's text is known again and does not hold the word (or holds
    /// just its committed first letter, where it was).
    fn lost_word_resumes(&self) -> bool {
        const BOUNCE_MS: i64 = 2000;
        if self.lost_word.is_empty()
            || !self.surrounding_supported
            || self.composing
            || self.pending_space
            || !self.word_after_cursor.is_empty()
            || self.last_local_op >= self.lost_at
            || self.now - self.lost_at > BOUNCE_MS
            || self.model.ends_with(&self.lost_word)
        {
            return false;
        }
        // A committed first letter stays in the text even when the client
        // reports an older text after switching back on (GTK's cache).
        self.current_word.is_empty() || (!self.lost_head.is_empty() && self.current_word == self.lost_head)
    }

    pub fn type_letter(&mut self, text: &str) {
        self.type_letter_at(text, (0.0, 0.0));
    }

    /// A letter, and where in its key the finger landed: relative to the
    /// key centre in key sizes (x right, y down, each within ±0.5).
    pub fn type_letter_at(&mut self, text: &str, touch: Point) {
        if self.lost_word_resumes() {
            // The client threw the composed word away when its text input
            // went off and on: it is composed again, and this letter
            // continues it.
            self.current_word = self.lost_word.clone();
            self.committed_head = self.lost_head.clone();
            self.composing = true;
            self.touch_offsets.clear();
        }
        self.lost_word.clear();
        self.lost_head.clear();
        self.drop_glided_word();
        let word_before = len(&self.current_word);
        self.last_was_double_period = false;
        if text.is_empty() {
            return;
        }
        self.space_from_suggestion = false;
        if self.sensitive {
            self.commit_local(text);
            self.current_word.clear();
            self.suggestions.clear();
            self.sentence_start = false;
            self.last_action_was_space = false;
            return;
        }
        if self.pending_space {
            let held = self.take_pending_text();
            self.commit_local(&format!("{held} "));
        }
        if self.auto_space_pending {
            self.auto_space_pending = false;
            self.commit_local(" ");
        }
        if !self.composing
            && !self.current_word.is_empty()
            && self.word_after_cursor.is_empty()
            && self.composition_available()
            && !self.recompose_current_word()
            && self.current_word == self.resumed_word
        {
            // The client has not confirmed the word Backspace reached:
            // rather than typing on it uncomposed, start a new word.
            self.current_word.clear();
            self.previous_word = self.previous_before_resume.clone();
        }
        self.resumed_word.clear();
        // Composition starts only at a word boundary, so a word is never
        // split between committed text and preedit.
        let starting_word = !self.composing && self.current_word.is_empty() && self.composition_available();
        if starting_word {
            self.composing = true;
        }
        self.current_word += text;
        if starting_word && self.at_empty_paragraph() {
            self.commit_local(text); // see `committed_head`
            self.committed_head = text.to_string();
        } else if self.composing {
            let rest = self.strip_head(&self.current_word).to_string();
            if !self.set_preedit_local(&rest) {
                self.composing = false;
                self.commit_local(&rest);
                self.committed_head.clear();
            }
        } else {
            self.commit_local(text);
        }
        self.sentence_start = false;
        self.sentence_punctuation_pending = false;
        self.last_action_was_space = false;
        if len(&self.current_word) == word_before + 1 {
            self.touch_offsets.resize(word_before, (0.0, 0.0));
            self.touch_offsets.push(touch);
        }
        self.refresh_suggestions();
    }

    /// Anything that is not a letter: punctuation, digits, symbols.
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        let single = match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        };
        // An apostrophe or hyphen right after a letter of the word being
        // typed continues the word, as LatinIME's word connectors do:
        // "don't" is one word for suggestions and autocorrect.
        if single.is_some_and(is_word_connector)
            && !self.sensitive
            && !self.pending_space
            && self.word_after_cursor.is_empty()
            && self.current_word.chars().last().is_some_and(char::is_alphabetic)
        {
            self.type_letter(text);
            return;
        }
        self.drop_glided_word();
        self.resumed_word.clear();
        self.word_after_cursor.clear();
        self.last_was_double_period = false;
        if text.is_empty() {
            return;
        }
        self.space_from_suggestion = false;
        if self.sensitive {
            self.commit_local(text);
            self.current_word.clear();
            self.suggestions.clear();
            self.last_action_was_space = false;
            return;
        }

        let punctuation = single.is_some_and(|c| ".,!?;:".contains(c));
        self.auto_space_pending = false;
        // Only after words: "3.5" or "e.g" style tokens stay intact.
        let after_letter = !self.current_word.is_empty() || self.model.chars().last().is_some_and(char::is_alphabetic);
        let arm_auto_space = self.auto_space_after_punctuation && punctuation && after_letter;
        if self.composing {
            // Word and punctuation leave in one commit; the word is
            // corrected first.
            let word = if punctuation { self.corrected(&self.current_word) } else { self.current_word.clone() };
            let typed = std::mem::replace(&mut self.current_word, word.clone());
            self.remember_correction(&typed, &word);
            self.finalize_current_word();
            self.composing = false;
            let rest = format!("{}{text}", self.strip_head(&word));
            self.commit_local(&rest);
            self.committed_head.clear();
        } else if self.pending_space {
            let after_word = self.pending_space_after_word;
            let held = self.take_pending_text();
            if punctuation && after_word {
                // LatinIME/Gboard: "word ," becomes "word, ". The
                // punctuation is held with the space, so that Backspace can
                // undo the swap without deleting committed text (LatinIME
                // revertSwapPunctuation) and a Space only confirms it.
                if !held.is_empty() {
                    self.commit_local(&held);
                }
                if self.set_preedit_local(&format!("{text} ")) {
                    self.pending_space = true;
                    self.pending_punct = text.to_string();
                    self.space_from_suggestion = true;
                    self.pending_space_after_word = false;
                } else {
                    self.commit_local(&format!("{text} "));
                }
                self.observe_punctuation(text);
                self.last_action_was_space = false;
                self.refresh_suggestions();
                return;
            }
            self.commit_local(&format!("{held} {text}"));
        } else {
            if punctuation {
                self.finalize_current_word();
            }
            self.commit_local(text);
        }
        self.observe_punctuation(text);
        self.last_action_was_space = false;
        self.auto_space_pending = arm_auto_space;
        self.refresh_suggestions();
    }

    fn observe_punctuation(&mut self, text: &str) {
        if text.contains(ends_sentence) {
            self.sentence_punctuation_pending = true;
            // Capitalization is armed at once: this also covers clients that
            // send no surrounding text between the mark and the next tap.
            self.sentence_start = true;
            // A new sentence has no previous word (LatinIME), so neither
            // suggestions nor learning pair across it.
            self.previous_word.clear();
        }
    }

    fn commit_local(&mut self, text: &str) {
        self.last_local_op = self.now;
        self.out.push(Op::Commit(text.to_string()));
        self.model = tail(&format!("{}{text}", self.model));
        self.record_local_state();
    }

    fn backspace_local(&mut self) {
        self.last_local_op = self.now;
        self.out.push(Op::Key(Key::Backspace));
        self.model.pop();
        self.record_local_state();
    }

    fn delete_local(&mut self, text: &str) -> bool {
        self.last_local_op = self.now;
        if text.is_empty() {
            return false;
        }
        self.out.push(Op::Delete { before: text.len(), after: 0 });
        chop(&mut self.model, len(text));
        self.record_local_state();
        true
    }

    /// Deletes text this keyboard committed right before the cursor. GTK 3
    /// maps the deletion's bytes onto the text it last read from the widget,
    /// which in Firefox can be from before that commit; unless the client
    /// has reported the text back since, an empty commit first makes GTK
    /// read it again (imwayland.c: any commit at done -> notify_im_change).
    fn delete_own_text(&mut self, text: &str) -> bool {
        if self.surrounding_supported && !(self.in_sync_with_client() && self.model.ends_with(text)) {
            self.commit_local("");
        }
        self.delete_local(text)
    }

    fn record_local_state(&mut self) {
        self.in_sync = false;
        self.record_state(self.model.clone());
    }

    fn record_state(&mut self, state: String) {
        if self.history.last() == Some(&state) {
            return;
        }
        self.history.push(state);
        if self.history.len() > MAX_HISTORY {
            self.history.remove(0);
        }
    }

    /// The keyboard no longer models the text (cursor moved, paste, client
    /// reset): the next echo is the truth and must not be taken for
    /// self-caused by the settle window.
    fn forget_text_state(&mut self) {
        self.model.clear();
        self.history = vec![String::new()];
        self.in_sync = false;
        self.last_local_op = NEVER;
    }

    /// AOSP LatinIME InputLogic.tryPerformDoubleSpacePeriod (Apache-2.0):
    /// the second space must come within 1100 ms, and the character before
    /// the first space must be a letter or digit, one of ' " ) ] } > + % or
    /// a symbol (emoji).
    fn double_space_allowed_after(&self, text_before_space: &str) -> bool {
        if !self.double_space_period || !self.last_action_was_space || self.previous_space < 0 {
            return false;
        }
        if self.last_space - self.previous_space >= 1100 {
            return false;
        }
        text_before_space.chars().last().is_some_and(|last| last.is_alphanumeric() || "'\")]}>+%".contains(last) || is_symbol(last))
    }

    fn replace_word_around_cursor(&mut self, replacement: &str) -> bool {
        // Only on confirmed client text: a stale echo must never cut a word.
        if !self.in_sync_with_client() || !self.model.ends_with(&self.current_word) {
            return false;
        }
        if self.current_word.is_empty() && self.word_after_cursor.is_empty() {
            return false;
        }
        self.out.push(Op::Delete { before: self.current_word.len(), after: self.word_after_cursor.len() });
        chop(&mut self.model, len(&self.current_word));
        self.commit_local(replacement);
        true
    }

    fn remember_correction(&mut self, typed: &str, corrected: &str) {
        if typed.is_empty() || corrected.is_empty() || typed == corrected {
            return;
        }
        self.recent_corrections.retain(|(have, _)| have != corrected);
        self.recent_corrections.insert(0, (corrected.to_string(), typed.to_string()));
        self.recent_corrections.truncate(20);
    }

    fn at_empty_paragraph(&self) -> bool {
        self.surrounding_supported && (self.model.is_empty() || self.model.ends_with('\n'))
    }

    fn strip_head<'a>(&self, text: &'a str) -> &'a str {
        if self.committed_head.is_empty() {
            text
        } else {
            text.strip_prefix(self.committed_head.as_str()).unwrap_or(text)
        }
    }

    /// After deleting, an empty field (or one ending in . ! ?) starts a
    /// sentence again (Gboard). Only for clients that report their text.
    fn rearm_sentence_start_from_text(&mut self) {
        if !self.surrounding_supported || !self.current_word.is_empty() || self.composing {
            return;
        }
        let before = self.model.trim_end();
        self.sentence_start = before.is_empty() || before.ends_with(ends_sentence);
    }

    fn in_sync_with_client(&self) -> bool {
        self.surrounding_supported && self.in_sync
    }

    /// A space or punctuation right after the word at the cursor, as the
    /// client last reported: the text after the cursor does not change while
    /// typing before it.
    fn text_follows_word(&self) -> bool {
        self.char_after_word.is_some_and(|c| c.is_whitespace() || is_punct(c))
    }

    fn text_follows_cursor(&self) -> bool {
        self.word_after_cursor.is_empty() && self.text_follows_word()
    }

    /// LatinIME restartSuggestionsOnWordTouchedByCursor: after Backspace
    /// reaches the end of a word, that word is the word being typed again
    /// (suggestions for it; the next letter continues it).
    fn resume_word_before_cursor(&mut self) {
        // Only where the keyboard knows the text: a field that reports it.
        if !self.surrounding_supported
            || self.sensitive
            || self.composing
            || self.pending_space
            || !self.current_word.is_empty()
            || !self.word_after_cursor.is_empty()
        {
            return;
        }
        let (trailing, previous) = words_before_cursor(&self.model);
        if trailing.is_empty() {
            return;
        }
        self.resumed_word = trailing.clone();
        self.previous_before_resume = std::mem::replace(&mut self.previous_word, previous);
        self.current_word = trailing;
        self.sentence_start = false;
    }

    /// A letter typed onto a committed word: the word is deleted with
    /// delete_surrounding_text and shown again as the preedit with the next
    /// letter. Both travel on the text-input channel, so the client applies
    /// them in order. Only on a word the client has confirmed: GTK maps the
    /// deletion's bytes onto the text it last reported.
    fn recompose_current_word(&mut self) -> bool {
        if !self.in_sync_with_client() || !self.model.ends_with(&self.current_word) {
            return false;
        }
        let word = self.current_word.clone();
        let before = &self.model[..self.model.len() - word.len()];
        // A composition never starts in an empty paragraph (see
        // `committed_head`): the first letter stays committed there.
        let keep = if before.is_empty() || before.ends_with('\n') { word.chars().next().map_or(0, char::len_utf8) } else { 0 };
        let taken = &word[keep..];
        if !taken.is_empty() && !self.delete_local(taken) {
            return false;
        }
        self.committed_head = word[..keep].to_string();
        self.composing = true;
        true
    }

    /// Replaces `existing` (the text right before the cursor) with
    /// `replacement`. On text-input clients the deletion uses
    /// delete_surrounding_text, so it stays ordered with the commit;
    /// Backspace key events travel on a different channel that GTK and
    /// Firefox apply after text-input commits they have already received.
    fn replace_before_cursor(&mut self, existing: &str, replacement: &str, allow_unconfirmed: bool) -> bool {
        if existing.is_empty() {
            return false;
        }
        if self.surrounding_supported {
            let confirmed = self.in_sync_with_client() && self.model.ends_with(existing);
            // A deliberate choice (a suggestion tap) on text the client has
            // not reported back yet, but which this keyboard committed: an
            // empty commit first makes GTK read its text again, so the
            // deletion is measured on the text as it is (`delete_own_text`).
            let refreshed = !confirmed && allow_unconfirmed && self.model.ends_with(existing);
            if (confirmed || refreshed) && self.delete_own_text(existing) {
                self.commit_local(replacement);
                return true;
            }
            if !confirmed && !allow_unconfirmed {
                return false;
            }
        }
        for _ in 0..len(existing) {
            self.backspace_local();
        }
        self.commit_local(replacement);
        true
    }

    fn finalize_current_word(&mut self) {
        if self.current_word.is_empty() {
            return;
        }
        // A correction can be two words ("ofthe" -> "of the"): each is
        // learned after the one before it.
        let lower = std::mem::take(&mut self.current_word).to_lowercase();
        let mut previous = self.previous_word.clone();
        for word in lower.split(' ').filter(|word| !word.is_empty()) {
            if self.learning {
                self.lexicon.learn_word_with_context(word, &previous);
            }
            previous = word.to_string();
        }
        if !lower.trim().is_empty() {
            self.previous_word = bare_word(&previous);
        }
    }

    fn space_ends_sentence_if_pending(&mut self) {
        self.last_action_was_space = true;
        if self.sentence_punctuation_pending {
            self.sentence_start = true;
            self.sentence_punctuation_pending = false;
        }
    }

    fn hold_space(&mut self) {
        // In the preedit: a second Space can then become ". " with a plain
        // commit, no deletion needed.
        if self.set_preedit_local(" ") {
            self.pending_space = true;
        } else {
            self.commit_local(" ");
        }
    }

    fn start_sentence_after_double_space(&mut self) {
        self.last_space = -1; // no chained double space
        self.sentence_start = true;
        self.word_before_period = std::mem::take(&mut self.previous_word); // Backspace gives it back
        self.sentence_punctuation_pending = false;
        self.last_action_was_space = false;
        self.refresh_suggestions();
    }

    pub fn space(&mut self) {
        self.drop_glided_word();
        // A word Backspace reached and nothing typed on it since.
        let resumed_unchanged = !self.resumed_word.is_empty() && self.current_word == self.resumed_word && !self.composing;
        self.resumed_word.clear();
        // A Space inside a word splits it: never autocorrect the left part.
        let splitting_word = !self.word_after_cursor.is_empty() && !self.composing;
        self.word_after_cursor.clear();
        self.last_was_double_period = false;
        // Every Space press restarts the LatinIME double-space countdown.
        self.previous_space = self.last_space;
        self.last_space = self.now;
        self.auto_space_pending = false;
        if self.space_from_suggestion {
            // The suggestion already added a space. This Space confirms it
            // and counts as the user's first; only the next one makes ". ".
            self.space_from_suggestion = false;
            if !self.pending_punct.is_empty() {
                // The swapped space is confirmed: the swap is final, so a
                // later Backspace deletes that space instead of undoing it.
                let punct = std::mem::take(&mut self.pending_punct);
                self.commit_local(&punct);
                if !self.set_preedit_local(" ") {
                    self.commit_local(" ");
                    self.pending_space = false;
                }
            }
            self.last_action_was_space = true;
            self.refresh_suggestions();
            return;
        }
        if self.sensitive {
            self.commit_local(" ");
            self.current_word.clear();
            self.suggestions.clear();
            return;
        }
        if self.composing {
            let original = self.current_word.clone();
            let candidate = self.corrected(&original);
            // Never correct away the already committed first letter.
            let word = if candidate.starts_with(&self.committed_head) { candidate } else { original.clone() };
            self.composing = false;
            self.no_correction_for.clear();
            if word != original && self.set_preedit_local(&format!("{} ", self.strip_head(&word))) {
                // The correction stays revertible: Backspace right now
                // restores what was typed; any other key commits it.
                self.pending_word = word;
                self.pending_original = original;
                self.pending_space = true;
                self.current_word.clear();
            } else {
                self.current_word = word.clone();
                self.finalize_current_word();
                let rest = self.strip_head(&word).to_string();
                self.commit_local(&rest);
                self.committed_head.clear();
                self.hold_space();
            }
            self.pending_space_after_word = self.pending_space;
            self.space_ends_sentence_if_pending();
            self.refresh_suggestions();
            return;
        }
        if self.pending_space {
            let double_space = !self.pending_period
                && self.double_space_allowed_after(if self.pending_word.is_empty() { &self.model } else { &self.pending_word });
            let held = self.take_pending_text();
            if double_space {
                // Held as ". " in the preedit, so Backspace can revert it to
                // " " without deleting committed text (LatinIME
                // revertDoubleSpacePeriod).
                if !held.is_empty() {
                    self.commit_local(&held);
                }
                if self.set_preedit_local(". ") {
                    self.pending_space = true;
                    self.pending_period = true;
                } else {
                    self.commit_local(". ");
                }
                self.pending_space_after_word = false;
                self.start_sentence_after_double_space();
                return;
            }
            self.commit_local(&format!("{held} "));
            self.hold_space();
            self.pending_space_after_word = false; // consecutive spaces
            self.last_action_was_space = true;
            self.refresh_suggestions();
            return;
        }
        if self.current_word.is_empty() {
            let before_space = self.model.strip_suffix(' ').unwrap_or("").to_string();
            if self.double_space_allowed_after(&before_space) && self.replace_before_cursor(" ", ". ", false) {
                self.last_was_double_period = true;
                self.start_sentence_after_double_space();
                return;
            }
            self.commit_local(" ");
            self.space_ends_sentence_if_pending();
            self.refresh_suggestions();
            return;
        }

        if resumed_unchanged && !splitting_word && self.composition_available() {
            // The word is already in the text and was learned when it was
            // first typed: the space after it is held like after any typed
            // word, so that punctuation can still swap with it and a second
            // Space can become ". ".
            self.previous_word = bare_word(&self.current_word);
            self.current_word.clear();
            self.hold_space();
            self.pending_space_after_word = self.pending_space;
            self.space_ends_sentence_if_pending();
            self.refresh_suggestions();
            return;
        }

        if self.autocorrect && !splitting_word {
            if let Some(correction) = self.lexicon.best_correction(&self.current_word, &self.context_word()) {
                let formatted = if first_is_upper(&self.current_word) { capitalize_first(&correction) } else { correction };
                let typed = self.current_word.clone();
                // "I" typed, "I" suggested: nothing to replace.
                if formatted != typed && self.replace_before_cursor(&typed, &formatted, false) {
                    self.remember_correction(&typed, &formatted);
                    self.current_word = formatted;
                }
            }
        }

        self.finalize_current_word();
        self.commit_local(" ");
        self.space_ends_sentence_if_pending();
        self.refresh_suggestions();
    }

    fn after_backspace(&mut self) {
        self.last_action_was_space = false;
        self.rearm_sentence_start_from_text();
        self.resume_word_before_cursor();
        self.refresh_suggestions();
    }

    /// The autocorrection held with its space is undone: back to exactly
    /// what was typed, still composing, and not corrected again. Undoing a
    /// correction is an explicit "this is my word" (Gboard).
    fn revert_pending_correction(&mut self) {
        let original = std::mem::take(&mut self.pending_original);
        self.pending_word.clear();
        self.pending_space = false;
        self.no_correction_for = original.clone();
        self.lexicon.promote_word(&original);
        self.current_word = original;
        self.composing = true;
    }

    pub fn backspace(&mut self) {
        if self.glided_word_is_last() {
            self.erase_glided_word();
            return;
        }
        self.drop_glided_word();
        self.auto_space_pending = false;
        self.space_from_suggestion = false;
        if self.pending_space && !self.pending_punct.is_empty() {
            // LatinIME revertSwapPunctuation: back to the typed order; the
            // commit replaces the held ", ".
            let undone = format!(" {}", std::mem::take(&mut self.pending_punct));
            self.pending_space = false;
            self.commit_local(&undone);
            self.last_action_was_space = false;
            self.refresh_suggestions();
            return;
        }
        if self.pending_space && self.pending_period {
            // LatinIME: Backspace right after a double-space period gives a
            // single space, and the next word is not capitalised.
            self.pending_period = false;
            self.set_preedit_local(" ");
            self.pending_space_after_word = false;
            self.sentence_start = false;
            self.previous_word = self.word_before_period.clone(); // the sentence goes on
            self.last_action_was_space = false;
            self.refresh_suggestions();
            return;
        }
        if self.last_was_double_period {
            self.last_was_double_period = false;
            if self.replace_before_cursor(". ", " ", false) {
                self.sentence_start = false;
                self.previous_word = self.word_before_period.clone();
                self.last_action_was_space = false;
                self.refresh_suggestions();
                return;
            }
        }
        if self.pending_space && !self.pending_word.is_empty() {
            self.revert_pending_correction();
            let rest = self.strip_head(&self.current_word).to_string();
            self.set_preedit_local(&rest);
            self.last_action_was_space = false;
            self.rearm_sentence_start_from_text();
            self.refresh_suggestions();
            return;
        }
        if self.pending_space {
            self.pending_space = false;
            self.set_preedit_local("");
            self.after_backspace();
            return;
        }
        if self.composing && len(&self.current_word) > len(&self.committed_head) {
            self.current_word.pop();
            let rest = self.strip_head(&self.current_word).to_string();
            self.set_preedit_local(&rest);
            if self.current_word.is_empty() {
                self.composing = false;
            }
            self.rearm_sentence_start_from_text();
            self.resume_word_before_cursor();
            self.refresh_suggestions();
            return;
        }
        if self.composing && !self.committed_head.is_empty() {
            self.composing = false; // only the committed head is left
            self.committed_head.clear();
        }
        self.backspace_local();
        if self.sensitive {
            self.current_word.clear();
            self.suggestions.clear();
            return;
        }
        if self.current_word.is_empty() {
            self.previous_word.clear();
            self.sentence_punctuation_pending = false;
        } else {
            let resumed = self.current_word == self.resumed_word;
            self.current_word.pop();
            self.resumed_word = if resumed { self.current_word.clone() } else { String::new() };
        }
        self.after_backspace();
    }

    /// Backspace held: several characters in one go.
    pub fn backspace_repeated(&mut self, count: usize) {
        self.drop_glided_word();
        self.space_from_suggestion = false;
        let mut left = count.clamp(1, 32);
        if self.pending_space {
            if !self.pending_word.is_empty() {
                self.revert_pending_correction(); // then keep deleting
            }
            self.pending_space = false;
            let shown = if self.composing { self.strip_head(&self.current_word).to_string() } else { String::new() };
            self.set_preedit_local(&shown);
            left -= 1;
        }
        if self.composing && left > 0 {
            let from_preedit = left.min(len(&self.current_word) - len(&self.committed_head));
            chop(&mut self.current_word, from_preedit);
            let rest = self.strip_head(&self.current_word).to_string();
            self.set_preedit_local(&rest);
            left -= from_preedit;
            if self.current_word.is_empty() {
                self.composing = false;
            }
            if left > 0 && !self.committed_head.is_empty() {
                self.composing = false; // on into the committed head
                self.committed_head.clear();
            }
            if left == 0 {
                self.after_backspace();
                return;
            }
        }
        for _ in 0..left {
            self.backspace_local();
        }
        if self.sensitive {
            self.current_word.clear();
            self.suggestions.clear();
            return;
        }
        if self.current_word.is_empty() {
            self.previous_word.clear();
            self.sentence_punctuation_pending = false;
        } else {
            let resumed = self.current_word == self.resumed_word;
            let remove = left.min(len(&self.current_word));
            chop(&mut self.current_word, remove);
            self.resumed_word = if resumed { self.current_word.clone() } else { String::new() };
            if remove < left {
                self.previous_word.clear();
            }
        }
        self.after_backspace();
    }

    pub fn enter(&mut self) {
        self.drop_glided_word();
        self.resumed_word.clear();
        self.word_after_cursor.clear();
        self.last_was_double_period = false;
        self.auto_space_pending = false;
        self.space_from_suggestion = false;
        if self.pending_space {
            let held = self.take_pending_text();
            if held.is_empty() {
                self.set_preedit_local("");
            } else {
                self.commit_local(&held); // the corrected word, no trailing space
            }
        }
        // Commit before the Return key: GTK applies text-input commits
        // before queued key events, so this order can never be inverted.
        if self.composing {
            self.commit_composition();
        }
        self.finalize_current_word();
        self.last_local_op = self.now;
        self.out.push(Op::Key(Key::Return));
        self.model = tail(&format!("{}\n", self.model));
        self.record_local_state();
        self.sentence_start = true;
        self.previous_word.clear();
        self.sentence_punctuation_pending = false;
        self.last_action_was_space = false;
        self.refresh_suggestions();
    }

    /// A word (or phrase) tapped in the strip.
    pub fn choose_suggestion(&mut self, word: &str) {
        if word.is_empty() || self.sensitive {
            return;
        }
        if self.glide_alternatives_shown() && self.glide_alternatives.iter().any(|reading| reading == word) {
            self.replace_glided_word(word);
            return;
        }
        self.drop_glided_word();
        self.resumed_word.clear();
        let selected = if first_is_upper(&self.current_word) { capitalize_first(word) } else { self.format_for_sentence(word) };

        let composed = self.composing;
        if self.pending_space {
            let held = self.take_pending_text();
            self.commit_local(&format!("{held} "));
        }
        if self.composing {
            self.composing = false;
            let head = std::mem::take(&mut self.committed_head);
            if !head.is_empty() && !selected.starts_with(&head) {
                // The choice changes the first letter, which is already
                // committed (see `committed_head`): end the preedit with an
                // empty commit (which also makes GTK read the text again),
                // then replace the letter on the same channel.
                self.commit_local("");
                if !self.delete_local(&head) {
                    for _ in 0..len(&head) {
                        self.backspace_local();
                    }
                }
                self.commit_local(&selected);
            } else {
                // Replaces the preedit atomically.
                self.commit_local(selected.strip_prefix(head.as_str()).unwrap_or(&selected));
            }
        } else if !self.current_word.is_empty() && !self.word_after_cursor.is_empty() {
            // The cursor is inside a word: replace all of it, or nothing.
            if !self.replace_word_around_cursor(&selected) {
                self.refresh_suggestions();
                return;
            }
            let followed = self.text_follows_word();
            if !self.recorrection_original.is_empty() && selected == self.recorrection_original {
                self.lexicon.promote_word(&selected);
            }
            self.word_after_cursor.clear();
            self.current_word = selected;
            self.finalize_current_word();
            if !followed {
                self.commit_local(" ");
            }
            self.space_from_suggestion = !followed;
            self.last_action_was_space = false;
            self.sentence_start = false;
            self.refresh_suggestions();
            return;
        } else if !self.current_word.is_empty() {
            // A deliberate tap: key events if the client has not confirmed
            // the word yet, rather than ignoring the user's choice.
            let restoring = !self.recorrection_original.is_empty() && selected == self.recorrection_original;
            let existing = self.current_word.clone();
            self.replace_before_cursor(&existing, &selected, true);
            if restoring {
                self.lexicon.promote_word(&selected); // the user insists on it
                if let Some(at) = self.recent_corrections.iter().position(|(_, typed)| *typed == selected) {
                    self.recent_corrections.remove(at);
                }
            }
        } else {
            self.commit_local(&selected);
        }
        self.current_word = selected;
        self.finalize_current_word();
        // In the middle of the text, before a space or punctuation, the
        // word gets no space of its own: it would stay behind as a second
        // space.
        let followed = self.text_follows_cursor();
        self.space_committed_after_suggestion = false;
        if followed {
            self.pending_space = false;
        } else if !(composed || self.composition_available()) || !self.set_preedit_local(" ") {
            self.commit_local(" ");
            self.space_committed_after_suggestion = true;
        } else {
            self.pending_space = true;
        }
        self.pending_space_after_word = self.pending_space;
        self.space_from_suggestion = !followed;
        self.last_action_was_space = false;
        self.sentence_start = false;
        self.refresh_suggestions();
    }

    fn refresh_suggestions(&mut self) {
        self.refresh_word_suggestions();
        self.refresh_phrase_suggestion();
    }

    fn refresh_phrase_suggestion(&mut self) {
        self.phrase_suggestion.clear();
        if self.sensitive || !self.suggestions_enabled || !self.phrase_suggestions || self.glide_alternatives_shown() {
            return;
        }
        if self.layout_suggestion.is_some() || !self.recorrection_original.is_empty() {
            return;
        }
        if !self.current_word.is_empty() {
            // Not inside a word: the phrase would be glued to its rest.
            if !self.composing && !self.word_after_cursor.is_empty() {
                return;
            }
            let all_caps = len(&self.current_word) >= 2
                && self.current_word.to_uppercase() == self.current_word
                && self.current_word.to_lowercase() != self.current_word;
            for candidate in &self.suggestions {
                if !candidate.chars().next().is_some_and(char::is_alphabetic)
                    || candidate.contains(' ')
                    || !starts_with_ignoring_case(candidate, &self.committed_head)
                {
                    continue;
                }
                let rest = self.lexicon.phrase_after(candidate, 3);
                if rest.is_empty() {
                    continue;
                }
                let continuation = if all_caps { rest.join(" ").to_uppercase() } else { rest.join(" ") };
                self.phrase_suggestion = format!("{candidate} {continuation}");
                return;
            }
            return;
        }
        // After a Space: only a habit of two words or more (one word is what
        // the next-word suggestions already show), and not across a sentence.
        if !self.next_word_suggestions || self.sentence_start {
            return;
        }
        let rest = self.lexicon.phrase_after(&self.context_word(), 3);
        if rest.len() >= 2 {
            self.phrase_suggestion = rest.join(" ");
        }
    }

    /// Long-press on the phrase chip: the pairs in it are forgotten.
    pub fn forget_phrase(&mut self, phrase: &str) {
        let mut words: Vec<String> = phrase.split_whitespace().map(str::to_string).collect();
        // After a Space the phrase starts with the word after the context.
        if self.current_word.is_empty() && !self.context_word().is_empty() {
            words.insert(0, self.context_word());
        }
        for pair in words.windows(2) {
            self.lexicon.forget_pair(&pair[0], &pair[1]);
        }
        self.refresh_suggestions();
    }

    /// Long-press on a suggestion: it is not offered again (Gboard).
    pub fn forget_word(&mut self, word: &str) {
        self.lexicon.forget_word(word);
        self.refresh_suggestions();
    }

    /// The personal dictionary gets a word ("Add to dictionary").
    pub fn add_user_word(&mut self, word: &str) -> bool {
        let added = self.lexicon.add_user_word(word);
        self.refresh_suggestions();
        added
    }

    fn refresh_word_suggestions(&mut self) {
        if self.current_word.is_empty() && self.pending_word.is_empty() {
            self.committed_head.clear();
        }
        // Touch offsets follow the word: shorter after Backspace, empty for
        // a new one.
        self.touch_offsets.truncate(len(&self.current_word));
        self.lexicon.set_touch_offsets(&self.touch_offsets);
        self.layout_suggestion = None;
        // What Space would insert instead of the typed word (shown
        // highlighted in the middle of the strip, as Gboard does).
        self.autocorrect_target.clear();
        if !self.sensitive
            && self.autocorrect
            && !self.current_word.is_empty()
            && self.word_after_cursor.is_empty()
            && (self.no_correction_for.is_empty() || !same_word(&self.current_word, &self.no_correction_for))
        {
            if let Some(mut target) = self.lexicon.correction_preview(&self.current_word, &self.context_word()) {
                if first_is_upper(&self.current_word) {
                    target = capitalize_first(&target);
                }
                if starts_with_ignoring_case(&target, &self.committed_head) && target != self.current_word {
                    self.autocorrect_target = target;
                }
            }
        }
        if self.sensitive || !self.suggestions_enabled {
            self.suggestions.clear();
            return;
        }
        if self.current_word.is_empty() {
            self.suggestions = if self.glide_alternatives_shown() {
                self.glide_alternatives.iter().take(3).cloned().collect()
            } else if self.next_word_suggestions {
                self.lexicon.next_words(&self.context_word(), 3)
            } else {
                Vec::new()
            };
            return;
        }
        let mid_word = !self.composing && !self.word_after_cursor.is_empty();
        let whole_word = if mid_word { format!("{}{}", self.current_word, self.word_after_cursor) } else { self.current_word.clone() };
        self.suggestions = self.lexicon.suggestions(&whole_word, &self.context_word(), 3);
        // Letters that can still become a word are not "unknown"; otherwise
        // cheap lists first and Hunspell (slow on invalid long words) last.
        let still_a_prefix = self.suggestions.iter().any(|s| len(s) > len(&whole_word) && starts_with_ignoring_case(s, &whole_word));
        self.current_word_known = still_a_prefix
            || self.lexicon.has_word_cheaply(&self.current_word)
            || self.lexicon.known_in_companion_language(&self.current_word)
            || self.lexicon.has_word(&self.current_word);
        self.recorrection_original.clear();
        // Typed with the wrong layout ("ghbdtn" -> "привет")? Offer the word
        // of the language whose keys were meant; checked only for unknown
        // words, and not while the letters may still become a word of this
        // language ("cer" -> "certain"): measured on the real lists, this
        // rule and the offensive-word filter remove every false reading of
        // 6671 English prefixes.
        if len(&whole_word) >= 3 && !still_a_prefix {
            for (language, map) in &self.foreign_layouts {
                let mapped: Option<String> =
                    whole_word.chars().map(|c| c.to_lowercase().next().and_then(|c| map.get(&c)).copied()).collect();
                // Cheap lookup first; the validity check only for a real hit.
                let Some(mut mapped) = mapped.filter(|mapped| self.lexicon.known_in_language(language, mapped)) else { continue };
                if if mid_word { self.lexicon.has_word(&whole_word) } else { self.current_word_known } {
                    break;
                }
                if first_is_upper(&whole_word) {
                    mapped = capitalize_first(&mapped);
                }
                self.suggestions.retain(|s| *s != mapped);
                self.suggestions.insert(0, mapped.clone());
                self.suggestions.truncate(3);
                self.layout_suggestion = Some((mapped, language.clone()));
                break;
            }
        }
        if !self.composing {
            // Gboard: the cursor back on an autocorrected word offers what
            // was typed.
            if let Some((_, typed)) = self.recent_corrections.iter().find(|(corrected, _)| same_word(corrected, &whole_word)) {
                self.recorrection_original = typed.clone();
                self.suggestions.retain(|s| s != typed);
                self.suggestions.insert(0, typed.clone());
                self.suggestions.truncate(3);
            }
        }
        let head = self.committed_head.clone();
        self.suggestions.retain(|s| starts_with_ignoring_case(s, &head));
        // Gboard: suggestions follow the case of what was typed ("Hel" ->
        // "Hello", "HEL" -> "HELLO"); words with their own casing ("iPhone")
        // are left alone.
        let all_caps = len(&self.current_word) >= 2
            && self.current_word.to_uppercase() == self.current_word
            && self.current_word.to_lowercase() != self.current_word;
        let capital = first_is_upper(&self.current_word) || self.sentence_start;
        for item in &mut self.suggestions {
            if item.to_lowercase() != *item {
                continue;
            }
            if all_caps {
                *item = item.to_uppercase();
            } else if capital {
                *item = capitalize_first(item);
            }
        }
    }

    /// Pastes text as it is (the clipboard): the word being typed stays, and
    /// nothing is known about the text after it, as in the Qt version.
    pub fn paste(&mut self, text: &str) {
        self.commit_composition();
        self.reset_composition();
        if !text.is_empty() {
            self.out.push(Op::Commit(text.to_string()));
        }
    }

    /// A key of the text-editing panel (arrows, Delete): the word being
    /// typed is committed first, and nothing is known of the text after.
    pub fn edit_key(&mut self, key: Key) {
        self.commit_composition();
        self.reset_composition();
        self.out.push(Op::Key(key));
    }

    /// A shortcut (Ctrl+C, Shift+Left, …), after the word being typed.
    pub fn chord(&mut self, chord: Chord) {
        self.commit_composition();
        self.reset_composition();
        self.out.push(Op::Chord(chord));
    }

    /// The field changed or was reset by the compositor: whatever was held
    /// in the preedit is dropped, nothing is known about the text.
    pub fn reset_composition(&mut self) {
        self.drop_glided_word();
        self.resumed_word.clear();
        self.word_after_cursor.clear();
        self.char_after_word = None;
        self.space_from_suggestion = false;
        self.pending_word.clear();
        self.pending_original.clear();
        self.composing = false;
        self.pending_space = false;
        self.current_word.clear();
        self.previous_word.clear();
        self.suggestions.clear();
        self.glide_trace.clear();
        self.sentence_start = true;
        self.last_action_was_space = false;
        self.sentence_punctuation_pending = false;
        self.forget_text_state();
        self.lexicon.flush_learning();
        self.refresh_suggestions();
    }

    /// A new text field.
    pub fn reset_input_context(&mut self) {
        self.surrounding_supported = false;
        self.preedit_rejected = false;
        self.auto_capitalization_allowed = true;
        self.reset_composition();
    }

    /// Called when the text input is switched off. If a word was still being
    /// composed, KWin did not commit it (it does on a touch or focus change,
    /// and resets us first), so the client may throw it away: GTK 3 does
    /// when Firefox switches its text input off and on again. The first
    /// letter typed after the next activation (within a short time) puts it
    /// back as a preedit when the client did not keep it.
    pub fn remember_composition_before_deactivation(&mut self) {
        self.lost_word.clear();
        self.lost_head.clear();
        if self.sensitive || !self.composing || self.current_word.is_empty() {
            return;
        }
        self.lost_word = self.current_word.clone();
        self.lost_head = self.committed_head.clone();
        self.lost_at = self.now;
    }

    /// A password or the like: nothing is composed, suggested or learned.
    pub fn set_sensitive(&mut self, sensitive: bool) {
        if self.sensitive != sensitive {
            self.sensitive = sensitive;
            self.reset_composition();
        }
    }

    /// The application's text and the cursor in it (byte offsets, as
    /// `surrounding_text` gives them). True when the engine took it over:
    /// the user moved the cursor or the application changed the text.
    pub fn sync_surrounding(&mut self, text: &str, cursor: usize, anchor: usize) -> bool {
        self.surrounding_supported = true;
        if self.sensitive {
            return false;
        }
        let mut bounded = cursor.min(text.len());
        while !text.is_char_boundary(bounded) {
            bounded -= 1;
        }
        let before = tail(&text[..bounded]);

        // The keyboard owns the composition. Echo contents are unreliable
        // (lagging caches, placeholder characters in empty editors), and
        // abandoning a live preedit loses text; external changes end a
        // composition through a reset (observed on the device when the user
        // clicks elsewhere or switches windows).
        if self.composing() {
            return false;
        }

        if cursor == anchor {
            // Any state this keyboard produced recently (including states
            // with its preedit) is an echo. Clients such as Firefox answer
            // from a lagging cache, so stale echoes of older states are
            // normal and must never be mistaken for user edits.
            if let Some(i) = self.history.iter().rposition(|state| same_text_state(state, &before)) {
                self.in_sync = i == self.history.len() - 1 && same_text_state(&self.model, &before);
                return false;
            }
        }

        if self.now - self.last_local_op < SETTLE_MS {
            self.in_sync = false; // unknown, but self-caused
            return false;
        }

        // A state the keyboard never produced, at human speed: the cursor
        // moved, a selection, or the application changed the text. The
        // client is the source of truth.
        self.drop_glided_word();
        self.resumed_word.clear();
        self.space_from_suggestion = false;
        self.pending_word.clear();
        self.pending_original.clear();
        self.history = vec![before.clone()];
        self.model = before.clone();
        self.in_sync = true;

        let (mut trailing, mut previous, mut sentence_start) = (String::new(), String::new(), false);
        let (mut after_word, mut char_after) = (String::new(), None);
        if cursor == anchor {
            (trailing, previous) = words_before_cursor(&before);
            let trimmed = before.trim();
            sentence_start = trimmed.is_empty() || (trailing.is_empty() && trimmed.ends_with(ends_sentence));
            let mut after = text[bounded..].chars().take(64);
            char_after = after.by_ref().find(|c| {
                if c.is_alphabetic() {
                    after_word.push(*c);
                }
                !c.is_alphabetic()
            });
        }
        let after_changed = after_word != self.word_after_cursor;
        self.word_after_cursor = after_word;
        self.char_after_word = char_after;
        if !after_changed && self.current_word == trailing && self.previous_word == previous && self.sentence_start == sentence_start {
            return false;
        }
        self.current_word = trailing;
        self.previous_word = previous;
        self.sentence_start = sentence_start;
        self.last_action_was_space = false;
        self.refresh_suggestions();
        true
    }

    pub fn clear_learning(&mut self) {
        self.lexicon.clear_learning();
        self.refresh_suggestions();
    }

    /// What was learned is on disk when this returns (before the program ends).
    pub fn save_learning(&mut self) {
        self.lexicon.flush_learning();
        self.lexicon.wait_for_learning_writes();
    }

    /// The letters of the layout's three rows (for corrections by key distance).
    pub fn set_keyboard_rows(&mut self, rows: &[&str]) {
        self.lexicon.set_keyboard_rows(rows);
    }

    /// The other enabled languages of the same script: their words are not
    /// corrected away.
    pub fn set_companion_languages(&mut self, codes: &[&str]) {
        self.lexicon.set_companion_languages(codes);
    }

    /// The enabled languages of another script, each with this layout's
    /// letter -> that layout's letter on the same key.
    pub fn set_foreign_layouts(&mut self, layouts: Vec<(String, HashMap<char, char>)>) {
        self.foreign_layouts = layouts;
    }

    /// The suggestion that reads the word in another layout, and the
    /// language to switch to when it is taken.
    pub fn layout_suggestion(&self) -> Option<(&str, &str)> {
        self.layout_suggestion.as_ref().map(|(word, language)| (word.as_str(), language.as_str()))
    }

    /// A glide starts on this key. The word being typed is committed only
    /// once the glide gives a word: a tap that rolled into a short stroke
    /// goes on typing it.
    pub fn begin_glide(&mut self, key: char) {
        self.drop_glided_word();
        self.glide_trace.clear();
        self.glide_through(key);
    }

    pub fn glide_through(&mut self, key: char) {
        let key = key.to_lowercase().next().unwrap_or(key);
        if !self.sensitive && self.glide_trace.last() != Some(&key) {
            self.glide_trace.push(key);
        }
    }

    /// LatinIME InputLogic.onStartBatchInput: a gesture right after a word,
    /// a digit or punctuation that is usually followed by a space starts
    /// with a space ("phantom space"), and it never replaces the word the
    /// cursor touches.
    fn prepare_text_for_glided_word(&mut self) {
        if self.pending_space {
            return; // the held space goes out first
        }
        if !self.current_word.is_empty() {
            // A word typed on without composition, or one the cursor was put
            // next to; it was learned when it was typed.
            if self.word_after_cursor.is_empty() {
                self.previous_word = bare_word(&self.current_word);
            }
            self.current_word.clear();
            self.word_after_cursor.clear();
            self.resumed_word.clear();
        }
        // Character.isLetterOrDigit, LatinIME's symbols_followed_by_space
        // and the ellipsis.
        if self.model.chars().last().is_some_and(|last| last.is_alphanumeric() || ".,;:!?)]}&\u{2026}".contains(last)) {
            self.commit_local(" ");
        }
    }

    fn drop_glided_word(&mut self) {
        self.glide_alternatives.clear();
        self.glided_word.clear();
    }

    /// The strip shows the other readings of the glide just made.
    fn glide_alternatives_shown(&self) -> bool {
        !self.glide_alternatives.is_empty() && self.glided_word_is_last()
    }

    /// The user picked another reading of the glide.
    fn replace_glided_word(&mut self, word: &str) {
        let glided = self.glided_word.clone();
        self.glide_alternatives.clear();
        if self.learning {
            self.lexicon.unlearn_word_with_context(&glided, &self.word_before_glide);
        }
        // Nothing happened since the glide (any input, a client reset or an
        // external edit drops the alternatives), so the text before the
        // cursor is exactly what was committed: delete it on the text
        // channel, which stays ordered with the commit (Backspace key
        // events would not).
        let held = self.pending_space;
        let space = if self.space_committed_after_suggestion { " " } else { "" };
        let committed = format!("{glided}{space}");
        if held {
            self.pending_space = false;
            self.set_preedit_local("");
        }
        if !self.delete_own_text(&committed) {
            for _ in 0..len(&committed) {
                self.backspace_local(); // no text channel: keys only
            }
        }
        self.commit_local(&format!("{word}{space}"));
        if held {
            if self.set_preedit_local(" ") {
                self.pending_space = true;
            } else {
                self.commit_local(" ");
                self.space_committed_after_suggestion = true;
            }
        }
        self.pending_space_after_word = self.pending_space;
        self.space_from_suggestion = held || !space.is_empty();
        self.previous_word = self.word_before_glide.clone();
        self.current_word = word.to_string();
        self.finalize_current_word();
        self.glided_word = word.to_string();
        self.refresh_suggestions();
    }

    /// The glide ended, and this was the finger's path (in the coordinates
    /// of `key_centres`). The best reading is typed like a tapped
    /// suggestion; the others are offered in the strip. Without a reading
    /// near the path, the keys the finger passed decide (`end_glide`).
    pub fn end_glide_path(
        &mut self,
        path: &[Point],
        key_centres: &HashMap<char, Point>,
        key_width: f64,
        case: GlideCase,
    ) -> Option<String> {
        if self.sensitive {
            self.glide_trace.clear();
            return None;
        }
        // A word still being typed, or the one the cursor is at the end of,
        // ends where the glide begins.
        let context = if !self.current_word.is_empty() && (self.composing || self.word_after_cursor.is_empty()) {
            bare_word(&self.current_word)
        } else {
            self.context_word()
        };
        let readings = self.lexicon.decode_glide_path(path, key_centres, key_width, &context, 4);
        let Some(best) = readings.first() else { return self.end_glide() };
        self.glide_trace.clear();
        self.commit_composition();
        self.prepare_text_for_glided_word();
        let before = self.context_word();
        let in_case = |word: &str| match case {
            GlideCase::AllCaps => word.to_uppercase(),
            GlideCase::Capitalized => capitalize_first(word),
            GlideCase::Auto => word.to_string(),
        };
        let formatted = if case == GlideCase::Auto { self.format_for_sentence(best) } else { in_case(best) };
        self.choose_suggestion(&formatted);
        self.glided_word = formatted.clone();
        self.word_before_glide = before;
        // The same case as the glided word ("To" -> "Too").
        let capital = first_is_upper(&formatted);
        let others = readings[1..].iter().map(|reading| if capital { capitalize_first(&in_case(reading)) } else { in_case(reading) });
        self.glide_alternatives = others.filter(|shown| *shown != formatted).collect();
        self.refresh_suggestions();
        Some(formatted)
    }

    /// The last thing that happened was a glide (nothing typed since).
    fn glided_word_is_last(&self) -> bool {
        !self.glided_word.is_empty()
            && self.current_word.is_empty()
            && !self.composing
            && self.previous_word == self.glided_word.to_lowercase()
    }

    /// Gboard: one Backspace right after a glide erases the whole word (with
    /// the space added after it); nothing happened since, so the text before
    /// the cursor is exactly what the glide committed.
    fn erase_glided_word(&mut self) {
        let glided = std::mem::take(&mut self.glided_word);
        if self.learning {
            self.lexicon.unlearn_word_with_context(&glided, &self.word_before_glide);
        }
        let committed = if self.space_committed_after_suggestion { format!("{glided} ") } else { glided };
        if self.pending_space {
            self.pending_space = false;
            self.set_preedit_local("");
        }
        if !self.delete_own_text(&committed) {
            for _ in 0..len(&committed) {
                self.backspace_local();
            }
        }
        self.previous_word = self.word_before_glide.clone();
        self.pending_space_after_word = false;
        self.space_from_suggestion = false;
        self.last_action_was_space = false;
        self.rearm_sentence_start_from_text();
        self.refresh_suggestions();
    }

    /// The glide ended: the word it meant, typed like a tapped suggestion
    /// (the automatic space is held, so a Space confirms it instead of
    /// making ". "). None when the keys give no word.
    pub fn end_glide(&mut self) -> Option<String> {
        let trace = std::mem::take(&mut self.glide_trace);
        if self.sensitive {
            return None;
        }
        // A word still being typed, or the one the cursor is at the end of,
        // ends where the glide begins.
        let context = if !self.current_word.is_empty() && (self.composing || self.word_after_cursor.is_empty()) {
            bare_word(&self.current_word)
        } else {
            self.context_word()
        };
        let decoded = self.lexicon.decode_glide(&trace, &context)?;
        self.commit_composition();
        self.prepare_text_for_glided_word();
        let formatted = self.format_for_sentence(&decoded);
        let before = self.context_word();
        self.choose_suggestion(&formatted);
        self.glided_word = formatted.clone(); // one Backspace erases it
        self.word_before_glide = before;
        Some(formatted)
    }
}
