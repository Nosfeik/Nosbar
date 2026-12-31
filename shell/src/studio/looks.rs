//! The looks that are kept with a name (`services/recorder/looks`): the list
//! of them beside the panel, or over the recordings for the one picked there.
//! Each is seen on the video it would be for.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use tiny_skia::Pixmap;

use super::app::{coming, Msg, Reply, Studio, Tab};
use super::keys::Action;
use super::side::{beside, field};
use crate::editor::pixels;
use crate::editor::view::{button, coming as comes, dim, fill, floating, g, glyph, hash_of, label, named_button, scrim, strong, Look as Dress};
use crate::services::recorder::looks::{self, Look, Named, Store};
use crate::services::recorder::project::Project;
use crate::services::recorder::{library, render};
use crate::settings::{self, tr, Val};
use crate::ui::{self, Align, Edges, Element, Radius};
use crate::views::notch::kit::{self, common, ic};

/// The one a new recording starts with.
const DEFAULT: &str = "recorder.look.default";
const STAR: &str = "\u{e46a}";
const WIDE: f32 = 344.0;
/// A look on the video, and around it.
const PICTURE: (f32, f32) = (88.0, 55.0);
const ROUND: f32 = 8.0;

#[derive(Clone, Debug)]
pub enum LookMsg {
    Open,
    Close,
    Give(String),
    /// What the look of the project is going to be called, and to keep it.
    Name(String),
    Keep,
    /// New recordings start with it, or no longer do.
    Star(String),
    Rename(String),
    NewName(String),
    Renamed,
    Drop(String),
}

#[derive(Default)]
pub struct Looks {
    pub open: bool,
    all: Vec<Named>,
    /// The recording of the library they are for; none: the open project.
    of: Option<PathBuf>,
    /// What each does to the video, made once the list opens. A number tells
    /// the ones of this time.
    seen: HashMap<String, Arc<Pixmap>>,
    turn: usize,
    name: String,
    /// The one that is getting another name.
    naming: Option<(String, String)>,
    /// The one a project has, until it changes.
    now: RefCell<Option<(Arc<Project>, Option<usize>)>>,
}

impl Looks {
    /// Read again what there is.
    pub fn read(&mut self) {
        self.set(Store::own().map(|s| s.list()).unwrap_or_default());
    }

    pub(super) fn set(&mut self, all: Vec<Named>) {
        self.all = all;
        self.now.take();
    }

    pub fn none(&self) -> bool {
        self.all.is_empty()
    }

    /// The one `p` has.
    fn now(&self, p: &Arc<Project>) -> Option<usize> {
        let mut now = self.now.borrow_mut();
        match &*now {
            Some((of, i)) if Arc::ptr_eq(of, p) => *i,
            _ => {
                let i = self.all.iter().position(|n| n.look.is_of(p));
                *now = Some((p.clone(), i));
                i
            }
        }
    }

    /// A name that is free.
    fn free(&self) -> String {
        let one = tr("Estilo", "Look");
        let taken = |n: &str| self.all.iter().any(|l| l.name.eq_ignore_ascii_case(n));
        std::iter::once(one.to_owned()).chain((2..).map(|i| format!("{one} {i}"))).find(|n| !taken(n)).unwrap_or_default()
    }

    /// One thing less open.
    pub fn step_back(&mut self) -> bool {
        self.naming.take().is_some() || std::mem::take(&mut self.open)
    }

    pub fn arrived(&mut self, turn: usize, name: String, pm: Pixmap) {
        if turn == self.turn {
            self.seen.insert(name, Arc::new(pm));
        }
    }
}

fn starred() -> String {
    settings::current().s(DEFAULT)
}

/// Which one the new recordings start with, from now on: the bar keeps it, or
/// the file if it is not there.
fn star(name: &str) -> Result<(), String> {
    let val = Val::Str(name.to_owned());
    let mut s = settings::current();
    s.set(DEFAULT, val.clone())?;
    settings::install(s);
    if !settings::live() {
        return Ok(());
    }
    match crate::ipc::try_daemon(&["settings", "set", DEFAULT, name].map(String::from)) {
        Some(r) => r.map(drop),
        None => {
            let mut s = settings::load();
            s.set(DEFAULT, val)?;
            settings::save(&s)
        }
    }
}

impl Studio {
    /// The list, for what is in front.
    pub(super) fn show_looks(&mut self) {
        if std::mem::take(&mut self.looks.open) {
            return;
        }
        self.looks.read();
        self.looks.of = if self.library { self.shelf.picked() } else { None };
        if !self.library {
            self.to_tab(Tab::Background);
        }
        (self.picker, self.letters, self.looks.naming) = (None, None, None);
        (self.looks.open, self.looks.name) = (true, String::new());
        coming("looks");
        self.look_at_looks();
    }

