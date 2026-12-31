//! The capture bar on GNOME: the notch, grown to hold the choices. Same
//! messages as the other styles (`views::snip`), one icon per mode instead
//! of a menu, plus the delay, the mouse pointer and adjusting before taking.

use super::super::snip::{self, Act, Device};
use super::super::{mic, Msg, State};
use super::frame;
use super::kit::{self as k, g, ic};
use crate::services::screenshot::snip::{Config, Kind, Mode, TOPIC};
use crate::settings::tr;
use crate::theme;
use crate::ui::icon_motion::{NUDGE_DOWN, POP, QUARTER_TURN};
use crate::ui::{self, Align, Color, Edges, Element, Radius, Screen, Style};

/// The buttons and the air of the tools and power pages.
const SIZE: f32 = k::TOGGLE;
/// All of the bar, from the edge of the screen.
pub const TALL: f32 = SIZE + 2.0 * frame::PAD;
/// Between two groups: the line and its air.
const BREAK: f32 = 25.0;

/// The caret of what there is more than one of, against its button.
const CARET: f32 = 16.0;
const LIST: f32 = 300.0;

fn act(a: Act) -> Msg {
    Msg::Snip(a)
}

/// A button: accent when it is what comes next.
fn button(icon: &str, on: bool, tip: &str, name: &str, a: Act) -> Element<Msg> {
    k::ghost(icon, on, SIZE, act(a)).with(|s| s.radius = Radius::all(k::RADIUS)).tooltip(tip).key(name.to_owned()).transition(name.to_owned())
}

/// On or off: tinted when on, so it never competes with the chosen mode.
fn toggle(child: Element<Msg>, on: bool, tip: &str, name: &str, a: Act) -> Element<Msg> {
    ui::row(vec![child.expand(true)])
        .with(|s| {
            s.width = Some(SIZE);
            s.height = Some(SIZE);
            s.radius = Radius::all(k::RADIUS);
            s.fill(match on {
                true if theme::is_glass() => k::gel(),
                true => k::accent_soft().into(),
                false => Color::TRANSPARENT.into(),
            });
            s.color = Some(if !on { k::text() } else if theme::is_glass() { k::on_accent() } else { k::accent() });
        })
        .hover({
            let mut s = Style::new();
            s.fill(if !on { k::common_hover().into() } else if theme::is_glass() { k::gel() } else { k::accent_soft().into() });
            s
        })
        .on_click(act(a))
        .tooltip(tip)
        .key(name.to_owned())
        .transition(name.to_owned())
}

fn icon(code: &str) -> Element<Msg> {
    // As big as the ones of `k::ghost`.
    k::glyph(code, (SIZE * 0.45).round())
}

fn mode_icon(m: Mode) -> &'static str {
    match m {
        Mode::Rectangle => ic::AREA,
        Mode::Window => ic::WINDOW,
        Mode::Full => ic::DISPLAY,
        Mode::Freeform => ic::FREEHAND,
    }
}

/// The seconds it waits, in its clock. The settings can have others than the
/// ones the button goes through.
fn delay(n: u8) -> Element<Msg> {
    icon(match n {
        0 => ic::COUNTDOWN,
        3 => ic::COUNTDOWN_3,
        5 => ic::COUNTDOWN_5,
        10 => ic::COUNTDOWN_10,
        n => return k::bold(format!("{n} s")).halign(Align::Center).valign(Align::Center),
    })
}

/// More of one kind than the default one.
#[derive(Default)]
struct More {
    /// How loud it is now, under its icon.
    level: Option<mic::Level>,
    mics: bool,
    /// None: there is no camera.
    cameras: Option<bool>,
    /// The camera is on, and its window has a button after it.
    preview: bool,
}

/// Its caret, which opens the list of them.
fn caret(d: Device, name: &str) -> Element<Msg> {
    ui::row(vec![k::glyph(g::CARET_DOWN, 10.0).moves(NUDGE_DOWN).expand(true)])
        .with(|s| {
            s.width = Some(CARET);
            s.height = Some(SIZE);
            s.radius = Radius::all(CARET / 2.0);
            s.color = Some(k::text2());
        })
        .hover(Style { background: Some(k::common_hover()), color: Some(k::text()), ..Style::new() })
        .on_click(act(Act::Devices(d)))
        .key(name.to_owned())
}

