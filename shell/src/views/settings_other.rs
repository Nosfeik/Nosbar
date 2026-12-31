//! Ajustes → Wallpaper and Otros (capturas, clima, reproductor,
//! portapapeles): the custom controls of those pages. The values live in
//! `crate::settings` (`wallpaper.*`, `other.*`) and reach the service
//! threads through `services::prefs`.

use std::cell::RefCell;

use super::settings_look as look;
use super::{Msg, State};
use crate::services::machine::{self, Thing};
use crate::services::prefs;
use crate::settings::{self as cfg, tr, Settings, Val};
use crate::theme as t;
use crate::ui::{self, Align, Color, Edges, Element, Ellipsize, FontWeight, Kind, Radius, Style};

/// `Msg::Input` field of the capture name format (saved once it is valid).
pub const SHOT_NAME_INPUT: &str = "settings_shot_name";

const ICON_FOLDER: &str = "\u{f024b}";
const ICON_REFRESH: &str = "\u{f0450}";
const ICON_TRASH: &str = "\u{f0a7a}";
const ICON_IMAGE: &str = "\u{f02e9}";

thread_local! {
    /// Text of the name format field while it is not a valid format.
    static SHOT_DRAFT: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn set_shot_name_draft(d: Option<String>) {
    SHOT_DRAFT.with(|s| *s.borrow_mut() = d);
}

fn shot_name_draft() -> Option<String> {
    SHOT_DRAFT.with(|s| s.borrow().clone())
}

/// The accent the bar uses: the wallpaper's when Ajustes → Wallpaper →
/// Acento del wallpaper is on and it is known, else Barra → Acento. With
/// the Midnight style the bar's own accent always wins.
pub fn effective_accent(s: &Settings, st: &State) -> String {
    let midnight = s.style() == crate::theme::ColorStyle::Midnight;
    if !midnight && s.get("wallpaper.accent").as_bool() == Some(true) {
        if let Some(a) = st.topic("wallpaper_accent")["accent"].as_str() {
            if cfg::ACCENTS.contains(&a) {
                return a.to_string();
            }
        }
    }
    s.accent()
}

// ---------------------------------------------------------------- pieces

fn label(s: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text(s).halign(Align::Start).with(|st| st.font_size = Some(look::size(size)))
}

fn muted(s: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text_with(s, Ellipsize::End, false, None)
        .halign(Align::Start)
        .with(|st| {
            st.font_size = Some(look::size(size));
            st.color = Some(t::muted());
        })
}

fn glyph(s: &str, size: f32) -> Element<Msg> {
    if look::on() {
        return look::glyph(s, size);
    }
    ui::text(s).with(|st| st.font_size = Some(size))
}

fn button(child: Element<Msg>, msg: Msg, key: String) -> Element<Msg> {
    let (normal, hover, pressed) = t::button(false, 10.0);
    ui::row(vec![child.expand(true)])
        .style(normal)
        .hover(hover)
        .pressed(pressed)
        .on_click(msg)
        .key(key)
}

pub(super) fn text_button(icon: &str, text: &str, msg: Msg, key: &str) -> Element<Msg> {
    if look::on() {
        return look::button(Some(icon), text, msg, key.into(), false).halign(Align::End);
    }
    button(
        ui::row(vec![glyph(icon, 15.0), label(text, 13.0)])
            .spacing(8.0)
            .with(|s| s.padding = Edges::vh(7.0, 12.0)),
        msg,
        key.into(),
    )
    .halign(Align::End)
    .valign(Align::Center)
}

fn run(words: &[&str]) -> Msg {
    Msg::Run(words.iter().map(|w| w.to_string()).collect())
}

/// Pill of buttons for any value (the shared `select` takes Choice keys).
pub(super) fn pills(items: Vec<(String, bool, Msg)>, key: &str) -> Element<Msg> {
    if look::on() {
        let choices = items.into_iter().enumerate().map(|(i, (text, on, msg))| look::Choice::new(text, on, msg, format!("settings_pill_{key}_{i}")));
        return look::segments(&format!("pill_{key}"), choices.collect(), f32::MAX);
    }
    let buttons = items
        .into_iter()
        .enumerate()
        .map(|(i, (text, selected, msg))| {
            let b = ui::row(vec![ui::text(text).with(|s| s.font_size = Some(13.0)).expand(true)])
                .with(|s| {
                    s.padding = Edges::vh(6.0, 12.0);
                    s.radius = Radius::all(9.0);
                    if selected {
                        s.background = Some(t::accent());
                        s.color = Some(t::accent_fg());
                        s.font_weight = Some(FontWeight::Bold);
                    }
                })
                .key(format!("settings_pill_{key}_{i}"));
            if selected {
                b
            } else {
                b.hover(Style { background: Some(t::hover()), ..Style::new() }).on_click(msg)
            }
        })
        .collect();
    ui::row(buttons)
        .spacing(2.0)
        .with(|s| {
            s.padding = Edges::all(3.0);
            s.radius = Radius::all(12.0);
            s.background = Some(t::fg().transparentize(0.94));
        })
        .halign(Align::End)
        .valign(Align::Center)
        .nav(ui::Nav::Pick)
}

fn field(key: &'static str, value: &str, placeholder: &str, width: f32, mono: bool) -> Element<Msg> {
    let mut input = ui::input(key, value, placeholder, move |v| Msg::Input(key, v), None)
        .style(super::settings::field_style(super::settings::card_color()))
        .with(|s| {
            s.padding = Edges::vh(7.0, 11.0);
            s.width = Some(width);
            if mono {
                s.font = Some(ui::Font::Mono);
            }
        })
        .valign(Align::Center);
    if let Kind::Input { autofocus, .. } = &mut input.kind {
        *autofocus = false;
    }
    super::settings::placeheld(input)
}

fn text_of(s: &Settings, key: &str) -> String {
    s.get(key).as_str().unwrap_or("").to_owned()
}

// ---------------------------------------------------------------- wallpaper

const THUMB_W: f32 = 132.0;
const WALL_COLUMNS: usize = 4;

/// Thumbnails of the folder; a click sets the wallpaper.
pub fn wallpaper_grid(st: &State, _s: &Settings) -> Element<Msg> {
    let data = st.topic("wallpapers");
    let items: Vec<&serde_json::Value> = data["rows"]
        .as_array()
        .map(|rows| rows.iter().filter_map(|r| r.as_array()).flatten().collect())
        .unwrap_or_default();
    let dir = data["dir"].as_str().unwrap_or("").to_string();
    let thumb_w = if look::on() { look::cell(super::settings::row_width(st), WALL_COLUMNS, 6.0) } else { THUMB_W };
    let cells: Vec<Element<Msg>> = items
        .iter()
        .map(|w| {
            let thumb = w["thumb"].as_str().unwrap_or("");
            let active = w["active"].as_bool() == Some(true);
            let index = w["index"].as_i64().unwrap_or(-1);
            let img = if thumb.is_empty() {
                ui::row(vec![glyph(ICON_IMAGE, 22.0).expand(true)])
            } else {
                ui::image(thumb, true)
            }
            .with(|s| {
                s.width = Some(thumb_w);
                s.height = Some(thumb_w * 9.0 / 16.0);
                s.radius = Radius::all(9.0);
                s.background = Some(t::fg().transparentize(0.92));
            });
            ui::row(vec![img])
                .with(|s| {
                    s.padding = Edges::all(3.0);
                    s.radius = Radius::all(12.0);
                    s.border_width = 2.0;
                    s.border_color = Some(if active { t::accent() } else { Color::TRANSPARENT });
                })
                .hover(Style { border_color: Some(t::fg().transparentize(0.6)), ..Style::new() })
                .on_click(run(&["wallpaper", "set", &index.to_string()]))
                .key(format!("settings_wall_{index}"))
                .tooltip(w["name"].as_str().unwrap_or("").to_string())
                .nav(ui::Nav::Picture)
        })
        .collect();
    let mut rows: Vec<Element<Msg>> = Vec::new();
    let mut it = cells.into_iter().peekable();
    while it.peek().is_some() {
        rows.push(ui::row(it.by_ref().take(WALL_COLUMNS).collect()).spacing(6.0));
    }
    let in_use = items.iter().find(|w| w["active"] == true).and_then(|w| w["index"].as_i64()).unwrap_or(-1);
    let nav = ui::Nav::Grid(format!("settings_wall_{in_use}").into());
    let mut rows = vec![ui::column(rows).spacing(6.0).nav(nav)];
    let note = if data.is_null() {
        Some(tr("Buscando fondos…", "Looking for wallpapers…").to_string())
    } else if items.is_empty() {
        Some(format!(
            "{} {dir}",
            tr("No hay imágenes .jpg o .png en", "No .jpg or .png images in")
        ))
    } else {
        None
    };
    if let Some(n) = note {
        rows.push(muted(n, 12.0));
    }
    let rescan = text_button(ICON_REFRESH, tr("Volver a leer la carpeta", "Rescan the folder"), run(&["wallpaper", "list"]), "settings_wall_rescan")
        .halign(Align::Start);
    rows.push(rescan);
    ui::column(rows).spacing(6.0)
}

/// Minutes between wallpapers, as presets.
pub const INTERVALS: &[(i64, &str, &str)] = &[
    (5, "5 min", "5 min"),
    (15, "15 min", "15 min"),
    (30, "30 min", "30 min"),
    (60, "1 h", "1 h"),
    (180, "3 h", "3 h"),
    (1440, "1 día", "1 day"),
];

pub fn wallpaper_interval(_st: &State, s: &Settings) -> Element<Msg> {
    let cur = s.get("wallpaper.interval").as_int().unwrap_or(prefs::WALL_INTERVAL);
    let items = INTERVALS
        .iter()
        .map(|(m, es, en)| (tr(es, en).to_string(), *m == cur, Msg::Setting("wallpaper.interval", Val::Int(*m))))
        .collect();
    pills(items, "wall_interval")
}

/// Swatch and name of the accent taken from the wallpaper, next to its switch.
pub fn wallpaper_accent(st: &State, s: &Settings) -> Element<Msg> {
    let on = s.get("wallpaper.accent").as_bool() == Some(true);
    let sw = super::settings::switch("wallpaper.accent", on);
    let a = &st.topic("wallpaper_accent");
    let (Some(name), true) = (a["accent"].as_str(), on) else {
        return sw;
    };
    let color = a["color"].as_str().unwrap_or("");
    let dot = |c: Color| {
        ui::row(vec![]).with(|s| {
            s.width = Some(16.0);
            s.height = Some(16.0);
            s.radius = Radius::all(8.0);
            s.background = Some(c);
        })
    };
    let raw = u32::from_str_radix(color.trim_start_matches('#'), 16).ok().map(Color::hex);
    let mut parts = Vec::new();
    if let Some(c) = raw {
        parts.push(dot(c).tooltip(format!("{} {color}", tr("Color dominante", "Dominant color"))));
    }
    parts.push(label("→", 12.0).with(|s| s.color = Some(t::muted())));
    parts.push(dot(t::accent_color(name)));
    ui::row(vec![ui::row(parts).spacing(6.0).valign(Align::Center), sw])
        .spacing(14.0)
        .halign(Align::End)
        .valign(Align::Center)
}

// ---------------------------------------------------------------- capturas

pub fn shot_folder(_st: &State, s: &Settings) -> Element<Msg> {
    let placeholder = crate::services::screenshot::tilde(
        &crate::services::screenshot::default_dir(),
        &crate::services::util::home(),
    );
    let value = text_of(s, "other.screenshot_folder");
    let dir = prefs::folder(&value).unwrap_or_else(crate::services::screenshot::default_dir);
    ui::row(vec![
        field("other.screenshot_folder", &value, &placeholder, 220.0, false),
        open_folder_button(&dir),
    ])
    .spacing(8.0)
    .halign(Align::End)
    .valign(Align::Center)
}

/// Where the recorder leaves its projects.
pub fn rec_folder(_st: &State, s: &Settings) -> Element<Msg> {
    let value = text_of(s, "recorder.folder");
    use crate::services::{recorder::take, screenshot::record};
    // A video that is saved as it comes goes next to the others.
    let project = s.get("recorder.project").as_bool() != Some(false);
    let (dir, default) = if project { (take::folder(), take::default_folder()) } else { (take::quick_folder(), record::video_dir()) };
    let placeholder = crate::services::screenshot::tilde(&default, &crate::services::util::home());
    ui::row(vec![field("recorder.folder", &value, &placeholder, 220.0, false), open_folder_button(&dir)])
        .spacing(8.0)
        .halign(Align::End)
        .valign(Align::Center)
}

// ------------------------------------------------------------ notch pages

pub fn notes_folder(_st: &State, s: &Settings) -> Element<Msg> {
    let default = crate::services::notes::default_folder();
    let placeholder = crate::services::screenshot::tilde(&default, &crate::services::util::home());
    let value = text_of(s, "notes.folder");
    let dir = prefs::folder(&value).unwrap_or(default);
    ui::row(vec![field("notes.folder", &value, &placeholder, 220.0, false), open_folder_button(&dir)])
        .spacing(8.0)
        .halign(Align::End)
        .valign(Align::Center)
}

/// Empty: `$TERMINAL`, or the first one installed.
pub fn terminal(_st: &State, s: &Settings) -> Element<Msg> {
    let found = crate::services::terminal::found();
    field("other.terminal", &text_of(s, "other.terminal"), &found, 220.0, false)
}

/// Name presets (strftime, no extension); each one shows itself.
pub const SHOT_NAME_PRESETS: &[&str] =
    &[prefs::SHOT_NAME, "Captura_%Y-%m-%d_%H-%M-%S", "%Y%m%d_%H%M%S", "%Y-%m-%d %H.%M.%S"];

/// Room next to the 300 px name field for its preview: the default file
/// name (Screenshot_2026-12-17_16-22-15.png at 13 px) on a line of its
/// own. With less the preview goes under the field instead of breaking
/// the name letter by letter.
const PREVIEW_ROOM: f32 = 250.0;

pub fn shot_name(st: &State, s: &Settings) -> Element<Msg> {
    let now = super::settings::sample_time();
    let current = text_of(s, "other.screenshot_name");
    let presets = SHOT_NAME_PRESETS
        .iter()
        .map(|fmt| {
            let selected = *fmt == current;
            let name = format!("{}.png", crate::services::screenshot::file_base(fmt, &now));
            let content = ui::text_with(name, Ellipsize::End, false, None).with(|s| {
                s.font_size = Some(12.0);
                s.font_weight = Some(FontWeight::Bold);
                s.padding = Edges::vh(8.0, 6.0);
            });
            let b = button(content, Msg::Input(SHOT_NAME_INPUT, (*fmt).into()), format!("settings_shot_{fmt}")).nav(ui::Nav::Picture);
            if selected && look::on() {
                look::chosen(b)
            } else if selected {
                b.with(|s| {
                    s.shadows.push(ui::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 2.0, color: t::accent(), inset: true })
                })
            } else {
                b
            }
        })
        .collect();
    let draft = shot_name_draft();
    let value = draft.clone().unwrap_or_else(|| current.clone());
    let preview = if draft.is_none() || cfg::clock_format_valid(&value) {
        // Wraps instead of running past the card.
        ui::text_with(
            format!("{}.png", crate::services::screenshot::file_base(&value, &now)),
            Ellipsize::None,
            true,
            None,
        )
        .with(|s| s.font_size = Some(13.0))
        .expand(true)
    } else {
        ui::text(tr("Formato inválido", "Invalid format")).with(|s| {
            s.font_size = Some(13.0);
            s.color = Some(t::red());
        })
    };
    let input = field(SHOT_NAME_INPUT, &value, prefs::SHOT_NAME, 300.0, true);
    let name = if super::settings::row_width(st) - 300.0 - 14.0 >= PREVIEW_ROOM {
        ui::row(vec![input, preview.valign(Align::Center).halign(Align::Start)]).spacing(14.0)
    } else {
        ui::column(vec![input.halign(Align::Start), preview.expand(false).halign(Align::Start)]).spacing(8.0)
    };
    ui::column(vec![preset_grid(presets), name]).spacing(10.0)
}

