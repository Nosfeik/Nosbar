//! Clipboard of the text fields and of normal windows, and drag-and-drop on
//! the latter: `wl_data_device`, which every compositor has (GNOME offers
//! nothing else).
//!
//! Bytes never pass through the UI thread: whoever pastes from us is written
//! to on a thread that waits for `ClipData`, and what we paste or get
//! dropped is read on another one, which leaves it in `inbox` and wakes the
//! loop.

use std::io::{Read, Write};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle};

use super::super::element::Key;
use super::super::{field, ClipData, Incoming};
use super::wl::{Ev, Wl};

/// Most that is read from a paste or a drop (a big picture fits).
const MAX: u64 = 512 * 1024 * 1024;
/// Text types, best first.
const TEXT: [&str; 5] = [ClipData::TEXT, "UTF8_STRING", "text/plain", "STRING", "TEXT"];
/// A program that stops sending for this long is given up on.
const STALL_MS: i32 = 5000;

/// What arrived, for the window that asked. None: nothing usable.
pub(super) type Inbox = Arc<Mutex<Vec<(ObjectId, Option<Incoming>)>>>;

#[derive(Default)]
pub(super) struct Data {
    pub manager: Option<wl_data_device_manager::WlDataDeviceManager>,
    device: Option<wl_data_device::WlDataDevice>,
    offers: Vec<(wl_data_offer::WlDataOffer, Vec<String>)>,
    selection: Option<wl_data_offer::WlDataOffer>,
    drag: Option<Drag>,
    source: Option<wl_data_source::WlDataSource>,
    /// Pastes being written, and the ones written in full since the copy.
    writing: Arc<AtomicUsize>,
    served: Arc<AtomicUsize>,
    pub inbox: Inbox,
}

struct Drag {
    surface: ObjectId,
    offer: wl_data_offer::WlDataOffer,
    serial: u32,
    /// The type it would be taken in.
    mime: Option<String>,
    /// Let go over the window (a `leave` still follows).
    dropped: bool,
}

impl Data {
    /// Somebody may still paste what we copied.
    pub fn owns_clipboard(&self) -> bool {
        self.source.is_some()
    }

    /// The compositor's clipboard manager (GNOME) has its own copy already.
    pub fn handed_over(&self) -> bool {
        self.served.load(Ordering::Acquire) > 0 && self.writing.load(Ordering::Acquire) == 0
    }

    fn forget(&mut self, offer: &wl_data_offer::WlDataOffer) {
        self.offers.retain(|(o, _)| o != offer);
        offer.destroy();
    }

    fn types(&self, offer: &wl_data_offer::WlDataOffer) -> &[String] {
        self.offers.iter().find(|(o, _)| o == offer).map_or(&[], |(_, t)| t)
    }
}

/// The first type of `want` that is on offer.
fn best(want: &[&str], have: &[String]) -> Option<String> {
    want.iter().find(|w| have.iter().any(|h| h.eq_ignore_ascii_case(w))).map(|w| w.to_string())
}

fn pipe() -> Option<(OwnedFd, OwnedFd)> {
    let mut fds = [0i32; 2];
    // SAFETY: pipe2 fills both, owned by the result.
    unsafe {
        (libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) == 0)
            .then(|| (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])))
    }
}

/// Everything `fd` sends (`max` bytes at most), unless it stalls.
fn read_all(fd: OwnedFd, max: u64) -> Option<Vec<u8>> {
    use std::os::fd::AsRawFd;
    let raw = fd.as_raw_fd();
    let mut f = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        let mut p = libc::pollfd { fd: raw, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut p, 1, STALL_MS) } <= 0 {
            return None;
        }
        match f.read(&mut chunk) {
            Ok(0) => return Some(out),
            Ok(n) if out.len() as u64 + n as u64 <= max => out.extend_from_slice(&chunk[..n]),
            _ => return None,
        }
    }
}

