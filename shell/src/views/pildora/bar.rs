//! Pildora bar (12a): a 56 px capsule floating 12 px from its edge.
//! Vertical on the left or the right, horizontal at the top or the bottom;
//! the same pieces in both, laid out along the bar's main axis:
//! avatar (opens the panel), workspaces, tools, tray, mini cover (opens the
//! music), indicators and the stacked clock.

use serde_json::Value;

use super::super::bar::{hideable_workspaces, is_meridiem, json_bool, json_f64, json_list, json_str, Drop};
use super::super::notch::{self, side, Pop};
use super::super::{BarPos, Msg, State};
use super::tokens as t;
use super::widgets::{self as w, badge, capsule, flat_states, icon, label, open_mark, ringed_cover, round_image};
use crate::services::sys;
use crate::settings::Settings;
use crate::ui::{self, Align, Direction, Edges, Element, FontWeight, Radius, Screen, ScrollDir, Style};

fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| (*w).to_owned()).collect())
}

fn scroll_word(d: ScrollDir) -> String {
    match d {
        ScrollDir::Up => "up".into(),
        ScrollDir::Down => "down".into(),
    }
}

/// Which side of the capsule faces the screen (where popups open).
#[derive(Clone, Copy, PartialEq)]
enum Inner {
    Right,
    Left,
    Bottom,
    Top,
}

/// How tight the bar is laid out. Level 0 is the 12a; the next ones use
/// the 4/8 grid's smaller steps and then let go of what matters least
/// (`bar::DROPS`; the gear always stays), so the bar fits its edge
/// (`Bar::fitted`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    /// Workspace slot along the bar: the other styles' pitch (one line of
    /// their glyphs), the same at every level.
    ws: f32,
    /// Space between the bar's groups.
    gap: f32,
    /// Space between indicators.
    ind_gap: f32,
    /// Tool buttons along the bar.
    tool: f32,
    /// Space on each side of the clock (in the middle of the bar).
    clock_gap: f32,
    /// What is left out (`bar::DROPS`).
    drop: Drop,
}

/// The spacings, loosest first; everything shows.
const SPACINGS: [Fit; 5] = [
    Fit { ws: 22.0, gap: 16.0, ind_gap: 16.0, tool: 40.0, clock_gap: 20.0, drop: Drop { named: 0, ws: 0 } },
    Fit { ws: 22.0, gap: 12.0, ind_gap: 12.0, tool: 32.0, clock_gap: 16.0, drop: Drop { named: 0, ws: 0 } },
    Fit { ws: 22.0, gap: 8.0, ind_gap: 8.0, tool: 28.0, clock_gap: 12.0, drop: Drop { named: 0, ws: 0 } },
    Fit { ws: 22.0, gap: 8.0, ind_gap: 8.0, tool: 28.0, clock_gap: 8.0, drop: Drop { named: 0, ws: 0 } },
    Fit { ws: 22.0, gap: 8.0, ind_gap: 8.0, tool: 28.0, clock_gap: 8.0, drop: Drop { named: 0, ws: 0 } },
];
/// Tighter than the grid: the last resort, when everything that can go
/// is out.
const SQUEEZED: Fit = Fit { ws: 22.0, gap: 6.0, ind_gap: 6.0, tool: 28.0, clock_gap: 6.0, drop: Drop { named: 0, ws: 0 } };

/// Every level in the order `Bar::fitted` tries them: the spacings, then
/// at the tightest one each step of `bar::Drop` (with `ws` empty
/// workspaces that can go), then the squeezed spacing with all of it out.
fn levels(ws: usize) -> impl Iterator<Item = Fit> {
    let tight = SPACINGS[SPACINGS.len() - 1];
    let last = Drop::steps(ws).last().unwrap_or_default();
    SPACINGS
        .into_iter()
        .chain(Drop::steps(ws).skip(1).map(move |drop| Fit { drop, ..tight }))
        .chain([Fit { drop: last, ..SQUEEZED }])
}

struct Bar<'a> {
    st: &'a State,
    vertical: bool,
    inner: Inner,
    fit: Fit,
}

impl<'a> Bar<'a> {
    fn new(st: &'a State, vertical: bool) -> Self {
        let inner = match (st.pos, vertical) {
            (BarPos::Left, true) => Inner::Right,
            (BarPos::Right, true) => Inner::Left,
            (BarPos::Top, false) => Inner::Bottom,
            (BarPos::Bottom, false) => Inner::Top,
            // A tree built for the other orientation (anchoring, captures).
            (_, true) => Inner::Right,
            (_, false) => Inner::Bottom,
        };
        Self { st, vertical, inner, fit: SPACINGS[0] }
    }

    /// The loosest spacing that leaves the clock in the middle of the bar
    /// when its content is `room` logical px long; or else the first level
    /// where everything fits, the clock moved aside as far as needed (the
    /// last level when none does). None = unknown size: the 12a's.
    fn fitted(mut self, room: Option<f32>) -> Self {
        let Some(room) = room.filter(|r| *r > 0.0) else {
            return self;
        };
        for fit in SPACINGS {
            self.fit = fit;
            let (start, clock, end) = self.lengths();
            if 2.0 * start.max(end) + clock <= room {
                return self;
            }
        }
        for fit in levels(hideable_workspaces(self.st)) {
            self.fit = fit;
            let (start, clock, end) = self.lengths();
            if start + clock + end <= room {
                break;
            }
        }
        self
    }

    /// Lengths along the bar of the start group, the clock with its space
    /// around it (or the gap between the groups without one) and the end
    /// group, at this level.
    fn lengths(&self) -> (f32, f32, f32) {
        let (start, center, end) = self.groups();
        let middle = center.unwrap_or_else(|| self.before(ui::row(vec![]), self.fit.gap)).key("pl_bar_probe_mid");
        let probe = ui::row(vec![self
            .line(vec![self.line(start), middle, self.line(end)])
            .key("pl_bar_probe")
            .halign(Align::Start)
            .valign(Align::Start)]);
        let vertical = self.vertical;
        let along = |r: (f32, f32, f32, f32)| if vertical { (r.1, r.3) } else { (r.0, r.2) };
        let total = ui::locate(&probe, 20000.0, 20000.0, "pl_bar_probe").map_or(0.0, |r| along(r).1);
        let (at, mid) = ui::locate(&probe, 20000.0, 20000.0, "pl_bar_probe_mid").map_or((0.0, 0.0), along);
        (at, mid, (total - at - mid).max(0.0))
    }

    /// `what` (one of `bar::DROPS`) is left out at this level.
    fn drops(&self, what: &str) -> bool {
        self.fit.drop.has(what)
    }

