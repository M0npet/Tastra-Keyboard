// SPDX-License-Identifier: GPL-3.0-or-later

//! libhunspell, loaded when the keyboard starts (`dlopen`) rather than linked:
//! the program still runs where the library is missing, only without a
//! spelling dictionary. Hunspell knows the affix rules, so inflected forms
//! ("wants", "делаешь", "gehst") are words; nothing else here does.
//!
//! Dictionaries in an encoding other than UTF-8 (de_DE: ISO8859-1, pl_PL:
//! ISO8859-2, some ru_RU: KOI8-R) are converted with the C library's iconv.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn iconv_open(to: *const c_char, from: *const c_char) -> *mut c_void;
    fn iconv(cd: *mut c_void, input: *mut *mut c_char, in_left: *mut usize, output: *mut *mut c_char, out_left: *mut usize) -> usize;
    fn iconv_close(cd: *mut c_void) -> c_int;
}

const RTLD_NOW: c_int = 2;

type Create = unsafe extern "C" fn(*const c_char, *const c_char) -> *mut c_void;
type Destroy = unsafe extern "C" fn(*mut c_void);
type Spell = unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int;
type Encoding = unsafe extern "C" fn(*mut c_void) -> *mut c_char;

struct Library {
    create: Create,
    destroy: Destroy,
    spell: Spell,
    encoding: Encoding,
}

/// The library stays loaded for the life of the program.
fn library() -> Option<&'static Library> {
    static LIBRARY: std::sync::OnceLock<Option<Library>> = std::sync::OnceLock::new();
    LIBRARY
        .get_or_init(|| {
            const NAMES: [&CStr; 5] =
                [c"libhunspell.so", c"libhunspell-1.7.so.0", c"libhunspell-1.7.so", c"libhunspell-1.8.so.0", c"libhunspell-1.6.so.0"];
            // SAFETY: the names are C strings; a null handle is checked.
            let handle = NAMES.iter().map(|name| unsafe { dlopen(name.as_ptr(), RTLD_NOW) }).find(|handle| !handle.is_null())?;
            let symbol = |name: &CStr| {
                // SAFETY: `handle` is a loaded library and `name` a C string.
                let address = unsafe { dlsym(handle, name.as_ptr()) };
                (!address.is_null()).then_some(address)
            };
            // SAFETY: these are the signatures of hunspell.h's C interface.
            unsafe {
                Some(Library {
                    create: std::mem::transmute::<*mut c_void, Create>(symbol(c"Hunspell_create")?),
                    destroy: std::mem::transmute::<*mut c_void, Destroy>(symbol(c"Hunspell_destroy")?),
                    spell: std::mem::transmute::<*mut c_void, Spell>(symbol(c"Hunspell_spell")?),
                    encoding: std::mem::transmute::<*mut c_void, Encoding>(symbol(c"Hunspell_get_dic_encoding")?),
                })
            }
        })
        .as_ref()
}

/// Whether libhunspell is there at all.
pub fn available() -> bool {
    library().is_some()
}

fn convert(to: &CStr, from: &CStr, input: &[u8]) -> Option<Vec<u8>> {
    // SAFETY: iconv is given buffers of the lengths passed with them, and the
    // descriptor is closed on every path.
    unsafe {
        let cd = iconv_open(to.as_ptr(), from.as_ptr());
        if cd as isize == -1 {
            return None;
        }
        let mut output = vec![0u8; input.len() * 4 + 4];
        let (mut source, mut in_left) = (input.as_ptr() as *mut c_char, input.len());
        let (mut target, mut out_left) = (output.as_mut_ptr() as *mut c_char, output.len());
        let result = iconv(cd, &mut source, &mut in_left, &mut target, &mut out_left);
        iconv_close(cd);
        if result == usize::MAX {
            return None;
        }
        let written = output.len() - out_left;
        output.truncate(written);
        Some(output)
    }
}

pub struct Speller {
    library: &'static Library,
    handle: *mut c_void,
    /// The dictionary's encoding when it is not UTF-8.
    encoding: Option<CString>,
}

// SAFETY: the handle is owned by this value alone and Hunspell keeps no
// thread-local state; it is built on the loader thread and then used by one
// thread at a time (`&mut` or a single owner).
unsafe impl Send for Speller {}

impl Speller {
    pub fn open(aff: &Path, dic: &Path) -> Option<Speller> {
        let library = library()?;
        let aff = CString::new(aff.to_str()?).ok()?;
        let dic = CString::new(dic.to_str()?).ok()?;
        // SAFETY: both paths are C strings; Hunspell copies what it needs.
        let handle = unsafe { (library.create)(aff.as_ptr(), dic.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: Hunspell returns a C string that lives as long as the handle.
        let name = unsafe { CStr::from_ptr((library.encoding)(handle)) }.to_string_lossy().to_uppercase();
        let encoding = (name != "UTF-8" && !name.is_empty()).then(|| CString::new(name).ok()).flatten();
        Some(Speller { library, handle, encoding })
    }

    pub fn spell(&self, word: &str) -> bool {
        if word.is_empty() {
            return false;
        }
        let bytes = match &self.encoding {
            None => word.as_bytes().to_vec(),
            Some(encoding) => match convert(encoding, c"UTF-8", word.as_bytes()) {
                Some(bytes) => bytes,
                None => return false, // a letter the dictionary cannot even write
            },
        };
        let Ok(word) = CString::new(bytes) else { return false };
        // SAFETY: the handle is live and the word a C string.
        unsafe { (self.library.spell)(self.handle, word.as_ptr()) != 0 }
    }

    /// The text of the dictionary's files as UTF-8.
    pub fn decode(&self, raw: Vec<u8>) -> String {
        match &self.encoding {
            None => String::from_utf8_lossy(&raw).into_owned(),
            Some(encoding) => {
                convert(c"UTF-8", encoding, &raw).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default()
            }
        }
    }
}

impl Drop for Speller {
    fn drop(&mut self) {
        // SAFETY: the handle came from Hunspell_create and is dropped once.
        unsafe { (self.library.destroy)(self.handle) }
    }
}
