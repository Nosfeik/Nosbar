//! Pildora: ROG panel. A centered card like the other dialogs: the profile
//! as a segmented selector in the header, then battery, keyboard and
//! display/GPU as surface blocks side by side and the fan curves under
//! them. Switches follow the 12a's rule (on = accent pill, off = surface
//! circle). Same commands and fan-edit state as the other styles.

use serde_json::{json, Value};

use super::super::rog::{self as old, fan_draft, short_profile, FAN_EDITOR_KEYS, FAN_KEYS};
use super::super::{Msg, State};
use super::kit::{self, vbool};
use super::tokens as t;
use super::widgets as w;
use crate::settings::tr;
use crate::ui::{self, icons as ic, Align, Color, Edges, Element, FontWeight, Radius, Screen};

const MAX_W: f32 = 880.0;
const BLOCK_PAD: f32 = 16.0;
const PROFILES_W: f32 = 340.0;
const STEP: f32 = 24.0;

fn run(args: &[&str]) -> Msg {
    old::run(args.iter().map(|s| (*s).to_owned()).collect())
}

/// A block on the surface: its name small and dim, then its rows.
fn block(title: &str, children: Vec<Element<Msg>>) -> Element<Msg> {
    let mut items = vec![kit::dim(w::label(title, t::SMALL, FontWeight::Medium)).halign(Align::Start)];
    items.extend(children);
    ui::column(items).spacing(12.0).valign(Align::Start).with(|s| {
        s.background = Some(t::surface());
        s.radius = Radius::all(kit::STRIP_RADIUS);
        s.padding = Edges::all(BLOCK_PAD);
    })
}

/// Name on the left, whatever goes at the end on the right.
fn row(label: &str, end: Element<Msg>) -> Element<Msg> {
    ui::row(vec![w::line(label, t::BODY, FontWeight::Normal).valign(Align::Center).expand(true), end.valign(Align::Center)])
        .spacing(8.0)
        .with(|s| s.min_height = Some(32.0))
}

fn value(text: impl Into<String>) -> Element<Msg> {
    kit::dim(w::label(text, t::BODY, FontWeight::Normal))
}

/// A firmware range as the 12a's slider, its value at the end of the name.
fn range(label: &str, key: Vec<String>, value: Option<i64>, (min, max, step): (i64, i64, i64), unit: &str) -> Element<Msg> {
    let enabled = value.is_some() && min >= 0 && max > min;
    let shown = match value {
        Some(n) if enabled => format!("{n}{unit}"),
        _ => tr("No disponible", "Unavailable").into(),
    };
    let head = row(label, self::value(shown));
    if !enabled {
        return head;
    }
    let n = value.unwrap_or(min);
    let fraction = if max > min { (n - min) as f32 / (max - min) as f32 } else { 0.0 };
    let glide = format!("rog/{}", key.join("-"));
    let slider = w::slider(glide, fraction, 20.0, move |v| {
        let n = super::super::rog::snap(min, max, step, v);
        let mut args = vec!["rog".to_owned()];
        args.extend(key.iter().cloned());
        args.push(n.to_string());
        Msg::Run(args)
    });
    ui::column(vec![head, slider]).spacing(4.0)
}

fn attr_range(d: &Value, name: &str, label: &str, unit: &str) -> Element<Msg> {
    let a = &d["attrs"][name];
    let limits = (a["min"].as_i64().unwrap_or(-1), a["max"].as_i64().unwrap_or(-1), a["step"].as_i64().unwrap_or(1).max(1));
    range(label, vec!["attr".into(), name.into()], a["value"].as_i64(), limits, unit)
}

