//! The keys that were pressed, on the timeline. The project only says which
//! ones are not seen: what they are is in the logs of its recordings, which
//! are read once and forgotten with the project.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use super::app::{Sel, Studio};
use crate::services::recorder::project::{KeyOut, Project};
use crate::services::recorder::render::keys::{self, Pressed, Stroke};
use crate::services::recorder::take;

#[derive(Default)]
pub struct Read {
    pub logs: HashMap<String, Arc<Vec<Pressed>>>,
    made: Option<(Arc<Project>, Arc<Vec<Stroke>>)>,
}

#[cfg(test)]
impl Read {
    pub fn with(dir: &str, keys: Vec<Pressed>) -> Read {
        Read { logs: [(dir.to_string(), Arc::new(keys))].into(), made: None }
    }
}

impl Studio {
    /// Everything that was pressed, as it is seen.
    pub fn strokes(&self) -> Arc<Vec<Stroke>> {
        let mut read = self.typed.borrow_mut();
        if let Some((_, made)) = read.made.as_ref().filter(|m| Arc::ptr_eq(&m.0, &self.p)) {
            return made.clone();
        }
        let mut all = vec![];
        // A picture that is held shows the ones of its recording.
        for c in self.p.clips.iter().filter(|c| c.cursor && !c.dir.is_empty() && c.still.is_none()) {
            let log = read.logs.entry(c.dir.clone()).or_insert_with(|| Arc::new(keys::pressed(c))).clone();
            all.extend(keys::strokes(&self.p, c, &log));
        }
        let all = Arc::new(all);
        read.made = Some((self.p.clone(), all.clone()));
        all
    }

    pub fn stroke(&self, sel: Sel) -> Option<Stroke> {
        let Sel::Key { clip, at } = sel else { return None };
        self.strokes().iter().find(|s| s.clip == clip && s.at == at).cloned()
    }

    /// The one that is picked is seen again, or not any more.
    pub(super) fn hide_key(&mut self) {
        let Sel::Key { clip, at } = self.sel else { return };
        self.edit("hide", |p| {
            let was = p.keys.out.len();
            p.keys.out.retain(|o| (o.clip, o.at) != (clip, at));
            if p.keys.out.len() == was {
                p.keys.out.push(KeyOut { clip, at, gone: false });
            }
        });
    }

    /// None of the recordings has a key any more, on the disk either.
    pub(super) fn forget_keys(&mut self) {
        let dirs: BTreeSet<String> = self.p.clips.iter().filter(|c| c.cursor && !c.dir.is_empty()).map(|c| c.dir.clone()).collect();
        for d in dirs {
            if let Err(e) = take::keys::forget(Path::new(&d), |_| true) {
                self.say(e, true);
            }
        }
        if matches!(self.sel, Sel::Key { .. }) {
            self.sel = Sel::None;
        }
        self.read_keys_again();
    }

    /// What was deleted goes from the recordings too, once there is no way
    /// back to it: when the project is let go of, or opened after a fall.
    pub(super) fn forget_deleted(&mut self) {
        if !self.p.keys.out.iter().any(|o| o.gone) {
            return;
        }
        let mut p = (*self.p).clone();
        let mut left = vec![];
        for c in self.p.clips.iter().filter(|c| c.cursor && !c.dir.is_empty()) {
            let starts: Vec<u64> = p.keys.out.iter().filter(|o| o.gone && o.clip == c.id).map(|o| o.at).collect();
            if starts.is_empty() {
                continue;
            }
            let gone = keys::stretches(&keys::pressed(c), &starts);
            if let Err(e) = take::keys::forget(Path::new(&c.dir), |t| gone.iter().any(|(a, b)| (*a..=*b).contains(&t))) {
                eprintln!("nosbar: rec: {e}");
                left.push(c.id);
            }
        }
        p.keys.out.retain(|o| !o.gone || left.contains(&o.clip));
        self.p = Arc::new(p);
        self.typed = Default::default();
    }
}

