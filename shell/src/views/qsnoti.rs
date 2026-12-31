//! Neutral quick controls and shared Phosphor glyphs.
use super::{Msg, State};
use crate::settings::tr;
use crate::theme::{self, bg, fg};
use crate::ui::{self, Align, Direction, Edges, Element, Ellipsize, FontWeight, Radius, Style};

// Verified against the installed Phosphor-Bold GSUB ligatures.
pub(super) const BELL: &str = "\u{e0ce}";
const BELL_SLASH: &str = "\u{e0d4}";
const WIFI: &str = "\u{e4ea}";
const WIFI_X: &str = "\u{e4f4}";
const WIFI_SLASH: &str = "\u{e4f2}";
const NETWORK: &str = "\u{edde}"; // network-bold (Ethernet)
const MIC: &str = "\u{e326}";
const MIC_SLASH: &str = "\u{e328}";
const MOON: &str = "\u{e330}";
const SUN: &str = "\u{e472}";
const SPEAKER: &str = "\u{e44a}";
const SPEAKER_X: &str = "\u{e45c}";
const TRASH: &str = "\u{e4a6}";
const GEAR: &str = "\u{e270}";
const CARET_RIGHT: &str = "\u{e13a}";
pub(super) const X: &str = "\u{e4f6}";

pub(super) fn ph(t: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text(t).with(|s| {
        s.font_size = Some(size * 1.05);
        s.font = Some(ui::Font::Icons);
        s.font_weight = Some(FontWeight::Normal);
    })
}

pub(super) fn label(t: impl Into<String>, size: f32) -> Element<Msg> {
    ui::text_with(t, Ellipsize::End, false, None)
        .halign(Align::Start)
        .with(|s| s.font_size = Some(size))
}

pub(super) fn run(args: &[&str]) -> Msg {
    Msg::Run(args.iter().map(|s| (*s).into()).collect())
}

/// Fill of an active control: neutral (the foreground) with Aylur's
/// colors, the accent with Midnight's.
fn on_fill() -> crate::ui::Color {
    if theme::midnight() {
        theme::accent()
    } else {
        fg()
    }
}

pub(super) fn button(child: Element<Msg>, primary: bool, radius: f32, msg: Msg) -> Element<Msg> {
    ui::row(vec![child])
        .with(|s| {
            s.background = Some(if primary { on_fill() } else { theme::widget_bg() });
            s.color = Some(if primary { bg() } else { fg() });
            s.radius = Radius::all(radius);
        })
        .hover(Style {
            background: Some(if primary {
                on_fill().transparentize(0.12)
            } else {
                theme::hover()
            }),
            ..Style::new()
        })
        .pressed(Style {
            background: Some(if primary {
                on_fill().transparentize(0.22)
            } else {
                fg().transparentize(0.76)
            }),
            ..Style::new()
        })
        .on_click(msg)
}

fn tile(
    key: &'static str,
    name: &str,
    state: &str,
    glyph: &str,
    on: bool,
    msg: Msg,
) -> Element<Msg> {
    let content = ui::row(vec![
        ph(glyph, 20.0),
        ui::column(vec![
            label(name, 13.0).with(|s| s.font_weight = Some(FontWeight::Bold)),
            // Opacity, not alpha: the light theme darkens any translucent
            // color but the plain background's, unreadable on a filled tile.
            label(state, 11.0).with(|s| {
                s.color = Some(if on { bg() } else { fg() });
                // Midnight's teal takes more: 4.5:1 on it.
                s.opacity = if on { 0.82 } else { 0.68 };
            }),
        ])
        .spacing(2.0)
        .expand(true)
        .valign(Align::Center),
    ])
    .spacing(10.0);
    button(content, on, 16.0, msg).key(key).with(|s| {
        s.height = Some(62.0);
        s.padding = Edges::vh(0.0, 14.0);
    })
}

