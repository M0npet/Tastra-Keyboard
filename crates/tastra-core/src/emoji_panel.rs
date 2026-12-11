// SPDX-License-Identifier: GPL-3.0-or-later

//! The emoji panel in place of the keys (the Qt version's `EmojiPanel.qml`):
//! the search field, the categories, a grid scrolled with a finger, skin
//! tones on a long press; "ABC" and Backspace below, as in Gboard. The arrow
//! in the strip closes it, as for the settings.

use crate::emoji::{Catalog, ALL, EMOTICONS};
use crate::geometry::Rect;

/// A finger that moves more than this is scrolling, not tapping.
const SLOP: f32 = 10.0;

/// What a finger is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Back,
    Search,
    Category(usize),
    Cell(usize),
    Abc,
    Backspace,
    Tone(usize),
}

/// The skin tones of an emoji, open above it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tones {
    pub choices: Vec<String>,
    pub rect: Rect,
    pub cell: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Touch {
    pointer: i32,
    target: Target,
    x: f32,
    y: f32,
    start_scroll: f32,
    since: u64,
    moved: bool,
    /// The long press opened the tones: the release types nothing.
    held: bool,
}

/// What the panel asks the board to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    Insert(String),
    Backspace,
    StartSearch,
    /// Show this category (the board has the catalog).
    Category(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct EmojiPanel {
    /// "Emoji" and "Search emoji" in the interface language.
    pub title: String,
    pub search_label: String,
    /// The area under the strip.
    pub view: Rect,
    /// The arrow back in the strip.
    pub back: Rect,
    pub search: Rect,
    pub categories: Vec<(&'static str, Rect)>,
    /// The row the categories share.
    categories_row: Rect,
    pub category: &'static str,
    pub glyphs: Vec<String>,
    /// The visible part of the grid.
    pub grid: Rect,
    pub cell_w: f32,
    pub cell_h: f32,
    columns: usize,
    pub scroll: f32,
    pub abc: Rect,
    pub backspace: Rect,
    pub tones: Option<Tones>,
    /// Text faces: wider cells, smaller text.
    pub faces: bool,
    portrait: bool,
    touch: Option<Touch>,
}

impl EmojiPanel {
    /// `view`: the area under the strip; `left`, `width`: the column of the
    /// keys; `gap`: the gap between keys.
    pub fn new(view: Rect, back: Rect, left: f32, width: f32, gap: f32, portrait: bool) -> EmojiPanel {
        let search = Rect { x: left, y: view.y + gap, w: width, h: if portrait { 44.0 } else { 38.0 } };
        let categories_y = search.y + search.h + gap;
        let categories_h = if portrait { 40.0 } else { 34.0 };
        let bottom_h = if portrait { 52.0 } else { 46.0 };
        let bottom_y = view.y + view.h - bottom_h - gap;
        let side = (width * 0.15).min(160.0);
        let grid_y = categories_y + categories_h + gap;
        EmojiPanel {
            title: "Emoji".into(),
            search_label: "Search emoji".into(),
            view,
            back,
            search,
            categories: Vec::new(),
            categories_row: Rect { x: left, y: categories_y, w: width, h: categories_h },
            category: ALL,
            glyphs: Vec::new(),
            grid: Rect { x: left, y: grid_y, w: width, h: (bottom_y - gap - grid_y).max(0.0) },
            cell_w: 50.0,
            cell_h: 50.0,
            columns: 1,
            scroll: 0.0,
            abc: Rect { x: left, y: bottom_y, w: side, h: bottom_h },
            backspace: Rect { x: left + width - side, y: bottom_y, w: side, h: bottom_h },
            tones: None,
            faces: false,
            portrait,
            touch: None,
        }
    }

    /// Shows a category (the first if it is gone) from the top.
    pub fn show(&mut self, category: &str, catalog: &Catalog) {
        let names = catalog.categories();
        let n = names.len().max(1) as f32;
        let row = self.categories_row;
        let gap = 6.0;
        let w = (row.w + gap) / n - gap;
        self.categories = names.iter().enumerate().map(|(at, name)| (*name, Rect { x: row.x + at as f32 * (w + gap), w, ..row })).collect();
        self.category = names.iter().copied().find(|name| *name == category).unwrap_or(ALL);
        self.faces = self.category == EMOTICONS;
        self.glyphs = catalog.glyphs(self.category, "", usize::MAX);
        self.cell_h = if self.portrait { 58.0 } else { 50.0 };
        self.cell_w = if self.faces { (self.grid.w / if self.portrait { 3.0 } else { 5.0 }).floor() } else { self.cell_h };
        self.columns = ((self.grid.w / self.cell_w).floor() as usize).max(1);
        // The cells spread over the whole width.
        self.cell_w = self.grid.w / self.columns as f32;
        self.scroll = 0.0;
        self.tones = None;
    }

    fn content_height(&self) -> f32 {
        self.glyphs.len().div_ceil(self.columns) as f32 * self.cell_h
    }

    fn max_scroll(&self) -> f32 {
        (self.content_height() - self.grid.h).max(0.0)
    }

    /// A cell of the grid where it is now (scrolled).
    pub fn cell(&self, index: usize) -> Rect {
        let (row, column) = (index / self.columns, index % self.columns);
        Rect {
            x: self.grid.x + column as f32 * self.cell_w,
            y: self.grid.y + row as f32 * self.cell_h - self.scroll,
            w: self.cell_w,
            h: self.cell_h,
        }
    }

    /// The cells that can be seen (partly, at the grid's edges).
    pub fn visible(&self) -> std::ops::Range<usize> {
        let first_row = (self.scroll / self.cell_h).floor() as usize;
        let last_row = ((self.scroll + self.grid.h) / self.cell_h).ceil() as usize;
        (first_row * self.columns).min(self.glyphs.len())..(last_row * self.columns).min(self.glyphs.len())
    }

    /// The part of the panel a finger is on now.
    pub fn pressed(&self) -> Option<Target> {
        self.touch.filter(|touch| !touch.moved).map(|touch| touch.target)
    }

    fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        if let Some(tones) = &self.tones {
            if tones.rect.distance(x, y) == 0.0 {
                let at = ((x - tones.rect.x) / tones.cell).floor().clamp(0.0, tones.choices.len() as f32 - 1.0);
                return Some(Target::Tone(at as usize));
            }
            return None;
        }
        if self.back.distance(x, y) == 0.0 {
            return Some(Target::Back);
        }
        if self.search.distance(x, y) == 0.0 {
            return Some(Target::Search);
        }
        if let Some(at) = self.categories.iter().position(|(_, rect)| rect.distance(x, y) == 0.0) {
            return Some(Target::Category(at));
        }
        if self.abc.distance(x, y) == 0.0 {
            return Some(Target::Abc);
        }
        if self.backspace.distance(x, y) == 0.0 {
            return Some(Target::Backspace);
        }
        if self.grid.distance(x, y) == 0.0 {
            let column = ((x - self.grid.x) / self.cell_w).floor() as usize;
            let row = ((y - self.grid.y + self.scroll) / self.cell_h).floor() as usize;
            let index = row * self.columns + column.min(self.columns - 1);
            return (index < self.glyphs.len()).then_some(Target::Cell(index));
        }
        None
    }

    pub fn down(&mut self, pointer: i32, x: f32, y: f32, now: u64) -> Outcome {
        let target = self.target_at(x, y);
        if self.tones.is_some() && target.is_none() {
            // A touch outside the tones closes them, and does nothing else.
            self.tones = None;
            self.touch = None;
            return Outcome::Redraw;
        }
        let Some(target) = target else {
            // Between the cells: it may still scroll.
            self.touch =
                Some(Touch { pointer, target: Target::Search, x, y, start_scroll: self.scroll, since: now, moved: true, held: true });
            return Outcome::Nothing;
        };
        self.touch = Some(Touch { pointer, target, x, y, start_scroll: self.scroll, since: now, moved: false, held: false });
        Outcome::Redraw
    }

    pub fn moved(&mut self, pointer: i32, x: f32, y: f32) -> Outcome {
        let max = self.max_scroll();
        let Some(touch) = self.touch.as_mut().filter(|touch| touch.pointer == pointer) else { return Outcome::Nothing };
        let dy = y - touch.y;
        if !touch.moved && dy.abs() < SLOP && (x - touch.x).abs() < SLOP {
            return Outcome::Nothing;
        }
        let was_pressed = !touch.moved;
        touch.moved = true;
        // Only the grid scrolls.
        if matches!(touch.target, Target::Cell(_)) || touch.held && touch.target == Target::Search {
            let scroll = (touch.start_scroll - dy).clamp(0.0, max);
            if scroll != self.scroll {
                self.scroll = scroll;
                return Outcome::Redraw;
            }
        }
        if was_pressed {
            Outcome::Redraw
        } else {
            Outcome::Nothing
        }
    }

    pub fn up(&mut self, pointer: i32) -> Outcome {
        let Some(touch) = self.touch.take_if(|touch| touch.pointer == pointer) else { return Outcome::Nothing };
        if touch.moved || touch.held {
            return Outcome::Redraw;
        }
        match touch.target {
            Target::Back | Target::Abc => Outcome::Close,
            Target::Search => Outcome::StartSearch,
            Target::Backspace => Outcome::Backspace,
            Target::Category(_) | Target::Cell(_) | Target::Tone(_) => self.choose(touch.target),
        }
    }

    fn choose(&mut self, target: Target) -> Outcome {
        match target {
            Target::Category(at) => Outcome::Category(self.categories[at].0),
            Target::Cell(at) => Outcome::Insert(self.glyphs[at].clone()),
            Target::Tone(at) => {
                let tones = self.tones.take();
                tones.map_or(Outcome::Redraw, |tones| Outcome::Insert(tones.choices[at].clone()))
            }
            _ => Outcome::Nothing,
        }
    }

    /// When `tick` has work next: a finger held on an emoji.
    pub fn deadline(&self, long_press: u64) -> Option<u64> {
        let touch = self.touch.filter(|touch| !touch.moved && !touch.held && !self.faces)?;
        matches!(touch.target, Target::Cell(_)).then_some(touch.since + long_press)
    }

    /// A finger held on an emoji opens its skin tones above it.
    pub fn tick(&mut self, now: u64, long_press: u64, catalog: &Catalog) -> Outcome {
        let Some(touch) = self.touch.as_mut().filter(|touch| !touch.moved && !touch.held && now >= touch.since + long_press) else {
            return Outcome::Nothing;
        };
        let Target::Cell(at) = touch.target else { return Outcome::Nothing };
        touch.held = true;
        let base = self.glyphs[at].clone();
        let tones = catalog.skin_tones(&base);
        if tones.is_empty() || self.faces {
            touch.held = false; // the release types it
            touch.moved = false;
            touch.since = u64::MAX / 2;
            return Outcome::Nothing;
        }
        let mut choices = vec![base];
        choices.extend(tones.iter().cloned());
        let cell = if self.portrait { 54.0 } else { 48.0 };
        let anchor = self.cell(at);
        let w = cell * choices.len() as f32;
        let x = (anchor.x + anchor.w / 2.0 - w / 2.0).clamp(self.view.x + 4.0, (self.view.x + self.view.w - w - 4.0).max(4.0));
        let y = (anchor.y - cell - 14.0).max(self.view.y + 4.0);
        self.tones = Some(Tones { choices, rect: Rect { x, y, w, h: cell + 8.0 }, cell });
        Outcome::Redraw
    }

    pub fn cancel(&mut self) {
        self.touch = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> (EmojiPanel, Catalog) {
        let catalog = Catalog::load(None, Vec::new());
        let view = Rect { x: 0.0, y: 48.0, w: 1000.0, h: 300.0 };
        let mut panel = EmojiPanel::new(view, Rect { x: 0.0, y: 0.0, w: 50.0, h: 48.0 }, 0.0, 1000.0, 7.0, false);
        panel.show(ALL, &catalog);
        (panel, catalog)
    }

    fn centre(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    #[test]
    fn laid_out_inside_the_view() {
        let (p, _) = panel();
        assert_eq!(p.columns, 20);
        let row = p.categories_row;
        let mut again = p.clone();
        again.show("Food", &Catalog::load(None, Vec::new()));
        assert_eq!(again.categories, p.categories, "the same tabs for another category");
        assert!(p.categories.last().unwrap().1.x + p.categories.last().unwrap().1.w <= row.x + row.w + 0.01);
        assert!(p.search.y > 48.0 && p.grid.y > p.categories[0].1.y && p.abc.y >= p.grid.y + p.grid.h);
        assert!(p.abc.y + p.abc.h <= 348.0);
        assert_eq!(p.categories.len(), 9, "All, the eight categories of the built-in list... and the faces");
        assert_eq!(p.visible().start, 0);
    }

    #[test]
    fn tap_inserts_drag_scrolls() {
        let (mut p, _) = panel();
        let at = centre(p.cell(3));
        p.down(0, at.0, at.1, 0);
        assert_eq!(p.up(0), Outcome::Insert(p.glyphs[3].clone()));
        // A drag up scrolls when there is more than fits.
        p.cell_h = 200.0;
        p.down(0, at.0, at.1, 0);
        p.moved(0, at.0, at.1 - 60.0);
        assert_eq!(p.scroll, 60.0);
        assert_eq!(p.up(0), Outcome::Redraw, "nothing typed");
        let back = centre(p.back);
        p.down(0, back.0, back.1, 0);
        assert_eq!(p.up(0), Outcome::Close);
        let search = centre(p.search);
        p.down(0, search.0, search.1, 0);
        assert_eq!(p.up(0), Outcome::StartSearch);
    }

    #[test]
    fn long_press_opens_skin_tones() {
        let dir = std::env::temp_dir().join(format!("tastra-panel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("emoji-test.txt");
        let mut text =
            String::from("1F44D ; fully-qualified # 👍 E0.6 thumbs up\n1F44D 1F3FD ; fully-qualified # 👍🏽 E1.0 thumbs up: medium\n");
        for n in 0..60 {
            text += &format!("{:X} ; fully-qualified # x E1.0 symbol {n}\n", 0x1F300 + n);
        }
        std::fs::write(&file, text).unwrap();
        let catalog = Catalog::load(Some(&file), Vec::new());
        let (mut p, _) = panel();
        p.show(ALL, &catalog);
        let at = centre(p.cell(0));
        p.down(0, at.0, at.1, 1000);
        assert_eq!(p.deadline(300), Some(1300));
        assert_eq!(p.tick(1300, 300, &catalog), Outcome::Redraw);
        assert_eq!(p.tones.as_ref().unwrap().choices, ["👍", "👍🏽"]);
        assert_eq!(p.up(0), Outcome::Redraw, "the release types nothing");
        let tone = p.tones.as_ref().unwrap().rect;
        p.down(0, tone.x + tone.w * 0.75, tone.y + 10.0, 2000);
        assert_eq!(p.up(0), Outcome::Insert("👍🏽".into()));
        assert!(p.tones.is_none());
        // Held on an emoji without tones: typed on release.
        let other = centre(p.cell(1));
        p.down(0, other.0, other.1, 3000);
        assert_eq!(p.tick(3300, 300, &catalog), Outcome::Nothing);
        assert_eq!(p.up(0), Outcome::Insert(p.glyphs[1].clone()));
    }
}
