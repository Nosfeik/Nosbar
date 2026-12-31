//! Whole projects drawn and exported, with small videos made by ffmpeg.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::super::project::*;
use super::*;
use crate::services::util;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("nosbar-rec-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    /// Run ffmpeg to make `name` in it.
    fn make(&self, args: &[&str], name: &str) -> PathBuf {
        let out = self.0.join(name);
        let ok = util::command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]).args(args).arg(&out).status().unwrap();
        assert!(ok.success(), "{args:?}");
        out
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const HD: [&str; 8] = ["-pix_fmt", "yuv420p", "-color_range", "tv", "-colorspace", "bt709", "-c:v", "libx264"];

/// Without ffmpeg there is nothing to test here.
fn ready() -> bool {
    let ok = util::command("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("no ffmpeg: skipped");
    }
    ok
}

/// A project with one recording, bare: no background, no pointer.
fn project(dir: &Dir, file: &str) -> Project {
    let mut c = probe(&dir.0.join(file)).unwrap();
    (c.dir, c.file) = (dir.0.to_string_lossy().into_owned(), file.to_string());
    Project {
        version: VERSION,
        timeline: vec![Piece { clip: c.id, from: 0, to: c.len, ..Default::default() }],
        clips: vec![c],
        frame: FrameLook { background: "color".into(), colors: vec!["#102030".into()], pad: [0.0; 4], radius: 0.0, shadow: 0.0, ..Default::default() },
        ..Default::default()
    }
}

fn at(pm: &Pixmap, x: u32, y: u32) -> [u8; 3] {
    let p = pm.pixel(x, y).unwrap();
    [p.red(), p.green(), p.blue()]
}

#[track_caller]
fn close(a: [u8; 3], b: [u8; 3], by: u8) {
    assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= by), "{a:?} is not {b:?}");
}

/// Four quarters: red, green, blue and grey.
fn quarters(dir: &Dir, secs: u32) {
    let src = format!(
        "color=c=0x808080:s=320x200:r=30:d={secs},drawbox=0:0:160:100:0xc02020:fill,drawbox=160:0:160:100:0x20a040:fill,drawbox=0:100:160:100:0x2040c0:fill"
    );
    dir.make(&[&["-f", "lavfi", "-i", &src][..], &HD, &["-crf", "4", "-g", "30"]].concat(), "screen.mkv");
}

const RED: [u8; 3] = [0xc0, 0x20, 0x20];
const GREEN: [u8; 3] = [0x20, 0xa0, 0x40];
const BLUE: [u8; 3] = [0x20, 0x40, 0xc0];
const GREY: [u8; 3] = [0x80; 3];

#[test]
fn the_size_follows_the_recording_the_crop_and_the_options() {
    let mut p = Project {
        clips: vec![Clip { id: 1, width: 2560, height: 1600, len: 1000, ..Default::default() }],
        timeline: vec![Piece { clip: 1, from: 0, to: 1000, speed: 0.5, ..Default::default() }],
        ..Default::default()
    };
    assert_eq!((size(&p), length(&p)), ((2560, 1600), 2000));
    p.frame.aspect = 9.0 / 16.0;
    assert_eq!(size(&p), (1440, 2560));
    p.export.width = 1080;
    assert_eq!(size(&p), (1080, 1920));
    p.export.height = 1080;
    assert_eq!(size(&p), (1080, 1080));
    p.export = ExportOpts::default();
    p.frame.aspect = 0.0;
    p.frame.crop = [0.25, 0.0, 0.5, 0.5];
    assert_eq!(size(&p), (1280, 800));
    p.frame.crop = [0.0, 0.0, 1.0, 1.0];
    p.export.format = "gif".into();
    assert_eq!(size(&p), (1280, 800));
    p.export.gif_small = true;
    assert_eq!(size(&p), (832, 520));
    p.export = ExportOpts { width: 7680, ..Default::default() };
    assert_eq!(size(&p), (4096, 2560));
    assert_eq!((length(&Project::default()), size(&Project::default())), (0, (1920, 1080)));
}

#[test]
fn a_frame_has_everything_in_its_place() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 2);
    let mut p = project(&dir, "screen.mkv");
    let whole = Renderer::new(&p).exact(500, (4000, 4000));
    assert_eq!((whole.width(), whole.height()), (320, 200));
    for (x, y, c) in [(3, 3, RED), (150, 90, RED), (316, 3, GREEN), (3, 196, BLUE), (316, 196, GREY)] {
        close(at(&whole, x, y), c, 3);
    }
    // Around it, its padding; its corners, round.
    p.frame.pad = [0.1, 0.1, 0.1, 0.1];
    p.frame.radius = 0.08;
    let mut r = Renderer::new(&p);
    let framed = r.exact(500, (320, 200));
    let bg = [0x10, 0x20, 0x30];
    close(at(&framed, 5, 100), bg, 0);
    close(at(&framed, 33, 21), bg, 6);
    close(at(&framed, 60, 60), RED, 3);
    // Half the size is the same picture.
    let half = r.exact(500, (160, 160));
    assert_eq!((half.width(), half.height()), (160, 100));
    close(at(&half, 30, 30), RED, 3);
    close(at(&half, 2, 50), bg, 0);
    // Only the bottom right quarter of it, and upright.
    p.frame = FrameLook { crop: [0.5, 0.5, 0.5, 0.5], ..p.frame };
    r.set(&p);
    close(at(&r.exact(500, (320, 200)), 80, 50), GREY, 3);
    p.frame = FrameLook { crop: [0.0, 0.0, 1.0, 1.0], aspect: 0.5, pad: [0.0; 4], radius: 0.0, ..p.frame };
    r.set(&p);
    let tall = r.exact(500, (4000, 4000));
    assert_eq!((tall.width(), tall.height()), (160, 320));
    close(at(&tall, 80, 20), bg, 0);
    close(at(&tall, 20, 120), RED, 3);
    // Past the end, the last one.
    close(at(&r.exact(99_000, (160, 320)), 20, 120), RED, 3);
}

#[test]
fn a_zoom_looks_where_it_says() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 4);
    let mut p = project(&dir, "screen.mkv");
    p.zooms = vec![Zoom { clip: 1, at: 500, len: 3000, scale: 2.0, x: 0.75, y: 0.25, ..Default::default() }];
    let mut r = Renderer::new(&p);
    close(at(&r.exact(200, (320, 200)), 10, 190), BLUE, 3);
    let z = r.exact(2000, (320, 200));
    // Not at the very edge: there it is already mixing with its neighbours.
    for (x, y) in [(14, 14), (305, 14), (14, 185), (305, 185)] {
        close(at(&z, x, y), GREEN, 3);
    }
    close(at(&r.exact(3900, (320, 200)), 10, 190), BLUE, 3);
    // Where the editor puts its handles.
    assert_eq!(r.placed(200), Some([0.0, 0.0, 1.0, 1.0]));
    assert_eq!(r.placed(2000), Some([-1.0, 0.0, 2.0, 2.0]));
    p.frame.crop = [0.5, 0.0, 0.5, 0.5];
    p.zooms.clear();
    r.set(&p);
    assert_eq!(r.placed(2000), Some([-1.0, 0.0, 2.0, 2.0]));
}

/// The quarters and a yellow webcam, 60 a second, in a format.
fn filmed(dir: &Dir, format: &str, layout: &str) -> Project {
    let mut p = project(dir, "screen.mkv");
    (p.clips[0].camera, p.clips[0].fps) = (true, 60.0);
    p.frame.pad = [0.05; 4];
    super::super::formats::choose(&mut p, format);
    p.frame.layout = layout.into();
    p
}

const YELLOW: [u8; 3] = [0xd0, 0xc0, 0x20];
const BACK: [u8; 3] = [0x10, 0x20, 0x30];