fn slider_row(topic: &'static str, level: f64, glyph: &str) -> Element<Msg> {
    // A key or another app moves it: the fill glides. Dragged: it follows.
    let glide = format!("quicksettings/{topic}");
    let shown = ui::tween::value(&glide, (level / 100.0).clamp(0.0, 1.0) as f32, ui::tween::DEFAULT_MS);
    ui::row(vec![
        ph(glyph, 20.0),
        ui::slider(
            shown,
            Direction::Row,
            if theme::midnight() { theme::button_bg() } else { fg().transparentize(0.90) },
            on_fill(),
            8.0,
            move |v| {
                ui::tween::touch(&glide);
                run(&[topic, "set", &format!("{:.0}", v.clamp(0.0, 1.0) * 100.0)])
            },
        )
        .key(topic)
        .expand(true)
        .valign(Align::Center),
        label(format!("{level:.0}%"), 13.0)
            .halign(Align::End)
            .with(|s| {
                s.width = Some(40.0);
                s.color = Some(fg().transparentize(0.2));
            }),
    ])
    .spacing(12.0)
    .with(|s| s.height = Some(24.0))
}

/// Center cards; an app with more than three notifications becomes one
/// group (its latest card plus a header that expands the rest).
fn center_items(st: &State, list: &[serde_json::Value]) -> Vec<Element<Msg>> {
    use crate::services::notify_policy::{group, group_id, Item, GROUP_OVER};
    let hovered = st.ui("quicksettings_hover");
    // Named: a new card fades in and the others move down to make room
    // (FLIP); a dismissed one fades out and the rest move up.
    let card = |n: &serde_json::Value| {
        super::notification::card(n, false, n["id"].as_i64() == Some(hovered)).transition(format!("qs-note-{}", n["id"]))
    };
    // The history grows at the end; the center shows the newest on top.
    let refs: Vec<&serde_json::Value> = list.iter().rev().collect();
    // Ajustes → Notificaciones → «Agrupar» (off: one card each, as before).
    let on = crate::settings::with(|s| s.get("notifications.group").as_bool().unwrap_or(false));
    group(&refs, if on { GROUP_OVER } else { usize::MAX })
        .into_iter()
        .map(|item| match item {
            Item::One(n) => card(n),
            Item::Group { app, items } => {
                let gid = group_id(&app);
                let open = st.ui("quicksettings_group") == gid;
                let toggle = button(
                    ui::row(vec![
                        label(app.clone(), 12.0).with(|s| s.font_weight = Some(FontWeight::Bold)),
                        label(items.len().to_string(), 11.0).with(|s| {
                            s.padding = Edges::vh(1.0, 7.0);
                            s.radius = Radius::all(8.0);
                            s.background = Some(fg().transparentize(0.88));
                        }),
                        ui::spacer(),
                        label(
                            if open {
                                crate::settings::tr("Agrupar", "Collapse")
                            } else {
                                crate::settings::tr("Ver todas", "Show all")
                            },
                            11.0,
                        ),
                    ])
                    .spacing(8.0)
                    .with(|s| s.padding = Edges::vh(5.0, 10.0))
                    .expand(true),
                    false,
                    8.0,
                    Msg::SetUi("quicksettings_group", if open { 0 } else { gid }),
                )
                .key(format!("qs_group_{gid}"))
                .expand(true);
                let ids: Vec<String> = items.iter().filter_map(|n| n["id"].as_u64()).map(|i| i.to_string()).collect();
                let clear = button(
                    ph(TRASH, 13.0).with(|s| s.padding = Edges::vh(5.0, 8.0)),
                    false,
                    8.0,
                    Msg::Many(ids.iter().map(|id| run(&["notify", "close", id])).collect()),
                )
                .on_release()
                .key(format!("qs_group_clear_{gid}"))
                .tooltip(crate::settings::tr("Borrar las de esta app", "Clear this app's notifications"));
                let mut col = vec![ui::row(vec![toggle, clear]).spacing(6.0)];
                if open {
                    col.extend(items.iter().map(|n| card(n)));
                } else if let Some(latest) = items.first() {
                    col.push(card(latest));
                }
                ui::column(col)
                    .spacing(6.0)
                    .key(format!("qs_groupbox_{gid}"))
                    .transition(format!("qs-group-{gid}"))
            }
        })
        .collect()
}

/// The panel's card: quick controls and notifications, or the Wi-Fi list
/// in their place (click on «Red» or on the bar's network icon). The
/// content is the transition group `qs-page`: it slides between the two.
pub(super) fn panel(st: &State) -> Element<Msg> {
    if st.ui(super::wifi_menu::OPEN) != 0 {
        return frame(super::wifi_menu::view(st));
    }
    frame(controls(st))
}

