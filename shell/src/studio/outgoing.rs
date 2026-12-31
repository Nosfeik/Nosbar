//! What an export takes on disk, before it is made and after, next to what
//! the MP4 would take; the marks of the part that goes out; and the file on
//! the clipboard when it is ready.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use super::app::{Job, Msg, Reply, Sel, Studio, Tab};
use super::cut;
use super::keys::Action;
use super::side::{dressed, sign};
use super::view::clock;
use crate::editor::view::{button, dim, fill, g, glyph, label, strong, Look};
use crate::services::guard;
use crate::services::recorder::{formats, library};
use crate::services::recorder::project::{ExportOpts, Project};
use crate::services::recorder::render::{range, weigh};
use crate::services::util;
use crate::settings::{self, tr};
use crate::ui::{self, Align, ClipData, Edges, Effect, Element, Radius};
use crate::views::notch::kit::{self, common, common_hover, ic};

/// The switch that leaves what was exported on the clipboard.
pub const COPY: &str = "recorder.export.copy";
/// Without changes for this long, it is worth knowing what it would take.
const STILL_MS: u64 = 600;

/// What the file of a project takes, bytes, and what it would as an MP4 of
/// the ones everything opens; None: that is what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Weight {
    pub of: Arc<Project>,
    pub own: u64,
    pub mp4: Option<u64>,
}

/// `14.2 MB`, as the files' own window says it.
pub fn bytes(n: u64) -> String {
    let mut v = n as f64;
    let mut unit = "B";
    for next in ["kB", "MB", "GB", "TB"] {
        if v < 999.5 {
            break;
        }
        (v, unit) = (v / 1000.0, next);
    }
    if v >= 99.5 || unit == "B" || unit == "kB" { format!("{v:.0} {unit}") } else { format!("{v:.1} {unit}") }
}

/// The same video as the MP4 this window would make.
fn plain(p: &Project) -> Option<Project> {
    let mut q = p.clone();
    formats::encode(&mut q, "mp4");
    q.export.codec.clear();
    (q.export != p.export).then_some(q)
}

impl Studio {
    /// The page that says what it takes is in front.
    fn weighs(&self) -> bool {
        self.tab == Tab::Export && self.sel == Sel::None && self.panel && !self.library && self.exporting.is_none() && !self.p.timeline.is_empty() && !self.holed()
    }

    pub(super) fn weight(&self) -> Option<&Weight> {
        self.weighed.as_ref().filter(|w| *w.of == *self.p)
    }

    /// Something changed, or the page came up.
    pub(super) fn want_weight(&mut self) {
        if self.weighs() && self.weight().is_none() {
            self.effects_push(Effect::Timer { id: "weigh", ms: STILL_MS });
        }
    }

    pub(super) fn weigh_now(&mut self) {
        let old = self.weighing.take();
        if let Some((p, stop)) = &old {
            if self.weighs() && *p == self.p {
                self.weighing = old;
                return;
            }
            stop.store(true, Ordering::Relaxed);
        }
        // Dragging, or playing: later.
        if !self.weighs() || self.weight().is_some() {
            return;
        }
        if self.playing || self.held.is_some() {
            return self.want_weight();
        }
        let (p, stop) = (self.p.clone(), Arc::new(AtomicBool::new(false)));
        self.weighing = Some((p.clone(), stop.clone()));
        self.work(move |tell| {
            let own = weigh(&p, &stop);
            let mp4 = plain(&p).filter(|_| own.is_ok()).map(|q| weigh(&q, &stop));
            tell(Reply::Weighed(p, own.map(|own| (own, mp4.and_then(Result::ok)))));
        });
    }

    pub(super) fn weighed(&mut self, of: Arc<Project>, found: Result<(u64, Option<u64>), String>) {
        if self.weighing.as_ref().is_some_and(|w| Arc::ptr_eq(&w.0, &of)) {
            self.weighing = None;
        }
        match found {
            Ok((own, mp4)) => self.weighed = Some(Weight { of, own, mp4 }),
            // Stopped, or it will be said when it is exported.
            Err(_) => return,
        }
        self.want_weight();
    }

