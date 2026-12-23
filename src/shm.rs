//! Upload a pixel buffer to the compositor through `wl_shm`.

use std::io::Write;
use std::os::fd::AsFd;

use wayland_client::protocol::{wl_buffer, wl_shm};
use wayland_client::{Dispatch, QueueHandle};

/// Write `data` (BGRA, `width * height * 4` bytes) to an anonymous file and wrap it in
/// a `wl_buffer`. The daemon keeps no mapping or file descriptor afterwards: the
/// compositor owns the memory until it releases the buffer.
pub fn create_buffer<D>(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<D>,
    data: &[u8],
    width: u32,
    height: u32,
) -> std::io::Result<wl_buffer::WlBuffer>
where
    D: Dispatch<wl_shm::WlShm, ()>
        + Dispatch<wayland_client::protocol::wl_shm_pool::WlShmPool, ()>
        + Dispatch<wl_buffer::WlBuffer, ()>
        + 'static,
{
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
        (),
    );
    pool.destroy();
    Ok(buffer)
}