fn battery(st: &State, d: &Value) -> Element<Msg> {
    let b = &st.topic("sys")["battery"];
    let status = match b["status"].as_str().unwrap_or("Unknown") {
        "Not charging" => tr("sin cargar", "not charging"),
        "Charging" => tr("cargando", "charging"),
        "Discharging" => tr("descargando", "discharging"),
        "Full" => tr("carga completa", "full"),
        other => other,
    };
    let source = if b["on_ac"] == true { tr("con corriente", "plugged in") } else { tr("con batería", "on battery") };
    let percent = b["percent"].as_f64().map(crate::i18n::percent).unwrap_or_else(|| "—".into());
    block(
        tr("Batería", "Battery"),
        vec![
            ui::column(vec![
                w::label(percent, 36.0, FontWeight::Medium).halign(Align::Start),
                kit::dim(w::line(format!("{source} · {status}"), t::SMALL, FontWeight::Normal)),
            ])
            .spacing(2.0),
            range(tr("Límite de carga", "Charge limit"), vec!["charge-limit".into()], d["charge_limit"].as_i64(), (60, 100, 20), " %"),
            kit::pill_button("rog_full_charge", Some(ic::CHARGE_FULL), tr("Carga completa una vez", "Charge to full once"), false, run(&["full-charge"]))
                .halign(Align::Start),
        ],
    )
}

const SWATCHES: [(u8, u8, u8); 6] = [(230, 112, 144), (81, 164, 231), (67, 195, 131), (144, 119, 231), (238, 238, 238), (166, 0, 0)];

fn keyboard(d: &Value, width: f32) -> Element<Msg> {
    let k = &d["keyboard"];
    if k.is_null() {
        return block(tr("Teclado", "Keyboard"), vec![value(tr("Iluminación no disponible", "Backlight unavailable"))]);
    }
    let levels = kit::items(&k["levels"])
        .iter()
        .filter_map(|v| {
            let n = v.as_u64()?;
            let title = *[tr("Apagado", "Off"), tr("Bajo", "Low"), tr("Medio", "Medium"), tr("Alto", "High")].get(n as usize)?;
            Some((title.to_owned(), k["brightness"] == *v, run(&["brightness", &n.to_string()]), 1.0))
        })
        .collect::<Vec<_>>();
    let mut items = Vec::new();
    if !levels.is_empty() {
        items.push(w::segmented(width, levels));
    }
    if vbool(k, "static_colour") {
        let dots = SWATCHES
            .into_iter()
            .map(|(r, g, b)| {
                let on = k["colour"] == json!([r, g, b]);
                let dot = ui::row(vec![])
                    .with(|s| {
                        s.width = Some(24.0);
                        s.height = Some(24.0);
                        s.radius = Radius::all(12.0);
                        s.background = Some(Color::rgb(r, g, b));
                        s.border_width = 1.0;
                        s.border_color = Some(t::line());
                    })
                    .halign(Align::Center)
                    .valign(Align::Center);
                // The one in use: a ring in the text color around it.
                ui::row(vec![dot.expand(true)])
                    .with(|s| {
                        s.width = Some(32.0);
                        s.height = Some(32.0);
                        s.radius = Radius::all(16.0);
                        s.border_width = if on { 2.0 } else { 0.0 };
                        s.border_color = Some(t::text());
                    })
                    .on_click(run(&["colour", &r.to_string(), &g.to_string(), &b.to_string()]))
                    .key(format!("rog_colour_{r}_{g}_{b}"))
            })
            .collect();
        items.push(ui::row(dots).spacing(4.0).halign(Align::Start));
    }
    block(tr("Teclado", "Keyboard"), items)
}