    /// An export has nothing beside it that takes the processor.
    pub(super) fn weigh_no_more(&mut self) {
        if let Some((_, stop)) = self.weighing.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    // -------------------------------------------------------- the marks

    /// From where to where it goes out, if it is not all of it.
    pub fn marks(&self) -> Option<(f64, f64)> {
        let long = cut::length(&self.p);
        Some(range(&self.p, long)).filter(|r| *r != (0.0, long))
    }

    /// It starts or it ends at `t`; where it did already, it does not.
    pub(super) fn put_mark(&mut self, end: bool, t: f64, step: &str) {
        let long = cut::length(&self.p);
        let same = self.marks().is_some_and(|(a, b)| if end { b < long && (b - t).abs() < 1.0 } else { a > 0.0 && (a - t).abs() < 1.0 });
        let t = if !same { t } else if end { long } else { 0.0 };
        self.edit(step, |p| cut::mark(p, end, t));
    }

    // -------------------------------------------------------- the clipboard

    /// By the bar, that can whatever window is in front: an export ends when
    /// it ends. Without a bar, this window.
    pub(super) fn copy_files(&self, paths: Vec<PathBuf>) {
        self.work(move |tell| {
            let words = ["clipboard", "copy-files"].map(String::from).into_iter().chain(paths.iter().map(|p| p.to_string_lossy().into_owned())).collect::<Vec<_>>();
            match crate::ipc::try_daemon(&words) {
                Some(Ok(_)) => {}
                Some(Err(e)) => tell(Reply::Failed(e)),
                None => tell(Reply::Copy(paths)),
            }
        });
    }

    pub(super) fn copy_here(&mut self, paths: &[PathBuf]) {
        let data = ClipData::new("text/uri-list");
        data.set(paths.iter().map(|p| util::path_to_file_uri(p) + "\r\n").collect::<String>().into_bytes());
        self.effects_push(Effect::Copy(data));
    }

    pub(super) fn copies(&self) -> bool {
        self.copy.unwrap_or_else(|| settings::current().b(COPY))
    }

    pub(super) fn set_copies(&mut self, on: bool) {
        self.copy = Some(on);
        let words: Vec<String> = ["settings", "set", COPY, if on { "on" } else { "off" }].map(String::from).into();
        self.work(move |tell| {
            if let Some(Err(e)) = crate::ipc::try_daemon(&words) {
                tell(Reply::Failed(e));
            }
        });
    }
}

// ---------------------------------------------------------------- one after another

/// One of several exports: a recording as it is, or in another format.
#[derive(Clone, Debug)]
pub struct Order {
    pub dir: PathBuf,
    /// None: what is on disk.
    pub p: Option<Arc<Project>>,
    /// One of `formats::PRESETS`, or its own.
    pub format: &'static str,
}

/// Which one goes out now.
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub at: usize,
    pub of: usize,
    pub name: String,
}

/// `NAME.ext` among the others, or `NAME 2.ext`… if it is taken, as `look`
/// says. With its captions: one that was corrected by hand is not lost.
pub fn free(folder: &Path, name: &str, look: &ExportOpts) -> PathBuf {
    let one = |n: &str| folder.join(format!("{n}.{}", look.ext()));
    let beside = look.beside();
    let free = |p: &PathBuf| !p.exists() && beside.iter().all(|k| !p.with_extension(k.ext()).exists());
    std::iter::once(one(name)).chain((2..1000).map(|i| one(&format!("{name} {i}")))).find(free).unwrap_or_else(|| one(name))
}

impl Order {
    fn name(&self) -> String {
        let name = library::name(&self.dir);
        if self.format.is_empty() { name } else { format!("{name} {}", dressed(self.format).2) }
    }

