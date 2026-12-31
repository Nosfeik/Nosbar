//! Calendar, media, quicksettings (notification center) and power menu:
//! eww/yuck/windows/{datemenu,media,noti_center,powermenu}.yuck.
//!
//! Sizes, colors and radii come from Aylur's SCSS (eww/scss/windows/*.scss
//! and widgets/*.scss); `em` values are relative to the 14 px base font.

use chrono::{Datelike, Duration, Local, NaiveDate};
use serde_json::Value;

use super::{BarPos, Msg, State};
use crate::theme::{self, *};
use crate::ui::{self, Align, Color, Direction, Edges, Element, Radius, ScrollDir, Shadow, Style};

const EM: f32 = FONT_SIZE;

// Nerd Font glyphs, copied from the yuck sources (escaped so they survive editing).
const ICON_SHUFFLE: &str = "\u{F049F}";
const ICON_PREV: &str = "\u{F04AE}";
const ICON_PAUSE: &str = "\u{F03E6}";
const ICON_PLAY: &str = "\u{F040D}";
const ICON_NEXT: &str = "\u{F04AD}";
const ICON_LOOP: &str = "\u{F0453}";
// GTK calendar arrows (pan-start/pan-end-symbolic): fa-angle-left/right.
const ICON_ARROW_LEFT: &str = "\u{F104}";
const ICON_ARROW_RIGHT: &str = "\u{F105}";
// Phosphor speaker and speaker-x, as in the quick settings volume row.
const SPEAKER: &str = "\u{e44a}";
const SPEAKER_X: &str = "\u{e45c}";

// ---------------------------------------------------------------- helpers

fn vstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn vnum(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.0)
}

fn run(args: &[&str]) -> Msg {
    Msg::Run(args.iter().map(|s| (*s).to_owned()).collect())
}

fn label(t: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text(t).with(|s| s.font_size = Some(size))
}

fn inset(color: Color, spread: f32) -> Shadow {
    Shadow {
        x: 0.0,
        y: 0.0,
        blur: 0.0,
        spread,
        color,
        inset: true,
    }
}

/// `text-shadow: none` under an ancestor that sets one.
fn no_text_shadow() -> Shadow {
    Shadow {
        x: 0.0,
        y: 0.0,
        blur: 0.0,
        spread: 0.0,
        color: Color::TRANSPARENT,
        inset: false,
    }
}

/// A GTK button: a bin whose child takes the whole allocation.
fn gtk_button(
    child: Element<Msg>,
    msg: Option<Msg>,
    (normal, hover, active): (Style, Style, Style),
) -> Element<Msg> {
    let b = ui::row(vec![child.expand(true)])
        .style(normal)
        .hover(hover)
        .pressed(active);
    match msg {
        Some(m) => b.on_click(m),
        None => b,
    }
}

/// eww/yuck/widgets/popup.yuck: a spacer the size of the bar, then the
/// panel at the start or the end of the remaining space. Only the panel is
/// content; a click anywhere else closes the window (engine).
fn popup_layout(st: &State, end: bool, valign: Align, panel: Element<Msg>) -> Element<Msg> {
    let (pad, halign, valign) = match st.pos {
        BarPos::Left => (Edges::trbl(0.0, 0.0, 0.0, super::popup_spacer_left()), if end { Align::End } else { Align::Start }, valign),
        BarPos::Top => (Edges::trbl(super::popup_spacer_top(), 0.0, 0.0, 0.0), if end { Align::End } else { Align::Start }, valign),
        // Mirrored.
        BarPos::Right => (Edges::trbl(0.0, super::popup_spacer_left(), 0.0, 0.0), Align::End, valign),
        BarPos::Bottom => (
            Edges::trbl(0.0, 0.0, super::popup_spacer_top(), 0.0),
            if end { Align::End } else { Align::Start },
            if valign == Align::Start { Align::End } else { valign },
        ),
    };
    ui::row(vec![panel.expand(true).halign(halign).valign(valign)]).with(|s| s.padding = pad)
}

// ---------------------------------------------------------------- calendar