    fn dir(&self) -> Direction {
        if self.vertical {
            Direction::Column
        } else {
            Direction::Row
        }
    }

    fn line(&self, children: Vec<Element<Msg>>) -> Element<Msg> {
        ui::flex(self.dir(), 0.0, false, children)
    }

    /// Space before an item on the main axis (added to its own margin: a
    /// pressable item reaches into the gaps with a negative one).
    fn before(&self, e: Element<Msg>, v: f32) -> Element<Msg> {
        let vertical = self.vertical;
        e.with(|s| {
            if vertical {
                s.margin.top += v;
            } else {
                s.margin.left += v;
            }
        })
    }

    /// An indicator or the clock as a button: a flat pill on hover and
    /// press, as wide as the bar's buttons and `reach` longer on each end
    /// than what it holds. Handlers, key and tooltip go on it.
    fn pill(&self, child: Element<Msg>, reach: f32) -> Element<Msg> {
        let vertical = self.vertical;
        flat_states(ui::row(vec![child.halign(Align::Center).valign(Align::Center).expand(true)]).with(|s| {
            if vertical {
                s.width = Some(t::BAR_BUTTON);
                s.padding = Edges::trbl(reach, 0.0, reach, 0.0);
            } else {
                s.height = Some(t::BAR_BUTTON);
                s.padding = Edges::trbl(0.0, reach, 0.0, reach);
            }
            s.radius = Radius::all(12.0);
        }))
    }

    /// `pill` in its slot (the "open" mark when `open`), reaching `reach`
    /// into the gaps around it with negative margins: the pill shows on
    /// hover without moving anything.
    fn held(&self, pill: Element<Msg>, reach: f32, open: bool, name: &'static str) -> Element<Msg> {
        let vertical = self.vertical;
        self.slot(pill, open)
            .with(|s| {
                if vertical {
                    s.margin.top = -reach;
                    s.margin.bottom = -reach;
                } else {
                    s.margin.left = -reach;
                    s.margin.right = -reach;
                }
            })
            .transition(name)
    }

    /// How far an indicator's pill reaches: half the space between two.
    fn ind_reach(&self) -> f32 {
        self.fit.ind_gap / 2.0
    }

    /// The panel is open: it sits by the avatar whatever opened it, so the
    /// mark goes there.
    fn panel_open(&self) -> bool {
        self.open("quicksettings")
    }

    /// Centered across the bar, with the "open" mark on the inner edge when
    /// its popup is open.
    fn slot(&self, button: Element<Msg>, open: bool) -> Element<Msg> {
        let mut layers = vec![button.halign(Align::Center).valign(Align::Center)];
        if open {
            let m = t::MARK_INSET;
            let mark = open_mark(self.vertical);
            layers.push(match self.inner {
                Inner::Right => mark.halign(Align::End).valign(Align::Center).with(|s| s.margin.right = m),
                Inner::Left => mark.halign(Align::Start).valign(Align::Center).with(|s| s.margin.left = m),
                Inner::Bottom => mark.halign(Align::Center).valign(Align::End).with(|s| s.margin.bottom = m),
                Inner::Top => mark.halign(Align::Center).valign(Align::Start).with(|s| s.margin.top = m),
            });
        }
        let vertical = self.vertical;
        ui::overlay(layers).with(|s| {
            if vertical {
                s.width = Some(t::BAR);
            } else {
                s.height = Some(t::BAR);
            }
        })
    }

    fn open(&self, window: &str) -> bool {
        side::shows(self.st, window)
    }

    // ------------------------------------------------------------ avatar

    fn avatar(&self) -> Element<Msg> {
        let path = super::super::bar::avatar_path();
        let face = if path.is_file() {
            round_image(path, t::BAR_IMAGE)
        } else {
            icon(w::USER, t::ICON)
        };
        let b = ui::row(vec![face.expand(true)])
            .with(|s| {
                s.width = Some(t::BAR_BUTTON);
                s.height = Some(t::BAR_BUTTON);
                s.radius = Radius::all(t::BAR_BUTTON / 2.0);
                s.background = Some(t::surface2());
            })
            .hover(Style { opacity: 0.85, ..Style::new() })
            .pressed(Style { opacity: 0.7, ..Style::new() })
            .on_click(Msg::Toggle("quicksettings"))
            .key(side::named("launcher", "pl_bar_avatar"))
            .tooltip(crate::settings::tr("Panel", "Panel"));
        self.slot(b, self.panel_open())
    }

    // ------------------------------------------------------------ workspaces

    /// The workspaces as in the other styles (`bar::workspace_buttons`):
    /// the ghost on the focused one, its app's glyph or icon on one with
    /// windows, the ring on an empty one; each `fit.ws` along the bar and
    /// as wide as its buttons across.
    fn workspaces(&self) -> Element<Msg> {
        let vertical = self.vertical;
        let buttons = super::super::bar::workspace_buttons(self.st, vertical, self.fit.ws, self.fit.drop.ws)
            .into_iter()
            .map(|b| {
                b.with(|s| {
                    if vertical {
                        s.width = Some(t::BAR_BUTTON);
                    } else {
                        s.height = Some(t::BAR_BUTTON);
                    }
                })
                .halign(Align::Center)
                .valign(Align::Center)
            })
            .collect();
        side::name(super::super::bar::ws_wheel(ui::flex(self.dir(), 0.0, false, buttons)), "workspaces")
    }

    /// i3 binding mode (hidden in "default") and the recording timer.
    fn extras(&self) -> Vec<Element<Msg>> {
        let mut out = Vec::new();
        let mode = json_str(self.st.topic("wm"), "mode");
        if !mode.is_empty() && mode != "default" {
            let text = if mode == "passthrough" { "VM" } else { mode };
            out.push(
                badge(text, t::TINY, 20.0, 7.0)
                    .with(|s| {
                        s.background = Some(t::accent());
                        s.color = Some(t::on_accent());
                    })
                    .halign(Align::Center)
                    .valign(Align::Center)
                    .on_click(run(&["i3", "mode", "default"]))
                    .transition("bar-mode"),
            );
        }
        if let Some(rec) = self.recording() {
            out.push(rec.halign(Align::Center).valign(Align::Center).transition("bar-rec"));
        }
        out
    }

