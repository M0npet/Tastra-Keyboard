// SPDX-License-Identifier: GPL-3.0-or-later

//! Draws the keyboard to a PNG and times it:
//! `cargo run --release -p tastra-render --example preview -- out.png [width] [scale] [state]`
//! where state is `en`, `ru`, `symbols`, `popup`, `typing` (a word being typed),
//! `settings`, `settings-theme` (scrolled to the theme), `light`, `teal`, `ocean`,
//! `clipboard` (the panel), `clipboard-strip` (a fresh copy in the strip),
//! `emoji` (the panel), `emoji-tones`, `emoji-search`, `emoji-row` (the row,
//! the emoji key and an emoji suggested for "pizza"), `editing` (the text-editing
//! panel), `image-chip` (a fresh `$CLIP_PNG` in the strip), `toolbar` (every
//! toolbar button), `morse` (the Morse layout with "•—" keyed),
//! `key-preview` ("e" held), `resize` (the resize frame), `photo` and `settings-photo` (pictures from
//! `$PICTURES`), `word-entry` (adding a word), `settings-dictionary` (the personal dictionary and shortcuts); `typing` shows ••• after the words. Emoji from
//! `$EMOJI_TEST` (an emoji-test.txt) or the system's.

use std::time::Instant;

use tastra_core::board::Board;
use tastra_core::geometry::Metrics;
use tastra_core::lexicon::Paths;
use tastra_core::model::Action;
use tastra_core::settings::Settings;
use tastra_render::{Canvas, EmojiFont, Font, Palette, Renderer};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "tastra-preview.png".into());
    let width: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(1707);
    let scale: f32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(1.5);
    let state = args.next().unwrap_or_default();

    let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let emoji_test = std::env::var_os("EMOJI_TEST").map(Into::into).or_else(tastra_core::emoji::system_file);
    let mut board =
        Board::new(Paths { emoji: vec![data.join("emoji")], frequency: vec![data.join("frequency")], emoji_test, ..Paths::default() });
    if state == "emoji-row" {
        board.apply_settings(Settings { emoji_row: true, show_emoji_key: true, ..Settings::default() });
    }
    board.resize(width, Metrics::for_screen(width, width * 5 / 8));
    let centre = |board: &Board, action: Action| {
        let rect = board.placement().unwrap().keys.iter().find(|placed| placed.key.action == action).unwrap().rect;
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    };
    let tap = |board: &mut Board, action: Action| {
        let (x, y) = centre(board, action);
        board.down(0, x, y, 0);
        board.up(0, 0);
    };
    match state.as_str() {
        "ru" => {
            for _ in 0..3 {
                tap(&mut board, Action::Language);
            }
            tap(&mut board, Action::Shift);
            tap(&mut board, Action::Shift);
        }
        "symbols" => tap(&mut board, Action::Symbols),
        "typing" => {
            board.new_field();
            board.set_surrounding("", 0, 0, 0);
            for key in ["t", "e", "h"] {
                tap(&mut board, Action::Text(key.into()));
            }
        }
        "popup" => {
            let (x, y) = centre(&board, Action::Text("o".into()));
            board.down(0, x, y, 0);
            board.tick(1000);
            let popup = board.popup().unwrap().clone();
            board.moved(0, popup.rect.x + popup.cell * 3.5, y, 1100);
        }
        "settings" | "settings-theme" => {
            let gear = board.gear().unwrap();
            board.down(0, gear.x + 5.0, gear.y + 5.0, 0);
            board.up(0, 0);
            if state == "settings-theme" {
                let screen = board.settings_screen().unwrap();
                let theme = screen.rows.iter().find(|row| row.label == "Theme").unwrap().y;
                let y = screen.view.y + screen.view.h - 5.0;
                board.down(0, 400.0, y, 0);
                board.moved(0, 400.0, y - theme + 20.0, 10);
                board.up(0, 20);
            }
        }
        "emoji" | "emoji-tones" => {
            board.open_emoji();
            if state == "emoji-tones" {
                let people = board.emoji_panel().unwrap().categories.iter().find(|(name, _)| *name == "People").unwrap().1;
                board.down(0, people.x + 5.0, people.y + 5.0, 0);
                board.up(0, 0);
                let cell = board.emoji_panel().unwrap().cell(3);
                board.down(0, cell.x + 5.0, cell.y + 5.0, 0);
                board.tick(1000);
            }
        }
        "emoji-search" => {
            board.start_emoji_search();
            for key in ["h", "e", "a", "r"] {
                tap(&mut board, Action::Text(key.into()));
            }
        }
        "clipboard" | "clipboard-strip" => {
            // A copied picture: `$CLIP_PNG`.
            let png = std::env::var_os("CLIP_PNG").and_then(|path| std::fs::read(path).ok());
            if let Some(png) = png {
                board.clipboard_changed(tastra_core::clipboard::Content::Image(std::rc::Rc::new(png), "image/png".into()), 0);
            }
            board.clipboard_changed(tastra_core::clipboard::Content::Text("Meeting 12.03.2027 at 14:30, call +49 151 2345 6789".into()), 0);
            if state == "clipboard" {
                board.open_clipboard();
            }
        }
        "editing" => {
            board.set_chords(true);
            board.set_surrounding("Hello world", 6, 11, 0);
            board.open_editing();
        }
        "image-chip" => {
            board.set_chords(true);
            let png = std::env::var_os("CLIP_PNG").and_then(|path| std::fs::read(path).ok()).unwrap_or_default();
            board.clipboard_changed(tastra_core::clipboard::Content::Image(std::rc::Rc::new(png), "image/png".into()), 0);
        }
        "toolbar" => {
            board.apply_settings(tastra_core::settings::Settings {
                toolbar_items: Some(["clipboard", "emoji", "text-editing", "one-handed", "settings"].map(String::from).to_vec()),
                ..board.settings().clone()
            });
        }
        "morse" => {
            let mut settings = board.settings().clone();
            settings.layout_variants.insert("en".into(), "morse".into());
            board.apply_settings(settings);
            for key in [Action::MorseDot, Action::MorseDash] {
                tap(&mut board, key);
            }
        }
        "key-preview" => {
            let (x, y) = centre(&board, Action::Text("e".into()));
            board.down(0, x, y, 0);
        }
        "photo" | "settings-photo" => {
            // Pictures from $PICTURES (a folder), the newest behind the keys.
            board.pictures_folder = std::env::var_os("PICTURES").map(Into::into);
            let folder = board.pictures_folder.clone().unwrap_or_else(tastra_core::settings::pictures_folder);
            if let Some(first) = tastra_core::settings::picture_files(&folder).first() {
                board.apply_settings(Settings {
                    theme_image: tastra_core::settings::file_url(first),
                    theme_image_dim: 20,
                    ..board.settings().clone()
                });
            }
            if state == "settings-photo" {
                let gear = board.gear().unwrap();
                board.down(0, gear.x + 5.0, gear.y + 5.0, 0);
                board.up(0, 0);
                let screen = board.settings_screen().unwrap();
                let row = screen.rows.iter().find(|row| matches!(row.kind, tastra_core::settings_screen::RowKind::Photos(_))).unwrap();
                let dy = row.y - 80.0;
                board.down(0, 500.0, 400.0, 0);
                board.moved(0, 500.0, 400.0 - dy, 0);
                board.up(0, 0);
            }
        }
        "resize" => board.toggle_resize(),
        "word-entry" => {
            board.start_word_entry();
            for key in ["o", "l", "d", "e", "n"] {
                tap(&mut board, Action::Text(key.into()));
            }
        }
        "settings-dictionary" => {
            for word in ["Oldenburg", "Tastra", "Minisforum", "KWin", "Plasma", "Wayland", "Hunspell"] {
                board.engine.add_user_word(word);
            }
            board.shortcuts.add("omw", "on my way");
            board.shortcuts.add("ol", "Oldenburg");
            let gear = board.gear().unwrap();
            board.down(0, gear.x + 5.0, gear.y + 5.0, 0);
            board.up(0, 0);
            board.down(0, 500.0, 400.0, 0);
            board.moved(0, 500.0, -9000.0, 0);
            board.up(0, 0);
        }
        "emoji-row" => {
            for key in ["p", "i", "z", "z", "a"] {
                tap(&mut board, Action::Text(key.into()));
            }
        }
        _ => {}
    }
    let mut settings = Settings::default();
    match state.as_str() {
        "light" => settings.theme = "light".into(),
        "teal" => {
            settings.theme = "dark".into();
            settings.theme_color = "#00897b".into();
        }
        "ocean" => {
            settings.theme = "dark".into();
            settings.theme_gradient = "ocean".into();
        }
        "photo" | "settings-photo" => settings = Settings { theme: "dark".into(), ..board.settings().clone() },
        _ => settings.theme = "dark".into(),
    }

    let mut renderer = Renderer::new(Font::system()).with_emoji(EmojiFont::system());
    renderer.set_palette(Palette::from_settings(&settings, false));
    let placement = board.placement().unwrap();
    let px = |logical: u32| (logical as f32 * scale).round() as u32;
    let mut canvas = Canvas::new(px(placement.width), px(placement.height));

    let start = Instant::now();
    renderer.draw(&mut canvas, &board, scale);
    let first = start.elapsed();
    let start = Instant::now();
    renderer.draw(&mut canvas, &board, scale);
    let whole = start.elapsed();
    let start = Instant::now();
    renderer.draw_key(&mut canvas, &board, 3, scale);
    let one = start.elapsed();
    println!("{}x{} px: first drawing {first:?}, whole keyboard {whole:?}, one key {one:?}", canvas.width, canvas.height);

    // PNG wants R, G, B, A.
    for pixel in canvas.data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let size = tiny_skia::IntSize::from_wh(canvas.width, canvas.height).unwrap();
    tiny_skia::Pixmap::from_vec(canvas.data, size).unwrap().save_png(&out).unwrap();
    println!("{out}");
}
