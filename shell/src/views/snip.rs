//! The capture bar (Super+Shift+S) and the bar's recording indicator. The
//! capture itself (overlay, selection, files) is `services::screenshot::snip`;
//! this view only shows the choices and pushes them to it.

use std::sync::atomic::{AtomicBool, Ordering};

use super::{Msg, State};
use crate::services::recorder::take;
use crate::services::sound;
use crate::services::screenshot::record::{self, Audio};
use crate::services::screenshot::snip::{self, Config, Kind, Mode};
use crate::settings::{self as cfg, tr, Val};
use crate::theme::{self as t, bg, fg};
use crate::ui::{self, icons as ic, Align, Color, Edges, Element, FontWeight, Radius, Screen, Style};

pub const WINDOW: &str = snip::WINDOW;
/// `State::ui` keys (they start with the window name, so opening resets them).
const KIND: &str = "snip_kind";
pub(super) const MENU: &str = "snip_menu";
/// Transition names of the bar and of the mode menu.
pub const BAR_NAME: &str = "snip_bar";
const MENU_NAME: &str = "snip_modes";

const MODE_KEY: &str = "other.capture_mode";
const SYSTEM_KEY: &str = "other.capture_system_audio";
const MIC_KEY: &str = "other.capture_mic";
const DELAY_KEY: &str = "other.capture_delay";
const COUNTDOWN_KEY: &str = "recorder.countdown";
const PROJECT_KEY: &str = "recorder.project";
const CAMERA_KEY: &str = "recorder.camera";
const HIDE_KEY: &str = "recorder.hide_controls";
const MIC_DEVICE_KEY: &str = "recorder.mic_device";
const CAMERA_DEVICE_KEY: &str = "recorder.camera_device";
/// The list that hangs from the bar (`Device as i64 + 1`).
const DEVICES: &str = "snip_devices";
/// Out of the way while something is dragged.
const ASIDE: &str = "snip_aside";
const CURSOR_KEY: &str = "other.capture_cursor";
const ADJUST_KEY: &str = "other.capture_adjust";
/// What the delay button goes through, in seconds.
const DELAYS: [u8; 4] = [0, 3, 5, 10];

// Phosphor-Bold, checked against the font's GSUB ligatures.
const SPEAKER: &str = "\u{e44a}";
const SPEAKER_OFF: &str = "\u{e45a}";
const MIC: &str = "\u{e326}";
const MIC_OFF: &str = "\u{e328}";
const X: &str = "\u{e4f6}";
const CARET: &str = "\u{e136}";
const CHECK: &str = "\u{e182}";
const RECORD: &str = "\u{e3ee}";

/// Sizes of the bar (logical px). Fixed widths up to the mode button, so
/// the menu can hang right under it.
const PAD: f32 = 6.0;
const GAP: f32 = 4.0;
const BTN: f32 = 36.0;
const SEG_BTN: f32 = 42.0;
const SEG_PAD: f32 = 3.0;
const MODE_W: f32 = 200.0;
const MENU_W: f32 = 220.0;
const ICON: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Kind(Kind),
    /// Open or close the mode menu.
    Menu,
    Mode(Mode),
    System,
    Mic,
    Close,
    /// GNOME: the next delay, the mouse pointer, adjusting first, and take
    /// what is selected.
    Delay,
    Cursor,
    Adjust,
    Take,
    /// GNOME: a video for the editor or a finished one, the camera, the
    /// controls out of sight, and which microphone or camera.
    Project(bool),
    Camera,
    /// Oneself in a window (`notch::cam`).
    Preview,
    Hide,
    Devices(Device),
    Pick(Device, usize),
    /// Its page of Ajustes, in place of the capture.
    Settings,
    /// Not seen while a selection is dragged (on GNOME the shell does it).
    Aside(bool),
}

/// What there can be more than one of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Mic,
    Camera,
}

