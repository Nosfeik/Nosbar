//! What takes the noise away from a voice: the network that comes inside
//! (`render::clean`), or a better one whose weights are downloaded once, to
//! where the captions keep theirs, and run here (`net.rs`).

mod file;
mod net;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde_json::{json, Value};

pub use net::{Ear, Net, HOP};

use super::shop::Shop;
use super::voice::fetch::Remote;
use crate::bus;

pub const SETTING: &str = "recorder.mic.denoise_model";
pub const TOPIC: &str = "noise_models";
/// The one that is always here.
pub const BUILTIN: &str = "builtin";

#[derive(Debug, PartialEq)]
pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    file: &'static str,
    pub bytes: u64,
    sha256: &'static str,
    /// Hops it wants to hear before it answers.
    ahead: usize,
}

/// DeepFilterNet's, as its author publishes them: MIT or Apache-2.0, the
/// weights too. The 2 is not here: nothing but its old version runs it.
pub const MODELS: [Model; 2] = [
    Model {
        id: "dfn3",
        name: "DeepFilterNet3",
        file: "DeepFilterNet3_onnx.tar.gz",
        bytes: 7_983_136,
        sha256: "c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616",
        ahead: 2,
    },
    Model {
        id: "dfn3-ll",
        name: "DeepFilterNet3 LL",
        file: "DeepFilterNet3_ll_onnx.tar.gz",
        bytes: 36_359_660,
        sha256: "5998e58e8ba0e09bb76986ef97b84afa065a571ef282d4a1222f341e3251cf3a",
        ahead: 0,
    },
];
/// Always the same files: the sums above are theirs.
const FROM: &str = "https://raw.githubusercontent.com/Rikorose/DeepFilterNet/7b14b895fe7fc42cab72b4a4c1e49c982bd6404b/models";

impl Model {
    /// None for the one inside, which is also what a name nobody knows gets.
    pub fn named(id: &str) -> Option<&'static Model> {
        MODELS.iter().find(|m| m.id == id)
    }

    fn remote(&self) -> Remote {
        #[cfg(not(test))]
        let folder = super::voice::fetch::folder();
        #[cfg(test)]
        let folder = testing::FOLDER.with_borrow(Clone::clone);
        Remote { url: format!("{FROM}/{}", self.file), to: folder.join(self.file), bytes: self.bytes, sha256: self.sha256 }
    }

    pub fn here(&self) -> bool {
        self.remote().here()
    }

    /// Here, and nobody found anything wrong with it.
    pub fn works(&self) -> bool {
        self.here() && self.wrong().is_none()
    }

    /// Why it is not used. Beside it, because the editor and an export, which
    /// find it, are not the process that has the settings; until it is
    /// downloaded again or deleted.
    fn wrong(&self) -> Option<String> {
        std::fs::read_to_string(self.note()).ok()
    }

    fn note(&self) -> PathBuf {
        self.remote().to.with_extension("why")
    }

    /// The network, if the file is what it should be. One that is not is
    /// taken away, to be downloaded again.
    pub fn load(&self) -> Result<Arc<Net>, String> {
        let read = self.remote().read(&AtomicBool::new(false)).and_then(|b| Net::read(&b, self.ahead)).map(Arc::new);
        if let Err(e) = &read {
            let _ = std::fs::write(self.note(), e);
            bus::publish(TOPIC, &topic());
        }
        read
    }
}

/// The one in the settings, as they are on disk: this can be any process.
/// It may not be here.
pub fn chosen() -> Option<&'static Model> {
    #[cfg(test)]
    return testing::CHOSEN.get();
    #[cfg(not(test))]
    {
        // It is asked for at every change in the editor.
        static LAST: std::sync::Mutex<Option<(std::time::SystemTime, u64, String)>> = std::sync::Mutex::new(None);
        let now = std::fs::metadata(crate::settings::path()).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        let (at, len) = now?;
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_ref().is_none_or(|l| (l.0, l.1) != (at, len)) {
            *last = Some((at, len, super::voice::settings().s(SETTING)));
        }
        Model::named(&last.as_ref()?.2)
    }
}

// ------------------------------------------------------------ in the settings

pub use super::shop::Act;

static SHOP: Shop = Shop::new(TOPIC, topic);

