//! Memory that was freed goes back to the system, and so do the pictures that nobody shows any
//! more, once nothing moves. Each heap is held all the time that takes (`malloc_trim`), and
//! there are two for all the threads (`ui::tune_heap`): who painted a frame meanwhile waited
//! for a few bytes as long as two or three of them. It was the first piece of every window that
//! goes to another theme: what is behind the glass had just been made.

use std::any::Any;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Nothing was handed to the screen, nor asked to open or close, for this long.
const CALM: Duration = Duration::from_millis(400);
/// Something always moves (a song is playing): then as it is.
const MOST: Duration = Duration::from_secs(8);
/// So many are kept until then: of a glass that is being made there is another at each step.
const FEW: usize = 4;

struct Left {
    /// Somebody waits to do it.
    runs: bool,
    old: Vec<Box<dyn Any + Send>>,
}
static LEFT: Mutex<Left> = Mutex::new(Left { runs: false, old: Vec::new() });

fn left() -> MutexGuard<'static, Left> {
    LEFT.lock().unwrap_or_else(|e| e.into_inner())
}

/// All that is free goes back, in a moment.
pub fn give_back() {
    ask(None);
}
/// `old`, that is big and may be the last one of it, goes then.
pub fn let_go(old: impl Any + Send) {
    ask(Some(Box::new(old)));
}

fn ask(old: Option<Box<dyn Any + Send>>) {
    let mut l = left();
    if l.old.len() < FEW {
        l.old.extend(old);
    }
    if std::mem::replace(&mut l.runs, true) {
        return;
    }
    drop(l);
    if std::thread::Builder::new().name("memory".into()).spawn(wait).is_err() {
        go();
    }
}

fn wait() {
    let most = Instant::now() + MOST;
    while Instant::now() < most {
        match CALM.checked_sub(crate::ui::still_for()).filter(|d| !d.is_zero()) {
            Some(left) => std::thread::sleep(left),
            None => break,
        }
    }
    go();
}

fn go() {
    let old = {
        let mut l = left();
        l.runs = false;
        std::mem::take(&mut l.old)
    };
    drop(old);
    trim();
}

/// `malloc_trim` leaves the end of a thread's own arena: that goes with the next free, if the
/// threshold is low by then. And from here on whole images get pages of their own, that go back
/// by themselves; what the UI paints with is smaller.
fn trim() {
    #[cfg(target_env = "gnu")]
    // SAFETY: plain libc calls, and a block that is freed right away.
    unsafe {
        libc::malloc_trim(0);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 << 10);
        libc::free(std::hint::black_box(libc::malloc(100 << 10)));
        libc::mallopt(libc::M_MMAP_THRESHOLD, 4 << 20);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 8 << 20);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn what_is_old_goes_while_nothing_moves() {
        let old = Arc::new(vec![0u8; 1 << 20]);
        crate::ui::moved();
        let asked = Instant::now();
        let_go(old.clone());
        give_back();
        assert_eq!(Arc::strong_count(&old), 2, "it is kept: something has just moved");
        while Arc::strong_count(&old) > 1 {
            assert!(asked.elapsed() < MOST + Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(asked.elapsed() >= CALM / 2, "{:?}", asked.elapsed());
    }
}