/// Two equal columns (file names are long for four in a row).
fn preset_grid(cells: Vec<Element<Msg>>) -> Element<Msg> {
    let mut rows = Vec::new();
    let mut it = cells.into_iter().peekable();
    while it.peek().is_some() {
        let row: Vec<_> = it.by_ref().take(2).map(|c| c.expand(true)).collect();
        rows.push(ui::row(row).spacing(6.0).homogeneous(true));
    }
    ui::column(rows).spacing(6.0)
}

/// `Msg::Input(SHOT_NAME_INPUT, text)`: Some(value to save) once valid,
/// else the draft is kept and the field shows the error.
pub fn shot_name_input(text: String) -> Option<Val> {
    if cfg::clock_format_valid(&text) {
        set_shot_name_draft(None);
        Some(Val::Str(text))
    } else {
        set_shot_name_draft(Some(text));
        None
    }
}

// ---------------------------------------------------------------- clima

pub fn weather_city(st: &State, s: &Settings) -> Element<Msg> {
    let city = text_of(s, "other.weather_city");
    let w = st.topic("weather");
    let status = if w["error"] == "not_found" && w["query"].as_str() == Some(city.trim()) {
        ui::text(crate::i18n::with(tr("No encontré «{}»", "Couldn't find “{}”"), &city.trim()))
            .with(|s| {
                s.font_size = Some(12.0);
                s.color = Some(t::red());
            })
            .halign(Align::Start)
    } else if let (Some(name), Some(temp)) = (w["city"].as_str().map(crate::services::weather::city_name), w["temp"].as_i64()) {
        let region = w["region"].as_str().unwrap_or("");
        let place = if region.is_empty() { name.to_string() } else { format!("{name}, {region}") };
        muted(format!("{place} · {temp}°"), 12.0)
    } else {
        muted(if machine::lacks(Thing::Curl) { tr("Falta curl", "curl is missing") } else { tr("Buscando…", "Looking it up…") }, 12.0)
    };
    // Nor one of its own to look for: only the field.
    let nowhere = city.trim().is_empty() && crate::services::weather::home_name().is_empty();
    let status = (!nowhere).then_some(status);
    let field = field("other.weather_city", &city, crate::services::weather::city_name(crate::services::weather::home_name()), 260.0, false).halign(Align::End);
    ui::column(std::iter::once(field).chain(status.map(|s| s.halign(Align::End))).collect())
        .spacing(4.0)
        .halign(Align::End)
        .valign(Align::Center)
}