/// `[{id, name, bytes, here, done, error}]`: `done` is null unless it is
/// being downloaded, and `error` why it could not be, or is not used.
pub fn topic() -> Value {
    let of = |m: &Model| {
        json!({
            "id": m.id, "name": m.name, "bytes": m.bytes, "here": m.here(),
            "done": SHOP.done(m.id),
            "error": SHOP.error(m.id).or_else(|| m.wrong()),
        })
    };
    MODELS.iter().map(of).collect()
}

/// The settings are being opened.
pub fn look() {
    SHOP.publish();
}

/// What the row in the settings asks for.
pub fn act(id: &str, what: Act) {
    let Some(m) = Model::named(id) else { return };
    if what != Act::Stop {
        let _ = std::fs::remove_file(m.note());
    }
    let before = chosen();
    // Who asks for a better one wants it, unless another was picked meanwhile.
    SHOP.act(m.id, m.name, m.remote(), what, move || {
        if chosen() == before {
            let set = ["settings", "set", SETTING, m.id].map(str::to_owned).into();
            bus::command(set, std::sync::mpsc::channel().0);
        }
    });
}

#[cfg(test)]
pub mod testing {
    use super::Model;
    use std::cell::{Cell, RefCell};
    use std::path::{Path, PathBuf};

    thread_local! {
        /// What the settings say in this test, and where its models are.
        pub static CHOSEN: Cell<Option<&'static Model>> = const { Cell::new(None) };
        pub static FOLDER: RefCell<PathBuf> = RefCell::new("/nowhere".into());
    }

    /// A file that looks like the model, of the size it has: all zeros.
    pub fn fake(m: &Model, dir: &Path) -> PathBuf {
        FOLDER.set(dir.into());
        std::fs::create_dir_all(dir).unwrap();
        std::fs::File::create(dir.join(m.file)).unwrap().set_len(m.bytes).unwrap();
        dir.join(m.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::tr;

    #[test]
    fn a_name_nobody_knows_is_the_one_inside() {
        assert_eq!(crate::settings::Settings::builtin().s(SETTING), BUILTIN);
        assert_eq!(MODELS.map(|m| Model::named(m.id).map(|n| n.name)), MODELS.map(|m| Some(m.name)));
        for id in [BUILTIN, "", "dfn2", "../dfn3"] {
            assert_eq!(Model::named(id), None, "{id}");
        }
        assert!(MODELS.iter().all(|m| m.sha256.len() == 64 && m.id != BUILTIN && !m.here()));
        assert!(FROM.starts_with("https://"));
    }

    /// One of its size that is not it is not run: it goes, and it says so.
    #[test]
    fn what_is_not_the_model_is_not_used() {
        let dir = std::env::temp_dir().join(format!("nosbar-noise-{}", std::process::id()));
        let m = Model { id: "test", name: "Test", bytes: 5000, ..MODELS[0] };
        let file = testing::fake(&m, &dir);
        assert!(m.here() && m.works());
        assert_eq!(m.load().err().as_deref(), Some(tr("El modelo llegó dañado", "The downloaded model is damaged")));
        assert!(!file.exists() && !m.here() && !m.works());
        // Not until it is downloaded again: the note goes then.
        testing::fake(&m, &dir);
        assert!(m.here() && !m.works() && m.wrong() == m.load().err());
        std::fs::remove_file(m.note()).unwrap();
        testing::fake(&m, &dir);
        assert!(m.works());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `DFN_IN` (mono f32 at 48 kHz) through a model, to `DFN_OUT`, as the
    /// archive in `DFN_MODEL` says; `DFN_ID` is which one it is.
    #[test]
    #[ignore = "needs a model and a sound"]
    fn a_sound_through_it() {
        let var = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("{n}"));
        let from = std::time::Instant::now();
        let net = Arc::new(Net::read(&std::fs::read(var("DFN_MODEL")).unwrap(), Model::named(&var("DFN_ID")).unwrap().ahead).unwrap());
        println!("read in {:.0} ms", from.elapsed().as_secs_f32() * 1000.0);
        for (from, to) in var("DFN_IN").split(',').zip(var("DFN_OUT").split(',')) {
            let x: Vec<f32> = std::fs::read(from).unwrap().as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            let mut ear = Ear::new(net.clone());
            let at = std::time::Instant::now();
            let out: Vec<u8> = x.as_chunks::<HOP>().0.iter().flat_map(|x| ear.hear(x)).flat_map(f32::to_le_bytes).collect();
            println!("{to}: {:.0} times real time", x.len() as f32 / 48000.0 / at.elapsed().as_secs_f32());
            std::fs::write(to, out).unwrap();
        }
    }
}
