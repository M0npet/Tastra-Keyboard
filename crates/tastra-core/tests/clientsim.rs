// SPDX-License-Identifier: GPL-3.0-or-later

//! The typing engine against a modelled text field of a GTK 3 application
//! (or Firefox) behind KWin: what the user finally sees in the field. Port of
//! `tests/textinputclient.h` and `tests/tst_clientsim.cpp`.
//!
//! The model follows the sources (read 2026-10-08):
//! - KWin src/inputmethod.cpp: commit_string becomes text-input-v3
//!   preedit_string("") + commit_string + done; preedit_string becomes
//!   preedit_string + done; delete_surrounding_text becomes
//!   delete_surrounding_text + done; a keysym becomes a key on wl_keyboard.
//! - GTK 3 modules/input/imwayland.c: at done, the pending deletion, commit
//!   and preedit are applied in that order, and the surrounding text is read
//!   from the widget and sent back. A deletion arrives in bytes and is turned
//!   into characters with the surrounding text GTK has; a deletion longer
//!   than the text GTK has before its cursor would read before that text.
//! - GDK queues key events and handles them after the Wayland events read in
//!   the same dispatch, so text-input events sent after a key are applied
//!   before it when both arrive together.
//! - Firefox (widget/gtk/IMContextWrapper.cpp) answers GTK from a content
//!   cache that lags behind the page: `Echo::Lagging` sends back the text as
//!   it was before the last batch.
//!
//! Not ported yet (they need the glide decoder for paths and the voice
//! command parser): aGlidedWordCanBeSwappedAndErased,
//! voiceEditsChangeTheTextBeforeTheCursor.

mod common;

use tastra_core::engine::{Engine, GlideCase, Key, Op};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Echo {
    /// GTK 3: the text as it is.
    Current,
    /// Firefox: the text as it was before the last batch.
    Lagging,
}

const ECHOES: [Echo; 2] = [Echo::Current, Echo::Lagging];

#[derive(Clone, Default)]
struct Snapshot {
    text: Vec<char>,
    cursor: usize,
}

impl Snapshot {
    fn string(&self) -> String {
        self.text.iter().collect()
    }

    fn cursor_bytes(&self) -> usize {
        self.text[..self.cursor].iter().map(|c| c.len_utf8()).sum()
    }
}

/// One keyboard and one field; the engine's clock is the session's.
struct Session {
    engine: Engine,
    echo: Echo,
    field: Snapshot,
    preedit: String,
    /// A deletion GTK could not map onto the text it has (it would read
    /// memory before that text) or that the widget refused.
    bad_deletes: u32,
    cache: Snapshot,
    gtk_surrounding: Snapshot,
}

impl Session {
    fn new(echo: Echo) -> Session {
        Session::with_engine(echo, Engine::default())
    }

    fn with_engine(echo: Echo, mut engine: Engine) -> Session {
        engine.now = 100_000;
        let (field, cache, gtk_surrounding) = Default::default();
        let mut session = Session { engine, echo, field, preedit: String::new(), bad_deletes: 0, cache, gtk_surrounding };
        // A field that reports its text, as text-input-v3 clients do.
        session.set_text("");
        session
    }

    fn insert(&mut self, value: &str) {
        let at = self.field.cursor;
        self.field.text.splice(at..at, value.chars());
        self.field.cursor += value.chars().count();
    }

    fn apply_delete(&mut self, before: usize, after: usize) {
        // GTK: bytes -> characters over the surrounding text it has.
        let known = self.gtk_surrounding.string().into_bytes();
        let known_cursor = self.gtk_surrounding.cursor_bytes();
        if before > known_cursor || known_cursor + after > known.len() {
            self.bad_deletes += 1;
            return;
        }
        let chars = |bytes: &[u8]| String::from_utf8_lossy(bytes).chars().count();
        let (before, after) = (chars(&known[known_cursor - before..known_cursor]), chars(&known[known_cursor..known_cursor + after]));
        // The widget deletes around its own cursor.
        if before > self.field.cursor || self.field.cursor + after > self.field.text.len() {
            self.bad_deletes += 1;
            return;
        }
        self.field.text.drain(self.field.cursor - before..self.field.cursor + after);
        self.field.cursor -= before;
    }