/// datemenu.yuck: clock, uptime, month grid and the system pills.
pub fn calendar(st: &State) -> Element<Msg> {
    let sys = st.topic("sys");
    let clock = &sys["clock"];
    let shadow = Some(theme::text_shadow());

    // `.clock *`: every label gets the margin and the 7em size.
    // GTK uses the font's line height (~1.17 for Ubuntu), not 1.2.
    let big = |t: &str| {
        label(t, 7.0 * EM).with(|s| {
            s.margin.top = SPACING;
            s.height = Some(114.0);
        })
    };
    // Like the bar's, that has the AM or PM.
    let hour = vstr(clock, "hour");
    let hour = match hour.parse() {
        Ok(h) if crate::settings::with(|s| s.clock_shows_12h(false)) => format!("{:02}", crate::settings::hour12(h)),
        _ => hour.to_owned(),
    };
    let clock_row = ui::row(vec![
        big(&hour),
        big(":"),
        big(vstr(clock, "minutes")),
    ])
    .halign(Align::Center)
    .with(|s| s.text_shadow = shadow);

    let since = crate::settings::tr("encendido:", "uptime:");
    let uptime = label(format!("{since} {}", vstr(sys, "uptime")), 1.1 * EM).with(|s| {
        s.margin.bottom = SPACING * 2.0;
        s.color = Some(fg().transparentize(0.3));
        s.text_shadow = shadow;
    });

    let bin = ui::column(vec![month_grid(st)])
        .style(widget(WIDGET_RADIUS))
        .with(|s| {
            s.margin = Edges::all(SPACING);
            s.padding = Edges::trbl(EM, 2.0 * EM, 0.4 * EM, 2.0 * EM);
        });

    let system = super::sys_pills::row(sys);

    let panel = ui::column(vec![clock_row, uptime, bin, system, super::weather::card(st)])
        .style(floating_widget(true, POPOVER_PADDING));
    let valign = if st.pos.horizontal() {
        Align::Start
    } else {
        Align::Center
    };
    popup_layout(st, false, valign, panel)
}

const CELL_W: f32 = 43.0;
const CELL_H: f32 = 28.0;

