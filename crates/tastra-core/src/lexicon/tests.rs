// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn core_words_complete_and_curated_typos_correct() {
    let lexicon = Lexicon::default();
    assert_eq!(lexicon.suggestions("th", "", 3), ["the", "that", "this"]);
    assert_eq!(lexicon.best_correction("teh", "").as_deref(), Some("the"));
    assert_eq!(lexicon.best_correction("i", "").as_deref(), Some("I"));
    assert_eq!(lexicon.best_correction("knows", ""), None, "no dictionary: nothing is called wrong");
    let mut ru = Lexicon::default();
    ru.set_language("ru");
    assert_eq!(ru.best_correction("првиет", "").as_deref(), Some("привет"));
    assert_eq!(ru.best_correction("i", ""), None);
}

#[test]
fn a_word_becomes_the_users_own_after_three_uses() {
    let mut lexicon = Lexicon::default();
    lexicon.learn_word_with_context("Tastra", "");
    lexicon.learn_word_with_context("tastra", "");
    assert!(!lexicon.has_word("tastra"));
    assert!(lexicon.suggestions("tastr", "", 3).is_empty(), "a likely typo is not offered back");
    lexicon.learn_word_with_context("tastra", "");
    assert!(lexicon.has_word("Tastra"));
    assert_eq!(lexicon.suggestions("tas", "", 3)[0], "tastra");
    lexicon.forget_word("tastra");
    assert!(lexicon.suggestions("tastr", "", 3).is_empty());
    // An undone correction is kept at once, and never corrected again.
    lexicon.promote_word("teh");
    assert_eq!(lexicon.best_correction("teh", ""), None);
    assert!(lexicon.add_user_word("KWin"));
    assert_eq!(lexicon.suggestions("kw", "", 3), ["KWin"]);
    assert!(!lexicon.add_user_word("two words"));
}

#[test]
fn pairs_give_next_words_and_phrases() {
    let mut lexicon = Lexicon::default();
    for _ in 0..3 {
        lexicon.learn_word_with_context("see", "");
        lexicon.learn_word_with_context("you", "see");
        lexicon.learn_word_with_context("soon", "you");
    }
    lexicon.learn_word_with_context("it", "see");
    assert_eq!(lexicon.next_words("see", 3), ["you", "it"]);
    assert_eq!(lexicon.phrase_after("See", 3), ["you", "soon"]);
    assert_eq!(lexicon.phrase_after("see", 1), ["you"]);
    // Less than 60 % of what followed: no habit.
    lexicon.learn_word_with_context("it", "see");
    lexicon.learn_word_with_context("it", "see");
    assert!(lexicon.phrase_after("see", 3).is_empty());
    lexicon.forget_pair("see", "it");
    assert_eq!(lexicon.phrase_after("see", 3), ["you", "soon"]);
    lexicon.unlearn_word_with_context("you", "see");
    assert!(lexicon.phrase_after("see", 3).is_empty(), "typed only twice now");
    lexicon.learn_word_with_context("i", "and");
    lexicon.learn_word_with_context("am", "and");
    assert_eq!(lexicon.next_words("and", 3), ["am"], "one letter is not learned");
}

#[test]
fn a_glide_over_keys_gives_the_nearest_word() {
    let lexicon = Lexicon::default();
    assert_eq!(lexicon.decode_glide(&['t', 'h', 'e'], "").as_deref(), Some("the"));
    assert_eq!(lexicon.decode_glide(&['h', 'e', 'l', 'l', 'o'], "").as_deref(), Some("hello"));
    assert_eq!(lexicon.decode_glide(&['t'], ""), None);
    assert_eq!(lexicon.decode_glide(&['q', 'x', 'z'], ""), None);
}

// --- Port of tests/tst_lexicon.cpp: dictionaries come only from tests/data
// and the bundled data/, what is learned goes to temporary folders. ---------

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

fn repo(path: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join(path)
}

fn temp_dir(name: &str) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("tastra-{name}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixtures() -> Paths {
    assert!(crate::hunspell::available(), "these tests need libhunspell (pacman -S hunspell)");
    Paths {
        dictionaries: vec![repo("tests/data/hunspell")],
        blocklist: vec![repo("tests/data/blocklist")],
        user_dictionary: Some(repo("tests/data/empty/none.txt")),
        ..Paths::default()
    }
}

fn with_frequencies() -> Paths {
    Paths { frequency: vec![repo("tests/data/frequency")], ..fixtures() }
}

/// The bundled lists only (no Hunspell).
fn bundled() -> Paths {
    Paths {
        frequency: vec![repo("data/frequency")],
        bigrams: vec![repo("data/bigrams")],
        blocklist: vec![repo("data/blocklist")],
        ..Paths::default()
    }
}

