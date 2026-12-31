//! The notifications in the start of the dashboard: a row for each app with
//! the newest of its own, whose counter opens all of them, and what clears
//! them. Do not disturb is one of the toggles (widgets/quick.rs).
//!
//! A row has four targets that never overlap: what it says opens the notice,
//! each action does its own, the counter opens the group, and the cross takes
//! it away.

use serde_json::Value;

use super::super::pildora::kit::run;
use super::super::{settings, Msg, State};
use super::kit::{self as k, ic, items, vstr};
use super::pieces::{self as p, size, Is, Over};
use super::widgets::{leaf, moves, rolls};
use super::{data, frame, note, page, Act as Notch, Page};
use crate::settings::tr;
use crate::ui::{self, Align, Color, Edges, Element, Ellipsize, Font, FontWeight, Radius, Side, Transition};

/// How many actions a row shows at most: the others wait where it opens.
const ACTIONS: usize = 2;
/// An action of a row gets this wide at most.
const ACTION: f32 = 150.0;
/// What a title longer than this keeps at least before an action waits.
const SAYS: f32 = 150.0;
/// Between two rows, and how much taller than it has to be one gets when a few
/// of them have a lot of room.
const APART: (f32, f32) = (size::ROWS, 12.0);
const TALLER: f32 = 10.0;
/// How tall a row is under a bar on top.
const ROOMY: f32 = 61.0;
/// Around a row on its sides; before its face; from its face to what it says.
const PAD: f32 = size::NOTICE_PAD;
const LEAD: f32 = 7.0;
/// Where the faces start in the card.
pub(super) const FACES: f32 = PAD + LEAD;
const AIR: f32 = size::SIDES;

#[derive(Default)]
pub struct Model {
    /// Apps whose group is unfolded.
    unfolded: Vec<String>,
    /// What the list had at the last change.
    ids: Vec<i64>,
}

#[derive(Clone, Debug)]
pub enum Act {
    /// Fold or unfold the group of an app.
    Group(String),
}

impl Model {
    pub fn unfold(&mut self, app: &str) {
        match self.unfolded.iter().position(|a| a == app) {
            Some(i) => drop(self.unfolded.remove(i)),
            None => self.unfolded.push(app.to_owned()),
        }
    }
}

pub fn update(st: &mut State, act: Act) -> Vec<Msg> {
    let Act::Group(app) = act;
    st.notch.note.list.unfold(&app);
    vec![moved()]
}
fn act(a: Act) -> Msg {
    Msg::Notch(Notch::Note(note::Act::List(a)))
}

/// The list has other notifications: if it shows, its cards move.
pub fn changed(st: &mut State) -> Vec<Msg> {
    let ids: Vec<i64> = items(&data(st, "notifications")["notifications"]).iter().map(note::id).collect();
    let old = std::mem::replace(&mut st.notch.note.list.ids, ids);
    if old == st.notch.note.list.ids || page(st) != Some(Page::Widgets) {
        return Vec::new();
    }
    vec![Msg::Motion(super::NOTCH, cards().yielding())]
}

/// Cards come from the right and the rest make room.
fn moved() -> Msg {
    Msg::Motion(super::NOTCH, cards())
}
fn cards() -> Transition {
    Transition::nudge(Side::Right, 24.0).on(LIST)
}
const LIST: &str = "notch-notes";

/// How a row is: beside a bar that stands, and under one on top, where there
/// are as many in more room.
#[derive(Clone, Copy, Debug)]
struct Look {
    wide: f32,
    tall: f32,
    face: f32,
    title: f32,
}

impl Look {
    fn new(wide: f32, upright: bool) -> Self {
        let (tall, face, title) = if upright { (size::NOTICE, size::FACE, size::NOTE) } else { (ROOMY, size::FACE_ROOMY, size::NOTE_ROOMY) };
        Self { wide, tall, face, title }
    }
    /// What is left to what a notice says, with nothing after it but the cross.
    fn texts(&self) -> f32 {
        self.wide - 2.0 * PAD - LEAD - self.face - AIR - size::BETWEEN - size::MAIN
    }
    /// With rows as tall as `tall` px let them be, and how far apart.
    fn within(self, tall: f32) -> (Self, f32) {
        let n = ((tall + APART.0) / (self.tall + APART.0)).floor().max(1.0);
        let gaps = (n - 1.0).max(1.0);
        let apart = ui::within(((tall - n * self.tall) / gaps).clamp(APART.0, APART.1));
        let row = ui::within(((tall - (n - 1.0) * apart) / n).clamp(self.tall, self.tall + TALLER));
        (Self { tall: row, ..self }, apart)
    }
}