/// GTK's calendar widget styled by widgets/calendar.scss: header with
/// month/year arrows, day names, six weeks, the selected
/// day (today, or the same day number in another month) boxed.
fn month_grid(st: &State) -> Element<Msg> {
    let today = Local::now().date_naive();
    let off = st.ui("calendar_month");
    let total = today.year() as i64 * 12 + today.month0() as i64 + off;
    let (year, month0) = (total.div_euclid(12) as i32, total.rem_euclid(12) as u32);
    let first = NaiveDate::from_ymd_opt(year, month0 + 1, 1).unwrap_or(today);
    let next = if month0 == 11 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month0 + 2, 1)
    };
    let days_in_month = next.map_or(31, |n| (n - first).num_days() as u32);
    let selected = today.day().min(days_in_month);
    let font = 1.2 * EM;
    let dim = fg().transparentize(0.5);

    let arrow = |glyph: &str, delta: i64, key: &str| {
        let (n, h, a) = theme::button(true, BUTTON_RADIUS);
        gtk_button(
            label(glyph, EM),
            Some(Msg::SetUi("calendar_month", off + delta)),
            (n, h, a),
        )
        .valign(Align::Center)
        .with(|s| s.padding = Edges::vh(2.0, 5.0))
        .key(key.to_owned())
    };
    let month_name = crate::i18n::capital(crate::i18n::month(month0));
    // The arrow after the month's name moves to its new place while the
    // days slide (`popup_motion`); the names, named by what they say, never
    // show one over the other.
    let header = ui::row(vec![
        arrow(ICON_ARROW_LEFT, -1, "calendar_prev_month"),
        label(month_name, font).with(|s| s.color = Some(dim)).transition(format!("cal-month-{month0}")),
        arrow(ICON_ARROW_RIGHT, 1, "calendar_next_month").transition("cal-month-next"),
        ui::spacer(),
        arrow(ICON_ARROW_LEFT, -12, "calendar_prev_year"),
        label(year.to_string(), font).with(|s| s.color = Some(dim)).transition(format!("cal-year-{year}")),
        arrow(ICON_ARROW_RIGHT, 12, "calendar_next_year"),
    ])
    .with(|s| {
        s.height = Some(26.0);
        s.padding = Edges::vh(0.0, 3.0);
    });

    let cell = |t: String, color: Color| {
        label(t, font).with(|s| {
            s.color = Some(color);
            s.width = Some(CELL_W);
            s.height = Some(CELL_H);
        })
    };

    let mut rows = Vec::with_capacity(8);
    rows.push(header);
    let start = crate::services::agenda::week_of(first);
    let day_names = start
        .iter_days()
        .take(7)
        .map(|d| {
            let name = crate::i18n::capital(crate::i18n::day(d.weekday()));
            cell(crate::i18n::start(&name, 3).to_owned(), fg().transparentize(0.5)).with(|s| s.height = Some(20.0))
        })
        .collect();
    rows.push(
        ui::row(day_names)
            .halign(Align::Center)
            .with(|s| s.margin.top = 10.0),
    );

    let mut weeks = Vec::with_capacity(6);
    for week in 0..6 {
        let mut cells = Vec::with_capacity(7);
        for d in 0..7 {
            let date = start + Duration::days(week * 7 + d);
            let in_month = date.month0() == month0;
            let mut c = cell(date.day().to_string(), fg());
            if !in_month {
                // Opacity: the light theme darkens a pale color back.
                c = c.with(|s| s.opacity = if theme::is_light() { 0.35 } else { 0.1 });
            }
            if in_month && date.day() == selected {
                // Today: filled grey pill, like an "on" tile in quick settings.
                c = c.with(|s| {
                    s.width = Some(CELL_W - 1.0);
                    s.margin = Edges::vh(0.0, 0.5);
                    s.radius = Radius::all(BUTTON_RADIUS);
                    s.background = Some(fg());
                    s.color = Some(bg());
                    s.font_weight = Some(ui::FontWeight::Bold);
                });
            }
            cells.push(c);
        }
        weeks.push(ui::row(cells).halign(Align::Center));
    }
    // The page that slides when the month or the year changes.
    rows.push(ui::column(weeks).transition(super::popup_motion::CAL_DAYS));

    // `calendar { padding: .2em }`; GTK leaves some extra room below the grid.
    ui::column(rows).with(|s| {
        s.padding = Edges::trbl(0.2 * font, 0.2 * font, 0.2 * font + 12.0, 0.2 * font);
        s.min_width = Some(7.0 * CELL_W + 6.0);
    })
}

// ---------------------------------------------------------------- media

/// media.yuck: one popover per player.
pub fn media(st: &State) -> Element<Msg> {
    let media = st.topic("media");
    let positions = st.topic("media_positions");
    let players = match media["players"].as_array() {
        Some(list) => list
            .iter()
            .map(|p| player(p, &positions[vstr(p, "name")]).halign(Align::Start))
            .collect(),
        None => Vec::new(),
    };
    let top = st.pos.horizontal();
    let valign = if top { Align::Start } else { Align::Center };
    popup_layout(st, top, valign, ui::column(players))
}

