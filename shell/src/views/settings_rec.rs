//! Ajustes → Grabadora: what `recorder.*` keeps, and the two sounds a
//! recording takes, which the capture bar keeps in `other.*`.

use super::notch::kit as k;
use super::settings::{self as page, select_wrapped, slider_shown, Group};
use super::settings_look as look;
use super::settings_other as so;
use super::settings_p2::{self as p2, Pick};
use super::snip::{self, Device};
use super::{mic, Msg, State};
use crate::services::recorder::looks::Store;
use crate::services::recorder::matte;
use crate::services::recorder::noise::{self, Act, Model};
use crate::services::recorder::take::modes::{self, Mode};
use crate::settings::{tr, Settings, Val};
use crate::theme as t;
use crate::ui::{self, icons as ic, Align, Edges, Element, Ellipsize, FontWeight, Radius, Style};

/// Its place in `SECTIONS`.
pub const PAGE: usize = 16;
pub const ID: &str = "recorder";

/// The page's rows, in groups (`settings::groups`).
pub const GROUPS: &[Group] = &[
    (("Grabación", "Recording"), &["rec_project", "rec_countdown", "rec_controls", "rec_pressed", "rec_folder"]),
    (("Sonido", "Sound"), &["rec_system", "rec_mic", "rec_mic_device", "rec_mic_gain", "rec_level", "rec_denoise",
        "rec_denoise_model"]),
    (("Cámara", "Camera"), &["rec_camera", "rec_camera_device", "rec_camera_size", "rec_camera_fps", "rec_preview", "rec_preview_size", "rec_halo", "rec_camera_zoom", "rec_person_model"]),
    (("Zoom", "Zoom"), &["rec_zoom_auto", "rec_zoom_scale", "rec_zoom_motion", "rec_zoom_blur", "rec_zoom_mark"]),
    (("Editor", "Editor"), &["rec_look", "rec_captions_model", "rec_captions_language", "rec_captions_threads", "rec_editor_preview", "rec_keys"]),
    (("Exportar", "Export"), &["rec_format", "rec_export_copy"]),
];

const SYSTEM: &str = "other.capture_system_audio";
const MIC: &str = "other.capture_mic";
const PROJECT: &str = "recorder.project";
const HIDE: &str = "recorder.hide_controls";
const GAIN: &str = "recorder.mic.gain";
const FORMAT: &str = "recorder.export.preset";
const CAMERA: &str = "recorder.camera";
const CAMERA_DEVICE: &str = "recorder.camera_device";
const LIKE_LAST: &str = "recorder.look.keep";
const LOOK: &str = "recorder.look.default";
const ZOOM_BLUR: &str = "recorder.zoom.blur";
pub const CAMERA_SIZE: &str = "recorder.camera.size";
pub const CAMERA_FPS: &str = "recorder.camera.fps";

/// Changed in a window of its own, which has its own reset.
pub const ELSEWHERE: &str = crate::studio::keys::SETTING;

/// The keys of the rows whose control doesn't say it.
pub fn keys(id: &str) -> &'static [&'static str] {
    match id {
        "rec_project" => &[PROJECT],
        "rec_controls" => &[HIDE],
        "rec_folder" => &["recorder.folder"],
        "rec_system" => &[SYSTEM],
        "rec_mic" => &[MIC],
        "rec_mic_device" => &["recorder.mic_device"],
        "rec_mic_gain" => &[GAIN],
        "rec_denoise_model" => &[noise::SETTING],
        "rec_camera_device" => &[CAMERA_DEVICE],
        "rec_camera_size" => &[CAMERA_SIZE],
        "rec_camera_fps" => &[CAMERA_FPS],
        // Dragging it says where it is; its row gives that back too.
        "rec_preview_size" => &["recorder.camera.preview_size", "recorder.camera.preview_at"],
        "rec_format" => &[FORMAT],
        "rec_look" => &[LIKE_LAST, LOOK],
        "rec_captions_model" => &[crate::services::recorder::voice::shop::SETTING],
        "rec_captions_language" => &[super::settings_subs::LANGUAGE],
        "rec_zoom_blur" => &[ZOOM_BLUR],
        _ => &[],
    }
}

/// Only GNOME and Hyprland record for the editor, and a video that is saved as
/// it comes has none of what goes with that, as in the capture bar. Its
/// microphone is looked after all the same. The halo and the format are how a
/// recording starts when it takes them from no other.
pub fn applies(id: &str, s: &Settings) -> bool {
    let editor = cfg!(test) || crate::services::gnome::offers("grabadora.empieza");
    if matches!(id, "rec_halo" | "rec_format") && (on(s, LIKE_LAST) || !s.s(LOOK).is_empty()) {
        return false;
    }
    match id {
        "rec_project" | "rec_countdown" | "rec_level" => editor,
        "rec_controls" | "rec_pressed" | "rec_mic_device" | "rec_mic_gain" | "rec_denoise" | "rec_denoise_model" | "rec_camera" | "rec_camera_device" | "rec_camera_size" | "rec_camera_fps" | "rec_preview" | "rec_preview_size" | "rec_halo" | "rec_camera_zoom" | "rec_zoom_mark" => {
            editor && on(s, PROJECT)
        }
        _ => true,
    }
}