/// The groups of buttons, and how wide each one is.
fn choices(c: &Config, ready: bool, more: &More) -> Vec<(f32, Element<Msg>)> {
    let video = c.kind == Kind::Video;
    let one = |name, on, cells: Vec<_>| (across(cells.len()), k::icons(name, on, (SIZE, k::GAP), cells));
    let kinds = vec![
        (ic::PHOTO, tr("Foto", "Photo"), "snip_photo".into(), act(Act::Kind(Kind::Photo))),
        (ic::VIDEO, tr("Video", "Video"), "snip_video".into(), act(Act::Kind(Kind::Video))),
    ];
    let kinds = one("snip_kind_pill", usize::from(video), kinds);
    let modes = Mode::ALL.map(|m| (mode_icon(m), snip::mode_name(m), snip::mode_name(m).to_owned(), act(Act::Mode(m))));
    let modes = one("snip_mode_pill", Mode::ALL.iter().position(|m| *m == c.mode).unwrap_or(0), modes.into());
    let project = video && c.project;
    let mut carets = 0;
    let mut extras = vec![toggle(delay(c.delay), c.delay > 0, tr("Retardo", "Delay"), "snip_delay", Act::Delay)];
    if !project {
        // The editor has it apart.
        extras.push(toggle(icon(if c.cursor { ic::POINTER } else { ic::POINTER_OFF }), c.cursor, tr("Puntero", "Pointer"), "snip_cursor", Act::Cursor));
    }
    if video {
        let (s, m) = (c.audio.system, c.audio.mic);
        let face = icon(if s { ic::SYSTEM_SOUND } else { ic::SYSTEM_SOUND_OFF });
        extras.push(toggle(face, s, tr("Audio del sistema", "System audio"), "snip_system", Act::System));
        let face = icon(if m { ic::MIC } else { ic::MIC_OFF });
        let face = match more.level.filter(|_| m) {
            Some(level) => {
                let line = mic::line(level).halign(Align::Center).valign(Align::End).with(|s| {
                    s.width = Some(24.0);
                    s.margin.bottom = 6.0;
                });
                ui::overlay(vec![face, line])
            }
            None => face,
        };
        let mic = toggle(face, m, tr("Micrófono", "Microphone"), "snip_mic", Act::Mic);
        let mut with = |e: Element<Msg>, more: bool, d: Device, name: &str| {
            carets += usize::from(more);
            if more { ui::row(vec![e, caret(d, name)]) } else { e }
        };
        extras.push(with(mic, project && more.mics, Device::Mic, "snip_mics"));
        if let Some(several) = more.cameras.filter(|_| project) {
            let face = icon(if c.camera { ic::WEBCAM } else { ic::WEBCAM_OFF });
            let camera = toggle(face, c.camera, tr("Cámara", "Camera"), "snip_camera", Act::Camera);
            extras.push(with(camera, several, Device::Camera, "snip_cameras"));
            if c.camera {
                let seen = super::cam::wanted();
                let face = icon(if seen { ic::SELF_VIEW } else { ic::SELF_VIEW_OFF });
                extras.push(toggle(face, seen, tr("Verme", "Self view"), "snip_preview", Act::Preview));
            }
        }
        if project {
            // Lit when they will be seen, like the others: the setting says the opposite.
            let face = icon(if c.hide { ic::CONTROLS_HIDDEN } else { ic::CONTROLS });
            extras.push(toggle(face, !c.hide, tr("Mostrar los controles", "Show the controls"), "snip_controls", Act::Hide));
        }
    } else {
        extras.push(toggle(icon(ic::ADJUST), c.adjust, tr("Ajustar antes", "Adjust first"), "snip_adjust", Act::Adjust));
    }
    let mut end = Vec::new();
    if ready {
        let (glyph, tip) = if video { (ic::RECORD, tr("Grabar", "Record")) } else { (g::CHECK, tr("Tomar", "Take")) };
        end.push(button(glyph, true, tip, "snip_take", Act::Take).moves(POP));
    }
    if video {
        end.push(button(ic::SETTINGS, false, tr("Ajustes", "Settings"), "snip_settings", Act::Settings));
    }
    end.push(button(g::X, false, tr("Cerrar", "Close"), "snip_close", Act::Close).moves(QUARTER_TURN));
    let row = |e: Vec<_>, carets: usize| (across(e.len()) + carets as f32 * CARET, ui::row(e).spacing(k::GAP));
    let mut out = vec![kinds, modes];
    if video {
        let what = vec![
            (ic::PROJECT, tr("Para editar", "For editing"), "snip_project".into(), act(Act::Project(true))),
            (ic::QUICK_VIDEO, tr("Video directo", "Quick video"), "snip_quick".into(), act(Act::Project(false))),
        ];
        out.push(one("snip_what_pill", usize::from(!c.project), what));
    }
    out.extend([row(extras, carets), row(end, 0)]);
    out
}