    /// While a video records: a red pill with a dot and the time (minutes
    /// over seconds in the vertical bar, like the clock). A click stops it.
    fn recording(&self) -> Option<Element<Msg>> {
        use crate::services::screenshot::record;
        let rec = self.st.topic(record::TOPIC);
        if rec["active"].as_bool() != Some(true) {
            return None;
        }
        let time = record::clock(rec["elapsed"].as_u64().unwrap_or(0));
        let ink = ui::Color::hex(0x171717);
        let dot = ui::row(vec![]).with(|s| {
            s.width = Some(8.0);
            s.height = Some(8.0);
            s.radius = Radius::all(4.0);
            s.background = Some(ink);
        });
        let pill = if self.vertical {
            let mut parts = vec![dot.halign(Align::Center)];
            for (i, part) in time.split(':').enumerate() {
                parts.push(label(part, t::SMALL, FontWeight::Medium).with(|s| {
                    s.height = Some(t::SMALL);
                    s.margin.top = if i == 0 { 8.0 } else { 4.0 };
                }));
            }
            ui::column(parts).with(|s| {
                s.width = Some(t::BAR_BUTTON);
                s.padding = Edges::vh(12.0, 0.0);
                s.radius = Radius::all(t::BAR_BUTTON / 2.0);
            })
        } else {
            ui::row(vec![dot.valign(Align::Center), label(time, t::SMALL, FontWeight::Medium)])
                .spacing(8.0)
                .with(|s| {
                    s.height = Some(32.0);
                    s.padding = Edges::vh(0.0, 14.0);
                    s.radius = Radius::all(16.0);
                })
        };
        let red = crate::theme::red();
        Some(
            pill.with(|s| {
                s.background = Some(red);
                s.color = Some(ink);
            })
            .hover(Style { background: Some(red.mix(t::text(), 0.9)), ..Style::new() })
            .pressed(Style { background: Some(red.mix(t::text(), 0.8)), ..Style::new() })
            .on_click(run(&["screenshot", "record", "stop"]))
            .on_release()
            .key("rec_indicator")
            .tooltip(crate::settings::tr("Detener grabación", "Stop recording")),
        )
    }

    /// The tray: one round button with a caret toward where its popup
    /// opens, turned while it is open, like the bar's tools.
    fn tray(&self) -> Option<Element<Msg>> {
        use super::super::tray;
        if tray::items(self.st).is_empty() || !crate::settings::with(|s| s.module("tray")) || self.drops("bar-tray") {
            return None;
        }
        let open = self.open(tray::POPUP);
        let flip = open != matches!(self.inner, Inner::Left | Inner::Top);
        let glyph = match (self.vertical, flip) {
            (true, false) => super::kit::CARET_RIGHT,
            (true, true) => super::kit::CARET_LEFT,
            (false, false) => super::kit::CARET_DOWN,
            (false, true) => super::kit::CARET_UP,
        };
        let (vertical, size) = (self.vertical, self.fit.tool);
        let b = flat_states(
            ui::row(vec![icon(glyph, t::ICON).expand(true)])
                .with(|s| {
                    s.width = Some(if vertical { t::BAR_BUTTON } else { size });
                    s.height = Some(if vertical { size } else { t::BAR_BUTTON });
                    s.radius = Radius::all(size.min(t::BAR_BUTTON) / 2.0);
                    s.color = Some(if open { t::text() } else { t::text2() });
                }),
        )
        .hover(Style { background: Some(t::surface()), color: Some(t::text()), ..Style::new() })
        .on_click(Msg::Toggle(tray::POPUP))
        .key(side::named("tray", tray::CHEVRON_KEY))
        .tooltip(crate::settings::tr("Bandeja del sistema", "System tray"));
        Some(self.slot(b, open))
    }

    // ------------------------------------------------------------ tools