impl Device {
    fn key(self) -> &'static str {
        match self {
            Device::Mic => MIC_DEVICE_KEY,
            Device::Camera => CAMERA_DEVICE_KEY,
        }
    }

    /// The ones there are: what is saved of each, and its name.
    pub(super) fn all(self, st: &State) -> Vec<(String, String)> {
        match self {
            Device::Mic => {
                let v = &st.topic("audio_devices")["sources"];
                let of = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
                let mut all: Vec<(String, String)> = Vec::new();
                for s in v.as_array().into_iter().flatten() {
                    // Two jacks of the same card are the same one to record.
                    let device = sound::device_of(s["name"].as_str().unwrap_or_default());
                    if !device.is_empty() && !all.iter().any(|(n, _)| n == device) {
                        all.push((device.to_owned(), of(s, "description")));
                    }
                }
                all
            }
            Device::Camera => cameras().iter().map(|d| (d.name.clone(), d.name.clone())).collect(),
        }
    }

    /// Which of them it is now: the saved one, else the default one. Without
    /// a camera that was chosen no other is turned on.
    pub(super) fn current(self, st: &State, all: &[(String, String)]) -> Option<usize> {
        let saved = self.saved();
        let at = |n: &str| all.iter().position(|(name, _)| name == n);
        match self {
            Device::Mic => at(&saved).or_else(|| st.topic("audio_devices")["default_source"].as_str().map(sound::device_of).and_then(at)).or(Some(0)),
            Device::Camera if saved.is_empty() => Some(0),
            Device::Camera => at(&saved),
        }
    }

    fn saved(self) -> String {
        cfg::with(|s| s.get(self.key()).as_str().map(str::to_owned)).unwrap_or_default()
    }

    /// The one that was chosen, when it is not in `all`: as in it.
    pub(super) fn away(self, all: &[(String, String)]) -> Option<(String, String)> {
        let saved = Some(self.saved()).filter(|s| !s.is_empty() && !all.iter().any(|d| d.0 == *s))?;
        let name = if self == Device::Mic { sound::absent(&saved) } else { saved.clone() };
        Some((saved, name))
    }
}

/// The cameras when the bar or their page of Ajustes opened: it doesn't look for them as it draws.
pub(super) fn cameras() -> std::sync::MutexGuard<'static, Vec<take::Device>> {
    use std::sync::Mutex;
    #[cfg(not(test))]
    let all = {
        static ALL: Mutex<Vec<take::Device>> = Mutex::new(Vec::new());
        &ALL
    };
    // Each test has its own.
    #[cfg(test)]
    let all = {
        thread_local!(static ALL: &'static Mutex<Vec<take::Device>> = Box::leak(Box::default()));
        ALL.with(|all| *all)
    };
    all.lock().unwrap_or_else(|e| e.into_inner())
}

/// The list that is open.
pub(super) fn devices(st: &State) -> Option<Device> {
    [Device::Mic, Device::Camera].into_iter().find(|d| st.ui(DEVICES) == *d as i64 + 1)
}

/// `snip-act …`: the overlay's keys, which the bar never sees.
pub fn parse_act(st: &State, words: &[&str]) -> Option<Act> {
    match words {
        ["mode", m] => Mode::parse(m).map(Act::Mode),
        ["kind"] => Some(Act::Kind(match kind(st) {
            Kind::Photo => Kind::Video,
            Kind::Video => Kind::Photo,
        })),
        ["aside", on @ ("on" | "off")] => Some(Act::Aside(*on == "on")),
        _ => None,
    }
}

pub(super) fn mode_icon(m: Mode) -> &'static str {
    match m {
        Mode::Rectangle => ic::AREA,
        Mode::Window => ic::WINDOW,
        Mode::Full => ic::DISPLAY,
        Mode::Freeform => ic::FREEHAND,
    }
}

pub(super) fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Rectangle => tr("Rectángulo", "Rectangle"),
        Mode::Window => tr("Ventana", "Window"),
        Mode::Full => tr("Pantalla completa", "Full screen"),
        Mode::Freeform => tr("Forma libre", "Freeform"),
    }
}

pub(super) fn kind(st: &State) -> Kind {
    if st.ui(KIND) == 1 {
        Kind::Video
    } else {
        Kind::Photo
    }
}

