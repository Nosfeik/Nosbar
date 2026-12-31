//! What a video file has inside, asked to `ffprobe`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::SystemTime;

use serde_json::Value;

use super::super::project::Clip;

/// The part of a file the renderer needs and the model does not keep.
#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub len: u64,
    /// When its first frame shows, in s of the file's own clock.
    pub start: f64,
    pub audio: Vec<Audio>,
    /// 8-bit 4:2:0 already: its pixels need no conversion.
    pub plain: bool,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    /// Like the one of the video.
    pub start: f64,
    pub mono: bool,
    /// Its title, in lower case, when it has one.
    pub name: String,
}

/// How its YUV is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub struct Color {
    /// BT.601 instead of BT.709.
    pub sd: bool,
    pub full: bool,
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|n: &f64| n.is_finite())
}

/// "30000/1001".
fn ratio(v: &Value) -> Option<f64> {
    let (a, b) = v.as_str()?.split_once('/')?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    (a > 0.0 && b > 0.0).then_some(a / b)
}

/// "00:01:02.500000000", as Matroska tags it.
fn clock(v: &Value) -> Option<f64> {
    v.as_str()?.split(':').try_fold(0.0, |sum, part| Some(sum * 60.0 + part.trim().parse::<f64>().ok()?))
}

fn tracks(json: &Value) -> Vec<Audio> {
    let all = json["streams"].as_array().into_iter().flatten().filter(|s| s["codec_type"] == "audio");
    all.map(|a| Audio {
        start: number(&a["start_time"]).unwrap_or(0.0),
        mono: a["channels"] == 1,
        name: a["tags"]["title"].as_str().unwrap_or("").to_lowercase(),
    })
    .collect()
}

fn parse(json: &Value) -> Result<Video, String> {
    let streams = json["streams"].as_array().ok_or("not a video")?;
    let kind = |k: &'static str| streams.iter().filter(move |s| s["codec_type"] == k);
    let v = kind("video").find(|s| s["disposition"]["attached_pic"] != 1).ok_or("no video in it")?;
    let side = |k: &str| v[k].as_u64().filter(|n| *n > 0 && *n <= 16384).map(|n| n as u32).ok_or("no size in it");
    let (mut width, mut height) = (side("width")?, side("height")?);
    // A phone held upright: ffmpeg turns it while decoding.
    let turn = v["side_data_list"].as_array().into_iter().flatten().find_map(|d| number(&d["rotation"])).unwrap_or(0.0);
    if (turn.abs() % 180.0 - 90.0).abs() < 1.0 {
        std::mem::swap(&mut width, &mut height);
    }
    let fps = ratio(&v["avg_frame_rate"]).or_else(|| ratio(&v["r_frame_rate"])).unwrap_or(30.0);
    // A still screen recorded with a frame only when something moves has a
    // low average: what it was meant to have is the other one.
    let most = ratio(&v["r_frame_rate"]).filter(|r| *r <= 240.0).unwrap_or(fps);
    let fps = if most > fps * 1.02 { most } else { fps };
    let start = number(&v["start_time"]).unwrap_or(0.0);
    let file_start = number(&json["format"]["start_time"]).unwrap_or(0.0);
    let secs = number(&v["duration"])
        .or_else(|| clock(&v["tags"]["DURATION"]).map(|end| end - start))
        .or_else(|| number(&json["format"]["duration"]).map(|d| d - (start - file_start)))
        .unwrap_or(0.0);
    let pix = v["pix_fmt"].as_str().unwrap_or("");
    let space = v["color_space"].as_str().unwrap_or("");
    let sd = match space {
        "smpte170m" | "bt470bg" => true,
        "" | "unknown" | "reserved" => height < 720,
        _ => false,
    };
    Ok(Video {
        width,
        height,
        fps: fps.clamp(1.0, 240.0) as f32,
        len: (secs.max(0.0) * 1000.0).round() as u64,
        start,
        audio: tracks(json),
        plain: matches!(pix, "yuv420p" | "yuvj420p" | "nv12"),
        color: Color { sd, full: pix == "yuvj420p" || v["color_range"] == "pc" },
    })
}

