//! The notch with a heavy page in it, to look at its motion and measure it.
//!
//!     cargo run --release --example notch_motion -- bench
//!
//! With no arguments it is the shell itself (GNOME starts it, `NOSBAR_BIN`)
//! with stand-in pages: a list that shrinks while typing, two dashboard
//! pages of different sizes and two popups.

use std::time::Instant;

use nosbar::views::{self, notch, notch::kit as k, Msg, ShellApp};
use nosbar::{bus, ipc, services, session, settings, theme, ui};
use notch::{Page, Pop};
use ui::{App, Effect, Element, KeyPress, Screen, ShortcutKey, ShortcutStep, WindowSpec};

const ICONS: [&str; 12] = [
    "org.gnome.Nautilus", "firefox", "org.gnome.Settings", "kitty", "org.gnome.Calculator", "org.gnome.TextEditor",
    "org.gnome.Loupe", "org.gnome.Software", "org.gnome.Calendar", "org.gnome.clocks", "org.gnome.Weather", "org.gnome.Maps",
];

fn image() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/wallpapers/drawn-3.jpg")
}

fn row(i: usize, on: bool) -> Element<Msg> {
    k::row(
        vec![
            ui::icon(ICONS[i % 12], 32.0),
            ui::column(vec![k::bold(format!("Application number {}", i + 1)), k::dim(k::label("Utility", k::SMALL, ui::FontWeight::Normal))])
                .valign(ui::Align::Center)
                .expand(true),
        ],
        on,
        48.0,
        Msg::Notch(notch::Act::Open(Page::Widgets)),
    )
}

fn list(query: &str) -> (Element<Msg>, f32, f32) {
    let n = 12usize.saturating_sub(query.chars().count() * 3).max(1);
    let shown = n.min(7);
    let rows = ui::column((0..n).map(|i| row(i, i == 0)).collect()).spacing(4.0);
    let e = ui::column(vec![
        k::search("notch/launcher", query, k::g::SCAN, ""),
        ui::scroll("notch-demo", rows).expand(true),
    ])
    .spacing(k::GAP);
    (e, 480.0, 48.0 + k::GAP + shown as f32 * 52.0 - 4.0)
}

fn big() -> (Element<Msg>, f32, f32) {
    let left = ui::image(image(), true).with(|s| {
        s.width = Some(300.0);
        s.radius = ui::Radius::all(k::RADIUS);
    });
    let rows = k::card(ui::column((0..7).map(|i| row(i, i == 2)).collect()).spacing(4.0), k::PAD).expand(true);
    let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore. ".repeat(4);
    let para = ui::text_with(text, ui::Ellipsize::None, true, None).with(|s| s.font_size = Some(k::BODY));
    let buttons = ui::row((0..5).map(|i| k::button(k::g::BELL, i == 1, k::CONTROL, Msg::Notch(notch::Act::Close))).collect()).spacing(k::GAP);
    let right = ui::column(vec![buttons, k::card(para, 12.0).expand(true)]).spacing(k::GAP).with(|s| s.width = Some(260.0));
    (ui::row(vec![left, rows, right]).spacing(k::GAP), 900.0, 420.0)
}

fn small() -> (Element<Msg>, f32, f32) {
    let cards = (0..3).map(|c| k::card(ui::column((0..4).map(|i| row(i + c, false)).collect()).spacing(4.0), k::PAD).expand(true)).collect();
    (ui::row(cards).spacing(k::GAP), 640.0, 300.0)
}

fn pop_view(p: Pop) -> (Element<Msg>, f32, f32) {
    let (w, h) = if p == Pop::Battery { (296.0, 120.0) } else { (340.0, 420.0) };
    let n = if p == Pop::Battery { 1 } else { 6 };
    let mut rows: Vec<_> = (0..n).map(|i| row(i, false)).collect();
    rows.push(ui::row((0..3).map(|i| k::button(k::g::LIGHTNING, i == 1, 48.0, Msg::Notch(notch::Act::ClosePop)).expand(true)).collect()).spacing(k::GAP));
    (ui::column(rows).spacing(k::GAP), w, h)
}

fn page_view(p: Page, query: &str) -> (Element<Msg>, f32, f32) {
    match p {
        Page::Launcher => list(query),
        Page::Widgets => big(),
        _ => small(),
    }
}

struct Demo {
    app: ShellApp,
    query: String,
}