fn power(d: &Value) -> Element<Msg> {
    let od = d["attrs"]["panel_overdrive"]["value"].as_i64();
    let mut items = vec![row(
        "Overdrive",
        match od {
            Some(n) => kit::switch(
                "rog_overdrive",
                w::LIGHTNING,
                n != 0,
                32.0,
                Some(run(&["attr", "panel_overdrive", if n == 0 { "1" } else { "0" }])),
            ),
            None => value(tr("No disponible", "Unavailable")),
        },
    )];
    for (name, label) in [("gpu_mux_mode", tr("Modo MUX", "MUX mode")), ("dgpu_disable", "dGPU")] {
        let shown = match (name, d["attrs"][name]["value"].as_i64()) {
            ("gpu_mux_mode", Some(0)) => "dGPU (Ultimate)".into(),
            ("gpu_mux_mode", Some(1)) => tr("Híbrido", "Hybrid").into(),
            ("dgpu_disable", Some(0)) => tr("Activa", "On").into(),
            ("dgpu_disable", Some(1)) => tr("Apagada", "Off").into(),
            (_, Some(v)) => v.to_string(),
            (_, None) => tr("No disponible", "Unavailable").into(),
        };
        items.push(row(label, value(shown)).tooltip(tr("Solo lectura · requiere reiniciar", "Read only · needs a reboot")));
    }
    let ppt = d["ppt_enabled"] == true;
    items.push(row("PPT", kit::switch("rog_ppt", ic::POWER_LIMITS, ppt, 32.0, Some(run(&["ppt", &(!ppt).to_string()])))));
    if ppt {
        for (name, label, unit) in [
            ("nv_dynamic_boost", tr("Boost dinámico NVIDIA", "NVIDIA Dynamic Boost"), " W"),
            ("nv_temp_target", tr("Temperatura objetivo", "Target temperature"), " °C"),
            ("nv_tgp", tr("Potencia GPU (TGP)", "GPU power (TGP)"), " W"),
            ("ppt_pl1_spl", tr("CPU sostenida (PL1)", "CPU sustained (PL1)"), " W"),
            ("ppt_pl2_sppt", tr("CPU corta (PL2)", "CPU short (PL2)"), " W"),
            ("ppt_pl3_fppt", tr("CPU pico (PL3)", "CPU peak (PL3)"), " W"),
        ] {
            items.push(attr_range(d, name, label, unit));
        }
    }
    block(tr("Pantalla y GPU", "Display and GPU"), items)
}

/// One fan: its curve and, unfolded, the eight points with − and +.
fn fan(st: &State, f: &Value, profile: u64) -> Element<Msg> {
    let name = f["name"].as_str().unwrap_or(tr("Ventilador", "Fan"));
    let mut items = vec![w::label(name, t::BODY, FontWeight::Medium).halign(Align::Start)];
    let Some((index, tag, draft)) = fan_draft(st, f, profile) else {
        items.push(value(tr("No editable", "Not editable")));
        return fan_card(items);
    };
    if let Some(path) = crate::services::rog::chart_path(&draft) {
        items.push(ui::image(path, false).with(|s| s.height = Some(96.0)));
    }
    items.push(ui::row(vec![
        kit::dim(w::label("30 °C", t::TINY, FontWeight::Normal)).expand(true).halign(Align::Start),
        kit::dim(w::label("100 °C", t::TINY, FontWeight::Normal)),
    ]));
    let open = st.ui.get(FAN_EDITOR_KEYS[index]).copied().unwrap_or(0) != 0;
    items.push(
        kit::pill_button(
            format!("rog_edit_{index}"),
            Some(if open { kit::CARET_UP } else { kit::CARET_DOWN }),
            tr("Editar puntos", "Edit points"),
            open,
            Msg::SetUi(FAN_EDITOR_KEYS[index], i64::from(!open)),
        )
        .halign(Align::Start),
    );
    if open {
        let head = |s: &str| kit::dim(w::label(s, t::TINY, FontWeight::Medium)).expand(true).halign(Align::Center);
        items.push(
            ui::row(vec![
                ui::row(vec![]).with(|s| s.width = Some(12.0)),
                ui::row(vec![head("°C"), head("PWM")]).spacing(8.0).homogeneous(true).expand(true),
            ])
            .spacing(8.0),
        );
        for i in 0..8 {
            let tp = draft["temp"][i].as_i64().unwrap_or(0);
            let pw = draft["pwm"][i].as_i64().unwrap_or(0);
            let mut cells = Vec::new();
            for (v, is_temp) in [(tp, true), (pw, false)] {
                let (min, max) = if is_temp {
                    (
                        if i == 0 { 0 } else { draft["temp"][i - 1].as_i64().unwrap_or(0) + 1 },
                        if i == 7 { 255 } else { draft["temp"][i + 1].as_i64().unwrap_or(255) - 1 },
                    )
                } else {
                    (0, 255)
                };
                let step = |delta: i64, glyph: &str| {
                    // Not `clamp`: a flat or falling curve from the
                    // firmware gives min > max, and clamp would panic.
                    let next = (v + delta).max(min).min(max);
                    let (nt, np) = if is_temp { (next, pw) } else { (tp, next) };
                    w::circle_button(
                        format!("rog_fan_{index}_{i}_{is_temp}_{delta}"),
                        glyph,
                        STEP,
                        12.0,
                        Some(t::surface2()),
                        Msg::SetUi(FAN_KEYS[index][i], (tag << 16) | (nt << 8) | np),
                    )
                };
                cells.push(
                    ui::row(vec![
                        step(-1, kit::MINUS),
                        w::label(v.to_string(), t::SMALL, FontWeight::Normal).expand(true).halign(Align::Center),
                        step(1, kit::PLUS),
                    ])
                    .expand(true),
                );
            }
            items.push(
                ui::row(vec![
                    kit::dim(w::label((i + 1).to_string(), t::TINY, FontWeight::Normal)).with(|s| s.width = Some(12.0)),
                    ui::row(cells).spacing(8.0).homogeneous(true).expand(true),
                ])
                .spacing(8.0)
                .valign(Align::Center),
            );
        }
        items.push(
            kit::pill_button(
                format!("rog_apply_{index}"),
                Some(kit::CHECK),
                tr("Aplicar", "Apply"),
                true,
                Msg::Run(vec!["rog".into(), "fan-curve".into(), profile.to_string(), draft.to_string()]),
            )
            .halign(Align::End),
        );
    }
    fan_card(items)
}

