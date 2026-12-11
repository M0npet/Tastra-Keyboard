// SPDX-License-Identifier: GPL-3.0-or-later

//! Pictures from files, for the background photo and its thumbnails in the
//! settings: PNG with tiny-skia, JPEG with libturbojpeg (libjpeg-turbo),
//! loaded with `dlopen` so the program runs without it. A picture is decoded
//! once at the size it is shown, cut to fill it (as the Qt version's
//! `PreserveAspectCrop`), in the canvas's B G R A order.

use std::ffi::{c_char, c_int, c_ulong, c_void, CStr};
use std::path::Path;
use std::sync::OnceLock;

use tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_NOW: c_int = 2;
/// `TJPF_BGRA` of turbojpeg.h: the canvas's order, opaque.
const TJPF_BGRA: c_int = 8;

type Init = unsafe extern "C" fn() -> *mut c_void;
type Header = unsafe extern "C" fn(*mut c_void, *const u8, c_ulong, *mut c_int, *mut c_int, *mut c_int, *mut c_int) -> c_int;
type Decompress = unsafe extern "C" fn(*mut c_void, *const u8, c_ulong, *mut u8, c_int, c_int, c_int, c_int, c_int) -> c_int;
type Destroy = unsafe extern "C" fn(*mut c_void) -> c_int;

/// The TurboJPEG 2 interface (libjpeg-turbo 3 still has it).
struct Turbo {
    init: Init,
    header: Header,
    decompress: Decompress,
    destroy: Destroy,
}

fn turbo() -> Option<&'static Turbo> {
    static TURBO: OnceLock<Option<Turbo>> = OnceLock::new();
    TURBO
        .get_or_init(|| {
            // SAFETY: a C string; a null handle is checked.
            let handle = unsafe { dlopen(c"libturbojpeg.so.0".as_ptr(), RTLD_NOW) };
            if handle.is_null() {
                return None;
            }
            let symbol = |name: &CStr| {
                // SAFETY: `handle` is a loaded library and `name` a C string.
                let address = unsafe { dlsym(handle, name.as_ptr()) };
                (!address.is_null()).then_some(address)
            };
            // SAFETY: these are the signatures of turbojpeg.h.
            unsafe {
                Some(Turbo {
                    init: std::mem::transmute::<*mut c_void, Init>(symbol(c"tjInitDecompress")?),
                    header: std::mem::transmute::<*mut c_void, Header>(symbol(c"tjDecompressHeader3")?),
                    decompress: std::mem::transmute::<*mut c_void, Decompress>(symbol(c"tjDecompress2")?),
                    destroy: std::mem::transmute::<*mut c_void, Destroy>(symbol(c"tjDestroy")?),
                })
            }
        })
        .as_ref()
}

/// A JPEG decoded at the smallest of libjpeg's eighths that still covers
/// `width` × `height` (much faster than whole for a camera's photo).
fn decode_jpeg(data: &[u8], width: u32, height: u32) -> Option<Pixmap> {
    let turbo = turbo()?;
    // SAFETY: the TurboJPEG calls get a live handle, the file's bytes and a
    // buffer of the size they write.
    unsafe {
        let handle = (turbo.init)();
        if handle.is_null() {
            return None;
        }
        let (mut w, mut h, mut subsampling, mut colorspace) = (0, 0, 0, 0);
        let len = data.len() as c_ulong;
        let mut result = None;
        if (turbo.header)(handle, data.as_ptr(), len, &mut w, &mut h, &mut subsampling, &mut colorspace) == 0 && w > 0 && h > 0 {
            let needed = (width as f32 / w as f32).max(height as f32 / h as f32);
            let eighths = ((needed * 8.0).ceil() as c_int).clamp(1, 8);
            let (sw, sh) = ((w * eighths + 7) / 8, (h * eighths + 7) / 8);
            let mut pixels = vec![0u8; sw as usize * sh as usize * 4];
            if (turbo.decompress)(handle, data.as_ptr(), len, pixels.as_mut_ptr(), sw, sw * 4, sh, TJPF_BGRA, 0) == 0 {
                result = IntSize::from_wh(sw as u32, sh as u32).and_then(|size| Pixmap::from_vec(pixels, size));
            }
        }
        (turbo.destroy)(handle);
        result
    }
}

/// A picture file cut to fill `width` × `height` pixels; `None` when it
/// cannot be read or decoded (WebP and others).
pub fn decode(path: &Path, width: u32, height: u32) -> Option<Pixmap> {
    let data = std::fs::read(path).ok()?;
    let image = if data.starts_with(b"\x89PNG") {
        let mut image = Pixmap::decode_png(&data).ok()?;
        for pixel in image.data_mut().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2); // the canvas is B G R A
        }
        image
    } else if data.starts_with(&[0xff, 0xd8]) {
        decode_jpeg(&data, width, height)?
    } else {
        return None;
    };
    let scale = (width as f32 / image.width() as f32).max(height as f32 / image.height() as f32);
    let x = (width as f32 - image.width() as f32 * scale) / 2.0;
    let y = (height as f32 - image.height() as f32 * scale) / 2.0;
    let mut out = Pixmap::new(width.max(1), height.max(1))?;
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..PixmapPaint::default() };
    out.draw_pixmap(0, 0, image.as_ref(), &paint, Transform::from_scale(scale, scale).post_translate(x, y), None);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_and_jpeg_are_cut_to_fill() {
        let dir = std::env::temp_dir().join(format!("tastra-photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A PNG 40×10: red left half, blue right half.
        let mut png = Pixmap::new(40, 10).unwrap();
        for (at, pixel) in png.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *pixel = if at % 40 < 20 { [255, 0, 0, 255] } else { [0, 0, 255, 255] };
        }
        let path = dir.join("a.png");
        png.save_png(&path).unwrap();
        let picture = decode(&path, 10, 10).unwrap();
        assert_eq!((picture.width(), picture.height()), (10, 10));
        let pixel = |p: &Pixmap, x: u32, y: u32| p.pixel(x, y).map(|c| (c.red(), c.green(), c.blue())).unwrap();
        // The middle is kept: left red, right blue; stored B G R A.
        assert_eq!(pixel(&picture, 1, 5), (0, 0, 255));
        assert_eq!(pixel(&picture, 8, 5), (255, 0, 0));
        assert!(decode(&dir.join("missing.png"), 10, 10).is_none());
        std::fs::write(dir.join("b.webp"), b"RIFF....WEBP").unwrap();
        assert!(decode(&dir.join("b.webp"), 10, 10).is_none());
        // A JPEG, if the test machine has libturbojpeg and Python's PIL to make one.
        let jpeg = dir.join("c.jpg");
        let made = std::process::Command::new("python3")
            .args(["-c", &format!("from PIL import Image; Image.new('RGB', (800, 600), (255, 200, 0)).save('{}')", jpeg.display())])
            .status()
            .is_ok_and(|status| status.success());
        if made && turbo().is_some() {
            let picture = decode(&jpeg, 100, 40).unwrap();
            assert_eq!((picture.width(), picture.height()), (100, 40));
            let (b, g, r) = pixel(&picture, 50, 20);
            assert!(r > 245 && (190..=210).contains(&g) && b < 10, "{r} {g} {b}");
        } else {
            eprintln!("no JPEG decoder or no PIL: JPEG skipped");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
