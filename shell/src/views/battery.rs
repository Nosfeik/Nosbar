//! Aylur's battery.js glyphs and bar colors, shared with the date menu.
use crate::theme::{blue, fg, red};
use crate::ui::Color;
use serde_json::Value;

pub(super) struct Battery<'a> {
    pub percent: f64,
    pub status: &'a str,
    seconds: Option<u64>,
}

impl<'a> Battery<'a> {
    pub fn from_sys(sys: &'a Value) -> Option<Self> {
        let b = sys.get("battery")?;
        Some(Self {
            percent: b.get("percent")?.as_f64()?.clamp(0.0, 100.0),
            status: b.get("status").and_then(Value::as_str).unwrap_or("Unknown"),
            seconds: b.get("seconds_remaining").and_then(Value::as_u64),
        })
    }

    pub fn low(&self) -> bool {
        self.percent < 20.0 && self.status == "Discharging"
    }


    /// The bar's drawn battery: blue, red only as the low warning.
    pub fn bar_color(&self) -> Color {
        if self.low() {
            red()
        } else {
            blue()
        }
    }

    /// Ajustes → Barra → Porcentaje de batería: the number beside the drawn
    /// battery, without the sign so it fits the compact bar.
    pub fn percent_text(&self) -> String {
        format!("{:.0}", self.percent)
    }

    /// That number in the theme's text color, red only as the low warning.
    pub fn text_color(&self) -> Color {
        if self.low() {
            red()
        } else {
            fg()
        }
    }

    /// The drawn battery shows a bolt only while it is actually charging, not
    /// when it is full or held under the charge limit ("Not charging").
    pub fn charging(&self) -> bool {
        self.status == "Charging"
    }

    pub fn tooltip(&self) -> String {
        use crate::i18n::{tr, with};
        let status = match self.status {
            "Charging" => tr("cargando", "charging"),
            "Discharging" => tr("descargando", "discharging"),
            "Full" => tr("llena", "full"),
            "Not charging" => tr("sin cargar", "not charging"),
            other => other,
        };
        let mut tip = format!("{} — {status}", with(tr("Batería {}%", "Battery {}%"), &self.percent.round()));
        if let Some(seconds) = self.seconds {
            let minutes = seconds / 60;
            let left = if self.status == "Charging" { tr("{} para llenarse", "{} until full") } else { tr("{} restantes", "{} left") };
            tip.push_str(&format!(" — {}", with(left, &format!("{}h {:02}m", minutes / 60, minutes % 60))));
        }
        tip
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn status_and_thresholds() {
        assert!(Battery::from_sys(&json!({})).is_none());
        assert!(Battery::from_sys(&json!({"battery":null})).is_none());
        for (status, percent, low, _icon) in [
            ("Not charging", 80, false, "󰂁"),
            ("Discharging", 15, true, "󰁻"),
            ("Discharging", 20, false, "󰁻"),
            ("Charging", 50, false, "󰢝"),
            ("Full", 100, false, "󰂄"),
        ] {
            let sys =
                json!({"battery":{"percent":percent,"status":status,"seconds_remaining":5400}});
            let b = Battery::from_sys(&sys).unwrap();
            assert_eq!(b.low(), low);
                assert!(b.tooltip().contains("1h 30m"));
        }
    }

    #[test]
    fn percentage_text_color_and_bolt() {
        let battery = |percent: f64, status: &str| {
            json!({"battery":{"percent":percent,"status":status}})
        };
        // Only the number: no sign, rounded like the tooltip.
        for (percent, text) in [(100.0, "100"), (87.0, "87"), (15.0, "15"), (0.0, "0"), (86.6, "87")] {
            let sys = battery(percent, "Discharging");
            let b = Battery::from_sys(&sys).unwrap();
            assert_eq!(b.percent_text(), text);
            assert!(b.tooltip().contains(&format!("{text}%")));
        }
        // Out of range values are clamped first.
        let sys = battery(130.0, "Full");
        assert_eq!(Battery::from_sys(&sys).unwrap().percent_text(), "100");
        // Red only while low (under 20 % and discharging), as the drawn battery.
        for (percent, status, red_text, bolt) in [
            (15.0, "Discharging", true, false),
            (19.0, "Discharging", true, false),
            (20.0, "Discharging", false, false),
            (87.0, "Discharging", false, false),
            (15.0, "Charging", false, true),
            (87.0, "Charging", false, true),
            (100.0, "Full", false, false),
            (80.0, "Not charging", false, false),
            (10.0, "Unknown", false, false),
        ] {
            let sys = battery(percent, status);
            let b = Battery::from_sys(&sys).unwrap();
            let text = if red_text { red() } else { fg() };
            assert_eq!(b.text_color(), text, "{percent} {status}");
            assert_eq!(b.charging(), bolt, "{percent} {status}");
        }
    }
}