/// `n` buttons in a row.
fn across(n: usize) -> f32 {
    n as f32 * (SIZE + k::GAP) - k::GAP
}

/// Where the button of `d` is, from the middle of a bar `width` long that ends
/// in a group of `end`: after the microphone come the camera, its window and
/// the controls.
fn under(d: Device, more: &More, width: f32, end: f32) -> f32 {
    let right = width / 2.0 - end - BREAK - SIZE - k::GAP;
    let pair = |several: bool| SIZE + if several { CARET } else { 0.0 };
    let window = if more.preview { SIZE + k::GAP } else { 0.0 };
    match (d, more.cameras) {
        (Device::Camera, several) => right - window - pair(several == Some(true)) / 2.0,
        (Device::Mic, None) => right - pair(more.mics) / 2.0,
        (Device::Mic, Some(several)) => right - window - pair(several) - k::GAP - pair(more.mics) / 2.0,
    }
}

/// The microphones or the cameras, under the bar.
fn list(st: &State, d: Device) -> Element<Msg> {
    let all = d.all(st);
    let now = d.current(st, &all);
    let row = |(i, (_, name)): (usize, &(String, String))| {
        let on = Some(i) == now;
        let check = k::glyph(g::CHECK, 14.0).valign(Align::Center).with(|s| {
            s.color = Some(if theme::is_glass() { k::accent_ink() } else { k::accent() });
            s.opacity = f32::from(on);
        });
        let name = k::label(name.as_str(), k::BODY, if on { ui::FontWeight::Bold } else { ui::FontWeight::Normal });
        k::row(vec![name.valign(Align::Center).expand(true), check], false, 36.0, act(Act::Pick(d, i))).key(format!("snip_device_{i}"))
    };
    ui::column(all.iter().enumerate().map(row).collect()).spacing(2.0).halign(Align::Center).with(|s| {
        s.width = Some(LIST);
        s.fill(k::surface());
        s.radius = Radius::all(k::RADIUS_OUT);
        s.shadows = k::shadows();
        s.padding = Edges::all(8.0);
        s.margin.top = 8.0;
        s.color = Some(k::text());
    })
}

/// On glass it comes out of the closed notch, whole, and what is on it when there is room:
/// one that fades in lets what that notch says be read through it, in the picture of the
/// screen that is under it.
const COMES: &str = "snip/comes";
const COMES_MS: u32 = 190;
/// From this much of its way on.
const SAYS: f32 = 0.9;
/// It opens. False: it comes as always.
pub(in crate::views) fn comes() -> bool {
    if !theme::is_glass() {
        return false;
    }
    ui::tween::glide(COMES, 0.0, 1.0, COMES_MS);
    true
}
/// Its width, height and corners, with that much of its way done.
fn grown(st: &State, screen: Screen, k: f32, wide: f32) -> (f32, f32, f32) {
    let (w, h) = if super::top() { (super::bar::closed_at(st, screen).1, super::bar::CLOSED.1) } else { (wide * 0.7, 0.0) };
    let to = |from: f32, to: f32| from + (to - from) * k;
    (to(w.min(wide), wide), to(h, TALL), to(h / 2.0, k::RADIUS_OUT))
}

