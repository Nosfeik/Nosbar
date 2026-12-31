//! Offscreen renders of the bar and OSD views with the sample topics
//! (reference/topics) plus fake data, into target/shots/views_bar/.
//!
//!     cargo run --release --example views_bar

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use nosbar::bus::TOPICS;
use nosbar::ui::{render_to_png, render_to_png_at, Element, Screen};
use nosbar::views::{bar, osd, BarPos, Msg, State};
use image::{imageops, Rgba, RgbaImage};
use serde_json::{json, Value};

const W: u32 = 1566;
const H: u32 = 840;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn state(pos: BarPos) -> State {
    let mut topics = HashMap::new();
    for name in TOPICS {
        let p = root().join(format!("reference/topics/{name}.json"));
        if let Ok(s) = std::fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&s) {
                topics.insert(*name, v);
            }
        }
    }
    State {
        notch: Default::default(),
        pos,
        screen: Screen { width: W, height: H },
        topics,
        open: HashSet::new(),
        launcher_query: String::new(),
        clipboard_query: String::new(),
        ui: HashMap::new(),
    }
}

/// Busy session: occupied workspaces, i3 mode, a playing player, caps lock,
/// unread notifications, muted mic, volume revealed.
fn busy(st: &mut State, cover: &Path) {
    st.topics.insert(
        "wm",
        json!({"active":2,"active_empty":false,"mode":"resize","workspaces":[
            {"id":1,"windows":2},{"id":2,"windows":1},{"id":3,"windows":0},{"id":4,"windows":3},{"id":5,"windows":0}]}),
    );
    let player = json!({"busName":"org.mpris.MediaPlayer2.spotify","name":"spotify","icon":"\u{f1bc}",
        "artist":"Daft Punk","title":"Instant Crush","cover":cover,"status":"Playing","canNext":true,
        "canPrev":true,"canPlay":true,"shuffle":false,"loop":"None","volume":0.8,"length":337.0,"lengthStr":"5:37"});
    st.topics.insert("media", json!({"preferred":player.clone(),"players":[player]}));
    if let Some(k) = st.topics.get_mut("keyboard") {
        k["caps"] = json!(true);
    }
    if let Some(v) = st.topics.get_mut("volume") {
        v["mute"] = json!({"state":"on","icon":"\u{f036d}"});
    }
    let notes = fake_notifications(cover);
    st.topics.insert("notifications", notes);
}

fn fake_notifications(cover: &Path) -> Value {
    let list = json!([
        {"id":3,"app_name":"Firefox","app_icon":"","summary":"Descarga completa",
         "body":"una-distro-2026.4-installer-amd64.iso se guardó en ~/Descargas. Tamaño: 4.1 GB, tardó 12 minutos.",
         "actions":[{"id":"open","label":"Abrir","index":0},{"id":"folder","label":"Mostrar carpeta","index":1}],
         "time":{"hour":"16","minute":"58"},"image":cover},
        {"id":2,"app_name":"notify-send","app_icon":"","summary":"Prueba","body":"Una notificación corta y sin botones",
         "actions":[],"time":{"hour":"16","minute":"53"},"image":null},
        {"id":1,"app_name":"Respaldos","app_icon":"","summary":"Copia terminada","body":"128 archivos nuevos.",
         "actions":[{"id":"view","label":"Ver","index":0}],"time":{"hour":"16","minute":"40"},"image":null}
    ]);
    json!({"dnd":{"enabled":false,"state":"off","icon":"\u{f009a}"},"count":3,"icon":"\u{f116b}",
           "notifications":list.clone(),"popups":list})
}

fn render(el: &Element<Msg>, w: u32, h: u32, out: &Path, name: &str) -> PathBuf {
    let p = out.join(name);
    render_to_png(el, w, h, &p).expect("render");
    p
}

fn load(p: &Path) -> RgbaImage {
    image::open(p).expect("open png").to_rgba8()
}

/// Our window drawn at (x, y) over a flat canvas.
fn compose(win: &Path, x: i64, y: i64, bg: Rgba<u8>) -> RgbaImage {
    let mut canvas = RgbaImage::from_pixel(W, H, bg);
    imageops::overlay(&mut canvas, &load(win), x, y);
    canvas
}

fn main() {
    std::env::set_var("NOSBAR_ASSETS", root().join("../eww/assets"));
    let out = root().join("target/shots/views_bar");
    std::fs::create_dir_all(&out).expect("mkdir");
    let cover = out.join("cover.png");
    if !cover.exists() {
        RgbaImage::from_fn(200, 200, |x, y| Rgba([(x + 40) as u8, (y / 2 + 60) as u8, 160, 255])).save(&cover).unwrap();
    }
    let bg = Rgba([54, 55, 57, 255]);

    // ---- vertical bar, sample data
    let st = state(BarPos::Left);
    let p = render(&bar::vertical(&st), 53, H, &out, "bar_left.png");
    compose(&p, 0, 0, bg).save(out.join("full_bar_left.png")).unwrap();

    // ---- horizontal bar, sample data
    let st_top = state(BarPos::Top);
    let p = render(&bar::horizontal(&st_top), W, 35, &out, "bar_top.png");
    compose(&p, 0, 0, bg).save(out.join("full_bar_top.png")).unwrap();

    // ---- busy session
    let mut st = state(BarPos::Left);
    busy(&mut st, &cover);
    let p = render(&bar::vertical(&st), 53, H, &out, "bar_left_busy.png");
    compose(&p, 0, 0, bg).save(out.join("full_bar_left_busy.png")).unwrap();
    // pointer over workspace 3 (hover color)
    render_to_png_at(&bar::vertical(&st), 53, H, Some((26.0, 116.0)), &out.join("bar_left_busy_hover.png")).unwrap();
    let mut st_top = state(BarPos::Top);
    busy(&mut st_top, &cover);
    let p = render(&bar::horizontal(&st_top), W, 35, &out, "bar_top_busy.png");
    compose(&p, 0, 0, bg).save(out.join("full_bar_top_busy.png")).unwrap();

    // ---- volume osd
    let st = state(BarPos::Left);
    render(&osd::volume(&st), W, H, &out, "osd.png");

    // ---- caps lock osd
    let mut st = state(BarPos::Left);
    st.topics.insert("lock_osd", json!({"caps":true,"num":false,"seq":1}));
    render(&osd::lock(&st), W, H, &out, "lock_osd_on.png");
    st.topics.insert("lock_osd", json!({"caps":false,"num":false,"seq":2}));
    let p = render(&osd::lock(&st), W, H, &out, "lock_osd_off.png");
    compose(&p, 0, 0, bg).save(out.join("full_lock_osd_off.png")).unwrap();

    // ---- notification popups: the sample one, then three with hover
    let mut st = state(BarPos::Top);
    if let Some(n) = st.topics.get_mut("notifications") {
        let list = n["notifications"].clone();
        n["popups"] = list;
    }
    render(&osd::notifications(&st), W, H, &out, "notifications_one.png");
    st.topics.insert("notifications", fake_notifications(&cover));
    st.ui.insert("notifications_popup_hover", 2);
    let p = render(&osd::notifications(&st), W, H, &out, "notifications.png");
    compose(&p, 0, 0, bg).save(out.join("full_notifications.png")).unwrap();
    st.pos = BarPos::Left;
    render(&osd::notifications(&st), W, H, &out, "notifications_left.png");

    println!("wrote {}", out.display());
}
