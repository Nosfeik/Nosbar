//! Bringing and deleting the models that are not inside of nosbar, for their
//! rows in the settings: the ones that take the noise away, the ones that
//! write the captions and the one that finds who is in front of the webcam.
//! What each one is and where it goes is `voice::fetch::Remote`.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::Value;

use super::voice::fetch::Remote;
use crate::bus;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Get,
    Stop,
    Delete,
}

struct State {
    /// On their way: how much there is, and what stops it.
    jobs: Vec<(&'static str, f32, Arc<AtomicBool>)>,
    failed: Vec<(&'static str, String)>,
}

/// The ones of a kind.
pub struct Shop {
    /// Where they are said, and what is said of them.
    name: &'static str,
    topic: fn() -> Value,
    state: Mutex<State>,
}

impl Shop {
    pub const fn new(name: &'static str, topic: fn() -> Value) -> Shop {
        Shop { name, topic, state: Mutex::new(State { jobs: vec![], failed: vec![] }) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How much of it there is, 0..1, while it is being downloaded.
    pub fn done(&self, id: &str) -> Option<f32> {
        self.lock().jobs.iter().find(|j| j.0 == id).map(|j| (j.1 * 100.0).round() / 100.0)
    }

    /// Why it could not be brought, or deleted.
    pub fn error(&self, id: &str) -> Option<String> {
        self.lock().failed.iter().rfind(|f| f.0 == id).map(|f| f.1.clone())
    }

    /// It changed, or the settings are being opened: other processes may have
    /// been here.
    pub fn publish(&self) {
        bus::publish(self.name, &(self.topic)());
    }

    /// What the row of `id`, that is called `name`, asks for. It answers at
    /// once: the rest is in the topic. `then`, once it is here.
    pub fn act(&'static self, id: &'static str, name: &'static str, remote: Remote, what: Act, then: impl FnOnce() + Send + 'static) {
        match what {
            Act::Stop => self.lock().jobs.iter().filter(|j| j.0 == id).for_each(|j| j.2.store(true, Relaxed)),
            Act::Delete => {
                let gone = remote.remove();
                let mut s = self.lock();
                s.failed.retain(|f| f.0 != id);
                s.failed.extend(gone.err().map(|e| (id, e)));
            }
            Act::Get => {
                let stop = Arc::new(AtomicBool::new(false));
                {
                    let mut s = self.lock();
                    if s.jobs.iter().any(|j| j.0 == id) {
                        return;
                    }
                    s.failed.retain(|f| f.0 != id);
                    s.jobs.push((id, 0.0, stop.clone()));
                }
                let work = move || {
                    let told = |f: f32| {
                        self.lock().jobs.iter_mut().filter(|j| j.0 == id).for_each(|j| j.1 = f);
                        self.publish();
                    };
                    let how = remote.get(&told, &stop);
                    if how.is_ok() {
                        then();
                    }
                    self.ended(id, name, &stop, how);
                };
                if let Err(e) = std::thread::Builder::new().name("model".into()).spawn(work) {
                    self.ended(id, name, &AtomicBool::new(false), Err(e.to_string()));
                }
            }
        }
        self.publish();
    }

    fn ended(&self, id: &'static str, name: &str, stop: &AtomicBool, how: Result<(), String>) {
        {
            let mut s = self.lock();
            s.jobs.retain(|j| j.0 != id);
            // Who cancels knows it.
            if let Some(e) = how.err().filter(|_| !stop.load(Relaxed)) {
                eprintln!("nosbar: recorder: {name}: {e}");
                s.failed.push((id, e));
            }
        }
        self.publish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    static SHOP: Shop = Shop::new("models_of_the_test", || Value::Null);

    #[test]
    fn one_that_does_not_come_says_why_until_it_is_asked_for_again() {
        let dir = std::env::temp_dir().join(format!("nosbar-shop-{}", std::process::id()));
        let of = || Remote { url: "http://127.0.0.1:1/x".into(), to: dir.join("x.bin"), bytes: 9, sha256: "" };
        let wait = |what: &dyn Fn() -> bool| {
            let until = Instant::now() + Duration::from_secs(20);
            while !what() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(what());
        };
        SHOP.act("x", "X", of(), Act::Get, || panic!("it is not here"));
        // Asked for twice, it is one.
        SHOP.act("x", "X", of(), Act::Get, || panic!("nor this one"));
        wait(&|| SHOP.done("x").is_none());
        assert!(SHOP.error("x").is_some() && SHOP.error("y").is_none());
        // Deleting what there was of it takes the reason away too.
        SHOP.act("x", "X", of(), Act::Delete, || ());
        assert_eq!((SHOP.error("x"), dir.join("x.bin.part").exists()), (None, false));
        // One that is stopped has nothing to say.
        SHOP.act("x", "X", of(), Act::Get, || ());
        SHOP.act("x", "X", of(), Act::Stop, || ());
        wait(&|| SHOP.done("x").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
