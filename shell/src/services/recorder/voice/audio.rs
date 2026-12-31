//! The speech of a clip, 16 kHz mono, as `ffmpeg` gives it: only the stretch
//! in use is in memory, however long the recording is.

use super::mel::SPAN;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Stdio};

pub struct Sound {
    from: Box<dyn Read + Send>,
    child: Option<Child>,
    /// Samples from `start` on.
    kept: Vec<f32>,
    start: usize,
    ended: bool,
}

impl Sound {
    /// Audio track `track` of `file`. What is missing in it is silence, so
    /// that its times are the video's.
    pub fn open(file: &Path, track: u32) -> Result<Sound, String> {
        let mut child = super::helper("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(file)
            .args(["-map", &format!("0:a:{track}"), "-af", "aresample=16000:async=1:first_pts=0", "-ac", "1", "-f", "s16le", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        let out = child.stdout.take().ok_or("ffmpeg: no output")?;
        let mut sound = Sound::of(Box::new(out));
        sound.child = Some(child);
        Ok(sound)
    }

    /// 16-bit samples, little endian.
    pub fn of(from: Box<dyn Read + Send>) -> Sound {
        Sound { from, child: None, kept: vec![], start: 0, ended: false }
    }

    /// The samples from `at` on, `len` of them if there are, and what is kept
    /// from before `at`: how many of those come first. `at` never goes back.
    pub fn window(&mut self, at: usize, len: usize) -> Result<(&[f32], usize), String> {
        let first = at.saturating_sub(SPAN).max(self.start);
        self.fill(first)?;
        let gone = (first - self.start).min(self.kept.len());
        self.kept.drain(..gone);
        self.start += gone;
        self.fill(at + len)?;
        let back = (at - self.start).min(self.kept.len());
        let end = (back + len).min(self.kept.len());
        Ok((&self.kept[..end], back))
    }

    /// Reads until sample `to`, or the end.
    fn fill(&mut self, to: usize) -> Result<(), String> {
        let mut buf = [0u8; 1 << 14];
        while !self.ended && self.start + self.kept.len() < to {
            let mut n = 0;
            while n < buf.len() {
                match self.from.read(&mut buf[n..]) {
                    Ok(0) => {
                        self.ended = true;
                        break;
                    }
                    Ok(more) => n += more,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(format!("ffmpeg: {e}")),
                }
            }
            self.kept.extend(buf[..n].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0));
        }
        if self.ended {
            self.finish()?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        let Some(mut child) = self.child.take() else { return Ok(()) };
        let mut said = String::new();
        if let Some(e) = child.stderr.take() {
            let _ = e.take(4096).read_to_string(&mut said);
        }
        match child.wait() {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("ffmpeg: {}", said.lines().next().map_or_else(|| s.to_string(), str::to_owned))),
            Err(e) => Err(format!("ffmpeg: {e}")),
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_in_use_is_kept() {
        let all: Vec<u8> = (0..40_000i32).flat_map(|i| ((i % 30_000) as i16).to_le_bytes()).collect();
        let mut s = Sound::of(Box::new(std::io::Cursor::new(all)));
        let v = |i: usize| (i % 30_000) as f32 / 32768.0;
        let (x, back) = s.window(0, 1000).unwrap();
        assert_eq!((x.len(), back, x[999]), (1000, 0, v(999)));
        let (x, back) = s.window(20_000, 5000).unwrap();
        assert_eq!((x.len(), back, x[back], x[0]), (5000 + SPAN, SPAN, v(20_000), v(20_000 - SPAN)));
        assert!(s.kept.len() < 20_000);
        let (x, back) = s.window(39_000, 5000).unwrap();
        assert_eq!((x.len() - back, x[back]), (1000, v(39_000)));
        let (x, back) = s.window(50_000, 5000).unwrap();
        assert_eq!(x.len(), back);
    }
}