fn loaded(paths: Paths, language: &str) -> Lexicon {
    let mut lexicon = Lexicon::new(paths);
    lexicon.set_language(language);
    assert!(lexicon.wait_for_dictionary(Some(Duration::from_secs(20))));
    lexicon
}

fn rows(language: &str) -> [&'static str; 3] {
    match language {
        "de" => ["qwertzuiopü", "asdfghjklöä", "yxcvbnm"],
        "uk" => ["йцукенгшщзхї", "фівапролджє", "ячсмитьбю"],
        "ru" => ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю"],
        _ => ["qwertyuiop", "asdfghjkl", "zxcvbnm"],
    }
}

const QWERTY: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];

/// Small en/de/uk/ru dictionaries and frequency lists for the LatinIME error
/// model (apostrophes, diacritics, length-aware confidence).
fn latinime_paths() -> Paths {
    // "~N" in a fixture list stands for N lines that are not words, so a
    // word after it gets a realistic rank (ranks count lines).
    static FREQUENCY: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let frequency = FREQUENCY.get_or_init(|| {
        let dir = temp_dir("latinime");
        for language in ["en", "de", "ru", "uk"] {
            let text = std::fs::read_to_string(repo(&format!("tests/data/latinime/frequency/{language}.txt"))).unwrap();
            let lines: Vec<String> = text
                .lines()
                .filter(|line| !line.is_empty())
                .map(|line| match line.strip_prefix('~') {
                    Some(n) => "~\n".repeat(n.parse().unwrap()),
                    None => format!("{line}\n"),
                })
                .collect();
            std::fs::write(dir.join(format!("{language}.txt")), lines.concat()).unwrap();
        }
        dir
    });
    Paths {
        dictionaries: vec![repo("tests/data/latinime/hunspell")],
        frequency: vec![frequency.clone()],
        blocklist: Vec::new(),
        ..fixtures()
    }
}

fn latinime(language: &str) -> Lexicon {
    let mut lexicon = loaded(latinime_paths(), language);
    lexicon.set_keyboard_rows(&rows(language));
    lexicon
}

fn corrected(lexicon: &Lexicon, word: &str) -> String {
    lexicon.best_correction(word, "").unwrap_or_default()
}

#[test]
fn nothing_loads_before_a_language_is_set_then_in_the_background() {
    let mut lexicon = Lexicon::new(fixtures());
    assert!(!lexicon.has_system_dictionary());
    lexicon.set_language("en");
    assert!(lexicon.wait_for_dictionary(Some(Duration::from_secs(5))));
    assert!(lexicon.has_system_dictionary());
}

#[test]
fn transposition_typo_prefers_common_word_over_alphabetical_neighbours() {
    let lexicon = loaded(fixtures(), "en");
    // Previously ties were broken alphabetically: teh -> meh.
    assert_eq!(corrected(&lexicon, "teh"), "the");
    assert_eq!(corrected(&lexicon, "adn"), "and");
    assert_eq!(corrected(&lexicon, "thsi"), "this");
}

#[test]
fn inflected_forms_are_valid_and_never_rewritten() {
    let lexicon = loaded(fixtures(), "en");
    for word in ["wants", "walked", "knows", "times", "typed", "form", "meh"] {
        assert!(lexicon.has_word(word), "{word}");
        assert_eq!(lexicon.best_correction(word, ""), None, "{word}");
    }
    // Affix-aware correction of a transposed inflection.
    assert_eq!(corrected(&lexicon, "wnats"), "wants");
    assert_eq!(corrected(&lexicon, "helo"), "hello");
}

#[test]
fn ambiguous_typo_is_suggested_but_not_autocorrected() {
    let lexicon = loaded(fixtures(), "en");
    // "tex" is one substitution away from several valid rare words; no
    // candidate is common or a transposition, so do not rewrite.
    assert_eq!(lexicon.best_correction("tex", ""), None);
    assert!(!lexicon.suggestions("tex", "", 3).is_empty());
}

#[test]
fn without_dictionary_only_curated_typos_are_autocorrected() {
    let mut lexicon = loaded(Paths { frequency: vec![repo("tests/data/empty")], ..Paths::default() }, "en");
    assert!(!lexicon.has_system_dictionary());
    assert_eq!(corrected(&lexicon, "teh"), "the");
    // No validity oracle: valid-but-unknown words must be left alone.
    for word in ["knows", "wants", "form"] {
        assert_eq!(lexicon.best_correction(word, ""), None);
    }
    lexicon.promote_word("teh"); // e.g. the user undid the correction
    assert_eq!(lexicon.best_correction("teh", ""), None);
}