    fn apply_key(&mut self, key: Key) {
        match key {
            Key::Backspace if self.field.cursor > 0 => {
                self.field.cursor -= 1;
                self.field.text.remove(self.field.cursor);
            }
            Key::Backspace => {}
            Key::Return => self.insert("\n"),
            Key::Delete if self.field.cursor < self.field.text.len() => {
                self.field.text.remove(self.field.cursor);
            }
            Key::Left => self.field.cursor = self.field.cursor.saturating_sub(1),
            Key::Right => self.field.cursor = (self.field.cursor + 1).min(self.field.text.len()),
            Key::Home | Key::Up => self.field.cursor = 0,
            Key::End | Key::Down => self.field.cursor = self.field.text.len(),
            Key::Delete => {}
        }
    }

    /// Hands everything the keyboard sent since the last call to the client
    /// as one batch, then lets the keyboard see the client's answers (unless
    /// they are still on their way: `answer` false).
    fn deliver_with(&mut self, answer: bool) {
        let mut echoes = Vec::new();
        let mut keys = Vec::new();
        for op in self.engine.take_ops() {
            // done: GTK applies the request; when something changed (any
            // commit, even an empty one, a different preedit, a deletion) it
            // asks the widget for its text and sends that back.
            let mut changed = true;
            match op {
                // No shortcuts in this simulation.
                Op::Chord(_) => continue,
                Op::Key(key) => {
                    keys.push(key); // GDK handles these later
                    continue;
                }
                Op::Delete { before, after } => self.apply_delete(before, after),
                Op::Commit(text) => {
                    self.preedit.clear();
                    self.insert(&text);
                }
                Op::Preedit(text) => {
                    changed = self.preedit != text;
                    self.preedit = text;
                }
            }
            if changed {
                self.gtk_surrounding = if self.echo == Echo::Lagging { self.cache.clone() } else { self.field.clone() };
                echoes.push(self.gtk_surrounding.clone());
            }
        }
        // A GTK widget resets its input context around edits made by keys
        // (gtk_im_context_reset -> notify_im_change): approximated as one
        // answer after them. Firefox answers from its cache: nothing new.
        let any_keys = !keys.is_empty();
        for key in keys {
            self.apply_key(key);
        }
        if any_keys && self.echo == Echo::Current {
            self.gtk_surrounding = self.field.clone();
            echoes.push(self.field.clone());
        }
        // The page catches up after the batch (Firefox's content cache).
        self.cache = self.field.clone();
        if answer {
            for echo in echoes {
                self.engine.now += 5;
                self.engine.sync_surrounding(&echo.string(), echo.cursor_bytes(), echo.cursor_bytes());
            }
        }
    }

    fn deliver(&mut self) {
        self.deliver_with(true);
    }

    /// The user puts the cursor somewhere (a tap in the text): KWin first
    /// commits the text of the keyboard's last preedit itself and resets the
    /// keyboard (InputMethod::commitPendingText on the touch), then the
    /// client reports the new cursor at human speed. `position` counts in
    /// the text after that commit.
    fn place_cursor(&mut self, position: usize) {
        if !self.preedit.is_empty() {
            let preedit = std::mem::take(&mut self.preedit);
            self.insert(&preedit);
            self.engine.reset_composition();
        }
        self.field.cursor = position.min(self.field.text.len());
        self.cache = self.field.clone();
        self.gtk_surrounding = self.field.clone();
        self.engine.now += 1000;
        self.engine.sync_surrounding(&self.field.string(), self.field.cursor_bytes(), self.field.cursor_bytes());
    }

