//! Who is in front of the webcam, told apart from the room behind, for the
//! editor to put the room out of focus or something else in its place.
//!
//! The recording stays as it is: what comes out is a matte, a small gray
//! video in the `thumbs/` of the clip, made once (`make.rs`) by a network
//! (`net.rs`, `file.rs`) whose weights are downloaded once, next to the ones
//! of the captions, and made steady from one picture to the next
//! (`refine.rs`). `render::dress` puts it to use.

mod file;
mod make;
mod net;
mod refine;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use serde_json::{json, Value};

use net::Net;

use super::project::Project;
use super::shop::Shop;
use super::voice::fetch::{folder, Remote};
use crate::bus;
use crate::settings::tr;

pub const TOPIC: &str = "person_model";

#[derive(Debug, PartialEq)]
pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    file: &'static str,
    url: &'static str,
    pub bytes: u64,
    sha256: &'static str,
}

/// MediaPipe's, as Google publishes it: Apache-2.0, the weights too. The
/// bigger ones it has are ten times slower and no better at a desk.
pub const MODEL: Model = Model {
    id: "selfie-landscape",
    name: "MediaPipe Selfie",
    file: "selfie_segmenter_landscape.tflite",
    // Always the same file: the sum is its.
    url: "https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_segmenter_landscape/float16/1/selfie_segmenter_landscape.tflite",
    bytes: 250_177,
    sha256: "490e9ea734313e0de10fa0cd9e3c6133e36ea4db2b7a49bde9ef019f72796b8e",
};

impl Model {
    fn remote(&self) -> Remote {
        #[cfg(not(test))]
        let folder = folder();
        #[cfg(test)]
        let folder = testing::FOLDER.with_borrow(Clone::clone).unwrap_or_else(|| folder().join("not-in-tests"));
        Remote { url: self.url.into(), to: folder.join(self.file), bytes: self.bytes, sha256: self.sha256 }
    }

    pub fn here(&self) -> bool {
        self.remote().here()
    }

    /// The network, if the file is what it should be. One that is not is
    /// taken away, to be downloaded again.
    fn load(&self) -> Result<Net, String> {
        if !self.here() {
            return Err(none());
        }
        self.remote().read(&AtomicBool::new(false)).and_then(|b| Net::read(&b))
    }
}

/// What is said when the room should not be seen and it cannot be helped.
pub fn none() -> String {
    tr("falta el modelo para el fondo de la cámara", "the model for the camera's background is missing").into()
}

/// A project that does not show the room as it was.
pub fn wanted(p: &Project) -> bool {
    p.camera.show && matches!(p.camera.room.as_str(), "blur" | "none")
}

/// The matte of a webcam, if there is one already.
pub fn ready(camera: &Path, dir: &Path) -> Option<PathBuf> {
    make::ready(camera, dir, &MODEL)
}

/// Mattes made so far by this process: what was looked for may be there now.
static DONE: AtomicU64 = AtomicU64::new(0);

pub fn done() -> u64 {
    DONE.load(Relaxed)
}

/// Have the mattes of these (a webcam, and the folder for its matte).
/// `download`: the model too, if it is not here.
pub fn prepare(all: &[(PathBuf, PathBuf)], download: bool, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
    if all.is_empty() {
        return Ok(());
    }
    if download {
        // A moment, next to the rest.
        MODEL.remote().get(&|v| progress(v * 0.02), stop)?;
        bus::publish(TOPIC, &topic());
    }
    for (i, (camera, dir)) in all.iter().enumerate() {
        make::copy(camera, dir, &MODEL, &|v| progress((i as f32 + v) / all.len() as f32), stop)?;
        DONE.fetch_add(1, Relaxed);
    }
    Ok(())
}

// ------------------------------------------------------------ in the settings

pub use super::shop::Act;

static SHOP: Shop = Shop::new(TOPIC, topic);

/// `{name, bytes, here, done, error}`: `done` is null unless it is being
/// downloaded, and `error` why it could not be.
pub fn topic() -> Value {
    json!({
        "name": MODEL.name, "bytes": MODEL.bytes, "here": MODEL.here(),
        "done": SHOP.done(MODEL.id),
        "error": SHOP.error(MODEL.id),
    })
}

/// The settings are being opened.
pub fn look() {
    SHOP.publish();
}

/// What the row in the settings asks for.
pub fn act(what: Act) {
    SHOP.act(MODEL.id, MODEL.name, MODEL.remote(), what, || ());
}

#[cfg(test)]
pub mod testing {
    use std::cell::RefCell;
    use std::path::PathBuf;

    thread_local! {
        /// Where the model is in this test.
        pub static FOLDER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::recorder::project::CameraLook;

    #[test]
    fn only_a_room_that_is_not_shown_needs_it() {
        let p = |room: &str, show| Project { camera: CameraLook { room: room.into(), show, ..CameraLook::default() }, ..Project::default() };
        assert!(!wanted(&Project::default()) && !wanted(&p("", true)) && !wanted(&p("blur", false)) && !wanted(&p("what", true)));
        assert!(wanted(&p("blur", true)) && wanted(&p("none", true)));
        assert!(MODEL.url.starts_with("https://") && MODEL.url.ends_with(MODEL.file) && MODEL.sha256.len() == 64);
    }

    /// Without it, it is said and nothing is left; one that is not it goes.
    #[test]
    fn a_model_that_is_not_there_or_is_another() {
        let dir = std::env::temp_dir().join(format!("nosbar-person-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        testing::FOLDER.set(Some(dir.clone()));
        let cam = dir.join("camera.mkv");
        std::fs::write(&cam, "x").unwrap();
        let all = [(cam, dir.clone())];
        let go = || prepare(&all, false, &|_| {}, &AtomicBool::new(false)).unwrap_err();
        assert_eq!((MODEL.here(), go()), (false, none()));
        std::fs::File::create(dir.join(MODEL.file)).unwrap().set_len(MODEL.bytes).unwrap();
        assert!(MODEL.here());
        assert_eq!(go(), tr("El modelo llegó dañado", "The downloaded model is damaged"));
        assert!(!MODEL.here() && std::fs::read_dir(&dir).unwrap().count() == 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The real one, from where it is published, tried on a plain picture:
    /// `scripts/dev/cargo-prueba test … the_model_arrives -- --ignored`
    #[test]
    #[ignore = "downloads the model"]
    fn the_model_arrives() {
        let dir = std::env::temp_dir().join(format!("nosbar-person-net-{}", std::process::id()));
        testing::FOLDER.set(Some(dir.clone()));
        assert!(!MODEL.here());
        let seen = std::cell::Cell::new(0.0f32);
        MODEL.remote().get(&|v| seen.set(v), &AtomicBool::new(false)).unwrap();
        assert!(MODEL.here() && seen.get() > 0.9);
        let net = MODEL.load().unwrap();
        assert_eq!((net.w, net.h), (256, 144));
        let mut room = net::Room::default();
        let nobody = net.run(&mut room, |x| x.fill(0.5));
        assert!(nobody.iter().sum::<f32>() / (nobody.len() as f32) < 0.1, "nobody is there");
        MODEL.remote().remove().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