/// The list in `size`.
pub fn view(st: &State, (wide, tall): (f32, f32)) -> Element<Msg> {
    let list = groups(items(&data(st, "notifications")["notifications"]));
    let body = if list.is_empty() {
        k::empty(frame::GHOST, tr("Sin notificaciones", "No notifications"))
    } else {
        let model = &st.notch.note.list;
        let (look, apart) = Look::new(wide, frame::upright()).within(tall - size::MAIN - size::BETWEEN);
        let rows = list.iter().map(|notes| {
            let app = vstr(notes[0], "app_name");
            let open = model.unfolded.iter().any(|a| a == app);
            group(notes, open, look, apart).transition(format!("notes-{app}"))
        });
        rolls("notch-notes", ui::column(rows.collect()).rows().spacing(apart))
    };
    leaf(header(list.iter().map(Vec::len).sum()), moves(body, LIST))
}

fn header(n: usize) -> Element<Msg> {
    let is = if n == 0 { Is::Unable } else { Is::Plain };
    let clear = p::named(Over::Card, is, Some(ic::CLEAR_ALL), tr("Limpiar", "Clear"), run(&["notify", "clear"])).hints();
    let clear = clear.on_release().key("notes-clear").with(|s| s.padding = Edges::vh(0.0, size::ALONE));
    p::heading(tr("Notificaciones", "Notifications"), (n > 0).then_some(n), vec![clear])
}

/// Newest first, one group per app; an app with a critical one goes first.
fn groups(list: &[Value]) -> Vec<Vec<&Value>> {
    let mut out: Vec<Vec<&Value>> = Vec::new();
    for n in list.iter().rev() {
        match out.iter_mut().find(|g| vstr(g[0], "app_name") == vstr(n, "app_name")) {
            Some(g) => g.push(n),
            None => out.push(vec![n]),
        }
    }
    for g in &mut out {
        g.sort_by_key(|n| !note::critical(n));
    }
    out.sort_by_key(|g| !note::critical(g[0]));
    out
}

/// The ink of what one says, and of the rest of it.
fn inks(n: &Value) -> (Color, Color) {
    if note::critical(n) { (k::orange(), k::orange()) } else { (k::text(), p::dim()) }
}

fn group(notes: &[&Value], open: bool, look: Look, apart: f32) -> Element<Msg> {
    if !open {
        return folded(notes, look);
    }
    if let [n] = notes {
        return whole(n, look, Some(more(notes, true)));
    }
    let name = k::label(vstr(notes[0], "app_name"), look.title, FontWeight::Bold).valign(Align::Center).expand(true);
    let head = ui::row(vec![face(notes[0], look), name.with(|s| s.margin.left = AIR - size::BETWEEN), more(notes, true), close(notes)]);
    let head = head.spacing(size::BETWEEN).with(|s| {
        s.height = Some(look.tall);
        s.padding = Edges::trbl(0.0, PAD, 0.0, PAD + LEAD);
    });
    ui::column(std::iter::once(head).chain(notes.iter().map(|n| whole(n, look, None))).collect()).rows().spacing(apart)
}

/// The width `e` takes, and `e` back. A little more: each part of a row is on
/// whole pixels of the screen, and together they may be longer than it.
fn natural(e: Element<Msg>) -> (f32, Element<Msg>) {
    let (w, e) = settings::natural_width(e);
    (w + 1.0, e)
}

/// The app, or the picture it sent.
fn face(n: &Value, look: Look) -> Element<Msg> {
    let mut e = note::face(n, look.face);
    // The bell of one that has neither: nothing is on in it.
    if let ui::Kind::Box { children, .. } = &mut e.kind {
        for glyph in children.iter_mut().filter(|c| matches!(c.kind, ui::Kind::Text { .. }) && c.style.color == Some(k::accent())) {
            glyph.style.color = Some(p::dim_raised());
        }
    }
    ui::row(vec![e]).valign(Align::Center).tooltip(vstr(n, "app_name")).with(|s| s.width = Some(look.face))
}

