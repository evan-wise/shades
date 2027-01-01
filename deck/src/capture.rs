//! Pictures of windows, including ones on other workspaces, through the
//! ext-image-copy-capture protocol. It uses a connection of its own on a thread
//! of its own, so a slow copy never holds up the overlay.

use std::num::NonZeroUsize;
use std::os::fd::{AsFd, OwnedFd};

use nix::sys::memfd::{memfd_create, MemFdCreateFlag};
use nix::sys::mman::{mmap, munmap, MapFlags, ProtFlags};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_registry::WlRegistry, wl_shm, wl_shm_pool::WlShmPool};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self as handle, ExtForeignToplevelHandleV1 as Handle},
    ext_foreign_toplevel_list_v1::{self as list, ExtForeignToplevelListV1 as List},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1 as Sources,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1 as Source,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1 as Frame},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1 as Copier, Options},
    ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1 as Session},
};

use crate::Result;

/// A window's picture, made small. Four bytes a pixel: blue, green, red, unused.
pub struct Thumbnail {
    /// The window's ext-foreign-toplevel-list identifier.
    pub id: String,
    pub size: (usize, usize),
    pub pixels: Vec<u8>,
}

#[derive(Default)]
struct State {
    toplevels: Vec<(Handle, String)>,
    /// What the current session asks of a buffer.
    size: (u32, u32),
    format: Option<wl_shm::Format>,
    constrained: bool,
    /// How the current frame went.
    copied: Option<bool>,
}

/// Captures each of the windows `wanted`, no larger than `limit`, and passes the
/// pictures on as they come.
pub fn run(wanted: &[String], limit: (usize, usize), mut each: impl FnMut(Thumbnail)) -> Result<()> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let missing = |_| "the compositor can't capture windows";
    let _list: List = globals.bind(&qh, 1..=1, ()).map_err(missing)?;
    let sources: Sources = globals.bind(&qh, 1..=1, ()).map_err(missing)?;
    let copier: Copier = globals.bind(&qh, 1..=1, ()).map_err(missing)?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ())?;
    let mut state = State::default();
    queue.roundtrip(&mut state)?; // the windows
    queue.roundtrip(&mut state)?; // and what they are called

    for id in wanted {
        let Some((toplevel, _)) = state.toplevels.iter().find(|(_, i)| i == id) else { continue };
        let source = sources.create_source(toplevel, &qh, ());
        let session = copier.create_session(&source, Options::empty(), &qh, ());
        (state.constrained, state.format, state.copied) = (false, None, None);
        while !state.constrained && state.copied.is_none() {
            queue.blocking_dispatch(&mut state)?;
        }
        if let Some(format) = state.format.filter(|_| state.copied.is_none()) {
            let (w, h) = state.size;
            let buffer = Buffer::new(&shm, w, h, format, &qh)?;
            let frame = session.create_frame(&qh, ());
            frame.attach_buffer(&buffer.wl);
            frame.damage_buffer(0, 0, w as i32, h as i32);
            frame.capture();
            while state.copied.is_none() {
                queue.blocking_dispatch(&mut state)?;
            }
            if state.copied == Some(true) {
                let swap = matches!(format, wl_shm::Format::Xbgr8888 | wl_shm::Format::Abgr8888);
                let (size, pixels) = shrink(buffer.bytes(), (w as usize, h as usize), limit, swap);
                each(Thumbnail { id: id.clone(), size, pixels });
            }
            frame.destroy();
        }
        session.destroy();
        source.destroy();
        conn.flush()?;
    }
    Ok(())
}

/// Shared memory that the compositor copies a window into.
struct Buffer {
    wl: WlBuffer,
    map: std::ptr::NonNull<std::ffi::c_void>,
    len: usize,
}

impl Buffer {
    fn new(shm: &wl_shm::WlShm, w: u32, h: u32, format: wl_shm::Format, qh: &QueueHandle<State>) -> Result<Self> {
        let len = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).filter(|&n| n <= 1 << 28);
        let size = len.and_then(NonZeroUsize::new).ok_or("a window has no usable size")?;
        let fd: OwnedFd = memfd_create(c"shades-deck", MemFdCreateFlag::MFD_CLOEXEC)?;
        nix::unistd::ftruncate(&fd, size.get() as i64)?;
        // SAFETY: a fresh mapping of a file only we and the compositor know, of its full size.
        let map = unsafe { mmap(None, size, ProtFlags::PROT_READ, MapFlags::MAP_SHARED, &fd, 0)? };
        let pool = shm.create_pool(fd.as_fd(), size.get() as i32, qh, ());
        let wl = pool.create_buffer(0, w as i32, h as i32, w as i32 * 4, format, qh, ());
        pool.destroy();
        Ok(Buffer { wl, map, len: size.get() })
    }

    /// Only once the compositor has said that it is done writing.
    fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping is `len` bytes long and lives as long as `self`.
        unsafe { std::slice::from_raw_parts(self.map.as_ptr().cast(), self.len) }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.wl.destroy();
        // SAFETY: mapped in `new` with this length, and not used after this.
        let _ = unsafe { munmap(self.map, self.len) };
    }
}