/// The middle of a piece, and what is right in and out of its sides.
fn middle(c: layout::Card) -> (u32, u32) {
    ((c.x + c.w / 2.0) as u32, (c.y + c.h / 2.0) as u32)
}

#[test]
fn each_layout_is_drawn_where_it_says_and_the_zoom_stays_in() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 4);
    dir.make(&[&["-f", "lavfi", "-i", "color=c=0xd0c020:s=160x90:r=30:d=4"][..], &HD, &["-crf", "4"]].concat(), "camera.mkv");
    for format in ["reels", "square", "feed"] {
        for name in [layout::FIT, layout::FILL, layout::STACK] {
            let mut p = filmed(&dir, format, name);
            p.camera.show = name == layout::STACK;
            p.zooms = vec![Zoom { clip: 1, at: 1000, len: 2500, scale: 2.0, x: 0.9, y: 0.1, ..Default::default() }];
            let (w, h) = size(&p);
            let l = layout::lay(&p, 0, w, h);
            let mut r = Renderer::new(&p);
            let (rest, zoomed) = (r.exact(200, (4000, 4000)), r.exact(2300, (4000, 4000)));
            assert_eq!((rest.width(), rest.height()), (w, h));
            // Its four quarters around the middle of what is seen.
            let c = l.window.unwrap();
            let (x, y) = middle(c);
            let by = (c.w.min(c.h) / 4.0) as u32;
            for (dx, dy, color) in [(-1, -1, RED), (1, -1, GREEN), (-1, 1, BLUE), (1, 1, GREY)] {
                let to = |v: u32, d: i64| (i64::from(v) + d * i64::from(by)) as u32;
                close(at(&rest, to(x, dx), to(y, dy)), color, 3);
                // The zoom looks at the green one, all of its piece.
                close(at(&zoomed, to(x, dx), to(y, dy)), GREEN, 3);
            }
            if name != layout::FILL {
                for pm in [&rest, &zoomed] {
                    close(at(pm, x, c.y as u32 - 4), BACK, 0);
                    close(at(pm, x, (c.y + c.h) as u32 + 4), BACK, 0);
                    close(at(pm, c.x as u32 - 4, y), BACK, 0);
                }
            }
            if let Some(c) = l.camera {
                let (x, y) = middle(c);
                close(at(&rest, x, y), YELLOW, 8);
                close(at(&zoomed, c.x as u32 + 3, c.y as u32 + 3), YELLOW, 8);
                close(at(&rest, c.x as u32 + 3, c.y as u32 - 3), BACK, 0);
            }
            // The preview, at the size it has in the window, is the same.
            let small = r.exact(200, (450, 450));
            let k = f64::from(small.width()) / f64::from(w);
            for i in 0..40u32 {
                let (x, y) = ((i * 7919) % w, (i * 104_729) % h);
                let near = |d: i64| {
                    let to = |v: u32, side: u32| (i64::from(v) + d).clamp(0, i64::from(side) - 1) as u32;
                    at(&rest, to(x, w), to(y, h))
                };
                // Away from the edges, that are softer when small.
                if near(-9) == near(9) {
                    let (sx, sy) = ((f64::from(x) * k) as u32, (f64::from(y) * k) as u32);
                    close(at(&small, sx.min(small.width() - 1), sy.min(small.height() - 1)), near(0), 5);
                }
            }
        }
    }
}

#[test]
fn an_export_has_the_size_of_its_format() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 1);
    dir.make(&[&["-f", "lavfi", "-i", "color=c=0xd0c020:s=160x90:r=30:d=1"][..], &HD, &["-crf", "4"]].concat(), "camera.mkv");
    for (format, name) in [("reels", layout::STACK), ("feed", layout::FILL)] {
        let p = filmed(&dir, format, name);
        let out = dir.0.join(format!("{format}.mp4"));
        export(&p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        let said = util::command("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,profile,width,height,pix_fmt,r_frame_rate,sample_aspect_ratio", "-of", "default=nw=1"])
            .arg(&out)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&said.stdout).into_owned();
        let (w, h) = size(&p);
        for want in ["codec_name=h264", "profile=High", &format!("width={w}"), &format!("height={h}"), "pix_fmt=yuv420p", "r_frame_rate=60/1", "sample_aspect_ratio=1:1"] {
            assert!(said.lines().any(|l| l == want), "{format}: {want} in {said}");
        }
        // The frame that was exported is the one that was shown.
        let png = dir.make(&["-i", &out.to_string_lossy(), "-frames:v", "1", "-update", "1"], &format!("{format}.png"));
        let (seen, made) = (Renderer::new(&p).exact(0, (4000, 4000)), Pixmap::load_png(png).unwrap());
        let l = layout::lay(&p, 0, w, h);
        for c in [l.window, l.camera].into_iter().flatten() {
            for (fx, fy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (x, y) = ((c.x + c.w * fx) as u32, (c.y + c.h * fy) as u32);
                close(at(&made, x, y), at(&seen, x, y), 6);
            }
        }
    }
}

#[test]
fn a_still_screen_without_frames_is_not_what_comes_after() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    // One frame at 0, the next 3 seconds later.
    let src = "color=c=0xc02020:s=160x100:r=30:d=4,drawbox=0:0:160:100:0x2040c0:fill:enable='gte(t,3)',select='eq(n,0)+eq(n,90)+eq(n,119)'";
    dir.make(&[&["-f", "lavfi", "-i", src, "-fps_mode", "vfr"][..], &HD, &["-crf", "4"]].concat(), "screen.mkv");
    let mut p = project(&dir, "screen.mkv");
    p.clips[0].fps = 30.0;
    p.clips[0].len = 4000;
    p.timeline = vec![Piece { clip: 1, from: 2000, to: 4000, ..Default::default() }];
    let mut r = Renderer::new(&p);
    close(at(&r.exact(0, (160, 100)), 80, 50), RED, 3);
    close(at(&r.exact(900, (160, 100)), 80, 50), RED, 3);
    close(at(&r.exact(1100, (160, 100)), 80, 50), BLUE, 3);
}

#[test]
fn the_webcam_and_the_pointer_are_on_top_and_in_time() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 3);
    // The webcam goes from yellow to white after a second and a half.
    let cam = "color=c=0xe0c020:s=160x120:r=15:d=3,drawbox=0:0:160:120:white:fill:enable='gte(t,1.5)'";
    dir.make(&[&["-f", "lavfi", "-i", cam][..], &HD, &["-crf", "4"]].concat(), "camera.mkv");
    std::fs::write(dir.0.join("cursor.jsonl"), "{\"t\":0,\"x\":0.25,\"y\":0.25}\n{\"t\":2000,\"x\":0.75,\"y\":0.25}\n").unwrap();
    let mut p = project(&dir, "screen.mkv");
    (p.clips[0].camera, p.clips[0].cursor) = (true, true);
    p.camera = CameraLook { x: 0.5, y: 0.7, size: 0.4, margin: 0.0, shadow: 0.0, ..Default::default() };
    p.cursor = CursorLook { style: "dot".into(), size: 2.0, ..Default::default() };
    let mut r = Renderer::new(&p);
    let one = r.exact(1000, (320, 200));
    close(at(&one, 160, 140), [0xe0, 0xc0, 0x20], 4);
    // Round: outside the circle is the recording.
    close(at(&one, 124, 104), BLUE, 3);
    close(at(&one, 80, 50), [240, 240, 240], 24);
    let two = r.exact(2500, (320, 200));
    close(at(&two, 160, 140), [255; 3], 3);
    close(at(&two, 80, 50), RED, 3);
    close(at(&two, 240, 50), [240, 240, 240], 24);
    p.cursor.show = false;
    p.camera.show = false;
    r.set(&p);
    let bare = r.exact(2500, (320, 200));
    close(at(&bare, 240, 50), GREEN, 3);
    close(at(&bare, 160 - 10, 140), BLUE, 3);
}