/// Closes all of `notes`.
fn close(notes: &[&Value]) -> Element<Msg> {
    let mut words = vec!["notify".to_owned(), "close".to_owned()];
    words.extend(notes.iter().map(|n| note::id(n).to_string()));
    p::close(Msg::Run(words))
        .valign(Align::Center)
        .key(format!("note-close-{}", note::id(notes[0])))
        .tooltip(if notes.len() > 1 { tr("Cerrar todas", "Close all") } else { tr("Cerrar", "Close") })
}

/// How many there are, or only the caret of one that has more than its line
/// shows. It opens and folds them.
fn more(notes: &[&Value], open: bool) -> Element<Msg> {
    let app = vstr(notes[0], "app_name").to_owned();
    let (turned, msg) = (f32::from(u8::from(open)), act(Act::Group(app.clone())));
    let e = match notes.len() {
        1 => p::faced(Over::Card, Is::Plain, k::caret(turned).with(|s| s.color = Some(p::dim_raised())), msg),
        n => p::counter(Over::Card, n, turned, msg),
    };
    e.valign(Align::Center).key(format!("note-more-{app}")).tooltip(if open { tr("Menos", "Less") } else { tr("Más", "More") })
}

/// The width of a title by itself, on this screen: a letter is not as wide on
/// another.
fn title_width(n: &Value, look: Look) -> f32 {
    let probe = ui::row(vec![name(n, look)]).with(|s| s.font = Some(Font::Condensed));
    ui::measure(probe, 4000.0).0.ceil() + 1.0
}
fn name(n: &Value, look: Look) -> Element<Msg> {
    let t = Some(vstr(n, "summary")).filter(|t| !t.is_empty()).unwrap_or(vstr(n, "app_name"));
    k::label(t, look.title, FontWeight::Bold).valign(Align::Center)
}

/// Title and age in `wide` px. A title too long for that goes on in more lines
/// if it is `open`; else the age gives way, and only then it is cut.
fn title(n: &Value, look: Look, wide: f32, open: bool) -> Element<Msg> {
    let age = k::label(note::age(n), size::SMALL, FontWeight::Medium).valign(Align::Center).with(|s| {
        s.color = Some(inks(n).1);
        // On the line of the title.
        s.margin.top = 2.0;
    });
    let (taken, age) = natural(age);
    let long = title_width(n, look);
    let fits = long + k::GAP + taken <= wide;
    let room = if fits || open { wide - k::GAP - taken } else { wide }.max(0.0);
    let more = open && long > room;
    let mut name = name(n, look).with(|s| (s.max_width, s.color) = (Some(room), Some(inks(n).0)));
    if more {
        if let ui::Kind::Text { ellipsize, wrap, .. } = &mut name.kind {
            (*ellipsize, *wrap) = (Ellipsize::None, true);
        }
        name = name.valign(Align::Start).with(|s| s.width = Some(room));
    }
    // It stays on the first line.
    let age = (fits || open).then(|| if more { age.valign(Align::Start).with(|s| s.margin.top = 4.0) } else { age });
    ui::row(std::iter::once(name).chain(age).collect()).spacing(k::GAP)
}

/// Its actions, up to four of them, `wide` at most each.
fn actions(n: &Value, wide: f32) -> Vec<Element<Msg>> {
    let id = note::id(n).to_string();
    let one = |(i, a): (usize, &Value)| {
        let index = a["index"].as_u64().unwrap_or(i as u64).to_string();
        // Nobody knows here what it does: it may delete something.
        p::named(Over::Card, Is::Plain, None, vstr(a, "label"), run(&["notify", "action", &id, &index]))
            .on_release()
            .key(format!("note-action-{id}-{i}"))
            .with(|s| s.max_width = Some(wide))
    };
    items(&n["actions"]).iter().take(4).enumerate().map(one).collect()
}

