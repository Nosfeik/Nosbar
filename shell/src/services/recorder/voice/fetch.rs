//! The model files: downloaded once, when they are asked for, and kept in
//! `~/.local/share/nosbar/models/`. The captions' are here; the ones that take
//! the noise away (`recorder::noise`) come and go the same way.

use crate::services::util;
use crate::settings::tr;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

/// A file that is downloaded once, and what it has to be.
pub struct Remote {
    pub url: String,
    pub to: PathBuf,
    pub bytes: u64,
    pub sha256: &'static str,
}

impl Remote {
    pub fn here(&self) -> bool {
        self.to.metadata().is_ok_and(|m| m.is_file() && m.len() == self.bytes)
    }

    /// Download it if it wasn't.
    pub fn get(&self, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
        if self.here() {
            return Ok(());
        }
        if !crate::services::guard::may_write(&self.to) {
            return Err(format!("{}: not in test mode", self.to.display()));
        }
        download(&self.url, &self.to, self.bytes, self.sha256, progress, stop)
    }

    /// All of it, if it is still what it was. One that is not goes away.
    pub fn read(&self, stop: &AtomicBool) -> Result<Vec<u8>, String> {
        let all = std::fs::read(&self.to).map_err(|e| format!("{}: {e}", self.to.display()))?;
        if sha256(&all[..], stop)? == self.sha256 {
            return Ok(all);
        }
        self.remove()?;
        Err(damaged())
    }

    /// It, and what there was of one that was cut short.
    pub fn remove(&self) -> Result<(), String> {
        for f in [part(&self.to), self.to.clone()] {
            match std::fs::remove_file(&f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", f.display())),
                _ => {}
            }
        }
        Ok(())
    }
}

fn damaged() -> String {
    tr("El modelo llegó dañado", "The downloaded model is damaged").into()
}

fn part(to: &Path) -> PathBuf {
    to.with_extension("bin.part")
}