#[test]
fn a_pointer_that_was_hidden_is_not_drawn() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 3);
    // Something is typed from the first second to the second one.
    let log = "{\"t\":0,\"x\":0.25,\"y\":0.25}\n{\"t\":0,\"shape\":\"text\"}\n{\"t\":1000,\"shape\":\"none\"}\n{\"t\":2000,\"shape\":\"text\"}\n";
    std::fs::write(dir.0.join("cursor.jsonl"), log).unwrap();
    let mut p = project(&dir, "screen.mkv");
    p.clips[0].cursor = true;
    for style in ["system", "dot", "ring", "dark"] {
        let mut draw = |show: bool| {
            p.cursor = CursorLook { style: style.into(), size: 2.0, show, ..Default::default() };
            let mut r = Renderer::new(&p);
            [500, 1500, 2500].map(|ms| r.exact(ms, (320, 200)))
        };
        let (with, without) = (draw(true), draw(false));
        let seen = [0, 1, 2].map(|i| with[i].data() != without[i].data());
        assert_eq!(seen, [true, false, true], "{style}");
    }
}

#[test]
fn a_moving_zoom_is_blurred_and_nothing_else() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let src = "color=c=0x202020:s=640x400:r=30:d=4,drawgrid=w=16:h=16:t=6:c=0xe0e0e0";
    dir.make(&[&["-f", "lavfi", "-i", src][..], &HD, &["-crf", "2"]].concat(), "screen.mkv");
    let mut p = project(&dir, "screen.mkv");
    (p.frame.pad, p.frame.radius, p.frame.shadow) = ([0.1; 4], 0.05, 0.5);
    p.annots = vec![Annot { clip: 1, at: 0, len: 4000, kind: AnnotKind::Text, x: 0.4, y: 0.4, w: 0.3, h: 0.1, text: "Hola".into(), size: 0.1, color: "#ff2020ff".into(), ..Default::default() }];
    p.zooms = vec![Zoom { clip: 1, at: 500, len: 3000, scale: 2.0, x: 0.8, y: 0.3, ..Default::default() }];
    let draw = |blur: f32, t: u64| Renderer::new(&Project { blur, ..p.clone() }).exact(t, (640, 400));
    // At rest and once it is there, to the last bit.
    for t in [200, 2000, 3700] {
        assert!(draw(1.0, t).data() == draw(0.0, t).data(), "{t}");
    }
    // The lines of the grid, on their way to the side, melt.
    let rough = |pm: &Pixmap| {
        let row: Vec<i32> = (70..210).map(|x| i32::from(at(pm, x, 208)[2])).collect();
        row.windows(2).map(|w| (w[0] - w[1]).abs()).sum::<i32>()
    };
    let (sharp, some, all) = (draw(0.0, 800), draw(0.4, 800), draw(1.0, 800));
    assert!(rough(&some) < rough(&sharp) && rough(&all) * 10 < rough(&sharp) * 7, "{} {} {}", rough(&sharp), rough(&some), rough(&all));
    // As light as it was.
    let light = |pm: &Pixmap| pm.pixels().iter().map(|p| u64::from(p.green())).sum::<u64>() as f64;
    assert!((light(&all) / light(&sharp) - 1.0).abs() < 0.02);
    // The background does not move, so it does not change.
    assert_eq!((at(&all, 636, 4), at(&sharp, 636, 4)), ([16, 32, 48], [16, 32, 48]));
}

#[test]
fn the_blur_of_the_editor_is_the_one_of_the_file() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 2);
    for layout in ["", layout::FILL] {
        let mut p = project(&dir, "screen.mkv");
        p.blur = 1.0;
        p.export = ExportOpts { quality: 1.0, ..Default::default() };
        p.zooms = vec![Zoom { clip: 1, at: 200, len: 1700, scale: 3.0, x: 0.5, y: 0.5, ..Default::default() }];
        if layout == layout::FILL {
            super::super::formats::choose(&mut p, "square");
            p.frame.layout = layout.into();
        }
        let out = dir.0.join("out.mp4");
        export(&p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        let file = util::command("ffmpeg").args(["-v", "error", "-ss", "0.5", "-i"]).arg(&out).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"]).output().unwrap().stdout;
        let far = |p: &Project| {
            let seen = Renderer::new(p).exact(500, (4000, 4000));
            assert_eq!(file.len(), seen.data().len());
            file.iter().zip(seen.data()).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() as f64 / file.len() as f64
        };
        assert!(far(&p) < 2.0, "{layout}: {}", far(&p));
    }
}

#[test]
fn the_clicks_are_seen_without_the_pointer() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 3);
    // It clicks on the red one and goes away.
    let log = "{\"t\":0,\"x\":0.25,\"y\":0.25}\n{\"t\":1000,\"down\":1}\n{\"t\":1050,\"up\":1}\n{\"t\":1100,\"x\":0.25,\"y\":0.25}\n{\"t\":1140,\"x\":0.75,\"y\":0.75}\n";
    std::fs::write(dir.0.join("cursor.jsonl"), log).unwrap();
    let mut p = project(&dir, "screen.mkv");
    p.clips[0].cursor = true;
    p.cursor = CursorLook { style: "dot".into(), size: 1.0, smooth: 0.0, click_opacity: 1.0, click_color: "#ffffff".into(), click_ms: 600, ..Default::default() };
    let draw = |set: &dyn Fn(&mut CursorLook), t: u64| {
        let mut p = p.clone();
        set(&mut p.cursor);
        Renderer::new(&p).exact(t, (320, 200))
    };
    let bare = draw(&|c| (c.show, c.click) = (false, "none".into()), 1300);
    // As before there was a choice: they went with the pointer.
    assert!(draw(&|c| c.show = false, 1300).data() == bare.data());
    for kind in clicks::KINDS {
        let only = draw(&|c| (c.show, c.clicks, c.click) = (false, Some(true), kind.into()), 1300);
        let changed = |x0: u32, y0: u32| (0..60).flat_map(|y| (0..60).map(move |x| (x0 + x, y0 + y))).filter(|(x, y)| at(&only, *x, *y).iter().zip(at(&bare, *x, *y)).any(|(a, b)| a.abs_diff(b) > 40)).count();
        assert!(changed(50, 20) > 30, "{kind}: nothing where it was clicked");
        // The pointer is in the grey one now, and it is not seen there.
        close(at(&only, 240, 150), at(&bare, 240, 150), if kind == "spotlight" { 80 } else { 0 });
        // Before and after the click there is nothing at all.
        for t in [900, 1700] {
            assert!(draw(&|c| (c.show, c.clicks, c.click) = (false, Some(true), kind.into()), t).data() == draw(&|c| (c.show, c.clicks) = (false, Some(false)), t).data(), "{kind} {t}");
        }
    }
    // And the pointer without them.
    let alone = draw(&|c| c.clicks = Some(false), 1300);
    assert!(alone.data() == draw(&|c| c.click = "none".into(), 1300).data() && alone.data() != bare.data());
}

#[test]
fn the_pointer_can_be_an_arrow_all_the_time() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 2);
    let mut p = project(&dir, "screen.mkv");
    p.clips[0].cursor = true;
    p.cursor = CursorLook { style: "dark".into(), size: 2.0, ..Default::default() };
    let mut draw = |shape: &str, fixed: bool| {
        std::fs::write(dir.0.join("cursor.jsonl"), format!("{{\"t\":0,\"x\":0.5,\"y\":0.5}}\n{{\"t\":10,\"shape\":\"{shape}\"}}\n")).unwrap();
        p.cursor.fixed = fixed;
        Renderer::new(&p).exact(1000, (320, 200))
    };
    let arrow = draw("default", false);
    for shape in ["pointer", "text", "ew-resize"] {
        assert!(draw(shape, false).data() != arrow.data(), "{shape}");
        assert!(draw(shape, true).data() == arrow.data(), "{shape}");
    }
}

