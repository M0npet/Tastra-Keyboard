// SPDX-License-Identifier: GPL-3.0-or-later

//! Emoji in colour: the pictures of a colour bitmap font (Noto Color Emoji:
//! PNG in CBDT; Apple's sbix works too), decoded and scaled once per size.
//! Sequences (flags, skin tones, families, keycaps) are one picture only
//! after shaping: HarfBuzz does that, loaded when needed (`dlopen`, as
//! Hunspell) so that the program still runs without it; then single emoji
//! are still right.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use tiny_skia::{IntSize, Pixmap};
use ttf_parser::{Face, GlyphId, RasterImageFormat};

/// Looked at when fontconfig names no colour font.
const FALLBACKS: [&str; 3] = [
    "/usr/share/fonts/noto/NotoColorEmoji.ttf",
    "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
    "/usr/share/fonts/google-noto-color-emoji/NotoColorEmoji.ttf",
];

/// Bitmaps are drawn this much higher than the font size (Noto: 128 pixels
/// at 109 per em), as Qt draws them.
pub const HEIGHT_PER_SIZE: f32 = 128.0 / 109.0;

/// A scaled picture, or none for an emoji the font lacks.
type Picture = Option<Rc<Pixmap>>;

pub struct EmojiFont {
    /// The file, mapped into memory for the rest of the program: only the
    /// pages of the emoji drawn are read, and they are shared with others.
    data: &'static [u8],
    index: u32,
    shaper: Option<Shaper>,
    /// (text, height in pixels) -> the picture, B G R A premultiplied.
    pictures: RefCell<HashMap<(String, u32), Picture>>,
}

impl EmojiFont {
    /// `$TASTRA_EMOJI_FONT`, fontconfig's emoji font, or a usual place.
    pub fn system() -> Option<EmojiFont> {
        let mut files: Vec<(PathBuf, u32)> =
            std::env::var_os("TASTRA_EMOJI_FONT").map(|path| (PathBuf::from(path), 0)).into_iter().collect();
        files.extend(fontconfig_emoji());
        files.extend(FALLBACKS.iter().map(|path| (PathBuf::from(path), 0)));
        files.into_iter().find_map(|(path, index)| EmojiFont::load(&path, index))
    }

    /// A font with colour bitmaps, or nothing.
    pub fn load(path: &Path, index: u32) -> Option<EmojiFont> {
        let data = map(path)?;
        let usable =
            Face::parse(data, index).ok().and_then(|face| face.glyph_raster_image(face.glyph_index('\u{1F600}')?, u16::MAX).map(|_| ()));
        if usable.is_none() {
            unmap(data);
            return None;
        }
        let shaper = Shaper::new(data, index);
        Some(EmojiFont { data, index, shaper, pictures: RefCell::new(HashMap::new()) })
    }