fn fan_card(items: Vec<Element<Msg>>) -> Element<Msg> {
    ui::column(items).spacing(8.0).valign(Align::Start).expand(true).with(|s| {
        s.background = Some(t::panel());
        s.radius = Radius::all(kit::ROW_RADIUS);
        s.padding = Edges::all(12.0);
    })
}

fn fans(st: &State, d: &Value) -> Element<Msg> {
    let list = kit::items(&d["fans"]);
    let profile = d["profile"].as_u64().unwrap_or(0);
    let custom = !list.is_empty() && list.iter().all(|f| f["enabled"] == true);
    let mut head = vec![
        kit::dim(w::label(tr("Ventiladores", "Fans"), t::SMALL, FontWeight::Medium)).valign(Align::Center),
        ui::spacer().expand(true),
    ];
    if !list.is_empty() {
        head.push(
            kit::switch("rog_custom_fans", kit::FAN, custom, 32.0, Some(run(&["fans", &(!custom).to_string()])))
                .tooltip(tr("Curvas personalizadas", "Custom curves")),
        );
        head.push(
            w::circle_button(
                "rog_fan_defaults",
                kit::ARROW_CLOCKWISE,
                32.0,
                t::ICON_SMALL,
                Some(t::surface2()),
                Msg::Many(
                    FAN_KEYS
                        .iter()
                        .flatten()
                        .map(|key| Msg::SetUi(key, -1))
                        .chain([run(&["fan-defaults", &d["profile"].to_string()])])
                        .collect(),
                ),
            )
            .on_release()
            .tooltip(tr("Restablecer", "Reset")),
        );
    }
    let body = if list.is_empty() {
        value(tr("Curvas no disponibles para este perfil", "No curves for this profile"))
    } else {
        ui::row(list.iter().map(|f| fan(st, f, profile)).collect()).spacing(12.0).homogeneous(true)
    };
    ui::column(vec![ui::row(head).spacing(8.0), body])
        .spacing(12.0)
        .with(|s| {
            s.background = Some(t::surface());
            s.radius = Radius::all(kit::STRIP_RADIUS);
            s.padding = Edges::all(BLOCK_PAD);
        })
        .transition("rog-fans")
}