/// A grid behind, a plain webcam in front, the halo on.
fn haloed(dir: &Dir) -> Project {
    let src = "color=c=0x202020:s=640x400:r=30:d=1,drawgrid=w=16:h=16:t=6:c=0xe0e0e0";
    dir.make(&[&["-f", "lavfi", "-i", src][..], &HD, &["-crf", "2"]].concat(), "screen.mkv");
    dir.make(&[&["-f", "lavfi", "-i", "color=c=0x808080:s=320x240:r=30:d=1"][..], &HD, &["-crf", "2"]].concat(), "camera.mkv");
    let mut p = project(dir, "screen.mkv");
    p.clips[0].camera = true;
    p.camera = CameraLook { x: 0.5, y: 0.5, size: 0.4, halo: true, halo_width: 0.1, ..Default::default() };
    p
}

#[test]
fn the_halo_goes_with_the_webcam_and_only_with_it() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let p = haloed(&dir);
    let draw = |f: &dyn Fn(&mut Project)| {
        let mut p = p.clone();
        f(&mut p);
        Renderer::new(&p).exact(500, (640, 400))
    };
    let (on, off) = (draw(&|_| {}), draw(&|p| p.camera.halo = false));
    // Black and white, one next to the other, are one gray up against it.
    let range = |pm: &Pixmap, x: std::ops::Range<u32>| {
        let all: Vec<u8> = x.map(|x| at(pm, x, 200)[0]).collect();
        all.iter().max().unwrap() - all.iter().min().unwrap()
    };
    assert!(range(&off, 222..238) > 60 && range(&on, 222..238) < 45, "{} {}", range(&off, 222..238), range(&on, 222..238));
    // Farther than its width, and in the middle of the webcam, it is as it was.
    assert_eq!(at(&on, 20, 200), at(&off, 20, 200));
    assert_eq!(at(&on, 320, 200), at(&off, 320, 200));
    // Without the webcam there is none.
    let hidden = |on: bool| draw(&move |p| (p.camera.show, p.camera.halo) = (false, on));
    assert_eq!(hidden(true).data(), hidden(false).data());
}

#[test]
fn a_webcam_next_to_the_screen_has_no_halo() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let mut p = haloed(&dir);
    super::super::formats::choose(&mut p, "reels");
    let mut draw = |layout: &str, halo: bool| {
        (p.frame.layout, p.camera.halo) = (layout.into(), halo);
        Renderer::new(&p).exact(500, (270, 480))
    };
    assert!(draw(layout::FIT, true).data() != draw(layout::FIT, false).data());
    assert!(draw(layout::STACK, true).data() == draw(layout::STACK, false).data());
}

/// Its edges are on any part of a pixel while it changes, at any size.
#[test]
fn the_webcam_changes_with_the_zoom_without_a_jump() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let mut p = haloed(&dir);
    dir.make(&[&["-f", "lavfi", "-i", "color=c=black:s=640x400:r=30:d=1"][..], &HD, &["-crf", "2"]].concat(), "screen.mkv");
    dir.make(&[&["-f", "lavfi", "-i", "color=c=white:s=320x240:r=30:d=1"][..], &HD, &["-crf", "2"]].concat(), "camera.mkv");
    p.zooms = vec![Zoom { clip: p.clips[0].id, at: 0, len: 1000, scale: 2.0, x: 0.5, y: 0.5, ..Default::default() }];
    (p.camera.halo, p.camera.shadow, p.camera.x, p.camera.y) = (false, 0.0, 0.9, 0.2);
    for (react, mirror) in [("shrink", false), ("grow", true)] {
        (p.camera.react, p.camera.react_by, p.camera.mirror) = (react.into(), 0.35, mirror);
        let mut r = Renderer::new(&p);
        // How wide it is, on the row of its middle, to the part of a pixel.
        let wide: Vec<f64> = (0..60).map(|i| r.exact(i * 8, (640, 400)).pixels().iter().map(|c| f64::from(c.red()) / 255.0).sum::<f64>()).map(|area| (area * 4.0 / std::f64::consts::PI).sqrt()).collect();
        let step: Vec<f64> = wide.windows(2).map(|w| w[1] - w[0]).collect();
        let way = if react == "shrink" { -1.0 } else { 1.0 };
        assert!((wide[59] / wide[0] - 1.0 - 0.35 * way).abs() < 0.02, "{react} {} {}", wide[0], wide[59]);
        assert!(step.iter().all(|s| s * way > -0.02), "{react}: it goes back {step:?}");
        assert!(step.windows(2).all(|s| (s[1] - s[0]).abs() < 0.4), "{react}: it jumps {step:?}");
    }
}

#[test]
fn a_moment_of_the_webcam_is_all_of_the_frame_or_none_of_it() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let mut p = haloed(&dir);
    let draw = |p: &Project, how: Option<MomentKind>, size: (u32, u32)| {
        let mut p = p.clone();
        // All of the clip: it is on its cuts, so it does not come or go.
        p.moments.extend(how.map(|how| Moment { clip: p.clips[0].id, at: 0, len: 1000, how }));
        Renderer::new(&p).exact(500, size)
    };
    let hidden = |p: &Project| {
        let mut p = p.clone();
        p.camera.show = false;
        p
    };
    let full = draw(&p, Some(MomentKind::Full), (640, 400));
    assert!(full.pixels().iter().all(|c| c.red().abs_diff(0x80) < 4), "all of it is the webcam, to the edges");
    assert!(draw(&p, Some(MomentKind::Hidden), (640, 400)).data() == draw(&hidden(&p), None, (640, 400)).data());
    // Stacked, it leaves its place to the screen, and full is where it was.
    super::super::formats::choose(&mut p, "reels");
    assert_eq!(p.frame.layout, layout::STACK);
    let usual = draw(&p, None, (270, 480));
    assert!(draw(&p, Some(MomentKind::Full), (270, 480)).data() == usual.data());
    let out = draw(&p, Some(MomentKind::Hidden), (270, 480));
    assert!(out.data() == draw(&hidden(&p), None, (270, 480)).data() && out.data() != usual.data());
}

#[test]
fn the_halo_of_the_editor_is_the_one_of_the_file() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let mut p = haloed(&dir);
    p.export = ExportOpts { quality: 1.0, ..Default::default() };
    for shape in ["circle", "rounded"] {
        p.camera.shape = shape.into();
        let out = dir.0.join("out.mp4");
        export(&p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        let file = util::command("ffmpeg").args(["-v", "error", "-ss", "0.5", "-i"]).arg(&out).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"]).output().unwrap().stdout;
        let seen = Renderer::new(&p).exact(500, (640, 400));
        assert_eq!(file.len(), seen.data().len());
        let far: u64 = file.iter().zip(seen.data()).map(|(a, b)| a.abs_diff(*b) as u64).sum();
        let mean = far as f64 / file.len() as f64;
        assert!(mean < 2.5, "{shape}: {mean}");
    }
}