    fn tools(&self) -> Option<Element<Msg>> {
        if !crate::settings::with(|s| s.module("tools")) {
            return None;
        }
        let (vertical, size) = (self.vertical, self.fit.tool);
        let tr = crate::settings::tr;
        // The "open" mark beside the tools that open a popup.
        let tool = |glyph: &str, msg: Msg, tip: String, key: &'static str| {
            let open = match &msg {
                Msg::Toggle(window) => self.open(window),
                _ => false,
            };
            let b = flat_states(
                ui::row(vec![icon(glyph, t::ICON).expand(true)])
                    .with(|s| {
                        s.width = Some(if vertical { t::BAR_BUTTON } else { size });
                        s.height = Some(if vertical { size } else { t::BAR_BUTTON });
                        s.radius = Radius::all(size.min(t::BAR_BUTTON) / 2.0);
                        s.color = Some(t::text2());
                    })
                    .halign(Align::Center)
                    .valign(Align::Center),
            )
            .hover(Style { background: Some(t::surface()), color: Some(t::text()), ..Style::new() })
            .on_click(msg)
            .key(key)
            .tooltip(tip);
            self.slot(b, open).transition(key)
        };
        let display = json_str(self.st.topic("display"), "current");
        let tools: Vec<_> = [
            (crate::ui::icons::CLIPBOARD, Msg::Toggle("clipboard"), tr("Portapapeles", "Clipboard").into(), "bar-tool-clipboard"),
            (w::MONITOR, Msg::Toggle("display"), format!("{}: {display}", tr("Pantalla", "Display")), "bar-tool-display"),
            (crate::ui::icons::WALLPAPERS, Msg::Toggle("wallpapers"), tr("Fondos", "Wallpapers").into(), "bar-tool-wallpapers"),
            (crate::ui::icons::COLOR_PICKER, super::super::bar::pick_color(), tr("Selector de color", "Color picker").into(), "bar-tool-picker"),
            (crate::ui::icons::SETTINGS, Msg::Toggle(super::super::settings::WINDOW), tr("Ajustes", "Settings").into(), "bar-gear"),
        ]
        .into_iter()
        // The gear is not in DROPS: it stays.
        .filter(|(_, _, _, key)| !self.drops(key))
        .map(|(glyph, msg, tip, key)| {
            let tool = tool(glyph, msg, tip, key);
            // The picker takes the pointer.
            if key == "bar-tool-picker" { tool.on_release() } else { tool }
        })
        .collect();
        (!tools.is_empty()).then(|| self.line(tools))
    }

    /// With the notch this is the only bar, and the 12a's has no way out.
    fn power(&self) -> Option<Element<Msg>> {
        if !notch::on() || !crate::settings::with(|s| s.shows("power")) {
            return None;
        }
        let b = flat_states(ui::row(vec![icon(w::POWER, t::ICON).expand(true)]).with(|s| {
            s.width = Some(t::BAR_BUTTON);
            s.height = Some(t::BAR_BUTTON);
            s.radius = Radius::all(t::BAR_BUTTON / 2.0);
            s.color = Some(t::text2());
        }))
        .hover(Style { background: Some(t::surface()), color: Some(t::text()), ..Style::new() })
        .on_click(Msg::Toggle("powermenu"))
        .tooltip(crate::settings::tr("Energía", "Power"));
        Some(self.slot(side::name(b, "power"), self.open("powermenu")).transition("bar-power"))
    }

    // ------------------------------------------------------------ music

    fn music(&self) -> Option<Element<Msg>> {
        if self.drops("bar-media") || !crate::settings::with(|s| s.module("media")) {
            return None;
        }
        let media = self.st.topic("media");
        if json_list(media, "players").is_empty() {
            return None;
        }
        let p = media.get("preferred").unwrap_or(&Value::Null);
        let name = json_str(p, "name").to_owned();
        let pos = &self.st.topic("media_positions")[name.as_str()];
        let length = json_f64(pos, "length").max(json_f64(p, "length"));
        let progress = if length > 0.0 { (json_f64(pos, "position") / length) as f32 } else { 0.0 };
        let cover = Some(json_str(p, "cover")).filter(|c| !c.is_empty()).map(std::path::PathBuf::from);
        let b = ui::row(vec![ringed_cover(cover, progress, t::BAR_BUTTON, 2.5, 5.0).expand(true)])
            .with(|s| {
                s.width = Some(t::BAR_BUTTON);
                s.height = Some(t::BAR_BUTTON);
                s.radius = Radius::all(t::BAR_BUTTON / 2.0);
                s.background = Some(t::surface2());
            })
            .hover(Style { opacity: 0.85, ..Style::new() })
            .on_click(Msg::Toggle("media"))
            .on_scroll(move |d| Msg::Run(vec!["player".into(), name.clone(), scroll_word(d)]))
            .key(side::named("notch", "pl_bar_media"))
            .tooltip(format!("{} — {}", json_str(p, "artist"), json_str(p, "title")));
        Some(self.slot(b, self.open("media")).transition("bar-media"))
    }

    // ------------------------------------------------------------ indicators

    /// An indicator: `child` in a pill keyed `key` that sends `click`,
    /// `extra` adds the rest (scroll, right click); `open` puts the mark.
    fn indicator(
        &self,
        child: Element<Msg>,
        key: &'static str,
        tip: String,
        click: Msg,
        open: bool,
        extra: impl FnOnce(Element<Msg>) -> Element<Msg>,
    ) -> Element<Msg> {
        let reach = self.ind_reach();
        let name = match key {
            "ind-vol" => "controls",
            "ind-bat" => "battery",
            "bar-kb" => "keyboard",
            other => other,
        };
        let pill = extra(self.pill(child, reach).key(side::named(name, key)).tooltip(tip).on_click(click));
        self.held(pill, reach, open, key)
    }

    fn bell(&self) -> Element<Msg> {
        let notes = self.st.topic("notifications");
        let count = json_f64(notes, "count") as i64;
        // By hand or by itself (the schedule, a shared screen).
        let dnd = notes["dnd"]["active"] == true;
        let mut layers = vec![icon(if dnd { w::BELL_SLASH } else { w::BELL }, t::ICON)
            .with(|s| s.color = Some(t::text2()))
            .halign(Align::Start)
            .valign(Align::End)];
        if count > 0 {
            // 6 px accent dot with a 2 px ring of the bar's color.
            let dot = ui::row(vec![ui::row(vec![]).with(|s| {
                s.width = Some(6.0);
                s.height = Some(6.0);
                s.radius = Radius::all(3.0);
                s.background = Some(t::accent());
            })])
            .with(|s| {
                s.padding = Edges::all(2.0);
                s.radius = Radius::all(5.0);
                s.background = Some(t::bar());
            })
            .halign(Align::End)
            .valign(Align::Start);
            layers.push(dot);
        }
        let tip = super::super::notes_tip(count);
        self.indicator(
            ui::overlay(layers).with(|s| {
                s.width = Some(24.0);
                s.height = Some(22.0);
            }),
            "ind-notes",
            tip,
            Msg::Toggle("quicksettings"),
            false,
            |p| p,
        )
    }

    fn network(&self) -> Element<Msg> {
        let st = self.st;
        let net = st.topic("sys").get("network").unwrap_or(&Value::Null);
        let off = super::super::wifi_menu::radio_off(st);
        let (glyph, dim) = match (json_str(net, "type"), json_str(net, "style")) {
            _ if off => (w::WIFI_SLASH, true),
            ("wired", _) => (w::ETHERNET, false),
            ("wifi", "high") => (w::WIFI, false),
            ("wifi", "medium") => (w::WIFI_MEDIUM, false),
            ("wifi", _) => (w::WIFI_LOW, false),
            _ => (w::WIFI_X, true),
        };
        let tip = if off {
            crate::settings::tr("Wi-Fi apagado", "Wi-Fi off").to_string()
        } else {
            json_str(net, "label").to_owned()
        };
        let reach = self.ind_reach();
        let pill = self
            .pill(
                icon(glyph, t::ICON).with(|s| {
                    if dim {
                        s.color = Some(t::text2());
                    }
                }),
                reach,
            )
            .key(side::named("network", "bar_network"))
            .tooltip(tip)
            .on_click(side::opens(Pop::Wifi, Msg::WifiList))
            .on_right_click(run(&["wifi", "toggle"]));
        let pill = super::super::live_tip(pill, sys::NETWORK_TIP);
        self.held(pill, reach, side::shows_pop(st, Pop::Wifi), "ind-net")
    }

    fn volume(&self) -> Element<Msg> {
        let vol = self.st.topic("volume");
        let level = json_f64(vol, "level").clamp(0.0, 100.0);
        let glyph = if json_bool(vol, "muted") {
            w::SPEAKER_X
        } else if level <= 0.0 {
            w::SPEAKER_NONE
        } else if level < 50.0 {
            w::SPEAKER_LOW
        } else {
            w::SPEAKER
        };
        let tip = format!("{} {}", crate::settings::tr("Volumen", "Volume"), crate::i18n::percent(level));
        self.indicator(
            icon(glyph, t::ICON),
            "ind-vol",
            tip,
            side::opens(Pop::Controls, Msg::Toggle("quicksettings")),
            side::shows_pop(self.st, Pop::Controls),
            |p| p.on_scroll(|d| Msg::Run(vec!["volume".into(), scroll_word(d)])),
        )
    }

    fn keyboard(&self) -> Option<Element<Msg>> {
        let kb = self.st.topic("keyboard");
        let layout = json_str(kb, "layout");
        if layout.is_empty() || self.drops("bar-kb") {
            return None;
        }
        let caps = json_bool(kb, "caps");
        let short = json_str(kb, "short").to_uppercase();
        Some(self.indicator(
            badge(short, t::TINY, 20.0, 7.0).with(|s| {
                if caps {
                    s.background = Some(t::accent());
                    s.color = Some(t::on_accent());
                }
            }),
            "bar-kb",
            format!("{}: {layout}", crate::settings::tr("Distribución", "Layout")),
            Msg::Toggle("keyboard"),
            self.open("keyboard"),
            |p| p,
        ))
    }

    fn battery(&self) -> Option<Element<Msg>> {
        let sys = self.st.topic("sys");
        let b = super::super::battery::Battery::from_sys(sys)?;
        let plugged = b.charging() || sys["battery"]["on_ac"] == true;
        let mut glyph = vec![battery_glyph(b.percent as f32, true, b.low())];
        if plugged {
            glyph.push(icon(w::LIGHTNING, 12.0).with(|s| s.color = Some(t::accent())).valign(Align::Center));
        }
        let glyph = ui::row(glyph).spacing(2.0).halign(Align::Center);
        let mut parts = vec![glyph];
        if crate::settings::with(Settings::battery_percent) {
            // As wide as "100 %": the icons beside it stay put while it
            // charges.
            let room = super::super::steady::width("100 %", t::TINY, FontWeight::Medium, ui::Font::Sans);
            let vertical = self.vertical;
            let number = label(crate::i18n::percent(b.percent), t::TINY, FontWeight::Medium).with(|s| {
                s.height = Some(t::TINY);
                if b.low() {
                    s.color = Some(crate::theme::red());
                }
            });
            parts.push(if vertical {
                number.with(|s| s.min_width = Some(room))
            } else {
                ui::row(vec![number.halign(Align::Start)]).with(|s| s.min_width = Some(room))
            });
        }
        let e = if self.vertical {
            ui::column(parts).spacing(6.0)
        } else {
            ui::row(parts).spacing(6.0)
        };
        Some(self.indicator(
            e,
            "ind-bat",
            b.tooltip(),
            side::opens(Pop::Battery, Msg::Toggle("quicksettings")),
            side::shows_pop(self.st, Pop::Battery),
            |p| super::super::live_tip(p, sys::BATTERY_TIP),
        ))
    }

    /// Bell, network, volume and keyboard; the battery too when it comes
    /// right after them (`with_battery`, the default order).
    fn indicators(&self, with_battery: bool) -> Option<Element<Msg>> {
        if !crate::settings::with(|s| s.module("indicators")) {
            return self.keyboard().map(|k| self.line(vec![k]));
        }
        let mut items = vec![self.bell(), self.network(), self.volume()];
        items.extend(self.keyboard());
        if with_battery && crate::settings::with(|s| s.shows("battery")) {
            items.extend(self.battery());
        }
        // Across the whole bar: each indicator centers in the same width,
        // whatever the widest one is (the battery's percentage).
        let line = ui::flex(self.dir(), self.fit.ind_gap, false, items);
        Some(if self.vertical { line.halign(Align::Fill).valign(Align::Center) } else { line.halign(Align::Center).valign(Align::Fill) })
    }

    // ------------------------------------------------------------ clock

    /// Hour, minutes and a. m. / p. m. on their own lines (one line in the
    /// horizontal bar). A custom format from Ajustes is split by ':'.
    fn clock(&self) -> Option<Element<Msg>> {
        if !crate::settings::with(|s| s.module("clock")) {
            return None;
        }
        let clock = self.st.topic("sys").get("clock").unwrap_or(&Value::Null);
        let (custom, h12, seconds) = crate::settings::with(|s| {
            (s.clock_format() != crate::settings::DEFAULT_CLOCK, s.clock_12h(true), s.get("bar.clock_seconds") == crate::settings::Val::Bool(true))
        });
        // A custom format as written (the horizontal bar keeps its order
        // and separators).
        let written = custom
            .then(|| crate::settings::format_clock(&crate::settings::with(crate::settings::Settings::clock_format), &chrono::Local::now()))
            .flatten();
        let groups: Vec<Vec<String>> = if !custom {
            // The built-in clock (Ajustes → Barra → Horas, Segundos): the
            // 12a's stacked hours, minutes (seconds) and a. m. / p. m.
            // With seconds the time comes from now (the sys topic is every 2 s).
            let now = chrono::Local::now();
            let (h, minutes): (u32, String) = if seconds {
                (now.format("%H").to_string().parse().unwrap_or(0), now.format("%M").to_string())
            } else {
                (json_str(clock, "hour").parse().unwrap_or(0), json_str(clock, "minutes").to_owned())
            };
            let (hour, pm) = if h12 { (if h % 12 == 0 { 12 } else { h % 12 }, h >= 12) } else { (h, false) };
            let mut groups = vec![vec![format!("{hour:02}")], vec![minutes]];
            if seconds {
                groups.push(vec![now.format("%S").to_string()]);
            }
            if h12 {
                if let Some(g) = groups.last_mut() {
                    g.push(w::meridiem(pm).to_owned());
                }
            }
            groups
        } else {
            written.as_deref().map(crate::settings::clock_lines).unwrap_or_default()
        };
        let is_num = |w: &str| w.chars().all(|c| c.is_ascii_digit());
        // A custom format's AM/PM (chrono's %p) as the 12a writes it.
        let spanish = !crate::settings::with(Settings::english);
        let word = |w: String| match w.as_str() {
            "AM" | "am" if spanish => "a. m.".to_owned(),
            "PM" | "pm" if spanish => "p. m.".to_owned(),
            _ => w,
        };
        let meridiem = !self.drops("bar-meridiem");
        let words: Vec<String> = groups.into_iter().flatten().map(word).filter(|w| meridiem || !is_meridiem(w)).collect();
        let small = |w: &str| {
            let both = [w::meridiem(false), w::meridiem(true)];
            let forms: &[&str] = if both.contains(&w) { &both } else { &[w] };
            let room = super::super::steady::widest(forms, t::TINY, FontWeight::Normal, ui::Font::Sans);
            clock_word(w, false).with(|s| s.min_width = Some(room))
        };
        let e = if self.vertical {
            let mut lines = Vec::new();
            for (i, word) in words.iter().enumerate() {
                let num = is_num(word);
                let gap = if i == 0 { 0.0 } else if num { 4.0 } else { 8.0 };
                lines.push(clock_word(word, num).with(|s| s.margin.top = gap));
            }
            ui::column(lines)
        } else {
            let mut parts = Vec::new();
            // Ajustes → Barra → Fecha: off by default in the 12a.
            if crate::settings::with(|s| s.clock_date(false)) && !self.drops("bar-date") {
                parts.push(clock_word(&super::quicksettings::short_date(chrono::Local::now()), false));
            }
            // Tabular digits ("04:44" as wide as "11:11") and "a. m." as
            // wide as "p. m.": the minutes ticking never move the bar.
            let digits = |w: &str| super::super::steady::tabular(w, t::CLOCK, FontWeight::Medium, ui::Font::Sans).valign(Align::Center);
            if let Some(text) = &written {
                // Word by word as written ("jue 17 09:30"): the ones with
                // digits large, the others small.
                parts.extend(text.split_whitespace().map(|w| {
                    let w = word(w.to_owned());
                    if w.chars().any(|c| c.is_ascii_digit()) { digits(&w) } else { small(&w) }
                }));
            } else {
                let nums = words.iter().filter(|w| is_num(w)).map(String::as_str).collect::<Vec<_>>().join(":");
                parts.push(digits(&nums));
                parts.extend(words.iter().filter(|w| !is_num(w)).map(|w| small(w)));
            }
            ui::row(parts).spacing(6.0)
        };
        // Into the space around it as far as an indicator beside it would
        // leave free.
        let reach = (self.fit.clock_gap - self.ind_reach()).clamp(0.0, 8.0);
        let pill = self.pill(e, reach).on_click(Msg::Toggle("calendar")).key(side::named("clock", "pl_bar_clock"));
        Some(self.held(pill, reach, self.open("calendar"), "bar-clock"))
    }

    // ------------------------------------------------------------ whole bar

    /// The bar's content: the start group, the clock and the end group.
    /// The modules go in Ajustes' order (`bar.order`): up to the
    /// workspaces at the start, the rest at the end; the clock in the
    /// middle of the bar, like the other styles' (`center`).
    fn groups(&self) -> (Vec<Element<Msg>>, Option<Element<Msg>>, Vec<Element<Msg>>) {
        let g = self.fit.gap;
        let order = crate::settings::with(Settings::order);
        let split = order.iter().position(|m| *m == "workspaces").map_or(2, |i| i + 1).min(order.len());
        let (mut start, mut end) = (Vec::new(), Vec::new());
        // Something already in the group: the next one gets a gap.
        let add = |items: &mut Vec<Element<Msg>>, e: Element<Msg>, gap: f32| {
            let busy = !items.is_empty();
            items.push(if busy { self.before(e, gap) } else { e });
        };
        let mut merged = false;
        for (i, name) in order.iter().enumerate() {
            let items = if i < split { &mut start } else { &mut end };
            let shows = |m: &str| crate::settings::with(|s| s.shows(m));
            let e = match *name {
                "avatar" if shows("avatar") => Some(self.avatar()),
                "workspaces" if shows("workspaces") => Some(self.workspaces()),
                "tools" => self.tools(),
                // The 12a's round caret (`tray`), not the other styles' chevron.
                "tray" => self.tray().filter(|_| shows("tray")).map(|tray| tray.transition("bar-tray")),
                "media" => self.music(),
                "indicators" => {
                    merged = order.get(i + 1) == Some(&"battery");
                    self.indicators(merged)
                }
                "battery" if !merged && shows("indicators") && shows("battery") => self.battery(),
                _ => None,
            };
            if let Some(e) = e {
                add(items, e, g);
            }
        }
        for e in self.extras() {
            add(&mut start, e, g.min(12.0));
        }
        if let Some(e) = self.power() {
            add(&mut end, e, g);
        }
        (start, self.centered_clock(), end)
    }

    /// The clock with its space on each side, the start side longer by
    /// what the capsule's end padding is longer than its start padding:
    /// centered in the content, it sits in the middle of the bar.
    fn centered_clock(&self) -> Option<Element<Msg>> {
        let (gap, skew) = (self.fit.clock_gap, t::BAR_PAD_END - t::BAR_PAD_START);
        let vertical = self.vertical;
        self.clock().map(|c| {
            self.line(vec![c]).with(|s| {
                if vertical {
                    (s.margin.top, s.margin.bottom) = (gap + skew, gap);
                } else {
                    (s.margin.left, s.margin.right) = (gap + skew, gap);
                }
            })
        })
    }

    /// The groups laid out: start and end at the ends of the bar, the
    /// clock centered (pushed aside only as far as they reach into it).
    fn content(&self) -> Element<Msg> {
        let (start, center, end) = self.groups();
        ui::center_box(self.dir(), Some(self.line(start)), center, Some(self.line(end)))
    }
}