/// How much of the bar is seen.
pub(super) fn presence(st: &State) -> f32 {
    ui::tween::value("snip/aside", if st.ui(ASIDE) == 0 { 1.0 } else { 0.0 }, 120)
}

/// The mode menu is open.
pub fn menu_open(st: &State) -> bool {
    st.ui(MENU) != 0
}

pub(super) fn saved_mode() -> Mode {
    cfg::with(|s| s.get(MODE_KEY).as_str().and_then(Mode::parse)).unwrap_or_default()
}

pub(super) fn saved_audio() -> Audio {
    cfg::with(|s| Audio {
        system: s.get(SYSTEM_KEY).as_bool().unwrap_or(true),
        mic: s.get(MIC_KEY).as_bool().unwrap_or(false),
    })
}

/// What the capture session has to know, from the settings and the bar.
pub fn config(st: &State) -> Config {
    Config {
        mode: saved_mode(),
        kind: kind(st),
        audio: saved_audio(),
        delay: cfg::with(|s| s.get(delay_key(st)).as_int()).unwrap_or(0).clamp(0, 10) as u8,
        cursor: flag(CURSOR_KEY),
        adjust: flag(ADJUST_KEY),
        project: flag(PROJECT_KEY),
        camera: flag(CAMERA_KEY),
        hide: flag(HIDE_KEY),
        covers: covers(st),
    }
}

/// How far down this bar comes, in any style: nothing goes under it.
fn covers(st: &State) -> u16 {
    if super::notch::on() {
        return super::notch::capture::TALL as u16;
    }
    let top = if st.pos == super::BarPos::Top { super::popup_spacer_top() } else { 0.0 };
    // The taller of the two styles, with its margin.
    (top + 72.0) as u16
}

/// On GNOME a video counts down on its own.
fn delay_key(st: &State) -> &'static str {
    if kind(st) == Kind::Video && crate::services::gnome::offers("grabadora.empieza") { COUNTDOWN_KEY } else { DELAY_KEY }
}

fn flag(key: &'static str) -> bool {
    cfg::with(|s| s.get(key).as_bool()).unwrap_or(false)
}

/// The bar was shown for the running session (so closing it cancels).
static SHOWN: AtomicBool = AtomicBool::new(false);

/// The session asked for the bar.
pub fn shown(st: &mut State) {
    SHOWN.store(true, Ordering::Relaxed);
    if let Some(k) = snip::take_kind() {
        st.ui.insert(KIND, i64::from(k == Kind::Video));
    }
    if crate::services::gnome::offers("grabadora.empieza") {
        *cameras() = take::devices();
    }
    snip::configure(config(st));
}

/// The session put the bar away by itself: it may still be waiting (a delay).
pub fn done() {
    SHOWN.store(false, Ordering::Relaxed);
}

/// Called with the window list: whatever closed the bar (another popup,
/// close-all from the lockscreen) also ends the capture.
pub fn check_closed(st: &State) {
    if !st.open.contains(WINDOW) && SHOWN.swap(false, Ordering::Relaxed) {
        snip::cancel();
    }
}