#[test]
fn scrubbing_answers_at_once_and_settles() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let src = "gradients=s=640x400:r=30:d=6:c0=black:c1=white:speed=0.05";
    dir.make(&[&["-f", "lavfi", "-i", src][..], &HD, &["-crf", "8", "-g", "300"]].concat(), "screen.mkv");
    let p = project(&dir, "screen.mkv");
    let mut r = Renderer::new(&p);
    r.frame(0, (320, 200));
    // The small copy gets made behind.
    let copy = |ext: &str| std::fs::read_dir(dir.0.join("thumbs")).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == ext));
    for _ in 0..200 {
        if copy("idx") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(copy("idx") && copy("mjpg"));
    // Far from everything it has: soft first, the real one soon after.
    let soft = r.frame(5000, (320, 200));
    assert!(!r.settled());
    let mut real = None;
    for _ in 0..200 {
        let f = r.frame(5000, (320, 200));
        if r.settled() {
            real = Some(f);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let real = real.expect("it never settled");
    assert_eq!(real.data(), Renderer::new(&p).exact(5000, (320, 200)).data());
    // The copy is the same picture, not another one.
    let off: u64 = soft.data().iter().zip(real.data()).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() / soft.data().len() as u64;
    assert!(off <= 3, "{off}");
}

#[test]
fn the_preview_can_be_lighter_or_sharper() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    dir.make(&[&["-f", "lavfi", "-i", "gradients=s=2400x1500:r=10:d=1:c0=black:c1=white"][..], &HD, &["-crf", "8", "-preset", "ultrafast"]].concat(), "screen.mkv");
    let p = project(&dir, "screen.mkv");
    let mut r = Renderer::new(&p);
    let whole = r.exact(500, (480, 300));
    r.set_quality(Quality::Light);
    let light = r.exact(500, (480, 300));
    let off = light.data().iter().zip(whole.data()).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(off <= Some(6) && r.source(&dir.0.join("screen.mkv"), "").unwrap().at(500.0, true).0.w == 1200, "{off:?}");
    // How wide its small copy is.
    let copy = || {
        let all = std::fs::read_dir(dir.0.join("thumbs")).into_iter().flatten().flatten().map(|e| e.path());
        all.filter(|f| f.extension().is_some_and(|x| x == "mjpg")).filter_map(|f| probe::probe(&f).ok()).map(|v| v.width).max()
    };
    for (q, wide) in [(Quality::Normal, 960), (Quality::Sharp, 1920)] {
        r.set_quality(q);
        r.frame(500, (480, 300));
        assert!(until(|| copy() == Some(wide)), "{q:?}: {:?}", copy());
    }
    assert_eq!(Quality::ALL.map(|q| Quality::of(q.id())), Quality::ALL);
}

#[test]
fn a_long_recording_answers_from_its_key_frames() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    // A key frame a second, brighter by the second.
    let src = "nullsrc=s=64x40:r=4:d=250,geq=lum='20+T*0.8':cb=128:cr=128";
    dir.make(&[&["-f", "lavfi", "-i", src][..], &HD, &["-crf", "4", "-g", "4"]].concat(), "screen.mkv");
    let p = project(&dir, "screen.mkv");
    let mut r = Renderer::new(&p);
    r.frame(0, (64, 40));
    let made = || std::fs::read_dir(dir.0.join("thumbs")).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "idx"));
    for _ in 0..200 {
        if made() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    for t in [40_000, 240_500, 121_000] {
        let soft = at(&r.frame(t, (64, 40)), 32, 20);
        assert!(!r.settled());
        close(at(&Renderer::new(&p).exact(t, (64, 40)), 32, 20), soft, 4);
    }
}

/// The grey of every frame of a video and its sound, 48 kHz mono.
fn played(file: &Path) -> (Vec<u8>, Vec<f32>) {
    let run = |args: &[&str]| util::command("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"]).arg(file).args(args).arg("-").output().unwrap().stdout;
    let grey = run(&["-an", "-vf", "scale=1:1:flags=area,format=gray", "-f", "rawvideo"]);
    let sound = run(&["-vn", "-ac", "1", "-ar", "48000", "-f", "f32le"]);
    (grey, sound.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect())
}

/// When things start to be over `min`, in s.
fn starts(v: impl Iterator<Item = f32>, rate: f64, min: f32) -> Vec<f64> {
    let mut out: Vec<f64> = vec![];
    let mut last = f64::MIN;
    for (i, x) in v.enumerate() {
        let t = i as f64 / rate;
        if x > min {
            if t - last > 0.15 {
                out.push(t);
            }
            last = t;
        }
    }
    out
}

/// A flash and a beep at 1 s and 3 s, on both tracks.
fn flashes(dir: &Dir) {
    let beep = "aevalsrc='if(between(mod(t,2),1,1.1),0.5*sin(2*PI*1000*t),0)':s=48000:d=4";
    let flash = "color=c=black:s=320x200:r=30:d=4,drawbox=0:0:320:200:white:fill:enable='between(mod(t,2),0.999,1.099)'";
    dir.make(
        &[&["-f", "lavfi", "-i", flash, "-f", "lavfi", "-i", beep, "-map", "0:v", "-map", "1:a", "-map", "1:a", "-c:a", "libopus"][..], &HD, &["-crf", "8"]].concat(),
        "screen.mkv",
    );
}

#[test]
fn an_export_plays_what_the_timeline_says_in_step() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    flashes(&dir);
    let mut p = project(&dir, "screen.mkv");
    assert_eq!((p.clips[0].system, p.clips[0].mic), (Some(0), None));
    p.clips[0].mic = Some(1);
    let piece = |from, to, speed| Piece { clip: 1, from, to, speed, mic_volume: 0.5, ..Default::default() };
    // The end first, twice as fast; the beginning at a half; a bit as it is.
    p.timeline = vec![piece(2000, 4000, 2.0), piece(500, 1500, 0.5), piece(2800, 3300, 1.0)];
    p.export = ExportOpts { width: 320, height: 200, fps: 30.0, ..Default::default() };
    let out = dir.0.join("out.mp4");
    let said = std::cell::RefCell::new(vec![]);
    export(&p, &out, &|v| said.borrow_mut().push(v), &AtomicBool::new(false)).unwrap();
    let said = said.into_inner();
    assert!(said.windows(2).all(|w| w[0] <= w[1]) && said.last() == Some(&1.0));

    let c = probe(&out).unwrap();
    assert_eq!((c.width, c.height, c.fps), (320, 200, 30.0));
    assert!(c.len.abs_diff(3500) <= 34, "{}", c.len);
    let (grey, sound) = played(&out);
    assert_eq!(grey.len(), 105);
    assert!((sound.len() as f64 / 48_000.0 - 3.5).abs() < 0.05, "{}", sound.len());
    // 500 ms into the first, 1000 into the second, 200 into the third.
    let want = [0.5, 2.0, 3.2];
    let seen = starts(grey.iter().map(|g| *g as f32), 30.0, 120.0);
    let heard = starts(sound.iter().map(|s| s.abs()), 48_000.0, 0.15);
    assert_eq!((seen.len(), heard.len()), (3, 3), "{seen:?} {heard:?}");
    for ((s, h), w) in seen.iter().zip(&heard).zip(want) {
        assert!((s - w).abs() < 0.04, "seen at {s}, not {w}");
        assert!((h - w).abs() < 0.04, "heard at {h}, not {w}");
    }
    // Faster, not higher: the beep still crosses zero 1000 times a second.
    let beep = &sound[(0.505 * 48_000.0) as usize..(0.535 * 48_000.0) as usize];
    let ups = beep.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64 / 0.03;
    assert!((ups - 1000.0).abs() < 80.0, "{ups} Hz");
}

