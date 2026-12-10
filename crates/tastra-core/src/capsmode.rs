// SPDX-License-Identifier: GPL-3.0-or-later
// Port of AOSP LatinIME CapsModeUtils.getCapsMode (sentence mode),
// Copyright (C) The Android Open Source Project, Apache License 2.0.

//! Whether the next word starts a sentence and so takes a capital. Knows
//! abbreviations ("e.g. ", "U.S. "), closing quotes in American typography,
//! opening punctuation, paragraph starts and German rules (dates "3. ",
//! the line after "Liebe Sara,").

// The Unicode categories the rules need, for the punctuation of the
// keyboard's languages (the standard library has no category tables).
fn is_open(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '„' | '‚' | '«' | '‘' | '“' | '‹' | '‛' | '‟')
}
fn is_close(c: char) -> bool {
    matches!(c, ')' | ']' | '}' | '»' | '’' | '”' | '›')
}
fn is_start_punctuation(c: char) -> bool {
    matches!(c, '"' | '\'' | '¿' | '¡') || is_open(c)
}
fn is_space_char(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}')
}

/// `text` is what stands before the cursor; `space_before` adds a space the
/// field does not show yet.
pub fn sentence_caps(text: &str, space_before: bool, american_typography: bool, german_rules: bool) -> bool {
    let cs: Vec<char> = text.chars().collect();
    // Skip opening punctuation at the end of the input.
    let mut i = cs.len() as isize;
    if space_before {
        i += 1;
    } else {
        while i > 0 && is_start_punctuation(cs[i as usize - 1]) {
            i -= 1;
        }
    }
    // The start of a paragraph?
    let mut j = i;
    let mut prev = ' ';
    if space_before {
        j -= 1;
    }
    while j > 0 {
        prev = cs[j as usize - 1];
        if !is_space_char(prev) && prev != '\t' {
            break;
        }
        j -= 1;
    }
    if j <= 0 || prev.is_whitespace() {
        if german_rules {
            // No capital on a new line when the line before ends in a comma.
            let mut new_line = false;
            loop {
                j -= 1;
                if j < 0 || !prev.is_whitespace() {
                    break;
                }
                if prev == '\n' {
                    new_line = true;
                }
                prev = cs[j as usize];
            }
            if prev == ',' && new_line {
                return false;
            }
        }
        return true;
    }
    if i == j {
        return false; // no whitespace before the cursor
    }
    // The end of a sentence?
    if american_typography {
        while j > 0 {
            let c = cs[j as usize - 1];
            if c != '"' && c != '\'' && !is_close(c) {
                break;
            }
            j -= 1;
        }
    }
    if j <= 0 {
        return false;
    }
    j -= 1;
    let c = cs[j as usize];
    if c == '?' || c == '!' {
        return true;
    }
    if c != '.' || j <= 0 {
        return false;
    }
    // A full stop, or an abbreviation like "e.g."?
    #[derive(PartialEq)]
    enum State {
        Start,
        Word,
        Period,
        Letter,
        Number,
    }
    let mut state = State::Start;
    while j > 0 {
        j -= 1;
        let c = cs[j as usize];
        state = match state {
            State::Start if c.is_alphabetic() => State::Word,
            State::Start if c.is_whitespace() => return false,
            State::Start if c.is_numeric() && german_rules => State::Number,
            State::Start => return true,
            State::Word if c.is_alphabetic() => State::Word,
            State::Word if c == '.' => State::Period,
            State::Word => return true,
            State::Period if c.is_alphabetic() => State::Letter,
            State::Period => return true,
            State::Letter if c.is_alphabetic() => State::Letter,
            State::Letter if c == '.' => State::Period,
            State::Letter => return false,
            State::Number if c.is_alphabetic() => State::Word,
            State::Number if c.is_numeric() => State::Number,
            State::Number => return false,
        };
    }
    !(state == State::Start || state == State::Letter)
}

#[cfg(test)]
mod tests {
    use super::sentence_caps;

    // Test vectors from AOSP LatinIME CapsModeUtilsTests (Apache-2.0).
    #[test]
    fn english_follows_latinime() {
        let en = |s: &str| sentence_caps(s, false, true, false);
        let en_space = |s: &str| sentence_caps(s, true, true, false);
        for yes in [
            "",
            "Word. ",
            "Word.. ",
            "Word... ",
            "Word ... ",
            "In the U.S.. ",
            "\"Word.\" ",
            "\"Word\". ",
            "Word\n",
            "Word.\n",
            "Word? ",
            "Word! ",
        ] {
            assert!(en(yes), "{yes:?}");
        }
        for no in [
            "Word",
            "Word.",
            "Word ",
            "Word..",
            "Word . ",
            "In the U.S ",
            "In the U.S. ",
            "Some stuff (e.g. ",
            "\"Word\" ",
            "Word?",
            "Word; ",
        ] {
            assert!(!en(no), "{no:?}");
        }
        for yes in ["Word.", "Word\n", "Word\n ", "Word?"] {
            assert!(en_space(yes), "{yes:?} + space");
        }
        for no in ["Word", "Word;"] {
            assert!(!en_space(no), "{no:?} + space");
        }
    }

    #[test]
    fn other_languages_keep_quotes_outside_the_sentence() {
        let fr = |s: &str| sentence_caps(s, false, false, false);
        assert!(!fr("\"Word.\" "));
        assert!(fr("\"Word\". "));
        assert!(!fr("\"Word\" "));
        assert!(fr("Liebe Sara,\n"));
        assert!(fr("Liebe Sara,  \n  "));
    }

    #[test]
    fn german_rules() {
        let de = |s: &str| sentence_caps(s, false, false, true);
        assert!(!de("Liebe Sara,\n"));
        assert!(!sentence_caps("Liebe Sara,\n", true, false, true));
        assert!(!de("Liebe Sara,  \n  "));
        assert!(de("Liebe Sara  \n  "));
        assert!(de("Liebe Sara.\n  "));
        assert!(!de("am 3. "));
        assert!(de("Das ist gut. "));
    }

    #[test]
    fn opening_punctuation_is_skipped() {
        assert!(sentence_caps("Hi. (", false, true, false));
        assert!(sentence_caps("«", false, false, false));
    }
}