/// A click on the bar. Changes that are settings come back as messages.
pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let push = |st: &State, mode: Option<Mode>, audio: Option<Audio>| {
        let mut c = config(st);
        c.mode = mode.unwrap_or(c.mode);
        c.audio = audio.unwrap_or(c.audio);
        snip::configure(c);
    };
    match act {
        Act::Kind(k) => {
            st.ui.insert(KIND, i64::from(k == Kind::Video));
            st.ui.remove(MENU);
            st.ui.remove(DEVICES);
            push(st, None, None);
            Vec::new()
        }
        Act::Menu => {
            let open = st.ui(MENU) == 0;
            st.ui.insert(MENU, i64::from(open));
            Vec::new()
        }
        Act::Mode(m) => {
            st.ui.remove(MENU);
            push(st, Some(m), None);
            if m == Mode::Full {
                snip::fire();
            }
            vec![Msg::Setting(MODE_KEY, Val::Str(m.key().into()))]
        }
        Act::System | Act::Mic => {
            let mut a = saved_audio();
            let (key, on) = if act == Act::System {
                a.system = !a.system;
                (SYSTEM_KEY, a.system)
            } else {
                a.mic = !a.mic;
                (MIC_KEY, a.mic)
            };
            push(st, None, Some(a));
            vec![Msg::Setting(key, Val::Bool(on))]
        }
        Act::Preview => {
            let on = flag(take::PREVIEW);
            vec![Msg::Setting(take::PREVIEW, Val::Bool(!on))]
        }
        Act::Close => {
            snip::cancel();
            vec![Msg::Close(WINDOW)]
        }
        Act::Settings => {
            snip::cancel();
            vec![Msg::Close(WINDOW), Msg::Run(["settings", "open", "recorder"].map(str::to_owned).into())]
        }
        Act::Take => {
            snip::accept();
            Vec::new()
        }
        Act::Aside(on) => {
            st.ui.insert(ASIDE, i64::from(on));
            Vec::new()
        }
        Act::Devices(d) => {
            let open = if devices(st) == Some(d) { 0 } else { d as i64 + 1 };
            st.ui.insert(DEVICES, open);
            Vec::new()
        }
        Act::Pick(d, i) => {
            st.ui.remove(DEVICES);
            let Some((name, _)) = d.all(st).into_iter().nth(i) else { return Vec::new() };
            // Choosing one is wanting it.
            let on = if d == Device::Mic { saved_audio().mic } else { flag(CAMERA_KEY) };
            let mut out = vec![Msg::Setting(d.key(), Val::Str(name))];
            if !on {
                out.extend(update(st, if d == Device::Mic { Act::Mic } else { Act::Camera }));
            }
            out
        }
        Act::Project(on) => {
            st.ui.remove(DEVICES);
            snip::configure(Config { project: on, ..config(st) });
            vec![Msg::Setting(PROJECT_KEY, Val::Bool(on))]
        }
        Act::Delay | Act::Cursor | Act::Adjust | Act::Camera | Act::Hide => {
            let mut c = config(st);
            let set = match act {
                Act::Delay => {
                    let i = DELAYS.iter().position(|d| *d == c.delay).unwrap_or(0);
                    c.delay = DELAYS[(i + 1) % DELAYS.len()];
                    Msg::Setting(delay_key(st), Val::Int(c.delay.into()))
                }
                Act::Cursor => {
                    c.cursor = !c.cursor;
                    Msg::Setting(CURSOR_KEY, Val::Bool(c.cursor))
                }
                Act::Camera => {
                    c.camera = !c.camera;
                    Msg::Setting(CAMERA_KEY, Val::Bool(c.camera))
                }
                Act::Hide => {
                    c.hide = !c.hide;
                    Msg::Setting(HIDE_KEY, Val::Bool(c.hide))
                }
                _ => {
                    c.adjust = !c.adjust;
                    Msg::Setting(ADJUST_KEY, Val::Bool(c.adjust))
                }
            };
            snip::configure(c);
            vec![set]
        }
    }
}

// ---------------------------------------------------------------- view

fn ph(glyph: &str, size: f32) -> Element<Msg> {
    ui::text(glyph).with(|s| {
        s.font_size = Some(size * 1.05);
        s.font = Some(ui::Font::Icons);
        s.font_weight = Some(FontWeight::Normal);
    })
}

/// Fill of a control that is on: the foreground with Aylur's colors, the
/// accent with Midnight's (like the quick settings).
fn on_fill() -> Color {
    if t::midnight() {
        t::accent()
    } else {
        fg()
    }
}

/// Icon button; `on` = filled. Named `key` for the transitions.
fn icon_button(glyph: &str, on: bool, w: f32, radius: f32, msg: Msg, key: &str) -> Element<Msg> {
    icon_button_on(glyph, on, if on { on_fill() } else { Color::TRANSPARENT }, w, radius, msg, key)
}