/// The camera there isn't, unless one is wanted: that is changed here.
pub fn missing(id: &str, st: &State) -> bool {
    let wanted = |s: &Settings| on(s, CAMERA) || !s.s(CAMERA_DEVICE).is_empty();
    match id {
        "rec_camera" | "rec_camera_device" => Device::Camera.all(st).is_empty() && !crate::settings::with(wanted),
        "rec_preview" | "rec_preview_size" => Device::Camera.all(st).is_empty(),
        // Nor until it says what it has.
        "rec_camera_size" | "rec_camera_fps" => camera_modes(st).is_empty(),
        _ => false,
    }
}

/// The row that says which camera is in view, in its page: what that one
/// offers is asked.
pub fn camera_in_view(st: &State) {
    let all = Device::Camera.all(st);
    let used = Device::Camera.current(st, &all).and_then(|i| snip::cameras().get(i).map(|d| d.path.clone()));
    if let Some(path) = used {
        p2::ask_modes(path);
    }
}

/// What the camera in use offers.
fn camera_modes(st: &State) -> Vec<Mode> {
    let all = Device::Camera.all(st);
    Device::Camera.current(st, &all).and_then(|i| snip::cameras().get(i).cloned()).map(|d| modes::modes(&d.path)).unwrap_or_default()
}

/// The same, or what is saved until it says.
fn choices(st: &State, s: &Settings) -> Vec<Mode> {
    let all = camera_modes(st);
    if all.is_empty() { vec![Mode::of(&s.s(CAMERA_SIZE), s.get(CAMERA_FPS).as_int().unwrap_or(0))] } else { all }
}

/// The one it records in: what is saved, or the closest it has.
fn camera_mode(s: &Settings, all: &[Mode]) -> Option<Mode> {
    modes::fit(all, Mode::of(&s.s(CAMERA_SIZE), s.get(CAMERA_FPS).as_int().unwrap_or(0)))
}

/// A few to pick from, each with what it says.
fn few(st: &State, key: &'static str, all: Vec<(String, bool, Val)>) -> Element<Msg> {
    let msg = |v: &Val| Msg::Setting(key, v.clone());
    if !look::on() {
        return so::pills(all.into_iter().map(|(name, on, v)| (name, on, msg(&v))).collect(), key);
    }
    let choices = all.into_iter().map(|(name, on, v)| {
        let id = format!("settings_seg_{key}_{name}");
        look::Choice::new(name, on, msg(&v), id)
    });
    look::segments(key, choices.collect(), page::row_width(st))
}

pub fn camera_size(st: &State, s: &Settings) -> Element<Msg> {
    let all = choices(st, s);
    let now = camera_mode(s, &all);
    let mut sizes: Vec<_> = all.iter().map(|m| (m.w, m.h)).collect();
    sizes.dedup();
    let of = |(w, h): (u32, u32)| (format!("{w} × {h}"), now.is_some_and(|m| (m.w, m.h) == (w, h)), Val::Str(format!("{w}x{h}")));
    few(st, CAMERA_SIZE, sizes.into_iter().map(of).collect())
}

pub fn camera_fps(st: &State, s: &Settings) -> Element<Msg> {
    let all = choices(st, s);
    let now = camera_mode(s, &all);
    let here = all.iter().filter(|m| now.is_some_and(|n| (n.w, n.h) == (m.w, m.h)));
    few(st, CAMERA_FPS, here.map(|m| (m.fps.to_string(), Some(*m) == now, Val::Int(m.fps.into()))).collect())
}

fn on(s: &Settings, key: &str) -> bool {
    s.get(key).as_bool() == Some(true)
}

/// The editor opens with it, or it is a video already.
pub fn project(st: &State, s: &Settings) -> Element<Msg> {
    let ways = [(true, tr("Abrir el editor", "Open the editor"), ic::PROJECT), (false, tr("Guardar el video", "Save the video"), ic::QUICK_VIDEO)];
    let now = on(s, PROJECT);
    if !look::on() {
        return so::pills(ways.map(|(v, name, _)| (name.to_owned(), v == now, Msg::Setting(PROJECT, Val::Bool(v)))).into(), PROJECT);
    }
    let choices = ways.map(|(v, name, icon)| look::Choice {
        icon: Some(icon),
        ..look::Choice::new(name, v == now, Msg::Setting(PROJECT, Val::Bool(v)), format!("settings_seg_{PROJECT}_{v}"))
    });
    look::segments(PROJECT, choices.into(), page::row_width(st))
}