fn close() -> Element<Msg> {
    w::circle_button("rog_close", w::X, 40.0, t::ICON_SMALL, Some(t::surface()), Msg::Close("rog"))
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    let d = st.topic("rog");
    if d["available"].as_bool() != Some(true) {
        let panel = kit::panel(vec![kit::header(ic::ROG, "ROG", vec![close()]), value(tr("asusd no está disponible", "asusd isn't available"))], 360.0);
        return kit::dialog("rog", panel.on_click(Msg::Many(vec![])));
    }
    let width = (screen.width as f32 - 2.0 * t::GAP).clamp(320.0, MAX_W);
    let max_height = (screen.height as f32 - 2.0 * t::GAP).max(1.0);
    let profiles = kit::items(&d["profiles"])
        .iter()
        .filter_map(|p| {
            let id = p["id"].as_u64()?;
            Some((short_profile(id), d["profile"].as_u64() == Some(id), run(&["profile", &id.to_string()]), 1.0))
        })
        .collect::<Vec<_>>();
    let mut trailing = Vec::new();
    if !profiles.is_empty() {
        trailing.push(w::segmented(PROFILES_W, profiles).with(|s| s.margin.right = 8.0).valign(Align::Center));
    }
    trailing.push(close());
    let header = kit::header(ic::ROG, "ROG", trailing);

    let inner = width - 2.0 * t::PANEL_PAD;
    let col_w = (inner - 2.0 * 12.0) / 3.0;
    let columns = ui::row(vec![
        battery(st, d).expand(true),
        keyboard(d, col_w - 2.0 * BLOCK_PAD).expand(true),
        power(d).expand(true),
    ])
    .spacing(12.0)
    .homogeneous(true);
    let mut body = Vec::new();
    if let Some(error) = d["error"].as_str() {
        body.push(kit::strip(vec![
            w::icon(WARNING, t::ICON).valign(Align::Center),
            w::line(error, t::BODY, FontWeight::Normal).valign(Align::Center).expand(true),
        ]));
    }
    body.push(columns);
    body.push(fans(st, d));
    // The header is 40 tall; the body scrolls in what is left.
    let room = max_height - 2.0 * t::PANEL_PAD - 40.0 - kit::GAP;
    let content = ui::scroll("rog_content", ui::column(body).spacing(12.0))
        .key("rog_viewport")
        .with(|s| s.max_height = Some(room.max(1.0)));
    let panel = kit::panel(vec![header, content], width)
        .key("rog_panel")
        .with(|s| s.max_height = Some(max_height))
        .on_click(Msg::Many(vec![]));
    kit::dialog("rog", panel)
}

/// Phosphor "warning".
const WARNING: &str = "\u{e4e0}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_the_monitor_and_keeps_the_commands() {
        let mut st = super::super::popup_shots::sample(super::super::super::BarPos::Left, 1600, 1000);
        st.topics.insert("rog", super::super::popup_shots::rog_topic(false));
        for height in [1000u32, 650] {
            let el = view(&st, Screen { width: 1600, height });
            let h = height as f32;
            let p = ui::locate(&el, 1600.0, h, "rog_panel").unwrap();
            let v = ui::locate(&el, 1600.0, h, "rog_viewport").unwrap();
            assert!(p.1 >= 0.0 && p.1 + p.3 <= h, "{p:?}");
            assert!(v.1 + v.3 <= p.1 + p.3, "panel={p:?}, viewport={v:?}");
        }
    }

    /// asusd can report a flat or a falling curve and odd slider bounds:
    /// the panel draws them instead of panicking (the release build would
    /// abort the whole bar).
    #[test]
    fn flat_and_falling_curves_and_odd_bounds_do_not_panic() {
        let mut st = super::super::popup_shots::sample(super::super::super::BarPos::Left, 1600, 1000);
        let mut rog = super::super::popup_shots::rog_topic(true);
        rog["fans"][0]["temp"] = serde_json::json!([50, 50, 50, 50, 50, 50, 50, 50]);
        rog["fans"][1]["temp"] = serde_json::json!([90, 80, 70, 60, 50, 40, 30, 20]);
        rog["attrs"]["nv_tgp"] = serde_json::json!({"value": 100, "min": 115, "max": 55, "step": 0});
        rog["attrs"]["ppt_pl1_spl"] = serde_json::json!({"value": 65, "min": 65, "max": 65, "step": 1});
        st.topics.insert("rog", rog);
        st.ui.insert(FAN_EDITOR_KEYS[0], 1);
        st.ui.insert(FAN_EDITOR_KEYS[1], 1);
        let el = view(&st, Screen { width: 1600, height: 1000 });
        ui::render_pixmap_scaled(el, 1600, 1000, ui::scale::Scale::default()).unwrap();
        assert_eq!(old::snap(115, 55, 0, 0.5), 115);
        assert_eq!(old::snap(0, 100, 10, 0.44), 40);
        assert_eq!(old::snap(0, 100, 0, 1.0), 100);
    }
}
