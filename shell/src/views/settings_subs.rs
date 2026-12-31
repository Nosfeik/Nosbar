//! Ajustes → Grabadora → the captions: the models that listen and the
//! languages they know.

use super::settings_look as look;
use super::settings_p2::{self as p2, Pick};
use super::{Msg, State};
use crate::services::recorder::voice::{shop, shop::Act, tongues};
use crate::settings::{tr, Settings, Val};
use crate::theme as t;
use crate::ui::{self, icons as ic, Align, Edges, Element, Ellipsize, FontWeight, Radius, Style};

pub const LANGUAGE: &str = "recorder.captions.language";

/// One that is not here says how big it is and a press brings it; one that is
/// can be deleted.
pub fn models(st: &State, s: &Settings) -> Element<Msg> {
    let live = Some(st.topic(shop::TOPIC)).filter(|v| !v.is_null()).cloned().unwrap_or_else(shop::topic);
    let now = s.s(shop::SETTING);
    let mut rows = Vec::new();
    for v in live.as_array().into_iter().flatten() {
        // Of the ones the setting knows: it is also what a message carries.
        let Some(id) = ["tiny", "base", "small", "medium", "turbo"].into_iter().find(|id| v["id"] == *id) else { continue };
        let on = id == now;
        let do_it = |what| Msg::CaptionModel(id, what);
        let small = |text: String| {
            let ink = (!on).then_some(t::muted());
            ui::text_with(text, Ellipsize::None, false, None).valign(Align::Center).with(|s| (s.font_size, s.color) = (Some(12.0), ink))
        };
        // All of the size of the button, so that they sit in one column.
        let sign = |icon| {
            let around = |s: &mut Style| (s.padding, s.radius) = (Edges::vh(4.0, 4.0), Radius::all(8.0));
            ui::row(vec![look::glyph(icon, 16.0).valign(Align::Center)]).with(around)
        };
        rows.push(if let Some(done) = v["done"].as_f64() {
            model(id, on, vec![small(format!("{:.0}%", done * 100.0)), sign(ic::CLOSE)], Some(do_it(Act::Stop)))
                .with(|s| s.meter = Some((done as f32, t::accent().alpha(0.35))))
                .tooltip(tr("Cancelar", "Cancel"))
                .on_release()
        } else if v["here"] == true {
            let delete = sign(ic::DELETE)
                .hover(Style { opacity: 0.6, ..Style::new() })
                .on_click(do_it(Act::Delete))
                .on_release()
                .key(format!("settings_captions_delete_{id}"))
                .valign(Align::Center)
                .tooltip(tr("Borrar", "Delete"));
            model(id, on, vec![delete], (!on).then(|| Msg::Setting(shop::SETTING, Val::Str(id.into()))))
        } else {
            let size = v["bytes"].as_f64().unwrap_or(0.0) / 1e6;
            model(id, on, vec![small(format!("{size:.0} MB")), sign(ic::DOWNLOAD)], Some(do_it(Act::Get)))
        });
        if let Some(e) = v["error"].as_str() {
            rows.push(p2::error_line(e).with(|s| s.padding = Edges::vh(2.0, 12.0)));
        }
    }
    p2::list(rows)
}

fn model(id: &str, on: bool, end: Vec<Element<Msg>>, msg: Option<Msg>) -> Element<Msg> {
    let text = ui::text_with(shop::title(id), Ellipsize::End, false, None).halign(Align::Start).valign(Align::Center).expand(true).with(|s| {
        s.font_size = Some(13.0);
        s.font_weight = look::on().then_some(FontWeight::Bold);
    });
    let own = [look::glyph(ic::CAPTIONS_MODEL, 16.0).valign(Align::Center), text];
    let row = p2::item_box(own.into_iter().chain(end).collect(), on).key(format!("settings_captions_{id}"));
    match msg {
        Some(m) if on => row.on_click(m),
        Some(m) => row.hover(Style { background: Some(t::hover()), ..Style::new() }).on_click(m),
        None => row,
    }
}

/// Whichever they talk, or always the same one.
pub fn languages(st: &State, s: &Settings) -> Element<Msg> {
    let pick = |code: &str, text: String| Pick {
        icon: ic::CAPTIONS_LANGUAGE,
        text,
        away: false,
        key: format!("settings_captions_language_{code}"),
        msg: Msg::Setting(LANGUAGE, Val::Str(code.into())),
    };
    let auto = pick(tongues::AUTO, tr("Automático", "Automatic").to_owned());
    let all: Vec<_> = std::iter::once(auto).chain(tongues::TONGUES.iter().map(|t| pick(t.code, t.name().to_owned()))).collect();
    let now = s.s(LANGUAGE);
    let at = tongues::CODES.iter().position(|c| *c == now).unwrap_or(0);
    ui::scroll("settings_captions_languages", p2::picks(st, "captions_language", &all, Some(at))).with(|s| s.height = Some(216.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::ShellApp;
    use serde_json::json;

    fn clicks(el: &Element<Msg>, out: &mut Vec<(String, Msg)>) {
        out.extend(el.on_click.clone().map(|m| (el.key.clone().unwrap_or_default().to_string(), m)));
        match &el.kind {
            ui::Kind::Box { children, .. } | ui::Kind::Overlay { children } => children.iter().for_each(|c| clicks(c, out)),
            ui::Kind::CenterBox { start, center, end, .. } => [start, center, end].into_iter().filter_map(|e| e.as_deref()).for_each(|c| clicks(c, out)),
            ui::Kind::Scroll { child, .. } => clicks(child, out),
            _ => {}
        }
    }

    /// Bring, stop, use and delete: what each row does as it is.
    #[test]
    fn a_model_does_what_can_be_done_with_it() {
        let mut app = ShellApp::new();
        let model = |id: &str, here: bool, done: Option<f32>| json!({"id": id, "bytes": 1_000_000, "here": here, "done": done, "error": null});
        app.st.topics.insert(shop::TOPIC, json!([model("tiny", true, None), model("base", true, None), model("small", false, Some(0.4)), model("turbo", false, None), model("huge", false, None)]));
        let s = Settings::builtin();
        let mut all = Vec::new();
        clicks(&models(&app.st, &s), &mut all);
        let said: Vec<_> = all.iter().map(|(k, m)| (k.trim_start_matches("settings_captions_"), format!("{m:?}"))).collect();
        let has = |key: &str, what: &str| said.iter().any(|(k, m)| *k == key && m.contains(what));
        assert!(has("tiny", "Setting") && has("delete_tiny", "Delete") && has("delete_base", "Delete"), "{said:?}");
        assert!(!said.iter().any(|(k, _)| *k == "base" || *k == "huge"), "the one in use is already: {said:?}");
        assert!(has("small", "Stop") && has("turbo", "Get"), "{said:?}");
        let mut all = Vec::new();
        clicks(&languages(&app.st, &s), &mut all);
        assert_eq!(all.len(), tongues::TONGUES.len(), "all but the one in use");
    }
}
