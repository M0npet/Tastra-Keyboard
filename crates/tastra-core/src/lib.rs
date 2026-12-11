// SPDX-License-Identifier: GPL-3.0-or-later

//! Keyboard logic shared by every backend. Nothing here knows about Wayland
//! or pixels: sizes are logical pixels, time is milliseconds.

pub mod board;
pub mod capsmode;
pub mod clipboard;
pub mod clipboard_panel;
pub mod editing_panel;
pub mod emoji;
pub mod emoji_panel;
pub mod engine;
pub mod geometry;
pub mod glide;
pub mod hunspell;
pub mod i18n;
pub mod lexicon;
pub mod model;
pub mod morse;
pub mod qtsettings;
pub mod reveal;
pub mod settings;
pub mod settings_screen;
pub mod shortcuts;
pub mod visibility;
