//! What is used the most and the latest (launcher, emoji): one number per
//! thing that grows by one with each use and halves every ten days. Kept in
//! `~/.local/state/nosbar/<name>.json` as `{"id": [score, last use]}`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const HALF_LIFE: f64 = 10.0 * 86_400.0;
/// Scores this low (a use two months ago) are forgotten.
const FORGET: f64 = 0.02;

#[derive(Default)]
pub struct Usage {
    file: PathBuf,
    items: HashMap<String, (f64, u64)>,
}

/// Seconds since the epoch.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| super::util::home().join(".local/state"))
        .join("nosbar")
}

impl Usage {
    /// The counts of `name`, or none; `known` = there was a file.
    pub fn load(name: &str) -> (Self, bool) {
        Self::load_from(state_dir().join(format!("{name}.json")))
    }

    fn load_from(file: PathBuf) -> (Self, bool) {
        let text = std::fs::read_to_string(&file);
        let known = text.is_ok();
        let items = text.ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        (Self { file, items }, known)
    }

    /// A count that comes from somewhere else (`Usage::load` found no file).
    pub fn seed(&mut self, id: &str, score: f64, last: u64) {
        let have = self.score(id, last);
        self.items.insert(id.into(), (have + score, last.max(self.last(id))));
    }

    pub fn score(&self, id: &str, now: u64) -> f64 {
        self.items.get(id).map_or(0.0, |&(s, last)| s * 0.5f64.powf(now.saturating_sub(last) as f64 / HALF_LIFE))
    }

    pub fn last(&self, id: &str) -> u64 {
        self.items.get(id).map_or(0, |i| i.1)
    }

    /// The ids, the last used first.
    pub fn latest(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.items.iter().map(|(id, &(_, last))| (last, id.as_str())).collect();
        all.sort_unstable_by(|a, b| b.cmp(a));
        all.into_iter().map(|(_, id)| id).collect()
    }

    /// One use, now. Two in the same second still have an order.
    pub fn used(&mut self, id: &str) {
        let latest = self.items.values().map(|i| i.1).max().unwrap_or(0);
        let now = now().max(latest + 1);
        self.items.retain(|_, &mut (s, last)| s * 0.5f64.powf(now.saturating_sub(last) as f64 / HALF_LIFE) > FORGET);
        let score = self.score(id, now) + 1.0;
        self.items.insert(id.into(), (score, now));
    }

    pub fn remove(&mut self, id: &str) {
        self.items.remove(id);
    }

    /// Write the file whole or not at all. Off the UI thread.
    pub fn save(&self) {
        let file = &self.file;
        if !super::guard::may_write(file) {
            return;
        }
        let tmp = file.with_extension("json.tmp");
        let write = || {
            std::fs::create_dir_all(file.parent().unwrap_or(file))?;
            std::fs::write(&tmp, serde_json::to_vec(&self.items)?)?;
            std::fs::rename(&tmp, file)
        };
        if let Err(e) = write() {
            eprintln!("nosbar: {}: {e}", file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_add_up_and_fade() {
        let mut u = Usage::default();
        u.seed("old", 8.0, 1_000_000);
        let ten_days = 1_000_000 + HALF_LIFE as u64;
        assert!((u.score("old", ten_days) - 4.0).abs() < 1e-9);
        assert_eq!(u.score("nothing", ten_days), 0.0);
        u.used("new");
        u.used("newer");
        assert_eq!(u.latest(), ["newer", "new"], "the forgotten one is gone, the order stays");
        u.used("new");
        assert_eq!(u.latest(), ["new", "newer"]);
        assert!(u.score("new", u.last("new")) > 1.9);
    }

    #[test]
    fn it_comes_back_from_its_file() {
        let dir = std::env::temp_dir().join(format!("nosbar-usage-{}", std::process::id()));
        let file = dir.join("apps.json");
        let (mut u, known) = Usage::load_from(file.clone());
        assert!(!known);
        u.used("a.desktop");
        u.save();
        let (u, known) = Usage::load_from(file.clone());
        assert!(known && u.latest() == ["a.desktop"]);
        std::fs::write(&file, "broken").unwrap();
        assert!(Usage::load_from(file).0.latest().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