/// Line height 1, like the 12a's stacked clock; tabular digits.
fn clock_word(word: &str, num: bool) -> Element<Msg> {
    if num {
        super::super::steady::tabular(word, t::CLOCK, FontWeight::Medium, ui::Font::Sans)
            .halign(Align::Center)
            .with(|s| s.height = Some(t::CLOCK))
    } else {
        label(word, t::TINY, FontWeight::Normal).with(|s| {
            s.height = Some(t::TINY);
            s.color = Some(t::text2());
        })
    }
}

/// The drawn battery: 12x20 standing (cap on top) or 22x12 lying (cap on
/// the right), 1.5 px outline and the charge inside.
pub fn battery_glyph(percent: f32, standing: bool, low: bool) -> Element<Msg> {
    let ink = t::text();
    let level = (percent / 100.0).clamp(0.0, 1.0);
    let charge_color = if low { crate::theme::red() } else { ink };
    let (bw, bh) = if standing { (12.0, 20.0) } else { (22.0, 12.0) };
    let inner = if standing { bh - 5.0 } else { bw - 5.0 };
    let charge = ui::row(vec![]).with(|s| {
        s.radius = Radius::all(2.0);
        s.background = Some(charge_color);
        if standing {
            s.height = Some((inner * level).round().max(1.0));
        } else {
            s.width = Some((inner * level).round().max(1.0));
        }
    });
    let body = ui::row(vec![if standing {
        charge.valign(Align::End).expand(true)
    } else {
        charge.halign(Align::Start)
    }])
    .with(|s| {
        s.width = Some(bw);
        s.height = Some(bh);
        s.radius = Radius::all(4.0);
        s.border_width = 1.5;
        s.border_color = Some(ink);
        s.padding = Edges::all(1.0);
    });
    let cap = ui::row(vec![]).with(|s| {
        s.background = Some(ink);
        if standing {
            s.width = Some(5.0);
            s.height = Some(2.0);
            s.radius = Radius { tl: 1.0, tr: 1.0, br: 0.0, bl: 0.0 };
        } else {
            s.width = Some(2.0);
            s.height = Some(5.0);
            s.radius = Radius { tl: 0.0, tr: 1.0, br: 1.0, bl: 0.0 };
        }
    });
    if standing {
        ui::column(vec![cap.halign(Align::Center), body]).spacing(1.0).halign(Align::Center)
    } else {
        ui::row(vec![body, cap.valign(Align::Center)]).spacing(1.0).valign(Align::Center)
    }
}