#[test]
fn one_accidental_commit_does_not_legitimise_a_typo() {
    let mut lexicon = loaded(fixtures(), "en");
    lexicon.learn_word_with_context("teh", ""); // slipped through once
    lexicon.learn_word_with_context("zorgle", "");
    assert_eq!(corrected(&lexicon, "teh"), "the");
    assert!(!lexicon.has_word("zorgle"));
    assert!(!lexicon.suggestions("zor", "", 5).contains(&"zorgle".to_string()));
    // Used three times: now it is the user's word.
    lexicon.learn_word_with_context("zorgle", "");
    lexicon.learn_word_with_context("zorgle", "");
    assert!(lexicon.has_word("zorgle"));
    assert!(lexicon.suggestions("zor", "", 5).contains(&"zorgle".to_string()));
}

#[test]
fn personal_dictionary_keeps_case_and_persists() {
    let paths = Paths { learning: Some(temp_dir("personal")), ..fixtures() };
    {
        let mut lexicon = loaded(paths.clone(), "en");
        assert!(lexicon.add_user_word("Zelenograd"));
        assert!(!lexicon.add_user_word(" ")); // rejected
        assert_eq!(lexicon.user_words(), ["Zelenograd"]);
    }
    let mut lexicon = loaded(paths, "en");
    assert_eq!(lexicon.suggestions("zel", "", 3)[0], "Zelenograd");
    assert_eq!(lexicon.best_correction("zelenograd", ""), None);
    lexicon.remove_user_word("zelenograd");
    assert!(lexicon.user_words().is_empty());
    assert!(!lexicon.suggestions("zel", "", 5).contains(&"Zelenograd".to_string()));
}

#[test]
fn dictionary_file_adds_words_for_all_languages() {
    let paths = Paths { user_dictionary: Some(repo("tests/data/userdict/dictionary.txt")), ..fixtures() };
    let mut lexicon = loaded(paths, "en");
    assert_eq!(lexicon.suggestions("minis", "", 3)[0], "Minisforum");
    lexicon.set_language("ru");
    assert!(lexicon.wait_for_dictionary(None));
    assert!(lexicon.has_word("kyiv"));
}

#[test]
fn forgetting_also_removes_from_the_personal_dictionary() {
    let mut lexicon = loaded(fixtures(), "en");
    lexicon.add_user_word("Quokka");
    lexicon.forget_word("quokka");
    assert!(lexicon.user_words().is_empty());
    assert!(!lexicon.suggestions("quo", "", 5).contains(&"Quokka".to_string()));
    lexicon.add_user_word("Quokka"); // explicit add brings it back
    assert!(lexicon.suggestions("quo", "", 5).contains(&"Quokka".to_string()));
}

#[test]
fn frequency_ranks_completions_from_the_first_letter() {
    let lexicon = loaded(with_frequencies(), "en");
    // "help" is more frequent than "hello" in the fixture list.
    assert_eq!(lexicon.suggestions("hel", "", 3)[0], "help");
    // Single letters give real completions, most frequent first.
    assert_eq!(lexicon.suggestions("t", "", 3)[0], "the");
    // Inflected forms come from the list; junk not in the dictionary is dropped.
    assert!(lexicon.suggestions("wan", "", 3).contains(&"wants".to_string()));
    assert!(!lexicon.suggestions("qz", "", 3).contains(&"qzxjunk".to_string()));

    // German nouns from the list keep their capital.
    let german = loaded(with_frequencies(), "de");
    assert_eq!(german.suggestions("ha", "", 3)[0], "Haus");
    assert!(german.suggestions("hau", "", 3).contains(&"Hause".to_string()));
}

#[test]
fn offensive_words_are_never_suggested_but_stay_typable() {
    let mut lexicon = loaded(fixtures(), "en");
    assert!(!lexicon.suggestions("hel", "", 5).contains(&"hell".to_string()));
    // Exactly what the user typed is still offered.
    assert!(lexicon.suggestions("hell", "", 5).contains(&"hell".to_string()));
    // Never an autocorrection target ("hlel" is a transposition of "hell").
    assert_eq!(lexicon.best_correction("hlel", ""), None);
    lexicon.set_block_offensive(false);
    assert!(lexicon.suggestions("hel", "", 5).contains(&"hell".to_string()));
}

#[test]
fn forgetting_a_suggestion_removes_it_for_good() {
    let paths = Paths { learning: Some(temp_dir("forget")), ..fixtures() };
    {
        let mut lexicon = loaded(paths.clone(), "en");
        for _ in 0..3 {
            lexicon.learn_word_with_context("helsinki", "");
        }
        assert!(lexicon.suggestions("hel", "", 3).contains(&"helsinki".to_string()));
        lexicon.forget_word("helsinki");
        lexicon.forget_word("hello"); // a dictionary word
        let now = lexicon.suggestions("hel", "", 5);
        assert!(!now.contains(&"helsinki".to_string()) && !now.contains(&"hello".to_string()), "{now:?}");
    }
    let reloaded = loaded(paths, "en").suggestions("hel", "", 5);
    assert!(!reloaded.contains(&"helsinki".to_string()) && !reloaded.contains(&"hello".to_string()), "{reloaded:?}");
}