    fn make(&self, folder: &Path, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<PathBuf, String> {
        let mut p = match &self.p {
            Some(p) => (**p).clone(),
            None => library::read(&self.dir)?,
        };
        if !self.format.is_empty() {
            formats::choose(&mut p, self.format);
        }
        let used = |c: &&crate::services::recorder::project::Clip| p.timeline.iter().any(|x| x.clip == c.id);
        if let Some(c) = p.clips.iter().filter(used).find(|c| !library::video(c).is_file()) {
            return Err(format!("{}: {}", library::video(c).display(), tr("ya no está", "no longer there")));
        }
        let out = free(folder, &self.name(), &p.export);
        if !guard::may_write(&out) {
            return Err("not in a test".into());
        }
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        super::export(&p, &out, progress, stop)?;
        library::went_out(&self.dir, &out);
        Ok(out)
    }
}

impl Studio {
    /// What is open, and in the other formats that were asked for.
    pub(super) fn export_formats(&mut self, dir: PathBuf) {
        let own = Order { dir: dir.clone(), p: Some(self.p.clone()), format: "" };
        let also = self.also.iter().map(|&f| Order { dir: dir.clone(), p: Some(self.p.clone()), format: f });
        let all = std::iter::once(own).chain(also).collect();
        self.export_many(all);
    }

    pub(super) fn export_many(&mut self, orders: Vec<Order>) {
        let (Some(first), None) = (orders.first(), &self.exporting) else { return };
        self.batch = Some(Batch { at: 0, of: orders.len(), name: first.name() });
        self.play(false);
        self.write();
        self.weigh_no_more();
        let job = Job { done: 0.0, since: Instant::now(), stop: Arc::default() };
        let (folder, stop, n) = (library::folder(), job.stop.clone(), orders.len());
        (self.exporting, self.exported) = (Some(job), None);
        self.work(move |tell| {
            let (mut done, mut failed) = (Vec::new(), Vec::new());
            for (at, o) in orders.iter().enumerate() {
                tell(Reply::Batch(Batch { at, of: n, name: o.name() }));
                let last = Cell::new(-1.0_f32);
                let told = |v: f32| {
                    let v = (at as f32 + v) / n as f32;
                    if v - last.get() >= 0.004 {
                        last.set(v);
                        tell(Reply::Exporting(v));
                    }
                };
                match o.make(&folder, &told, &stop) {
                    Ok(f) => done.push(f),
                    // One that fails does not stop the rest.
                    Err(e) if !stop.load(Ordering::Relaxed) => failed.push(format!("{}: {e}", o.name())),
                    Err(_) => {}
                }
                if stop.load(Ordering::Relaxed) {
                    break;
                }
            }
            tell(Reply::Batched(done, failed));
        });
    }

    pub(super) fn batched(&mut self, done: Vec<PathBuf>, failed: Vec<String>) {
        (self.exporting, self.batch, self.asks) = (None, None, None);
        let took: u64 = done.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
        let many = done.len() + failed.len() > 1;
        if let Some(e) = failed.first() {
            let more = if failed.len() > 1 { format!("  +{}", failed.len() - 1) } else { String::new() };
            self.say(format!("{e}{more}"), true);
        } else if let Some(one) = done.first() {
            let name = one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut said = if many { tr("{} videos", "{} videos").replace("{}", &done.len().to_string()) } else { name };
            said += &format!("  ·  {}", bytes(took));
            if self.copies() {
                said += tr("  ·  copiado", "  ·  copied");
            }
            self.say(said, false);
        }
        self.exported = done.first().cloned();
        if self.copies() && !done.is_empty() {
            self.copy_files(done);
        }
        if self.library {
            self.look_at_shelf();
        }
        self.want_weight();
    }

    pub(super) fn turn_format(&mut self, name: &'static str) {
        match self.also.iter().position(|f| *f == name) {
            Some(i) => {
                self.also.remove(i);
            }
            None => self.also.push(name),
        }
    }
}

// ---------------------------------------------------------------- in the panel

/// The other formats it goes out in, in the same go.
pub fn also(st: &Studio) -> Element<Msg> {
    let own = formats::now(&st.p).map(|p| p.name);
    let one = |f: &'static formats::Preset| {
        let on = st.also.contains(&f.name);
        let msg = (own != Some(f.name)).then_some(Msg::Also(f.name));
        let (_, icon, name, _) = dressed(f.name);
        button(icon, 34.0, if on { Look::On } else { Look::Raised }, msg, &format!("st_also_{}", f.name), name).expand(true).halign(Align::Fill)
    };
    ui::row(formats::PRESETS.iter().filter(|p| p.size.is_some()).map(one).collect()).spacing(6.0).homogeneous(true).halign(Align::Fill)
}