    fn set_text(&mut self, value: &str) {
        self.preedit.clear();
        self.field.text = value.chars().collect();
        self.place_cursor(usize::MAX);
    }

    fn tap_at_end(&mut self) {
        self.place_cursor(usize::MAX);
    }

    fn visible(&self) -> String {
        let (before, after) = self.field.text.split_at(self.field.cursor);
        before.iter().collect::<String>() + &self.preedit + &after.iter().collect::<String>()
    }

    /// A user action, then the client's answer, then a human pause.
    fn act(&mut self, action: impl FnOnce(&mut Engine)) {
        action(&mut self.engine);
        self.deliver();
        self.engine.now += 180;
    }

    fn type_keys(&mut self, keys: &str) {
        for c in keys.chars() {
            match c {
                ' ' => self.act(Engine::space),
                c if c.is_alphabetic() => self.act(|e| e.type_letter(&c.to_string())),
                c => self.act(|e| e.type_text(&c.to_string())),
            }
        }
    }

    fn choose(&mut self, word: &str) {
        self.act(|e| e.choose_suggestion(word));
    }

    fn glide(&mut self, keys: &str) -> Option<String> {
        let mut word = None;
        self.act(|e| {
            let mut keys = keys.chars();
            e.begin_glide(keys.next().unwrap());
            keys.for_each(|key| e.glide_through(key));
            word = e.end_glide();
        });
        word
    }
}

/// Small and repeatable (xorshift64*).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) % n as u64) as usize
    }
}

fn last_of(log: &str, chars: usize) -> &str {
    log.char_indices().rev().nth(chars - 1).map_or(log, |(at, _)| &log[at..])
}

#[test]
fn plain_typing_and_autocorrect() {
    for echo in ECHOES {
        let mut s = Session::new(echo);
        s.engine.auto_capitalization = false;
        s.type_keys("teh cat ");
        assert_eq!(s.visible(), "the cat ", "{echo:?}");
        assert_eq!(s.bad_deletes, 0);
    }
}

// Tapping at the end of a word and typing on: the word is resumed as the
// word being typed, so a suggestion replaces all of it (LatinIME
// restartSuggestionsOnWordTouchedByCursor; Gboard underlines it again).
#[test]
fn a_suggestion_after_typing_on_an_old_word_replaces_it_in_order() {
    for echo in ECHOES {
        let mut s = Session::new(echo);
        s.set_text("I need hel");
        s.type_keys("p");
        assert_eq!(s.engine.current_word(), "help");
        s.choose("helpful");
        s.act(Engine::space);
        assert_eq!(s.visible(), "I need helpful ", "{echo:?}");
        assert_eq!(s.bad_deletes, 0);
    }
}

#[test]
fn a_correction_after_typing_on_an_old_word_replaces_it_in_order() {
    for echo in ECHOES {
        let mut s = Session::new(echo);
        s.set_text("hel");
        s.type_keys("o");
        s.choose("hello");
        assert_eq!(s.visible().trim(), "hello", "{echo:?}");
        assert_eq!(s.bad_deletes, 0);
    }
}

// "cat", Space, Backspace, "s": one word "cats", as in Gboard; the "s" alone
// is never autocorrected.
#[test]
fn backspace_into_a_word_continues_it() {
    for echo in ECHOES {
        let mut s = Session::new(echo);
        s.engine.auto_capitalization = false;
        s.type_keys("cat ");
        s.act(Engine::backspace);
        assert_eq!(s.visible(), "cat");
        assert_eq!(s.engine.current_word(), "cat");
        s.type_keys("s ");
        assert_eq!(s.visible(), "cats ", "{echo:?}");
        assert_eq!(s.bad_deletes, 0);
    }
}