/// All of `bytes` into `fd`. GTK gives pipes that don't block: they do
/// here, this runs on a thread of its own.
fn write_all(fd: OwnedFd, bytes: &[u8]) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: flags of an open descriptor.
    unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK);
    }
    std::fs::File::from(fd).write_all(bytes).is_ok()
}

impl Wl {
    /// The seat's data device, once there are a seat and a manager.
    fn data_device(&mut self) -> bool {
        if self.data.device.is_none() {
            if let (Some(m), Some(seat)) = (&self.data.manager, &self.seat) {
                self.data.device = Some(m.get_data_device(seat, &self.qh, ()));
            }
        }
        self.data.device.is_some()
    }

    /// Bind early: the first selection comes with the keyboard focus.
    pub fn watch_data(&mut self) {
        self.data_device();
    }

    /// The seat went away.
    pub fn forget_data(&mut self) {
        if let Some(d) = self.data.device.take().filter(|d| d.version() >= 2) {
            d.release();
        }
        (self.data.selection, self.data.drag) = (None, None);
        for (o, _) in self.data.offers.drain(..) {
            o.destroy();
        }
    }

    pub fn copy(&mut self, data: ClipData) {
        if !self.data_device() {
            return;
        }
        let Some(m) = &self.data.manager else { return };
        let mime = data.mime;
        let source = m.create_data_source(&self.qh, data);
        match mime {
            ClipData::TEXT => TEXT.iter().for_each(|t| source.offer(t.to_string())),
            _ => source.offer(mime.into()),
        }
        if let Some(d) = &self.data.device {
            d.set_selection(Some(&source), self.input_serial);
        }
        self.data.served = Arc::default();
        if let Some(old) = self.data.source.replace(source) {
            old.destroy();
        }
    }

    /// Read the clipboard for the window `to` in the first type of `want`.
    pub fn paste(&mut self, to: ObjectId, want: &[&str]) {
        let offer = self.data.selection.clone();
        let mime = offer.as_ref().and_then(|o| best(want, self.data.types(o)));
        match (offer, mime) {
            (Some(o), Some(mime)) => self.receive(&o, mime, to, false),
            _ => {
                self.data.inbox.lock().unwrap_or_else(|e| e.into_inner()).push((to, None));
                crate::bus::wake_ui();
            }
        }
    }

    /// The clipboard's text for `field` of the window `id`, later through
    /// `field::deliver`.
    pub fn paste_text(&self, id: u32, field: &Key) {
        let Some(offer) = &self.data.selection else { return };
        let Some(mime) = best(&TEXT, self.data.types(offer)) else { return };
        let Some((r, w)) = pipe() else { return };
        offer.receive(mime, w.as_fd());
        let _ = self.conn.flush();
        drop(w);
        let field = field.clone();
        std::thread::spawn(move || field::deliver(id, field, read_all(r, field::PASTE_MAX as u64).unwrap_or_default()));
    }

    fn receive(&self, offer: &wl_data_offer::WlDataOffer, mime: String, to: ObjectId, dropped: bool) {
        let Some((r, w)) = pipe() else { return };
        offer.receive(mime.clone(), w.as_fd());
        let _ = self.conn.flush();
        drop(w);
        let inbox = self.data.inbox.clone();
        let done = dropped.then(|| offer.clone());
        let conn = self.conn.clone();
        std::thread::spawn(move || {
            let got = read_all(r, MAX).filter(|b| !b.is_empty()).map(|bytes| Incoming { mime, bytes, dropped });
            if let Some(o) = done {
                if o.version() >= 3 && got.is_some() {
                    o.finish();
                }
                o.destroy();
                let _ = conn.flush();
            }
            inbox.lock().unwrap_or_else(|e| e.into_inner()).push((to, got));
            crate::bus::wake_ui();
        });
    }