    fn face(&self) -> Option<Face<'_>> {
        Face::parse(self.data, self.index).ok()
    }

    /// The glyphs of a text: shaped, or one per character (without the
    /// joiners and selectors, which have no picture).
    fn glyphs(&self, text: &str) -> Vec<GlyphId> {
        if let Some(glyphs) = self.shaper.as_ref().and_then(|shaper| shaper.shape(text)) {
            return glyphs;
        }
        let Some(face) = self.face() else { return Vec::new() };
        text.chars()
            .filter(|c| !matches!(*c as u32, 0x200D | 0xFE0E | 0xFE0F | 0xE0020..=0xE007F))
            .filter_map(|c| face.glyph_index(c))
            .collect()
    }

    /// The picture of an emoji `height` device pixels high, side by side if
    /// it is several glyphs; `None` if the font has none of them.
    pub fn picture(&self, text: &str, height: u32) -> Option<Rc<Pixmap>> {
        let key = (text.to_string(), height);
        if let Some(found) = self.pictures.borrow().get(&key) {
            return found.clone();
        }
        let picture = self.make(text, height).map(Rc::new);
        let mut pictures = self.pictures.borrow_mut();
        // A long session's sizes and emoji: kept bounded.
        if pictures.len() > 2000 {
            pictures.clear();
        }
        pictures.insert(key, picture.clone());
        picture
    }

    fn make(&self, text: &str, height: u32) -> Option<Pixmap> {
        let face = self.face()?;
        let mut parts = Vec::new();
        for glyph in self.glyphs(text) {
            let Some(image) = face.glyph_raster_image(glyph, u16::MAX) else { continue };
            if image.format != RasterImageFormat::PNG {
                continue;
            }
            if let Ok(pixmap) = Pixmap::decode_png(image.data) {
                parts.push(pixmap);
            }
        }
        if parts.is_empty() || height == 0 {
            return None;
        }
        // Each part scaled to the height, then put side by side.
        let scaled: Vec<Pixmap> = parts
            .iter()
            .filter_map(|part| {
                let width = ((part.width() as f32 * height as f32 / part.height() as f32).round() as u32).max(1);
                resample(part, width, height)
            })
            .collect();
        let total: u32 = scaled.iter().map(Pixmap::width).sum();
        let mut out = Pixmap::new(total, height)?;
        let mut x = 0;
        for part in &scaled {
            out.draw_pixmap(x, 0, part.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
            x += part.width() as i32;
        }
        // The canvas is B G R A.
        for pixel in out.data_mut().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Some(out)
    }
}

/// Area-averaging resampling (premultiplied pixels): sharp and without the
/// grain of a bilinear filter when the 128-pixel bitmaps get small.
fn resample(source: &Pixmap, width: u32, height: u32) -> Option<Pixmap> {
    let (sw, sh) = (source.width() as usize, source.height() as usize);
    let (dw, dh) = (width as usize, height as usize);
    let weights = |from: usize, to: usize| -> Vec<Vec<(usize, f32)>> {
        let scale = from as f32 / to as f32;
        (0..to)
            .map(|d| {
                let (start, end) = (d as f32 * scale, (d + 1) as f32 * scale);
                let mut list = Vec::new();
                let mut s = start.floor() as usize;
                while (s as f32) < end && s < from {
                    let cover = (end.min(s as f32 + 1.0) - start.max(s as f32)).max(0.0);
                    if cover > 0.0 {
                        list.push((s, cover / scale.max(1e-6)));
                    }
                    s += 1;
                }
                list
            })
            .collect()
    };
    let (columns, rows) = (weights(sw, dw), weights(sh, dh));
    let data = source.data();
    // Across first, then down.
    let mut across = vec![0f32; dw * sh * 4];
    for y in 0..sh {
        for (x, list) in columns.iter().enumerate() {
            for channel in 0..4 {
                let sum: f32 = list.iter().map(|(s, w)| f32::from(data[(y * sw + s) * 4 + channel]) * w).sum();
                across[(y * dw + x) * 4 + channel] = sum;
            }
        }
    }
    let mut out = vec![0u8; dw * dh * 4];
    for (y, list) in rows.iter().enumerate() {
        for x in 0..dw {
            for channel in 0..4 {
                let sum: f32 = list.iter().map(|(s, w)| across[(s * dw + x) * 4 + channel] * w).sum();
                out[(y * dw + x) * 4 + channel] = sum.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    // Rounding may leave a colour above its alpha: not premultiplied any more.
    for pixel in out.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        for channel in &mut pixel[..3] {
            *channel = (*channel).min(alpha);
        }
    }
    Pixmap::from_vec(out, IntSize::from_wh(width, height)?)
}

/// fontconfig's emoji font.
fn fontconfig_emoji() -> Vec<(PathBuf, u32)> {
    let Ok(output) = Command::new("fc-match").args(["-f", "%{file}\t%{index}\n", "emoji:color=true"]).output() else { return Vec::new() };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(file, index)| (PathBuf::from(file), index.trim().parse().unwrap_or(0)))
        .collect()
}

/// The file in memory, read-only, for good.
fn map(path: &Path) -> Option<&'static [u8]> {
    use std::os::fd::AsRawFd;
    const PROT_READ: c_int = 1;
    const MAP_PRIVATE: c_int = 2;
    let file = std::fs::File::open(path).ok()?;
    let length = usize::try_from(file.metadata().ok()?.len()).ok().filter(|length| *length > 0)?;
    // SAFETY: a read-only private mapping of a whole open file; checked for
    // failure (-1); the file may be closed after mapping.
    let address = unsafe { mmap(std::ptr::null_mut(), length, PROT_READ, MAP_PRIVATE, file.as_raw_fd(), 0) };
    if address.is_null() || address as isize == -1 {
        return None;
    }
    // SAFETY: `length` bytes are mapped at `address` and never unmapped while used.
    Some(unsafe { std::slice::from_raw_parts(address.cast::<u8>(), length) })
}

