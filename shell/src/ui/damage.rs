//! Retained per-element paint fingerprints. Parent changes invalidate descendants
//! (inherited styles, opacity and scroll clips); sibling changes stay independent.
use super::{
    element::Element,
    hash::{local_hash, placeless_hash},
    layout::{child_at, LNode, RectF},
    paint::{only_hangs, paint_bounds},
    shape::{Drawn, Through},
    slide::Step,
    state::ViewState,
};

#[derive(Clone, Copy)]
struct Stamp {
    hash: u64,
    rect: RectF,
    content: RectF,
    clip: Option<RectF>,
    visible: bool,
    outset: f32,
    bounds: Option<RectF>,
    end: usize,
    paints_box: bool,
    /// All it is: a box that hangs.
    hangs: Option<Drawn>,
    /// A `live` canvas: its generation, and what changed since which one.
    live: Option<(u64, Option<(u64, RectF)>)>,
    /// Where its lens is, and how (`glass::lens`), and whether it is lifted: what is behind the
    /// window is seen in it then, and that does not go with a list.
    lens: Option<([u32; 3], RectF, bool)>,
    /// A big list, or what scrolls in it: its hash wherever it is.
    placeless: Option<u64>,
    /// It shows what is under it (`Style::on_page`).
    page: bool,
}

impl Stamp {
    /// The same `by` further down.
    fn moved(mut self, by: f32) -> Self {
        if by != 0.0 {
            let down = |r: RectF| r.offset((0.0, by));
            (self.rect, self.content) = (down(self.rect), down(self.content));
            (self.clip, self.bounds) = (self.clip.map(down), self.bounds.map(down));
            self.lens = self.lens.map(|(is, r, lifted)| (is, down(r), lifted));
        }
        self
    }
}

#[derive(Default)]
pub struct Damage {
    old: Vec<Stamp>,
    next: Vec<Stamp>,
    path: Vec<u32>,
    /// The big lists of the tree, by their stamps.
    lists: Vec<(usize, Vec<u32>)>,
    /// The one that scrolled.
    step: Option<Step>,
    /// What is behind it was painted again since (`only`).
    spoiled: bool,
    pub rects: Vec<RectF>,
    /// Where the ones that show what is under them are.
    pages: Vec<RectF>,
}

