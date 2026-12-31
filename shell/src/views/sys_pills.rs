//! System monitors of the date menu: CPU, RAM, disk and battery as pills
//! whose background fills from the left with the value. Data: the `sys`
//! topic (every 2 s).

use serde_json::Value;

use super::battery::Battery;
use super::Msg;
use crate::settings::tr;
use crate::theme::{blue, fg, orange, red, widget_bg};
use crate::ui::{self, Align, Color, Edges, Element, Font, FontWeight, Radius};

// Phosphor-Bold (Font::Icons), checked against the installed font's ligatures.
const CPU: &str = "\u{e610}"; // cpu
const MEMORY: &str = "\u{e9c4}"; // memory
const DISK: &str = "\u{e29e}"; // hard-drive
const BATTERY: &str = "\u{e0c0}"; // battery-full
const BATTERY_CHARGING: &str = "\u{e0ba}"; // battery-charging
const BATTERY_LOW: &str = "\u{e0c8}"; // battery-warning

const HEIGHT: f32 = 32.0;
/// Between the pills and around the row.
const GAP: f32 = 8.0;
/// Same ink as the design's 16 px icon boxes.
const ICON: f32 = 14.0;
const NUMBER: f32 = 13.0;
/// CPU use from which its pill turns orange.
const HOT_CPU: f64 = 90.0;
/// The fill glides to each new sample (every 2 s) for this long.
const GLIDE_MS: u32 = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// Greys of the theme.
    Plain,
    /// CPU at `HOT_CPU` or more: orange.
    Hot,
    /// Battery: blue, like the bar.
    Battery,
    /// Battery under 20 % and discharging: red.
    Low,
}

/// (fill, number, icon) colors. Text colors go through
/// `theme::readable_text` in the engine, so orange and red get their darker
/// variants in light mode.
fn colors(tone: Tone) -> (Color, Color, Color) {
    let icon = fg().alpha(0.8);
    match tone {
        Tone::Plain => (fg().alpha(0.14), fg(), icon),
        Tone::Hot => (orange().alpha(0.3), orange(), icon),
        Tone::Battery => (blue().alpha(0.3), fg(), icon),
        Tone::Low => (red().alpha(0.3), red(), red()),
    }
}

fn cpu_tone(cpu: f64) -> Tone {
    if cpu >= HOT_CPU {
        Tone::Hot
    } else {
        Tone::Plain
    }
}

fn battery_tone(b: &Battery) -> Tone {
    if b.low() {
        Tone::Low
    } else {
        Tone::Battery
    }
}

fn battery_glyph(b: &Battery) -> &'static str {
    if b.low() {
        BATTERY_LOW
    } else if b.charging() {
        BATTERY_CHARGING
    } else {
        BATTERY
    }
}

/// Share of the pill that is filled.
fn level(percent: f64) -> f32 {
    (percent / 100.0).clamp(0.0, 1.0) as f32
}

/// The number on the pill: whole percent, without the sign.
fn number(percent: f64) -> String {
    format!("{:.0}", percent.clamp(0.0, 100.0))
}

fn pill(icon: &str, percent: f64, tone: Tone, tip: String) -> Element<Msg> {
    let (fill, text, icon_color) = colors(tone);
    let glyph = ui::text(icon).with(|s| {
        s.font = Some(Font::Icons);
        s.font_size = Some(ICON);
        s.font_weight = Some(FontWeight::Normal);
        s.color = Some(icon_color);
    });
    let value = ui::text(number(percent)).with(|s| {
        s.font_size = Some(NUMBER);
        s.font_weight = Some(FontWeight::Medium);
        s.color = Some(text);
    });
    let content = ui::row(vec![glyph, value])
        .spacing(6.0)
        .halign(Align::Center)
        .valign(Align::Center);
    ui::overlay(vec![content]).tooltip(tip).with(|s| {
        s.height = Some(HEIGHT);
        s.radius = Radius::all(HEIGHT / 2.0);
        s.background = Some(widget_bg());
        s.meter = Some((level(percent), fill));
    })
}

/// The pill's fill glides to the new level (`ui::tween`, calendar window).
fn glide(id: &str, pill: Element<Msg>) -> Element<Msg> {
    pill.with(|s| {
        if let Some((v, fill)) = s.meter {
            s.meter = Some((ui::tween::value(&format!("calendar/pill-{id}"), v, GLIDE_MS), fill));
        }
    })
}