/// widgets/media.yuck `media_player` with `@include media($height: 20em,
/// $style: 'popover')`.
fn player(p: &Value, pos: &Value) -> Element<Msg> {
    let name = vstr(p, "name");
    let (accent, icon_color) = match name {
        "spotify" => (green(), green()),
        "mpv" => (magenta(), magenta()),
        "firefox" => (accent(), orange()),
        _ => (accent(), fg()),
    };
    let length = vnum(p, "length");
    let has_length = length > 0.0;
    let position = pos["position"].as_f64().unwrap_or(0.0);
    let cmd = |c: &str| run(&["player", name, c]);

    // top: artist / title
    let line = |t: &str, size: f32, color: Color| {
        ui::text_with(t, ui::Ellipsize::None, false, Some(42))
            .halign(Align::Start)
            .with(|s| {
                s.font_size = Some(size);
                s.color = Some(color);
            })
    };
    // A new track slides this in while the cover crossfades (`popup_motion`).
    let info = ui::column(vec![
        line(vstr(p, "artist"), 1.2 * EM, fg()),
        line(vstr(p, "title"), EM, fg().transparentize(0.2)),
    ])
    .valign(Align::Start)
    .with(|s| s.margin = Edges::all(SPACING))
    .transition(super::popup_motion::media_info(name));

    // bottom: position slider, player icon + time, controls
    let owned = name.to_owned();
    let seek = ui::slider(
        if has_length {
            (position / length) as f32
        } else {
            0.0
        },
        Direction::Row,
        button_bg(),
        fg().transparentize(0.3),
        0.4 * EM,
        move |v| {
            Msg::Run(vec![
                "player".into(),
                owned.clone(),
                "position".into(),
                format!("{:.0}", v as f64 * length),
            ])
        },
    )
    .visible(has_length);

    let pos_str = pos["positionStr"].as_str().unwrap_or("0:00");
    let left = ui::row(vec![
        label(vstr(p, "icon"), 1.4 * EM).with(|s| {
            s.margin.left = 0.6 * 1.4 * EM;
            s.color = Some(icon_color);
        }),
        label(format!("{pos_str} / {}", vstr(p, "lengthStr")), EM)
            .halign(Align::Start)
            .visible(has_length)
            .with(|s| {
                s.margin = Edges::all(SPACING);
                s.color = Some(fg().transparentize(0.2));
            }),
    ]);

    let normal = fg().transparentize(0.3);
    let inactive = fg().transparentize(0.7);
    // (glyph, size, color, hover changes color, clickable, command)
    let ctl = |glyph: &str, size: f32, color: Color, hover: bool, enabled: bool, c: &str| {
        let mut b = ui::row(vec![label(glyph, size).expand(true)]).with(|s| {
            s.color = Some(color);
            if !enabled {
                s.text_shadow = Some(no_text_shadow());
            }
        });
        if hover {
            b = b.hover(Style {
                color: Some(fg()),
                ..Style::new()
            });
        }
        if enabled {
            b = b.on_click(cmd(c));
        }
        b.key(format!("media_{c}_{name}"))
    };
    let mut buttons = Vec::with_capacity(5);
    if let Some(shuffle) = p["shuffle"].as_bool() {
        let color = if shuffle { accent } else { normal };
        buttons.push(ctl(
            ICON_SHUFFLE,
            1.2 * EM,
            color,
            !shuffle,
            true,
            "shuffle",
        ));
    }
    let can_prev = p["canPrev"].as_bool().unwrap_or(false);
    let can_next = p["canNext"].as_bool().unwrap_or(false);
    let can_play = p["canPlay"].as_bool().unwrap_or(false);
    let playing = vstr(p, "status") == "Playing";
    buttons.push(ctl(
        ICON_PREV,
        2.0 * EM,
        if can_prev { normal } else { inactive },
        can_prev,
        can_prev,
        "prev",
    ));
    buttons.push(ctl(
        if playing { ICON_PAUSE } else { ICON_PLAY },
        2.0 * EM,
        normal,
        true,
        can_play,
        "play-pause",
    ));
    buttons.push(ctl(
        ICON_NEXT,
        2.0 * EM,
        if can_next { normal } else { inactive },
        can_next,
        can_next,
        "next",
    ));
    if let Some(mode) = p["loop"].as_str() {
        let color = match mode {
            "Playlist" => accent.transparentize(0.2),
            "Track" => accent,
            _ => normal,
        };
        buttons.push(ctl(
            ICON_LOOP,
            1.2 * EM,
            color,
            mode == "None",
            true,
            "loop",
        ));
    }
    let controls = ui::row(buttons)
        .halign(Align::End)
        .expand(true)
        .with(|s| s.margin = Edges::all(SPACING));

    let bottom = ui::column(vec![seek, ui::row(vec![left, controls])]).valign(Align::End);

    // `.darkened`: inset 0 0 3em 1em transparentize($bg_color, 0.1)
    let darkened = ui::column(vec![info, bottom]).homogeneous(true).with(|s| {
        s.radius = Radius::all(RADII * 0.99);
        if theme::is_light() {
            // eww common.scss @mixin darkened, light branch.
            s.background = Some(bg().transparentize(0.5));
        } else {
            s.shadows = vec![Shadow {
                x: 0.0,
                y: 0.0,
                blur: 3.0 * EM,
                spread: EM,
                color: bg().transparentize(0.1),
                inset: true,
            }];
        }
    });

    let cover_path = vstr(p, "cover");
    let mut layers = Vec::with_capacity(2);
    if !cover_path.is_empty() {
        // background-size: cover; sized by the overlay, not by the image.
        layers.push(ui::image(cover_path, true).with(|s| {
            s.width = Some(0.0);
            s.height = Some(0.0);
            s.radius = Radius::all(RADII);
        }));
    }
    layers.push(darkened);
    let cover = ui::overlay(layers).expand(true).with(|s| {
        s.radius = Radius::all(RADII);
        s.min_width = Some(20.0 * EM);
    });

    let mut card = vec![cover];
    card.extend(volume_row(p, name));
    ui::column(card)
        .style(floating_widget(true, 0.0))
        .with(|s| {
            s.radius = Radius::all(RADII);
            s.margin = Edges::all(SPACING);
            // Fixed: the cover gives the volume row its room, so the
            // card keeps its size when the row comes or goes.
            s.min_height = Some(20.0 * EM);
            s.text_shadow = Some(theme::text_shadow());
        })
        .transition(format!("media-player-{name}"))
}