/// What a new recording looks like: the last one that was edited, none, or
/// one of the looks the editor keeps.
pub fn starts(st: &State, s: &Settings) -> Element<Msg> {
    let named = Store::own().map(|s| s.names()).unwrap_or_default();
    let saved = s.s(LOOK);
    // One that is gone is as if none was picked, as when it starts.
    let picked = if named.contains(&saved) { saved } else { String::new() };
    let like = on(s, LIKE_LAST);
    let last = (tr("Como la última", "Same as last time").to_owned(), picked.is_empty() && like, true, String::new());
    let none = (tr("De fábrica", "Default").to_owned(), picked.is_empty() && !like, false, String::new());
    let ways = [last, none].into_iter().chain(named.into_iter().map(|n| (n.clone(), n == picked, like, n)));
    let ways = ways.map(|(text, now, like, name)| {
        let key = format!("settings_seg_{LOOK}_{like}_{name}");
        (text, now, Msg::Many(vec![Msg::Setting(LIKE_LAST, Val::Bool(like)), Msg::Setting(LOOK, Val::Str(name))]), key)
    });
    if !look::on() {
        return so::pills(ways.map(|(text, now, msg, _)| (text, now, msg)).collect(), LOOK);
    }
    look::segments(LOOK, ways.map(|(text, now, msg, key)| look::Choice::new(text, now, msg, key)).collect(), page::row_width(st))
}

/// The setting says the opposite: on, they are seen.
pub fn controls(_st: &State, s: &Settings) -> Element<Msg> {
    let hidden = on(s, HIDE);
    page::switch_with(!hidden, Msg::Setting(HIDE, Val::Bool(!hidden)), format!("settings_switch_{HIDE}"))
}

pub fn system(_st: &State, s: &Settings) -> Element<Msg> {
    page::switch(SYSTEM, on(s, SYSTEM))
}

pub fn mic_on(_st: &State, s: &Settings) -> Element<Msg> {
    page::switch(MIC, on(s, MIC))
}

/// The microphone of the system, whichever it is, or always the same one.
pub fn mic_device(st: &State, s: &Settings) -> Element<Msg> {
    let list = st.topic("audio_devices");
    if list.is_null() {
        return p2::empty(tr("Cargando…", "Loading…"));
    }
    let pick = |(name, text): (String, String), away: bool| Pick {
        icon: ic::MIC,
        text,
        away,
        key: format!("settings_rec_mic_{name}"),
        msg: Msg::Setting("recorder.mic_device", Val::Str(name)),
    };
    let saved = s.s("recorder.mic_device");
    let all = Device::Mic.all(st);
    // One that is not plugged in is still the chosen one: it is back with it.
    let away = Device::Mic.away(&all);
    let usual = (String::new(), tr("El del sistema", "System default").to_owned());
    let at = all.iter().position(|(name, _)| *name == saved).map_or(if away.is_some() { all.len() + 1 } else { 0 }, |i| i + 1);
    let picks: Vec<_> = std::iter::once(usual).chain(all).map(|d| pick(d, false)).chain(away.map(|d| pick(d, true))).collect();
    let picks = p2::picks(st, "rec_mic", &picks, Some(at));
    if !mic::here(st) {
        return picks;
    }
    ui::column(vec![picks, mic::line(mic::level(st))]).spacing(10.0)
}

pub fn camera_device(st: &State, _s: &Settings) -> Element<Msg> {
    let pick = |(name, text): (String, String), away: bool| Pick {
        icon: ic::WEBCAM,
        text,
        away,
        key: format!("settings_rec_camera_{name}"),
        msg: Msg::Setting(CAMERA_DEVICE, Val::Str(name)),
    };
    let all = Device::Camera.all(st);
    let away = Device::Camera.away(&all);
    let at = Device::Camera.current(st, &all).or(Some(all.len()));
    let picks: Vec<_> = all.into_iter().map(|d| pick(d, false)).chain(away.map(|d| pick(d, true))).collect();
    if picks.is_empty() {
        return p2::empty(tr("Sin dispositivos", "No devices"));
    }
    p2::picks(st, "rec_camera", &picks, at)
}

/// In percent: 100 is as it comes.
pub fn gain(_st: &State, s: &Settings) -> Element<Msg> {
    let v = s.get(GAIN).as_float().unwrap_or(1.0);
    slider_shown(GAIN, (v / 2.0).clamp(0.0, 1.0) as f32, format!("{:.0}%", v * 100.0), |f| {
        Msg::Setting(GAIN, Val::Float((f64::from(f.clamp(0.0, 1.0)) * 40.0).round() / 20.0))
    })
}

