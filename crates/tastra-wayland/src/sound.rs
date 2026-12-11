// SPDX-License-Identifier: GPL-3.0-or-later

//! Key sounds (Gboard "Sound on keypress"): the Qt version's four WAV files,
//! played through PulseAudio's simple API, which PipeWire serves too. The
//! library is loaded with `dlopen` when the first sound plays, so the
//! program runs without it; a thread writes the samples, and the stream is
//! closed again after a few quiet seconds.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

const RTLD_NOW: c_int = 2;
const LIBRARY: &CStr = c"libpulse-simple.so.0";

/// `pa_sample_spec` (pulse/sample.h).
#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

/// `pa_buffer_attr` (pulse/def.h); `u32::MAX` leaves a value to the server.
#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

const PA_SAMPLE_S16LE: c_int = 3;
const PA_STREAM_PLAYBACK: c_int = 1;

type New = unsafe extern "C" fn(
    server: *const c_char,
    name: *const c_char,
    direction: c_int,
    device: *const c_char,
    stream_name: *const c_char,
    spec: *const SampleSpec,
    map: *const c_void,
    attr: *const BufferAttr,
    error: *mut c_int,
) -> *mut c_void;
type Write = unsafe extern "C" fn(stream: *mut c_void, data: *const c_void, bytes: usize, error: *mut c_int) -> c_int;
type Drain = unsafe extern "C" fn(stream: *mut c_void, error: *mut c_int) -> c_int;
type Free = unsafe extern "C" fn(stream: *mut c_void);

/// The sounds, as the Qt version has them (16-bit mono, 44.1 kHz).
const SOUNDS: [(&str, &[u8]); 4] = [
    ("click", include_bytes!("../../../data/sounds/click.wav")),
    ("delete", include_bytes!("../../../data/sounds/delete.wav")),
    ("space", include_bytes!("../../../data/sounds/space.wav")),
    ("return", include_bytes!("../../../data/sounds/return.wav")),
];
const RATE: u32 = 44_100;

/// The samples of a WAV file's "data" chunk (16-bit little endian).
fn samples(wav: &[u8]) -> Vec<i16> {
    let mut at = 12; // "RIFF", size, "WAVE"
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes([wav[at + 4], wav[at + 5], wav[at + 6], wav[at + 7]]) as usize;
        let body = &wav[at + 8..(at + 8 + size).min(wav.len())];
        if &wav[at..at + 4] == b"data" {
            let (pairs, _) = body.as_chunks::<2>();
            return pairs.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        }
        at += 8 + size + size % 2;
    }
    Vec::new()
}

/// Plays the key sounds on a thread of its own.
pub struct Player {
    tx: Option<Sender<(&'static str, u32)>>,
}

impl Player {
    /// Whether sounds can be played here: the library is there.
    pub fn available() -> bool {
        // SAFETY: a C string; a loaded library is closed again at once.
        unsafe {
            let handle = dlopen(LIBRARY.as_ptr(), RTLD_NOW);
            if handle.is_null() {
                return false;
            }
            dlclose(handle);
        }
        true
    }

    pub fn new() -> Player {
        Player { tx: None }
    }

