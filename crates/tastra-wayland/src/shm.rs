// SPDX-License-Identifier: GPL-3.0-or-later

//! Two shared-memory buffers of one size: one on screen, one to draw into.

use std::os::fd::{AsFd, FromRawFd, OwnedFd};

use tastra_render::PixelRect;
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_shm, wl_shm_pool::WlShmPool};
use wayland_client::{Dispatch, QueueHandle};

/// Which buffer of which pool a `wl_buffer` is; pools are replaced on resize.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferId {
    pub pool: u32,
    pub slot: usize,
}

pub struct Slot {
    pub buffer: WlBuffer,
    /// The compositor is still reading it.
    pub busy: bool,
    /// The panel offset its picture was painted at; `None`: no picture yet.
    pub offset: Option<u32>,
    /// Canvas pixels that changed since it was painted.
    pub stale: Option<PixelRect>,
}

pub struct Pool {
    pub id: u32,
    pub slots: [Slot; 2],
    pool: WlShmPool,
    map: *mut u8,
    len: usize,
    _fd: OwnedFd,
}

impl Pool {
    pub fn new<D>(shm: &wl_shm::WlShm, qh: &QueueHandle<D>, id: u32, width: u32, height: u32) -> std::io::Result<Pool>
    where
        D: Dispatch<WlShmPool, ()> + Dispatch<WlBuffer, BufferId> + 'static,
    {
        let stride = width as usize * 4;
        let one = stride * height as usize;
        let len = one * 2;
        // SAFETY: plain system calls; every result is checked, and the mapping
        // lives exactly as long as this Pool (unmapped in Drop).
        let (fd, map) = unsafe {
            let raw = libc::memfd_create(c"tastra".as_ptr(), libc::MFD_CLOEXEC);
            if raw < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let fd = OwnedFd::from_raw_fd(raw);
            if libc::ftruncate(raw, len as libc::off_t) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let map = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, raw, 0);
            if map == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error());
            }
            (fd, map.cast::<u8>())
        };
        let pool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
        let slot = |slot: usize| Slot {
            buffer: pool.create_buffer(
                (slot * one) as i32,
                width as i32,
                height as i32,
                stride as i32,
                wl_shm::Format::Argb8888,
                qh,
                BufferId { pool: id, slot },
            ),
            busy: false,
            offset: None,
            stale: None,
        };
        Ok(Pool { id, slots: [slot(0), slot(1)], pool, map, len, _fd: fd })
    }

    /// A buffer the compositor is not reading.
    pub fn free_slot(&self) -> Option<usize> {
        self.slots.iter().position(|slot| !slot.busy)
    }

    pub fn pixels(&mut self, slot: usize) -> &mut [u8] {
        let one = self.len / 2;
        assert!(slot < 2);
        // SAFETY: inside the mapping; `&mut self` keeps the two halves apart.
        unsafe { std::slice::from_raw_parts_mut(self.map.add(slot * one), one) }
    }

    /// Every picture is out of date (the canvas was redrawn).
    pub fn invalidate(&mut self) {
        for slot in &mut self.slots {
            slot.offset = None;
            slot.stale = None;
        }
    }

    /// These canvas pixels changed.
    pub fn mark_stale(&mut self, rect: PixelRect) {
        for slot in &mut self.slots {
            slot.stale = Some(slot.stale.map_or(rect, |old| old.union(rect)));
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        for slot in &self.slots {
            slot.buffer.destroy();
        }
        self.pool.destroy();
        // SAFETY: the mapping made in `new`; nothing borrows it any more.
        unsafe { libc::munmap(self.map.cast(), self.len) };
    }
}