// With composition turned off the letters are committed one by one; a
// suggestion tap before the client confirmed the word used Backspace keys,
// which GTK and Firefox apply after the commit sent with them.
#[test]
fn a_suggestion_tap_without_composition_replaces_the_word_in_order() {
    for echo in ECHOES {
        let mut s = Session::new(echo);
        s.engine.set_composition_enabled(false);
        s.engine.auto_capitalization = false;
        s.type_keys("we hepl");
        s.choose("help");
        assert_eq!(s.visible(), "we help ");
        // The last letter's answer has not reached the keyboard yet.
        s.type_keys("yu");
        s.engine.type_letter("o");
        s.deliver_with(false);
        s.engine.now += 200;
        s.choose("you");
        assert_eq!(s.visible(), "we help you ", "{echo:?}");
        assert_eq!(s.bad_deletes, 0);
    }
}

// A word picked from the strip in the middle of the text, where a space or
// punctuation already follows: no second space, so nothing is left over when
// KWin commits the keyboard's preedit on the next tap.
#[test]
fn a_suggestion_before_a_space_adds_no_second_space() {
    let rows = [
        ("I dogs", 1, " lov", "love", "I love dogs"),
        ("I need.", 6, " hel", "help", "I need help."),
        ("I need", 6, " hel", "help", "I need help "),
        // A word the cursor was put after, replaced from the strip.
        ("I like teh dogs", 10, "", "the", "I like the dogs"),
    ];
    for echo in ECHOES {
        for (text, at, typed, chosen, expected) in rows {
            let mut s = Session::new(echo);
            s.engine.auto_capitalization = false;
            s.set_text(text);
            s.place_cursor(at);
            s.type_keys(typed);
            s.choose(chosen);
            s.tap_at_end();
            assert_eq!(s.visible(), expected, "{echo:?}");
            assert_eq!(s.bad_deletes, 0);
        }
    }
}

// Gboard Smart Compose as a chip: a habit of the user's typed three times,
// then offered while typing and after a Space; in the middle of the text no
// second space is left before what follows.
#[test]
fn a_phrase_from_the_strip_fits_in() {
    for echo in ECHOES {
        for composition in [true, false] {
            let mut s = Session::new(echo);
            s.engine.set_composition_enabled(composition);
            s.engine.auto_capitalization = false;
            s.engine.autocorrect = false;
            for _ in 0..3 {
                s.type_keys("see you soon. ");
            }
            s.type_keys("se");
            assert_eq!(s.engine.phrase_suggestion(), "see you soon");
            s.choose("see you soon");
            s.tap_at_end();
            assert_eq!(s.visible(), "see you soon. see you soon. see you soon. see you soon ", "{echo:?} {composition}");
            assert_eq!(s.bad_deletes, 0);

            s.set_text("I will .");
            s.place_cursor(7);
            s.type_keys("see ");
            assert_eq!(s.engine.phrase_suggestion(), "you soon");
            s.choose("you soon");
            s.tap_at_end();
            assert_eq!(s.visible(), "I will see you soon.", "{echo:?} {composition}");
            assert_eq!(s.bad_deletes, 0);

            s.set_text("I will .");
            s.place_cursor(7);
            s.type_keys("se");
            let phrase = s.engine.phrase_suggestion().to_string();
            s.choose(&phrase);
            s.tap_at_end();
            assert_eq!(s.visible(), "I will see you soon.", "{echo:?} {composition}");
            assert_eq!(s.bad_deletes, 0);
        }
    }
}

// The same for a glide in the middle of the text: a space before it (after
// "I"), none after it (" dogs" follows); Backspace right after the glide
// erases exactly the glided word.
#[test]
fn a_glide_in_the_middle_of_the_text_fits_in() {
    for echo in ECHOES {
        let mut s = Session::new(echo);
        s.engine.auto_capitalization = false;
        s.set_text("I dogs");
        s.place_cursor(1);
        assert!(s.glide("the").is_some());
        assert_eq!(s.visible(), "I the dogs", "{echo:?}");
        s.act(Engine::backspace);
        assert_eq!(s.visible(), "I  dogs", "{echo:?}");
        s.tap_at_end();
        assert_eq!(s.visible(), "I  dogs");
        assert_eq!(s.bad_deletes, 0);
    }
}

