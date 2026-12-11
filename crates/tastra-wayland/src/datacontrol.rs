// SPDX-License-Identifier: GPL-3.0-or-later

//! The desktop clipboard through `ext-data-control-v1` (the Qt version's
//! `datacontrolclipboard.cpp`): on KWin the Wayland clipboard is offered only
//! to the window with keyboard focus, which an input panel never has.
//!
//! Reading and writing go through pipes the event loop polls with the
//! Wayland socket: a slow or stuck application never holds the keyboard.

use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::rc::Rc;

use tastra_core::clipboard::{Content, MAX_IMAGE_BYTES};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

/// In order of preference (what Qt and GTK offer for text).
const TEXT_MIMES: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"];
/// The image types read, in order of preference.
const IMAGE_MIMES: [&str; 5] = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp"];
/// KeePassXC and others mark secrets so; Klipper honours it.
const PASSWORD_HINT: &str = "x-kde-passwordManagerHint";
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
const TEXT_TIMEOUT_MS: u64 = 3000;
const IMAGE_TIMEOUT_MS: u64 = 8000;
/// A reader that does not take our text in this time is given up.
const WRITE_TIMEOUT_MS: u64 = 500;

struct Reading {
    fd: OwnedFd,
    data: Vec<u8>,
    /// An image of this type; text otherwise.
    image: Option<String>,
    sensitive: bool,
    deadline: u64,
}

struct Writing {
    fd: OwnedFd,
    data: Rc<Vec<u8>>,
    done: usize,
    deadline: u64,
}

pub struct DataControl {
    manager: ExtDataControlManagerV1,
    device: Option<ExtDataControlDeviceV1>,
    /// Offers and their types, as announced.
    offers: HashMap<wayland_client::backend::ObjectId, (ExtDataControlOfferV1, Vec<String>)>,
    selection: Option<ExtDataControlOfferV1>,
    reading: Option<Reading>,
    source: Option<ExtDataControlSourceV1>,
    /// What our source offers, and its image type (none: text).
    source_data: Rc<Vec<u8>>,
    source_image: Option<String>,
    /// Marks our own offers: they are not read back through a pipe.
    own_mime: String,
    writing: Vec<Writing>,
    /// What the clipboard holds, when it changed (taken by the keyboard).
    changed: Option<Content>,
}

impl DataControl {
    pub fn new(manager: ExtDataControlManagerV1, seat: &WlSeat, qh: &QueueHandle<crate::kwin::App>) -> DataControl {
        // A reader that goes away in mid-write must not end the keyboard.
        // SAFETY: setting a signal to be ignored.
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
        let device = manager.get_data_device(seat, qh, ());
        DataControl {
            manager,
            device: Some(device),
            offers: HashMap::new(),
            selection: None,
            reading: None,
            source: None,
            source_data: Rc::new(Vec::new()),
            source_image: None,
            own_mime: format!("application/x-tastra-clipboard;pid={}", std::process::id()),
            writing: Vec::new(),
            changed: None,
        }
    }

    /// What the clipboard holds, if it changed since the last call.
    pub fn take_changed(&mut self) -> Option<Content> {
        self.changed.take()
    }

    fn offer(&mut self, offer: ExtDataControlOfferV1) {
        self.offers.insert(offer.id(), (offer, Vec::new()));
    }

    fn mime(&mut self, offer: &ExtDataControlOfferV1, mime: String) {
        if let Some((_, mimes)) = self.offers.get_mut(&offer.id()) {
            mimes.push(mime);
        }
    }

    fn drop_offer(&mut self, offer: &ExtDataControlOfferV1) {
        if let Some((offer, _)) = self.offers.remove(&offer.id()) {
            offer.destroy();
        }
    }