/// The player's own volume (MPRIS `Volume`) under the cover, like the
/// quick settings rows. Only when the player takes a new value.
fn volume_row(p: &Value, name: &str) -> Option<Element<Msg>> {
    let level = p["volume"].as_f64().filter(|v| *v >= 0.0 && p["volumeWritable"] == true)?.min(100.0);
    let set = {
        let name = name.to_owned();
        move |v: f64| Msg::Run(vec!["player".into(), name.clone(), "volume".into(), format!("{:.0}", v.clamp(0.0, 100.0))])
    };
    // Glides when the player changes it; follows the pointer when dragged.
    let glide = format!("media/volume-{name}");
    let shown = ui::tween::value(&glide, (level / 100.0) as f32, ui::tween::DEFAULT_MS);
    let drag = set.clone();
    let row = ui::row(vec![
        super::qsnoti::ph(if level <= 0.0 { SPEAKER_X } else { SPEAKER }, 20.0),
        ui::slider(
            shown,
            Direction::Row,
            if theme::midnight() { button_bg() } else { fg().transparentize(0.90) },
            if theme::midnight() { theme::accent() } else { fg() },
            8.0,
            move |v| {
                ui::tween::touch(&glide);
                drag(v as f64 * 100.0)
            },
        )
        .key(format!("media_volume_{name}"))
        .expand(true)
        .valign(Align::Center),
        super::qsnoti::label(format!("{level:.0}%"), 13.0).halign(Align::End).with(|s| {
            s.width = Some(40.0);
            s.color = Some(fg().transparentize(0.2));
        }),
    ])
    .spacing(12.0)
    .with(|s| {
        s.height = Some(24.0);
        s.margin = Edges::trbl(SPACING * 1.5, SPACING * 2.0, SPACING * 1.5, SPACING * 2.0);
        // The card's shadow is for the text over the cover.
        s.text_shadow = Some(no_text_shadow());
    })
    .on_scroll(move |d| set(level + if d == ScrollDir::Up { 5.0 } else { -5.0 }));
    Some(row)
}

// ---------------------------------------------------------------- quicksettings

/// Large quick controls above the notification center.
pub fn quicksettings(st: &State) -> Element<Msg> {
    let panel = super::qsnoti::panel(st);
    popup_layout(st, st.pos.horizontal(), Align::Fill, panel)
}

// ---------------------------------------------------------------- powermenu

/// (action, icon, Spanish, English).
const POWER: [(&str, &str, &str, &str); 5] = [
    // What each runs: `power_action`.
    (LOCK_ACTION, "lock", "Bloquear", "Lock"),
    ("suspend", "suspend", "Suspender", "Suspend"),
    ("reboot", "reboot", "Reiniciar", "Restart"),
    ("logout", "logout", "Cerrar sesión", "Log out"),
    ("poweroff", "shutdown", "Apagar", "Shut down"),
];

const LOCK_ACTION: &str = "lock";

fn power_action(action: &str) -> Msg {
    let action = if action == LOCK_ACTION {
        format!("sleep 0.3; {}", crate::services::idle::lock_shell())
    } else {
        crate::services::leave::line(action)
    };
    Msg::Many(vec![Msg::Close("powermenu"), Msg::Spawn(action)])
}

