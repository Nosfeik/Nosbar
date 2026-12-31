//! View transitions of the osd, the caps lock osd, the notification popups
//! and the notification list of quick settings (`ui::transition`).
//!
//! Like `QsShape`: after every change the app compares what these windows
//! show with what they showed and asks for the transition that fits. The
//! osd's level bar glides (`ui::tween`, key `LEVEL`). The list of quick
//! settings is `QsShape`'s window: it asks `bell_list` when only the
//! notifications changed.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use super::bar::{json_f64, json_list};
use super::{BarPos, State};
use crate::ui::transition::{motion, Motion};
use crate::ui::{tween, Effect, Side, Transition};

/// Glide key of the osd's level (`ui::tween`).
pub(super) const LEVEL: &str = "osd/level";
/// Glide of the profile osd's selection (`ui::tween`), in options: it
/// starts from the profile before when the osd comes up with a new one.
pub(super) const PROFILE_GLIDE: &str = "osd/profile";
/// The profiles in the order every style's osd shows them (asusctl ids:
/// Quiet, Balanced, Performance).
pub(super) const PROFILES: [u64; 3] = [2, 0, 1];

/// Where profile `id` sits in the osd (for `PROFILE_GLIDE`).
pub(super) fn profile_slot(id: u64) -> Option<f32> {
    PROFILES.iter().position(|p| *p == id).map(|i| i as f32)
}