// Gboard voice commands on the text: dictation keeps its spaces, "clear"
// takes the last sentence, "delete last word" the last word, "new line" turns
// the space after the dictation into a line break.
#[test]
fn voice_commands_edit_the_dictated_text() {
    for echo in ECHOES {
        let mut s = Session::new(echo);
        s.act(|e| e.insert_dictation("Hello world."));
        s.act(|e| e.insert_dictation("How are you?"));
        assert_eq!(s.visible(), "Hello world. How are you? ");
        s.act(Engine::delete_last_sentence);
        assert_eq!(s.visible(), "Hello world.");
        s.act(|e| e.insert_dictation("Bye now."));
        assert_eq!(s.visible(), "Hello world. Bye now. ");
        s.act(Engine::delete_last_word);
        assert_eq!(s.visible(), "Hello world. Bye ");
        s.act(|e| e.insert_line_break("\n"));
        assert_eq!(s.visible(), "Hello world. Bye\n");
        s.act(|e| e.insert_dictation("next line"));
        assert_eq!(s.visible(), "Hello world. Bye\nNext line ");
        s.act(Engine::delete_last_sentence);
        assert_eq!(s.visible(), "Hello world. Bye\n");
        s.act(Engine::delete_known_text);
        assert_eq!(s.visible(), "", "{echo:?}");
        assert_eq!(s.bad_deletes, 0);
    }
}

// Backspace keys and text-input requests reach the clients on different
// channels, so any action that mixes both in one go shows up here.
#[test]
fn random_typing_on_real_clients() {
    let letters: Vec<char> = "abcdeéжщї".chars().collect();
    for (e, echo) in ECHOES.into_iter().enumerate() {
        for seed in 1..=60u64 {
            let mut rng = Rng(seed * 104_729 + e as u64);
            let mut s = Session::new(echo);
            s.engine.autocorrect = false;
            s.engine.auto_capitalization = false;
            s.engine.double_space_period = false;
            let mut expected: Vec<char> = Vec::new();
            let mut log = String::new();
            let mut word_length = 0;
            let (mut held_after_word, mut swapped, mut held_space, mut after_suggestion) = (false, false, false, false);
            for _ in 0..200 {
                let op = rng.below(100);
                if op < 58 {
                    let c = letters[rng.below(letters.len())];
                    s.engine.type_letter(&c.to_string());
                    expected.push(c);
                    log.push(c);
                    word_length += 1;
                    (held_after_word, swapped, held_space, after_suggestion) = (false, false, false, false);
                } else if op < 62 {
                    s.engine.enter();
                    log.push('⏎');
                    if held_space {
                        expected.pop();
                    }
                    expected.push('\n');
                    word_length = 0;
                    (held_after_word, swapped, held_space, after_suggestion) = (false, false, false, false);
                } else if op < 78 {
                    s.engine.space();
                    log.push('␣');
                    if after_suggestion {
                        after_suggestion = false; // confirms the suggestion's space
                    } else if swapped {
                        swapped = false;
                    } else {
                        expected.push(' ');
                        held_after_word = word_length > 0;
                        held_space = word_length > 0 || held_space;
                    }
                    word_length = 0;
                } else if op < 86 {
                    let p = [',', '.', '!'][rng.below(3)];
                    s.engine.type_text(&p.to_string());
                    log.push(p);
                    if held_after_word {
                        expected.pop();
                        expected.extend([p, ' ']);
                        (swapped, held_space) = (true, true);
                    } else {
                        expected.push(p);
                        (swapped, held_space) = (false, false);
                    }
                    (held_after_word, after_suggestion) = (false, false);
                    word_length = 0;
                } else if op >= 96 && !s.engine.current_word().is_empty() {
                    // The word itself from the strip: replaced by itself, plus a space.
                    let word = s.engine.current_word().to_string();
                    s.engine.choose_suggestion(&word);
                    log += &format!("[{word}]");
                    expected.push(' ');
                    word_length = 0;
                    (held_after_word, held_space, after_suggestion, swapped) = (true, true, true, false);
                } else {
                    s.engine.backspace();
                    log.push('⌫');
                    if swapped {
                        let punct = expected[expected.len() - 2];
                        expected.truncate(expected.len() - 2);
                        expected.extend([' ', punct]);
                    } else {
                        expected.pop();
                    }
                    word_length = expected.iter().rev().take_while(|c| letters.contains(c)).count();
                    (held_after_word, swapped, held_space, after_suggestion) = (false, false, false, false);
                }
                s.deliver();
                s.engine.now += 40 + rng.below(300) as i64;
                let tail = last_of(&log, 40);
                assert_eq!(s.visible(), expected.iter().collect::<String>(), "{echo:?} seed {seed}: {tail}");
                assert_eq!(s.bad_deletes, 0, "{echo:?} seed {seed}: {tail}");
            }
        }
    }
}