/// Where it starts, where it ends, and all of it again.
pub fn marks(st: &Studio) -> Element<Msg> {
    let long = cut::length(&st.p);
    let set = st.marks();
    let (from, to) = set.unwrap_or((0.0, long));
    let one = |a: Action, t: f64, on: bool| {
        let time = label(clock(t, true), 13.0).valign(Align::Center).expand(true);
        ui::row(vec![glyph(a.icon(), 16.0), if on { strong(time) } else { dim(time) }])
            .spacing(8.0)
            .valign(Align::Center)
            .expand(true)
            .halign(Align::Fill)
            .with(|s| {
                s.height = Some(34.0);
                s.padding = Edges::vh(0.0, 11.0);
                s.radius = Radius::all(12.0);
                s.background = Some(common());
            })
            .hover(fill(common_hover()))
            .on_click(Msg::Do(a))
            .key(format!("st_{}", a.id()))
            .tooltip(st.keys.tip(a))
    };
    let mut v = vec![one(Action::MarkIn, from, from > 0.0), one(Action::MarkOut, to, to < long)];
    if set.is_some() {
        v.push(button(g::X, 34.0, Look::Raised, Some(Msg::Do(Action::MarkNone)), "st_mark-none", &st.keys.tip(Action::MarkNone)));
    }
    ui::row(v).spacing(6.0).halign(Align::Fill)
}

/// How much more, or less, it takes than the MP4.
fn against(own: u64, mp4: u64) -> (String, bool) {
    let by = (own as f64 / mp4.max(1) as f64 - 1.0) * 100.0;
    let said = if by >= 900.0 { format!("{:.0}×", by / 100.0 + 1.0) } else { format!("{}{}", if by < 0.0 { "−" } else { "+" }, crate::i18n::percent(by.abs())) };
    (said, by <= 0.0)
}

/// What it takes: the real one once it is made.
pub fn weight(st: &Studio, made: Option<&Path>) -> Element<Msg> {
    let real = made.and_then(|f| std::fs::metadata(f).ok()).map(|m| m.len());
    let new = st.weight();
    let shown = new.or(st.weighed.as_ref());
    let own = match (real, shown) {
        (Some(n), _) => bytes(n),
        (None, Some(w)) => format!("≈ {}", bytes(w.own)),
        (None, None) => "…".into(),
    };
    let faint = |e: Element<Msg>| if new.is_none() && real.is_none() { dim(e) } else { e };
    let mut v = vec![sign(ic::WEIGHT), faint(strong(label(own, 13.0))).valign(Align::Center).expand(true)];
    if let Some((w, mp4)) = shown.and_then(|w| Some((w, w.mp4?))) {
        let (said, less) = against(real.unwrap_or(w.own), mp4);
        v.push(dim(label(format!("MP4 ≈ {}", bytes(mp4)), 13.0)).valign(Align::Center));
        let ink = if less { kit::green() } else { kit::peach() };
        v.push(ui::row(vec![strong(label(said, 12.0))]).valign(Align::Center).with(|s| {
            s.padding = Edges::vh(2.0, 6.0);
            s.radius = Radius::all(7.0);
            s.background = Some(ink.alpha(if new.is_some() { 0.18 } else { 0.08 }));
            s.color = Some(ink);
        }));
    }
    ui::row(v).spacing(6.0).halign(Align::Fill).with(|s| s.height = Some(24.0)).key("st_weight")
}

/// The file is on the clipboard when it is ready.
pub fn copies(st: &Studio) -> Element<Msg> {
    let on = st.copies();
    ui::row(vec![sign(ic::COPY_FILE), label(tr("Copiar al terminar", "Copy when done"), 13.0).valign(Align::Center).expand(true), kit::switch("editor/st_copy", on)])
        .spacing(4.0)
        .halign(Align::Fill)
        .with(|s| s.height = Some(24.0))
        .on_click(Msg::Copies(!on))
        .key("st_copy")
}