/// CPU, RAM, disk and, if there is one, the battery.
pub(super) fn row(sys: &Value) -> Element<Msg> {
    let num = |k: &str| sys[k].as_f64().unwrap_or(0.0);
    let text = |k: &str| sys[k].as_str().unwrap_or("");
    let cpu = num("cpu");
    let mut pills = vec![
        glide("cpu", pill(CPU, cpu, cpu_tone(cpu), format!("CPU {}%", number(cpu)))),
        glide(
            "ram",
            pill(
                MEMORY,
                num("ram"),
                Tone::Plain,
                format!("RAM {} / {}", text("ram_used"), text("ram_total")),
            ),
        ),
        glide(
            "disk",
            pill(
                DISK,
                num("disk"),
                Tone::Plain,
                format!(
                    "{} {} / {}",
                    tr("Disco", "Disk"),
                    text("disk_used"),
                    text("disk_total")
                ),
            ),
        ),
    ];
    if let Some(b) = Battery::from_sys(sys) {
        pills.push(glide("battery", pill(battery_glyph(&b), b.percent, battery_tone(&b), b.tooltip())));
    }
    ui::row(pills)
        .homogeneous(true)
        .spacing(GAP)
        .with(|s| s.padding = Edges::all(GAP))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn battery(percent: f64, status: &str) -> Value {
        json!({"battery": {"percent": percent, "status": status}})
    }

    #[test]
    fn level_follows_the_value() {
        assert_eq!(level(0.0), 0.0);
        assert_eq!(level(8.0), 0.08);
        assert_eq!(level(100.0), 1.0);
        assert_eq!(level(-3.0), 0.0);
        assert_eq!(level(130.0), 1.0);
    }

    /// The pill carries the level as its meter (`ui` paints it; see
    /// `ui::tests::meter_fills_the_rounded_box_from_the_left`).
    #[test]
    fn pill_meter_follows_the_value() {
        for (percent, v) in [(0.0, 0.0), (8.0, 0.08), (100.0, 1.0)] {
            let el = pill(CPU, percent, Tone::Plain, String::new());
            assert_eq!(el.style.meter.map(|(v, _)| v), Some(v), "{percent}");
            assert_eq!(el.style.height, Some(HEIGHT));
            assert_eq!(el.style.radius, Radius::all(HEIGHT / 2.0));
        }
    }

    #[test]
    fn cpu_turns_orange_at_90() {
        assert_eq!(cpu_tone(89.0), Tone::Plain);
        assert_eq!(cpu_tone(90.0), Tone::Hot);
        assert_eq!(cpu_tone(100.0), Tone::Hot);
        // Same hue for the fill (tenue) and the number.
        let (fill, text, _) = colors(Tone::Hot);
        assert_eq!(fill, text.alpha(0.3));
        let (fill, text, _) = colors(Tone::Plain);
        assert_eq!(fill, text.alpha(0.14));
    }

    #[test]
    fn battery_blue_low_red_and_charging_bolt() {
        for (percent, status, tone, glyph) in [
            (100.0, "Charging", Tone::Battery, BATTERY_CHARGING),
            (50.0, "Charging", Tone::Battery, BATTERY_CHARGING),
            (15.0, "Charging", Tone::Battery, BATTERY_CHARGING),
            (100.0, "Full", Tone::Battery, BATTERY),
            (80.0, "Not charging", Tone::Battery, BATTERY),
            (20.0, "Discharging", Tone::Battery, BATTERY),
            (19.0, "Discharging", Tone::Low, BATTERY_LOW),
            (15.0, "Discharging", Tone::Low, BATTERY_LOW),
        ] {
            let sys = battery(percent, status);
            let b = Battery::from_sys(&sys).unwrap();
            assert_eq!(battery_tone(&b), tone, "{percent} {status}");
            assert_eq!(battery_glyph(&b), glyph, "{percent} {status}");
        }
        let (fill, text, _) = colors(Tone::Low);
        assert_eq!(fill, text.alpha(0.3));
        assert_ne!(colors(Tone::Battery).0, fill);
    }

    #[test]
    fn number_has_no_sign() {
        assert_eq!(number(8.0), "8");
        assert_eq!(number(34.4), "34");
        assert_eq!(number(56.6), "57");
        assert_eq!(number(100.0), "100");
        assert_eq!(number(0.0), "0");
        assert_eq!(number(130.0), "100");
    }

    #[test]
    fn row_has_a_pill_per_monitor() {
        let count = |sys: &Value| match &row(sys).kind {
            ui::Kind::Box { children, .. } => children.len(),
            _ => 0,
        };
        let mut sys = json!({"cpu": 8.0, "ram": 34.0, "disk": 56.0,
            "ram_used": "5.2G", "ram_total": "15G", "disk_used": "260G", "disk_total": "468G"});
        assert_eq!(count(&sys), 3);
        sys["battery"] = json!({"percent": 15.0, "status": "Discharging"});
        assert_eq!(count(&sys), 4);
        let tips: Vec<String> = match row(&sys).kind {
            ui::Kind::Box { children, .. } => {
                children.into_iter().filter_map(|c| c.tooltip).collect()
            }
            _ => Vec::new(),
        };
        assert_eq!(tips[0], "CPU 8%");
        assert_eq!(tips[1], "RAM 5.2G / 15G");
        assert!(tips[2].ends_with(" 260G / 468G"));
        assert!(tips[3].starts_with("Battery 15%"));
    }
}