#[test]
fn neighbouring_keys_make_the_cheapest_correction() {
    // AOSP LatinIME: substituting a neighbouring key costs 0.0694, a distant
    // one 0.3806. "tge": g is next to h on QWERTY, far from i/o.
    let mut lexicon = loaded(fixtures(), "en");
    lexicon.set_keyboard_rows(&QWERTY);
    assert_eq!(corrected(&lexicon, "tge"), "the");
    assert_eq!(lexicon.suggestions("tge", "", 3)[0], "the");
    // Geometry decides between equally rare words: p is next to o, far from
    // i, so "toe" outranks "tie" (alphabetical order would not).
    let place = |list: &[String], word: &str| list.iter().position(|have| have == word).unwrap_or_else(|| panic!("{word} not in {list:?}"));
    let list = lexicon.suggestions("tpe", "", 6);
    assert!(place(&list, "toe") < place(&list, "tie"), "{list:?}");
    lexicon.set_keyboard_rows(&[]); // no geometry -> no preference
    let flat = lexicon.suggestions("tpe", "", 6);
    assert!(place(&flat, "tie") < place(&flat, "toe"), "{flat:?}");
}

#[test]
fn latinime_threshold_gates_autocorrection_and_the_preview_is_cheap() {
    let mut lexicon = loaded(with_frequencies(), "en");
    lexicon.set_keyboard_rows(&QWERTY);
    // Clear transposition of a frequent word: corrected.
    assert_eq!(corrected(&lexicon, "wnats"), "wants");
    // Distant substitution towards rare words: below the modest threshold.
    assert_eq!(lexicon.best_correction("tex", ""), None);
    // Preview (per keystroke): frequency list / stems / learned / core only.
    assert_eq!(lexicon.correction_preview("teh", "").as_deref(), Some("the"));
    assert_eq!(lexicon.correction_preview("wnats", "").as_deref(), Some("wants")); // in the list
                                                                                   // An inflection only Hunspell knows is found at Space, not in the preview.
    assert_eq!(lexicon.correction_preview("hleped", ""), None);
    assert_eq!(corrected(&lexicon, "hleped"), "helped");
}

#[test]
fn where_the_finger_landed_decides_between_neighbours() {
    // "bst": s touches both a (left) and e (up-right). The touch point
    // inside the s key says which slip it was (LatinIME uses distances from
    // the touch point to key centres the same way).
    let mut lexicon = loaded(fixtures(), "en");
    lexicon.set_keyboard_rows(&QWERTY);
    lexicon.set_touch_offsets(&[(0.0, 0.0), (-0.40, 0.05), (0.0, 0.0)]); // left edge of s
    assert_eq!(lexicon.suggestions("bst", "", 3)[0], "bat");
    lexicon.set_touch_offsets(&[(0.0, 0.0), (0.30, -0.42), (0.0, 0.0)]); // top-right edge of s
    assert_eq!(lexicon.suggestions("bst", "", 3)[0], "bet");
    lexicon.set_touch_offsets(&[]); // unknown: both offered
    assert!(lexicon.suggestions("bst", "", 3).len() >= 2);
}

#[test]
fn prefix_completions_use_dictionary_and_core_words() {
    let lexicon = loaded(fixtures(), "en");
    assert!(lexicon.suggestions("hel", "", 3).contains(&"hello".to_string()));
    // Acronyms and comment lines are not completion candidates.
    assert!(!lexicon.suggestions("na", "", 3).contains(&"nasa".to_string()));
    assert!(!lexicon.suggestions("ind", "", 3).contains(&"indented".to_string()));
}

#[test]
fn learned_words_rank_first_and_survive_reload() {
    let paths = Paths { learning: Some(temp_dir("learned")), ..fixtures() };
    {
        let mut lexicon = loaded(paths.clone(), "en");
        for _ in 0..3 {
            lexicon.learn_word_with_context("helsinki", "");
        }
    } // saved when dropped
    assert_eq!(loaded(paths, "en").suggestions("hel", "", 3)[0], "helsinki");

    // Saving runs off the typing thread; the same lexicon loading again waits for it.
    let paths = Paths { learning: Some(temp_dir("background")), ..fixtures() };
    let mut first = loaded(paths.clone(), "en");
    for _ in 0..16 {
        first.learn_word_with_context("helsinki", ""); // the 16th saves
    }
    first.wait_for_learning_writes();
    assert_eq!(loaded(paths, "en").suggestions("hel", "", 3)[0], "helsinki");
}