    /// The drag over the window: take it (its best type of `want`) or not.
    /// True if it is taken.
    pub fn drag_accept(&mut self, want: &[&str]) -> bool {
        let Some(d) = &self.data.drag else { return false };
        let mime = best(want, self.data.types(&d.offer));
        let (offer, serial) = (d.offer.clone(), d.serial);
        offer.accept(serial, mime.clone());
        if offer.version() >= 3 {
            let a = if mime.is_some() { wl_data_device_manager::DndAction::Copy } else { wl_data_device_manager::DndAction::None };
            offer.set_actions(a, a);
        }
        let taken = mime.is_some();
        if let Some(d) = &mut self.data.drag {
            d.mime = mime;
        }
        taken
    }

    /// Read what was dropped.
    pub fn drag_take(&mut self) {
        let Some(d) = self.data.drag.take() else { return };
        self.data.offers.retain(|(o, _)| *o != d.offer);
        match d.mime {
            // The reader ends the drag.
            Some(m) => self.receive(&d.offer, m, d.surface, true),
            None => d.offer.destroy(),
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for Wl {
    fn event(st: &mut Self, _: &wl_data_device::WlDataDevice, event: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_data_device::Event as D;
        match event {
            D::DataOffer { id } => st.data.offers.push((id, Vec::new())),
            D::Selection { id } => {
                if let Some(old) = st.data.selection.take() {
                    st.data.forget(&old);
                }
                st.data.selection = id;
            }
            D::Enter { serial, surface, id: Some(offer), .. } => {
                st.data.drag = Some(Drag { surface: surface.id(), offer, serial, mime: None, dropped: false });
                st.events.push(Ev::DragOver { surface: surface.id(), over: true });
            }
            D::Leave => {
                if let Some(d) = st.data.drag.take_if(|d| !d.dropped) {
                    st.data.forget(&d.offer);
                    st.events.push(Ev::DragOver { surface: d.surface, over: false });
                }
            }
            D::Drop => {
                if let Some(d) = &mut st.data.drag {
                    d.dropped = true;
                    st.events.push(Ev::Dropped { surface: d.surface.clone() });
                }
            }
            _ => {}
        }
    }

    event_created_child!(Wl, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for Wl {
    fn event(st: &mut Self, offer: &wl_data_offer::WlDataOffer, event: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            if let Some((_, t)) = st.data.offers.iter_mut().find(|(o, _)| o == offer) {
                t.push(mime_type);
            }
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, ClipData> for Wl {
    fn event(st: &mut Self, source: &wl_data_source::WlDataSource, event: wl_data_source::Event, data: &ClipData, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_source::Event::Send { fd, .. } => {
                let (data, writing, served) = (data.clone(), st.data.writing.clone(), st.data.served.clone());
                writing.fetch_add(1, Ordering::AcqRel);
                std::thread::spawn(move || {
                    let bytes = data.wait();
                    let whole = write_all(fd, &bytes) && !bytes.is_empty();
                    if whole {
                        served.fetch_add(1, Ordering::AcqRel);
                    }
                    writing.fetch_sub(1, Ordering::AcqRel);
                    crate::bus::wake_ui();
                });
            }
            wl_data_source::Event::Cancelled => {
                source.destroy();
                if st.data.source.as_ref() == Some(source) {
                    st.data.source = None;
                }
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(Wl: ignore wl_data_device_manager::WlDataDeviceManager);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_best_type_on_offer() {
        let have: Vec<String> = ["text/plain", "image/JPEG", "image/png"].iter().map(|s| s.to_string()).collect();
        assert_eq!(best(&["image/png", "image/jpeg"], &have).as_deref(), Some("image/png"));
        assert_eq!(best(&["image/webp", "image/jpeg"], &have).as_deref(), Some("image/jpeg"));
        assert_eq!(best(&["text/uri-list"], &have), None);
    }

    #[test]
    fn reads_until_the_other_side_closes() {
        let (r, w) = pipe().unwrap();
        // SAFETY: flags of an open descriptor.
        unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&w), libc::F_SETFL, libc::O_NONBLOCK) };
        let t = std::thread::spawn(move || write_all(w, &vec![7u8; 700_000]));
        assert_eq!(read_all(r, MAX).map(|b| b.len()), Some(700_000));
        assert!(t.join().unwrap());
    }
}