pub struct Model {
    pub name: &'static str,
    /// What of whisper.cpp's it is.
    kind: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// Whisper's many-language ones, as whisper.cpp publishes them. The two big
/// ones with weights of 5 bits, a third of what they are with 16.
pub const MODELS: [Model; 5] = [
    Model { name: "tiny", kind: "tiny", bytes: 77_691_713, sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21" },
    Model { name: "base", kind: "base", bytes: 147_951_465, sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe" },
    Model { name: "small", kind: "small", bytes: 487_601_967, sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b" },
    Model { name: "medium", kind: "medium-q5_0", bytes: 539_212_467, sha256: "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f" },
    Model { name: "turbo", kind: "large-v3-turbo-q5_0", bytes: 574_041_195, sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2" },
];
/// Always the same files: the sums above are theirs.
const FROM: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1";

pub fn folder() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| util::home().join(".local/share"))
        .join("nosbar/models")
}

impl Model {
    pub fn named(name: &str) -> Result<&'static Model, String> {
        MODELS.iter().find(|m| m.name == name).ok_or_else(|| {
            let all = MODELS.map(|m| m.name).join(", ");
            format!("{} {name} ({all})", tr("no hay modelo", "no model"))
        })
    }
    fn file(&self) -> String {
        format!("ggml-{}.bin", self.kind)
    }
    pub fn path(&self) -> PathBuf {
        folder().join(self.file())
    }
    /// It can say in English what is said in another language. The last one
    /// was not taught to: it writes what it hears.
    pub fn translates(&self) -> bool {
        self.name != "turbo"
    }
    pub fn remote(&self) -> Remote {
        Remote { url: format!("{FROM}/{}", self.file()), to: self.path(), bytes: self.bytes, sha256: self.sha256 }
    }
    pub fn here(&self) -> bool {
        self.remote().here()
    }
    /// Its file, downloaded if it wasn't.
    pub fn get(&self, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<PathBuf, String> {
        self.remote().get(progress, stop).map(|()| self.path())
    }
}

pub fn stopped() -> String {
    tr("cancelado", "canceled").into()
}

/// Why curl ended with `code`, for who asked for the model. `said` is its last
/// line, where the answer of the server is.
fn reason(code: Option<i32>, said: &str) -> &'static str {
    let answer = said.split(|c: char| !c.is_ascii_digit()).rfind(|n| n.len() == 3);
    match code {
        Some(5 | 6) => tr("Sin conexión", "No connection"),
        Some(7) => tr("Sin conexión con el servidor", "No connection to the server"),
        Some(28) => tr("El servidor tardó demasiado", "The server took too long"),
        Some(18 | 52 | 55 | 56 | 92) => tr("Se cortó la conexión", "The connection was lost"),
        Some(35 | 51 | 53 | 54 | 58 | 59 | 60 | 77 | 83 | 90 | 91) => tr("La conexión no es segura", "The connection isn't secure"),
        Some(23) => tr("No se pudo guardar", "Couldn't save it"),
        Some(22) => match answer {
            Some("404" | "410") => tr("Ya no está en el servidor", "No longer on the server"),
            Some(n) if n.starts_with('5') => tr("El servidor está fallando", "The server has a problem"),
            _ => tr("El servidor no lo permitió", "The server refused"),
        },
        _ => tr("No se pudo descargar", "Couldn't download it"),
    }
}

/// The lock of a file, let go of when this is done with it. Closing the file
/// is not enough: a program that is being started at that moment, by whoever,
/// has a copy of it until it runs.
struct Lock<'a>(&'a std::fs::File);

impl Lock<'_> {
    /// None: somebody else has it.
    fn of(file: &std::fs::File) -> Option<Lock<'_>> {
        // SAFETY: a descriptor that is open as long as `file` is.
        (unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(Lock(file))
    }
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        // SAFETY: the same one.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// To a file beside it, which stays if this is cut short: the next time goes
/// on from there. The real name is only for one that is whole.
fn download(url: &str, to: &Path, bytes: u64, sum: &str, progress: &dyn Fn(f32), stop: &AtomicBool) -> Result<(), String> {
    let part = part(to);
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", part.display());
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed(&e))?;
    }
    let file = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&part).map_err(|e| failed(&e))?;
    let Some(_lock) = Lock::of(&file) else {
        return Err(tr("El modelo ya se está descargando", "The model is already downloading").into());
    };
    // Somebody else ended while this one waited for its turn.
    let size = || file.metadata().map_or(0, |m| m.len());
    if size() > bytes {
        file.set_len(0).map_err(|e| failed(&e))?;
    }
    if size() < bytes {
        let mut curl = super::helper("curl");
        curl.args(["-sSfL", "--retry", "3", "--connect-timeout", "15", "--speed-limit", "1000", "--speed-time", "30", "-C", "-", "-o"]).arg(&part);
        if !cfg!(test) {
            curl.args(["--proto", "=https", "--proto-redir", "=https"]);
        }
        let child = curl.arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
        let mut child = child.map_err(|e| format!("curl: {e}"))?;
        let status = loop {
            if let Some(s) = child.try_wait().map_err(|e| format!("curl: {e}"))? {
                break s;
            }
            if stop.load(Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(stopped());
            }
            progress(size() as f32 / bytes as f32);
            std::thread::sleep(Duration::from_millis(100));
        };
        if !status.success() {
            let mut said = String::new();
            if let Some(e) = child.stderr.take() {
                let _ = e.take(4096).read_to_string(&mut said);
            }
            let said = said.lines().last().unwrap_or_default();
            eprintln!("nosbar: recorder: {url}: {status} {said}");
            return Err(reason(status.code(), said).into());
        }
    }
    if size() != bytes || sha256(std::fs::File::open(&part).map_err(|e| failed(&e))?, stop)? != sum {
        let _ = std::fs::remove_file(&part);
        return Err(damaged());
    }
    file.sync_all().and_then(|()| std::fs::rename(&part, to)).map_err(|e| failed(&e))?;
    progress(1.0);
    Ok(())
}

// ------------------------------------------------------------------ SHA-256