/// A click opens it.
fn opens(n: &Value, e: Element<Msg>) -> Element<Msg> {
    e.key(format!("note-{}", note::id(n))).on_click(activate(n))
}
fn activate(n: &Value) -> Msg {
    run(&["notify", "activate", &note::id(n).to_string()])
}

/// The newest of `notes` in a line, with its actions: as many as leave its
/// title whole, or a good part of it. The others wait where it opens.
fn folded(notes: &[&Value], look: Look) -> Element<Msg> {
    let n = notes[0];
    // What it says goes in one line.
    let says = vstr(n, "body").split_whitespace().collect::<Vec<_>>().join(" ");
    let (long, body) = natural(k::label(says.as_str(), size::SAYS, FontWeight::Normal));
    let own = title_width(n, look);
    let (widths, mut shown): (Vec<f32>, Vec<_>) = actions(n, ACTION).into_iter().map(natural).unzip();
    let mark = natural(more(notes, false)).0 + size::BETWEEN;
    // What so many leave to what it says, and if there is more to see.
    let with = |many: usize| {
        let texts = look.texts() - widths[..many].iter().map(|w| w.min(ACTION) + size::BETWEEN).sum::<f32>();
        let opens = notes.len() > 1 || many < widths.len() || own.max(long) > texts;
        (texts - if opens { mark } else { 0.0 }, opens)
    };
    let most = widths.len().min(ACTIONS);
    let many = (0..=most).rev().find(|many| with(*many).0 >= own.min(SAYS)).unwrap_or(0);
    let (texts, opens_up) = with(many);
    shown.truncate(many);
    let mut lines = vec![title(n, look, texts, false)];
    if !says.is_empty() {
        lines.push(body.with(|s| (s.color, s.max_width) = (Some(inks(n).1), Some(texts.max(0.0)))));
    }
    let parts = p::Notice {
        actions: shown,
        more: opens_up.then(|| more(notes, false)),
        close: Some(close(notes)),
        ..p::Notice::new(face(n, look), ui::column(lines))
    };
    let e = p::notice(parts, activate(n));
    opens(n, e).with(|s| (s.height, s.padding) = (Some(look.tall), Edges::vh((look.tall - size::MAIN) / 2.0, PAD)))
}