/// `icon_button` over `fill` (transparent: the photo/video pill behind it).
fn icon_button_on(glyph: &str, on: bool, fill: Color, w: f32, radius: f32, msg: Msg, key: &str) -> Element<Msg> {
    let center = ph(glyph, ICON).halign(Align::Center).valign(Align::Center).expand(true);
    ui::row(vec![center])
        .with(|s| {
            s.width = Some(w);
            s.height = Some(if w == SEG_BTN { BTN - 2.0 * SEG_PAD } else { BTN });
            s.radius = Radius::all(radius);
            s.background = Some(fill);
            s.color = Some(if on { bg() } else { fg() });
        })
        .hover(Style {
            background: Some(if on { on_fill().transparentize(0.12) } else { t::hover() }),
            ..Style::new()
        })
        .pressed(Style {
            background: Some(if on { on_fill().transparentize(0.22) } else { fg().transparentize(0.76) }),
            ..Style::new()
        })
        .valign(Align::Center)
        .on_click(msg)
        .key(key.to_string())
        .transition(key.to_string())
}

/// Photo/video switch: the filled pill is a box of its own behind the two
/// icons, so it slides from one to the other.
fn kind_toggle(k: Kind) -> Element<Msg> {
    let seg = |glyph, this: Kind, tip: &str, key: &str| {
        let on = k == this;
        let mut b = icon_button_on(glyph, on, Color::TRANSPARENT, SEG_BTN, BTN / 2.0 - SEG_PAD, Msg::Snip(Act::Kind(this)), key)
            .tooltip(tip);
        if on {
            // Pointer over the chosen one: nothing to do there.
            b.hover = None;
            b.pressed = None;
        }
        b
    };
    let pill = ui::row(vec![])
        .with(|s| {
            s.width = Some(SEG_BTN);
            s.height = Some(BTN - 2.0 * SEG_PAD);
            s.radius = Radius::all(BTN / 2.0 - SEG_PAD);
            s.background = Some(on_fill());
            s.margin.left = if k == Kind::Video { SEG_BTN } else { 0.0 };
        })
        .halign(Align::Start)
        .valign(Align::Center)
        .transition("snip_kind_pill");
    let segments = ui::row(vec![
        seg(ic::PHOTO, Kind::Photo, tr("Foto", "Photo"), "snip_photo"),
        seg(ic::VIDEO, Kind::Video, tr("Video", "Video"), "snip_video"),
    ]);
    ui::overlay(vec![pill, segments])
        .with(|s| {
            s.background = Some(t::widget_bg());
            s.radius = Radius::all(BTN / 2.0);
            s.padding = Edges::all(SEG_PAD);
        })
        .valign(Align::Center)
        .transition("snip_kind")
}

fn mode_button(m: Mode, open: bool) -> Element<Msg> {
    let (normal, hover, _) = t::button(true, BTN / 2.0);
    ui::row(vec![
        ph(mode_icon(m), ICON).valign(Align::Center),
        ui::text(mode_name(m)).halign(Align::Start).valign(Align::Center).expand(true),
        ph(CARET, 14.0).valign(Align::Center).with(|s| s.color = Some(t::muted())),
    ])
    .spacing(8.0)
    .style(normal)
    .hover(hover)
    .with(|s| {
        s.width = Some(MODE_W);
        s.height = Some(BTN);
        s.padding = Edges::vh(0.0, 14.0);
        if open {
            s.background = Some(t::hover());
        }
    })
    .valign(Align::Center)
    .on_click(Msg::Snip(Act::Menu))
    .key("snip_mode")
    .transition("snip_mode")
}

fn menu(current: Mode) -> Element<Msg> {
    let rows = Mode::ALL
        .into_iter()
        .map(|m| {
            let (normal, hover, _) = t::button(true, 12.0);
            ui::row(vec![
                ph(mode_icon(m), ICON).valign(Align::Center),
                ui::text(mode_name(m)).halign(Align::Start).valign(Align::Center).expand(true),
                ph(CHECK, 14.0).valign(Align::Center).visible(m == current),
            ])
            .spacing(10.0)
            .style(normal)
            .hover(hover)
            .with(|s| {
                s.padding = Edges::vh(9.0, 12.0);
                if m == current {
                    s.background = Some(t::hover());
                }
            })
            .on_click(Msg::Snip(Act::Mode(m)))
            .key(format!("snip_mode_{}", m.key()))
            .transition(format!("snip_mode_{}", m.key()))
        })
        .collect();
    let left = t::WM_GAPS + PAD + 2.0 * (SEG_BTN + SEG_PAD) + GAP;
    ui::column(rows)
        .spacing(2.0)
        .style(t::floating_widget(true, PAD))
        .with(|s| {
            s.width = Some(MENU_W);
            s.radius = Radius::all(18.0);
            s.margin = Edges::trbl(0.0, 0.0, t::WM_GAPS, left);
        })
        .halign(Align::Start)
        .transition(MENU_NAME)
}

