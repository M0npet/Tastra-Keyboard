// SPDX-License-Identifier: GPL-3.0-or-later

//! Draws the keyboard to a PNG and times it:
//! `cargo run --release -p tastra-render --example preview -- out.png [width] [scale]`

use std::time::Instant;

use tastra_core::geometry::{Metrics, Placement};
use tastra_core::keyboard::Keyboard;
use tastra_core::layout::Layout;
use tastra_render::{Canvas, Font, Renderer};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "tastra-preview.png".into());
    let width: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(1707);
    let scale: f32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(1.5);

    let placement = Placement::new(&Layout::english(), width, Metrics::for_screen(width, width * 5 / 8));
    let renderer = Renderer::new(Font::system());
    let px = |logical: u32| (logical as f32 * scale).round() as u32;
    let mut canvas = Canvas::new(px(placement.width), px(placement.height));
    let keyboard = Keyboard { shift: true };

    let start = Instant::now();
    renderer.draw(&mut canvas, &placement, &keyboard, Some(3), scale);
    let whole = start.elapsed();
    let start = Instant::now();
    renderer.draw_key(&mut canvas, &placement, 3, &keyboard, false, scale);
    let one = start.elapsed();
    println!("{}x{} px: whole keyboard {whole:?}, one key {one:?}", canvas.width, canvas.height);

    // PNG wants R, G, B, A.
    for pixel in canvas.data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let size = tiny_skia::IntSize::from_wh(canvas.width, canvas.height).unwrap();
    tiny_skia::Pixmap::from_vec(canvas.data, size).unwrap().save_png(&out).unwrap();
    println!("{out}");
}