/// Window content: the capsule with its 12 px gap (the side on the screen
/// edge takes Ajustes → Barra → Separación, `t::edge_gap`).
fn frame(b: &Bar, content: Element<Msg>) -> Element<Msg> {
    let edge = t::edge_gap();
    let (end, inner) = t::ends();
    let mut size = if b.vertical { Edges::vh(end, inner) } else { Edges::vh(inner, end) };
    match b.st.pos {
        BarPos::Left => size.left = edge,
        BarPos::Right => size.right = edge,
        BarPos::Top => size.top = edge,
        BarPos::Bottom => size.bottom = edge,
    }
    let pad = if b.vertical {
        Edges::trbl(t::BAR_PAD_START, 0.0, t::BAR_PAD_END, 0.0)
    } else {
        Edges::trbl(0.0, t::BAR_PAD_END, 0.0, t::BAR_PAD_START)
    };
    let vertical = b.vertical;
    let opacity = crate::views::bar_opacity();
    let cap = capsule(content)
        .with(|s| {
            if opacity < 1.0 {
                s.background = Some(t::bar().alpha(opacity));
            }
            s.padding = pad;
            if vertical {
                s.width = Some(t::BAR);
            } else {
                s.height = Some(t::BAR);
            }
            s.font_size = Some(t::BODY);
            s.font_weight = Some(FontWeight::Normal);
        })
        .expand(true);
    let cap = if vertical { cap.halign(Align::Center) } else { cap.valign(Align::Center) };
    let wrap = if vertical { ui::row(vec![cap]) } else { ui::column(vec![cap]) };
    wrap.with(|s| s.padding = size)
}

