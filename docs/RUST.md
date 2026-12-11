# Tastra in Rust (branch `rust`)

The keyboard is being rewritten in Rust: lighter, and able to run on
compositors other than KWin. The Qt version (`src/`, branch `main`) stays the
one to use until this one has caught up; both live in this branch for now, so
that the data in `data/` and the Qt tests can be carried over.

## Layout

| Crate | What it is |
| --- | --- |
| `crates/tastra-core` | Keyboard logic: `model` (languages, layouts, Shift, symbols, long-press choices), `board` (touches, held keys, repeat, automatic Shift, the strip of suggestions), `settings` (the file; `qtsettings` reads the Qt version's), `settings_screen`, `emoji` (the catalog), `emoji_panel`, `clipboard`, `clipboard_panel`, `editing_panel`, `engine` (what typing does to the text: composing, corrections, held spaces; port of `typingengine.cpp`), `lexicon` (words; port of `locallexicon.cpp`), `glide` (path geometry), `hunspell` (libhunspell, loaded with `dlopen`), `capsmode`, `geometry`, the slide, when the panel shows. No Wayland, no pixels, no crates. |
| `crates/tastra-render` | Draws the keyboard on the CPU with tiny-skia, straight into the `wl_shm` pixel format. Letters are glyph outlines from the system font (ttf-parser); emoji are the colour font's PNG pictures, scaled once per size. |
| `crates/tastra-wayland` | The program `tastra`. One module per kind of compositor: `kwin` (`zwp_input_method_v1` + `zwp_input_panel_v1`), with `datacontrol` (clipboard) and `fakeinput` (shortcuts). wlroots (`layer-shell` + `input-method-v2`) comes next. |

No UI toolkit. The Wayland side uses `wayland-client` and `wayland-protocols`
directly rather than smithay-client-toolkit: the toolkit has neither of the
two KWin protocols, and without it the program links only to libc.

## What works (0.8.0-dev)

- KWin: the panel at the bottom of the screen, drawn at the fractional scale.
- The ten languages of the Qt version with Gboard's layouts (English,
  Deutsch, Українська, Русский on at first; the globe key goes through them),
  the other letter layouts (QWERTZ, AZERTY, Dvorak, Colemak) in the model.
- Shift: one letter, caps lock, and by itself at the start of a sentence
  (LatinIME's rules; not in password, address, number or terminal fields).
- The symbol pages "?123" and "=\<" with the language's currency.
- Long press: the key's choices (digits and symbols by place, ß ё ґ, accented
  letters, punctuation on the full stop); slide to pick. Hints in the corners.
- Backspace deletes on touch and repeats while held.
- Touch (two-thumb rollover) and mouse.
- The slide in and out, as in 0.7.22: 200 ms times Plasma's animation speed,
  the application rises with the panel; 250 ms of grace before hiding.
- Typing as in the Qt version (`engine`): the word being typed is composed
  in the field's preedit; Space corrects it and holds the space, Backspace
  right after gives back what was typed; two Spaces make ". "; punctuation
  swaps with the held space ("word ," -> "word, "); Backspace into a word
  takes it up again; typing on an old word composes it again; a word
  composed when Firefox switches its text input off and on is put back.
  Password, address, number and terminal fields are typed plainly.
- The strip above the keys: completions of the word, what Space will make of
  it (in the accent colour, in the middle), the next word, the phrase the
  user habitually types next. Tap to take one.
- Words (`lexicon`, the whole of `locallexicon.cpp`): Hunspell says what a
  word is; the bundled frequency lists give completions and how sure a
  correction is, the bundled word pairs the next word. Corrections by
  LatinIME's error model: swapped, doubled and left-out letters, slips to a
  neighbouring key weighted by where in the key the finger landed, several
  slips in one word, left-out apostrophes and accents ("dont", "uber",
  "strasse"), two words run together ("ofthe", "thisnis"). Words of
  another enabled language of the same script are left alone; a word typed
  in the wrong layout ("ghbdtn") is offered in the right one and switches
  the language. The personal dictionary file, the block list, forgetting a
  suggestion.
- What is learned (words, pairs, the personal dictionary) is kept in
  `~/.local/share/tastra/learned/<lang>.tsv`, written off the typing thread
  every 16 words, on leaving a field, on a language change and on SIGTERM.