/// "¿Reiniciar ahora?" with Cancel / the action, in place of the buttons.
fn power_confirm(index: usize) -> Element<Msg> {
    use crate::settings::tr;
    let (action, ..) = POWER[index];
    let (question, verb) = match index {
        2 => (tr("¿Reiniciar el equipo?", "Restart the computer?"), tr("Reiniciar", "Restart")),
        3 => (tr("¿Cerrar la sesión?", "Log out?"), tr("Cerrar sesión", "Log out")),
        _ => (tr("¿Apagar el equipo?", "Shut down the computer?"), tr("Apagar", "Shut down")),
    };
    let choice = |text: &str, primary: bool, msg: Msg, key: &str| {
        let (mut n, h, a) = theme::button(false, RADII * 2.4);
        if primary {
            n.background = Some(theme::hover());
            n.color = Some(hover_fg());
            n.shadows = vec![inset(fg().transparentize(0.6), BORDER_WIDTH)];
        }
        gtk_button(label(text, 18.0).halign(Align::Center), Some(msg), (n, h, a))
            .with(|s| {
                s.min_width = Some(170.0);
                s.min_height = Some(56.0);
            })
            .key(key.to_owned())
    };
    ui::column(vec![
        label(question, 22.0).halign(Align::Center),
        ui::row(vec![
            choice(tr("Cancelar", "Cancel"), false, Msg::SetUi("powermenu_confirm", 0), "powermenu_cancel"),
            choice(verb, true, power_action(action), "powermenu_ok").on_release(),
        ])
        .spacing(18.0)
        .halign(Align::Center),
    ])
    .spacing(26.0)
    .with(|s| s.padding = Edges::all(30.0))
}