fn frame(children: Vec<Element<Msg>>) -> Element<Msg> {
    let page = ui::column(children).spacing(14.0).expand(true).transition("qs-page");
    ui::column(vec![page])
        .style(theme::floating_widget(true, 16.0))
        .with(|s| {
            s.width = Some(400.0);
            s.radius = Radius::all(22.0);
            s.shadows
                .push(theme::inset_border_pub(fg().transparentize(0.91)));
        })
}

fn controls(st: &State) -> Vec<Element<Msg>> {
    let notes = st.topic("notifications");
    let volume = st.topic("volume");
    let net = &st.topic("sys")["network"];
    let net_type = net["type"].as_str().unwrap_or("");
    let connected = matches!(net_type, "wifi" | "wired");
    let radio_off = super::wifi_menu::radio_off(st);
    let network = match net_type {
        "wired" => "Ethernet",
        _ if radio_off => crate::settings::tr("Wi-Fi apagado", "Wi-Fi off"),
        "wifi" => net["ssid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Wi-Fi"),
        _ => tr("Sin conexión", "Disconnected"),
    };
    let dnd = notes["dnd"]["enabled"]
        .as_bool()
        .unwrap_or(notes["dnd"]["state"] == "on");
    let mic = volume["mute"]["state"] != "on";
    let dark = !theme::is_light();
    let tiles = ui::column(vec![
        ui::row(vec![
            tile(
                "qs_network",
                tr("Red", "Network"),
                network,
                if net_type == "wired" {
                    NETWORK
                } else if radio_off {
                    WIFI_SLASH
                } else if connected {
                    WIFI
                } else {
                    WIFI_X
                },
                connected && !radio_off,
                Msg::WifiMenu(true),
            )
            .on_right_click(run(&["wifi", "toggle"])),
            tile(
                "qs_dnd",
                tr("No molestar", "Do not disturb"),
                if dnd {
                    tr("Encendido", "On")
                } else if notes["dnd"]["active"] == true {
                    tr("Automático", "Automatic")
                } else {
                    tr("Apagado", "Off")
                },
                if dnd { BELL_SLASH } else { BELL },
                dnd,
                run(&["notify", "dnd"]),
            ),
        ])
        .homogeneous(true)
        .spacing(8.0),
        ui::row(vec![
            tile(
                "qs_mic",
                tr("Micrófono", "Microphone"),
                if mic { tr("Activo", "On") } else { tr("Silenciado", "Muted") },
                if mic { MIC } else { MIC_SLASH },
                mic,
                run(&["volume", "mic-toggle"]),
            ),
            tile(
                "qs_theme",
                tr("Modo oscuro", "Dark mode"),
                if dark { tr("Encendido", "On") } else { tr("Apagado", "Off") },
                if dark { MOON } else { SUN },
                dark,
                Msg::ThemeToggle,
            ),
        ])
        .homogeneous(true)
        .spacing(8.0),
    ])
    .spacing(8.0);
    let mut sliders = vec![slider_row(
        "volume",
        volume["level"].as_f64().unwrap_or(0.0),
        if volume["muted"].as_bool().unwrap_or(false) {
            SPEAKER_X
        } else {
            SPEAKER
        },
    )];
    if let Some(level) = st.topic("brightness")["level"].as_f64() {
        sliders.push(slider_row("brightness", level, SUN));
    }
    let sliders = ui::column(sliders)
        .spacing(12.0)
        .with(|s| s.padding = Edges::vh(4.0, 2.0));
    let divider = ui::row(vec![]).with(|s| {
        s.height = Some(1.0);
        s.background = Some(fg().transparentize(0.93));
    });
    let list = notes["notifications"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut header = vec![
        label(tr("Notificaciones", "Notifications"), 13.0).with(|s| s.font_weight = Some(FontWeight::Bold)),
        ui::spacer(),
    ];
    if !list.is_empty() {
        header.push(
            button(
                ui::row(vec![ph(TRASH, 14.0), label(tr("Borrar", "Clear"), 12.0)]).spacing(6.0),
                false,
                8.0,
                run(&["notify", "clear"]),
            )
            .on_release()
            .key("qs_clear")
            .with(|s| {
                s.height = Some(28.0);
                s.padding = Edges::vh(0.0, 10.0);
            }),
        );
    }
    let header = ui::row(header).with(|s| s.height = Some(28.0));
    let items = if list.is_empty() {
        vec![
            ui::column(vec![ph(BELL, 48.0), label(tr("Nada por aquí", "Nothing here"), 16.0)])
                .key("qs_empty")
                .transition("qs-empty")
                .spacing(12.0)
                .halign(Align::Center)
                .valign(Align::Center)
                .with(|s| {
                    s.color = Some(fg().transparentize(0.35));
                    s.min_height = Some(120.0);
                }),
        ]
    } else {
        center_items(st, list)
    };
    let scroll = ui::scroll("quicksettings_list", ui::column(items).spacing(8.0))
        .expand(true)
        .transition("qs-notes");
    // Settings (Ajustes): same window as the bar's avatar and gear.
    let settings = button(
        ui::row(vec![
            ph(GEAR, 18.0),
            label(crate::settings::tr("Ajustes", "Settings"), 13.0)
                .with(|s| s.font_weight = Some(FontWeight::Bold))
                .expand(true),
            ph(CARET_RIGHT, 14.0).with(|s| s.color = Some(crate::theme::muted())),
        ])
        .spacing(10.0)
        .valign(Align::Center)
        .expand(true),
        false,
        14.0,
        Msg::Toggle(super::settings::WINDOW),
    )
    .key("qs_settings")
    .with(|s| {
        s.height = Some(42.0);
        s.padding = Edges::vh(0.0, 14.0);
    });
    vec![tiles, settings, sliders, divider, header, scroll]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Kind, Screen};
    use crate::views::{osd, popups, BarPos};
    use serde_json::json;
    use std::collections::{HashMap, HashSet};

    fn state() -> State {
        State {
            notch: Default::default(),
            pos: BarPos::Left,
            screen: Screen {
                width: 560,
                height: 780,
            },
            topics: HashMap::from([
                ("sys", json!({"network": {"type": "wifi", "ssid": "Casa"}})),
                (
                    "volume",
                    json!({"level": 37, "muted": false, "mute": {"state": "off"}}),
                ),
                (
                    "notifications",
                    json!({"dnd": {"enabled": false}, "notifications": []}),
                ),
            ]),
            open: HashSet::new(),
            launcher_query: String::new(),
            clipboard_query: String::new(),
            ui: HashMap::new(),
        }
    }

    fn walk<'a>(el: &'a Element<Msg>, out: &mut Vec<&'a Element<Msg>>) {
        out.push(el);
        match &el.kind {
            Kind::Box { children, .. } | Kind::Overlay { children } => {
                for child in children {
                    walk(child, out);
                }
            }
            Kind::Scroll { child, .. } => walk(child, out),
            _ => {}
        }
    }

    fn find<'a>(el: &'a Element<Msg>, key: &str) -> &'a Element<Msg> {
        let mut all = vec![];
        walk(el, &mut all);
        all.into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
    }

    fn assert_run(msg: &Msg, expected: &[&str]) {
        match msg {
            Msg::Run(args) => assert_eq!(args, expected),
            other => panic!("expected command, got {other:?}"),
        }
    }

    fn has_text(el: &Element<Msg>, expected: &str) -> bool {
        let mut all = vec![];
        walk(el, &mut all);
        all.iter()
            .any(|e| matches!(&e.kind, Kind::Text { text, .. } if text == expected))
    }

    #[test]
    fn tiles_emit_commands_and_show_service_states() {
        crate::i18n::install(false);
        let mut st = state();
        let el = popups::quicksettings(&st);
        // Click: the Wi-Fi list; right click: the radio on/off.
        assert!(matches!(find(&el, "qs_network").on_click, Some(Msg::WifiMenu(true))));
        assert_run(
            find(&el, "qs_network").on_right_click.as_ref().unwrap(),
            &["wifi", "toggle"],
        );
        assert_run(
            find(&el, "qs_dnd").on_click.as_ref().unwrap(),
            &["notify", "dnd"],
        );
        assert_run(
            find(&el, "qs_mic").on_click.as_ref().unwrap(),
            &["volume", "mic-toggle"],
        );
        assert!(matches!(
            find(&el, "qs_theme").on_click,
            Some(Msg::ThemeToggle)
        ));
        assert!(has_text(&el, "Casa"));
        assert!(has_text(&el, "Activo"));
        for (kind, state) in [("wired", "Ethernet"), ("none", "Sin conexión")] {
            st.topics.insert("sys", json!({"network": {"type": kind}}));
            assert!(has_text(&popups::quicksettings(&st), state));
        }
        // Radio off (the last wifi topic says so): the tile is off too.
        st.topics.insert("wifi", json!({"available": true, "enabled": false}));
        for kind in ["none", "wifi"] {
            st.topics.insert("sys", json!({"network": {"type": kind, "ssid": "Casa"}}));
            let el = popups::quicksettings(&st);
            assert!(has_text(&el, "Wi-Fi apagado") && has_text(&el, WIFI_SLASH));
            assert_eq!(find(&el, "qs_network").style.background, Some(fg().transparentize(0.94)));
        }
        st.topics.remove("wifi");
        st.topics.insert("volume", json!({"mute": {"state": "on"}}));
        st.topics
            .insert("notifications", json!({"dnd": {"enabled": true}}));
        let el = popups::quicksettings(&st);
        assert!(has_text(&el, "Silenciado"));
        assert_eq!(find(&el, "qs_dnd").style.background, Some(fg()));
        assert_eq!(
            find(&el, "qs_mic").style.background,
            Some(fg().transparentize(0.94))
        );
    }

    #[test]
    fn brightness_is_optional_and_sliders_emit_percent_commands() {
        let mut st = state();
        for level in [None, Some(80)] {
            if let Some(level) = level {
                st.topics.insert("brightness", json!({"level": level}));
            } else {
                st.topics.remove("brightness");
            }
            let el = popups::quicksettings(&st);
            let mut all = vec![];
            walk(&el, &mut all);
            assert_eq!(
                all.iter()
                    .filter(|e| matches!(e.kind, Kind::Slider { .. }))
                    .count(),
                if level.is_some() { 2 } else { 1 }
            );
            for topic in if level.is_some() {
                vec!["volume", "brightness"]
            } else {
                vec!["volume"]
            } {
                match &find(&el, topic).kind {
                    Kind::Slider {
                        on_change: Some(change),
                        track,
                        fill,
                        ..
                    } => {
                        assert_run(&change(0.42), &[topic, "set", "42"]);
                        assert_run(&change(0.0), &[topic, "set", "0"]);
                        assert_run(&change(1.0), &[topic, "set", "100"]);
                        assert_eq!(*fill, fg());
                        assert_eq!(*track, fg().transparentize(0.90));
                    }
                    _ => panic!("expected slider"),
                }
            }
        }
    }

    fn note() -> serde_json::Value {
        json!({"id": 42, "app_name": "Telegram", "summary": "Mensaje nuevo",
            "body": "Un mensaje para revisar la tarjeta con acciones y su ajuste de texto en varias líneas.",
            "timestamp": chrono::Local::now().timestamp() - 120,
            "actions": [{"label": "Responder", "index": 0}, {"label": "Marcar leído", "index": 1}]})
    }

    #[test]
    fn shared_cards_emit_actions_close_dismiss_and_hover() {
        for popup in [false, true] {
            let card = super::super::notification::card(&note(), popup, true);
            assert_run(
                card.on_click.as_ref().unwrap(),
                &["notify", if popup { "dismiss" } else { "close" }, "42"],
            );
            assert_run(
                find(&card, "notification_close_42")
                    .on_click
                    .as_ref()
                    .unwrap(),
                &["notify", "close", "42"],
            );
            for i in 0..2 {
                assert_run(
                    find(&card, &format!("notification_action_42_{i}"))
                        .on_click
                        .as_ref()
                        .unwrap(),
                    &["notify", "action", "42", &i.to_string()],
                );
            }
            let mut all = vec![];
            walk(&card, &mut all);
            assert_eq!(
                all.iter()
                    .filter(|e| e
                        .key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("notification_action_")))
                    .count(),
                2
            );
            let hover = card.on_hover.as_ref().unwrap();
            assert!(matches!(hover(true), Msg::SetUi(_, 42)));
            assert!(matches!(hover(false), Msg::SetUi(_, n) if n == if popup { 0 } else { -1 }));
        }
    }

    #[test]
    fn empty_center_shows_bell_and_message() {
        crate::i18n::install(false);
        let el = popups::quicksettings(&state());
        let empty = find(&el, "qs_empty");
        assert!(has_text(empty, "Nada por aquí"));
        assert!(has_text(empty, BELL));
    }

    /// Review PNGs of the Midnight style (target/midnight): the bar, the
    /// quick settings, Ajustes → Barra, the launcher and the clipboard.
    /// Changes the global theme: `scripts/dev/cargo-prueba test --lib render_midnight -- --ignored`.
    #[test]
    #[ignore = "writes review PNGs"]
    fn render_midnight_review_pngs() {
        use crate::theme::{self, ColorStyle};
        let mut st = state();
        st.topics.insert("brightness", json!({"level": 80}));
        let n = note();
        st.topics.insert(
            "notifications",
            json!({"dnd": {"enabled": false}, "notifications": [n.clone()], "popups": [n]}),
        );
        st.topics.insert("apps", json!([
            {"name": "Blender", "description": "3D modeling", "desktop": "blender.desktop", "icon": "blender"},
            {"name": "Firefox", "description": "Navegador web", "desktop": "firefox.desktop", "icon": "firefox"},
            {"name": "kitty", "description": "Terminal", "desktop": "kitty.desktop", "icon": "kitty"},
        ]));
        st.topics.insert("clipboard", json!({"count": 3, "filter": "all", "items": [
            {"id": 3, "kind": "URL", "icon": "\u{f0339}", "preview": "https://192.0.2.142/api/v1/users", "meta": "32 caracteres · 21:03", "pinned": true, "mono": true, "text": "https://192.0.2.142/api/v1/users"},
            {"id": 2, "kind": "TXT", "icon": "\u{f09a8}", "preview": "Reporte de ventas de agosto", "meta": "27 caracteres · 20:59", "pinned": false, "mono": false, "text": "Reporte de ventas de agosto"},
            {"id": 1, "kind": "HEX", "icon": "\u{f03d8}", "preview": "#46aec5", "meta": "7 caracteres · 20:50", "pinned": false, "mono": true, "text": "#46aec5"},
        ]}));
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/midnight");
        let mut settings = crate::settings::Settings::builtin();
        settings.set("bar.style", crate::settings::Val::Str("midnight".into())).unwrap();
        crate::settings::install(settings);
        theme::set(theme::Theme::Dark);
        theme::set_style(ColorStyle::Midnight);
        theme::set_accent("mono");
        st.ui.insert(super::super::settings::SECTION_KEY, 0);
        for (name, el, w, h) in [
            ("bar", super::super::bar::vertical(&st), 70, 760),
            ("quicksettings", popups::quicksettings(&st), 560, 780),
            ("notification", osd::notifications(&st), 560, 260),
            ("settings-barra", super::super::settings::view(&st), 1200, 760),
            ("launcher", super::super::tools::app_launcher(&st), 760, 760),
            ("clipboard", super::super::tools::clipboard(&st), 1100, 640),
        ] {
            ui::render_to_png(&el, w, h, &out.join(format!("{name}.png"))).unwrap();
        }
        theme::set_style(ColorStyle::Aylur);
        crate::settings::install(crate::settings::Settings::builtin());
    }

    #[test]
    fn render_review_pngs_offscreen() {
        let mut st = state();
        st.topics.insert("brightness", json!({"level": 80}));
        let n = note();
        st.topics.insert(
            "notifications",
            json!({"dnd": {"enabled": false}, "notifications": [n.clone()], "popups": [n]}),
        );
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/qsnoti");
        for (name, el, w, h) in [
            ("quicksettings", popups::quicksettings(&st), 560, 780),
            ("notification", osd::notifications(&st), 560, 260),
        ] {
            ui::render_to_png(&el, w, h, &out.join(format!("{name}.png"))).unwrap();
        }
        st.topics.remove("brightness");
        st.topics
            .insert("notifications", json!({"notifications": []}));
        ui::render_to_png(
            &popups::quicksettings(&st),
            560,
            780,
            &out.join("quicksettings_empty.png"),
        )
        .unwrap();
    }
}