- Glide typing: the finger's path against each word's ideal path
  (SHARK2 / LatinIME style); the other readings are offered in the strip,
  one Backspace erases the glided word. A glide starts after half a key
  (0.9 of a key right after typing); a short slide that reads as no word
  types the key it began on.

Where the words come from: `TASTRA_DATA_DIR`, then `../share/tastra` next to
the program, `~/.local/share/tastra`, `/usr/share/tastra` (each with
`frequency/`, `bigrams/`, `blocklist/`); dictionaries from
`TASTRA_DICTIONARY_DIRS` or `~/.local/share/tastra/dictionaries`,
`/usr/share/hunspell`, `/usr/share/myspell/dicts`. Without libhunspell or a
dictionary the keyboard still completes and predicts, but corrects only the
built-in typos.

The engine is tested against a model of a GTK 3 / Firefox text field behind
KWin (`crates/tastra-core/tests/clientsim.rs`, port of `tst_clientsim.cpp`):
14 of its 15 scenarios; the last waits for the voice command parser.

The lexicon answers exactly as the Qt one: 36 000 typing cases (Space, the
preview, the strip, next words; en, de, ru, uk with Hunspell) and 2400
glides gave the same output in both (`tools/parity`). Measured with
`cargo run --release -p tastra-core --example eval` (LibreOffice
dictionaries): typos from noisy taps corrected 91.8-93.7 %, wrongly
0.35-0.64 %; two words without the space split in 96-98 % (German 67 %);
of 2700 valid words per language none changed; glides read 87.1 %.

