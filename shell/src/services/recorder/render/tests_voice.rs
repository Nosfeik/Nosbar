//! The microphone from the recording to the ear: as loud as it was, on time,
//! never cut, and without its noise if that is asked for.

use std::path::PathBuf;

use super::super::project::*;
use super::sound::{Mixer, RATE};
use super::*;

const R: usize = RATE as usize;

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-9).log10()
}

fn rms(v: &[f32]) -> f32 {
    db((v.iter().map(|v| v * v).sum::<f32>() / v.len().max(1) as f32).sqrt())
}

fn peak(v: &[f32]) -> f32 {
    v.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// Something with a throat and syllables: `secs` of it, 0.4 s of every
/// second in silence.
fn speech(secs: usize) -> Vec<f32> {
    let (mut phase, mut mem) = (0.0f32, [[0.0f32; 2]; 3]);
    let raw = (0..secs * R).map(|i| {
        let t = i as f32 / R as f32;
        phase += (125.0 + 20.0 * (t * 5.0).sin()) / R as f32;
        let push = if phase >= 1.0 { 1.0 } else { 0.0 };
        phase -= push;
        // Its vowels move.
        let forms = [(550.0 + 200.0 * (t * 7.0).sin(), 0.9), (1500.0 + 500.0 * (t * 4.0).cos(), 0.5), (2600.0, 0.25)];
        let voiced: f32 = forms
            .iter()
            .zip(&mut mem)
            .map(|((f, much), m)| {
                let (r, w) = (0.992f32, std::f32::consts::TAU * f / R as f32);
                let y = push + 2.0 * r * w.cos() * m[0] - r * r * m[1];
                *m = [y, m[0]];
                y * much * w.sin()
            })
            .sum();
        let s = t.fract();
        let syllable = if s < 0.6 { (s / 0.2).fract() } else { 0.0 };
        voiced * (syllable * std::f32::consts::PI).sin().max(0.0)
    });
    let raw: Vec<f32> = raw.collect();
    let k = 0.35 / peak(&raw);
    raw.iter().map(|v| v * k).collect()
}

fn hiss(n: usize, much: f32) -> Vec<f32> {
    let mut x = 0x2545_f491u32;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * much
        })
        .collect()
}

/// A recording with `sound` on its microphone, as the recorder writes it.
struct Take(PathBuf);