#[cfg(test)]
mod tests {
    use super::super::tests::{key, show, with};
    use super::*;

    #[test]
    fn sizes_are_said_as_files_are() {
        assert_eq!([0, 999, 1_000, 850_400, 999_600, 14_240_000, 312_000_000, 1_250_000_000].map(bytes), ["0 B", "999 B", "1 kB", "850 kB", "1.0 MB", "14.2 MB", "312 MB", "1.2 GB"].map(String::from));
        assert_eq!((against(60, 100), against(250, 100), against(1500, 100)), (("−40%".into(), true), ("+150%".into(), false), ("15×".into(), false)));
    }

    #[test]
    fn it_is_put_beside_the_mp4_there_would_be() {
        let mut p = Project::default();
        assert_eq!(plain(&p), None);
        p.export.codec = "av1".into();
        assert_eq!(plain(&p).unwrap().export, Default::default());
        let mut p = Project::default();
        formats::encode(&mut p, "gif");
        assert_eq!(plain(&p).unwrap().export, Default::default());
    }

    #[test]
    fn it_is_weighed_when_it_is_looked_at_and_no_more_than_once() {
        let mut st = with(super::super::cut::tests::project());
        st.weigh_now();
        assert!(st.weighing.is_none(), "nobody is looking");
        let _ = ui::App::update(&mut st, Msg::Tab(Tab::Export));
        let sent = st.sent.get();
        st.weigh_now();
        st.weigh_now();
        assert_eq!(st.sent.get(), sent + 1);
        // One that was of something else does not count as this one.
        let old = st.weighing.clone().unwrap();
        st.edit("q", |p| p.export.quality = 0.3);
        // It looked for its files, that are on no disk.
        st.missing.clear();
        st.weigh_now();
        assert!(old.1.load(Ordering::Relaxed) && !st.weighing.as_ref().unwrap().1.load(Ordering::Relaxed));
        st.weighed(old.0, Ok((5, None)));
        assert!(st.weight().is_none() && st.weighed.is_some() && st.weighing.is_some());
        st.weighed(st.p.clone(), Ok((7_000_000, Some(14_000_000))));
        assert_eq!(st.weight().map(|w| w.own), Some(7_000_000));
        show(&st);
    }

    #[test]
    fn the_part_that_goes_out_is_marked_by_key_and_by_hand() {
        let mut st = with(super::super::cut::tests::project());
        assert_eq!(st.marks(), None);
        st.go_to(2_000.0);
        assert!(key(&mut st, "shift+i"));
        st.go_to(6_000.0);
        key(&mut st, "shift+o");
        assert_eq!((st.marks(), st.p.export.range), (Some((2_000.0, 6_000.0)), Some([2_000, 6_000])));
        // An end before the start is a new part, that starts with the video.
        st.go_to(1_000.0);
        key(&mut st, "shift+o");
        assert_eq!(st.marks(), Some((0.0, 1_000.0)));
        // The two of the end were one after another: one step.
        key(&mut st, "ctrl+z");
        assert_eq!(st.marks(), Some((2_000.0, cut::length(&st.p))));
        assert!(key(&mut st, "ctrl+shift+i"));
        assert_eq!((st.marks(), st.p.export.range), (None, None));
        assert!(!st.can(Action::MarkNone));
        // The same key on the mark takes it off, and the other one stays.
        for (keys, left) in [("shift+i", (0.0, 6_000.0)), ("shift+o", (2_000.0, cut::length(&st.p)))] {
            st.edit("both", |p| p.export.range = Some([2_000, 6_000]));
            st.go_to(if keys == "shift+i" { 2_000.0 } else { 6_000.0 });
            key(&mut st, keys);
            assert_eq!(st.marks(), Some(left), "{keys}");
        }
        st.edit("none", |p| p.export.range = None);
        // All of it is no part.
        st.go_to(0.0);
        key(&mut st, "shift+i");
        assert_eq!(st.p.export.range, None);
    }
}