#[test]
fn learned_words_are_bounded_like_latinime_user_history() {
    // A word typed once among more than LatinIME keeps goes first; words
    // typed often stay. An unbounded list is cut on load.
    let name = |mut i: usize| {
        let mut word = String::from("zq");
        for _ in 0..4 {
            word.push((b'a' + (i % 26) as u8) as char);
            i /= 26;
        }
        word
    };
    let rare = MAX_LEARNED_WORDS * 6 / 5 + 100;
    let mut text = String::new();
    for i in 0..rare + 50 {
        text += &format!("w\t{}\t{}\n", name(i), if i < rare { 1 } else { 5 });
    }
    text += "w\thelsinki\t3\n";
    for i in 0..MAX_LEARNED_PAIRS * 6 / 5 {
        text += &format!("p\tthe\t{}\t{}\n", name(i), if i < 10 { 7 } else { 1 });
    }
    let dir = temp_dir("bounded");
    std::fs::write(dir.join("en.tsv"), text).unwrap();
    {
        let mut lexicon = loaded(Paths { learning: Some(dir.clone()), ..fixtures() }, "en");
        assert_eq!(lexicon.suggestions("hel", "", 3)[0], "helsinki");
        // Learning goes on: new words fill the room up to the limit again.
        for _ in 0..20 {
            lexicon.learn_word_with_context("helsinki", "the");
        }
    }
    let saved = store::parse(&std::fs::read_to_string(dir.join("en.tsv")).unwrap());
    let words: HashMap<&str, u32> = saved.words.iter().map(|(word, count)| (word.as_str(), *count)).collect();
    assert!((MAX_LEARNED_WORDS..=MAX_LEARNED_WORDS + 1).contains(&words.len()), "{}", words.len());
    for i in rare..rare + 50 {
        assert_eq!(words[name(i).as_str()], 5);
    }
    assert_eq!(words["helsinki"], 23);
    let pairs: HashMap<&str, u32> = saved.pairs.iter().map(|(_, word, count)| (word.as_str(), *count)).collect();
    assert!(pairs.len() <= MAX_LEARNED_PAIRS + 1, "{}", pairs.len());
    for i in 0..10 {
        assert_eq!(pairs[name(i).as_str()], 7);
    }
    assert_eq!(pairs["helsinki"], 20);
}

#[test]
fn switching_language_keeps_only_one_dictionary() {
    let mut lexicon = loaded(fixtures(), "en");
    assert!(lexicon.has_system_dictionary());
    lexicon.set_language("ru"); // the fixture has no ru_RU
    assert!(lexicon.wait_for_dictionary(None));
    assert!(!lexicon.has_system_dictionary());
    assert_eq!(lexicon.language(), "ru");
    assert_eq!(corrected(&lexicon, "првиет"), "привет");
}

#[test]
fn omitted_apostrophe_is_an_almost_free_edit() {
    // LatinIME treats a left-out apostrophe as an intentional omission
    // (nearly free), so "dont" is "don't", not a distant real word.
    let lexicon = latinime("en");
    assert_eq!(corrected(&lexicon, "dont"), "don't");
    assert_eq!(corrected(&lexicon, "isnt"), "isn't"); // not "inst"
    assert_eq!(corrected(&lexicon, "thats"), "that's"); // not "that"
    assert_eq!(corrected(&lexicon, "youre"), "you're"); // not "your"
                                                        // The dictionary's own spelling, capital included.
    assert_eq!(corrected(&lexicon, "ive"), "I've"); // not "vie"
    assert_eq!(corrected(&lexicon, "im"), "I'm"); // two letters
    assert_eq!(lexicon.correction_preview("dont", "").as_deref(), Some("don't")); // cheap path too
                                                                                  // A real word stays, but the strip offers the contraction.
    assert_eq!(lexicon.best_correction("cant", ""), None);
    assert!(lexicon.suggestions("cant", "", 3).contains(&"can't".to_string()));
}

#[test]
fn english_capital_only_words_are_capitalised() {
    let lexicon = latinime("en");
    assert_eq!(corrected(&lexicon, "i"), "I");
    assert_eq!(corrected(&lexicon, "monday"), "Monday");
    for word in ["me", "it", "the"] {
        assert_eq!(lexicon.best_correction(word, ""), None);
    }
}

#[test]
fn ukrainian_apostrophe_is_restored() {
    let lexicon = latinime("uk");
    for (typed, word) in [("пять", "п'ять"), ("мясо", "м'ясо"), ("звязок", "зв'язок"), ("обєкт", "об'єкт"), ("память", "пам'ять")]
    {
        assert_eq!(corrected(&lexicon, typed), word);
    }
    assert_eq!(lexicon.correction_preview("пять", "").as_deref(), Some("п'ять"));
    // г typed for ґ (ґ sits behind г on the keyboard).
    assert_eq!(corrected(&lexicon, "ганок"), "ґанок");
    // A typographic apostrophe is the same word.
    assert!(lexicon.has_word("пʼять"));
}