/// With everything there is on it, in the middle of all of it.
#[test]
fn a_held_picture_is_the_video_stopped() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    dir.make(&[&["-f", "lavfi", "-i", "testsrc2=s=320x200:r=30:d=4"][..], &HD, &["-crf", "8"]].concat(), "screen.mkv");
    std::fs::write(dir.0.join("cursor.jsonl"), "{\"t\":0,\"x\":0.2,\"y\":0.2}\n{\"t\":1900,\"x\":0.4,\"y\":0.5}\n{\"t\":1950,\"x\":0.4,\"y\":0.5,\"down\":1}\n{\"t\":2300,\"x\":0.8,\"y\":0.6}\n").unwrap();
    let mut p = project(&dir, "screen.mkv");
    p.clips[0].cursor = true;
    p.cursor = CursorLook { style: "dot".into(), size: 2.0, click: "ripple".into(), ..Default::default() };
    // The zoom is on its way in.
    p.zooms = vec![Zoom { clip: 1, at: 1600, len: 2000, scale: 2.0, x: 0.3, y: 0.6, ..Default::default() }];
    p.annots = vec![
        Annot { clip: 1, at: 1000, len: 1500, kind: AnnotKind::Text, x: 0.2, y: 0.5, w: 0.5, size: 0.1, text: "Hola".into(), ..Default::default() },
        Annot { clip: 1, at: 1000, len: 1500, kind: AnnotKind::Blur, x: 0.5, y: 0.1, w: 0.4, h: 0.3, strength: 0.6, ..Default::default() },
    ];
    p.captions.on = true;
    p.captions.lines = vec![Line { clip: 1, at: 1500, len: 1500, text: "una línea".into(), ..Default::default() }];
    let mut q = p.clone();
    assert_eq!(crate::studio::cut::freeze(&mut q, 2000.0, 1500), Some(1));
    let (mut was, mut now) = (Renderer::new(&p), Renderer::new(&q));
    let mut same = |t: u64, of: u64| {
        let (a, b) = (was.exact(of, (320, 200)), now.exact(t, (320, 200)));
        let off = a.data().iter().zip(b.data()).filter(|(a, b)| a.abs_diff(**b) > 1).count();
        assert_eq!(off, 0, "{t} is not {of}");
        b
    };
    for (t, of) in [(0, 0), (1900, 1900), (2000, 2000), (2700, 2000), (3499, 2000), (3500, 2000), (3700, 2200), (4500, 3000)] {
        same(t, of);
    }
    // A zoom of its own starts from where the other one left it.
    let id = q.timeline[1].clip;
    q.zooms.push(Zoom { clip: id, at: q.timeline[1].from + 200, len: 1100, scale: 3.0, x: 0.8, y: 0.2, ..Default::default() });
    now.set(&q);
    let mut card = |t: u64| now.placed(t).unwrap();
    let rest = card(2100);
    assert!(card(2700)[2] > rest[2] * 1.3 && rest[2] > 1.05, "{rest:?}");
    assert_eq!((card(1999)[2] - rest[2]).abs() < 0.02, true);
    assert_eq!(card(3450), rest);
}

#[test]
fn what_is_held_is_silent_and_the_rest_stays_in_step() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    flashes(&dir);
    let mut p = project(&dir, "screen.mkv");
    p.export = ExportOpts { width: 320, height: 200, fps: 30.0, ..Default::default() };
    // In the middle of the flash and of the beep.
    crate::studio::cut::freeze(&mut p, 1050.0, 1500).unwrap();
    let out = dir.0.join("out.mp4");
    export(&p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
    let (grey, sound) = played(&out);
    assert_eq!(grey.len(), 165);
    assert!(grey[32..75].iter().all(|g| *g > 200), "it stays: {grey:?}");
    let loud = |a: f64, b: f64| sound[(a * 48_000.0) as usize..(b * 48_000.0) as usize].iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(loud(1.01, 1.04) > 0.3 && loud(1.10, 2.5) < 0.02, "{} {}", loud(1.01, 1.04), loud(1.10, 2.5));
    let (seen, heard) = (starts(grey.iter().map(|g| *g as f32), 30.0, 120.0), starts(sound.iter().map(|s| s.abs()), 48_000.0, 0.15));
    assert!((seen.last().unwrap() - 4.5).abs() < 0.04 && (heard.last().unwrap() - 4.5).abs() < 0.04, "{seen:?} {heard:?}");
}

#[test]
fn volumes_and_added_sounds() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    flashes(&dir);
    dir.make(&["-f", "lavfi", "-i", "sine=f=500:r=44100:d=2,volume=4"], "song.wav");
    let mut p = project(&dir, "screen.mkv");
    let all = |p: &Project, from: u64| {
        let mut m = sound::Mixer::new(p, from);
        let (mut v, mut buf) = (vec![], vec![0f32; 7000]);
        loop {
            let n = m.read(&mut buf);
            if n == 0 {
                break v;
            }
            v.extend(buf[..n].iter().step_by(2).copied());
        }
    };
    let loud = |v: &[f32], a: f64, b: f64| v[(a * 48_000.0) as usize..(b * 48_000.0) as usize].iter().fold(0f32, |m, v| m.max(v.abs()));
    let v = all(&p, 0);
    assert_eq!(v.len(), length(&p) as usize * 48);
    assert!((loud(&v, 1.02, 1.08) - 0.5).abs() < 0.06 && loud(&v, 0.0, 0.95) < 0.01);
    // From the middle on it is the same, sooner.
    let late = all(&p, 2500);
    assert!(loud(&late, 0.52, 0.58) > 0.4 && loud(&late, 0.0, 0.45) < 0.01);
    p.timeline[0].system_volume = 0.0;
    assert!(!sound::Mixer::new(&p, 0).sounds());
    p.sounds = vec![Sound { file: dir.0.join("song.wav").to_string_lossy().into_owned(), at: 1500, from: 500, to: 1500, volume: 0.6 }];
    let v = all(&p, 0);
    assert!(loud(&v, 0.0, 1.49) < 0.01 && loud(&v, 1.6, 2.4) > 0.2 && loud(&v, 2.51, 3.9) < 0.01);
}

#[test]
fn a_gif_has_its_frames_and_says_if_it_repeats() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 2);
    let mut p = project(&dir, "screen.mkv");
    p.export = ExportOpts { format: "gif".into(), width: 160, fps: 10.0, ..Default::default() };
    let go = |p: &Project, name: &str| {
        let out = dir.0.join(name);
        export(p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        std::fs::read(&out).unwrap()
    };
    let gif = go(&p, "a.gif");
    let loops = |b: &[u8]| b.windows(11).any(|w| w == b"NETSCAPE2.0");
    assert!(gif.starts_with(b"GIF89a") && loops(&gif));
    let c = probe(&dir.0.join("a.gif")).unwrap();
    assert_eq!((c.width, c.height), (160, 100));
    let mut q = project(&dir, "a.gif");
    q.clips[0].fps = 10.0;
    let f = Renderer::new(&q).exact(300, (160, 100));
    close(at(&f, 10, 10), RED, 8);
    close(at(&f, 150, 90), GREY, 8);
    p.export.gif_loop = false;
    assert!(!loops(&go(&p, "b.gif")));
    p.export.gif_small = true;
    go(&p, "c.gif");
    assert_eq!(probe(&dir.0.join("c.gif")).unwrap().width, 104);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 4, "something was left behind");
}

#[test]
fn giving_up_or_failing_leaves_nothing() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    quarters(&dir, 2);
    let p = project(&dir, "screen.mkv");
    let out = dir.0.join("out.mp4");
    assert!(export(&p, &out, &|_| {}, &AtomicBool::new(true)).is_err());
    // In the middle of it.
    let stop = AtomicBool::new(false);
    assert!(export(&p, &out, &|v| stop.store(v > 0.1, Ordering::Relaxed), &stop).is_err());
    let mut gone = p.clone();
    gone.clips[0].file = "other.mkv".into();
    assert!(export(&gone, &out, &|_| {}, &AtomicBool::new(false)).unwrap_err().contains("other.mkv"));
    assert!(export(&Project::default(), &out, &|_| {}, &AtomicBool::new(false)).is_err());
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    // The editor still gets something to show.
    let f = Renderer::new(&gone).frame(0, (320, 200));
    assert_eq!((f.width(), f.height()), (320, 200));
    assert_eq!(Renderer::new(&Project::default()).frame(0, (192, 108)).width(), 192);
}

