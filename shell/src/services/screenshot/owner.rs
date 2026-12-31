//! CLIPBOARD owner for the edited screenshot (image/png). Runs on its own
//! thread and X connection, never on the UI thread. Large PNGs (a full
//! screen is several MB) go out with the ICCCM INCR protocol in chunks.
//!
//! The clipboard history service (services/clipboard.rs) sees this window
//! as a new owner through XFixes and fetches the PNG like from any other
//! app: it lives on another thread and connection, so neither side waits
//! for the other.
//!
//! Taking the selection happens on the serving thread too, with a real
//! server timestamp (ICCCM: a zero-length append to a property of our own
//! window, whose PropertyNotify carries the time). Every event is handled
//! there in order, and a SelectionClear generated before our
//! SetSelectionOwner (lower sequence number) is ignored, so a clear still
//! queued for the previous ownership cannot drop a PNG that was just set.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection, SequenceNumber};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask,
    PropMode, Property, SelectionNotifyEvent, SelectionRequestEvent, Timestamp, Window,
    WindowClass, SELECTION_NOTIFY_EVENT,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, NONE};

/// Largest property written at once. Above it the transfer is INCR.
pub const CHUNK: usize = 256 * 1024;
/// Drop INCR transfers whose requestor stopped reading.
const STALE: Duration = Duration::from_secs(30);
/// How long `set_png` waits for the serving thread to take the selection.
const TAKE_TIMEOUT: Duration = Duration::from_secs(10);

struct Atoms {
    clipboard: Atom,
    targets: Atom,
    timestamp: Atom,
    png: Atom,
    incr: Atom,
    /// Property of our window appended with zero bytes to get a timestamp.
    stamp: Atom,
}

/// The selection as the serving thread holds it.
#[derive(Default)]
struct Held {
    data: Option<Arc<Vec<u8>>>,
    /// Server time of our SetSelectionOwner (the TIMESTAMP target).
    time: Timestamp,
    /// Sequence number of that SetSelectionOwner request.
    seq: SequenceNumber,
}

impl Held {
    fn take(&mut self, data: Arc<Vec<u8>>, time: Timestamp, seq: SequenceNumber) {
        *self = Held {
            data: Some(data),
            time,
            seq,
        };
    }

    /// A SelectionClear whose event carries sequence number `seq` (the last
    /// request of ours the server had processed when it was generated).
    /// One generated before our SetSelectionOwner belongs to an older
    /// ownership and is ignored. True if the data was dropped.
    fn clear(&mut self, seq: SequenceNumber) -> bool {
        if self.data.is_none() || seq < self.seq {
            return false;
        }
        self.data = None;
        true
    }
}

/// A PNG waiting for the serving thread, and where to send the result.
type Pending = (Vec<u8>, Sender<Result<(), String>>);

struct Transfer {
    data: Arc<Vec<u8>>,
    offset: usize,
    target: Atom,
    started: Instant,
}

pub struct Owner {
    conn: Arc<RustConnection>,
    win: Window,
    atoms: Atoms,
    chunk: usize,
    pending: Mutex<Option<Pending>>,
}

