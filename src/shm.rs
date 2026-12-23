//! Upload a pixel buffer to the compositor through `wl_shm`.

use std::io::Write;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use wayland_client::protocol::{wl_buffer, wl_shm};
use wayland_client::{Dispatch, QueueHandle};

/// How many surfaces still show a buffer. One buffer can be attached to every
/// output of the same pixel size; it is destroyed when the last one releases it.
#[derive(Default)]
pub struct BufferState {
    pending: AtomicUsize,
    used: AtomicBool,
}

impl BufferState {
    /// Call once per attach.
    pub fn acquire(&self) {
        self.used.store(true, Ordering::Relaxed);
        self.pending.fetch_add(1, Ordering::Relaxed);
    }

    /// Call on each `release` event. True when no surface holds the buffer any more.
    pub fn release(&self) -> bool {
        let before = self
            .pending
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_sub(1))
            })
            .unwrap_or(0);
        before <= 1
    }

    /// True when the buffer was never attached, so no release will destroy it.
    pub fn never_used(&self) -> bool {
        !self.used.load(Ordering::Relaxed)
    }
}

/// Write `data` (BGRA, `width * height * 4` bytes) to an anonymous file and wrap it in
/// a `wl_buffer`. The daemon keeps no mapping or file descriptor afterwards: the
/// compositor owns the memory until it releases the buffer.
pub fn create_buffer<D>(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<D>,
    data: &[u8],
    width: u32,
    height: u32,
) -> std::io::Result<(wl_buffer::WlBuffer, Arc<BufferState>)>
where
    D: Dispatch<wl_shm::WlShm, ()>
        + Dispatch<wayland_client::protocol::wl_shm_pool::WlShmPool, ()>
        + Dispatch<wl_buffer::WlBuffer, Arc<BufferState>>
        + 'static,
{
    let state = Arc::new(BufferState::default());
    let fd = rustix::fs::memfd_create("noir-wallpaper", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut file = std::fs::File::from(fd);
    file.write_all(data)?;
    file.flush()?;
    let size = data.len() as i32;
    let pool = shm.create_pool(file.as_fd(), size, qh, ());
    let buffer = pool.create_buffer(
        0,
        width as i32,
        height as i32,
        (width * 4) as i32,
        wl_shm::Format::Xrgb8888,
        qh,
        state.clone(),
    );
    pool.destroy();
    Ok((buffer, state))
}
