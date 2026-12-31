//! What the recorder says of the take that was just begun or ended: that it is
//! recorded with another microphone, that it is in the trash and how to take it
//! back, that the disk is full. Who asked for it is there, waiting: it is shown
//! with do not disturb on too, also with the one of sharing the screen, but
//! never in a video.

use std::sync::Mutex;
use std::time::Duration;

use crate::services::notifications;
use crate::settings::tr;

/// The ones that may still be over the screen.
static UP: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// It takes this long to leave.
const LEAVES: Duration = Duration::from_millis(400);

/// True: it is over the screen, and not only in the list.
pub fn say(symbol: &str, title: &str, body: &str, image: Option<&str>, open: &[(&str, &str)]) -> bool {
    let (id, seen) = notifications::post_answer(symbol, tr("Grabadora", "Recorder"), title, body, image, open);
    if seen {
        UP.lock().unwrap_or_else(|e| e.into_inner()).push(id);
    }
    seen
}

/// It is about to record: what was said is in the list, and not over the
/// screen. Not on the thread that draws, which has to take it away.
pub fn put_away() {
    let up = std::mem::take(&mut *UP.lock().unwrap_or_else(|e| e.into_inner()));
    if notifications::put_away(&up) {
        std::thread::sleep(LEAVES);
    }
}