pub fn view(st: &State, screen: Screen) -> Element<Msg> {
    view_of(st, screen, &snip::config(st))
}

pub(super) fn view_of(st: &State, screen: Screen, c: &Config) -> Element<Msg> {
    // The only one is still something to choose when it is not the chosen one.
    let several = |d: Device| {
        let all = d.all(st);
        all.len() > 1 || d.current(st, &all).is_none()
    };
    let more = More { level: Some(mic::level(st)), mics: several(Device::Mic), cameras: (!Device::Camera.all(st).is_empty()).then(|| several(Device::Camera)), preview: c.camera };
    let groups = choices(c, st.topic(TOPIC)["ready"] == true, &more);
    let width: f32 = groups.iter().map(|(w, _)| *w).sum::<f32>() + BREAK * (groups.len() - 1) as f32;
    let end = groups.last().map_or(0.0, |(w, _)| *w);
    let mut out = Vec::new();
    for (i, (_, group)) in groups.into_iter().enumerate() {
        if i > 0 {
            let side = (BREAK - 1.0) / 2.0;
            out.push(k::vline().valign(Align::Center).with(|s| {
                s.height = Some(24.0);
                s.margin = Edges::vh(0.0, side);
            }));
        }
        out.push(group);
    }
    let pad = frame::PAD;
    let wide = width + 2.0 * pad;
    let row = ui::row(out);
    let comes = ui::tween::value(COMES, 1.0, 0);
    let (row, (w, h, r)) = if comes < 1.0 { (row.with(|s| s.opacity = ((comes - SAYS) / (1.0 - SAYS)).max(0.0)), grown(st, screen, comes, wide)) } else { (row, (wide, TALL, k::RADIUS_OUT)) };
    let bar = frame::hanging(row, w, h, r, Edges::all(pad));
    // Over the notch, which would show beside it.
    let at = frame::middle(st, screen);
    let bar = frame::hung_at(bar, at, w, screen.width as f32);
    // A part of the picture, not all of it: that one doesn't grow.
    let mut parts = vec![bar.transition(snip::BAR_NAME)];
    parts.extend(snip::devices(st).map(|d| frame::hung_at(list(st, d), at + under(d, &more, width, end), LIST, screen.width as f32)));
    ui::column(parts).with(|s| s.opacity = snip::presence(st))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::screenshot::record::Audio;

    /// On glass what it is over is never read through it: from its first frame it is whole,
    /// as big as the closed notch, and nothing in it is seen until it has its size.
    #[test]
    fn on_glass_it_comes_whole_out_of_the_notch() {
        use crate::theme::{scoped_palette, Palette};
        let (screen, app) = (Screen { width: 2048, height: 1280 }, super::super::super::ShellApp::new());
        let st = &app.st;
        let t0 = std::time::Instant::now();
        ui::transition::set_motion(ui::transition::Motion::Full);
        let mut last = (0.0, 0.0);
        let bar = |el: &Element<Msg>| {
            let ui::Kind::Box { children, .. } = &el.kind else { panic!("a column") };
            let ui::Kind::Box { children: inside, .. } = &children[0].kind else { panic!("a bar") };
            (el.style.opacity * children[0].style.opacity, (children[0].style.width.unwrap(), children[0].style.height.unwrap()), inside[0].style.opacity)
        };
        scoped_palette(Some(Palette::Nosbar));
        assert!(!comes(), "with ink it is as it was");
        ui::transition::set_now(Some(t0));
        let end = bar(&view(st, screen));
        scoped_palette(Some(Palette::Glass));
        assert!(comes());
        for ms in (0..=u64::from(COMES_MS)).step_by(5) {
            ui::transition::set_now(Some(t0 + std::time::Duration::from_millis(ms)));
            let (there, size, says) = bar(&view(st, screen));
            assert_eq!(there, 1.0, "{ms} ms: something is read through it");
            assert!(size.0 >= last.0 && size.1 >= last.1, "{ms} ms: {last:?} -> {size:?}");
            assert!(says == 0.0 || size.0 >= end.1 .0 * 0.9, "{ms} ms: {says} at {size:?}");
            last = size;
        }
        assert_eq!(bar(&view(st, screen)), end, "and it ends as it always was");
        ui::tween::forget("snip");
        ui::transition::set_now(None);
        scoped_palette(None);
    }

    /// Buttons in each group (a caret is not one).
    fn count(c: &Config, ready: bool, more: More) -> Vec<usize> {
        choices(c, ready, &more).iter().map(|(w, _)| ((w + k::GAP) / (SIZE + k::GAP)) as usize).collect()
    }
    const PLAIN: More = More { level: None, mics: false, cameras: None, preview: false };

    #[test]
    fn video_trades_adjusting_for_the_audio_sources() {
        let mut c = Config::default();
        assert_eq!(count(&c, false, PLAIN), [2, 4, 3, 1]);
        c.kind = Kind::Video;
        c.audio = Audio { system: true, mic: false };
        assert_eq!(count(&c, false, PLAIN), [2, 4, 2, 4, 2]);
        assert_eq!(count(&c, true, PLAIN), [2, 4, 2, 4, 3]);
    }

    #[test]
    fn a_project_has_the_camera_and_which_microphone() {
        let mut c = Config { kind: Kind::Video, project: true, ..Config::default() };
        // The pointer goes apart; the controls can hide.
        assert_eq!(count(&c, false, PLAIN), [2, 4, 2, 4, 2]);
        assert_eq!(count(&c, false, More { mics: true, cameras: Some(true), ..More::default() }), [2, 4, 2, 5, 2]);
        let has = |c: &Config, key: &str| {
            let more = More { mics: true, cameras: Some(true), preview: c.camera, ..More::default() };
            choices(c, false, &more).iter_mut().any(|(_, e)| ui::keyed_mut(e, key).is_some())
        };
        assert!(has(&c, "snip_mics") && has(&c, "snip_cameras") && has(&c, "snip_controls") && !has(&c, "snip_cursor"));
        // Each list hangs from its own button, the last ones before the controls.
        let more = More { mics: true, cameras: Some(true), ..More::default() };
        let groups = choices(&c, false, &more);
        let width: f32 = groups.iter().map(|(w, _)| *w).sum::<f32>() + BREAK * (groups.len() - 1) as f32;
        let end = groups.last().unwrap().0;
        let (mic, camera) = (under(Device::Mic, &more, width, end), under(Device::Camera, &more, width, end));
        assert_eq!(camera - mic, SIZE + CARET + k::GAP);
        assert_eq!(width / 2.0 - camera, end + BREAK + SIZE + k::GAP + (SIZE + CARET) / 2.0);
        // Lit with the whole icon while the controls will be seen.
        let lit = |c: &Config| {
            let mut groups = choices(c, false, &more);
            let button = groups.iter_mut().find_map(|(_, e)| ui::keyed_mut(e, "snip_controls")).unwrap();
            (button.style.background, button.tooltip.clone())
        };
        assert_eq!(lit(&c).0, Some(k::accent_soft()));
        let hidden = Config { hide: true, ..c.clone() };
        assert_eq!(lit(&hidden).0, Some(Color::TRANSPARENT));
        assert_eq!(lit(&hidden).1, lit(&c).1);
        // The camera on, its window has its own button, and the lists still
        // hang from theirs.
        assert!(!has(&c, "snip_preview"));
        c.camera = true;
        assert!(has(&c, "snip_preview"));
        assert_eq!(count(&c, false, More { preview: true, ..more }), [2, 4, 2, 6, 2]);
        let with = More { mics: true, cameras: Some(true), preview: true, ..More::default() };
        assert_eq!(camera - under(Device::Camera, &with, width, end), SIZE + k::GAP);
        assert_eq!(mic - under(Device::Mic, &with, width, end), SIZE + k::GAP);
        c.project = false;
        assert!(!has(&c, "snip_preview"));
        assert!(!has(&c, "snip_mics") && !has(&c, "snip_camera") && !has(&c, "snip_controls") && has(&c, "snip_cursor"));
    }
}