/// The network inside and the better ones there are. One that is not here says
/// how big it is and a press brings it; one that is can be deleted.
pub fn denoise_model(st: &State, s: &Settings) -> Element<Msg> {
    let live = Some(st.topic(noise::TOPIC)).filter(|v| !v.is_null()).cloned().unwrap_or_else(noise::topic);
    let saved = s.s(noise::SETTING);
    let all: Vec<_> = live.as_array().into_iter().flatten().filter_map(|v| Some((Model::named(v["id"].as_str()?)?, v))).collect();
    // Without its file it is the one inside.
    let now = all.iter().find(|(m, v)| m.id == saved && v["here"] == true).map_or(noise::BUILTIN, |(m, _)| m.id);
    let mut rows = vec![model(noise::BUILTIN, tr("Integrado", "Built in"), now, Vec::new(), pick(noise::BUILTIN))];
    for (m, v) in all {
        let do_it = |what| Msg::NoiseModel(m.id, what);
        let on = m.id == now;
        let ink = |c| (!on).then_some(c);
        let small = |text: String| ui::text_with(text, Ellipsize::None, false, None).valign(Align::Center).with(|s| (s.font_size, s.color) = (Some(12.0), ink(t::muted())));
        // All of the size of the button, so that they sit in one column.
        let sign = |icon| {
            let around = |s: &mut Style| (s.padding, s.radius) = (Edges::vh(4.0, 4.0), Radius::all(8.0));
            ui::row(vec![look::glyph(icon, 16.0).valign(Align::Center)]).with(around)
        };
        rows.push(if let Some(done) = v["done"].as_f64() {
            model(m.id, m.name, now, vec![small(format!("{:.0}%", done * 100.0)), sign(ic::CLOSE)], do_it(Act::Stop))
                .with(|s| s.meter = Some((done as f32, t::accent().alpha(0.35))))
                .tooltip(tr("Cancelar", "Cancel"))
                .on_release()
        } else if v["here"] == true {
            // What is deleted is not in use any more.
            let gone = std::iter::once(do_it(Act::Delete)).chain(on.then(|| pick(noise::BUILTIN))).collect();
            let delete = sign(ic::DELETE)
                .hover(Style { opacity: 0.6, ..Style::new() })
                .on_click(Msg::Many(gone))
                .on_release()
                .key(format!("settings_noise_delete_{}", m.id))
                .valign(Align::Center)
                .tooltip(tr("Borrar", "Delete"));
            model(m.id, m.name, now, vec![delete], pick(m.id))
        } else {
            model(m.id, m.name, now, vec![small(format!("{:.0} MB", m.bytes as f64 / 1e6)), sign(ic::DOWNLOAD)], do_it(Act::Get))
        });
        if let Some(e) = v["error"].as_str() {
            rows.push(p2::error_line(e).with(|s| s.padding = Edges::vh(2.0, 12.0)));
        }
    }
    p2::list(rows)
}

fn pick(id: &str) -> Msg {
    Msg::Setting(noise::SETTING, Val::Str(id.into()))
}

fn model(id: &str, name: &str, now: &str, end: Vec<Element<Msg>>, msg: Msg) -> Element<Msg> {
    let on = id == now;
    let text = ui::text_with(name, Ellipsize::End, false, None).halign(Align::Start).valign(Align::Center).expand(true).with(|s| {
        s.font_size = Some(13.0);
        s.font_weight = look::on().then_some(FontWeight::Bold);
    });
    let own = [look::glyph(ic::NOISE, 16.0).valign(Align::Center), text];
    let row = p2::item_box(own.into_iter().chain(end).collect(), on).key(format!("settings_noise_{id}"));
    if on { row } else { row.hover(Style { background: Some(t::hover()), ..Style::new() }).on_click(msg) }
}

/// In percent: 0 is none.
pub fn zoom_blur(_st: &State, s: &Settings) -> Element<Msg> {
    let v = s.get(ZOOM_BLUR).as_float().unwrap_or(0.0);
    slider_shown(ZOOM_BLUR, v.clamp(0.0, 1.0) as f32, format!("{:.0}%", v * 100.0), |f| {
        Msg::Setting(ZOOM_BLUR, Val::Float((f64::from(f.clamp(0.0, 1.0)) * 20.0).round() / 20.0))
    })
}