#[cfg(test)]
mod tests {
    use super::super::keys::Action;
    use super::*;
    use crate::services::recorder::render::keys::What;

    fn open(dir: &Path) -> Studio {
        let mut p = super::super::cut::tests::project();
        p.clips.truncate(1);
        let id = p.clips[0].id;
        p.timeline.retain(|x| x.clip == id);
        p.clips[0].dir = dir.to_string_lossy().into_owned();
        p.clips[0].cursor = true;
        let mut st = Studio::new(false);
        st.open(dir.to_owned(), p).unwrap();
        st.missing.clear();
        st
    }

    #[test]
    fn hidden_deleted_and_forgotten() {
        let dir = std::env::temp_dir().join(format!("nosbar-pressed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cursor.jsonl");
        let log = "{\"t\":0,\"x\":0.5,\"y\":0.5}\n{\"t\":100,\"key\":\"c\",\"mods\":\"ctrl\"}\n{\"t\":900,\"text\":\"s\"}\n{\"t\":950,\"text\":\"i\"}\n{\"t\":2500,\"key\":\"enter\"}\n";
        std::fs::write(&file, log).unwrap();
        let mut st = open(&dir);
        let says = |st: &Studio| st.strokes().iter().map(|s| (s.whole().says(), s.hidden)).collect::<Vec<_>>();
        assert_eq!(says(&st), [("Ctrl + C".into(), false), ("si".into(), false), ("Enter".into(), false)]);
        let word = Sel::Key { clip: st.p.clips[0].id, at: 900 };
        st.select(word);
        assert!(st.can(Action::HideKey) && !st.can(Action::Duplicate) && !st.can(Action::MoveOn));
        st.act(Action::HideKey);
        assert!(says(&st)[1].1 && st.sel == word);
        st.act(Action::HideKey);
        assert!(!says(&st)[1].1 && st.p.keys.out.is_empty());
        st.act(Action::Delete);
        assert_eq!((says(&st).len(), st.sel), (2, Sel::None));
        // There is a way back while it is open, and none after.
        st.act(Action::Undo);
        assert_eq!(says(&st).len(), 3);
        st.act(Action::Redo);
        assert!(std::fs::read_to_string(&file).unwrap().contains("text"));
        st.forget_deleted();
        let left = std::fs::read_to_string(&file).unwrap();
        assert!(!left.contains("text") && left.contains("enter") && st.p.keys.out.is_empty(), "{left}");
        assert_eq!(says(&st).len(), 2);
        // All of them, once it is said that it is meant.
        st.act(Action::DropKeys);
        assert!(st.asks.is_some() && says(&st).len() == 2);
        st.answer(false);
        assert_eq!(says(&st).len(), 2);
        st.act(Action::DropKeys);
        st.answer(true);
        assert!(says(&st).is_empty() && !st.can(Action::DropKeys));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"t\":0,\"x\":0.5,\"y\":0.5}\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn on_their_lane() {
        use super::super::lanes::{plan_with, Lane};
        let st = open(Path::new("/none/keys"));
        let id = st.p.clips[0].id;
        let key = |t: f64| Pressed { t, what: What::Key { name: "enter".into(), mods: String::new(), rep: false } };
        assert!(plan_with(&st.p, &st.strokes(), 400.0).rows.iter().all(|r| r.lane != Lane::Keys));
        let read = Read::with(&st.p.clips[0].dir, vec![key(100.0), key(3000.0)]);
        *st.typed.borrow_mut() = read;
        let plan = plan_with(&st.p, &st.strokes(), 400.0);
        let its: Vec<Sel> = plan.blocks.iter().filter(|b| b.lane == Lane::Keys).map(|b| b.sel).collect();
        assert_eq!(its, [Sel::Key { clip: id, at: 100 }, Sel::Key { clip: id, at: 3000 }]);
        assert!(plan.blocks.iter().filter(|b| b.lane == Lane::Keys).all(|b| !b.starts && !b.ends));
    }
}