fn union(a: RectF, b: RectF) -> RectF {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    RectF::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

/// A frame is painted in this many parts at most.
const MOST: usize = 4;
/// Past this many it is a list that changed, and it is close together.
const MANY: usize = 24;

fn join(rects: &mut Vec<RectF>) {
    let mut i = 0;
    while i < rects.len() {
        let mut j = i + 1;
        while j < rects.len() {
            let (a, b) = (rects[i], rects[j]);
            let u = union(a, b);
            if a.inset(-2.0, -2.0, -2.0, -2.0).intersect(&b).is_some() || u.w * u.h <= a.w * a.h + b.w * b.h + 256.0 {
                rects[i] = u;
                rects.swap_remove(j);
                // The enlarged rect may overlap an earlier candidate.
                j = i + 1;
            } else {
                j += 1;
            }
        }
        i += 1;
    }
}

/// The two whose union has the least that neither had.
fn closest(rects: &[RectF]) -> Option<(usize, usize)> {
    let area = |r: RectF| r.w * r.h;
    let pairs = (0..rects.len()).flat_map(|i| (i + 1..rects.len()).map(move |j| (i, j)));
    let more = |&(i, j): &(usize, usize)| area(union(rects[i], rects[j])) - area(rects[i]) - area(rects[j]);
    pairs.min_by(|a, b| more(a).total_cmp(&more(b)))
}

impl Damage {
    fn collect<M>(&mut self, el: &Element<M>, n: &LNode, vs: &ViewState) {
        let i = self.next.len();
        // A scroll indicator also moves when only the content's height does.
        let bar = matches!(el.kind, super::element::Kind::Scroll { bar: Some(_), .. });
        let mut hash = local_hash(el, vs, &self.path);
        if bar {
            hash = hash.rotate_left(7) ^ u64::from(n.scroll_max.to_bits());
        }
        let live = match (&el.kind, &el.live) {
            (super::element::Kind::Canvas { gen, .. }, Some(l)) => {
                let part = l.changed.map(|[x0, y0, x1, y1]| {
                    (l.from, RectF::new(n.content.x + x0, n.content.y + y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)))
                });
                Some((*gen, part))
            }
            _ => None,
        };
        let list = super::slide::is(el, n).is_some();
        if list {
            self.lists.push((i, self.path.clone()));
        }
        let scrolls = list || self.lists.last().is_some_and(|l| l.0 + 1 == i);
        self.next.push(Stamp {
            hash,
            placeless: scrolls.then(|| placeless_hash(el, vs, &self.path)),
            rect: n.rect,
            content: n.content,
            clip: n.clip,
            visible: n.visible,
            outset: n.paint_outset,
            bounds: paint_bounds(el, n),
            live,
            lens: super::glass::lens::has(el, &self.path).and_then(|l| {
                let shape = super::glass::lens::Shape::of(&l, n.content, vs.icons.lenses.scale)?;
                Some((super::glass::lens::now_of(&l).bits(), shape.band(), shape.clear() > 0.0))
            }),
            hangs: only_hangs(el, n).map(|d| Drawn { through: Through { behind: if d.look.rim > 0.0 { vs.glass } else { 0 }, ..d.through }, ..d }),
            page: el.style.on_page && el.style.made == super::element::Made::Glass && el.visible && n.visible,
            end: 0,
            paints_box: bar || !matches!(
                el.kind,
                super::element::Kind::Box { .. }
                    | super::element::Kind::Overlay { .. }
                    | super::element::Kind::CenterBox { .. }
                    | super::element::Kind::Scroll { .. }
                    | super::element::Kind::Spacer
            ) || [
                &el.style,
                el.hover.as_deref().unwrap_or(&el.style),
                el.pressed.as_deref().unwrap_or(&el.style),
            ]
            .iter()
            .any(|s| {
                s.background.is_some()
                    || s.meter.is_some()
                    || s.border_color.is_some()
                    || !s.shadows.is_empty()
            }),
        });
        for (j, child) in n.children.iter().enumerate() {
            if let Some(el) = child_at(el, j) {
                self.path.push(j as u32);
                self.collect(el, child, vs);
                self.path.pop();
            }
        }
        self.next[i].end = self.next.len();
    }

    fn add_bounds(&mut self, bounds: Option<RectF>, viewport: RectF) {
        if let Some(r) = bounds.and_then(|r| r.intersect(&viewport)) {
            self.rects.push(RectF::new(
                r.x.floor(),
                r.y.floor(),
                r.right().ceil() - r.x.floor(),
                r.bottom().ceil() - r.y.floor(),
            ));
        }
    }

    /// How far the list `j` scrolled, if that is all it did but for what its rows say.
    fn slid(&self, i: usize, j: usize) -> Option<f32> {
        let (a, b) = (self.old[i], self.next[j]);
        let (from, to) = (self.old.get(i + 1).filter(|_| a.end > i + 1)?, self.next.get(j + 1).filter(|_| b.end > j + 1)?);
        let same = |a: &Stamp, b: &Stamp| a.placeless.is_some() && a.placeless == b.placeless && a.visible && b.visible && !a.paints_box && !b.paints_box;
        let own = |s: &Stamp| Stamp { paints_box: false, ..*s };
        if !same(&own(&a), &own(&b)) || (a.rect, a.content, a.clip) != (b.rect, b.content, b.clip) || !same(from, to) {
            return None;
        }
        let by = to.rect.y - from.rect.y;
        let still = (from.rect.x, from.rect.w, from.clip, to.clip) == (to.rect.x, to.rect.w, None, None);
        (still && by != 0.0 && by.fract() == 0.0 && by.abs() < b.content.h).then_some(by)
    }

    /// What is in `i` and in `j`, one by one. The first was `by` further up.
    fn within(&mut self, i: usize, j: usize, viewport: RectF, by: f32) {
        let (from, to) = (self.old[i].end, self.next[j].end);
        let (mut ai, mut bi) = (i + 1, j + 1);
        while ai < from || bi < to {
            let ap = (ai < from).then_some(ai);
            let bp = (bi < to).then_some(bi);
            self.diff(ap, bp, viewport, by);
            if let Some(k) = ap {
                ai = self.old[k].end;
            }
            if let Some(k) = bp {
                bi = self.next[k].end;
            }
        }
    }

    fn diff(&mut self, old: Option<usize>, next: Option<usize>, viewport: RectF, by: f32) {
        match (old, next) {
            (Some(i), Some(j)) => {
                if let Some(down) = self.lists.iter().any(|l| l.0 == j && self.step.is_none()).then(|| self.slid(i, j)).flatten() {
                    let b = self.next[j];
                    let clip = b.clip.expect("a list");
                    let before = std::mem::take(&mut self.rects);
                    self.within(i + 1, j + 1, clip, down);
                    join(&mut self.rects);
                    let again = std::mem::replace(&mut self.rects, before);
                    let path = self.lists.iter().find(|l| l.0 == j).expect("a list").1.clone();
                    let alone = !self.rects.iter().any(|r| r.intersect(&clip).is_some());
                    self.step = Some(Step { path, clip, by: down as i32, again, alone });
                    // Its indicator is beside what scrolls.
                    if b.paints_box {
                        self.add_bounds(Some(RectF::new(clip.right(), b.rect.y, b.rect.right() - clip.right(), b.rect.h)), viewport);
                    }
                    return;
                }
                let (a, b) = (self.old[i].moved(by), self.next[j]);
                let same_box = (a.rect, a.content, a.clip, a.visible) == (b.rect, b.content, b.clip, b.visible);
                if let (Some((shown, _)), Some((new, part)), true) = (a.live, b.live, same_box) {
                    if new != shown {
                        let part = part.filter(|(from, _)| *from == shown).map_or(b.content, |(_, part)| part);
                        if part.w > 0.0 && part.h > 0.0 {
                            self.add_bounds(part.intersect(&b.content), viewport);
                        }
                        return;
                    }
                }
                if let (Some(was), Some(is), true) = (a.hangs, b.hangs, a.clip == b.clip && by == 0.0) {
                    for r in was.dirty(&is) {
                        self.add_bounds(Some(RectF::new(r.x0 as f32, r.y0 as f32, (r.x1 - r.x0) as f32, (r.y1 - r.y0) as f32)), viewport);
                    }
                    return;
                }
                if a.hash != b.hash
                    || a.clip != b.clip
                    || a.visible != b.visible
                    || a.outset != b.outset
                    || by != 0.0 && b.hangs.is_some()
                    || ((a.paints_box || b.paints_box)
                        && (a.rect != b.rect || a.content != b.content))
                {
                    self.add_bounds(a.bounds, viewport);
                    self.add_bounds(b.bounds, viewport);
                    return;
                }
                if a.lens != b.lens || by != 0.0 && b.lens.is_some_and(|l| l.2) {
                    self.add_bounds(a.lens.map(|l| l.1), viewport);
                    self.add_bounds(b.lens.map(|l| l.1), viewport);
                }
                self.within(i, j, viewport, by);
            }
            (Some(i), None) => self.add_bounds(self.old[i].moved(by).bounds, viewport),
            (None, Some(j)) => self.add_bounds(self.next[j].bounds, viewport),
            (None, None) => {}
        }
    }

    fn bound(&mut self) {
        // Merge overlaps and nearby small rectangles, avoiding repeated paints.
        join(&mut self.rects);
        // Every paint traverses ancestors (including panel backgrounds and
        // clipped layers). Bound that cost when many list leaves change,
        // while keeping the fallback inside the changed content's bounds:
        // the two that add the least to paint become one, so that a label
        // far from a picture does not bring all that is between them.
        while self.rects.len() > MOST {
            let two = (self.rects.len() <= MANY).then(|| closest(&self.rects)).flatten();
            let Some((i, j)) = two else {
                let bbox = self.rects.iter().copied().reduce(union).unwrap();
                self.rects.clear();
                self.rects.push(bbox);
                break;
            };
            self.rects[i] = union(self.rects[i], self.rects[j]);
            self.rects.swap_remove(j);
            join(&mut self.rects);
        }
    }

    /// A pane that shows the page it is over is painted whole, with all that is under it: it is
    /// made of what is painted there, and outside of what is painted again that has it on.
    fn pages(&mut self, viewport: RectF) {
        for _ in 0..4 {
            let holds = |r: &RectF, p: &RectF| r.x <= p.x && r.y <= p.y && r.right() >= p.right() && r.bottom() >= p.bottom();
            let cut: Vec<RectF> = self.pages.iter().filter(|p| self.rects.iter().any(|r| r.intersect(p).is_some()) && !self.rects.iter().any(|r| holds(r, p))).copied().collect();
            if cut.is_empty() {
                return;
            }
            for p in cut {
                self.add_bounds(Some(p), viewport);
            }
            self.bound();
        }
        // They go round: all of it.
        let all = self.pages.iter().chain(&self.rects).copied().reduce(union);
        self.rects.clear();
        self.add_bounds(all, viewport);
    }

    /// Everything is as it was: only what is there is painted again.
    pub fn only(&mut self, rects: &[RectF], viewport: RectF) {
        self.spoiled |= !rects.is_empty();
        self.rects.clear();
        for r in rects {
            self.add_bounds(Some(*r), viewport);
        }
        self.bound();
        self.pages(viewport);
    }

    pub fn update<M>(
        &mut self,
        el: &Element<M>,
        n: &LNode,
        vs: &ViewState,
        viewport: RectF,
        force: bool,
    ) {
        self.rects.clear();
        self.next.clear();
        self.lists.clear();
        self.step = None;
        self.collect(el, n, vs);
        self.pages = self.next.iter().filter(|s| s.page).filter_map(|s| s.rect.intersect(&viewport)).collect();
        let all = force || self.old.is_empty();
        if std::mem::take(&mut self.spoiled) || !vs.spoiled.is_empty() {
            vs.list.borrow_mut().spoil();
        }
        if all {
            self.rects.push(viewport);
        } else {
            // Walk corresponding child positions independently. A row gaining a
            // description or a filter removing rows must not shift every stamp
            // after it, nor invalidate unrelated ancestors and siblings.
            self.diff(Some(0), Some(0), viewport, 0.0);
            for r in &vs.spoiled {
                self.add_bounds(Some(*r), viewport);
            }
            // The one that scrolled is painted by itself, in its way.
            let step = self.step.take();
            // Some of it is out of the window, or under a pane that shows it: as any other.
            let out = step.as_ref().is_some_and(|s| s.clip.intersect(&viewport) != Some(s.clip) || self.pages.iter().any(|p| p.intersect(&s.clip).is_some()));
            let step = if out { self.add_bounds(step.map(|s| s.clip), viewport); None } else { step };
            let list = step.as_ref().map(|s| s.clip);
            if let Some(clip) = list {
                self.rects.retain(|r| r.intersect(&clip) != Some(*r));
            }
            self.bound();
            self.pages(viewport);
            self.rects.extend(list);
            self.step = step;
        }
        vs.list.borrow_mut().begin(self.step.take(), &self.rects, all);
        std::mem::swap(&mut self.old, &mut self.next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bus::TOPICS,
        ui::{
            self,
            layout::{Ctx, Layouter},
            paint::{ink_bounds, Painter},
            scale::Scale,
            state::ViewState,
        },
        views::{self, BarPos, State},
    };
    use std::collections::{HashMap, HashSet};
    use tiny_skia::Pixmap;

    fn fixture(pos: BarPos) -> State {
        let mut topics = HashMap::new();
        for &name in TOPICS {
            let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("reference/topics/{name}.json"));
            if let Ok(s) = std::fs::read_to_string(p) {
                topics.insert(name, serde_json::from_str(&s).unwrap());
            }
        }
        let cover = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/wallpapers/drawn-1.jpg");
        let player = serde_json::json!({"busName":"org.mpris.MediaPlayer2.spotify","name":"spotify","icon":"\u{f1bc}",
            "title":"Fixture track","artist":"Fixture artist","cover":cover,"status":"Playing",
            "canNext":true,"canPrev":true,"canPlay":true,"shuffle":false,"loop":"None","volume":65.0,"length":245.0,"lengthStr":"4:05"});
        topics.insert(
            "media",
            serde_json::json!({"preferred":player,"players":[player]}),
        );
        topics.insert("media_positions",serde_json::json!({"spotify":{"position":98.0,"positionStr":"1:38","length":245.0,"lengthStr":"4:05"}}));
        State {
            notch: Default::default(),
            pos,
            screen: ui::Screen {
                width: 1600,
                height: 1000,
            },
            topics,
            open: HashSet::new(),
            launcher_query: String::new(),
            clipboard_query: String::new(),
            ui: HashMap::new(),
        }
    }
    fn tree(name: &str, st: &State) -> Element<views::Msg> {
        match name {
            "systray" => views::tray::popup(st, st.screen),
            "tray_menu" => views::tray::menu(st, st.screen),
            "rog" => views::rog::panel(st, st.screen),
            "calendar" => views::popups::calendar(st),
            "media" => views::popups::media(st),
            "quicksettings" => views::popups::quicksettings(st),
            "powermenu" => views::popups::powermenu(st),
            "app_launcher" => views::tools::app_launcher(st),
            "clipboard" => views::tools::clipboard(st),
            "wallpapers" => views::tools::wallpapers(st),
            "display" => views::tools::display(st),
            "keyboard" => views::tools::keyboard(st),
            "settings" => views::settings::view(st),
            "bar" => {
                if st.pos == BarPos::Left {
                    views::bar::vertical(st)
                } else {
                    views::bar::horizontal(st)
                }
            }
            "osd" => views::osd::volume(st),
            name => views::notch::view(st, name, st.screen).unwrap(),
        }
    }
    fn copy_region(dst: &mut Pixmap, src: &Pixmap, x: usize, y: usize) {
        let stride = dst.width() as usize * 4;
        let row = src.width() as usize * 4;
        for j in 0..src.height() as usize {
            let offset = (j + y) * stride + x * 4;
            dst.data_mut()[offset..offset + row]
                .copy_from_slice(&src.data()[j * row..(j + 1) * row]);
        }
    }
    /// What `damage` says is painted again, over what there was.
    fn by_parts(cx: &mut Ctx, vs: &ViewState, damage: &Damage, el: &Element<()>, n: &LNode, kept: &mut Pixmap) {
        let (w, h) = (kept.width(), kept.height());
        for r in &damage.rects {
            let laid = vs.list.borrow().over(*r).is_some();
            let mut mask = tiny_skia::Mask::new(w, h).unwrap();
            for y in r.y as usize..r.bottom() as usize {
                let row = y * w as usize + r.x as usize..y * w as usize + r.right() as usize;
                if !laid {
                    kept.data_mut()[row.start * 4..row.end * 4].fill(0);
                }
                mask.data_mut()[row].fill(255);
            }
            Painter::new(cx, vs).paint_damage(el, n, kept, (0.0, 0.0), &mask, *r);
        }
    }
    /// A big list that scrolls moves its rows as they were painted; under a pane that shows the
    /// page they are painted, or the pane would go with them. Either way it is a whole frame.
    #[test]
    fn a_list_under_a_pane_over_the_page_is_not_moved_by_its_pixels() {
        use crate::theme::{scoped, scoped_palette, ColorStyle, Palette, Theme};
        use crate::ui::glass::{Behind, On, Recipe};
        use crate::ui::{Align, Color, Fill, Radius, Style};
        const W: u32 = 400;
        const H: u32 = 300;
        let tree = |pane: bool| -> Element<()> {
            let row = |i: u8| {
                let mark = ui::row(vec![ui::text(format!("Row {i}"))]).halign(Align::Start).valign(Align::Fill);
                mark.with(move |s: &mut Style| (s.height, s.background) = (Some(30.0), (i % 3 == 0).then(|| Color::rgb(250, 4 * i, 40))))
            };
            let list = ui::scroll("rows", ui::column((0..60).map(row).collect()));
            let strip = ui::row(vec![ui::text("Ghost")]).halign(Align::Center).valign(Align::End).with(|s: &mut Style| {
                s.fill(Fill::thin(Color::hex(0x2b2f3a)));
                (s.on_page, s.width, s.height) = (true, Some(240.0), Some(50.0));
                s.radius = Radius::all(20.0);
                s.margin.bottom = 20.0;
            });
            let all = std::iter::once(list).chain(pane.then_some(strip)).collect();
            ui::overlay(all).halign(Align::Fill).valign(Align::Fill).with(|s| s.fill(Fill::glass(Color::hex(0x1c1f27))))
        };
        for theme in [Theme::Dark, Theme::Light] {
            scoped_palette(Some(Palette::Glass));
            scoped(Some((theme, ColorStyle::default())));
            let behind = std::sync::Arc::new(Behind::flat(0xff80_8080, (W as usize, H as usize), (0, 0), &Recipe::now().unwrap(), None));
            let on = || Ctx { on: Some(On { behind: behind.clone(), at: (0, 0), scale: 1.0, clear: false, ground: None }), ..Default::default() };
            let (mut cx, mut vs, mut damage) = (on(), ViewState::default(), Damage::default());
            let mut kept = Pixmap::new(W, H).unwrap();
            let viewport = RectF::new(0.0, 0.0, W as f32, H as f32);
            // It scrolls; the pane comes, over what is kept of the list; under it; and it goes.
            for (step, (off, pane)) in [(0.0, false), (37.0, false), (81.0, false), (81.0, true), (120.0, true), (90.0, true), (140.0, false), (150.0, false)].into_iter().enumerate() {
                vs.scroll.insert("rows".into(), off);
                let el = tree(pane);
                let n = Layouter::new(&mut cx, &vs).layout(&el, W as f32, H as f32);
                damage.update(&el, &n, &vs, viewport, step == 0);
                assert_eq!(vs.list.borrow().moves(), step > 0 && !pane, "step {step}");
                by_parts(&mut cx, &vs, &damage, &el, &n, &mut kept);
                vs.list.get_mut().rest();
                let mut fresh = ViewState::default();
                fresh.scroll.insert("rows".into(), off);
                let mut full = Pixmap::new(W, H).unwrap();
                Painter::new(&mut on(), &fresh).paint_root(&el, &n, &mut full);
                let far = kept.data().iter().zip(full.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(far <= 1, "{theme:?}, step {step}: {far}");
            }
            scoped(None);
            scoped_palette(None);
        }
    }

    /// A page of colors with a pane over it that shows it (`Style::on_page`), also while it
    /// fades in: what is painted again of it is what a whole frame has, to the byte.
    #[test]
    fn a_pane_over_a_page_is_painted_with_all_that_is_under_it() {
        use crate::theme::{scoped, scoped_palette, ColorStyle, Palette, Theme};
        use crate::ui::glass::{Behind, On, Recipe};
        use crate::ui::{Align, Color, Element, Fill, Radius, Style};
        const W: u32 = 400;
        const H: u32 = 300;
        for theme in [Theme::Dark, Theme::Light] {
            scoped_palette(Some(Palette::Glass));
            scoped(Some((theme, ColorStyle::default())));
            let recipe = Recipe::now().unwrap();
            let behind = std::sync::Arc::new(Behind::flat(0xff80_8080, (W as usize, H as usize), (0, 0), &recipe, None));
            let mut cx = Ctx { on: Some(On { behind, at: (0, 0), scale: 1.0, clear: false, ground: None }), ..Default::default() };
            let vs = ViewState::default();
            let viewport = RectF::new(0.0, 0.0, W as f32, H as f32);
            let block = |x: f32, w: f32, c: Color| {
                ui::row::<()>(vec![]).halign(Align::Start).valign(Align::Fill).with(move |s| {
                    (s.width, s.background) = (Some(w), Some(c));
                    s.margin.left = x;
                })
            };
            let tree = |i: u8, shown: f32| -> Element<()> {
                let strip = ui::row(vec![ui::text("Ghost")]).halign(Align::Center).valign(Align::End).with(|s: &mut Style| {
                    s.fill(Fill::thin(Color::hex(0x2b2f3a)));
                    (s.on_page, s.width, s.height, s.opacity) = (true, Some(240.0), Some(50.0), shown);
                    s.radius = Radius::all(20.0);
                    s.margin.bottom = 20.0;
                });
                // Only what is under one end of it changes.
                ui::overlay(vec![block(0.0, 200.0, Color::rgb(250, 250, 250)), block(200.0, 200.0, Color::rgb(10, 40, 90)), block(90.0, 12.0, Color::rgb(40 * i, 200, 20)), strip])
                    .halign(Align::Fill)
                    .valign(Align::Fill)
                    .with(|s| s.fill(Fill::glass(Color::hex(0x1c1f27))))
            };
            let mut damage = Damage::default();
            let mut kept = Pixmap::new(W, H).unwrap();
            let mut before: Option<Pixmap> = None;
            for (step, shown) in [1.0, 1.0, 0.5, 1.0].into_iter().enumerate() {
                let el = tree(step as u8, shown);
                let n = Layouter::new(&mut cx, &vs).layout(&el, W as f32, H as f32);
                let mut full = Pixmap::new(W, H).unwrap();
                Painter::new(&mut cx, &vs).paint_root(&el, &n, &mut full);
                damage.update(&el, &n, &vs, viewport, step == 0);
                let strip = n.children[3].rect;
                assert!(step == 0 || damage.rects.iter().any(|r| r.x <= strip.x && r.right() >= strip.right()), "{:?}", damage.rects);
                by_parts(&mut cx, &vs, &damage, &el, &n, &mut kept);
                // (Next to it something may be a step of 255 away: its pane is cut in other parts.)
                let far = kept.data().iter().zip(full.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(far <= 1, "step {step}: {far}");
                // It is of what is under it: light at its left and dark at its right, and not the
                // gray that is behind the window.
                let at = |pm: &Pixmap, x: f32| pm.pixel((strip.x + x) as u32, (strip.y + 25.0) as u32).unwrap().green();
                // (Past what it says, that is at its start.)
                assert!(at(&full, 70.0) > at(&full, 220.0) + 10, "{} {}", at(&full, 70.0), at(&full, 220.0));
                assert!(before.is_none_or(|b| b.data() != full.data()));
                before = Some(full);
            }
            scoped(None);
            scoped_palette(None);
        }
    }

    #[test]
    fn every_popup_damage_and_crop_match_full_render_at_both_scales() {
        for scale in [1.0, 1.6] {
            let mut cx = Ctx {
                scale: Scale::new(scale),
                ..Default::default()
            };
            for pos in [BarPos::Left, BarPos::Top] {
                for name in views::POPUPS.iter().copied().filter(|n| *n != "welcome").chain(["bar", "osd"]) {
                    let mut st = fixture(pos);
                    let (lw, lh) = if name == "bar" {
                        if pos == BarPos::Left {
                            (53, 1000)
                        } else {
                            (1600, 35)
                        }
                    } else {
                        (1600, 1000)
                    };
                    let (w, h) = (cx.scale.px(lw as f32) as u32, cx.scale.px(lh as f32) as u32);
                    let viewport = RectF::new(0.0, 0.0, w as f32, h as f32);
                    let mut vs = ViewState {
                        blink_on: true,
                        ..Default::default()
                    };
                    let mut damage = Damage::default();
                    let mut retained = Pixmap::new(w, h).unwrap();
                    let mut crop_damage = Damage::default();
                    let mut crop_retained: Option<Pixmap> = None;
                    let mut previous_crop = None;
                    for step in 0..if name == "app_launcher" { 10 } else { 4 } {
                        if step == 1 {
                            vs.blink_on = false;
                        }
                        if step == 2 {
                            st.launcher_query = "a".into();
                            st.clipboard_query = "a".into();
                            if let Some(sys) = st.topics.get_mut("sys") {
                                sys["clock"]["minutes"] = "59".into();
                                sys["cpu"] = 42.into();
                            }
                        }
                        if step >= 4 && name == "app_launcher" {
                            let apps = st.topics.get_mut("apps").unwrap().as_array_mut().unwrap();
                            match step {
                                4 => {
                                    apps.remove(1);
                                }
                                5 => {
                                    apps.truncate(2);
                                }
                                6 => {
                                    apps[0]["description"] = "".into();
                                }
                                7 => {
                                    apps.swap(0, 1);
                                }
                                8 => {
                                    apps.clear();
                                }
                                _ => {}
                            }
                        }
                        let mut el = tree(name, &st);
                        cx.scale.element(&mut el);
                        if let Some(key) = super::super::x11::first_autofocus(&el) {
                            vs.focus = Some(key);
                        }
                        let n = Layouter::new(&mut cx, &vs).layout(&el, w as f32, h as f32);
                        if step == 3 {
                            vs.hover =
                                ui::layout::hit_test(&n, cx.scale.px(140.0), cx.scale.px(100.0));
                        }
                        let n = Layouter::new(&mut cx, &vs).layout(&el, w as f32, h as f32);
                        let mut full = Pixmap::new(w, h).unwrap();
                        Painter::new(&mut cx, &vs).paint_root(&el, &n, &mut full);
                        damage.update(&el, &n, &vs, viewport, step == 0);
                        for r in &damage.rects {
                            let mut mask = tiny_skia::Mask::new(w, h).unwrap();
                            for y in r.y as usize..r.bottom() as usize {
                                let stride = w as usize;
                                retained.data_mut()[(y * stride + r.x as usize) * 4
                                    ..(y * stride + r.right() as usize) * 4]
                                    .fill(0);
                                mask.data_mut()
                                    [y * stride + r.x as usize..y * stride + r.right() as usize]
                                    .fill(255);
                            }
                            Painter::new(&mut cx, &vs).paint_damage(
                                &el,
                                &n,
                                &mut retained,
                                (0.0, 0.0),
                                &mask,
                                *r,
                            );
                        }
                        assert!(
                            retained.data() == full.data(),
                            "damage: {name} {pos:?} {scale} step {step}; diff={}",
                            retained
                                .data()
                                .iter()
                                .zip(full.data())
                                .filter(|(a, b)| a != b)
                                .count()
                        );
                        if let Some(r) = ink_bounds(&el, &n).and_then(|r| r.intersect(&viewport)) {
                            let (x, y) = (r.x.floor(), r.y.floor());
                            let mut cropped = Pixmap::new(
                                (r.right().ceil() - x) as u32,
                                (r.bottom().ceil() - y) as u32,
                            )
                            .unwrap();
                            Painter::new(&mut cx, &vs).paint_region(&el, &n, &mut cropped, x, y);
                            let crop_rect =
                                RectF::new(x, y, cropped.width() as f32, cropped.height() as f32);
                            let force = previous_crop != Some(crop_rect);
                            if force {
                                crop_retained =
                                    Some(Pixmap::new(cropped.width(), cropped.height()).unwrap());
                            }
                            let cr = crop_retained.as_mut().unwrap();
                            crop_damage.update(&el, &n, &vs, crop_rect, force);
                            for r in &crop_damage.rects {
                                let mut mask =
                                    tiny_skia::Mask::new(cr.width(), cr.height()).unwrap();
                                let stride = cr.width() as usize;
                                let x0 = (r.x - x) as usize;
                                let x1 = (r.right() - x) as usize;
                                for y in (r.y - y) as usize..(r.bottom() - y) as usize {
                                    cr.data_mut()[(y * stride + x0) * 4..(y * stride + x1) * 4]
                                        .fill(0);
                                    mask.data_mut()[y * stride + x0..y * stride + x1].fill(255);
                                }
                                Painter::new(&mut cx, &vs).paint_damage(
                                    &el,
                                    &n,
                                    cr,
                                    (x, y),
                                    &mask,
                                    *r,
                                );
                            }
                            assert!(
                                cr.data() == cropped.data(),
                                "cropped damage: {name} {pos:?} {scale} step {step}"
                            );
                            previous_crop = Some(crop_rect);
                            let mut restored = Pixmap::new(w, h).unwrap();
                            copy_region(&mut restored, &cropped, x as usize, y as usize);
                            assert!(
                                restored.data() == full.data(),
                                "crop: {name} {pos:?} {scale} step {step}; diff={}",
                                restored
                                    .data()
                                    .iter()
                                    .zip(full.data())
                                    .filter(|(a, b)| a != b)
                                    .count()
                            );
                        }
                        cx.end_frame();
                    }
                }
            }
        }
    }

    #[test]
    fn small_things_far_away_do_not_bring_what_is_between() {
        let r = RectF::new;
        // A picture, the lanes under it, and labels here and there.
        let all = [r(0.0, 0.0, 1000.0, 600.0), r(0.0, 700.0, 1000.0, 200.0), r(400.0, 640.0, 40.0, 16.0), r(480.0, 640.0, 40.0, 16.0), r(1200.0, 40.0, 40.0, 16.0)];
        let mut d = Damage { rects: all.to_vec(), ..Default::default() };
        d.bound();
        assert_eq!(d.rects.len(), MOST);
        assert!(all.iter().all(|a| d.rects.iter().any(|b| b.intersect(a) == Some(*a))), "{:?}", d.rects);
        assert!(d.rects.iter().map(|r| r.w * r.h).sum::<f32>() < 820_000.0);
    }

    #[test]
    fn removing_one_row_keeps_unchanged_sibling_pixels_out_of_damage() {
        let mut cx = Ctx::default();
        let vs = ViewState::default();
        let mut damage = Damage::default();
        let viewport = RectF::new(0.0, 0.0, 1000.0, 1000.0);
        for count in [3, 2] {
            let el = ui::column::<()>(
                (0..count)
                    .map(|i| {
                        ui::text(format!("row {i}")).with(|s| {
                            s.height = Some(100.0);
                        })
                    })
                    .collect(),
            )
            .halign(ui::Align::Start)
            .valign(ui::Align::Start);
            let node = Layouter::new(&mut cx, &vs).layout(&el, 1000.0, 1000.0);
            damage.update(&el, &node, &vs, viewport, false);
        }
        assert!(!damage.rects.is_empty());
        assert!(damage.rects.iter().all(|r| r.y >= 192.0));
    }

    #[test]
    fn leaf_changes_stay_local_and_removal_clears_old_pixels() {
        let mut cx = Ctx::default();
        let vs = ViewState::default();
        let mut d = Damage::default();
        let viewport = RectF::new(0.0, 0.0, 1000.0, 1000.0);
        for s in ["12:00", "12:01"] {
            let el = ui::column::<()>(vec![ui::text(s), ui::text("unchanged")])
                .halign(ui::Align::Start)
                .valign(ui::Align::Start);
            let n = Layouter::new(&mut cx, &vs).layout(&el, 1000.0, 1000.0);
            d.update(&el, &n, &vs, viewport, false);
        }
        assert_eq!(d.rects.len(), 1);
        assert!(d.rects[0].w * d.rects[0].h < 10_000.0);
        let empty = ui::spacer::<()>();
        let n = Layouter::new(&mut cx, &vs).layout(&empty, 1000.0, 1000.0);
        d.update(&empty, &n, &vs, viewport, false);
        assert_eq!(d.rects, vec![viewport]);
    }

    #[test]
    fn a_piece_inside_a_box_is_the_same_as_in_the_whole_picture() {
        let mut cx = Ctx::default();
        let vs = ViewState::default();
        let el = ui::row::<()>(vec![ui::spacer()]).expand(true).with(|s| {
            s.margin = ui::Edges::all(12.0);
            s.background = Some(ui::Color::rgba(20, 30, 40, 255));
            s.border_color = Some(ui::Color::rgba(200, 100, 50, 255));
            s.border_width = 1.0;
            s.radius = ui::Radius { tl: 30.0, tr: 10.0, br: 0.0, bl: 18.0 };
            s.shadows = vec![ui::Shadow { x: 0.0, y: 4.0, blur: 10.0, spread: 0.0, color: ui::Color::rgba(0, 0, 0, 200), inset: false }];
        });
        let node = Layouter::new(&mut cx, &vs).layout(&el, 160.0, 120.0);
        let mut full = Pixmap::new(160, 120).unwrap();
        Painter::new(&mut cx, &vs).paint_region(&el, &node, &mut full, 0.0, 0.0);
        // Pieces from every side, a pixel at a time across the corners.
        for d in 0..50 {
            for (x, y, w, h) in [(d, d, 60, 50), (d, 14, 40, 30), (100, d, 60 - d.min(50), 40), (60 + d, 60 + d / 2, 40, 30)] {
                let mut pm = full.clone();
                let mut mask = tiny_skia::Mask::new(160, 120).unwrap();
                for row in y..y + h {
                    pm.data_mut()[(row * 160 + x) * 4..(row * 160 + x + w) * 4].fill(0);
                    mask.data_mut()[row * 160 + x..row * 160 + x + w].fill(255);
                }
                let r = RectF::new(x as f32, y as f32, w as f32, h as f32);
                Painter::new(&mut cx, &vs).paint_damage(&el, &node, &mut pm, (0.0, 0.0), &mask, r);
                // Masked fills round their soft edges apart by a level.
                let off = pm.data().iter().zip(full.data()).map(|(a, b)| a.abs_diff(*b)).max();
                assert!(off <= Some(2), "{x},{y} {w}x{h}: {off:?}");
            }
        }
    }
}
