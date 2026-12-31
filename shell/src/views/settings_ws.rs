//! Ajustes → Workspaces: each look of the workspaces and of the current one,
//! drawn in its card as the bar draws it.

use super::notch::bar_ws::{sample, Look, Mark};
use super::notch::kit as k;
use super::settings::{self, row_width, select};
use super::{Msg, State};
use crate::settings::{tr, Settings, Val};
use crate::ui::{self, Align, Edges, Element, Nav, Radius};

type Choices = [(&'static str, &'static str, &'static str)];

const STYLES: &Choices = &[
    ("circles", "Círculos", "Circles"),
    ("dots", "Puntos", "Dots"),
    ("numbers", "Números", "Numbers"),
    ("kanji", "Kanji", "Kanji"),
    ("glyphs", "Glifos", "Glyphs"),
    ("icons", "Íconos de apps", "App icons"),
];
const CURRENT: &Choices = &[("ghost", "Fantasma", "Ghost"), ("fill", "Resaltado", "Filled"), ("line", "Línea", "Line")];
const ICON_STYLES: &Choices = &[("color", "Color", "Color"), ("grey", "Gris", "Gray"), ("nerd", "Nerd Font", "Nerd Font")];

/// A line has as many cards as this fits, up to three.
const CARD: f32 = 144.0;
const LINE: usize = 3;

/// The bar has all of the looks; the older ones (Aylur, Píldora) only the
/// rings and the apps.
pub fn drawn(s: &Settings) -> bool {
    settings::made_of_pieces(s)
}

pub fn style(st: &State, s: &Settings) -> Element<Msg> {
    let now = s.s("workspaces.style");
    if drawn(s) {
        let mark = Mark::of(s);
        return cards("workspaces.style", STYLES, &now, row_width(st), |v| sample(st, Look::parse(v), mark));
    }
    let theirs: Vec<_> = STYLES.iter().copied().filter(|(v, ..)| matches!(*v, "circles" | "glyphs" | "icons")).collect();
    // The rest are rings there.
    let now = if s.ws_icons() { now.as_str() } else { "circles" };
    select("workspaces.style", now, &theirs)
}

pub fn current(st: &State, s: &Settings) -> Element<Msg> {
    let look = Look::of(s);
    cards("workspaces.current", CURRENT, &s.s("workspaces.current"), row_width(st), |v| sample(st, look, Mark::parse(v)))
}

pub fn icon_style(_: &State, s: &Settings) -> Element<Msg> {
    let now = s.ws_icon_style();
    if drawn(s) {
        // The glyphs are one of the looks there.
        return select("workspaces.icon_style", if now == "grey" { now } else { "color" }, &ICON_STYLES[..2]);
    }
    select("workspaces.icon_style", now, ICON_STYLES)
}

fn cards(key: &'static str, choices: &'static Choices, now: &str, room: f32, sample: impl Fn(&str) -> Element<Msg>) -> Element<Msg> {
    let columns = (((room + k::GAP) / (CARD + k::GAP)).floor() as usize).clamp(1, LINE);
    let width = ((room - (columns - 1) as f32 * k::GAP) / columns as f32).floor();
    let card = |&(value, es, en): &(&'static str, &'static str, &'static str)| {
        let on = value == now;
        let picture = sample(value).halign(Align::Center);
        let name = k::bold(tr(es, en)).halign(Align::Center);
        let e = ui::column(vec![picture, name]).spacing(8.0).with(|s| {
            s.width = Some(width);
            s.padding = Edges::trbl(12.0, 12.0, 10.0, 12.0);
            s.radius = Radius::all(12.0);
            s.fill(k::cell(on));
            s.color = Some(if on { k::on_row() } else { k::text() });
        });
        let e = e.key(format!("settings_seg_{key}_{value}")).nav(Nav::Picture);
        // The one in use too: chosen with the keyboard, it stays there.
        k::states(e, on).on_click(Msg::Setting(key, Val::Str(value.into())))
    };
    let lines = choices.chunks(columns).map(|line| ui::row(line.iter().map(card).collect()).spacing(k::GAP));
    ui::column(lines.collect()).spacing(k::GAP).nav(Nav::Grid(format!("settings_seg_{key}_{now}").into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{def, Kind};
    use crate::views::ShellApp;

    fn with(settings: &[(&str, &str)]) -> Settings {
        let mut s = Settings::builtin();
        for (key, value) in settings {
            s.set_cli(key, value).unwrap();
        }
        s
    }

    #[test]
    fn every_choice_there_is_can_be_picked() {
        for (key, cards) in [("workspaces.style", STYLES), ("workspaces.current", CURRENT), ("workspaces.icon_style", ICON_STYLES)] {
            let Kind::Choice(all) = def(key).unwrap().kind else { panic!("{key}") };
            assert_eq!(cards.iter().map(|(v, ..)| *v).collect::<Vec<_>>(), all, "{key}");
        }
        for (i, (value, ..)) in STYLES.iter().enumerate() {
            let same = STYLES[..i].iter().any(|(v, ..)| Look::parse(v) == Look::parse(value));
            assert!(!same, "{value} looks like another one");
        }
    }

    /// The cards fill the row in even lines, each with all of its picture.
    #[test]
    fn the_cards_fit_the_row() {
        let app = ShellApp::new();
        let mark = |v: &str| sample(&app.st, Look::Glyphs, Mark::parse(v));
        let look = |v: &str| sample(&app.st, Look::parse(v), Mark::Ghost);
        for (room, columns) in [(860.0, 3), (532.0, 3), (448.0, 3), (447.0, 2), (300.0, 2), (200.0, 1)] {
            for (key, choices, e) in [
                ("workspaces.style", STYLES, cards("workspaces.style", STYLES, "icons", room, look)),
                ("workspaces.current", CURRENT, cards("workspaces.current", CURRENT, "ghost", room, mark)),
            ] {
                let (w, h) = ui::size_of(&e, room, 4000.0);
                assert!(w <= room && w > room - 4.0, "{key} in {room}: {w}");
                let at: Vec<_> = choices.iter().map(|(v, ..)| ui::locate(&e, w, h, &format!("settings_seg_{key}_{v}")).unwrap()).collect();
                assert_eq!(at.iter().filter(|a| a.1 == at[0].1).count(), columns, "{key} in {room}");
                assert!(at.iter().all(|a| (a.2, a.3) == (at[0].2, at[0].3)), "{key} in {room}: {at:?}");
                assert!(at[0].2 >= CARD, "{key} in {room}: the picture is cut");
            }
        }
    }

    /// The older bars are asked only for what they draw, and the value of one
    /// they don't is a ring there.
    #[test]
    fn the_older_bars_have_the_rings_and_the_apps() {
        for (style, icons) in [("circles", false), ("dots", false), ("numbers", false), ("kanji", false), ("glyphs", true), ("icons", true)] {
            assert_eq!(with(&[("workspaces.style", style)]).ws_icons(), icons, "{style}");
        }
        assert_eq!(with(&[("workspaces.style", "glyphs"), ("workspaces.icon_style", "grey")]).ws_icon_style(), "nerd");
        let on = |more: &[(&str, &str)]| drawn(&with(&[&[("notch.enabled", "on")], more].concat()));
        assert!(on(&[("bar.position", "top")]) && on(&[("bar.position", "left")]));
        assert!(!on(&[("bar.position", "left"), ("bar.style", "aylur")]) && !drawn(&with(&[("notch.enabled", "off")])));
    }
}