/// How far a toast travels from the bar (logical px).
const NOTE_SLIDE: f32 = 48.0;
/// The quick settings cards: in from the left, out to the right.
const CENTER_SLIDE: f32 = 32.0;
/// The osd pills come out of their screen edge.
const OSD_SLIDE: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OsdKind {
    Volume,
    Brightness,
    Mic,
    Keyboard,
    /// With no level: a state and its name.
    Other,
    Profile,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct OsdShape {
    kind: OsdKind,
    muted: bool,
    level: f32,
}

impl OsdShape {
    fn of(st: &State) -> Self {
        let now = super::osd::shown(st);
        let kind = match now.kind {
            "profile" => OsdKind::Profile,
            "brightness" => OsdKind::Brightness,
            "mic" => OsdKind::Mic,
            "keyboard" => OsdKind::Keyboard,
            "volume" => OsdKind::Volume,
            _ => OsdKind::Other,
        };
        Self { kind, muted: now.muted, level: now.level.unwrap_or(0.0) as f32 }
    }

    /// The side its pill sits on: the volume and brightness pill on the
    /// right edge, the profile capsule at the bottom.
    fn edge(&self) -> Side {
        match self.kind {
            OsdKind::Profile | OsdKind::Other => Side::Bottom,
            // Ajustes → Notificaciones → Posición del OSD.
            _ => match crate::settings::with(crate::settings::Settings::osd_position) {
                "left" => Side::Left,
                "bottom" => Side::Bottom,
                _ => Side::Right,
            },
        }
    }
}

fn opposite(s: Side) -> Side {
    match s {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
        Side::Top => Side::Bottom,
        Side::Bottom => Side::Top,
    }
}

/// Toasts: id and a hash of what the card shows, in order.
fn popups(st: &State) -> Vec<(i64, u64)> {
    json_list(st.topic("notifications"), "popups")
        .iter()
        .map(|n| {
            let mut h = DefaultHasher::new();
            n.to_string().hash(&mut h);
            (json_f64(n, "id") as i64, h.finish())
        })
        .collect()
}

/// The transitions of the osd, lock_osd and notifications_popup.
#[derive(Debug, Default)]
pub(super) struct OsdMotion {
    osd: Option<OsdShape>,
    lock: Option<bool>,
    popups: Vec<(i64, u64)>,
    /// The ROG profile as of the last change, and the one before it with
    /// when it changed: the profile osd comes up right after (Fn+F5) and
    /// slides from that one.
    profile: Option<u64>,
    before: Option<(u64, Instant)>,
}

/// How long after a profile change an osd that comes up still slides
/// from the profile before.
const PROFILE_FRESH: Duration = Duration::from_secs(2);

impl OsdMotion {
    /// What changed since the last call, as transitions.
    pub fn step(&mut self, st: &State, osd: bool, lock: bool) -> Vec<Effect> {
        let mut fx = Vec::new();
        let mut push = |window: &str, t: Option<Transition>| {
            if let Some(transition) = t {
                fx.push(Effect::Transition { window: window.into(), transition });
            }
        };
        let profile = st.topic("rog").get("profile").and_then(serde_json::Value::as_u64);
        if profile != self.profile {
            // On the osd already, the pill slides by itself.
            let shown = self.osd.is_some_and(|o| o.kind == OsdKind::Profile);
            self.before = self.profile.zip(profile).filter(|_| !shown).map(|(old, _)| (old, crate::ui::transition::now()));
            self.profile = profile;
        }
        let osd = osd.then(|| OsdShape::of(st));
        push("osd", self.osd_change(osd));
        let lock = lock.then(|| super::osd::caps(st));
        push("lock_osd", lock_change(self.lock, lock));
        self.lock = lock;
        let popups = popups(st);
        push("notifications_popup", popups_change(&self.popups, &popups, super::note_motion_pos(st.pos)));
        self.popups = popups;
        fx
    }

    /// The profile osd comes up with a new profile: its pill starts on the
    /// one before and slides (`PROFILE_GLIDE`). Shown already, it slides by
    /// itself.
    fn profile_from_before(&mut self, shape: OsdShape) {
        let before = self.before.take().filter(|(_, at)| crate::ui::transition::now().saturating_duration_since(*at) < PROFILE_FRESH);
        if shape.kind != OsdKind::Profile {
            return;
        }
        if let (Some((old, _)), Some(new)) = (before, self.profile) {
            if let (Some(from), Some(to)) = (profile_slot(old), profile_slot(new)) {
                tween::glide(PROFILE_GLIDE, from, to, tween::DEFAULT_MS);
            }
        }
    }

    fn osd_change(&mut self, new: Option<OsdShape>) -> Option<Transition> {
        let old = std::mem::replace(&mut self.osd, new);
        match (old, new) {
            (None, None) => None,
            (None, Some(n)) => {
                // Opens on the level it has, no glide from an old one.
                tween::forget("osd");
                self.profile_from_before(n);
                Some(Transition::nudge(n.edge(), OSD_SLIDE))
            }
            // Back into its edge, a little slower: it goes on its own.
            (Some(o), None) => Some(Transition::nudge(opposite(o.edge()), OSD_SLIDE).ms(240)),
            (Some(o), Some(n)) if o.kind != n.kind => {
                tween::forget("osd");
                self.profile_from_before(n);
                Some(Transition::fade())
            }
            (Some(o), Some(n)) => {
                // The bar glides to the new level (the view); with reduced
                // motion it jumps, so the picture crossfades instead.
                let reduced = o.level != n.level && motion() == Motion::Reduced;
                (o.muted != n.muted || reduced).then(Transition::fade)
            }
        }
    }
}

/// Caps Lock osd: it rises a little in the middle of the screen, goes back
/// down, and crossfades when the state flips while it shows.
fn lock_change(old: Option<bool>, new: Option<bool>) -> Option<Transition> {
    match (old, new) {
        (None, Some(_)) => Some(Transition::nudge(Side::Bottom, OSD_SLIDE)),
        (Some(_), None) => Some(Transition::nudge(Side::Top, OSD_SLIDE).ms(240)),
        (Some(a), Some(b)) if a != b => Some(Transition::fade()),
        _ => None,
    }
}

/// Toasts come out of the bar and go back into it; the rest move to their
/// new place (FLIP, names `note-<id>`).
fn popups_change(old: &[(i64, u64)], new: &[(i64, u64)], bar: BarPos) -> Option<Transition> {
    let (toward, away) = bar.sides();
    let has = |l: &[(i64, u64)], id: i64| l.iter().any(|(i, _)| *i == id);
    let added = new.iter().any(|(id, _)| !has(old, *id));
    let removed = old.iter().any(|(id, _)| !has(new, *id));
    match (old.is_empty(), new.is_empty()) {
        (true, true) => None,
        (true, false) => Some(Transition::nudge(toward, NOTE_SLIDE)),
        (false, true) => Some(Transition::nudge(away, NOTE_SLIDE).ms(220)),
        _ if added => Some(Transition::nudge(toward, NOTE_SLIDE).stagger(40)),
        _ if removed => Some(Transition::nudge(away, NOTE_SLIDE)),
        _ if old != new => Some(Transition::fade()),
        _ => None,
    }
}

/// The notification list of quick settings (group `qs-notes`) when only
/// it changed (ids in order; `regrouped`: a group opened or closed): new
/// cards slide in from the left, closed ones leave to the right and the
/// rest close the gap; «Borrar» takes them out one after another.
pub(super) fn bell_list(old_ids: &[i64], new_ids: &[i64], regrouped: bool) -> Option<Transition> {
    if old_ids == new_ids && !regrouped {
        return None;
    }
    let t = Transition::nudge(Side::Left, CENTER_SLIDE).on("qs-notes");
    let added = new_ids.iter().any(|id| !old_ids.contains(id));
    let removed: Vec<_> = old_ids.iter().filter(|id| !new_ids.contains(id)).collect();
    Some(if added || regrouped {
        t.stagger(30)
    } else if new_ids.is_empty() && removed.len() > 1 {
        t.stagger_out(40)
    } else {
        t
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::transition::Kind;
    use serde_json::json;

    fn nudge_from(t: &Transition) -> Option<Side> {
        match t.kind {
            Kind::Slide { from, distance: Some(_) } => Some(from),
            _ => None,
        }
    }

    #[test]
    fn toasts_come_out_of_the_bar_and_go_back_into_it() {
        let a = [(1, 10)];
        let ab = [(1, 10), (2, 20)];
        let b = [(2, 20)];
        let open = popups_change(&[], &a, BarPos::Left).unwrap();
        assert_eq!(nudge_from(&open), Some(Side::Left));
        let close = popups_change(&a, &[], BarPos::Left).unwrap();
        assert_eq!(nudge_from(&close), Some(Side::Right));
        let more = popups_change(&a, &ab, BarPos::Left).unwrap();
        assert_eq!((nudge_from(&more), more.stagger_ms), (Some(Side::Left), 40));
        let less = popups_change(&ab, &b, BarPos::Left).unwrap();
        assert_eq!(nudge_from(&less), Some(Side::Right));
        // Top bar: down from it, back up into it.
        assert_eq!(nudge_from(&popups_change(&[], &a, BarPos::Top).unwrap()), Some(Side::Top));
        assert_eq!(nudge_from(&popups_change(&a, &[], BarPos::Top).unwrap()), Some(Side::Bottom));
        // A card that changes in place crossfades; nothing new, nothing.
        assert_eq!(popups_change(&a, &[(1, 11)], BarPos::Left).unwrap().kind, Kind::Fade);
        assert!(popups_change(&ab, &ab, BarPos::Left).is_none());
    }

    #[test]
    fn quick_settings_cards_enter_leave_and_clear_in_turn() {
        assert!(bell_list(&[1, 2], &[1, 2], false).is_none());
        let arrive = bell_list(&[1], &[1, 2], false).unwrap();
        assert_eq!(arrive.group.as_deref(), Some("qs-notes"));
        assert_eq!((nudge_from(&arrive), arrive.stagger_ms), (Some(Side::Left), 30));
        let close = bell_list(&[1, 2], &[2], false).unwrap();
        assert_eq!((close.stagger_ms, close.stagger_out_ms), (0, 0));
        let clear = bell_list(&[1, 2, 3], &[], false).unwrap();
        assert_eq!(clear.stagger_out_ms, 40);
        let expand = bell_list(&[1, 2, 3, 4], &[1, 2, 3, 4], true).unwrap();
        assert_eq!(expand.stagger_ms, 30);
    }

    #[test]
    fn the_bell_list_animates_through_quick_settings() {
        use crate::ui::App;
        use crate::views::{Msg, ShellApp};
        let mut app = ShellApp::new();
        app.bar_open = true;
        let qs = |fx: &[Effect]| {
            fx.iter().rev().find_map(|e| match e {
                Effect::Transition { window, transition } if window == "quicksettings" => Some(transition.clone()),
                _ => None,
            })
        };
        let note = |id: i64| json!({"id": id, "summary": "s", "app_name": "a"});
        let notes = |ids: &[i64]| json!({"dnd": {"enabled": false}, "notifications": ids.iter().map(|&i| note(i)).collect::<Vec<_>>()});
        app.on_topic("notifications", &notes(&[1]));
        app.take_effects();
        app.update(Msg::Toggle("quicksettings"));
        app.take_effects();
        // Only the list changed: one transition, the list's.
        app.on_topic("notifications", &notes(&[2, 1]));
        let fx = app.take_effects();
        let lists = fx.iter().filter(|e| matches!(e, Effect::Transition { window, .. } if window == "quicksettings")).count();
        assert_eq!((qs(&fx), lists), (bell_list(&[1], &[2, 1], false), 1));
        app.on_topic("notifications", &notes(&[]));
        assert_eq!(qs(&app.take_effects()).map(|t| t.stagger_out_ms), Some(40));
        // A tile changed too: the panel crossfades.
        app.on_topic("notifications", &json!({"dnd": {"enabled": true}, "notifications": [note(3)]}));
        assert_eq!(qs(&app.take_effects()), Some(super::super::popup_motion::qs_tiles()));
    }

    #[test]
    fn caps_osd_rises_sinks_and_crossfades() {
        assert_eq!(nudge_from(&lock_change(None, Some(true)).unwrap()), Some(Side::Bottom));
        assert_eq!(nudge_from(&lock_change(Some(true), None).unwrap()), Some(Side::Top));
        assert_eq!(lock_change(Some(true), Some(false)).unwrap().kind, Kind::Fade);
        assert!(lock_change(Some(true), Some(true)).is_none());
    }

    fn state(kind: &str, volume: f64, brightness: f64) -> State {
        let mut st = State {
            pos: BarPos::Left,
            screen: crate::ui::Screen { width: 1600, height: 1000 },
            topics: Default::default(),
            open: Default::default(),
            launcher_query: String::new(),
            clipboard_query: String::new(),
            notch: Default::default(),
            ui: Default::default(),
        };
        st.topics.insert("osd", json!({"kind": kind}));
        st.topics.insert("volume", json!({"level": volume, "muted": false}));
        st.topics.insert("brightness", json!({"level": brightness}));
        st
    }

    #[test]
    fn osd_opens_from_its_edge_and_its_bar_eases_to_each_level() {
        let mut m = OsdMotion::default();
        let fx = m.step(&state("volume", 30.0, 50.0), true, false);
        assert!(matches!(&fx[..], [Effect::Transition { window, transition }]
            if window == "osd" && nudge_from(transition) == Some(Side::Right)));
        // A new level: the bar glides (the view), no picture transition.
        let fx = m.step(&state("volume", 45.0, 50.0), true, false);
        assert!(fx.is_empty());
        // Another kind of osd: crossfade, and the bar starts over.
        let fx = m.step(&state("brightness", 45.0, 80.0), true, false);
        assert!(matches!(&fx[..], [Effect::Transition { transition, .. }] if transition.kind == Kind::Fade));
        // Closing: back into the right edge.
        let fx = m.step(&state("brightness", 45.0, 80.0), false, false);
        assert!(matches!(&fx[..], [Effect::Transition { transition, .. }] if nudge_from(transition) == Some(Side::Left)));
        // The profile capsule comes up from the bottom.
        let fx = m.step(&state("profile", 45.0, 80.0), true, false);
        assert!(matches!(&fx[..], [Effect::Transition { transition, .. }] if nudge_from(transition) == Some(Side::Bottom)));
    }

    /// Fn+F5: the profile changes, then the osd comes up on the profile
    /// before and its pill slides to the new one. Up already, the view
    /// slides it; an osd long after a change does not.
    #[test]
    fn the_profile_osd_slides_from_the_profile_before() {
        use crate::ui::transition::set_now;
        let full = motion() == Motion::Full;
        let rog = |profile: u64| {
            let mut st = state("profile", 45.0, 80.0);
            st.topics.insert("rog", json!({"profile": profile}));
            st
        };
        let (quiet, balanced, perf) = (profile_slot(2).unwrap(), profile_slot(0).unwrap(), profile_slot(1).unwrap());
        assert_eq!((quiet, balanced, perf), (0.0, 1.0, 2.0));
        let t0 = Instant::now();
        set_now(Some(t0));
        let mut m = OsdMotion::default();
        m.step(&rog(0), false, false);
        m.step(&rog(1), false, false);
        m.step(&rog(1), true, false);
        let shown = tween::value(PROFILE_GLIDE, perf, tween::DEFAULT_MS);
        assert_eq!(shown, if full { balanced } else { perf });
        set_now(Some(t0 + Duration::from_millis(5000)));
        assert_eq!(tween::value(PROFILE_GLIDE, perf, tween::DEFAULT_MS), perf);
        // Up already: the view glides from what it shows.
        m.step(&rog(2), true, false);
        let shown = tween::value(PROFILE_GLIDE, quiet, tween::DEFAULT_MS);
        assert_eq!(shown, if full { perf } else { quiet });
        // Closed, a change, and the osd only seconds later: no slide.
        set_now(Some(t0 + Duration::from_millis(10_000)));
        m.step(&rog(2), false, false);
        m.step(&rog(0), false, false);
        set_now(Some(t0 + Duration::from_millis(15_000)));
        m.step(&rog(0), true, false);
        assert_eq!(tween::value(PROFILE_GLIDE, balanced, tween::DEFAULT_MS), balanced);
        set_now(None);
    }

    /// Every style's profile osd: the fill sits under the active profile,
    /// and the options keep their places whichever is active.
    #[test]
    fn the_profile_fill_sits_under_the_active_profile() {
        use crate::theme::{scoped, ColorStyle, Theme};
        use crate::ui::probe::Probe;
        for style in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora] {
            scoped(Some((Theme::Light, style)));
            let mut places = Vec::new();
            for profile in PROFILES {
                tween::forget("osd");
                let mut st = state("profile", 45.0, 80.0);
                st.topics.insert("rog", json!({"profile": profile}));
                let el = if style == ColorStyle::Pildora { super::super::pildora::osd::volume(&st) } else { super::super::osd::volume(&st) };
                let mut probe = Probe::new();
                let pill = probe.rect_of(&el, 1600.0, 1000.0, "osd-profile-pill").expect("the fill");
                let inks = probe.ink(&el, 1600.0, 1000.0);
                let name = super::super::rog::short_profile(profile);
                let text = inks.iter().find(|i| i.what == format!("text:{name}")).expect("the name");
                let (mid, at) = (pill.0 + pill.2 / 2.0, text.rect.0 + text.rect.2 / 2.0);
                assert!(text.rect.0 >= pill.0 && text.rect.0 + text.rect.2 <= pill.0 + pill.2, "{style:?} {name}: {pill:?} {:?}", text.rect);
                assert!((mid - at).abs() < 16.0, "{style:?} {name}: fill at {mid}, name at {at}");
                let names: Vec<f32> = PROFILES
                    .iter()
                    .filter_map(|p| inks.iter().find(|i| i.what == format!("text:{}", super::super::rog::short_profile(*p))))
                    .map(|i| i.rect.0 + i.rect.2 / 2.0)
                    .collect();
                places.push(names);
            }
            for p in &places[1..] {
                for (a, b) in p.iter().zip(&places[0]) {
                    assert!((a - b).abs() < 3.0, "{style:?}: the options moved: {places:?}");
                }
            }
        }
        scoped(None);
    }

    /// While the fill glides it stays under the names (even through a view
    /// transition), and a name only takes the fill's ink as the fill
    /// reaches it: the target is not drawn in "on fill" ink over the bare
    /// capsule before the fill gets there.
    #[test]
    fn the_names_turn_as_the_fill_reaches_them() {
        use crate::theme::{scoped, ColorStyle, Theme};
        use crate::ui::transition::set_now;
        use crate::ui::{Color, Element, Kind};
        fn find<'a, M>(el: &'a Element<M>, name: &str) -> Option<&'a Element<M>> {
            if el.transition.as_deref() == Some(name) {
                return Some(el);
            }
            match &el.kind {
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().find_map(|c| find(c, name)),
                Kind::CenterBox { start, center, end, .. } => {
                    [start, center, end].into_iter().flatten().find_map(|c| find(c, name))
                }
                Kind::Scroll { child, .. } => find(child, name),
                _ => None,
            }
        }
        // The ink each text is drawn with (the nearest color up the tree).
        fn inks<M>(el: &Element<M>, ink: Option<Color>, out: &mut Vec<(String, Option<Color>)>) {
            let ink = el.style.color.or(ink);
            match &el.kind {
                Kind::Text { text, .. } => out.push((text.clone(), ink)),
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| inks(c, ink, out)),
                _ => {}
            }
        }
        assert_eq!(super::super::pildora::widgets::slide_cover(1.0, 1), 1.0);
        assert_eq!(super::super::pildora::widgets::slide_cover(1.5, 2), 0.5);
        assert_eq!(super::super::pildora::widgets::slide_cover(0.0, 2), 0.0);
        let full = motion() == Motion::Full;
        let t0 = Instant::now();
        for style in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora] {
            for theme in [Theme::Light, Theme::Dark] {
                scoped(Some((theme, style)));
                let mut st = state("profile", 45.0, 80.0);
                // Performance (slot 2) chosen, the fill still on Quiet (slot 0).
                st.topics.insert("rog", json!({"profile": 1}));
                set_now(Some(t0));
                tween::forget("osd");
                tween::glide(PROFILE_GLIDE, 0.0, 2.0, tween::DEFAULT_MS);
                let view = |st: &State| {
                    if style == ColorStyle::Pildora {
                        super::super::pildora::osd::volume(st)
                    } else {
                        super::super::osd::volume(st)
                    }
                };
                let el = view(&st);
                assert!(find(&el, "osd-profile-pill").expect("the fill").transition_under, "{style:?}: the fill flies over the names");
                let ink_of = |el: &Element<super::super::Msg>, name: &str| {
                    let mut out = Vec::new();
                    inks(el, None, &mut out);
                    out.into_iter().find(|(t, _)| t == name).and_then(|(_, c)| c).expect("the name's ink")
                };
                let (quiet, perf) = (super::super::rog::short_profile(2), super::super::rog::short_profile(1));
                let start = (ink_of(&el, &quiet), ink_of(&el, &perf));
                set_now(Some(t0 + Duration::from_millis(5000)));
                let el = view(&st);
                let end = (ink_of(&el, &quiet), ink_of(&el, &perf));
                if full {
                    // At the start Quiet has the fill's ink and Performance the plain one; at the end, the other way round.
                    assert_eq!((start.0, start.1), (end.1, end.0), "{style:?} {theme:?}: {start:?} -> {end:?}");
                    assert_ne!(start.0, start.1, "{style:?} {theme:?}");
                }
            }
        }
        set_now(None);
        tween::forget("osd");
        scoped(None);
    }

    /// The new profile's name shows on the fill, in every style and theme:
    /// at rest (light themes keep the background as ink on a fill drawn
    /// apart) and near the end of a view transition that moves the fill
    /// (the names are drawn over it, not under it).
    #[test]
    fn the_names_stay_over_the_fill_through_a_view_transition() {
        use crate::theme::{scoped, ColorStyle, Theme};
        use crate::ui::probe::Probe;
        use crate::ui::transition::{preview, Transition};
        for style in [ColorStyle::Aylur, ColorStyle::Midnight, ColorStyle::Pildora] {
            for theme in [Theme::Light, Theme::Dark] {
                scoped(Some((theme, style)));
                let view = |profile: u64| {
                    tween::forget("osd");
                    let mut st = state("profile", 45.0, 80.0);
                    st.topics.insert("rog", json!({"profile": profile}));
                    if style == ColorStyle::Pildora {
                        super::super::pildora::osd::volume(&st)
                    } else {
                        super::super::osd::volume(&st)
                    }
                };
                let (old, new) = (view(0), view(1));
                let mut probe = Probe::new();
                let pill = probe.rect_of(&new, 1600.0, 1000.0, "osd-profile-pill").expect("the fill");
                let perf = super::super::rog::short_profile(1);
                let name = probe.ink(&new, 1600.0, 1000.0).into_iter().find(|i| i.what == format!("text:{perf}")).expect("the name").rect;
                let t = Transition::fade();
                let moving = preview(Some(&old), &new, 1600, 1000, &t, true, &[(t.ms as f32 * 0.9) as u64]);
                let rest = preview(None, &new, 1600, 1000, &Transition::fade().ms(0), true, &[0]);
                for (when, f) in [("at rest", &rest[0]), ("moving", &moving[0])] {
                    let px = |x: usize, y: usize| {
                        let i = (y * 1600 + x) * 4;
                        [f.data()[i], f.data()[i + 1], f.data()[i + 2]]
                    };
                    let fill = px((pill.0 + pill.2 / 2.0) as usize, (pill.1 + 2.0) as usize);
                    let mut far = 0;
                    for y in name.1 as usize..(name.1 + name.3) as usize {
                        for x in name.0 as usize..(name.0 + name.2) as usize {
                            far = far.max(px(x, y).iter().zip(fill).map(|(a, b)| a.abs_diff(b)).max().unwrap());
                        }
                    }
                    assert!(far > 120, "{style:?} {theme:?} {when}: the name does not show on the fill {fill:?} (inkiest {far})");
                }
            }
        }
        tween::forget("osd");
        scoped(None);
    }
}