#[test]
fn german_umlauts_digraphs_and_sharp_s() {
    // LatinIME: a base letter matches its accented forms almost for free
    // (u ~ ü), and German digraphs ue/oe/ae stand for ü/ö/ä.
    let lexicon = latinime("de");
    let cases = [
        ("uber", "über"), // not "aber"
        ("ueber", "über"),
        ("fur", "für"),
        ("naturlich", "natürlich"),
        ("grosse", "große"),
        ("strasse", "Straße"), // a noun
        ("grusse", "Grüße"),   // ü and ß at once
        ("hasu", "Haus"),      // nouns keep their capital
    ];
    for (typed, word) in cases {
        assert_eq!(corrected(&lexicon, typed), word);
    }
    assert_eq!(lexicon.best_correction("schon", ""), None); // a word in its own right
                                                            // As Gboard does: "haus" + Space stays "haus", but "Haus" is offered first.
    assert_eq!(lexicon.best_correction("haus", ""), None);
    assert_eq!(lexicon.suggestions("haus", "", 3)[0], "Haus");
}

#[test]
fn confidence_grows_with_word_length() {
    // LatinIME normalises the score by length: one wrong letter in a long
    // word is a confident correction, a different letter in a three-letter
    // word is not ("щас" is slang, not a typo of "вас").
    let lexicon = latinime("ru");
    assert_eq!(corrected(&lexicon, "пожалуйсто"), "пожалуйста");
    assert_eq!(corrected(&lexicon, "обьект"), "объект");
    assert_eq!(lexicon.best_correction("щас", ""), None);
    assert_eq!(lexicon.best_correction("еще", ""), None);
    assert_eq!(corrected(&lexicon, "првиет"), "привет"); // transposition still
}

#[test]
fn a_word_missing_from_the_frequency_list_is_rare() {
    // Hunspell knows "hoers", but the frequency list does not: it is rarer
    // than the list's last word, so the swapped letters of "ohers" no longer
    // outweigh the left-out "t" of a common word.
    let lexicon = latinime("en");
    assert!(lexicon.has_word("hoers"));
    assert_eq!(corrected(&lexicon, "ohers"), "others");
    // A swap into an unlisted word with no listed rival is still made.
    assert_eq!(corrected(&lexicon, "hoesr"), "hoers");
}

#[test]
fn several_neighbouring_keys_in_one_word() {
    // LatinIME's proximity search: a sloppy tap can land on the next key
    // more than once per word ("otjerd": j for h, d for s).
    let lexicon = latinime("en");
    assert_eq!(corrected(&lexicon, "otjerd"), "others");
    assert!(lexicon.suggestions("otjerd", "", 3).contains(&"others".to_string()));
    // Two of three letters is too much ("rhw" is not "the").
    assert_eq!(lexicon.best_correction("rhw", ""), None);
    assert_eq!(corrected(&latinime("ru"), "приаеь"), "привет");
}

#[test]
fn bundled_ukrainian_list_has_no_russian_words() {
    // Ukrainian subtitles are full of Russian; "что" and "как" were in the
    // top 40 of the list (tools/drop-foreign-words.py).
    let text = std::fs::read_to_string(repo("data/frequency/uk.txt")).unwrap();
    let words: Vec<&str> = text.lines().collect();
    for russian in ["что", "как", "это", "только", "конечно", "меня", "мне", "спасибо", "хорошо", "сейчас"]
    {
        assert!(!words.contains(&russian), "{russian}");
    }
    for ukrainian in ["що", "як", "це", "тільки", "звичайно", "мене", "мені", "дякую", "добре", "зараз", "п'ять"]
    {
        assert!(words.contains(&ukrainian), "{ukrainian}");
    }
    assert!(words.iter().position(|word| *word == "як").unwrap() < 30);
}