/// All one says, with all its actions under it. `fold`: it is alone, and that
/// folds it; without it is one of the open ones of its app.
fn whole(n: &Value, look: Look, fold: Option<Element<Msg>>) -> Element<Msg> {
    let fold = fold.map(natural);
    let texts = look.texts() - fold.as_ref().map_or(0.0, |(w, _)| w + size::BETWEEN);
    let says = Some(vstr(n, "body")).filter(|b| !b.is_empty()).map(|body| {
        ui::text_with(body, Ellipsize::None, true, None).halign(Align::Start).with(|s| {
            s.font = Some(Font::Condensed);
            s.font_size = Some(size::SAYS);
            s.color = Some(inks(n).1);
        })
    });
    // Its first line stays where it was with only one of each.
    let line = |text: f32| k::label("X", text, FontWeight::Bold);
    let first = ui::measure(ui::column(std::iter::once(line(look.title)).chain(says.is_some().then(|| line(size::SAYS))).collect()).with(|s| s.font = Some(Font::Condensed)), texts).1;
    let above = ((look.tall - first) / 2.0).max((look.tall - size::MAIN) / 2.0);
    let mut lines = vec![title(n, look, texts, true)];
    lines.extend(says);
    let buttons = actions(n, texts);
    if !buttons.is_empty() {
        let (widths, buttons): (Vec<f32>, Vec<_>) = buttons.into_iter().map(natural).unzip();
        let fit = widths.iter().sum::<f32>() + size::BETWEEN * (widths.len() - 1) as f32 <= texts;
        let row = ui::row(buttons).spacing(size::BETWEEN).homogeneous(!fit).with(|s| s.margin.top = size::BETWEEN);
        lines.push(if fit { row.halign(Align::Start) } else { row });
    }
    let lines = ui::column(lines).expand(true).with(|s| {
        s.margin = Edges { top: above, bottom: above, left: AIR - size::BETWEEN, right: 0.0 };
    });
    // The face of an app is over the names of its open ones: only a picture
    // is of one of them.
    let picture = fold.is_some() || !vstr(n, "image").is_empty();
    let mark = if picture { face(n, look) } else { ui::spacer().expand(false).with(|s| s.width = Some(look.face)) };
    let at = |e: Element<Msg>, tall: f32| e.valign(Align::Start).with(|s| s.margin.top = (look.tall - tall) / 2.0);
    let mut parts = vec![at(mark, look.face), lines];
    parts.extend(fold.map(|(_, e)| at(e, size::MAIN)));
    parts.push(at(close(&[n]), size::MAIN));
    let e = ui::row(parts).spacing(size::BETWEEN).with(|s| {
        s.radius = Radius::all(size::CARD_R);
        s.padding = Edges::trbl(0.0, PAD, 0.0, PAD + LEAD);
        s.min_height = Some(look.tall);
    });
    opens(n, p::lights(e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The two places the list can be in, with the room of their cards.
    const PLACES: [(f32, bool); 2] = [(558.0, true), (502.0, false)];

    fn seen(notes: &[&Value], open: bool, (wide, upright): (f32, bool)) -> Element<Msg> {
        ui::column(vec![group(notes, open, Look::new(wide, upright), APART.0)]).with(|s| s.width = Some(wide))
    }
    fn at(e: &Element<Msg>, wide: f32, key: &str) -> Option<(f32, f32, f32, f32)> {
        ui::locate(e, wide, 400.0, key)
    }
    fn find(e: &Element<Msg>, wide: f32, text: &str) -> Option<(f32, f32, f32, f32)> {
        ui::texts(e, wide, 400.0).into_iter().find(|(t, _)| t == text).map(|(_, r)| r)
    }

    #[test]
    fn groups_go_by_app_newest_first_and_critical_on_top() {
        let n = |id: i64, app: &str, urgency: &str| json!({"id": id, "app_name": app, "urgency": urgency});
        let list = [n(1, "A", "normal"), n(2, "B", "critical"), n(3, "A", "normal"), n(4, "C", "low"), n(5, "B", "normal")];
        let out: Vec<Vec<i64>> = groups(&list).iter().map(|g| g.iter().map(|n| note::id(n)).collect()).collect();
        assert_eq!(out, [vec![2, 5], vec![4], vec![3, 1]]);
    }

    /// Its buttons do what the app wants, and closing it cannot be undone. The
    /// row and its counter only open something.
    #[test]
    fn the_buttons_of_a_row_wait_for_the_release() {
        let n = json!({"id": 7, "app_name": "A", "summary": "Captura", "actions": [{"label": "Editar", "index": 0}, {"label": "Borrar", "index": 1}]});
        let other = json!({"id": 8, "app_name": "A", "summary": "Otra"});
        for open in [false, true] {
            let e = seen(&[&n, &other], open, PLACES[0]);
            for (key, want) in [("note-action-7-0", ui::Acts::Release), ("note-action-7-1", ui::Acts::Release), ("note-close-7", ui::Acts::Release), ("note-more-A", ui::Acts::Press), ("note-7", ui::Acts::Press)] {
                assert_eq!(ui::acts_on(&e, key, 1), want, "{key}, open: {open}");
            }
        }
    }

    /// A notice `ago` minutes old.
    fn note_of(title: &str, labels: &[&str], ago: i64) -> Value {
        let actions: Vec<Value> = labels.iter().enumerate().map(|(i, l)| json!({"label": l, "index": i})).collect();
        json!({"id": 7, "app_name": "A", "summary": title, "body": "829 × 1019 · Screenshots", "actions": actions,
            "timestamp": chrono::Local::now().timestamp() - 60 * ago - 5})
    }
    fn shown(e: &Element<Msg>, wide: f32) -> Vec<usize> {
        (0..4).filter(|i| at(e, wide, &format!("note-action-7-{i}")).is_some()).collect()
    }

    /// The four targets of a row, one after the other: what it says, two
    /// actions, how many there are and the cross. They never overlap and they
    /// are as far apart as any two buttons.
    #[test]
    fn a_row_has_four_targets_that_do_not_overlap() {
        let n = note_of("Captura copiada", &["Editar", "Carpeta", "Borrar"], 21);
        for place in PLACES {
            let (wide, e) = (place.0, seen(&[&n; 4], false, place));
            assert_eq!(shown(&e, wide), [0, 1], "the third one waits");
            let all = ["note-action-7-0", "note-action-7-1", "note-more-A", "note-close-7"].map(|k| at(&e, wide, k).unwrap());
            assert!(all.iter().all(|r| r.2 >= size::MAIN && r.3 == size::MAIN), "{all:?}");
            assert!(all.windows(2).all(|p| (p[1].0 - p[0].0 - p[0].2 - size::BETWEEN).abs() < 1.0), "{all:?}");
            // The title and the age are whole, before all of them.
            let find = |text: &str| find(&e, wide, text).unwrap_or_else(|| panic!("{text} in {wide}: {:?}", ui::texts(&e, wide, 400.0)));
            let (title, age) = (find("Captura copiada"), find("21 min"));
            assert!(title.2 >= title_width(&n, Look::new(wide, place.1)) - 1.5 && title.0 + title.2 < age.0 && age.0 + age.2 <= all[0].0, "{title:?} {age:?}");
            // The pointer on the row, and the click on each thing.
            let row = at(&e, wide, "note-7").unwrap();
            assert!(row.2 == wide && row.3 >= size::NOTICE);
        }
    }

    /// What a row has no room for waits under a button that is there to say
    /// so: more than two actions, a text that is cut, or a title that is.
    #[test]
    fn what_does_not_fit_waits_where_it_opens() {
        let caret = |n: &Value, place: (f32, bool)| at(&seen(&[n], false, place), place.0, "note-more-A").is_some();
        let long = "Un título de verdad larguísimo que no cabe en su renglón ni aunque se quede solo";
        for place in PLACES {
            assert!(!caret(&note_of("Captura copiada", &["Editar"], 1), place) && !caret(&note_of("Una", &[], 1), place));
            assert!(caret(&note_of("Captura copiada", &["Editar", "Carpeta", "Borrar"], 1), place));
            assert!(caret(&note_of(long, &[], 1), place));
            let mut n = note_of("Corto", &[], 1);
            n["body"] = json!("Quedamos a las ocho en la entrada del metro. ".repeat(4));
            assert!(caret(&n, place));
            // Long names leave the title a good part of the row.
            let e = seen(&[&note_of("Una reunión con todos", &["Mark as read and archive", "Reply to all of them"], 1)], false, place);
            assert!(find(&e, place.0, "Una reunión con todos").unwrap().2 >= 120.0);
        }
    }

    /// Whatever a title goes with, and whatever the scale of the screen, one
    /// of the length of ours is whole.
    #[test]
    fn a_title_keeps_its_part_of_the_row() {
        for scale in [1.0, 1.25, 4.0 / 3.0, 1.5, 1.6, 1.75, 2.0].map(ui::scale::Scale::new) {
            for (labels, title) in [(["Editar", "Carpeta", "Borrar"], "Captura copiada"), (["Edit", "Folder", "Delete"], "Screenshot copied"), (["Editar", "Carpeta", "Borrar"], "Captura guardada en Imágenes/Capturas")] {
                for (ago, count) in [0, 1, 21, 60 * 13, 60 * 24 * 12].into_iter().flat_map(|a| [1, 3, 12, 120].map(|c| (a, c))) {
                    let n = note_of(title, &labels, ago);
                    for place in PLACES {
                        ui::scale::viewing(scale, || {
                            let mut e = seen(&vec![&n; count], false, place);
                            scale.element(&mut e);
                            let own = scale.px(ui::width_of(&name(&n, Look::new(place.0, place.1)), 8000.0, 400.0));
                            let r = ui::texts(&e, scale.px(place.0), scale.px(80.0)).into_iter().find(|(t, _)| t == title).unwrap().1;
                            let what = format!("{title} ×{count}, {ago} min, in {place:?} at {scale:?}");
                            assert!(r.2 >= own.min(scale.px(SAYS) - 2.0) - 0.5, "{what}: {} of {own}", r.2);
                            // Its age is there whole or not at all.
                            let (age, texts) = (note::age(&n), ui::texts(&e, scale.px(place.0), scale.px(80.0)));
                            if let Some((_, r)) = texts.iter().find(|(t, _)| *t == age) {
                                let mut alone = ui::row(vec![k::label(age.clone(), size::SMALL, FontWeight::Medium)]);
                                scale.element(&mut alone);
                                let own = ui::texts(&alone, 4000.0, 80.0)[0].1 .2.min(ui::width_of(&k::label(age.clone(), scale.px(size::SMALL), FontWeight::Medium), 4000.0, 400.0));
                                assert!(r.2 >= own - 0.5, "{what}: its age, {} of {own}", r.2);
                            }
                        });
                    }
                }
            }
        }
    }

    /// One that no line has room for is there to the last word once it is
    /// open, with its age on the first line and its actions under it all.
    #[test]
    fn a_title_longer_than_the_line_is_read_open() {
        let title = "Un título de verdad larguísimo que no cabe en su renglón ni aunque se quede solo con todo el sitio";
        let n = note_of(title, &["Responder", "Leído", "Borrar"], 21);
        for place in PLACES {
            let own = title_width(&n, Look::new(place.0, place.1));
            let e = seen(&[&n], true, place);
            let (_, y, w, h) = find(&e, place.0, title).unwrap();
            assert!((h / 18.0).floor() * w > own, "{w}x{h} for {own}");
            let age = find(&e, place.0, "21 min").unwrap();
            assert!(age.1 >= y && age.1 + age.3 <= y + 26.0, "{age:?} beside {y}");
            assert_eq!(shown(&e, place.0), [0, 1, 2]);
            assert!(["Responder", "Leído", "Borrar"].iter().all(|t| find(&e, place.0, t).is_some_and(|r| r.1 >= y + h)));
        }
    }

    /// Folded, open or in its group: what it says starts at the same place,
    /// and so do the buttons at the end.
    #[test]
    fn what_a_notice_says_stays_in_its_column() {
        let n = |id: i64, title: &str, body: &str| {
            json!({"id": id, "app_name": "A", "summary": title, "body": body, "actions": [{"label": "Ok", "index": 0}]})
        };
        let (a, b) = (n(1, "One", "Short"), n(2, "Two", "A longer one that says more than the other"));
        for place in PLACES {
            let look = Look::new(place.0, place.1);
            for (notes, open) in [(vec![&a], false), (vec![&a], true), (vec![&b, &a], false), (vec![&b, &a], true)] {
                let e = seen(&notes, open, place);
                let texts = ui::texts(&e, place.0, 400.0);
                let starts: Vec<f32> = texts.iter().filter(|(t, _)| ["One", "Two", "Short", "A"].contains(&t.as_str()) || t.starts_with("A l")).map(|(_, r)| r.0).collect();
                assert!(starts.len() >= 2 && starts.iter().all(|x| (x - PAD - LEAD - look.face - AIR).abs() < 1.0), "{place:?} {open}: {starts:?}");
                for id in notes.iter().map(|n| note::id(n)).filter(|id| open || *id == note::id(notes[0])) {
                    let r = at(&e, place.0, &format!("note-close-{id}")).unwrap();
                    assert!((r.0 + r.2 - place.0 + PAD).abs() < 1.0, "{open}: {r:?}");
                }
            }
        }
    }

    fn by_key<'a>(e: &'a Element<Msg>, key: &str) -> Option<&'a Element<Msg>> {
        if e.key.as_deref() == Some(key) {
            return Some(e);
        }
        (0..ui::child_count(e) as u32).find_map(|i| by_key(ui::element_at(e, &[i])?, key))
    }

    /// The one under the pointer has its buttons a tone up, folded or open, and
    /// nobody is told: Home is not viewed again when the pointer goes from one
    /// to another.
    #[test]
    fn the_buttons_stand_out_of_the_row_under_the_pointer() {
        let n = note_of("Una", &["Ok"], 1);
        for open in [false, true] {
            let e = seen(&[&n], open, PLACES[0]);
            let row = by_key(&e, "note-7").unwrap();
            assert!(row.hover.is_some() && row.on_hover.is_none(), "{open}");
            for key in ["note-close-7", "note-action-7-0"] {
                let b = by_key(row, key).unwrap();
                assert_eq!((b.style.background, b.lifted.map(|l| l.1)), (Some(k::common()), Some(p::raised())), "{key} {open}");
            }
        }
    }
}
