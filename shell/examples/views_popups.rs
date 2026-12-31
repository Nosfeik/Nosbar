//! Offscreen renders of the calendar, media, quicksettings and powermenu
//! views into target/shots/views_popups/ (no X needed).
//!
//!     cargo run --release --example views_popups
//!
//! `<view>_<pos>.png` is the transparent window, as the engine draws it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use nosbar::ui::{render_to_png, render_to_png_at, Screen};
use nosbar::views::{popups, BarPos, Msg, State};
use serde_json::{json, Value};

const W: u32 = 1566;
const H: u32 = 840;

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load_topics() -> HashMap<&'static str, Value> {
    let dir = manifest().join("reference/topics");
    let mut out = HashMap::new();
    for name in [
        "sys",
        "volume",
        "notifications",
        "media",
        "media_positions",
        "wm",
        "keyboard",
        "weather",
    ] {
        let v = std::fs::read_to_string(dir.join(format!("{name}.json")))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        out.insert(name, v);
    }
    out
}

fn state(pos: BarPos, topics: &HashMap<&'static str, Value>) -> State {
    State {
        notch: Default::default(),
        pos,
        screen: Screen { width: W, height: H },
        topics: topics.clone(),
        open: HashSet::new(),
        launcher_query: String::new(),
        clipboard_query: String::new(),
        ui: HashMap::new(),
    }
}

/// Players, positions and notifications to exercise the lists.
fn fake_topics(topics: &mut HashMap<&'static str, Value>) {
    let cover = manifest().join("testdata/wallpapers/drawn-1.jpg");
    let cover2 = manifest().join("testdata/wallpapers/drawn-4.jpg");
    let player = |name: &str, title: &str, artist: &str, cover: &Path, status: &str, icon: &str| {
        json!({
            "busName": format!("org.mpris.MediaPlayer2.{name}"), "name": name, "icon": icon,
            "artist": artist, "title": title, "cover": cover.to_string_lossy(), "status": status,
            "canNext": true, "canPrev": name != "mpv", "canPlay": true,
            "shuffle": if name == "spotify" { json!(true) } else { Value::Null },
            "loop": if name == "spotify" { json!("Playlist") } else { json!("None") },
            "volume": if name == "spotify" { 65.0 } else { 40.0 }, "length": 245.0, "lengthStr": "4:05"
        })
    };
    let spotify = player("spotify", "Midnight City", "M83", &cover, "Playing", "\u{F04C7}");
    let mpv = player("mpv", "big_buck_bunny_1080p.mkv", "Unknown artist", &cover2, "Paused", "\u{F0381}");
    topics.insert("media", json!({ "preferred": spotify, "players": [spotify, mpv] }));
    topics.insert(
        "media_positions",
        json!({
            "spotify": {"position": 98.0, "positionStr": "1:38", "length": 245.0, "lengthStr": "4:05"},
            "mpv": {"position": 12.0, "positionStr": "0:12", "length": 245.0, "lengthStr": "4:05"}
        }),
    );
    let n = |id: u32, summary: &str, body: &str, image: Value, actions: Value| {
        json!({"id": id, "app_name": "notify-send", "app_icon": "", "summary": summary, "body": body,
               "actions": actions, "time": {"hour": "16", "minute": format!("{:02}", 50 + id)}, "image": image})
    };
    topics.insert(
        "notifications",
        json!({
            "dnd": {"enabled": false, "state": "off", "icon": "\u{F009A}"}, "count": 3, "icon": "\u{F116B}",
            "notifications": [
                n(3, "Prueba", "Una notificación corta y sin botones", Value::Null, json!([])),
                n(2, "Spotify", "Midnight City — M83", json!(cover.to_string_lossy()),
                  json!([{"id": "prev", "label": "Previous", "index": 0}, {"id": "next", "label": "Next", "index": 1}])),
                n(1, "Backups", "Copy finished: 3 files could not be read from https://example.com/photos/2026, see them in the report", Value::Null,
                  json!([{"id": "open", "label": "Open", "index": 0}])),
            ],
            "popups": []
        }),
    );
}

fn main() -> Result<(), String> {
    let repo = manifest().join("..");
    std::env::set_var("NOSBAR_ASSETS", repo.join("eww/assets"));
    let out = manifest().join("target/shots/views_popups");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let mut sample = load_topics();
    let mut fake = sample.clone();
    // The quicksettings with an empty list.
    if let Some(n) = sample.get_mut("notifications") {
        n["notifications"] = json!([]);
    }
    fake_topics(&mut fake);

    type View = fn(&State) -> nosbar::ui::Element<Msg>;
    let views: [(&str, View, bool); 5] = [
        ("calendar", popups::calendar, false),
        ("media", popups::media, true),
        ("quicksettings", popups::quicksettings, false),
        ("quicksettings_full", popups::quicksettings, true),
        ("powermenu", popups::powermenu, false),
    ];
    for pos in [BarPos::Left, BarPos::Top] {
        let p = pos.as_str();
        for (name, view, use_fake) in views {
            let st = state(pos, if use_fake { &fake } else { &sample });
            let el = view(&st);
            let t = std::time::Instant::now();
            render_to_png(&el, W, H, &out.join(format!("{name}_{p}.png")))?;
            println!("{name:>18} {p:<4} {:>9.2?}", t.elapsed());
        }
    }
    // Hover states: first notification (red close button) and a power button.
    let mut st = state(BarPos::Left, &fake);
    st.ui.insert("quicksettings_hover", 3);
    let el = popups::quicksettings(&st);
    render_to_png_at(&el, W, H, Some((300.0, 120.0)), &out.join("quicksettings_hover_left.png"))?;
    let el = popups::powermenu(&st);
    render_to_png_at(&el, W, H, Some((780.0, 400.0)), &out.join("powermenu_hover_left.png"))?;

    println!("wrote PNGs to {}", out.display());
    Ok(())
}