/// A mapping that turned out to be no colour font.
fn unmap(data: &'static [u8]) {
    // SAFETY: `data` is a whole mapping made by `map` and used nowhere else.
    unsafe {
        munmap(data.as_ptr().cast_mut().cast(), data.len());
    }
}

extern "C" {
    fn mmap(address: *mut c_void, length: usize, protection: c_int, flags: c_int, fd: c_int, offset: i64) -> *mut c_void;
    fn munmap(address: *mut c_void, length: usize) -> c_int;
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_NOW: c_int = 2;
/// HB_MEMORY_MODE_READONLY.
const READONLY: c_int = 1;

#[repr(C)]
struct GlyphInfo {
    codepoint: u32,
    mask: u32,
    cluster: u32,
    var1: u32,
    var2: u32,
}

type BlobCreate = unsafe extern "C" fn(*const c_char, c_uint, c_int, *mut c_void, *mut c_void) -> *mut c_void;
type FaceCreate = unsafe extern "C" fn(*mut c_void, c_uint) -> *mut c_void;
type FontCreate = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type BufferCreate = unsafe extern "C" fn() -> *mut c_void;
type BufferAddUtf8 = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_uint, c_int);
type BufferGuess = unsafe extern "C" fn(*mut c_void);
type Shape = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, c_uint);
type GlyphInfos = unsafe extern "C" fn(*mut c_void, *mut c_uint) -> *const GlyphInfo;
type Destroy = unsafe extern "C" fn(*mut c_void);

struct Library {
    blob_create: BlobCreate,
    face_create: FaceCreate,
    font_create: FontCreate,
    buffer_create: BufferCreate,
    add_utf8: BufferAddUtf8,
    guess: BufferGuess,
    shape: Shape,
    infos: GlyphInfos,
    buffer_destroy: Destroy,
}

fn library() -> Option<&'static Library> {
    static LIBRARY: std::sync::OnceLock<Option<Library>> = std::sync::OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            const NAMES: [&CStr; 2] = [c"libharfbuzz.so.0", c"libharfbuzz.so"];
            // SAFETY: the names are C strings; a null handle is checked.
            let handle = NAMES.iter().map(|name| unsafe { dlopen(name.as_ptr(), RTLD_NOW) }).find(|handle| !handle.is_null())?;
            let symbol = |name: &CStr| {
                // SAFETY: `handle` is a loaded library and `name` a C string.
                let address = unsafe { dlsym(handle, name.as_ptr()) };
                (!address.is_null()).then_some(address)
            };
            // SAFETY: these are the signatures of hb.h's functions.
            unsafe {
                Some(Library {
                    blob_create: std::mem::transmute::<*mut c_void, BlobCreate>(symbol(c"hb_blob_create")?),
                    face_create: std::mem::transmute::<*mut c_void, FaceCreate>(symbol(c"hb_face_create")?),
                    font_create: std::mem::transmute::<*mut c_void, FontCreate>(symbol(c"hb_font_create")?),
                    buffer_create: std::mem::transmute::<*mut c_void, BufferCreate>(symbol(c"hb_buffer_create")?),
                    add_utf8: std::mem::transmute::<*mut c_void, BufferAddUtf8>(symbol(c"hb_buffer_add_utf8")?),
                    guess: std::mem::transmute::<*mut c_void, BufferGuess>(symbol(c"hb_buffer_guess_segment_properties")?),
                    shape: std::mem::transmute::<*mut c_void, Shape>(symbol(c"hb_shape")?),
                    infos: std::mem::transmute::<*mut c_void, GlyphInfos>(symbol(c"hb_buffer_get_glyph_infos")?),
                    buffer_destroy: std::mem::transmute::<*mut c_void, Destroy>(symbol(c"hb_buffer_destroy")?),
                })
            }
        })
        .as_ref()
}