/// Room for the bar's content along an edge `length` logical px long
/// (the screen's, before the bar size factor).
fn room(length: u32) -> Option<f32> {
    (length > 0).then(|| {
        length as f32 / super::super::bar_factor() - 2.0 * t::ends().0 - t::BAR_PAD_START - t::BAR_PAD_END
    })
}

/// Window `bar_left` (and `bar_right`) on a screen of `screen` size.
pub fn vertical(st: &State, screen: Screen) -> Element<Msg> {
    let b = Bar::new(st, true).fitted(room(screen.height));
    frame(&b, b.content())
}

/// Window `bar_top` (and `bar_bottom`).
pub fn horizontal(st: &State, screen: Screen) -> Element<Msg> {
    let b = Bar::new(st, false).fitted(room(screen.width));
    frame(&b, b.content())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Val;
    use crate::theme::{self, ColorStyle, Theme};

    fn texts(el: &Element<Msg>, out: &mut Vec<String>) {
        use crate::ui::Kind;
        match &el.kind {
            Kind::Text { text, .. } => out.push(text.clone()),
            Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| texts(c, out)),
            _ => {}
        }
    }

    /// The default clock and a custom 12-hour one both say "p. m.".
    #[test]
    fn the_clock_says_p_m_like_the_12a() {
        theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
        let mut st = super::super::popup_shots::sample(BarPos::Left, 1600, 1000);
        st.topics.get_mut("sys").unwrap()["clock"] = serde_json::json!({"hour": "20", "minutes": "49"});
        for (fmt, vertical) in [(None, true), (None, false), (Some("%I:%M %p"), true), (Some("%I:%M %p"), false)] {
            let mut s = Settings::builtin();
            s.set("general.language", Val::Str("es".into())).unwrap();
            s.set("bar.style", Val::Str("pildora".into())).unwrap();
            if let Some(f) = fmt {
                s.set("bar.clock_format", Val::Str(f.into())).unwrap();
            }
            crate::settings::install(s);
            let clock = Bar::new(&st, vertical).clock().unwrap();
            let mut out = Vec::new();
            texts(&clock, &mut out);
            let pm = out.iter().filter(|t| *t == "p. m." || *t == "a. m.").count();
            assert_eq!(pm, 1, "{fmt:?} {out:?}");
            assert!(!out.iter().any(|t| t == "PM" || t == "AM"), "{out:?}");
        }
        crate::settings::install(Settings::builtin());
        theme::scoped(None);
    }

    /// It ends the recording for good: it can be let go of outside.
    #[test]
    fn the_recording_is_stopped_when_let_go() {
        let mut st = super::super::popup_shots::sample(BarPos::Left, 1600, 1000);
        st.topics.insert("recording", serde_json::json!({"active": true, "elapsed": 75}));
        for vertical in [true, false] {
            let pill = Bar::new(&st, vertical).recording().unwrap();
            assert_eq!(ui::acts_on(&pill, "rec_indicator", 1), ui::Acts::Release);
        }
    }

    /// A custom format keeps its order and separators in the horizontal
    /// bar ("Thu 17 09:30", not "17:09:30 Thu").
    #[test]
    fn a_custom_clock_reads_as_written() {
        theme::scoped(Some((Theme::Dark, ColorStyle::Pildora)));
        let st = super::super::popup_shots::sample(BarPos::Top, 1600, 1000);
        let mut s = Settings::builtin();
        s.set("general.language", Val::Str("es".into())).unwrap();
        s.set("bar.style", Val::Str("pildora".into())).unwrap();
        s.set("bar.clock_format", Val::Str("%a %d %H:%M".into())).unwrap();
        crate::settings::install(s);
        let clock = Bar::new(&st, false).clock().unwrap();
        let mut out = Vec::new();
        texts(&clock, &mut out);
        crate::settings::install(Settings::builtin());
        theme::scoped(None);
        let want = crate::settings::format_clock_in("%a %d %H:%M", &chrono::Local::now(), false).unwrap().replace(' ', "");
        assert_eq!(out.concat(), want, "{out:?}");
    }

    /// Super+A, the avatar and the indicators at the other end of the bar
    /// open quick settings in one place, by the avatar (it used to open
    /// beside whatever was clicked).
    #[test]
    fn quick_settings_opens_by_the_avatar_from_any_button() {
        use crate::ui::probe::Probe;
        fn click_of<'a>(el: &'a Element<Msg>, key: &str) -> Option<&'a Option<Msg>> {
            use crate::ui::Kind;
            if el.key.as_deref() == Some(key) {
                return Some(&el.on_click);
            }
            match &el.kind {
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().find_map(|c| click_of(c, key)),
                Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().flatten().find_map(|c| click_of(c, key)),
                _ => None,
            }
        }
        theme::scoped(Some((Theme::Light, ColorStyle::Pildora)));
        let mut s = Settings::builtin();
        s.set("bar.style", Val::Str("pildora".into())).unwrap();
        crate::settings::install(s);
        for pos in [BarPos::Left, BarPos::Top] {
            let (w, h) = (1600, 1000);
            let mut st = super::super::popup_shots::sample(pos, w, h);
            let screen = Screen { width: w, height: h };
            let bar = if pos.horizontal() { horizontal(&st, screen) } else { vertical(&st, screen) };
            for key in ["pl_bar_avatar", "ind-notes", "ind-vol", "ind-bat"] {
                let click = click_of(&bar, key).unwrap_or_else(|| panic!("{pos:?}: no {key}"));
                assert!(matches!(click, Some(Msg::Toggle("quicksettings"))), "{pos:?} {key}: {click:?}");
            }
            assert!(matches!(click_of(&bar, "bar_network"), Some(Some(Msg::WifiList))));
            st.open.insert("quicksettings");
            let el = super::super::quicksettings::view(&st, screen);
            let first = Probe::new()
                .ink(&el, w as f32, h as f32)
                .iter()
                .map(|i| if pos.horizontal() { i.rect.0 } else { i.rect.1 })
                .fold(f32::MAX, f32::min);
            assert!(first < w::popup_gap() + t::PANEL_PAD + 24.0, "{pos:?}: {first}");
        }
        theme::scoped(None);
        crate::settings::install(Settings::builtin());
    }

    /// The workspaces look like the other styles': the ghost on the
    /// focused one, the app's Nerd Font glyph (or the ring without one) on
    /// the others with windows, the empty ring on empty ones; no number.
    /// No slot moves or changes size when the focus does.
    #[test]
    fn workspaces_are_the_other_styles_glyphs() {
        use crate::ui::Kind;
        fn glyphs(el: &Element<Msg>, out: &mut Vec<(String, Option<ui::Font>)>) {
            match &el.kind {
                Kind::Text { text, .. } => out.push((text.clone(), el.style.font)),
                Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| glyphs(c, out)),
                _ => {}
            }
        }
        let (ghost, ring, empty, term, fox) = ("\u{f02a0}", "\u{f192}", "\u{f10c}", "\u{f018d}", "\u{f0239}");
        let mut st = super::super::popup_shots::sample(BarPos::Left, 1600, 1000);
        let app = |class: &str| serde_json::json!({"class": class, "instance": class, "title": class, "window": 1});
        let wm = |active: i64| {
            serde_json::json!({"active": active, "mode": "default", "workspaces": [
                {"id": 1, "windows": 1, "top": 0, "apps": [app("kitty")]},
                {"id": 2, "windows": 1, "top": 0, "apps": [app("firefox")]},
                {"id": 3, "windows": 0, "apps": []},
                {"id": 4, "windows": 1, "top": 0, "apps": [app("unknown-app")]},
            ]})
        };
        for th in [Theme::Dark, Theme::Light] {
            theme::scoped(Some((th, ColorStyle::Pildora)));
            let mut s = Settings::builtin();
            s.set("bar.style", Val::Str("pildora".into())).unwrap();
            s.set("workspaces.style", Val::Str("icons".into())).unwrap();
            s.set("workspaces.icon_style", Val::Str("nerd".into())).unwrap();
            crate::settings::install(s);
            for vertical in [true, false] {
                let mut slots = None;
                for active in [1, 2, 3] {
                    st.topics.insert("wm", wm(active));
                    let el = Bar::new(&st, vertical).workspaces();
                    let rects: Vec<_> = (1..=4).map(|i| ui::locate(&el, 1000.0, 1000.0, &format!("bar_ws_{i}")).unwrap()).collect();
                    assert_eq!(*slots.get_or_insert(rects.clone()), rects, "{th:?} vertical {vertical}, active {active}: moved");
                    let mut out = Vec::new();
                    glyphs(&el, &mut out);
                    let mut want = vec![term, fox, empty, ring];
                    want[active as usize - 1] = ghost;
                    assert_eq!(out.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), want, "{th:?} vertical {vertical}, active {active}");
                    assert!(out.iter().all(|(_, f)| *f == Some(ui::Font::Nerd)), "{out:?}");
                }
            }
        }
        crate::settings::install(Settings::builtin());
        theme::scoped(None);
    }

    /// The clock sits in the middle of the bar, and the calendar opens
    /// beside it.
    #[test]
    fn the_clock_is_in_the_middle_and_the_calendar_beside_it() {
        use crate::ui::probe::Probe;
        theme::scoped(Some((Theme::Light, ColorStyle::Pildora)));
        let mut s = Settings::builtin();
        s.set("bar.style", Val::Str("pildora".into())).unwrap();
        crate::settings::install(s);
        for pos in [BarPos::Left, BarPos::Top] {
            let (w, h) = (1600u32, 1000u32);
            let mut st = super::super::popup_shots::sample(pos, w, h);
            let screen = Screen { width: w, height: h };
            let bar = if pos.horizontal() { horizontal(&st, screen) } else { vertical(&st, screen) };
            let (bw, bh) = if pos.horizontal() { (w as f32, t::dock()) } else { (t::dock(), h as f32) };
            let c = ui::locate(&bar, bw, bh, "pl_bar_clock").expect("the clock");
            let (mid, half) = if pos.horizontal() { (c.0 + c.2 / 2.0, w as f32 / 2.0) } else { (c.1 + c.3 / 2.0, h as f32 / 2.0) };
            assert!((mid - half).abs() <= 1.0, "{pos:?}: clock at {mid}, middle {half}");
            st.open.insert("calendar");
            let cal = super::super::calendar::view(&st, screen);
            let inks = Probe::new().ink(&cal, w as f32, h as f32);
            let along = |r: (f32, f32, f32, f32)| if pos.horizontal() { (r.0, r.0 + r.2) } else { (r.1, r.1 + r.3) };
            let (lo, hi) = inks.iter().map(|i| along(i.rect)).fold((f32::MAX, f32::MIN), |a, b| (a.0.min(b.0), a.1.max(b.1)));
            assert!(lo < mid && mid < hi, "{pos:?}: calendar {lo}..{hi}, clock at {mid}");
        }
        theme::scoped(None);
        crate::settings::install(Settings::builtin());
    }
}