// Whole words from a small vocabulary, so habits form, and the phrase chip
// taken whenever there is one: the field always shows what the user meant.
#[test]
fn random_phrases_on_real_clients() {
    let words = ["see", "you", "soon", "go", "home"];
    for (e, echo) in ECHOES.into_iter().enumerate() {
        let mut phrases_chosen = 0;
        for seed in 1..=30u64 {
            let mut rng = Rng(seed * 7919 + e as u64);
            let mut s = Session::new(echo);
            s.engine.autocorrect = false;
            s.engine.auto_capitalization = false;
            s.engine.double_space_period = false;
            let mut expected = String::new();
            let mut log = String::new();
            let (mut held, mut after_word) = (false, false); // held: a space Enter drops
            for step in 0..150 {
                let op = rng.below(100);
                let phrase = s.engine.phrase_suggestion().to_string();
                let pause = |s: &mut Session, rng: &mut Rng, most: usize| {
                    s.deliver();
                    s.engine.now += 40 + rng.below(most) as i64;
                };
                if op < 30 && !phrase.is_empty() {
                    // While typing the phrase replaces the typed letters.
                    expected.truncate(expected.len() - s.engine.current_word().len());
                    s.engine.choose_suggestion(&phrase);
                    log += &format!("[{phrase}]");
                    expected += &format!("{phrase} ");
                    (held, after_word) = (true, true);
                    phrases_chosen += 1;
                } else if op < 80 {
                    // A word; mostly the habitual order, so habits form.
                    let word = words[if rng.below(100) < 80 { step % 3 } else { rng.below(words.len()) }];
                    let letters = 1 + rng.below(word.len());
                    for c in word[..letters].chars() {
                        s.engine.type_letter(&c.to_string());
                        pause(&mut s, &mut rng, 200);
                    }
                    log += &word[..letters];
                    expected += &word[..letters];
                    (held, after_word) = (false, false);
                    if letters < word.len() && !s.engine.phrase_suggestion().is_empty() {
                        continue; // take it next
                    }
                    for c in word[letters..].chars() {
                        s.engine.type_letter(&c.to_string());
                        pause(&mut s, &mut rng, 200);
                    }
                    expected += &word[letters..];
                    log += &format!("{}␣", &word[letters..]);
                    s.engine.space();
                    expected.push(' ');
                    (held, after_word) = (true, true);
                } else if op < 90 && (after_word || !s.engine.current_word().is_empty()) {
                    // A word, its space, then "." (the space moves after it).
                    if !s.engine.current_word().is_empty() {
                        s.engine.space();
                        expected.push(' ');
                    }
                    log.push('.');
                    s.deliver();
                    s.engine.now += 120;
                    s.engine.type_text(".");
                    expected.pop();
                    expected += ". ";
                    (held, after_word) = (true, false);
                } else {
                    s.engine.enter();
                    log.push('⏎');
                    if held {
                        expected.pop();
                    }
                    expected.push('\n');
                    (held, after_word) = (false, false);
                }
                pause(&mut s, &mut rng, 300);
                let tail = last_of(&log, 60);
                assert_eq!(s.visible(), expected, "{echo:?} seed {seed}: {tail}");
                assert_eq!(s.bad_deletes, 0, "{echo:?} seed {seed}: {tail}");
            }
        }
        assert!(phrases_chosen > 50, "{echo:?}: {phrases_chosen} phrases");
    }
}