fn divider(name: &str) -> Element<Msg> {
    ui::row(vec![])
        .transition(name.to_string())
        .with(|s| {
            s.width = Some(1.0);
            s.height = Some(BTN * 0.55);
            s.background = Some(fg().transparentize(0.82));
            s.margin = Edges::vh(0.0, 2.0);
        })
        .valign(Align::Center)
}

/// The floating bar, top center of the monitor under the pointer.
pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    let k = kind(st);
    let mode = saved_mode();
    let open = st.ui(MENU) != 0;
    let mut items = vec![kind_toggle(k), mode_button(mode, open)];
    if k == Kind::Video {
        let a = saved_audio();
        items.push(divider("snip_divider_audio"));
        items.push(
            icon_button(if a.system { SPEAKER } else { SPEAKER_OFF }, a.system, BTN, BTN / 2.0, Msg::Snip(Act::System), "snip_system")
                .tooltip(tr("Audio del sistema", "System audio")),
        );
        items.push(
            icon_button(if a.mic { MIC } else { MIC_OFF }, a.mic, BTN, BTN / 2.0, Msg::Snip(Act::Mic), "snip_mic")
                .tooltip(tr("Micrófono", "Microphone")),
        );
        items.push(divider("snip_divider_close"));
    }
    items.push(icon_button(X, false, BTN, BTN / 2.0, Msg::Snip(Act::Close), "snip_close").tooltip(tr("Cerrar", "Close")));
    // Everything inside is named: the bar itself only carries its
    // background, which stretches when video adds the audio buttons.
    let bar = ui::row(items)
        .spacing(GAP)
        .style(t::floating_widget(true, PAD))
        .with(|s| s.font_size = Some(t::FONT_SIZE))
        .halign(Align::Start)
        .transition(BAR_NAME);
    let mut parts = vec![bar];
    if open {
        parts.push(menu(mode));
    }
    let top = if st.pos == super::BarPos::Top { super::popup_spacer_top() } else { 0.0 };
    ui::column(parts)
        .with(|s| s.margin.top = top + 4.0)
        .halign(Align::Center)
        .valign(Align::Start)
}

// ---------------------------------------------------------------- bar indicator