    /// The clipboard's new content: read through a pipe.
    fn select(&mut self, offer: Option<ExtDataControlOfferV1>, now: u64) {
        self.reading = None;
        if let Some(old) = self.selection.take().filter(|old| Some(old) != offer.as_ref()) {
            self.drop_offer(&old);
        }
        let Some(offer) = offer else {
            self.changed = Some(Content::Empty);
            return;
        };
        self.selection = Some(offer.clone());
        let mimes = self.offers.get(&offer.id()).map(|(_, mimes)| mimes.clone()).unwrap_or_default();
        if mimes.contains(&self.own_mime) {
            self.changed = Some(match &self.source_image {
                Some(mime) => Content::Image(self.source_data.clone(), mime.clone()),
                None => Content::Text(String::from_utf8_lossy(&self.source_data).into_owned()),
            });
            return;
        }
        let sensitive = mimes.iter().any(|mime| mime == PASSWORD_HINT);
        let has = |want: &&&str| mimes.iter().any(|mime| mime == **want);
        // Text, else an image or screenshot (Gboard keeps those too); files
        // and anything else are not read.
        let (chosen, image) = match TEXT_MIMES.iter().find(has) {
            Some(text) => (*text, None),
            None => match IMAGE_MIMES.iter().find(has) {
                Some(image) => (*image, Some(image.to_string())),
                None => {
                    self.changed = Some(Content::Empty);
                    return;
                }
            },
        };
        // Until the new content has arrived the old one is gone: Paste must
        // not insert what was copied before.
        self.changed = Some(Content::Empty);
        let mut fds = [0; 2];
        // SAFETY: `fds` has room for the two ends.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return;
        }
        // SAFETY: pipe2 made these two open descriptors, owned from here.
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        set_nonblocking(&read);
        offer.receive(chosen.to_string(), write.as_fd());
        drop(write); // the writer has its own copy now
        let timeout = if image.is_some() { IMAGE_TIMEOUT_MS } else { TEXT_TIMEOUT_MS };
        self.reading = Some(Reading { fd: read, data: Vec::new(), image, sensitive, deadline: now + timeout });
    }

    /// Puts text on the clipboard (as ours, so that it is not read back).
    pub fn set_text(&mut self, text: &str, qh: &QueueHandle<crate::kwin::App>) {
        self.source_image = None;
        let mut mimes = vec![self.own_mime.clone()];
        mimes.extend(TEXT_MIMES.iter().map(|mime| mime.to_string()));
        self.offer_source(Rc::new(text.as_bytes().to_vec()), mimes, qh);
    }

    /// Puts an image on the clipboard (a picture from the history).
    pub fn set_image(&mut self, data: Rc<Vec<u8>>, mime: &str, qh: &QueueHandle<crate::kwin::App>) {
        self.source_image = Some(mime.to_string());
        let mimes = vec![self.own_mime.clone(), mime.to_string()];
        self.offer_source(data, mimes, qh);
    }

    fn offer_source(&mut self, data: Rc<Vec<u8>>, mimes: Vec<String>, qh: &QueueHandle<crate::kwin::App>) {
        let Some(device) = &self.device else { return };
        // The new source replaces the old one in one step: destroying the
        // old one first would empty the clipboard for everyone in between.
        let source = self.manager.create_data_source(qh, ());
        for mime in mimes {
            source.offer(mime);
        }
        device.set_selection(Some(&source));
        if let Some(previous) = self.source.replace(source) {
            previous.destroy();
        }
        self.source_data = data;
    }

    fn send(&mut self, source: &ExtDataControlSourceV1, fd: OwnedFd, now: u64) {
        if self.source.as_ref() != Some(source) {
            return; // dropped: closes it
        }
        set_nonblocking(&fd);
        let timeout = if self.source_image.is_some() { IMAGE_TIMEOUT_MS } else { WRITE_TIMEOUT_MS };
        self.writing.push(Writing { fd, data: self.source_data.clone(), done: 0, deadline: now + timeout });
    }

    fn cancelled(&mut self, source: &ExtDataControlSourceV1) {
        if self.source.as_ref() == Some(source) {
            self.source = None;
        }
        source.destroy();
    }

    /// The pipes to wait for besides the Wayland socket.
    pub fn poll_fds(&self) -> Vec<libc::pollfd> {
        let reading = self.reading.iter().map(|r| libc::pollfd { fd: r.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        let writing = self.writing.iter().map(|w| libc::pollfd { fd: w.fd.as_raw_fd(), events: libc::POLLOUT, revents: 0 });
        reading.chain(writing).collect()
    }

    /// When a read or write gives up next.
    pub fn deadline(&self) -> Option<u64> {
        self.reading.iter().map(|r| r.deadline).chain(self.writing.iter().map(|w| w.deadline)).min()
    }

    /// Reads and writes what the pipes take now; gives up on those too slow.
    pub fn service(&mut self, now: u64) {
        if let Some(reading) = &mut self.reading {
            let mut buffer = [0u8; 16384];
            let limit = if reading.image.is_some() { MAX_IMAGE_BYTES } else { MAX_TEXT_BYTES };
            let finished = loop {
                // SAFETY: reading into a buffer of its length from an open fd.
                let n = unsafe { libc::read(reading.fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
                if n > 0 {
                    reading.data.extend_from_slice(&buffer[..n as usize]);
                    if reading.data.len() > limit {
                        break Some(false);
                    }
                    continue;
                }
                if n == 0 {
                    break Some(true);
                }
                match std::io::Error::last_os_error().kind() {
                    std::io::ErrorKind::Interrupted => continue,
                    std::io::ErrorKind::WouldBlock => break (now >= reading.deadline).then_some(false),
                    _ => break Some(false),
                }
            };
            if let Some(complete) = finished {
                let reading = self.reading.take().expect("reading");
                if complete {
                    self.changed = Some(match reading.image {
                        Some(mime) if !reading.data.is_empty() => Content::Image(Rc::new(reading.data), mime),
                        Some(_) => Content::Empty,
                        None if reading.sensitive => Content::Secret(String::from_utf8_lossy(&reading.data).into_owned()),
                        None => Content::Text(String::from_utf8_lossy(&reading.data).into_owned()),
                    });
                }
            }
        }
        self.writing.retain_mut(|writing| {
            while writing.done < writing.data.len() {
                let rest = &writing.data[writing.done..];
                // SAFETY: writing from a slice of its length to an open fd.
                let n = unsafe { libc::write(writing.fd.as_raw_fd(), rest.as_ptr().cast(), rest.len()) };
                if n > 0 {
                    writing.done += n as usize;
                    continue;
                }
                match std::io::Error::last_os_error().kind() {
                    std::io::ErrorKind::Interrupted => continue,
                    std::io::ErrorKind::WouldBlock => return now < writing.deadline,
                    _ => return false, // the reader went away
                }
            }
            false // all written: closing the pipe ends the transfer
        });
    }
}

fn set_nonblocking(fd: &OwnedFd) {
    let raw = fd.as_raw_fd();
    // SAFETY: fcntl on an open descriptor.
    unsafe {
        libc::fcntl(raw, libc::F_SETFL, libc::fcntl(raw, libc::F_GETFL) | libc::O_NONBLOCK);
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for crate::kwin::App {
    fn event(
        _: &mut Self,
        _: &ExtDataControlManagerV1,
        _: <ExtDataControlManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for crate::kwin::App {
    fn event(
        app: &mut Self,
        device: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let now = app.now();
        let Some(clipboard) = app.clipboard_mut() else { return };
        match event {
            ext_data_control_device_v1::Event::DataOffer { id } => clipboard.offer(id),
            ext_data_control_device_v1::Event::Selection { id } => clipboard.select(id, now),
            // The middle-click selection is not the clipboard: let it go.
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } if clipboard.selection.as_ref() != Some(&offer) => {
                clipboard.drop_offer(&offer)
            }
            ext_data_control_device_v1::Event::Finished => {
                device.destroy();
                clipboard.device = None;
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(crate::kwin::App, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for crate::kwin::App {
    fn event(
        app: &mut Self,
        offer: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (ext_data_control_offer_v1::Event::Offer { mime_type }, Some(clipboard)) = (event, app.clipboard_mut()) {
            clipboard.mime(offer, mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for crate::kwin::App {
    fn event(
        app: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let now = app.now();
        let Some(clipboard) = app.clipboard_mut() else { return };
        match event {
            ext_data_control_source_v1::Event::Send { fd, .. } => clipboard.send(source, fd, now),
            ext_data_control_source_v1::Event::Cancelled => clipboard.cancelled(source),
            _ => {}
        }
    }
}
