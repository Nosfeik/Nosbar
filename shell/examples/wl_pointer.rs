//! Test tool: a virtual pointer for a headless compositor (wlr-virtual-pointer).
//! Headless sway has no input devices, so `swaymsg seat cursor` reaches no
//! client; this one gives the seat a pointer and drives it from stdin:
//!
//!   move X Y      absolute position in output pixels
//!   move X Y W H  the same in a W×H layout (several outputs)
//!   down B / up B / click B    button 1 (left), 2 (middle) or 3 (right)
//!   scroll N      N wheel steps, positive = down
//!   sleep MS
//!
//! Run inside the compositor: `cargo run --example wl_pointer < script`.

use std::io::BufRead;
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_output, wl_pointer, wl_registry, wl_seat};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1 as mgr, zwlr_virtual_pointer_v1 as vp};

#[derive(Default)]
struct St {
    seat: Option<wl_seat::WlSeat>,
    manager: Option<mgr::ZwlrVirtualPointerManagerV1>,
    size: (u32, u32),
}

impl Dispatch<wl_registry::WlRegistry, ()> for St {
    fn event(st: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = ev {
            match interface.as_str() {
                "wl_seat" => st.seat = Some(reg.bind(name, version.min(5), qh, ())),
                "wl_output" => {
                    reg.bind::<wl_output::WlOutput, _, _>(name, version.min(2), qh, ());
                }
                "zwlr_virtual_pointer_manager_v1" => st.manager = Some(reg.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for St {
    fn event(st: &mut Self, _: &wl_output::WlOutput, ev: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Mode { width, height, .. } = ev {
            if st.size == (0, 0) {
                st.size = (width as u32, height as u32);
            }
        }
    }
}

delegate_noop!(St: ignore wl_seat::WlSeat);
delegate_noop!(St: ignore mgr::ZwlrVirtualPointerManagerV1);
delegate_noop!(St: ignore vp::ZwlrVirtualPointerV1);

fn main() {
    let conn = Connection::connect_to_env().expect("wayland");
    let mut q = conn.new_event_queue();
    let qh = q.handle();
    conn.display().get_registry(&qh, ());
    let mut st = St::default();
    q.roundtrip(&mut st).unwrap();
    q.roundtrip(&mut st).unwrap();
    let m = st.manager.as_ref().expect("no zwlr_virtual_pointer_manager_v1");
    let p = m.create_virtual_pointer(st.seat.as_ref(), &qh, ());
    let t0 = Instant::now();
    let time = || t0.elapsed().as_millis() as u32;
    let (w, h) = if st.size == (0, 0) { (1920, 1080) } else { st.size };
    let button = |b: &str| match b {
        "2" => 0x112,
        "3" => 0x111,
        _ => 0x110,
    };
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let a: Vec<&str> = line.split_whitespace().collect();
        match a.as_slice() {
            ["move", x, y] => {
                p.motion_absolute(time(), x.parse().unwrap(), y.parse().unwrap(), w, h);
                p.frame();
            }
            ["move", x, y, lw, lh] => {
                p.motion_absolute(time(), x.parse().unwrap(), y.parse().unwrap(), lw.parse().unwrap(), lh.parse().unwrap());
                p.frame();
            }
            ["down", b] | ["up", b] => {
                let state = if a[0] == "down" { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released };
                p.button(time(), button(b), state);
                p.frame();
            }
            ["click", b] => {
                p.button(time(), button(b), wl_pointer::ButtonState::Pressed);
                p.frame();
                p.button(time(), button(b), wl_pointer::ButtonState::Released);
                p.frame();
            }
            ["scroll", n] => {
                let n: i32 = n.parse().unwrap();
                p.axis_source(wl_pointer::AxisSource::Wheel);
                p.axis_discrete(time(), wl_pointer::Axis::VerticalScroll, 15.0 * n as f64, n);
                p.frame();
            }
            ["sleep", ms] => {
                conn.flush().unwrap();
                std::thread::sleep(Duration::from_millis(ms.parse().unwrap()));
            }
            _ => {}
        }
        conn.flush().unwrap();
        let _ = q.roundtrip(&mut st);
    }
    p.destroy();
    let _ = q.roundtrip(&mut st);
}