impl Owner {
    pub fn connect() -> Result<Self, String> {
        let (conn, screen) = x11rb::connect(None).map_err(|e| e.to_string())?;
        let root = conn.setup().roots[screen].root;
        let intern = |name: &[u8]| -> Result<Atom, String> {
            Ok(conn
                .intern_atom(false, name)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?
                .atom)
        };
        let atoms = Atoms {
            clipboard: intern(b"CLIPBOARD")?,
            targets: intern(b"TARGETS")?,
            timestamp: intern(b"TIMESTAMP")?,
            png: intern(b"image/png")?,
            incr: intern(b"INCR")?,
            stamp: intern(b"_NOSBAR_CLIPBOARD_TIME")?,
        };
        let win = conn.generate_id().map_err(|e| e.to_string())?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            win,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .map_err(|e| e.to_string())?;
        conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"nosbar clipboard",
        )
        .map_err(|e| e.to_string())?;
        conn.flush().map_err(|e| e.to_string())?;
        let max = conn.maximum_request_bytes();
        Ok(Self {
            conn: Arc::new(conn),
            win,
            atoms,
            chunk: CHUNK.min(max.saturating_sub(1024)).max(4096),
            pending: Mutex::new(None),
        })
    }

    /// Take the CLIPBOARD with `png`. Needs `serve` running on another
    /// thread; returns once the X server says we own it.
    pub fn set_png(&self, png: Vec<u8>) -> Result<(), String> {
        let (tx, rx) = channel();
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some((png, tx));
        // Its PropertyNotify wakes `serve` with a server timestamp.
        let sent = self
            .conn
            .change_property8(
                PropMode::APPEND,
                self.win,
                self.atoms.stamp,
                AtomEnum::INTEGER,
                &[],
            )
            .map_err(|e| e.to_string())
            .and_then(|_| self.conn.flush().map_err(|e| e.to_string()));
        let result = match sent {
            Ok(()) => rx
                .recv_timeout(TAKE_TIMEOUT)
                .unwrap_or_else(|_| Err("the clipboard thread did not answer".into())),
            Err(e) => Err(e),
        };
        if result.is_err() {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
        }
        result
    }

    /// Serving thread: become the owner at `time` with `png`.
    fn take(&self, held: &mut Held, png: Vec<u8>, time: Timestamp) -> Result<(), String> {
        let c = &self.conn;
        let seq = c
            .set_selection_owner(self.win, self.atoms.clipboard, time)
            .map_err(|e| e.to_string())?
            .sequence_number();
        let owner = c
            .get_selection_owner(self.atoms.clipboard)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .owner;
        if owner != self.win {
            *held = Held::default();
            return Err("could not take the clipboard".into());
        }
        held.take(Arc::new(png), time, seq);
        Ok(())
    }

    /// Serve requests until `until_lost` and the selection, once taken, is
    /// lost again (standalone mode), or forever (daemon).
    pub fn serve(&self, until_lost: bool) -> Result<(), String> {
        let mut transfers: HashMap<(Window, Atom), Transfer> = HashMap::new();
        let mut held = Held::default();
        let mut attempted = false;
        loop {
            // Standalone wakes up now and then so a requestor that stopped
            // reading cannot keep the process alive after the selection is
            // gone. The daemon just blocks.
            let event = if until_lost {
                self.wait_timeout(Duration::from_secs(5))?
            } else {
                Some(
                    self.conn
                        .wait_for_event_with_sequence()
                        .map_err(|e| e.to_string())?,
                )
            };
            let stale: Vec<(Window, Atom)> = transfers
                .iter()
                .filter(|(_, t)| t.started.elapsed() >= STALE)
                .map(|(k, _)| *k)
                .collect();
            for key in stale {
                self.finish(&mut transfers, key);
            }
            match event {
                Some((Event::PropertyNotify(e), _))
                    if e.window == self.win && e.atom == self.atoms.stamp =>
                {
                    let pending = self
                        .pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take();
                    if let Some((png, reply)) = pending {
                        attempted = true;
                        let _ = reply.send(self.take(&mut held, png, e.time));
                    }
                }
                Some((Event::SelectionRequest(req), _)) => {
                    if let Err(e) = self.answer(&req, &held, &mut transfers) {
                        eprintln!("nosbar: screenshot clipboard: {e}");
                    }
                }
                Some((Event::SelectionClear(e), seq)) if e.selection == self.atoms.clipboard => {
                    held.clear(seq);
                }
                Some((Event::PropertyNotify(e), _)) if e.state == Property::DELETE => {
                    if let Some(t) = transfers.get_mut(&(e.window, e.atom)) {
                        if self.send_chunk(e.window, e.atom, t)? {
                            self.finish(&mut transfers, (e.window, e.atom));
                        }
                    }
                }
                // The requestor went away mid-INCR: forget its transfers.
                Some((Event::DestroyNotify(e), _)) => {
                    transfers.retain(|(w, _), _| *w != e.window);
                }
                Some((Event::Error(err), _))
                    if transfers.keys().any(|(w, _)| *w == err.bad_value) =>
                {
                    transfers.retain(|(w, _), _| *w != err.bad_value);
                }
                _ => {}
            }
            if until_lost && attempted && transfers.is_empty() && held.data.is_none() {
                return Ok(());
            }
        }
    }

    /// Wait up to `timeout` for an event (the only thread reading events).
    fn wait_timeout(&self, timeout: Duration) -> Result<Option<(Event, SequenceNumber)>, String> {
        use std::os::fd::AsRawFd;
        let poll = || {
            self.conn
                .poll_for_event_with_sequence()
                .map_err(|e| e.to_string())
        };
        if let Some(ev) = poll()? {
            return Ok(Some(ev));
        }
        let mut pfd = libc::pollfd {
            fd: self.conn.stream().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd for the duration of the call.
        unsafe { libc::poll(&mut pfd, 1, timeout.as_millis() as i32) };
        poll()
    }

    /// Forget a transfer and stop watching its window once no other
    /// transfer uses it.
    fn finish(&self, transfers: &mut HashMap<(Window, Atom), Transfer>, key: (Window, Atom)) {
        transfers.remove(&key);
        if !transfers.keys().any(|(w, _)| *w == key.0) {
            let _ = self.conn.change_window_attributes(
                key.0,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT),
            );
            let _ = self.conn.flush();
        }
    }

    /// Next INCR chunk; true once the final empty chunk is written.
    fn send_chunk(&self, win: Window, prop: Atom, t: &mut Transfer) -> Result<bool, String> {
        let end = (t.offset + self.chunk).min(t.data.len());
        self.conn
            .change_property8(
                PropMode::REPLACE,
                win,
                prop,
                t.target,
                &t.data[t.offset..end],
            )
            .map_err(|e| e.to_string())?;
        self.conn.flush().map_err(|e| e.to_string())?;
        let done = t.offset == end;
        t.offset = end;
        Ok(done)
    }

    fn answer(
        &self,
        req: &SelectionRequestEvent,
        held: &Held,
        transfers: &mut HashMap<(Window, Atom), Transfer>,
    ) -> Result<(), String> {
        let c = &self.conn;
        let a = &self.atoms;
        // Obsolete clients leave the property empty: use the target.
        let prop = if req.property == NONE {
            req.target
        } else {
            req.property
        };
        let data = held.data.clone();
        let mut ok = req.selection == a.clipboard && req.owner == self.win;
        if ok {
            match (req.target, data) {
                (t, Some(_)) if t == a.targets => {
                    c.change_property32(
                        PropMode::REPLACE,
                        req.requestor,
                        prop,
                        AtomEnum::ATOM,
                        &[a.targets, a.timestamp, a.png],
                    )
                    .map_err(|e| e.to_string())?;
                }
                (t, Some(_)) if t == a.timestamp => {
                    c.change_property32(
                        PropMode::REPLACE,
                        req.requestor,
                        prop,
                        AtomEnum::INTEGER,
                        &[held.time],
                    )
                    .map_err(|e| e.to_string())?;
                }
                (t, Some(data)) if t == a.png => {
                    if data.len() <= self.chunk {
                        c.change_property8(PropMode::REPLACE, req.requestor, prop, a.png, &data)
                            .map_err(|e| e.to_string())?;
                    } else {
                        // INCR: announce the size, then one chunk per
                        // deletion of the property by the requestor.
                        c.change_window_attributes(
                            req.requestor,
                            &ChangeWindowAttributesAux::new().event_mask(
                                EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY,
                            ),
                        )
                        .map_err(|e| e.to_string())?;
                        c.change_property32(
                            PropMode::REPLACE,
                            req.requestor,
                            prop,
                            a.incr,
                            &[data.len() as u32],
                        )
                        .map_err(|e| e.to_string())?;
                        transfers.insert(
                            (req.requestor, prop),
                            Transfer {
                                data,
                                offset: 0,
                                target: a.png,
                                started: Instant::now(),
                            },
                        );
                    }
                }
                _ => ok = false,
            }
        }
        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: req.time,
            requestor: req.requestor,
            selection: req.selection,
            target: req.target,
            property: if ok { prop } else { NONE },
        };
        c.send_event(false, req.requestor, EventMask::NO_EVENT, notify)
            .map_err(|e| e.to_string())?;
        c.flush().map_err(|e| e.to_string())
    }
}