    /// The video with each of them, at the moment that is seen.
    fn look_at_looks(&mut self) {
        self.looks.turn += 1;
        self.looks.seen.clear();
        let (all, turn, k) = (self.looks.all.clone(), self.looks.turn, self.ui.get());
        if all.is_empty() {
            return;
        }
        let max = (((PICTURE.0 * k).round() as u32), (PICTURE.1 * k).round() as u32);
        let (of, open, at) = (self.looks.of.clone(), self.p.clone(), self.at);
        self.work(move |tell| {
            let (p, at) = match of.map(|d| library::read(&d)) {
                None => (looks::bare(&open), at as u64),
                // As in the pictures of the recordings, not its first moment.
                Some(Ok(p)) => (looks::bare(&p), 1000.min(render::length(&p) / 3)),
                Some(Err(_)) => return,
            };
            let mut r = render::Renderer::new(&p);
            for n in all {
                let mut q = p.clone();
                n.look.give(&mut q);
                r.set(&q);
                tell(Reply::Looked(turn, n.name, Box::new(r.exact(at, max))));
            }
        });
    }

    pub(super) fn on_looks(&mut self, m: LookMsg) {
        let Some(store) = Store::own() else { return self.on_looks_in(m, None) };
        self.on_looks_in(m, Some(&store));
    }

    /// `store` is none in a unit test that does not say one.
    pub(super) fn on_looks_in(&mut self, m: LookMsg, store: Option<&Store>) {
        let done = match m {
            LookMsg::Open => return self.show_looks(),
            LookMsg::Close => {
                self.looks.open = false;
                Ok(())
            }
            LookMsg::Give(name) => {
                self.give_look(&name);
                Ok(())
            }
            LookMsg::Name(s) => {
                self.looks.name = s;
                Ok(())
            }
            LookMsg::Keep => {
                let name = Some(self.looks.name.trim()).filter(|n| !n.is_empty()).map_or_else(|| self.looks.free(), str::to_owned);
                let kept = store.map_or(Ok(name.clone()), |s| s.save(&name, &Look::of(&self.p)));
                if kept.is_ok() {
                    self.looks.name.clear();
                    self.effects_push(super::focus::unfocus());
                }
                kept.map(drop).inspect(|()| self.read_looks(store))
            }
            LookMsg::Star(name) => star(if starred() == name { "" } else { &name }),
            LookMsg::Rename(name) => {
                self.looks.naming = Some((name.clone(), name));
                self.focus("st_look_new", true);
                Ok(())
            }
            LookMsg::NewName(s) => {
                if let Some(n) = &mut self.looks.naming {
                    n.1 = s;
                }
                Ok(())
            }
            LookMsg::Renamed => match self.looks.naming.take() {
                Some((from, to)) => store.map_or(Ok(to.clone()), |s| s.rename(&from, &to)).and_then(|to| if starred() == from { star(&to) } else { Ok(()) }).inspect(|()| self.read_looks(store)),
                None => Ok(()),
            },
            LookMsg::Drop(name) => {
                let gone = store.map_or(Ok(()), |s| s.delete(&name));
                gone.and_then(|()| if starred() == name { star("") } else { Ok(()) }).inspect(|()| self.read_looks(store))
            }
        };
        if let Err(e) = done {
            self.say(e, true);
        }
    }

    fn read_looks(&mut self, store: Option<&Store>) {
        if let Some(s) = store {
            self.looks.set(s.list());
            self.look_at_looks();
        }
    }

    /// The project is like that one now, as one step; or the recording picked
    /// in the library is.
    fn give_look(&mut self, name: &str) {
        let Some(look) = self.looks.all.iter().find(|n| n.name == name).map(|n| n.look.clone()) else { return };
        let of = self.looks.of.clone().filter(|_| self.library);
        if let Some(dir) = of {
            self.looks.open = false;
            if self.dir.as_ref() != Some(&dir) {
                let said = format!("{} · {name}", library::name(&dir));
                return self.work(move |tell| tell(Reply::Look(looks::give(&dir, &look).map(|()| said))));
            }
            self.say(format!("{} · {name}", library::name(&dir)), false);
        }
        let mut p = (*self.p).clone();
        look.give(&mut p);
        // Two in a row are two steps.
        self.put(&format!("look {name}"), p);
    }
}