impl Drop for Take {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn take(name: &str, sound: &[f32]) -> Option<(Take, Project)> {
    if child::command("ffmpeg").arg("-version").output().is_err() {
        eprintln!("no ffmpeg: skipped");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("nosbar-voice-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("raw");
    std::fs::write(&raw, sound.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    let video = dir.join("screen.mkv");
    let len = format!("{:.3}", sound.len() as f64 / R as f64);
    let ok = child::command("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", &format!("color=gray:s=64x40:r=30:d={len}")])
        .args(["-f", "lavfi", "-i", &format!("anullsrc=r=48000:d={len}"), "-f", "f32le", "-ar", "48000", "-ac", "1", "-i"])
        .arg(&raw)
        .args(["-map", "0", "-map", "1", "-map", "2", "-af:a:1", "pan=stereo|c0=c0|c1=c0", "-c:v", "libx264", "-c:a", "libopus", "-b:a", "128k"])
        .arg(&video)
        .status()
        .unwrap();
    assert!(ok.success());
    let mut c = probe(&video).unwrap();
    (c.dir, c.file, c.system, c.mic) = (dir.to_string_lossy().into_owned(), "screen.mkv".into(), None, Some(1));
    let timeline = vec![Piece { clip: c.id, from: 0, to: c.len, ..Default::default() }];
    Some((Take(dir), Project { version: VERSION, timeline, clips: vec![c], ..Default::default() }))
}

/// Its left side.
fn heard(p: &Project, from: u64) -> Vec<f32> {
    let mut m = Mixer::new(p, from);
    let (mut v, mut buf) = (vec![], vec![0f32; 9000]);
    loop {
        let n = m.read(&mut buf);
        if n == 0 {
            return v;
        }
        v.extend(buf[..n].iter().step_by(2));
    }
}

/// How much later `b` is than `a`, in samples.
fn late(a: &[f32], b: &[f32]) -> i64 {
    let (from, n) = (R, R);
    let alike = |lag: i64| (from..from + n).step_by(3).map(|i| a[i] * b[(i as i64 + lag) as usize]).sum::<f32>();
    (-1500..1500).max_by(|x, y| alike(*x).total_cmp(&alike(*y))).unwrap()
}

/// The quiet and the voiced parts of `speech`, from its second second on.
fn parts(v: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let at = |a: f64, b: f64| -> Vec<f32> {
        let secs = 1..v.len() / R;
        secs.flat_map(|s| v[s * R + (a * R as f64) as usize..s * R + (b * R as f64) as usize].to_vec()).collect()
    };
    (at(0.7, 0.98), at(0.02, 0.58))
}

/// The recording that sounded saturated is a level that did not come out as
/// it went in.
#[test]
fn it_sounds_as_loud_as_it_was() {
    for level in [0.02f32, 0.1, 0.5] {
        let tone: Vec<f32> = (0..3 * R).map(|i| (i as f32 * 0.0576).sin() * level).collect();
        let Some((_dir, mut p)) = take("level", &tone) else { return };
        let out = heard(&p, 0);
        let (went, came) = (rms(&tone[R..2 * R]), rms(&out[R..2 * R]));
        assert!((went - came).abs() < 1.0, "{went} dB in, {came} dB out");
        // Half is 6 dB less, and it is not half of something else.
        p.timeline[0].mic_volume = 0.5;
        let half = rms(&heard(&p, 0)[R..2 * R]);
        assert!((came - half - 6.02).abs() < 0.2, "{came} dB, {half} dB");
    }
}

#[test]
#[ignore = "a clock, for the notes"]
fn how_long_a_minute_takes() {
    let Some((_dir, mut p)) = take("minute", &speech(60)) else { return };
    p.clips[0].voice = Voice { clean: true, strength: 0.9 };
    let from = std::time::Instant::now();
    clean::copy(&p.clips[0]).unwrap().unwrap();
    println!("a minute cleaned in {:.2} s", from.elapsed().as_secs_f32());
}

#[test]
fn a_loud_voice_is_held_and_not_cut() {
    let voice: Vec<f32> = speech(4).iter().map(|v| v * 2.7).collect();
    let Some((_dir, mut p)) = take("loud", &voice) else { return };
    p.timeline[0].mic_volume = 2.0;
    let out = heard(&p, 0);
    assert!(peak(&voice) * 2.0 > 1.8);
    let top = peak(&out);
    assert!((0.6..=0.86).contains(&top), "{top}");
    // Cut, a lot of it would be at the top.
    let flat = out.iter().filter(|v| v.abs() > top * 0.985).count() as f32 / out.len() as f32;
    assert!(flat < 0.002, "{flat}");
    let lag = late(&voice, &out);
    // One that is not loud goes as it is.
    let Some((_dir, p)) = take("calm", &speech(4)) else { return };
    let calm = heard(&p, 0);
    let own = late(&voice, &calm);
    assert!((lag - own).abs() <= 48 && own.abs() <= 480, "{lag} and {own} samples late");
    let (a, b) = (parts(&speech(4)).1, parts(&calm).1);
    assert!((rms(&a) - rms(&b)).abs() < 0.5, "{} {}", rms(&a), rms(&b));
}

/// A model that is not what it should be: the noise goes all the same.
#[test]
fn a_damaged_model_leaves_it_to_the_one_inside() {
    use super::super::noise::{testing, MODELS};
    let Some((dir, mut p)) = take("damaged", &speech(2)) else { return };
    let better = &MODELS[1];
    let file = testing::fake(better, &dir.0.join("models"));
    testing::CHOSEN.set(Some(better));
    p.clips[0].voice = Voice { clean: true, strength: 1.0 };
    assert_eq!(clean::ready(&p.clips[0]), None);
    let copy = clean::copy(&p.clips[0]).unwrap().unwrap();
    assert!(!copy.to_string_lossy().contains(better.id) && copy.is_file() && !file.exists());
    assert_eq!(clean::ready(&p.clips[0]), Some(copy));
}

/// `DFN_MODELS`: a folder with the models as they are downloaded.
#[test]
#[ignore = "needs the models"]
fn the_better_ones_too() {
    use super::super::noise::{testing, MODELS};
    testing::FOLDER.set(std::env::var("DFN_MODELS").unwrap().into());
    let voice = speech(8);
    let noisy: Vec<f32> = voice.iter().zip(hiss(voice.len(), 0.02)).map(|(a, b)| a + b).collect();
    for m in [None, Some(&MODELS[0]), Some(&MODELS[1])] {
        testing::CHOSEN.set(m);
        let Some((_dir, mut p)) = take(m.map_or("inside", |m| m.id), &noisy) else { return };
        let before = heard(&p, 0);
        p.clips[0].voice = Voice { clean: true, strength: 1.0 };
        let copy = clean::copy(&p.clips[0]).unwrap().unwrap();
        assert!(m.is_none_or(|m| copy.to_string_lossy().contains(m.id)));
        let after = heard(&p, 0);
        assert_eq!(before.len(), after.len());
        let ((floor0, voice0), (floor1, voice1)) = (parts(&before), parts(&after));
        let lag = late(&voice, &after) - late(&voice, &before);
        println!("{:?}: floor {:.1} -> {:.1} dB, voice {:.1} -> {:.1} dB, {lag} samples late", m.map(|m| m.id), rms(&floor0), rms(&floor1), rms(&voice0), rms(&voice1));
        assert!(rms(&floor0) - rms(&floor1) > 10.0 && lag.abs() <= 48);
    }
}

#[test]
fn the_noise_goes_and_the_voice_stays_in_its_place() {
    let voice = speech(8);
    let noisy: Vec<f32> = voice.iter().zip(hiss(voice.len(), 0.02)).map(|(a, b)| a + b).collect();
    let Some((dir, mut p)) = take("noise", &noisy) else { return };
    let before = heard(&p, 0);
    let copies = || std::fs::read_dir(dir.0.join("thumbs")).map_or(0, |d| d.count());
    assert_eq!(copies(), 0);
    p.clips[0].voice = Voice { clean: true, strength: 1.0 };
    let after = heard(&p, 0);
    assert_eq!((before.len(), copies()), (after.len(), 1));
    let ((floor0, voice0), (floor1, voice1)) = (parts(&before), parts(&after));
    let (floor0, floor1, voice0, voice1) = (rms(&floor0), rms(&floor1), rms(&voice0), rms(&voice1));
    println!("floor {floor0:.1} -> {floor1:.1} dB, voice {voice0:.1} -> {voice1:.1} dB");
    assert!(floor0 - floor1 > 10.0, "the noise was at {floor0} dB and is at {floor1} dB");
    assert!((voice0 - voice1).abs() < 2.0, "{voice0} {voice1}");
    let lag = late(&voice, &after);
    assert!(lag.abs() <= 480 && (lag - late(&voice, &before)).abs() <= 48, "{lag} samples late");
    // From the middle on it is the same.
    let rest = heard(&p, 3000);
    assert!(late(&voice[3 * R..], &rest).abs() <= 480);
    // Other settings, another copy, and only that one stays.
    p.clips[0].voice.strength = 0.5;
    let half = rms(&parts(&heard(&p, 0)).0);
    assert!(half > floor1 + 3.0 && half < floor0 - 3.0, "{half}");
    assert_eq!(copies(), 1);
    // The captions have theirs, which does not take that one away.
    clean::for_words(&p.clips[0]).unwrap().unwrap();
    assert!(copies() == 2 && clean::ready(&p.clips[0]).is_some());
    p.clips[0].voice.clean = false;
    let again = rms(&parts(&heard(&p, 0)).0);
    assert!((again - floor0).abs() < 0.01);
    // The recording was not touched.
    assert!(dir.0.join("screen.mkv").is_file());
}