- Settings (`settings`, `settings_screen`): kept in
  `~/.config/tastra/settings.conf` (`key = value`, the Qt version's keys).
  The gear at the left of the strip opens them over the keys (scrolled with
  a finger, the arrow closes): languages on and off, the letter layout,
  the globe key, key hints, long-press delay, key size, the slide, theme
  (system / light / dark / AMOLED, from Plasma's colours for "system"),
  theme colour, gradient, key borders, suggestions, next word, phrases,
  block offensive words, autocorrect, auto-capitalization, double-space
  period, auto-space after punctuation, glide typing, learning (and
  clearing it), underlining the word being typed. The language chosen with
  the globe is kept.
- The first start takes over the Qt version's settings
  (`~/.config/tastra/tastra.conf`, or V3 Keyboard's) and what it learned
  (`learning/<lang>/…`, `dictionary/<lang>` in that file, merged into
  `learned/<lang>.tsv`). The Qt file is only read; after that the two
  versions keep their own settings.

- The interface in English, German, Russian or Ukrainian (the Qt
  version's `data/i18n`, built in; "system" follows `LANGUAGE`/`LANG`).
- The strip as in the Qt version: with a correction, what was typed, the
  correction in the middle, the best other word; an unknown word first.
  Taking a typed word the dictionary does not know offers
  "＋ Add “word” to dictionary"; a long press on a suggestion removes it.
- The gesture trail (accent colour, 6 px).
- Split, compact left and right keyboards; the number row (the symbol pages
  keep the height, with taller keys).

- Emoji: the panel (search field, categories, a grid scrolled with a
  finger, skin tones on a long press, "ABC" and Backspace), the emoji key,
  the fast-access row, an emoji suggested for the typed word, Gboard's
  search typed on the letters, the comma's long press (emoji, settings, one
  hand). The list is Unicode's `emoji-test.txt` (Arch: `unicode-emoji`;
  without it the Qt version's ~55), sorted by Unicode's groups; keywords
  are `data/emoji/<lang>.tsv`. Colour pictures come from Noto Color Emoji
  (CBDT/PNG; sbix too), the file mapped into memory; sequences (flags,
  skin tones, families) are shaped by HarfBuzz, loaded with `dlopen`.

- Clipboard through `ext-data-control-v1` (KWin gives an input panel no
  focus): the toolbar in an empty strip (clipboard, emoji), the clipboard
  panel (what is copied now, Paste, Clear history; the history for an hour,
  pinned items kept, a long press pins, × removes, images as PNG pictures),
  a fresh copy and the addresses, numbers and dates in it offered in the
  strip for a minute; password managers' secrets are pasted but never kept.
  An image from the history goes on the clipboard and Ctrl+V pastes it; an
  image copied in the last minute is offered in the strip as a picture.

- Text-editing panel (the Qt version's, Gboard's): arrows, Home, End,
  Select (the arrows then extend the selection with Shift), Select all,
  Copy, Cut, Paste, Undo, Redo, Delete, Backspace. Shortcuts go through
  KWin's `org_kde_kwin_fake_input` (`fakeinput.rs`, bindings generated
  from `protocols/fake-input.xml`; keysyms from version 6, key codes
  before); without it Copy and Cut take the selection the field reports.
  In a terminal Copy is Ctrl+Shift+C; nothing is copied from a password.
- Toolbar: clipboard, emoji, text editing (default), settings and
  one-handed when chosen; ••• at the right of the words shows it in their
  place, ‹ brings them back.

- Sliding left from Backspace deletes word by word (with KWin's fake input
  it selects the words, sliding back takes them out, the release deletes;
  otherwise a character a step).
- Shortcuts from `~/.config/tastra/shortcuts.txt` (the Qt version's file):
  the expansion comes first in the strip.
- Morse code layout (Gboard's; every language with its letters, the Qt
  version's tables): a big dot and dash three rows high, the strip shows
  the code with its sign and the signs it can still become (tap one to
  type it); a pause (character timeout), Space or any other key sends the
  sign, Backspace takes back a dot or dash; word timeout and key repeat in
  the settings.
- Settings → Dictionary: the personal dictionary and the shortcuts as
  lists (tap one to remove it) and "＋ Add word": the word, then an
  optional shortcut, typed on the keys in place of the strip (✓ or Enter
  goes on, ✕ adds nothing).

- Key popups: the pressed key bigger above it (Settings → Key popups);
  where it was is drawn again on release (background, the keys there and
  the strip), not the whole keyboard.
- Sound on keypress with its volume (the Qt version's WAV files, built
  in): PulseAudio's simple API, which PipeWire serves too, loaded with
  `dlopen` (`libpulse-simple.so.0`, Arch package `libpulse`) on the first
  sound; a thread writes the samples, the stream closes after 5 quiet
  seconds. Without the library the settings do not offer it.

- Background photo (Gboard "My themes", the Qt version's): the newest 30
  JPEG and PNG pictures of the pictures folder (`XDG_PICTURES_DIR`, else
  `~/Pictures`) to choose from in the settings, and its brightness. PNG is
  decoded by tiny-skia, JPEG by libturbojpeg (Arch package
  `libjpeg-turbo`) loaded with `dlopen`, at the smallest eighth that
  covers the panel; the picture is cut to fill it once and kept.

- Resize (the toolbar's ⇕, in it by default as in the Qt version): a
  frame over the keys; dragging its top bar changes the key size, Reset
  goes back to 100 %, ✓ closes it.

Not yet: voice and voice commands.

## How it stays light

- The keyboard is drawn once into a canvas; a key press redraws one key
  (about 0.04 ms) and copies only that rectangle into the buffer.
- The slide draws nothing: each frame copies the top rows of the canvas.
- The event loop sleeps in `poll` with no timeout when nothing moves.
- Release build: links to libc only; libhunspell and libharfbuzz are
  loaded at run time if they are there.
- One language in memory: the lexicon with its Hunspell dictionary takes
  15 MB (en), 29 MB (ru), 44 MB (de), 55 MB (uk); it loads on its own
  thread in 0.2-2 s.

## Build, test, try

```
cargo test                         # logic + the keyboard against a test compositor
cargo clippy --all-targets -- -D warnings
scripts/tastra-rs-install.sh       # builds, installs ~/.local/bin/tastra-rs + desktop file
cargo run --release -p tastra-render --example preview -- kb.png 1707 1.5 popup   # or en, ru, symbols
```

`crates/tastra-wayland/tests/kwin_panel.rs` runs the real program against a
small compositor that plays KWin's part of the two protocols; with
`TASTRA_TEST_DUMP=<dir>` it keeps the pictures the keyboard sent.

`TASTRA_FONT=/path/to/font.ttf` picks the font (default: fontconfig's sans-serif).