/// What the video looks like, at the top of the page: it opens the list.
pub fn row(st: &Studio) -> Element<Msg> {
    let now = st.looks.now(&st.p).map(|i| st.looks.all[i].name.clone());
    let name = ui::row(vec![dim(label(now.unwrap_or_default(), 13.0)).halign(Align::End).valign(Align::Center).with(|s| s.max_width = Some(170.0))]).halign(Align::End);
    ui::row(vec![
        glyph(ic::PRESETS, 17.0),
        strong(label(tr("Estilo", "Look"), kit::BODY)).valign(Align::Center),
        ui::spacer(),
        name,
        dim(glyph("\u{e13a}", 13.0)),
    ])
    .spacing(9.0)
    .halign(Align::Fill)
    .with(|s| {
        s.height = Some(40.0);
        s.padding = Edges::vh(0.0, 14.0);
        s.radius = Radius::all(crate::editor::view::INNER);
        s.background = Some(if st.looks.open { common() } else { kit::pane() });
    })
    .hover(fill(common()))
    .on_click(Msg::Look(LookMsg::Open))
    .key("st_looks")
    .tooltip(st.keys.says(Action::Looks))
}

/// One of them on the video, whole, in the middle of its place.
fn shown(st: &Studio, name: &str, on: bool) -> Element<Msg> {
    let k = st.ui.get();
    let pm = st.looks.seen.get(name).cloned();
    let gen = hash_of(("look", name, st.looks.turn, pm.is_some(), k.to_bits()));
    let picture = ui::canvas(gen, move |w, h| {
        let mut out = Pixmap::new(w, h)?;
        let pm = pm.as_deref()?;
        let mid = |room: u32, size: u32| (room as i32 - size as i32) / 2;
        pixels::copy_rounded(&mut out, pm, mid(w, pm.width()), mid(h, pm.height()), (ROUND - 2.0) * k);
        Some(out)
    });
    ui::row(vec![picture.halign(Align::Fill).valign(Align::Fill)]).valign(Align::Center).with(|s| {
        s.width = Some(PICTURE.0 + 6.0);
        s.height = Some(PICTURE.1 + 6.0);
        s.padding = Edges::all(if on { 1.0 } else { 3.0 });
        s.radius = Radius::all(ROUND + 2.0);
        s.border_width = if on { 2.0 } else { 0.0 };
        s.border_color = Some(kit::accent());
    })
}

fn one(st: &Studio, n: &Named, on: bool, starred: bool) -> Element<Msg> {
    let id = hash_of(&n.name);
    let of = |m: fn(String) -> LookMsg| Some(Msg::Look(m(n.name.clone())));
    let end = |icon: &str, dress, msg, key: &str, tip: &str| button(icon, 30.0, dress, msg, format!("st_look_{key}_{id:x}"), tip);
    let naming = st.looks.naming.as_ref().filter(|x| x.0 == n.name);
    let first = match naming {
        Some((_, to)) => {
            let mut e = ui::input("st_look_new", to.clone(), "", |s| Msg::Look(LookMsg::NewName(s)), Some(Msg::Look(LookMsg::Renamed)));
            if let ui::Kind::Input { autofocus, .. } = &mut e.kind {
                *autofocus = false;
            }
            let e = e.halign(Align::Fill).valign(Align::Center).expand(true).with(|s| {
                s.height = Some(34.0);
                s.padding = Edges::vh(0.0, 10.0);
                s.radius = Radius::all(12.0);
                s.background = Some(common());
            });
            ui::row(vec![shown(st, &n.name, on), e])
        }
        None => ui::row(vec![shown(st, &n.name, on), label(n.name.clone(), kit::BODY).valign(Align::Center).expand(true)])
            .hover(fill(common()))
            .on_click(Msg::Look(LookMsg::Give(n.name.clone())))
            .key(format!("st_look_{id:x}")),
    };
    let first = first.spacing(10.0).halign(Align::Fill).expand(true).with(|s| {
        s.height = Some(PICTURE.1 + 12.0);
        s.padding = Edges::trbl(0.0, 8.0, 0.0, 3.0);
        s.radius = Radius::all(12.0);
    });
    let tip = tr("Usar en las nuevas", "Use for new recordings");
    ui::row(vec![
        first,
        end(STAR, if starred { Dress::On } else { Dress::Ghost }, of(LookMsg::Star), "star", tip),
        end(ic::RENAME, Dress::Ghost, of(LookMsg::Rename), "rename", Action::Rename.name()),
        end(g::TRASH, Dress::Ghost, of(LookMsg::Drop), "drop", Action::Delete.name()).on_release(),
    ])
    .spacing(2.0)
    .halign(Align::Fill)
}