// At the start of an empty paragraph the first letter is committed (rich
// editors break a composition there); a suggestion that changes it replaces
// it too instead of typing after it ("ythe").
#[test]
fn a_suggestion_can_change_the_first_letter_of_a_paragraph() {
    for echo in ECHOES {
        let mut s = Session::new(echo);
        s.engine.auto_capitalization = false;
        s.type_keys("yhe");
        s.choose("the");
        assert_eq!(s.visible(), "the ", "{echo:?}");
        assert_eq!(s.bad_deletes, 0);
        for typed in ["Cst", "Xat"] {
            let mut line = Session::new(echo);
            line.set_text("ok\n");
            line.type_keys(typed);
            line.choose("Cat");
            assert_eq!(line.visible(), "ok\nCat ", "{echo:?} {typed}");
            assert_eq!(line.bad_deletes, 0);
        }
    }
}

// LatinIME onStartBatchInput: a glide right after a word or a period starts
// with a space, and the word the cursor touches is never replaced by the
// glided one.
#[test]
fn a_glide_right_after_a_word_or_a_period_gets_a_space() {
    let rows = [
        ("typed word", "type:a cat", "a cat the "),
        ("cursor put after a word", "text:a cat", "a cat the "),
        ("backspace into a word", "type:a cat |", "a cat the "),
        ("period", "type:hi.", "hi. The "),
        ("after a space", "type:a ", "a the "),
        ("empty field", "", "The "),
        ("after a bracket", "text:(", "(the "),
    ];
    for (name, setup, expected) in rows {
        let mut s = Session::new(Echo::Current);
        if let Some(text) = setup.strip_prefix("text:") {
            s.set_text(text);
        }
        if let Some(typed) = setup.strip_prefix("type:") {
            s.type_keys(typed.trim_end_matches('|'));
            if typed.ends_with('|') {
                s.act(Engine::backspace);
            }
        }
        assert!(s.glide("the").is_some(), "{name}");
        assert_eq!(s.visible(), expected, "{name}");
    }
}

/// Gboard: the other readings of a glide are offered in the strip, one tap
/// swaps the word, one Backspace erases it; on an empty field Firefox's
/// cache has no text at all yet when the glided word is deleted again.
#[test]
fn a_glided_word_can_be_swapped_and_erased() {
    for (echo, underline) in [(Echo::Current, true), (Echo::Lagging, true), (Echo::Current, false), (Echo::Lagging, false)] {
        let mut s = Session::with_engine(echo, Engine::with_lexicon(common::lexicon("en")));
        s.engine.auto_capitalization = false;
        s.engine.set_composition_enabled(underline);
        s.set_text("");
        let centres = common::centres("en");
        let path = common::path_for("too", &centres, 0.0, 3);
        let glide = |s: &mut Session| s.act(|e| drop(e.end_glide_path(&path, &centres, common::KEY_WIDTH, GlideCase::Auto)));
        glide(&mut s);
        assert_eq!(s.visible(), "to ");
        assert!(s.engine.suggestions().contains(&"too".to_string()), "{:?}", s.engine.suggestions());
        s.choose("too");
        assert_eq!(s.visible(), "too ");
        s.act(Engine::backspace);
        assert_eq!(s.visible(), "");
        glide(&mut s);
        s.act(Engine::space);
        glide(&mut s);
        s.act(Engine::backspace);
        assert_eq!(s.visible(), "to ");
        assert_eq!(s.bad_deletes, 0, "{echo:?} underline {underline}");
    }
}
