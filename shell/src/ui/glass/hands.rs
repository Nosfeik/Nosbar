//! More hands to paint a pane with: a frame of a big one on its way takes a good
//! part of the time there is for it, and its edges can be painted at once by
//! several. They sleep when there is nothing to paint.
//!
//! Whoever asks works too, and only waits for the parts that somebody began: on a
//! machine with everything busy it does them all, as if it were alone.

use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

/// Besides the one who asks.
const MOST: usize = 3;

/// What there is to do: each part once, by its number.
#[derive(Clone, Copy)]
struct Job(*const (dyn Fn(usize) + Sync + 'static));
// SAFETY: it is only called between `Hands::all` putting it there and taking it out.
unsafe impl Send for Job {}

#[derive(Default)]
struct State {
    job: Option<Job>,
    parts: usize,
    /// The first part nobody has.
    next: usize,
    /// How many are at one, but for the one who asked.
    busy: usize,
}

#[derive(Default)]
struct Hands {
    state: Mutex<State>,
    news: Condvar,
    over: Condvar,
}

/// It is done, also if it panicked: nobody waits for ever.
struct Turn<'a>(&'a Hands);
impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut s = self.0.state();
        s.busy -= 1;
        if s.busy == 0 {
            self.0.over.notify_all();
        }
    }
}

impl Hands {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn work(&self) {
        let mut s = self.state();
        loop {
            match s.job.filter(|_| s.next < s.parts) {
                Some(job) => {
                    let i = s.next;
                    (s.next, s.busy) = (i + 1, s.busy + 1);
                    drop(s);
                    let turn = Turn(self);
                    // SAFETY: `all` does not return while anybody is busy, and it is
                    // what the job lives as long as.
                    unsafe { (*job.0)(i) };
                    drop(turn);
                    s = self.state();
                }
                None => s = self.news.wait(s).unwrap_or_else(|e| e.into_inner()),
            }
        }
    }

    fn all(&self, parts: usize, f: &(dyn Fn(usize) + Sync)) {
        /// Nobody begins another one, and those that began end.
        struct End<'a>(&'a Hands);
        impl Drop for End<'_> {
            fn drop(&mut self) {
                let mut s = self.0.state();
                s.job = None;
                while s.busy > 0 {
                    s = self.0.over.wait(s).unwrap_or_else(|e| e.into_inner());
                }
            }
        }
        let mut s = self.state();
        if s.job.is_some() || s.busy > 0 {
            // They are at something of another thread.
            drop(s);
            return (0..parts).for_each(f);
        }
        // SAFETY: only how long it lives changes, and `End` sees to that.
        let job = unsafe { std::mem::transmute::<*const (dyn Fn(usize) + Sync), *const (dyn Fn(usize) + Sync + 'static)>(f) };
        (s.job, s.parts, s.next) = (Some(Job(job)), parts, 0);
        drop(s);
        let _end = End(self);
        self.news.notify_all();
        loop {
            let mut s = self.state();
            if s.next >= s.parts {
                return;
            }
            let i = s.next;
            s.next += 1;
            drop(s);
            f(i);
        }
    }
}

/// `f` of each number under `parts`, in any order and some at the same time.
pub(in super::super) fn all(parts: usize, f: impl Fn(usize) + Sync) {
    static HANDS: OnceLock<Option<&'static Hands>> = OnceLock::new();
    if parts < 2 {
        return (0..parts).for_each(f);
    }
    let hands = HANDS.get_or_init(|| {
        let most = std::thread::available_parallelism().map_or(1, |n| n.get() / 4).min(MOST);
        let hands: &'static Hands = Box::leak(Box::default());
        let one = |i: usize| std::thread::Builder::new().name(format!("glass-{i}")).spawn(|| hands.work()).is_ok();
        ((0..most).filter(|i| one(*i)).count() > 0).then_some(hands)
    });
    match hands {
        Some(h) => h.all(parts, &f),
        None => (0..parts).for_each(f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn each_part_is_done_once_whoever_asks() {
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for n in 0..200 {
                        let done: Vec<AtomicUsize> = (0..n % 23).map(|_| AtomicUsize::new(0)).collect();
                        all(done.len(), |i| {
                            done[i].fetch_add(1, Ordering::Relaxed);
                        });
                        assert!(done.iter().all(|d| d.load(Ordering::Relaxed) == 1), "{n}");
                    }
                });
            }
        });
    }
}