pub fn view(st: &Studio, h: f32) -> Option<Element<Msg>> {
    let l = &st.looks;
    if !l.open {
        return None;
    }
    let star = starred();
    let now = if st.library { None } else { l.now(&st.p) };
    let list = l.all.iter().enumerate().map(|(i, n)| one(st, n, now == Some(i), n.name == star)).collect();
    let list = ui::scroll("st_look_list", ui::column(list).spacing(4.0).halign(Align::Fill)).halign(Align::Fill).with(|s| s.max_height = Some((h - 260.0).clamp(140.0, 470.0)));
    if st.library {
        let name = l.of.as_deref().map(library::name).unwrap_or_default();
        let head = strong(label(name, kit::TITLE)).with(|s| s.margin = Edges::trbl(4.0, 8.0, 4.0, 6.0));
        let card = floating(ui::column(vec![head, list]).spacing(8.0), kit::PAD, kit::RADIUS).halign(Align::Center).valign(Align::Center).key("st_look_card").with(|s| s.width = Some(WIDE + 20.0));
        return Some(comes(scrim(Msg::Look(LookMsg::Close), card), "looks", false));
    }
    let typed = l.name.trim();
    let there = l.all.iter().any(|n| n.name == typed);
    let name = if there { tr("Reemplazar", "Replace") } else { tr("Guardar", "Save") };
    let mut write = field("st_look_name", &l.name, &l.free(), |s| Msg::Look(LookMsg::Name(s)));
    if let ui::Kind::Input { on_submit, .. } = &mut write.kind {
        *on_submit = Some(Msg::Look(LookMsg::Keep));
    }
    let keep = ui::row(vec![write.expand(true), named_button("", name, 34.0, Dress::On, Some(Msg::Look(LookMsg::Keep)), "st_look_keep", "")]).spacing(8.0).halign(Align::Fill);
    let mut all = vec![keep];
    if !l.none() {
        all.push(list);
    }
    Some(beside(ui::column(all).spacing(10.0), "looks", WIDE, Msg::Look(LookMsg::Close)))
}

#[cfg(test)]
mod tests {
    use super::super::cut::tests::project;
    use super::super::tests::{key, with};
    use super::*;
    use crate::services::recorder::project::CursorLook;

    fn look(style: &str) -> Look {
        let mut p = project();
        p.cursor.style = style.into();
        (p.frame.background, p.frame.colors) = ("color".into(), vec!["#204060".into()]);
        Look::of(&p)
    }

    #[test]
    fn a_look_is_kept_given_and_taken_back_in_one_step() {
        let dir = std::env::temp_dir().join(format!("nosbar-studio-looks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::at(&dir);
        store.save("Demo", &look("dot")).unwrap();
        let mut st = with(project());
        let says = |st: &mut Studio, m: LookMsg| st.on_looks_in(m, Some(&store));
        assert!(key(&mut st, "l") && st.looks.open);
        assert_eq!(st.focus.at(), "st_look_name", "what is written now is a name, not cuts");
        st.read_looks(Some(&store));
        says(&mut st, LookMsg::Give("Demo".into()));
        assert_eq!((st.p.cursor.style.as_str(), st.p.frame.background.as_str()), ("dot", "color"));
        // It is the one it has, until something of it changes.
        assert_eq!(st.looks.now(&st.p), Some(0));
        st.edit("x", |p| p.cursor.size = 3.0);
        assert_eq!(st.looks.now(&st.p), None);
        // Without a name it gets one; with the one of another, it is that one.
        says(&mut st, LookMsg::Keep);
        says(&mut st, LookMsg::Keep);
        assert_eq!(store.names().len(), 3);
        says(&mut st, LookMsg::Name("Demo".into()));
        says(&mut st, LookMsg::Keep);
        assert_eq!((store.names().len(), store.list()[0].look.cursor.size), (3, 3.0));
        key(&mut st, "ctrl+z");
        key(&mut st, "ctrl+z");
        assert_eq!(*st.p, project());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_one_for_new_recordings_follows_its_name() {
        let dir = std::env::temp_dir().join(format!("nosbar-studio-star-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::at(&dir);
        store.save("A", &look("dot")).unwrap();
        settings::install(settings::Settings::builtin());
        let mut st = with(project());
        st.read_looks(Some(&store));
        let mut says = |m: LookMsg| st.on_looks_in(m, Some(&store));
        says(LookMsg::Star("A".into()));
        assert_eq!(starred(), "A");
        says(LookMsg::Rename("A".into()));
        says(LookMsg::NewName("B".into()));
        says(LookMsg::Renamed);
        assert_eq!((starred().as_str(), store.names()), ("B", vec!["B".to_owned()]));
        says(LookMsg::Star("B".into()));
        assert_eq!(starred(), "");
        says(LookMsg::Star("B".into()));
        says(LookMsg::Drop("B".into()));
        assert!(starred().is_empty() && store.names().is_empty());
        settings::install(settings::Settings::builtin());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn escape_leaves_the_name_and_then_the_list() {
        let mut st = with(project());
        st.act(Action::Looks);
        st.looks.set(vec![Named { name: "A".into(), look: Look { cursor: CursorLook::default(), ..Default::default() } }]);
        st.on_looks(LookMsg::Rename("A".into()));
        assert!(st.step_back(true) && st.looks.open);
        assert!(st.step_back(true) && !st.looks.open);
        assert!(st.tab == Tab::Background);
    }
}
