# Tastra in Rust (branch `rust`)

The keyboard is being rewritten in Rust: lighter, and able to run on
compositors other than KWin. The Qt version (`src/`, branch `main`) stays the
one to use until this one has caught up; both live in this branch for now, so
that the data in `data/` and the Qt tests can be carried over.

## Layout

| Crate | What it is |
| --- | --- |
| `crates/tastra-core` | Keyboard logic: layouts, key geometry and hit testing, what a key press does, the slide, when the panel shows. No Wayland, no pixels, no dependencies. |
| `crates/tastra-render` | Draws the keyboard on the CPU with tiny-skia, straight into the `wl_shm` pixel format. Letters are glyph outlines from the system font (ttf-parser). |
| `crates/tastra-wayland` | The program `tastra`. One module per kind of compositor: `kwin` (`zwp_input_method_v1` + `zwp_input_panel_v1`). wlroots (`layer-shell` + `input-method-v2`) comes next. |

No UI toolkit. The Wayland side uses `wayland-client` and `wayland-protocols`
directly rather than smithay-client-toolkit: the toolkit has neither of the
two KWin protocols, and without it the program links only to libc.

## What works (0.8.0-dev)

- KWin: the panel at the bottom of the screen, drawn at the fractional scale.
- English QWERTY; letters, comma, full stop, space, Shift (one letter),
  Backspace, Enter; touch (two-thumb rollover, sliding to a neighbour) and mouse.
- The slide in and out, as in 0.7.22: 200 ms times Plasma's animation speed,
  the application rises with the panel; 250 ms of grace before hiding.

Not yet: everything else of the Qt version (suggestions, autocorrection,
swipe, other languages, emoji, clipboard, voice, settings, themes), key repeat.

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
cargo run --release -p tastra-render --example preview -- kb.png 1707 1.5
```

`crates/tastra-wayland/tests/kwin_panel.rs` runs the real program against a
small compositor that plays KWin's part of the two protocols; with
`TASTRA_TEST_DUMP=<dir>` it keeps the pictures the keyboard sent.

`TASTRA_FONT=/path/to/font.ttf` picks the font (default: fontconfig's sans-serif).