impl App for Demo {
    type Msg = Msg;
    fn windows(&self) -> Vec<WindowSpec> {
        self.app.windows()
    }
    fn view(&self, window: &str, screen: Screen) -> Element<Msg> {
        let st = self.app.state();
        match (window, notch::page(st), notch::pop(st)) {
            (notch::NOTCH, Some(p), _) => {
                let (e, w, h) = page_view(p, &self.query);
                notch::frame::open(screen, p, e, (w, h), (screen.width as f32 / 2.0, notch::bar::CLOSED.0, notch::bar::CLOSED.1), [false; 2])
            }
            (notch::POP, _, Some(p)) => {
                let (e, w, h) = pop_view(p);
                notch::frame::hung_pop(st, screen, p, e, (w, h), false)
            }
            _ => self.app.view(window, screen),
        }
    }
    fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Input("notch/launcher", text) => {
                self.query = text;
                Vec::new()
            }
            m => self.app.update(m),
        }
    }
    fn on_topic(&mut self, topic: &str, value: &serde_json::Value) -> Vec<String> {
        self.app.on_topic(topic, value)
    }
    fn on_command(&mut self, args: &[String]) -> (Result<(), String>, Vec<Effect>) {
        self.query.clear();
        self.app.on_command(args)
    }
    fn on_outside_click(&mut self, window: &str) -> Vec<Effect> {
        self.app.on_outside_click(window)
    }
    fn on_key(&mut self, window: &str, key: KeyPress) -> Vec<Effect> {
        self.app.on_key(window, key)
    }
    fn on_escape(&mut self, window: &str) -> Vec<Effect> {
        self.app.on_escape(window)
    }
    fn on_shortcut(&mut self, window: &str, key: ShortcutKey) -> ShortcutStep<Effect> {
        self.app.on_shortcut(window, key)
    }
    fn on_timer(&mut self, id: &'static str) -> Vec<Effect> {
        self.app.on_timer(id)
    }
    fn animating(&self, window: &str) -> bool {
        self.app.animating(window)
    }
    fn view_scale(&self, window: &str) -> f32 {
        self.app.view_scale(window)
    }
    fn on_pointer_monitor(&self, window: &str) -> bool {
        self.app.on_pointer_monitor(window)
    }
    fn opened_on(&mut self, window: &str, output: &str) {
        self.app.opened_on(window, output)
    }
    fn take_effects(&mut self) -> Vec<Effect> {
        self.app.take_effects()
    }
}

/// Drawing the box of the notch as it opens to `w`x`h`, frame by frame.
fn bench_box(w: f32, h: f32, scale: f32) {
    use ui::shape::{Drawn, Look, Outline, Px};
    let s = |v: f32| v * scale;
    let look = Look::of(&notch::frame::hanging(ui::spacer(), 1.0, 1.0, 1.0, ui::Edges::ZERO).style).expect("a box");
    let at = |k: f32, hole: Option<f32>| {
        let (bw, bh) = (300.0 + (w - 300.0) * k, 40.0 + (h - 40.0) * k);
        let home = Outline { x0: s(400.0), y0: 0.0, x1: s(700.0), y1: s(40.0), r: s(20.0), joint: s(16.0), ..Default::default() };
        let o = Outline { x0: s(550.0 - bw / 2.0), y0: 0.0, x1: s(550.0 + bw / 2.0), y1: s(bh), r: s(28.0), joint: s(16.0), ..Default::default() };
        Drawn { outline: o, look, lift: k, alpha: 1.0, hole: hole.map(|c| (home, c)), on_bar: false, through: Default::default() }
    };
    let (pw, ph) = (s(1100.0) as i32, s(h + 40.0) as i32);
    let all = Px { x0: 0, y0: 0, x1: pw, y1: ph };
    let mut px = vec![0u32; (pw * ph) as usize];
    for (name, hole) in [("sin hueco", None), ("con hueco", Some(0.5))] {
        let (mut last, mut times) = (at(0.0, hole), Vec::new());
        for i in 1..58 {
            let new = at(1.0 - (1.0 - i as f32 / 58.0).powi(4), hole.map(|h| h + i as f32 / 200.0));
            let t = Instant::now();
            for r in last.dirty(&new).iter().map(|r| r.and(&all)) {
                new.paint(r, |y, x, row| px[(y * pw + x) as usize..][..row.len()].copy_from_slice(row));
            }
            times.push(t.elapsed().as_secs_f64() * 1e6);
            last = new;
        }
        times.sort_by(f64::total_cmp);
        println!("caja {w}x{h} x{scale} {name}: {:.0} us por cuadro (max {:.0})", times[times.len() / 2], times[times.len() - 1]);
    }
}

/// Cost of painting each page once everything is cached, and the first time.
fn bench() -> Result<(), String> {
    for scale in [1.25, 1.6] {
        bench_box(900.0, 420.0, scale);
    }
    for scale in [1.25, 1.6] {
        for (name, p) in [("widgets", Page::Widgets), ("launcher", Page::Launcher), ("metrics", Page::Metrics)] {
            let mut times = Vec::new();
            for _ in 0..12 {
                let (e, w, h) = page_view(p, "");
                let t = Instant::now();
                ui::render_pixmap_scaled(e, w as u32, h as u32, ui::scale::Scale::new(scale))?;
                times.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            let first = times.remove(0);
            times.sort_by(f64::total_cmp);
            println!("{name} x{scale}: first {first:.2} ms, then {:.2} ms", times[times.len() / 2]);
        }
    }
    Ok(())
}

fn main() -> Result<(), String> {
    ui::tune_heap();
    services::gnome::init();
    if let Some(name) = services::guard::shim_name() {
        std::process::exit(if services::guard::trampoline(&name) == std::process::ExitCode::SUCCESS { 0 } else { 1 });
    }
    services::guard::install();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("bench") {
        return bench();
    }
    nosbar::lock::session_env_init();
    nosbar::lock::point_children_at_session();
    if !args.is_empty() {
        if let Some(v) = ipc::run_client(&args)? {
            println!("{v}");
        }
        return Ok(());
    }
    let _ = (session::is_gnome(), bus::TOPICS, views::POPUPS);
    services::shutdown::install();
    let server = ipc::Server::bind()?;
    let _ = ui::scale::global();
    theme::restore();
    services::start_all();
    server.start().map_err(|e| e.to_string())?;
    let app = ShellApp::with_settings(settings::load());
    // To look at it frame by frame.
    if std::env::var_os("NOTCH_SLOW").is_some() {
        ui::transition::set_duration_factor(4.0);
    }
    ui::run(Demo { app, query: String::new() })
}