/// The serving thread: its result once it stops.
pub type Serving = std::thread::JoinHandle<Result<(), String>>;

/// A new owner with its serving thread (`serve(until_lost)`).
pub fn spawn(until_lost: bool) -> Result<(&'static Owner, Serving), String> {
    let owner: &'static Owner = Box::leak(Box::new(Owner::connect()?));
    let handle = std::thread::Builder::new()
        .name("screenshot-clipboard".into())
        .spawn(move || owner.serve(until_lost))
        .map_err(|e| e.to_string())?;
    Ok((owner, handle))
}

/// The daemon's owner: one connection and serving thread for the process,
/// created on first use (retried on the next capture if X was not ready).
pub fn daemon() -> Result<&'static Owner, String> {
    static OWNER: Mutex<Option<&'static Owner>> = Mutex::new(None);
    let mut slot = OWNER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(owner) = *slot {
        return Ok(owner);
    }
    let (owner, _) = spawn(false)?;
    *slot = Some(owner);
    Ok(owner)
}

#[cfg(test)]
mod tests {
    use super::Held;
    use std::sync::Arc;

    #[test]
    fn stale_selection_clear_keeps_the_new_png() {
        let mut held = Held::default();
        assert!(!held.clear(5), "nothing to drop");
        held.take(Arc::new(vec![1]), 1234, 10);
        // Queued before our SetSelectionOwner (seq 10) was processed: it
        // ended the previous ownership, not this one.
        assert!(!held.clear(9));
        assert!(held.data.is_some());
        assert_eq!(held.time, 1234);
        // Someone took the selection after us.
        assert!(held.clear(10));
        assert!(held.data.is_none());
        assert!(!held.clear(11));
        // A new capture after a newer clear.
        held.take(Arc::new(vec![2]), 1300, 20);
        assert!(!held.clear(12));
        assert!(held.clear(25));
    }
}