#[test]
fn languages_added_later_correct_with_their_own_words() {
    // 0.7.19 languages, with the bundled lists only (no Hunspell here):
    // accents and elisions are nearly free edits, no English word is
    // offered, and the word pairs predict.
    let cases = [
        ("es", "cancion", "canción"),
        ("es", "tambien", "también"),
        ("es", "senor", "señor"),
        ("fr", "cest", "c'est"),
        ("fr", "jai", "j'ai"),
        ("fr", "tres", "très"),
        ("fr", "deja", "déjà"),
        ("it", "perche", "perché"),
        ("it", "citta", "città"),
        ("pt", "nao", "não"),
        ("pt", "voce", "você"),
        ("pl", "dzien", "dzień"),
        ("pl", "prosze", "proszę"),
        ("nl", "cafe", "café"),
    ];
    let keep = [("es", "hola"), ("es", "esta"), ("fr", "est"), ("it", "ciao"), ("pt", "obrigado"), ("pl", "jest"), ("nl", "zon")];
    let mut failures = Vec::new();
    for language in ["es", "fr", "it", "pt", "pl", "nl"] {
        let lexicon = loaded(bundled(), language);
        for (_, typed, expected) in cases.iter().filter(|case| case.0 == language) {
            let got = lexicon.suggestions(typed, "", 3);
            if !got.contains(&expected.to_string()) {
                failures.push(format!("{language}:{typed}->{got:?}"));
            }
        }
        for (_, typed) in keep.iter().filter(|case| case.0 == language) {
            assert_eq!(lexicon.best_correction(typed, ""), None, "{typed}");
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    let spanish = loaded(bundled(), "es");
    assert!(spanish.suggestions("graci", "", 3).contains(&"gracias".to_string()));
    assert!(!spanish.suggestions("th", "", 3).contains(&"the".to_string())); // no English
    let french = loaded(bundled(), "fr");
    assert!(french.suggestions("aujour", "", 3).contains(&"aujourd'hui".to_string()));
    assert_eq!(french.next_words("je", 3).len(), 3);
}

#[test]
fn bundled_word_pairs_predict_the_next_word() {
    // Gboard ships a language model: "I" is followed by "have" and "am"
    // before anything was learned. The pairs come from CC BY-SA / CC BY
    // corpora (tools/build-bigrams.py); what the user typed comes first.
    let cases = [
        ("en", "i", "have"),
        ("en", "i", "am"),
        ("en", "thank", "you"),
        ("de", "ich", "bin"),
        ("de", "guten", "Tag"), // a German noun keeps its capital
        ("ru", "я", "не"),
        ("ru", "потому", "что"),
        ("uk", "я", "не"),
        ("uk", "тому", "що"),
    ];
    for language in ["en", "de", "ru", "uk"] {
        let lexicon = loaded(bundled(), language);
        for (_, previous, next) in cases.iter().filter(|case| case.0 == language) {
            let got = lexicon.next_words(previous, 3);
            assert!(got.contains(&next.to_string()), "{previous}: {got:?}");
        }
    }
    let mut lexicon = loaded(bundled(), "en");
    assert!(lexicon.next_words("", 3).is_empty());
    lexicon.learn_word_with_context("love", "i");
    assert_eq!(lexicon.next_words("i", 3)[0], "love");
    lexicon.forget_word("have");
    assert!(!lexicon.next_words("i", 3).contains(&"have".to_string()));
    assert_eq!(lexicon.next_words("i", 3).len(), 3);
}

#[test]
fn learned_next_words_follow_learning_and_forgetting() {
    let mut lexicon = loaded(fixtures(), "en");
    assert!(lexicon.next_words("dear", 3).is_empty());
    lexicon.learn_word_with_context("john", "dear");
    assert_eq!(lexicon.next_words("dear", 3), ["john"]);
    lexicon.learn_word_with_context("anna", "dear");
    lexicon.learn_word_with_context("anna", "dear");
    assert_eq!(lexicon.next_words("dear", 3), ["anna", "john"]);
    lexicon.unlearn_word_with_context("john", "dear");
    assert_eq!(lexicon.next_words("dear", 3), ["anna"]);
    lexicon.learn_word_with_context("john", "dear");
    lexicon.forget_word("anna");
    assert_eq!(lexicon.next_words("dear", 3), ["john"]);
    lexicon.clear_learning();
    assert!(lexicon.next_words("dear", 3).is_empty());
}

#[test]
fn listed_words_hunspell_lacks_are_kept() {
    // The frequency list has words the dictionary lacks: chat words ("окей",
    // "naja"), names, British spellings. They stay as typed; only a nearly
    // free fix (a left-out apostrophe) is still made.
    let lexicon = latinime("en");
    assert!(!lexicon.has_word("honour"));
    assert!(lexicon.listed_but_not_in_dictionary("honour"));
    assert_eq!(lexicon.best_correction("honour", ""), None); // not "honor"
    assert_eq!(corrected(&lexicon, "honr"), "honor");
    assert_eq!(corrected(&lexicon, "thats"), "that's");
    assert!(!lexicon.suggestions("hono", "", 3).contains(&"honour".to_string()));
    // A swap into an unlisted word needs more than three letters.
    assert!(lexicon.has_word("mog"));
    assert_eq!(lexicon.best_correction("omg", ""), None);
}

#[test]
fn words_run_together_are_split() {
    // LatinIME's space omission and mistyped space: Space between two words
    // left out, or a letter above the space bar typed for it.
    let lexicon = latinime("en");
    assert_eq!(corrected(&lexicon, "andthe"), "and the");
    assert_eq!(corrected(&lexicon, "andbthe"), "and the");
    assert_eq!(corrected(&lexicon, "mondayand"), "Monday and"); // dictionary forms
    assert!(lexicon.suggestions("andthe", "", 3).contains(&"and the".to_string()));
    // A one-letter word run into the next one ("вобщем"), rather than a
    // stray first letter.
    assert_eq!(corrected(&latinime("ru"), "вобщем"), "в общем");
    // German writes compounds as one word: no "schon Haus".
    let german = latinime("de");
    assert_eq!(corrected(&german, "aberschon"), "aber schon");
    assert_ne!(corrected(&german, "schonhaus"), "schon Haus");
}

#[test]
fn words_of_another_enabled_language_are_not_corrected() {
    // Gboard's multilingual typing: with German enabled next to English,
    // "danke" typed on the English layout is German, not a typo of "dance".
    let mut lexicon = latinime("en");
    assert_eq!(corrected(&lexicon, "danke"), "dance");
    assert_eq!(corrected(&lexicon, "sind"), "Sind");
    lexicon.preload_foreign_words("de");
    lexicon.set_companion_languages(&["de", "en"]);
    assert_eq!(lexicon.best_correction("danke", ""), None);
    assert_eq!(lexicon.best_correction("nicht", ""), None);
    assert_eq!(lexicon.correction_preview("bitte", ""), None);
    assert_eq!(lexicon.best_correction("sind", ""), None); // no capital "Sind" either
    assert!(lexicon.known_in_companion_language("Danke"));
    // English typos are still English typos.
    assert_eq!(corrected(&lexicon, "dont"), "don't");
    lexicon.set_companion_languages(&[]);
    assert_eq!(corrected(&lexicon, "danke"), "dance");
}

#[test]
fn a_nearly_free_fix_in_the_active_language_beats_another_languages_word() {
    // Ukrainian layout, Russian enabled too: "привет" is Russian and stays,
    // but "пять" is far more likely "п'ять" with the apostrophe left out
    // (the layout says which language is being typed).
    let mut lexicon = latinime("uk");
    assert_eq!(corrected(&lexicon, "привет"), "привіт");
    lexicon.preload_foreign_words("ru");
    lexicon.set_companion_languages(&["ru"]);
    assert!(lexicon.known_in_companion_language("пять"));
    assert_eq!(lexicon.best_correction("привет", ""), None);
    assert_eq!(corrected(&lexicon, "пять"), "п'ять");
}

#[test]
fn what_the_qt_version_learned_carries_over() {
    let dir = std::env::temp_dir().join(format!("tastra-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Already learned here: kept, the higher count wins.
    std::fs::write(dir.join("ru.tsv"), "w\thello\t20\nw\tкот\t4\nu\tTastra\n").unwrap();
    let entries = crate::qtsettings::parse(include_str!("../../tests/data/qt-tastra.conf"));
    let mut written = import_qt_learning(&dir, &entries);
    written.sort();
    assert_eq!(written, ["en", "ru"]);

    let ru = store::parse(&std::fs::read_to_string(dir.join("ru.tsv")).unwrap());
    let mut words = ru.words.clone();
    words.sort();
    assert_eq!(words, [("don't".to_string(), 1), ("hello".into(), 20), ("кот".into(), 4), ("привет".into(), 3)]);
    let mut pairs = ru.pairs.clone();
    pairs.sort();
    // "как\tдела" is not a pair key (those are joined with U+001F).
    assert_eq!(pairs, [("я".to_string(), "тебя".to_string(), 2)]);
    let mut forgotten = ru.forgotten.clone();
    forgotten.sort();
    assert_eq!(forgotten, ["x, y", "превет"]);
    let mut user = ru.user_words.clone();
    user.sort();
    assert_eq!(user, ["Tastra", "Ольденбург"]);

    // Schema 1: counts below promotion.
    let en = store::parse(&std::fs::read_to_string(dir.join("en.tsv")).unwrap());
    let mut words = en.words.clone();
    words.sort();
    assert_eq!(words, [("a".to_string(), PROMOTION_COUNT - 1), ("b".into(), PROMOTION_COUNT - 1)]);
    assert_eq!(en.pairs, [("good".to_string(), "morning".to_string(), 4)]);

    // And the lexicon reads it.
    let mut lexicon = Lexicon::new(Paths { learning: Some(dir.clone()), ..Paths::default() });
    lexicon.set_language("ru");
    assert!(lexicon.has_word("Ольденбург"));
    assert!(lexicon.has_word("привет"));
    let _ = std::fs::remove_dir_all(&dir);
}
