//! Read one selection at a time. Data-control v1 excludes the primary
//! selection, and lets us inspect privacy hints before requesting any bytes.
use std::io::{PipeReader, Read};
use std::os::fd::{AsFd, AsRawFd};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1 as Offer},
};

fn mime(types: &[String]) -> Option<(&str, bool)> {
    if types
        .iter()
        .any(|s| s.eq_ignore_ascii_case("x-kde-passwordManagerHint") || s == "application/x-secret")
    {
        return None;
    }
    for target in [
        "text/plain;charset=utf-8",
        "UTF8_STRING",
        "text/plain",
        "image/png",
        "STRING",
    ] {
        if let Some(t) = types.iter().find(|s| s.eq_ignore_ascii_case(target)) {
            return Some((t, target == "image/png"));
        }
    }
    None
}

struct Transfer {
    reader: PipeReader,
    bytes: Vec<u8>,
    image: bool,
}

#[derive(Default)]
struct State {
    manager: Option<Manager>,
    seat: Option<wl_seat::WlSeat>,
    types: Vec<String>,
    transfer: Option<Transfer>,
    finished: bool,
}

impl State {
    fn receive(&mut self, offer: &Offer) -> std::io::Result<()> {
        if let Some((mime, image)) = mime(&self.types) {
            let (reader, writer) = std::io::pipe()?;
            offer.receive(mime.into(), writer.as_fd());
            self.transfer = Some(Transfer {
                reader,
                image,
                bytes: vec![],
            });
        }
        Ok(())
    }

    fn read_chunk(&mut self) {
        let Some(t) = self.transfer.as_mut() else {
            return;
        };
        let mut chunk = [0; 16384];
        match t.reader.read(&mut chunk) {
            Ok(0) => {
                let t = self.transfer.take().unwrap();
                super::store(t.bytes, t.image);
            }
            Ok(n) if t.bytes.len() + n <= super::MAX_BYTES => {
                t.bytes.extend_from_slice(&chunk[..n])
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => (),
            _ => self.transfer = None,
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        s: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_seat" if s.seat.is_none() => s.seat = Some(registry.bind(name, 1, q, ())),
                "zwlr_data_control_manager_v1" => s.manager = Some(registry.bind(name, 1, q, ())),
                _ => (),
            }
        }
    }
}

impl Dispatch<Device, ()> for State {
    event_created_child!(State, Device, [device::EVT_DATA_OFFER_OPCODE => (Offer, ())]);
    fn event(
        s: &mut Self,
        _: &Device,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::DataOffer { .. } => s.types.clear(),
            device::Event::Selection { id } => {
                s.transfer = None;
                if let Some(offer) = id {
                    if let Err(e) = s.receive(&offer) {
                        eprintln!("nosbar: clipboard: {e}");
                    }
                    offer.destroy();
                }
            }
            device::Event::Finished => s.finished = true,
            _ => (),
        }
    }
}
impl Dispatch<Offer, ()> for State {
    fn event(
        s: &mut Self,
        _: &Offer,
        event: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            s.types.push(mime_type);
        }
    }
}
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore wl_seat::WlSeat);

pub(super) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let mut queue = conn.new_event_queue();
    let q = queue.handle();
    let mut s = State::default();
    conn.display().get_registry(&q, ());
    queue.roundtrip(&mut s)?;
    let manager = s.manager.as_ref().ok_or("data control unavailable")?;
    let seat = s.seat.as_ref().ok_or("no seat")?;
    let _device = manager.get_data_device(seat, &q, ());
    loop {
        queue.dispatch_pending(&mut s)?;
        if s.finished {
            return Ok(());
        }
        let fd = s.transfer.as_ref().map_or(-1, |t| t.reader.as_raw_fd());
        if crate::services::wl::wait(&queue, fd, -1)? {
            s.read_chunk();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspect_all_types_before_reading() {
        let mut types = vec!["image/png".into()];
        assert_eq!(mime(&types), Some(("image/png", true)));
        types.push("text/plain;charset=UTF-8".into());
        assert_eq!(mime(&types), Some(("text/plain;charset=UTF-8", false)));
        types.push("x-kde-passwordManagerHint".into());
        assert_eq!(mime(&types), None);
        assert_eq!(mime(&["application/octet-stream".into()]), None);
    }
}