/// Averages blocks of pixels down to fit in `limit`, keeping the proportions.
/// `swap` trades red and blue.
fn shrink(px: &[u8], (w, h): (usize, usize), limit: (usize, usize), swap: bool) -> ((usize, usize), Vec<u8>) {
    let ratio = (limit.0 as f64 / w as f64).min(limit.1 as f64 / h as f64).min(1.0);
    let (tw, th) = (((w as f64 * ratio) as usize).max(1), ((h as f64 * ratio) as usize).max(1));
    let mut out = Vec::with_capacity(tw * th * 4);
    for y in 0..th {
        let rows = y * h / th..((y + 1) * h / th).max(y * h / th + 1);
        for x in 0..tw {
            let (from, to) = (x * w / tw, ((x + 1) * w / tw).max(x * w / tw + 1));
            let mut sum = [0u32; 3];
            for row in rows.clone() {
                for p in px[(row * w + from) * 4..(row * w + to) * 4].chunks_exact(4) {
                    for (s, c) in sum.iter_mut().zip(p) {
                        *s += u32::from(*c);
                    }
                }
            }
            let n = (rows.len() * (to - from)) as u32;
            let [a, b, c] = sum.map(|s| (s / n) as u8);
            out.extend(if swap { [c, b, a, 255] } else { [a, b, c, 255] });
        }
    }
    ((tw, th), out)
}

impl Dispatch<List, ()> for State {
    fn event(state: &mut Self, _: &List, event: list::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let list::Event::Toplevel { toplevel } = event {
            state.toplevels.push((toplevel, String::new()));
        }
    }

    event_created_child!(State, List, [list::EVT_TOPLEVEL_OPCODE => (Handle, ())]);
}

impl Dispatch<Handle, ()> for State {
    fn event(state: &mut Self, this: &Handle, event: handle::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            handle::Event::Identifier { identifier } => {
                if let Some(t) = state.toplevels.iter_mut().find(|(h, _)| h == this) {
                    t.1 = identifier;
                }
            }
            handle::Event::Closed => state.toplevels.retain(|(h, _)| h != this),
            _ => {}
        }
    }
}

impl Dispatch<Session, ()> for State {
    fn event(state: &mut Self, _: &Session, event: session::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_shm::Format::{Abgr8888, Argb8888, Xbgr8888, Xrgb8888};
        match event {
            session::Event::BufferSize { width, height } => state.size = (width, height),
            session::Event::ShmFormat { format: WEnum::Value(f) }
                if state.format.is_none() && [Argb8888, Xrgb8888, Abgr8888, Xbgr8888].contains(&f) =>
            {
                state.format = Some(f);
            }
            session::Event::Done => state.constrained = true,
            session::Event::Stopped => state.copied = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<Frame, ()> for State {
    fn event(state: &mut Self, _: &Frame, event: frame::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            frame::Event::Ready => state.copied = Some(true),
            frame::Event::Failed { .. } => state.copied = Some(false),
            _ => {}
        }
    }
}

// Objects whose events we don't care about.
macro_rules! ignore_events {
    ($($ty:ty: $data:ty),*) => {$(
        impl Dispatch<$ty, $data> for State {
            fn event(_: &mut Self, _: &$ty, _: <$ty as Proxy>::Event, _: &$data, _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(WlRegistry: GlobalListContents, wl_shm::WlShm: (), WlShmPool: (), WlBuffer: (), Sources: (), Source: (), Copier: ());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_by_averaging() {
        // Two columns, 0 and 100, become one of 50.
        let px: Vec<u8> = [[0, 10, 200, 0], [100, 10, 0, 0]].repeat(2).concat();
        assert_eq!(shrink(&px, (2, 2), (1, 1), false), ((1, 1), vec![50, 10, 100, 255]));
        assert_eq!(shrink(&px, (2, 2), (1, 1), true).1, [100, 10, 50, 255]);
    }

    /// Needs a running Hyprland with windows open. Only reads from it.
    #[test]
    #[ignore]
    fn captures_every_window() {
        let ids: Vec<String> =
            crate::hypr::clients().unwrap().into_iter().flat_map(|(_, c)| c).map(|c| c.stable_id).collect();
        let (start, mut got) = (std::time::Instant::now(), 0);
        run(&ids, (300, 190), |t| {
            got += 1;
            let first = &t.pixels[..3];
            let varied = t.pixels.chunks(4).any(|p| p[..3] != *first);
            eprintln!("{:?} after {:?}, varied: {varied}", t.size, start.elapsed());
        })
        .unwrap();
        assert!(got > 0 && got == ids.len(), "{got} of {}", ids.len());
    }

    #[test]
    fn never_enlarges_and_keeps_proportions() {
        assert_eq!(shrink(&[9; 4 * 6], (3, 2), (100, 100), false).0, (3, 2));
        assert_eq!(shrink(&vec![9; 4 * 300 * 100], (300, 100), (60, 60), false).0, (60, 20));
    }
}