/// Red pill with the time while a video records; a click stops it.
pub fn indicator(st: &State, vertical: bool) -> Option<Element<Msg>> {
    let rec = st.topic(record::TOPIC);
    // The top bar has its own, with pause and stop (`notch::bar_live`).
    if rec["active"].as_bool() != Some(true) || super::notch::on() {
        return None;
    }
    let time = record::clock(rec["elapsed"].as_u64().unwrap_or(0));
    let em = t::FONT_SIZE;
    let dot = ph(RECORD, em * 1.15).halign(Align::Center).valign(Align::Center);
    let child = if vertical {
        ui::column(vec![dot, ui::rotated_text(time, 90.0)])
            .spacing(6.0)
            .with(|s| s.padding = Edges::vh(9.0, 5.0))
    } else {
        ui::row(vec![dot, ui::text(time).valign(Align::Center)])
            .spacing(6.0)
            .with(|s| s.padding = Edges::vh(0.0, 10.0))
    };
    let red = t::red();
    Some(
        ui::row(vec![child.expand(true)])
            .with(|s| {
                s.background = Some(red);
                s.color = Some(Color::hex(0x171717));
                s.radius = Radius::all(t::PANEL_BUTTON_RADIUS);
            })
            .hover(Style {
                background: Some(red.transparentize(0.15)),
                ..Style::new()
            })
            .pressed(Style {
                background: Some(red.transparentize(0.3)),
                ..Style::new()
            })
            .on_click(Msg::Run(vec!["screenshot".into(), "record".into(), "stop".into()]))
            .on_release()
            .key("rec_indicator")
            .tooltip(tr("Detener grabación", "Stop recording")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::App as _;
    use crate::views::ShellApp;

    /// The session's config is one for the whole process.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn bar_choices_reach_the_session_and_the_settings() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = ShellApp::new();
        let st = &mut app.st;
        assert_eq!(kind(st), Kind::Photo);
        update(st, Act::Kind(Kind::Video));
        assert_eq!(kind(st), Kind::Video);
        assert_eq!(snip::config().kind, Kind::Video);
        update(st, Act::Menu);
        assert_eq!(st.ui(MENU), 1);
        let msgs = update(st, Act::Mode(Mode::Freeform));
        assert_eq!(st.ui(MENU), 0);
        assert_eq!(snip::config().mode, Mode::Freeform);
        assert!(matches!(&msgs[..], [Msg::Setting(MODE_KEY, Val::Str(v))] if v == "freeform"));
        // Default audio: system on, mic off. Each toggle flips one.
        let msgs = update(st, Act::Mic);
        assert!(matches!(&msgs[..], [Msg::Setting(MIC_KEY, Val::Bool(true))]));
        assert_eq!(snip::config().audio, Audio { system: true, mic: true });
        let msgs = update(st, Act::System);
        assert!(matches!(&msgs[..], [Msg::Setting(SYSTEM_KEY, Val::Bool(false))]));
        assert!(matches!(&update(st, Act::Close)[..], [Msg::Close(WINDOW)]));
    }

    #[test]
    fn gnome_choices_reach_the_session() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = ShellApp::new();
        let st = &mut app.st;
        let msgs = update(st, Act::Delay);
        assert!(matches!(&msgs[..], [Msg::Setting(DELAY_KEY, Val::Int(3))]));
        assert_eq!(snip::config().delay, 3);
        assert!(matches!(&update(st, Act::Cursor)[..], [Msg::Setting(CURSOR_KEY, Val::Bool(true))]));
        assert!(matches!(&update(st, Act::Adjust)[..], [Msg::Setting(ADJUST_KEY, Val::Bool(true))]));
        assert_eq!(parse_act(st, &["mode", "window"]), Some(Act::Mode(Mode::Window)));
        assert_eq!(parse_act(st, &["kind"]), Some(Act::Kind(Kind::Video)));
        assert_eq!(parse_act(st, &["nothing"]), None);
    }

    #[test]
    fn the_bar_steps_aside_while_something_is_dragged() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        assert_eq!(presence(st), 1.0);
        for (word, seen) in [("on", 0.0), ("off", 1.0)] {
            let act = parse_act(st, &["aside", word]).unwrap();
            assert!(update(st, act).is_empty());
            // Not at once, and only this.
            let _ = presence(st);
            assert_eq!((st.ui(ASIDE) == 1, st.ui(MENU)), (seen == 0.0, 0));
        }
        update(st, Act::Aside(true));
        // It opens where it can be seen.
        app.on_command(&["snip-open".to_string()]).0.unwrap();
        assert_eq!(app.st.ui(ASIDE), 0);
    }

    #[test]
    fn indicator_only_while_recording() {
        let mut app = ShellApp::new();
        let st = &mut app.st;
        assert!(indicator(st, true).is_none());
        st.topics.insert(record::TOPIC, serde_json::json!({"active": true, "elapsed": 75}));
        for vertical in [true, false] {
            // It ends the recording for good: it can be let go of outside.
            assert_eq!(crate::ui::acts_on(&indicator(st, vertical).unwrap(), "rec_indicator", 1), crate::ui::Acts::Release);
        }
        st.topics.insert(record::TOPIC, serde_json::json!({"active": false}));
        assert!(indicator(st, false).is_none());
    }
}