// ---------------------------------------------------------------- reproductor

thread_local! {
    /// Every choice since the bar started: a closed player that was picked
    /// would leave the list with the next click, with no way back.
    static CHOSEN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Known players: running ones (the `media` topic) plus the current choice.
fn player_names(st: &State, current: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if let Some(list) = st.topic("media")["players"].as_array() {
        for p in list {
            if let Some(n) = p["name"].as_str().filter(|n| !n.is_empty()) {
                names.push(n.to_string());
            }
        }
    }
    CHOSEN.with_borrow_mut(|chosen| {
        if !current.is_empty() && !chosen.iter().any(|c| c == current) {
            chosen.push(current.to_string());
        }
        names.extend(chosen.iter().cloned());
    });
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.to_lowercase()));
    names
}

fn player_label(name: &str) -> String {
    match name {
        "spotify" => "Spotify".into(),
        "firefox" => "Firefox".into(),
        "chromium" => "Chromium".into(),
        "mpv" => "mpv".into(),
        "vlc" => "VLC".into(),
        other => {
            let mut c = other.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        }
    }
}

pub fn player(st: &State, s: &Settings) -> Element<Msg> {
    let current = text_of(s, "other.player");
    let mut items = vec![(
        tr("Automático", "Automatic").to_string(),
        current.is_empty(),
        Msg::Setting("other.player", Val::Str(String::new())),
    )];
    for n in player_names(st, &current) {
        let selected = n.eq_ignore_ascii_case(&current);
        items.push((player_label(&n), selected, Msg::Setting("other.player", Val::Str(n))));
    }
    pills(items, "player")
}