    /// Plays a sound ("click", "delete", "space", "return") at this volume
    /// (0–100), after the ones still playing.
    pub fn play(&mut self, name: &'static str, volume: u32) {
        let tx = self.tx.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<(&'static str, u32)>();
            std::thread::spawn(move || {
                let Some(pulse) = Pulse::load() else { return };
                let sounds: Vec<(&str, Vec<i16>)> = SOUNDS.iter().map(|(name, wav)| (*name, samples(wav))).collect();
                let mut stream: Option<*mut c_void> = None;
                loop {
                    match rx.recv_timeout(Duration::from_secs(5)) {
                        Ok((name, volume)) => {
                            let Some(open) = stream.or_else(|| pulse.open()) else { continue };
                            stream = Some(open);
                            let Some((_, data)) = sounds.iter().find(|(have, _)| *have == name) else { continue };
                            let gain = volume.min(100) as f32 / 100.0;
                            let scaled: Vec<u8> = data.iter().flat_map(|s| ((f32::from(*s) * gain) as i16).to_le_bytes()).collect();
                            if !pulse.write(open, &scaled) {
                                pulse.close(open);
                                stream = None;
                            }
                        }
                        // Quiet for a while: the stream goes, so that the
                        // sound card can sleep.
                        Err(RecvTimeoutError::Timeout) => {
                            if let Some(open) = stream.take() {
                                pulse.close(open);
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                if let Some(open) = stream {
                    pulse.close(open);
                }
            });
            tx
        });
        // A failed send only means the thread could not load the library.
        let _ = tx.send((name, volume));
    }
}

struct Pulse {
    new: New,
    write: Write,
    drain: Drain,
    free: Free,
}

impl Pulse {
    fn load() -> Option<Pulse> {
        // SAFETY: C strings; a null handle or symbol is checked.
        let handle = unsafe { dlopen(LIBRARY.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            return None;
        }
        let symbol = |name: &CStr| {
            // SAFETY: `handle` is a loaded library and `name` a C string.
            let address = unsafe { dlsym(handle, name.as_ptr()) };
            (!address.is_null()).then_some(address)
        };
        // SAFETY: these are the signatures of pulse/simple.h.
        unsafe {
            Some(Pulse {
                new: std::mem::transmute::<*mut c_void, New>(symbol(c"pa_simple_new")?),
                write: std::mem::transmute::<*mut c_void, Write>(symbol(c"pa_simple_write")?),
                drain: std::mem::transmute::<*mut c_void, Drain>(symbol(c"pa_simple_drain")?),
                free: std::mem::transmute::<*mut c_void, Free>(symbol(c"pa_simple_free")?),
            })
        }
    }

    /// A playback stream with a short buffer, so that sounds are not late.
    fn open(&self) -> Option<*mut c_void> {
        let spec = SampleSpec { format: PA_SAMPLE_S16LE, rate: RATE, channels: 1 };
        // About 30 ms of samples buffered ahead.
        let attr =
            BufferAttr { maxlength: u32::MAX, tlength: RATE * 2 * 30 / 1000, prebuf: u32::MAX, minreq: u32::MAX, fragsize: u32::MAX };
        let mut error = 0;
        // SAFETY: valid C strings and structs that live through the call.
        let stream = unsafe {
            (self.new)(
                std::ptr::null(),
                c"Tastra".as_ptr(),
                PA_STREAM_PLAYBACK,
                std::ptr::null(),
                c"Key sounds".as_ptr(),
                &spec,
                std::ptr::null(),
                &attr,
                &mut error,
            )
        };
        (!stream.is_null()).then_some(stream)
    }

    fn write(&self, stream: *mut c_void, data: &[u8]) -> bool {
        let mut error = 0;
        // SAFETY: `stream` is open; `data` lives through the call.
        unsafe { (self.write)(stream, data.as_ptr().cast(), data.len(), &mut error) == 0 }
    }

    fn close(&self, stream: *mut c_void) {
        let mut error = 0;
        // SAFETY: `stream` is open and not used again.
        unsafe {
            (self.drain)(stream, &mut error);
            (self.free)(stream);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wav_files_have_samples() {
        for (name, wav) in SOUNDS {
            let samples = samples(wav);
            assert!(samples.len() > 400, "{name}: {}", samples.len());
            assert!(samples.iter().any(|s| s.unsigned_abs() > 1000), "{name} is not silent");
        }
    }
}

#[cfg(test)]
mod server_tests {
    use super::*;

    /// Needs a sound server: `cargo test -p tastra-wayland -- --ignored`.
    #[test]
    #[ignore]
    fn a_click_reaches_the_sound_server() {
        let pulse = Pulse::load().expect("libpulse-simple");
        let stream = pulse.open().expect("a stream");
        let data: Vec<u8> = samples(SOUNDS[0].1).iter().flat_map(|s| s.to_le_bytes()).collect();
        assert!(pulse.write(stream, &data));
        pulse.close(stream);
    }
}