/// What tells who is in front of the webcam from the room: how big it is and a
/// press that brings it, how far that is, or what deletes it.
pub fn person_model(st: &State, _s: &Settings) -> Element<Msg> {
    use matte::Act;
    let live = Some(st.topic(matte::TOPIC)).filter(|v| !v.is_null()).cloned().unwrap_or_else(matte::topic);
    let small = |text: String| {
        ui::text_with(text, Ellipsize::None, false, None).valign(Align::Center).with(|s| (s.font_size, s.color) = (Some(12.0), Some(t::muted())))
    };
    // All of the size of the button.
    let sign = |icon| ui::row(vec![look::glyph(icon, 16.0).valign(Align::Center)]).with(|s| (s.padding, s.radius) = (Edges::vh(4.0, 4.0), Radius::all(8.0)));
    let row = |end: Vec<Element<Msg>>| {
        let name = ui::text_with(matte::MODEL.name, Ellipsize::End, false, None).halign(Align::Start).valign(Align::Center).expand(true).with(|s| {
            s.font_size = Some(13.0);
            s.font_weight = look::on().then_some(FontWeight::Bold);
        });
        let own = [look::glyph(ic::CAMERA_ROOM_NONE, 16.0).valign(Align::Center), name];
        p2::item_box(own.into_iter().chain(end).collect(), false).key("settings_person_model")
    };
    let press = |e: Element<Msg>, what| e.hover(Style { background: Some(t::hover()), ..Style::new() }).on_click(Msg::PersonModel(what));
    let mut rows = vec![if let Some(done) = live["done"].as_f64() {
        press(row(vec![small(format!("{:.0}%", done * 100.0)), sign(ic::CLOSE)]), Act::Stop)
            .with(|s| s.meter = Some((done as f32, t::accent().alpha(0.35))))
            .tooltip(tr("Cancelar", "Cancel"))
            .on_release()
    } else if live["here"] == true {
        let delete = sign(ic::DELETE)
            .hover(Style { opacity: 0.6, ..Style::new() })
            .on_click(Msg::PersonModel(Act::Delete))
            .on_release()
            .key("settings_person_delete")
            .valign(Align::Center)
            .tooltip(tr("Borrar", "Delete"));
        row(vec![delete])
    } else {
        press(row(vec![small(format!("{:.1} MB", matte::MODEL.bytes as f64 / 1e6)), sign(ic::DOWNLOAD)]), Act::Get)
    }];
    if let Some(e) = live["error"].as_str() {
        rows.push(p2::error_line(e).with(|s| s.padding = Edges::vh(2.0, 12.0)));
    }
    p2::list(rows)
}

/// The editor's own list, where they are changed.
pub fn shortcuts(_st: &State, _s: &Settings) -> Element<Msg> {
    let msg = Msg::Many(vec![Msg::Close(page::WINDOW), Msg::Run(vec!["rec".into(), "keys".into()])]);
    so::text_button(ic::SHORTCUTS, tr("Abrir", "Open"), msg, "settings_rec_keys")
}

/// What `recorder.export.preset` can be, its name and its width by height
/// (the first one is the screen's own).
pub const FORMATS: &[(&str, &str, &str, (f32, f32))] = &[
    ("original", "Original", "Original", (16.0, 10.0)),
    ("reels", "Reels 9:16", "Reels 9:16", (9.0, 16.0)),
    ("square", "Cuadrado", "Square", (1.0, 1.0)),
    ("feed", "Feed 4:5", "Feed 4:5", (4.0, 5.0)),
    ("youtube", "YouTube 1080p", "YouTube 1080p", (16.0, 9.0)),
    ("youtube4k", "YouTube 4K", "YouTube 4K", (16.0, 9.0)),
];

pub fn format(st: &State, s: &Settings) -> Element<Msg> {
    let saved = s.s(FORMAT);
    let now = FORMATS.iter().map(|f| f.0).find(|id| *id == saved).unwrap_or(FORMATS[0].0);
    let room = page::row_width(st);
    if !look::on() {
        let options: Vec<_> = FORMATS.iter().map(|&(id, es, en, _)| (id, es, en)).collect();
        return select_wrapped(FORMAT, now, &options, room).halign(Align::Start);
    }
    let cells = FORMATS.iter().map(|&(id, es, en, shape)| {
        let on = id == now;
        (id, tr(es, en), on, Msg::Setting(FORMAT, Val::Str(id.into())), frame(shape, on))
    });
    look::pictures_in(FORMAT, cells.collect(), if room < 420.0 { 2 } else { 3 })
}

/// The outline of a video of that shape.
fn frame((w, h): (f32, f32), on: bool) -> Element<Msg> {
    const ROOM: (f32, f32) = (64.0, 48.0);
    let by = (ROOM.0 / w).min(ROOM.1 / h);
    let ink = if on { k::on_accent() } else { k::text2() };
    let shape = ui::row(vec![]).halign(Align::Center).valign(Align::Center).with(|s| {
        s.width = Some((w * by).round());
        s.height = Some((h * by).round());
        s.radius = Radius::all(5.0);
        s.border_width = 2.0;
        s.border_color = Some(ink);
    });
    ui::row(vec![shape.expand(true)]).with(|s| {
        s.height = Some(ROOM.1);
        s.padding = Edges::ZERO;
    })
}

#[cfg(test)]
mod tests {
    use super::super::settings::{Entry, ENTRIES, SECTIONS};
    use super::super::{BarPos, ShellApp};
    use super::*;
    use crate::services::recorder::take;
    use crate::settings::{self as cfg, DEFS};
    use crate::ui::Kind;
    use serde_json::json;

