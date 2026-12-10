# Tastra in Rust (branch `rust`)

The keyboard is being rewritten in Rust: lighter, and able to run on
compositors other than KWin. The Qt version (`src/`, branch `main`) stays the
one to use until this one has caught up; both live in this branch for now, so
that the data in `data/` and the Qt tests can be carried over.

## Layout

| Crate | What it is |
| --- | --- |
| `crates/tastra-core` | Keyboard logic: `model` (languages, layouts, Shift, symbols, long-press choices), `board` (touches, held keys, repeat, automatic Shift, the strip of suggestions), `engine` (what typing does to the text: composing, corrections, held spaces; port of `typingengine.cpp`), `lexicon` (words; port of `locallexicon.cpp`, in progress), `capsmode`, `geometry`, the slide, when the panel shows. No Wayland, no pixels, no dependencies. |
| `crates/tastra-render` | Draws the keyboard on the CPU with tiny-skia, straight into the `wl_shm` pixel format. Letters are glyph outlines from the system font (ttf-parser). |
| `crates/tastra-wayland` | The program `tastra`. One module per kind of compositor: `kwin` (`zwp_input_method_v1` + `zwp_input_panel_v1`). wlroots (`layer-shell` + `input-method-v2`) comes next. |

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
- Touch (two-thumb rollover, sliding to a neighbour) and mouse.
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
- Words so far: the built-in core words and typos of en/de/uk/ru and what
  the user typed in this run (kept in memory only).

The engine is tested against a model of a GTK 3 / Firefox text field behind
KWin (`crates/tastra-core/tests/clientsim.rs`, port of `tst_clientsim.cpp`):
13 of its 15 scenarios; the other two wait for the glide decoder and the
voice command parser.

Not yet: frequency lists and bundled word pairs, the spelling dictionary,
corrections by key distance, storing what was learned, swipe typing from the
finger's path, wrong-layout detection, emoji, clipboard, editing panel,
voice, settings and their storage (languages, layouts, themes), split and
one-handed layouts, Morse, sounds, interface translations.

## How it stays light

- The keyboard is drawn once into a canvas; a key press redraws one key
  (about 0.04 ms) and copies only that rectangle into the buffer.
- The slide draws nothing: each frame copies the top rows of the canvas.
- The event loop sleeps in `poll` with no timeout when nothing moves.
- Release build: about 1 MB, links to libc only.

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