/// The processes started by `pid` that are still there, and their state.
fn children(pid: u32) -> Vec<(u32, char)> {
    let mut out = vec![];
    for e in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(one) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
        // After the name, that can have anything in it.
        let Some((_, rest)) = stat.rsplit_once(')') else { continue };
        let mut words = rest.split_whitespace();
        let (state, parent) = (words.next().unwrap_or("?"), words.next().unwrap_or("0"));
        if parent == pid.to_string() {
            out.push((one, state.chars().next().unwrap_or('?')));
        }
    }
    out
}

fn until(what: impl FnMut() -> bool) -> bool {
    let mut what = what;
    (0..2400).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(25));
        what()
    })
}

/// Run by the next test in a process of its own, that it kills.
#[test]
#[ignore = "only from the_kernel_ends_what_we_leave"]
fn exports_and_scrubs_until_killed() {
    let Some(dir) = std::env::var_os("NOSBAR_REC_VICTIM").map(PathBuf::from) else { return };
    // The folder is the other test's to remove.
    let mut p = project(&std::mem::ManuallyDrop::new(Dir(dir.clone())), "screen.mkv");
    p.timeline = (0..200).map(|_| Piece { clip: 1, from: 0, to: 4000, speed: 0.25, ..Default::default() }).collect();
    let us = std::process::id();
    // Given up half way: nothing is left, not even a zombie.
    let stop = AtomicBool::new(false);
    let ended = export(&p, &dir.join("stopped.mp4"), &|v| if v > 0.0 { stop.store(true, Ordering::Relaxed) }, &stop);
    assert_eq!(ended, Err("stopped".into()));
    assert!(until(|| children(us).is_empty()), "after the export: {:?}", children(us));
    // Scrubbed and closed.
    let mut r = Renderer::new(&p);
    for t in 0..60 {
        r.frame(t * 9000 % 700_000, (320, 200));
    }
    drop(r);
    let half = std::fs::read_dir(dir.join("thumbs")).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().contains(".part"));
    assert!(!half, "half a copy is still there");
    assert!(until(|| children(us).is_empty()), "after the editor: {:?}", children(us));
    std::fs::write(dir.join("clean"), "").unwrap();
    // One that would never notice, asked for by a thread that is gone.
    let sleeper = std::thread::spawn(|| {
        let mut cmd = child::command("sleep");
        cmd.arg("90");
        child::spawn(cmd).unwrap()
    });
    let mut sleeper = sleeper.join().unwrap();
    let q = p.clone();
    let out = dir.join("killed.mp4");
    let writing = std::sync::Arc::new(AtomicBool::new(false));
    let told = writing.clone();
    std::thread::spawn(move || export(&q, &out, &|v| told.store(v > 0.0, Ordering::Relaxed), &AtomicBool::new(false)));
    let mut r = Renderer::new(&p);
    let mut busy = false;
    for t in 0.. {
        r.frame(t * 9000 % 700_000, (320, 200));
        std::thread::sleep(std::time::Duration::from_millis(30));
        if !busy && t >= 30 && writing.load(Ordering::Relaxed) {
            busy = true;
            assert!(sleeper.try_wait().unwrap().is_none(), "it went with the thread that asked for it");
            std::fs::write(dir.join("busy"), "").unwrap();
        }
    }
}