    fn mine() -> impl Iterator<Item = &'static Entry> {
        ENTRIES.iter().filter(|e| e.section == PAGE)
    }

    /// Two microphones (one with two jacks) and two cameras, of lies.
    fn app() -> ShellApp {
        let mut app = ShellApp::new();
        let source = |name: &str, text: &str| json!({"name": name, "description": text, "volume": 80, "muted": false, "bluetooth": false});
        app.st.topics.insert(
            "audio_devices",
            json!({"available": true, "default_sink": "", "sinks": [], "default_source": "usb.b", "sources": [source("in.a", "Internal"), source("usb.b", "Podcast")]}),
        );
        app.st.topics.insert(noise::TOPIC, models(&[("here", json!(true))], &[]));
        let model = |id: &str, here: bool| json!({"id": id, "bytes": 1_000_000, "here": here, "done": null, "error": null});
        app.st.topics.insert("caption_models", json!([model("tiny", true), model("base", true), model("medium", false)]));
        modes::teach("/none/Webcam", "1920x1080@30 1280x720@60 1280x720@30 640x480@30");
        modes::teach("/none/Phone", "1280x720@30");
        *snip::cameras() = ["Webcam", "Phone"].map(|n| take::Device { path: format!("/none/{n}"), name: n.into() }).into();
        app
    }

    /// The two there are, neither here, with `a` and `b` to say about them.
    fn models(a: &[(&str, serde_json::Value)], b: &[(&str, serde_json::Value)]) -> serde_json::Value {
        let of = |m: &Model, more: &[(&str, serde_json::Value)]| {
            let mut v = json!({"id": m.id, "name": m.name, "bytes": m.bytes, "here": false, "done": null, "error": null});
            more.iter().for_each(|(k, x)| v[*k] = x.clone());
            v
        };
        json!([of(&noise::MODELS[0], a), of(&noise::MODELS[1], b)])
    }

    fn notch(on: bool) {
        let mut s = Settings::builtin();
        s.set_cli("notch.enabled", if on { "on" } else { "off" }).unwrap();
        cfg::install(s);
    }

    /// What pressing or sliding anything in `e` would say.
    fn says(e: &Element<Msg>, out: &mut Vec<Msg>) {
        out.extend(e.on_click.clone());
        match &e.kind {
            Kind::Slider { on_change: Some(f), .. } => out.extend([f(0.1), f(0.9)]),
            Kind::Input { on_change, .. } => out.push(on_change("/x".into())),
            Kind::Box { children, .. } | Kind::Overlay { children } => children.iter().for_each(|c| says(c, out)),
            Kind::Scroll { child, .. } => says(child, out),
            _ => {}
        }
    }

    fn writes(m: &Msg, out: &mut Vec<(&'static str, Val)>) {
        match m {
            Msg::Setting(k, v) => out.push((k, v.clone())),
            Msg::Input(k, v) => out.push((k, Val::Str(v.clone()))),
            Msg::Many(all) => all.iter().for_each(|m| writes(m, out)),
            _ => {}
        }
    }

    #[test]
    fn every_key_of_the_recorder_has_its_row() {
        assert_eq!(SECTIONS[PAGE].id, ID);
        let grouped: Vec<_> = GROUPS.iter().flat_map(|(_, ids)| *ids).copied().collect();
        assert_eq!(grouped, mine().map(|e| e.id).collect::<Vec<_>>(), "in groups, each one once");
        let mut have: Vec<_> = mine().flat_map(page::keys).collect();
        let mut want: Vec<_> = DEFS.iter().map(|d| d.key).filter(|k| k.starts_with("recorder.") && *k != ELSEWHERE).chain([SYSTEM, MIC]).collect();
        (have.sort_unstable(), want.sort_unstable());
        assert_eq!(have, want);
    }

    /// Each row changes its own setting and no other, to something it takes.
    #[test]
    fn every_row_writes_its_key() {
        for look in [true, false] {
            notch(look);
            crate::theme::in_notch_look(look, || {
                let app = app();
                for e in mine() {
                    let (mut msgs, mut wrote) = (Vec::new(), Vec::new());
                    says(&page::control(e, &app.st, &cfg::current()), &mut msgs);
                    msgs.iter().for_each(|m| writes(m, &mut wrote));
                    let keys = page::keys(e);
                    assert!(wrote.iter().all(|(k, _)| keys.contains(k)), "{}: {wrote:?}", e.id);
                    if e.id == "rec_person_model" {
                        assert!(matches!(msgs[..], [Msg::PersonModel(_)]), "{msgs:?}");
                        continue;
                    }
                    if e.id == "rec_keys" {
                        assert!(msgs.iter().any(|m| matches!(m, Msg::Many(all) if matches!(&all[..], [Msg::Close(_), Msg::Run(a)] if *a == ["rec", "keys"]))), "{msgs:?}");
                        continue;
                    }
                    let now = cfg::with(|s| s.get(keys[0]));
                    assert!(wrote.iter().any(|(_, v)| *v != now), "{} changes nothing: {wrote:?}", e.id);
                    for (k, v) in wrote {
                        let mut s = Settings::builtin();
                        s.set(k, v.clone()).unwrap_or_else(|e| panic!("{k} {v:?}: {e}"));
                        assert_eq!(s.get(k), v, "{k} as it was asked for");
                    }
                }
            });
        }
        cfg::install(Settings::builtin());
    }

    #[test]
    fn the_devices_are_the_ones_there_are() {
        notch(true);
        crate::theme::in_notch_look(true, || {
            let app = app();
            let list = |f: fn(&State, &Settings) -> Element<Msg>, set: &[(&str, &str)]| {
                let mut s = cfg::current();
                set.iter().for_each(|(k, v)| s.set_cli(k, v).unwrap());
                cfg::install(s.clone());
                let (mut msgs, mut wrote) = (Vec::new(), Vec::new());
                says(&f(&app.st, &s), &mut msgs);
                msgs.iter().for_each(|m| writes(m, &mut wrote));
                wrote.into_iter().map(|(_, v)| v.as_str().unwrap_or_default().to_owned()).collect::<Vec<_>>()
            };
            // The one in use takes no click: the rest are what can be picked.
            assert_eq!(list(mic_device, &[]).len(), 2);
            let internal = crate::services::sound::device_of("in.a").to_owned();
            assert!(!list(mic_device, &[("recorder.mic_device", &internal)]).contains(&internal));
            // One that is not plugged in stays chosen: the rest can be, the system's too.
            assert_eq!(list(mic_device, &[("recorder.mic_device", "gone")]), ["", "in.a", "usb.b"]);
            assert_eq!(list(camera_device, &[]), ["Phone"]);
            assert_eq!(list(camera_device, &[("recorder.camera_device", "Phone")]), ["Webcam"]);
            assert_eq!(list(camera_device, &[("recorder.camera_device", "gone")]), ["Webcam", "Phone"]);
            // Without one there is nothing to turn on; the halo is for the videos there are.
            let mut s = cfg::current();
            s.set_cli(LIKE_LAST, "off").unwrap();
            cfg::install(s);
            assert!(page::rows(&app.st, PAGE).contains(&"rec_camera"));
            snip::cameras().clear();
            assert!(page::rows(&app.st, PAGE).contains(&"rec_camera_device"), "the chosen one is still there to change");
            list(camera_device, &[("recorder.camera_device", "")]);
            let rows = page::rows(&app.st, PAGE);
            assert!(!rows.contains(&"rec_camera") && !rows.contains(&"rec_camera_device") && rows.contains(&"rec_halo"));
        });
        cfg::install(Settings::builtin());
    }

    #[test]
    fn a_model_is_got_then_used_then_deleted() {
        notch(true);
        crate::theme::in_notch_look(true, || {
            let mut app = app();
            let mut row = |a: &[(&str, serde_json::Value)], saved: &str| {
                app.st.topics.insert(noise::TOPIC, models(a, &[]));
                let mut s = cfg::current();
                s.set_cli(noise::SETTING, saved).unwrap();
                let (mut msgs, mut wrote) = (Vec::new(), Vec::new());
                says(&denoise_model(&app.st, &s), &mut msgs);
                msgs.iter().for_each(|m| writes(m, &mut wrote));
                let mut acts = Vec::new();
                fn all(m: &Msg, out: &mut Vec<(&'static str, Act)>) {
                    match m {
                        Msg::NoiseModel(id, what) => out.push((id, *what)),
                        Msg::Many(v) => v.iter().for_each(|m| all(m, out)),
                        _ => {}
                    }
                }
                msgs.iter().for_each(|m| all(m, &mut acts));
                (acts, wrote.into_iter().map(|(_, v)| v.as_str().unwrap_or_default().to_owned()).collect::<Vec<_>>())
            };
            let other = ("dfn3-ll", Act::Get);
            let none: Vec<String> = vec![];
            // Not here: only the one inside can be in use, whatever is saved.
            for saved in ["builtin", "dfn3", "gone"] {
                assert_eq!(row(&[], saved), (vec![("dfn3", Act::Get), other], none.clone()), "{saved}");
            }
            assert_eq!(row(&[("error", json!("no net"))], "builtin").0[0], ("dfn3", Act::Get), "again");
            assert_eq!(row(&[("done", json!(0.4))], "builtin").0, [("dfn3", Act::Stop), other]);
            assert_eq!(row(&[("here", json!(true))], "builtin"), (vec![("dfn3", Act::Delete), other], vec!["dfn3".to_owned()]));
            // In use, it can go too: the one inside takes its place.
            assert_eq!(row(&[("here", json!(true))], "dfn3"), (vec![("dfn3", Act::Delete), other], vec!["builtin".to_owned(); 2]));
        });
        cfg::install(Settings::builtin());
    }

    /// A video that is saved as it comes takes neither the camera nor a
    /// microphone of its own: their rows go, as their buttons do.
    #[test]
    fn a_plain_video_has_fewer_rows() {
        notch(true);
        let app = app();
        // How one starts on its own is not asked while it starts like another.
        assert_eq!(page::rows(&app.st, PAGE).len(), mine().count() - 2);
        let mut s = cfg::current();
        s.set_cli(LIKE_LAST, "off").unwrap();
        cfg::install(s.clone());
        assert_eq!(page::rows(&app.st, PAGE).len(), mine().count());
        s.set_cli(PROJECT, "off").unwrap();
        cfg::install(s);
        let rows = page::rows(&app.st, PAGE);
        assert_eq!(rows[..6], ["rec_project", "rec_countdown", "rec_folder", "rec_system", "rec_mic", "rec_level"]);
        assert!(!rows.iter().any(|id| id.starts_with("rec_camera") || id.starts_with("rec_mic_")), "{rows:?}");
        assert!(rows.contains(&"rec_format") && rows.contains(&"rec_zoom_scale"), "the editor's are for the ones there are");
        cfg::install(Settings::builtin());
    }

    /// Its reset takes back the sounds too, and neither the shortcuts of the
    /// editor nor the page of the captures.
    #[test]
    fn reset_gives_back_what_the_page_shows() {
        for with_notch in [true, false] {
            notch(with_notch);
            let mut s = cfg::current();
            for (k, v) in [("recorder.mic.gain", "0.5"), ("recorder.folder", "/r"), (MIC, "on"), (ELSEWHERE, "split=ctrl+k"), ("other.capture_mode", "window")] {
                s.set_cli(k, v).unwrap();
            }
            let had = s.clone();
            page::reset(ID, &mut s).unwrap();
            assert_eq!((s.get("recorder.mic.gain"), s.s("recorder.folder"), s.b(MIC)), (Val::Float(1.0), String::new(), false));
            assert_eq!((s.s(ELSEWHERE), s.s("other.capture_mode")), ("split=ctrl+k".into(), "window".into()));
            let mut s = had;
            page::reset("other", &mut s).unwrap();
            assert!(s.b(MIC) && s.s("recorder.folder") == "/r", "the other page has no row for it");
            s.reset("all").unwrap();
            assert!(!s.is_user_set(ELSEWHERE));
        }
        cfg::install(Settings::builtin());
    }

    /// The words people use, in both languages, and the page by its name.
    #[test]
    fn the_search_finds_them() {
        notch(true);
        let found = |q: &str| page::search(q).into_iter().map(|e| e.id).collect::<Vec<_>>();
        for name in ["grabadora", "recorder"] {
            let all = found(name);
            assert!(mine().all(|e| all.contains(&e.id)), "{name}: {all:?}");
        }
        for (q, id) in [
            ("reels", "rec_format"), ("9:16", "rec_format"), ("youtube 4k", "rec_format"), ("ruido", "rec_denoise"), ("noise", "rec_denoise"), ("deepfilternet", "rec_denoise_model"),
            ("saturado", "rec_mic_gain"), ("saturado", "rec_level"), ("auto level", "rec_level"), ("webcam", "rec_camera_device"), ("blur cámara", "rec_halo"), ("achicar cámara", "rec_camera_zoom"), ("zoom automatico", "rec_zoom_auto"),
            ("subtitulos", "rec_captions_model"), ("countdown", "rec_countdown"), ("plantilla", "rec_look"), ("default look", "rec_look"), ("carpeta grabación", "rec_folder"), ("atajos editor", "rec_keys"),
        ] {
            assert!(found(q).contains(&id), "{q}: {:?}", found(q));
        }
        cfg::install(Settings::builtin());
    }

    /// The gear of the capture bar ends in the page, and the capture is over.
    #[test]
    fn the_capture_bar_leads_here() {
        let mut app = app();
        let msgs = snip::update(&mut app.st, snip::Act::Settings);
        let [Msg::Close(snip::WINDOW), Msg::Run(words)] = &msgs[..] else { panic!("{msgs:?}") };
        assert_eq!(words[..], ["settings", "open", ID]);
        assert!(SECTIONS.iter().any(|s| s.id == words[2]));
    }

    /// `REC_OUT=DIR scripts/dev/cargo-prueba test … recorder_page_shots -- --ignored`
    #[test]
    #[ignore = "writes review PNGs"]
    fn recorder_page_shots() {
        use crate::theme::{scoped, ColorStyle, Theme};
        let out = std::path::PathBuf::from(std::env::var("REC_OUT").unwrap());
        for (theme, tag) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            scoped(Some((theme, ColorStyle::Aylur)));
            notch(true);
            crate::theme::in_notch_look(true, || {
                let mut app = app();
                let screen = ui::Screen { width: 1920, height: 2400 };
                (app.st.screen, app.st.pos) = (screen, BarPos::Left);
                let rows = mine().map(|e| page::setting_row(e, &app.st, &cfg::current())).collect();
                let el = ui::column(rows).spacing(8.0).halign(Align::Start).valign(Align::Start).with(|s| {
                    s.width = Some(page::row_width(&app.st) + 2.0 * k::RADIUS);
                    s.font_size = Some(k::BODY);
                    s.background = Some(k::bg());
                    s.color = Some(k::text());
                });
                ui::render_to_png(&el, 900, 1900, &out.join(format!("page-{tag}.png"))).unwrap();
            });
        }
        scoped(None);
        cfg::install(Settings::builtin());
    }
}