// ---------------------------------------------------------------- portapapeles

pub fn clipboard(st: &State, _s: &Settings) -> Element<Msg> {
    let n = st.topic("clipboard")["items"].as_array().map_or(0, Vec::len);
    let count = muted(
        match n {
            0 => tr("Vacío", "Empty").to_string(),
            1 => tr("1 elemento", "1 item").to_string(),
            n => format!("{n} {}", tr("elementos", "items")),
        },
        12.0,
    );
    ui::row(vec![
        count.valign(Align::Center),
        text_button(ICON_TRASH, tr("Borrar historial", "Clear history"), run(&["clipboard", "clear"]), "settings_clip_clear").on_release()
            .tooltip(tr("Los textos fijados se quedan", "Pinned texts stay")),
    ])
    .spacing(12.0)
    .halign(Align::End)
    .valign(Align::Center)
}

/// Opens a folder in the file manager.
fn open_folder_button(path: &std::path::Path) -> Element<Msg> {
    let quoted = format!("'{}'", path.display().to_string().replace('\'', "'\\''"));
    text_button(
        ICON_FOLDER,
        tr("Abrir", "Open"),
        // It is made with the first note or screenshot.
        Msg::Spawn(format!("mkdir -p {quoted} && xdg-open {quoted}")),
        &format!("settings_open_{}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_shot_name_fits_its_preview_room() {
        let now = chrono::Local::now();
        let name = format!("{}.png", crate::services::screenshot::file_base(prefs::SHOT_NAME, &now));
        let el: Element<Msg> = ui::row(vec![ui::text(name).with(|s| s.font_size = Some(13.0))])
            .key("name")
            .with(|s| s.font_size = Some(t::FONT_SIZE))
            .halign(Align::Start)
            .valign(Align::Start);
        let w = ui::locate(&el, 4000.0, 100.0, "name").unwrap().2;
        assert!(w <= PREVIEW_ROOM, "{w} px");
    }

    /// Next to the field on a wide monitor; under it on a turned one, where
    /// beside it the name broke letter by letter.
    #[test]
    fn shot_name_preview_goes_under_the_field_when_narrow() {
        let mut app = super::super::ShellApp::new();
        let s = Settings::builtin();
        let mut probe = crate::ui::probe::Probe::new();
        for (width, beside) in [(1920, true), (1024, true), (768, false), (615, false)] {
            app.st.screen = crate::ui::Screen { width, height: 1024 };
            let card = super::super::settings::row_width(&app.st);
            let el = ui::column(vec![shot_name(&app.st, &s)])
                .with(|s| {
                    s.width = Some(card);
                    s.font_size = Some(t::FONT_SIZE);
                })
                .halign(Align::Start)
                .valign(Align::Start);
            let inks = probe.ink(&el, card, 2000.0);
            let preview = inks.iter().rfind(|i| i.what.contains(".png")).expect("preview").rect;
            // The field is 300 px wide, 14 px before the preview.
            if beside {
                assert!(preview.0 >= 314.0, "{width}: {preview:?}");
            } else {
                assert!(preview.0 < 1.0 && preview.0 + preview.2 <= card + 0.5, "{width}: {preview:?} in {card}");
            }
        }
    }

    #[test]
    fn player_list_has_the_running_ones_and_the_current_once() {
        let mut st = super::super::ShellApp::new().st;
        st.topics.insert(
            "media",
            serde_json::json!({"players": [{"name": "firefox"}, {"name": "Spotify"}, {"name": ""}]}),
        );
        assert!(player_names(&super::super::ShellApp::new().st, "").is_empty(), "nobody's");
        assert_eq!(player_names(&st, "mpv"), vec!["firefox", "Spotify", "mpv"]);
        assert_eq!(player_names(&st, ""), vec!["firefox", "Spotify", "mpv"]);
        assert_eq!(player_label("spotify"), "Spotify");
        assert_eq!(player_label("strawberry"), "Strawberry");
    }

    #[test]
    fn wallpaper_accent_overrides_only_when_on() {
        let mut st = super::super::ShellApp::new().st;
        let mut s = Settings::builtin();
        s.set_cli("bar.accent", "blue").unwrap();
        assert_eq!(effective_accent(&s, &st), "blue");
        st.topics.insert("wallpaper_accent", serde_json::json!({"accent": "teal"}));
        assert_eq!(effective_accent(&s, &st), "blue");
        s.set_cli("wallpaper.accent", "on").unwrap();
        assert_eq!(effective_accent(&s, &st), "teal");
        st.topics.insert("wallpaper_accent", serde_json::json!({"accent": "nope"}));
        assert_eq!(effective_accent(&s, &st), "blue");
    }

    /// Offscreen PNGs of the Wallpaper and Otros pages:
    /// `NOSBAR_SHOTS=DIR scripts/dev/cargo-prueba test --release --lib render_other_pngs -- --ignored`.
    /// Changes the global theme: run alone.
    #[test]
    #[ignore = "writes review PNGs"]
    fn render_other_pngs() {
        use super::super::settings::{view, SECTIONS, SECTION_KEY};
        use crate::ui::Screen;
        use serde_json::json;
        let out = std::path::PathBuf::from(std::env::var("NOSBAR_SHOTS").unwrap_or_else(|_| {
            concat!(env!("CARGO_MANIFEST_DIR"), "/target/settings-shots").into()
        }));
        std::fs::create_dir_all(&out).unwrap();
        let mut app = super::super::ShellApp::new();
        app.st.screen = Screen { width: 1200, height: 760 };
        // Thumbnails: flat colors.
        let colors = [[40u8, 90, 160], [200, 120, 40], [30, 160, 140], [120, 60, 170], [60, 60, 60], [180, 50, 80]];
        let items: Vec<_> = colors
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let path = out.join(format!("thumb-{i}.png"));
                image::RgbImage::from_pixel(96, 54, image::Rgb(*c)).save(&path).unwrap();
                json!({"index": i, "name": format!("wall-{i}.jpg"), "thumb": path, "active": i == 2})
            })
            .collect();
        let rows: Vec<_> = items.chunks(3).map(|c| json!(c)).collect();
        app.st.topics.insert("wallpapers", json!({"dir": "/home/u/.config/wallpapers", "count": 6, "rows": rows}));
        app.st.topics.insert("wallpaper_accent", json!({"accent": "teal", "color": "#2aa198"}));
        app.st.topics.insert("weather", json!({"city": "Córdoba", "region": "Provincia de Córdoba, Argentina", "temp": 24, "feels_like": 23}));
        app.st.topics.insert("media", json!({"players": [{"name": "firefox"}, {"name": "mpv"}]}));
        app.st.topics.insert("clipboard", json!({"items": [1, 2, 3, 4, 5]}));
        let mut s = Settings::builtin();
        s.set_cli("other.weather_city", "Córdoba").unwrap();
        s.set_cli("wallpaper.rotate", "on").unwrap();
        s.set_cli("wallpaper.accent", "on").unwrap();
        cfg::install(s);
        for theme in [crate::theme::Theme::Dark, crate::theme::Theme::Light] {
            crate::theme::set(theme);
            for id in ["wallpaper", "other"] {
                let i = SECTIONS.iter().position(|sec| sec.id == id).unwrap();
                app.st.ui.insert(SECTION_KEY, i as i64);
                let path = out.join(format!("{}-{id}.png", theme.as_str()));
                crate::ui::render_to_png(&view(&app.st), 1200, 760, &path).unwrap();
            }
            // The rows below the fold, through the search.
            for q in ["reproductor", "historial", "rotar", "acento wallpaper"] {
                super::super::settings::set_query(q.into());
                let path = out.join(format!("{}-search-{}.png", theme.as_str(), q.replace(' ', "_")));
                crate::ui::render_to_png(&view(&app.st), 1200, 760, &path).unwrap();
            }
            super::super::settings::set_query(String::new());
        }
        crate::theme::set(crate::theme::Theme::Dark);
        cfg::install(Settings::builtin());
    }

    #[test]
    fn name_format_drafts() {
        assert_eq!(shot_name_input("%Y".into()), Some(Val::Str("%Y".into())));
        assert_eq!(shot_name_draft(), None);
        assert_eq!(shot_name_input("%Q".into()), None);
        assert_eq!(shot_name_draft().as_deref(), Some("%Q"));
        assert_eq!(shot_name_input("Shot_%s".into()), Some(Val::Str("Shot_%s".into())));
        assert_eq!(shot_name_draft(), None);
    }
}
