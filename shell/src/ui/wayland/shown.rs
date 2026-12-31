//! When a frame was seen (`wp_presentation`), for `ui::frames`. Asked only
//! while that is on.

use std::time::{Duration, Instant};

use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};

use super::super::frames;
use super::{App, Engine, Win, Wl};

impl Wl {
    /// Before the commit of a frame of `s`: say when it is on the screen.
    pub fn ask_shown(&self, s: &WlSurface) {
        if !frames::on() {
            return;
        }
        let seq = frames::next();
        if let Some(p) = &self.presentation {
            p.feedback(s, &self.qh, seq);
        }
    }
}

impl<A: App> Engine<A> {
    /// A turn of the loop, that started at `since`, is over.
    pub(super) fn turn_over(&self, since: Instant) {
        if !frames::on() {
            return;
        }
        let now = Instant::now();
        let moves = |w: &&Win<A::Msg>| {
            w.anim.as_ref().is_some_and(|a| !a.done(now))
                || w.panel_moving(now)
                || w.recolor.is_some()
                || w.vs.moving.rolling()
                || w.vs.icons.moving()
                || (self.app.animating(&w.spec.name) && self.app.still_for(&w.spec.name).is_none())
        };
        let moving = self.wins.iter().filter(|w| w.mapped).filter(moves).chain(self.closing.iter().filter(moves));
        frames::turn(since, moving.map(|w| w.spec.name.as_str()));
    }
}

impl Dispatch<wp_presentation::WpPresentation, ()> for Wl {
    fn event(_: &mut Self, _: &wp_presentation::WpPresentation, _: wp_presentation::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        // The clock: CLOCK_MONOTONIC in all of them.
    }
}

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, u64> for Wl {
    fn event(
        _: &mut Self,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        seq: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_presentation_feedback::Event::Presented { tv_sec_hi, tv_sec_lo, tv_nsec, refresh, .. } => {
                let secs = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
                frames::shown(*seq, Duration::new(secs, tv_nsec), refresh);
            }
            wp_presentation_feedback::Event::Discarded => frames::lost(*seq),
            _ => {}
        }
    }
}