#[test]
fn the_kernel_ends_what_we_leave() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    flashes(&dir);
    let me = std::env::current_exe().unwrap();
    let name = module_path!().split_once("::").unwrap().1;
    let mut victim = util::command(me)
        .args(["--ignored", "--exact", &format!("{name}::exports_and_scrubs_until_killed"), "--nocapture"])
        .env("NOSBAR_REC_VICTIM", &dir.0)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let half = || std::fs::read_dir(&dir.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part"));
    // The sleeping one, the encoder and what they read from.
    let mut had = vec![];
    let busy = until(|| {
        had = children(victim.id());
        victim.try_wait().is_ok_and(|s| s.is_some()) || dir.0.join("busy").exists() && half() && had.len() >= 3
    });
    victim.kill().unwrap();
    victim.wait().unwrap();
    assert!(busy && dir.0.join("clean").exists() && dir.0.join("busy").exists(), "it did not get there");
    assert!(had.len() >= 3, "{had:?}");
    let left = || had.iter().filter(|(pid, _)| std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))).count();
    assert!(until(|| left() == 0), "{} of {} are still there", left(), had.len());
    // Nor any that came after they were counted.
    let ours = dir.0.to_string_lossy().into_owned();
    let with_ours = |e: std::fs::DirEntry| std::fs::read(e.path().join("cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).contains(&ours));
    assert!(until(|| !std::fs::read_dir("/proc").unwrap().flatten().any(with_ours)), "one with {ours} is still there");
    // What it was writing goes away the next time.
    assert!(half());
    let _ = export(&project(&dir, "screen.mkv"), &dir.0.join("killed.mp4"), &|_| (), &AtomicBool::new(false));
    assert!(!half() && dir.0.join("killed.mp4").exists());
}

/// A white square from second 0.93 to 1.53 of a black video of 3 s.
fn secret(dir: &Dir) {
    let src = "color=c=black:s=320x200:r=60:d=3,drawbox=x=100:y=80:w=8:h=8:c=white:t=fill:enable='between(t,0.925,1.525)'";
    dir.make(&[&["-f", "lavfi", "-i", src][..], &HD, &["-crf", "4", "-g", "30"]].concat(), "screen.mkv");
}

/// The brightest pixel of each frame.
fn brightest(file: &Path) -> Vec<u8> {
    let out = util::command("ffmpeg").args(["-v", "error", "-i"]).arg(file).args(["-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap();
    out.stdout.chunks(320 * 200).map(|f| f.iter().copied().max().unwrap_or(0)).collect()
}

#[test]
fn not_one_frame_of_what_is_blurred_gets_out() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    secret(&dir);
    let mut p = project(&dir, "screen.mkv");
    // To the frame: from the first picture it is in to the last.
    let blur = Annot { clip: 1, at: 933, len: 600, kind: AnnotKind::Blur, x: 0.2, y: 0.3, w: 0.4, h: 0.4, strength: 1.0, ..Default::default() };
    let piece = |from, to, speed| Piece { clip: 1, from, to, speed, ..Default::default() };
    let out = dir.0.join("out.mp4");
    let go = |p: &Project| {
        export(p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        brightest(&out)
    };
    p.export = ExportOpts { width: 320, height: 200, fps: 24.0, quality: 1.0, ..Default::default() };
    assert!(go(&p).iter().any(|v| *v > 200), "there is nothing to hide");
    // Cut in the middle of it and out of order, and much faster. Fewer frames
    // than the recording: the nearest one is not the one of before.
    p.annots = vec![blur.clone()];
    for (line, fps) in [(vec![piece(0, 3000, 1.0)], 24.0), (vec![piece(1200, 3000, 1.0), piece(0, 1200, 0.5)], 60.0), (vec![piece(0, 3000, 4.0)], 8.0)] {
        (p.timeline, p.export.fps) = (line, fps);
        let hidden = go(&p);
        let seen: Vec<usize> = (0..hidden.len()).filter(|i| hidden[*i] > 170).collect();
        assert!(seen.is_empty(), "at {fps} fps it is seen in {seen:?} of {}", hidden.len());
    }
    // For all of the video there is no moment without it, with other clips too.
    p.annots = vec![Annot { all: true, clip: 9, at: 0, len: 0, ..blur }];
    assert!(go(&p).iter().all(|v| *v <= 170));
}

#[test]
fn one_thread_and_all_of_them_draw_the_same_halo() {
    let clip = Clip { id: 1, width: 640, height: 400, len: 1000, camera: true, fps: 30.0, ..Default::default() };
    let mut p = Project {
        timeline: vec![Piece { clip: 1, from: 0, to: 1000, ..Default::default() }],
        clips: vec![clip],
        frame: FrameLook { background: "gradient".into(), colors: vec!["#ff2010".into(), "#1020ff".into()], pad: [0.2; 4], ..Default::default() },
        ..Default::default()
    };
    // Across the edge of the recording; big enough for some rows of its own
    // to be all there are; none.
    for (x, y, size, shape, width) in [(0.2, 0.8, 0.3, "circle", 0.08), (0.5, 0.5, 1.0, "rounded", 0.15), (0.9, 0.1, 0.2, "rounded", 0.0)] {
        p.camera = CameraLook { x, y, size, shape: shape.into(), halo: true, halo_width: width, ..Default::default() };
        let plan = Plan::new(&Arc::new(p.clone()), (960, 600), &mut Parts::default()).unwrap();
        let of = |y| Some(Arc::new(planes::Frame::flat(64, 48, y)));
        let pics = Pics { screen: of(200), camera: of(90), matte: None, back: None };
        let shot = plan.shot(500.0);
        let draw = |shared| plan.paint(shot.as_ref(), &pics, shared, None).unwrap();
        let (one, all) = (draw(false), draw(true));
        assert!(one.data() == all.data(), "{shape} {width}");
        assert!(one.pixels().iter().all(|p| p.alpha() == 255));
    }
}

/// `OF=project.nosrec`: what a frame costs, without the decoding, at the size
/// of the editor and at the one of the export, with the halo and without it.
#[test]
#[ignore = "times"]
fn what_the_halo_costs() {
    let Some(dir) = std::env::var_os("OF") else { return };
    let mut p: Project = serde_json::from_str(&std::fs::read_to_string(Path::new(&dir).join(FILE)).unwrap()).unwrap();
    p.camera.show = true;
    for max in [(1280, 800), (1920, 1200), (4096, 4096)] {
        for shape in ["circle", "rounded"] {
            let mut said = vec![];
            // One after the other and again, for both to have the same luck.
            let mut times = [const { Vec::new() }; 3];
            for _ in 0..3 {
                for (i, (on, width)) in [(false, 0.05), (true, 0.05), (true, 0.15)].into_iter().enumerate() {
                    (p.camera.halo, p.camera.halo_width, p.camera.shape) = (on, width, shape.into());
                    let mut r = Renderer::new(&p);
                    r.exact(3000, max);
                    for _ in 0..40 {
                        let t = std::time::Instant::now();
                        std::hint::black_box(r.exact(3000, max));
                        times[i].push(t.elapsed().as_secs_f64() * 1000.0);
                    }
                }
            }
            for t in &mut times {
                t.sort_by(f64::total_cmp);
                said.push(format!("{:.2} ms ({:.2} to {:.2})", t[t.len() / 2], t[t.len() / 20], t[t.len() * 95 / 100]));
            }
            println!("{max:?} {shape}: off {}, on {}, widest {}", said[0], said[1], said[2]);
        }
    }
}

/// The kinds of the tracks of a file and what holds them.
fn inside(file: &Path) -> String {
    let args = ["-v", "error", "-show_entries", "stream=codec_name:format=format_name", "-of", "csv=p=0"];
    let out = util::command("ffprobe").args(args).arg(file).output().unwrap().stdout;
    String::from_utf8_lossy(&out).replace('"', "").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Something that is never still, with a sound.
fn busy(dir: &Dir, secs: u32) -> Project {
    let picture = format!("testsrc2=s=320x200:r=30:d={secs}");
    let sound = format!("sine=f=500:r=48000:d={secs}");
    dir.make(&[&["-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", &sound, "-c:a", "libopus"][..], &HD, &["-crf", "4"]].concat(), "screen.mkv");
    project(dir, "screen.mkv")
}

#[test]
fn a_file_is_what_its_name_says() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let mut p = busy(&dir, 1);
    for (format, codec, what) in [("mp4", "", "h264 aac mov,"), ("mp4", "av1", "av1 aac mov,"), ("mov", "av1", "h264 aac mov,"), ("webm", "", "av1 opus matroska,webm")] {
        (p.export.format, p.export.codec) = (format.into(), codec.into());
        let out = dir.0.join(format!("{format}{codec}.{}", p.export.ext()));
        export(&p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        assert!(inside(&out).starts_with(what), "{format} {codec}: {}", inside(&out));
        let c = probe(&out).unwrap();
        assert_eq!((c.width, c.height, c.len.abs_diff(1000) < 40), (320, 200, true), "{format} {codec}");
    }
}

#[test]
fn a_part_of_it_is_the_same_as_in_all_of_it() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let mut p = busy(&dir, 4);
    // Over a cut, and at two speeds.
    let piece = |from, to, speed| Piece { clip: 1, from, to, speed, ..Default::default() };
    p.timeline = vec![piece(500, 2500, 2.0), piece(1000, 3000, 1.0)];
    p.export = ExportOpts { quality: 1.0, fps: 30.0, ..Default::default() };
    let go = |p: &Project, name: &str| {
        let out = dir.0.join(name);
        export(p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        let raw = util::command("ffmpeg").args(["-loglevel", "error", "-i"]).arg(&out).args(["-an", "-vf", "scale=64:40:flags=area,format=gray", "-f", "rawvideo", "-"]).output().unwrap().stdout;
        (raw, played(&out).1.len())
    };
    let all = go(&p, "all.mp4").0;
    p.export.range = Some([700, 2200]);
    let (part, sound) = go(&p, "part.mp4");
    const ONE: usize = 64 * 40;
    assert_eq!((all.len() / ONE, part.len() / ONE), (90, 45));
    assert!((sound as f64 / 48_000.0 - 1.5).abs() < 0.05);
    let far = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / ONE as f64;
    for (i, f) in part.chunks(ONE).enumerate() {
        // The one it is, and not the ones beside it.
        let at = |n: usize| far(f, &all[n * ONE..(n + 1) * ONE]);
        let (own, next) = (at(21 + i), at(22 + i));
        assert!(own < 1.0 && own < next, "{i}: {own} {next}");
    }
    // Marks that are past the end, or the wrong way around, do not count.
    for odd in [[9_000, 12_000], [2_000, 2_000], [2_000, 1_000]] {
        p.export.range = Some(odd);
        assert_eq!(range(&p, 3000.0), (0.0, 3000.0));
    }
    p.export.range = Some([1_000, 99_000]);
    assert_eq!(range(&p, 3000.0), (1000.0, 3000.0));
}

#[test]
fn what_it_would_take_is_close_to_what_it_takes() {
    if !ready() {
        return;
    }
    let dir = Dir::new();
    let mut p = busy(&dir, 12);
    for (format, codec) in [("mp4", ""), ("mp4", "av1"), ("webm", ""), ("gif", "")] {
        (p.export.format, p.export.codec) = (format.into(), codec.into());
        let out = dir.0.join(format!("{format}{codec}.{}", p.export.ext()));
        let said = weigh(&p, &AtomicBool::new(false)).unwrap() as f64;
        export(&p, &out, &|_| {}, &AtomicBool::new(false)).unwrap();
        let real = std::fs::metadata(&out).unwrap().len() as f64;
        eprintln!("{format} {codec}: {said:.0} for {real:.0}, {:.0} %", (said / real - 1.0) * 100.0);
        assert!((0.75..1.33).contains(&(said / real)), "{format} {codec}: {said} for {real}");
    }
    // Asked to stop, it says so and leaves nothing.
    assert!(weigh(&p, &AtomicBool::new(true)).is_err());
}