/// The first 32 bits of the decimals of the cube roots of the first 64 primes.
#[rustfmt::skip]
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn round(h: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for (w, b) in w.iter_mut().zip(block.chunks_exact(4)) {
        *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    }
    for i in 16..64 {
        let (a, b) = (w[i - 15], w[i - 2]);
        let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
        let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let mut v = *h;
    for i in 0..64 {
        let [a, b, c, d, e, f, g, x] = v;
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let t1 = x.wrapping_add(s1).wrapping_add((e & f) ^ (!e & g)).wrapping_add(K[i]).wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
        v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
    }
    for (h, v) in h.iter_mut().zip(v) {
        *h = h.wrapping_add(v);
    }
}

fn sha256(mut from: impl Read, stop: &AtomicBool) -> Result<String, String> {
    let mut h = [0x6a09e667u32, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        if stop.load(Relaxed) {
            return Err(stopped());
        }
        let mut n = 0;
        while n < buf.len() {
            match from.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(more) => n += more,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        total += n as u64;
        let whole = n / 64 * 64;
        buf[..whole].chunks_exact(64).for_each(|b| round(&mut h, b));
        if n < buf.len() {
            let mut end = buf[whole..n].to_vec();
            end.push(0x80);
            while end.len() % 64 != 56 {
                end.push(0);
            }
            end.extend((total * 8).to_be_bytes());
            end.chunks_exact(64).for_each(|b| round(&mut h, b));
            return Ok(h.iter().map(|v| format!("{v:08x}")).collect());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    fn sum(b: &[u8]) -> String {
        sha256(b, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn sums() {
        assert_eq!(sum(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sum(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sum(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        // Longer than what is read at once.
        assert_eq!(sum(&vec![b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
        assert_eq!(sum(&vec![0; 1 << 20]), "30e14955ebf1352266dc2ff8067e68104607e750abb9d3b36582b8af909fcb58");
    }

    /// Gives `all`, and what each request asked to skip.
    fn server(all: Vec<u8>, turns: usize) -> (String, std::thread::JoinHandle<Vec<usize>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            (0..turns)
                .map(|_| {
                    let (mut s, _) = l.accept().unwrap();
                    let mut from = 0;
                    for line in BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()) {
                        if let Some(r) = line.to_lowercase().strip_prefix("range: bytes=") {
                            from = r.trim_end_matches('-').parse().unwrap();
                        }
                    }
                    let rest = &all[from..];
                    let head = if from > 0 { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{}", all.len() - 1, all.len()) } else { "200 OK".into() };
                    let _ = write!(s, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len());
                    let _ = s.write_all(rest);
                    from
                })
                .collect()
        });
        (url, t)
    }

    #[test]
    fn a_download_goes_on_and_only_a_whole_one_counts() {
        let dir = std::env::temp_dir().join(format!("nosbar-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (to, part) = (dir.join("m/ggml-x.bin"), dir.join("m/ggml-x.bin.part"));
        let all: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let (no, go) = (AtomicBool::new(false), |_: f32| {});
        let n = all.len() as u64;
        // Half of it from another day.
        std::fs::create_dir_all(dir.join("m")).unwrap();
        std::fs::write(&part, &all[..120_000]).unwrap();
        let (url, served) = server(all.clone(), 2);
        download(&url, &to, n, &sum(&all), &go, &no).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), all);
        assert!(!part.exists());
        // Not what it should be: nothing is left.
        std::fs::remove_file(&to).unwrap();
        let bad = download(&url, &to, n, &sum(b"another"), &go, &no);
        assert!(bad.is_err() && !to.exists() && !part.exists());
        assert_eq!(served.join().unwrap(), [120_000, 0]);
        // Nobody there, or told to stop: what there was stays for the next time.
        std::fs::write(&part, &all[..1000]).unwrap();
        assert!(download("http://127.0.0.1:1/x", &to, n, "", &go, &AtomicBool::new(true)).is_err());
        assert!(!to.exists() && part.metadata().unwrap().len() == 1000);
        // Two at once.
        let held = std::fs::File::open(&part).unwrap();
        unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) };
        assert!(download(&url, &to, n, "", &go, &no).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_of_the_file_does_not_keep_the_lock() {
        let path = std::env::temp_dir().join(format!("nosbar-lock-{}", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        // What a program that is being started has.
        let copy = file.try_clone().unwrap();
        let again = std::fs::File::open(&path).unwrap();
        let lock = Lock::of(&file).unwrap();
        assert!(Lock::of(&again).is_none());
        drop(lock);
        drop(file);
        assert!(Lock::of(&again).is_some());
        drop(copy);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_failed_download_says_why_in_words() {
        crate::i18n::install(false);
        let dir = std::env::temp_dir().join(format!("nosbar-why-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let get = |url: &str| download(url, &dir.join("x.bin"), 9, "", &|_| {}, &AtomicBool::new(false)).unwrap_err();
        // One that answers that, as many times as curl asks.
        let says = |head: &'static str| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/model", l.local_addr().unwrap());
            std::thread::spawn(move || {
                for mut s in l.incoming().flatten() {
                    let _ = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).count();
                    let _ = write!(s, "HTTP/1.1 {head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            });
            url
        };
        assert_eq!(get("http://127.0.0.1:1/x"), "Sin conexión con el servidor");
        assert_eq!(get(&says("404 Not Found")), "Ya no está en el servidor");
        assert_eq!(get(&says("403 Forbidden")), "El servidor no lo permitió");
        std::fs::remove_dir_all(&dir).unwrap();
        // Asked again before giving up, which takes a while: only by its code.
        assert_eq!(reason(Some(6), "curl: (6) Could not resolve host: x"), "Sin conexión");
        assert_eq!(reason(Some(22), "curl: (22) The requested URL returned error: 503"), "El servidor está fallando");
        assert_eq!(reason(Some(28), "curl: (28) Connection timed out after 15002 milliseconds"), "El servidor tardó demasiado");
        assert_eq!(reason(None, ""), "No se pudo descargar");
        // Never what the program says.
        for code in 1..100 {
            assert!(!reason(Some(code), "curl: (1) x").contains("curl"));
        }
    }

    #[test]
    fn models_are_asked_for_by_name() {
        assert_eq!(Model::named("base").unwrap().file(), "ggml-base.bin");
        assert!(Model::named("huge").is_err() && Model::named("").is_err() && Model::named("../base").is_err());
        assert!(MODELS.iter().all(|m| m.sha256.len() == 64));
    }
}