/// A HarfBuzz font over the mapped file. It lives as long as the program
/// (one per renderer), so it is not freed.
struct Shaper {
    library: &'static Library,
    font: *mut c_void,
}

impl Shaper {
    fn new(bytes: &'static [u8], index: u32) -> Option<Shaper> {
        let library = library()?;
        let length = c_uint::try_from(bytes.len()).ok()?;
        // SAFETY: `bytes` lives for the rest of the program; HarfBuzz only reads it.
        let font = unsafe {
            let blob = (library.blob_create)(bytes.as_ptr().cast(), length, READONLY, std::ptr::null_mut(), std::ptr::null_mut());
            let face = (library.face_create)(blob, index);
            (library.font_create)(face)
        };
        (!font.is_null()).then_some(Shaper { library, font })
    }

    /// The glyphs HarfBuzz makes of the text; `None` if one is missing.
    fn shape(&self, text: &str) -> Option<Vec<GlyphId>> {
        let l = self.library;
        let length = c_int::try_from(text.len()).ok()?;
        // SAFETY: a fresh buffer, freed below; `text` outlives the calls;
        // the infos are read before the buffer is freed.
        unsafe {
            let buffer = (l.buffer_create)();
            (l.add_utf8)(buffer, text.as_ptr().cast(), length, 0, length);
            (l.guess)(buffer);
            (l.shape)(self.font, buffer, std::ptr::null(), 0);
            let mut count: c_uint = 0;
            let infos = (l.infos)(buffer, &mut count);
            let glyphs: Vec<GlyphId> = if infos.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(infos, count as usize).iter().map(|info| GlyphId(info.codepoint as u16)).collect()
            };
            (l.buffer_destroy)(buffer);
            (!glyphs.is_empty() && glyphs.iter().all(|glyph| glyph.0 != 0)).then_some(glyphs)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_pictures_of_emoji_and_sequences() {
        let Some(font) = EmojiFont::system() else {
            eprintln!("no colour emoji font: skipped");
            return;
        };
        let smile = font.picture("😀", 40).expect("a picture");
        assert_eq!(smile.height(), 40);
        assert!((40..=46).contains(&smile.width()), "{}", smile.width());
        // Some pixels are coloured, the corners are clear.
        assert!(smile.data().as_chunks::<4>().0.iter().any(|p| p[3] == 255 && p[0] != p[2]));
        assert_eq!(smile.data()[3], 0);
        if font.shaper.is_some() {
            for sequence in ["🇩🇪", "👍🏽", "👩‍👩‍👧", "1️⃣", "❤️"] {
                assert_eq!(font.glyphs(sequence).len(), 1, "{sequence} is one glyph");
                let picture = font.picture(sequence, 40).unwrap();
                assert!(picture.width() < 60, "{sequence}: one picture");
            }
        }
        // Cached.
        assert!(Rc::ptr_eq(&smile, &font.picture("😀", 40).unwrap()));
    }
}