/// What `ffprobe` says of a file. The same answer until the file changes:
/// the picture, the sound and the export all ask.
fn ask(file: &Path) -> Result<Value, String> {
    type Said = (PathBuf, u64, Option<SystemTime>, Value);
    static SAID: Mutex<Vec<Said>> = Mutex::new(Vec::new());
    let meta = std::fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let (len, time) = (meta.len(), meta.modified().ok());
    let known = |s: &Said| s.0 == file && s.1 == len && s.2 == time;
    if let Some(s) = SAID.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|s| known(s)) {
        return Ok(s.3.clone());
    }
    let out = super::child::command("ffprobe")
        .args(["-v", "error", "-of", "json", "-show_streams", "-show_format"])
        .arg(super::decode::input(file))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ffprobe: {e}"))?;
    let text = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(format!("{}: {}", file.display(), text.lines().last().unwrap_or("not a video")));
    }
    let json: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("ffprobe: {e}"))?;
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    said.retain(|s| s.0 != file);
    if said.len() >= 64 {
        said.remove(0);
    }
    said.push((file.to_path_buf(), len, time, json.clone()));
    Ok(json)
}

pub fn probe(file: &Path) -> Result<Video, String> {
    parse(&ask(file)?).map_err(|e| format!("{}: {e}", file.display()))
}

/// The audio tracks of any file.
pub fn audio(file: &Path) -> Vec<Audio> {
    ask(file).map(|j| tracks(&j)).unwrap_or_default()
}

/// A video file as a clip: what `nosbar rec probe` prints and what an
/// imported video starts from. Its first track is the sound of the video.
pub fn clip(file: &Path) -> Result<Clip, String> {
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let v = probe(&file)?;
    // Only by its name: a second one may be the same in another language.
    let mic = v.audio.iter().position(|a| a.name.contains("mic") || a.name.contains("input"));
    let system = (0..v.audio.len()).find(|i| Some(*i) != mic);
    Ok(Clip {
        id: 1,
        dir: String::new(),
        file: file.to_string_lossy().into_owned(),
        width: v.width,
        height: v.height,
        fps: v.fps,
        len: v.len,
        system: system.map(|i| i as u32),
        mic: mic.map(|i| i as u32),
        camera: false,
        cursor: false,
        scale: 1.0,
        voice: Default::default(),
        baked: false,
        still: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_what_ffprobe_says() {
        let v = parse(&json!({
            "streams": [
                {"codec_type": "audio", "start_time": "0.007000", "channels": 1, "tags": {"title": "Mic"}},
                {"codec_type": "video", "width": 2560, "height": 1600, "pix_fmt": "yuv420p", "color_space": "bt709",
                 "avg_frame_rate": "60/1", "r_frame_rate": "60/1", "start_time": "0.021000",
                 "tags": {"DURATION": "00:01:02.521000000"}},
                {"codec_type": "audio"}
            ],
            "format": {"duration": "62.6", "start_time": "0.007"}
        }))
        .unwrap();
        assert_eq!((v.width, v.height, v.fps, v.len), (2560, 1600, 60.0, 62_500));
        let mic = Audio { start: 0.007, mono: true, name: "mic".into() };
        assert_eq!((v.start, v.audio.clone()), (0.021, vec![mic, Audio { start: 0.0, mono: false, name: String::new() }]));
        assert!(v.plain && !v.color.sd && !v.color.full);
    }

    #[test]
    fn a_turned_phone_video_and_odd_ones() {
        let v = parse(&json!({"streams": [
            {"codec_type": "video", "width": 1920, "height": 1080, "pix_fmt": "yuv420p10le", "duration": "2.0",
             "avg_frame_rate": "0/0", "r_frame_rate": "30/1", "side_data_list": [{"rotation": -90}]}
        ], "format": {}}))
        .unwrap();
        assert_eq!((v.width, v.height, v.fps, v.len, v.plain), (1080, 1920, 30.0, 2000, false));
        assert!(parse(&json!({"streams": [{"codec_type": "audio"}]})).is_err());
        assert!(parse(&json!({})).is_err());
        // Only the cover of a song.
        assert!(parse(&json!({"streams": [{"codec_type": "video", "width": 9, "height": 9, "disposition": {"attached_pic": 1}}]})).is_err());
        // A screen that hardly moved.
        let still = parse(&json!({"streams": [{"codec_type": "video", "width": 64, "height": 64, "avg_frame_rate": "7/2", "r_frame_rate": "60/1"}]}));
        assert_eq!(still.unwrap().fps, 60.0);
    }
}