/// powermenu.yuck: dimmed full-screen dialog with five buttons.
pub fn powermenu(st: &State) -> Element<Msg> {
    // Ajustes → Energía → «Confirmar al apagar».
    let confirm = crate::settings::with(|s| s.get("power.confirm").as_bool().unwrap_or(false));
    let pending = st.ui("powermenu_confirm");
    let dir = super::assets_dir().join("powermenu");
    let bins = POWER
        .iter()
        .enumerate()
        .map(|(i, (action, icon, es, en))| {
            // GTK focuses the first button: `@include button($focusable: true)`.
            let (mut n, h, a) = theme::button(false, RADII * 2.4);
            if i == 0 {
                n.background = Some(theme::hover());
                n.color = Some(hover_fg());
                n.shadows = vec![inset(fg().transparentize(0.6), BORDER_WIDTH)];
            }
            let icon = ui::image(
                dir.join(format!(
                    "{}{icon}.png",
                    if theme::is_light() { "light-" } else { "" }
                )),
                false,
            )
            .halign(Align::Center)
            .with(|s| {
                s.width = Some(130.0 - 48.0);
                s.height = Some(130.0 - 48.0);
                s.margin = Edges::all(24.0);
            });
            // Close first so i3lock can grab the screen (eww ran
            // `bar-daemon toggle powermenu; <action>`). Restart, log out
            // and shut down ask first (Ajustes → Energía).
            let msg = if confirm && i >= 2 {
                Msg::SetUi("powermenu_confirm", i as i64 + 1)
            } else {
                power_action(action)
            };
            let button = gtk_button(icon, Some(msg), (n, h, a))
                .with(|s| {
                    s.min_width = Some(130.0);
                    s.min_height = Some(130.0);
                })
                .key(format!("powermenu_{}", POWER[i].1));
            let button = if confirm && i >= 2 { button } else { button.on_release() };
            ui::column(vec![
                button,
                label(crate::settings::tr(es, en), 20.0).with(|s| s.margin = Edges::vh(8.0, 0.0)),
            ])
            .tooltip(crate::settings::tr(es, en))
            .with(|s| s.margin = Edges::trbl(15.0, 15.0, 0.0, 15.0))
        })
        .collect();
    let page = |el: Element<Msg>| {
        el.with(|s| {
            s.padding = Edges::all(15.0);
            s.radius = Radius::all(RADII * 3.0);
        })
        .halign(Align::Start)
        .valign(Align::Start)
    };
    let buttons = page(ui::row(bins)).key("powermenu_buttons");
    let menu = if (3..=5).contains(&pending) {
        // The question takes the buttons' place in a box of their size, so
        // the panel keeps its size and the two pages slide inside it.
        let size = ui::locate(&buttons, 4096.0, 4096.0, "powermenu_buttons");
        page(ui::column(vec![power_confirm(pending as usize - 1)
            .halign(Align::Center)
            .valign(Align::Center)
            .expand(true)]))
        .with(|s| {
            if let Some((_, _, w, h)) = size {
                s.width = Some(w);
                s.height = Some(h);
            }
        })
    } else {
        buttons
    }
    .transition(super::popup_motion::POWER_PAGE);
    // Clicks on the panel itself do nothing (only the dim background closes).
    let content = ui::column(vec![menu])
        .style(floating_widget(true, POPOVER_PADDING))
        .halign(Align::Center)
        .valign(Align::Center)
        .expand(true)
        .on_click(Msg::SetUi("powermenu_panel", 0));
    ui::row(vec![content])
        // rgba(0,0,0,.5) twice: eww gives both the window and the root
        // eventbox the `background` class (measured ~75 % in the captures).
        .with(|s| s.background = Some(Color::rgba(0, 0, 0, 191)))
        .on_click(Msg::Toggle("powermenu"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_media_volume_row_needs_a_writable_volume_and_keeps_the_card_size() {
        let size = |p: &Value| {
            let card = ui::row(vec![player(p, &json!({})).key("card")]);
            let rect = ui::locate(&card, 2000.0, 2000.0, "card").unwrap();
            let row = ui::locate(&card, 2000.0, 2000.0, "media_volume_spotify");
            ((rect.2, rect.3), row.is_some())
        };
        let mut p = json!({"name": "spotify", "title": "Uno", "artist": "A", "status": "Playing",
            "canPrev": true, "canNext": true, "canPlay": true, "length": 200, "lengthStr": "3:20", "volume": 70});
        let (plain, row) = size(&p);
        assert!(!row, "read-only volume: no row");
        p["volumeWritable"] = json!(true);
        let (with_row, row) = size(&p);
        assert!(row);
        assert_eq!(plain, with_row, "the cover makes room for the row");
        p["volume"] = json!(-1);
        assert!(!size(&p).1, "no Volume: no row");
    }

    #[test]
    fn the_calendar_text_follows_the_language() {
        crate::i18n::install(false);
        let mut st = State {
            pos: BarPos::Top,
            screen: ui::Screen { width: 1600, height: 1000 },
            topics: Default::default(),
            open: Default::default(),
            launcher_query: String::new(),
            clipboard_query: String::new(),
            notch: Default::default(),
            ui: Default::default(),
        };
        st.topics.insert("sys", serde_json::json!({"uptime": "2d 7:17"}));
        // Some January: the month's name does not depend on today.
        let today = Local::now().date_naive();
        st.ui.insert("calendar_month", 12 - today.month0() as i64);
        let texts = |st: &State| -> Vec<String> {
            let ink = ui::probe::Probe::new().ink(&calendar(st), 600.0, 1000.0);
            ink.into_iter().filter_map(|i| i.what.strip_prefix("text:").map(str::to_owned)).collect()
        };
        let es = texts(&st);
        for name in ["Enero", "Dom", "Mié", "Sáb", "encendido: 2d 7:17"] {
            assert!(es.iter().any(|t| t == name), "{name} in {es:?}");
        }
        assert!(!es.iter().any(|t| t == "January" || t == "Sun" || t.starts_with("uptime")), "{es:?}");
        crate::settings::install({
            let mut s = crate::settings::Settings::builtin();
            s.set("general.language", crate::settings::Val::Str("en".into())).unwrap();
            s
        });
        let en = texts(&st);
        crate::settings::install(crate::settings::Settings::builtin());
        for name in ["January", "Sun", "Wed", "Sat", "uptime: 2d 7:17"] {
            assert!(en.iter().any(|t| t == name), "{name} in {en:?}");
        }
    }
}
