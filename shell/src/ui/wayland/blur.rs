//! The compositor's own blur behind a surface (`ext-background-effect-v1`):
//! for the glass over something the bar can't take a picture of. It says which
//! pieces of the surface, so the shadow around the body stays as it is, and
//! needs no rule of the compositor.

use std::cell::RefCell;
use std::collections::HashMap;

use wayland_client::backend::ObjectId;
use wayland_client::protocol::wl_surface;
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::{ext_background_effect_manager_v1 as manager, ext_background_effect_surface_v1 as effect};

use super::super::shape::Px;
use super::wl::{Role, Surf, Wl, R};

/// What the compositor has of it.
#[derive(Default)]
pub struct Global {
    pub manager: Option<manager::ExtBackgroundEffectManagerV1>,
    /// It blurs now: it may stop, and say so.
    on: bool,
    /// What each surface was given: a second one for the same is an error.
    said: RefCell<HashMap<ObjectId, Said>>,
}

struct Said {
    of: wl_surface::WlSurface,
    effect: effect::ExtBackgroundEffectSurfaceV1,
    body: Vec<Px>,
}

/// The least there is of a color: Hyprland blurs nothing behind a pixel that is
/// all clear, and nobody sees this.
pub(super) const HARDLY: u32 = 0x0100_0000;

impl Wl {
    /// The same for a hosted window, those pieces in logical px of its output:
    /// what is behind its box. The box is a subsurface, and Hyprland (0.57) only
    /// blurs behind the surface of the layer itself: it is asked of that one,
    /// that covers the output.
    pub(super) fn blur_under(&self, s: &Surf, body: &[Px]) -> R<bool> {
        let Role::Hosted(h) = &s.role else { return Ok(false) };
        if !self.blur_behind(&h.wl, body) {
            return Ok(false);
        }
        // Not over a dialog's dimmer, that is enough.
        if h.fill().is_none_or(|c| c == 0 || c == HARDLY) {
            self.host_fill(s, 0)?;
        }
        Ok(true)
    }
    pub(super) fn blurs_behind(&self, s: &wl_surface::WlSurface) -> bool {
        self.blur.said.borrow().contains_key(&s.id())
    }

    fn blurs(&self) -> bool {
        self.blur.manager.is_some() && self.blur.on
    }

    /// Blur what is behind those pieces of `s` (its logical pixels) from its
    /// next commit on, and nothing else of it; none: nothing any more. True
    /// when that is not what it had. Before a surface goes, none.
    fn blur_behind(&self, s: &wl_surface::WlSurface, body: &[Px]) -> bool {
        let mut said = self.blur.said.borrow_mut();
        // A surface that went took its blur along.
        said.retain(|_, b| b.of.is_alive() || {
            b.effect.destroy();
            false
        });
        if said.get(&s.id()).map_or(&[][..], |b| &b.body) == body {
            return false;
        }
        let Some(compositor) = &self.compositor else { return false };
        if body.is_empty() || !self.blurs() {
            return said.remove(&s.id()).map(|b| b.effect.destroy()).is_some();
        }
        let region = compositor.create_region(&self.qh, ());
        for r in body.iter().filter(|r| !r.is_empty()) {
            region.add(r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0);
        }
        let b = said.entry(s.id()).or_insert_with(|| {
            let manager = self.blur.manager.as_ref().expect("it blurs");
            Said { of: s.clone(), effect: manager.get_background_effect(s, &self.qh, ()), body: Vec::new() }
        });
        b.effect.set_blur_region(Some(&region));
        region.destroy();
        b.body = body.to_vec();
        true
    }
}

impl Dispatch<manager::ExtBackgroundEffectManagerV1, ()> for Wl {
    fn event(st: &mut Self, _: &manager::ExtBackgroundEffectManagerV1, ev: manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let manager::Event::Capabilities { flags } = ev {
            st.blur.on = matches!(flags, WEnum::Value(f) if f.contains(manager::Capability::Blur));
            crate::services::behind::compositor_blurs(st.blur.on);
        }
    }
}
delegate_noop!(Wl: ignore effect::ExtBackgroundEffectSurfaceV1);
