//! The least of GBM, EGL and GLES that `stage` needs: a context without a
//! window on the compositor's own GPU, two pictures as textures and buffers
//! to draw their mix in, that the compositor reads as they are (dma-buf).
//! Loaded with dlopen, so a machine without them only loses the transitions.
//!
//! Only the painter's process comes here, with one thread.

use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use super::shaders::{self, Kind};

type Ptr = *mut c_void;

fn open(file: &CStr) -> Result<Ptr, String> {
    // SAFETY: plain dlopen of a system library, never unloaded.
    let h = unsafe { libc::dlopen(file.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if h.is_null() {
        return Err(format!("no {}", file.to_string_lossy()));
    }
    Ok(h)
}

macro_rules! library {
    ($name:ident, $file:literal, $($f:ident($($a:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct $name { $($f: unsafe extern "C" fn($($a),*) $(-> $r)?,)* }

        impl $name {
            fn load() -> Result<Self, String> {
                let h = open($file)?;
                let find = |name: &str| {
                    let c = CString::new(name).map_err(|e| e.to_string())?;
                    // SAFETY: a handle of dlopen and a NUL-terminated name.
                    let p = unsafe { libc::dlsym(h, c.as_ptr()) };
                    if p.is_null() { Err(format!("no {name}")) } else { Ok(p) }
                };
                // SAFETY: the prototypes are the ones of the headers.
                Ok(Self { $($f: unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn($($a),*) $(-> $r)?>(find(stringify!($f))?) },)* })
            }
        }
    };
}

library!(Gbm, c"libgbm.so.1",
    gbm_create_device(c_int) -> Ptr;
    gbm_bo_create(Ptr, u32, u32, u32, u32) -> Ptr;
    gbm_bo_create_with_modifiers2(Ptr, u32, u32, u32, *const u64, c_uint, u32) -> Ptr;
    gbm_bo_destroy(Ptr);
    gbm_bo_get_modifier(Ptr) -> u64;
    gbm_bo_get_plane_count(Ptr) -> c_int;
    gbm_bo_get_fd_for_plane(Ptr, c_int) -> c_int;
    gbm_bo_get_stride_for_plane(Ptr, c_int) -> u32;
    gbm_bo_get_offset(Ptr, c_int) -> u32;
);

library!(Egl, c"libEGL.so.1",
    eglGetPlatformDisplay(u32, Ptr, *const isize) -> Ptr;
    eglInitialize(Ptr, *mut i32, *mut i32) -> u32;
    eglBindAPI(u32) -> u32;
    eglCreateContext(Ptr, Ptr, Ptr, *const i32) -> Ptr;
    eglMakeCurrent(Ptr, Ptr, Ptr, Ptr) -> u32;
    eglCreateImage(Ptr, Ptr, u32, Ptr, *const isize) -> Ptr;
    eglDestroyImage(Ptr, Ptr) -> u32;
    eglGetProcAddress(*const c_char) -> Ptr;
    eglGetError() -> i32;
);

library!(Gles, c"libGLESv2.so.2",
    glGetString(u32) -> *const u8;
    glCreateShader(u32) -> u32;
    glShaderSource(u32, i32, *const *const c_char, *const i32);
    glCompileShader(u32);
    glGetShaderiv(u32, u32, *mut i32);
    glGetShaderInfoLog(u32, i32, *mut i32, *mut c_char);
    glDeleteShader(u32);
    glCreateProgram() -> u32;
    glAttachShader(u32, u32);
    glLinkProgram(u32);
    glGetProgramiv(u32, u32, *mut i32);
    glUseProgram(u32);
    glDeleteProgram(u32);
    glGetUniformLocation(u32, *const c_char) -> i32;
    glUniform1i(i32, i32);
    glUniform1f(i32, f32);
    glUniform2f(i32, f32, f32);
    glGenTextures(i32, *mut u32);
    glDeleteTextures(i32, *const u32);
    glActiveTexture(u32);
    glBindTexture(u32, u32);
    glTexParameteri(u32, u32, i32);
    glTexImage2D(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
    glTexSubImage2D(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
    glGenFramebuffers(i32, *mut u32);
    glDeleteFramebuffers(i32, *const u32);
    glBindFramebuffer(u32, u32);
    glFramebufferTexture2D(u32, u32, u32, u32, i32);
    glFramebufferRenderbuffer(u32, u32, u32, u32);
    glCheckFramebufferStatus(u32) -> u32;
    glGenRenderbuffers(i32, *mut u32);
    glDeleteRenderbuffers(i32, *const u32);
    glBindRenderbuffer(u32, u32);
    glViewport(i32, i32, i32, i32);
    glDrawArrays(u32, i32, i32);
    glFinish();
    glGetError() -> u32;
);

const TEXTURE_2D: u32 = 0x0DE1;
const FRAMEBUFFER: u32 = 0x8D40;
const RENDERBUFFER: u32 = 0x8D41;
const COLOR0: u32 = 0x8CE0;
const COMPLETE: u32 = 0x8CD5;
const RGBA: u32 = 0x1908;
const RGBA8: i32 = 0x8058;
const BYTES: u32 = 0x1401;

/// `XR24`: what the still wallpaper is too.
pub const XRGB: u32 = 0x3432_5258;
/// No modifier: the driver knows how it is laid out.
pub const INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// A picture on the GPU.
#[derive(Debug)]
pub struct Texture(u32);

/// Somewhere to draw, that the compositor also has.
pub struct Target {
    bo: Ptr,
    image: Ptr,
    frame: u32,
    render: u32,
    pub size: (u32, u32),
}

/// One plane of a `Target`.
pub struct Plane {
    pub fd: OwnedFd,
    pub offset: u32,
    pub stride: u32,
}

/// What a moment looks like (`shaders`).
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub p: f32,
    pub seed: f32,
    /// The monitor, in logical pixels.
    pub size: (f32, f32),
    pub dir: (f32, f32),
    pub centre: (f32, f32),
}

pub struct Gl {
    gbm: Gbm,
    egl: Egl,
    gl: Gles,
    device: Ptr,
    display: Ptr,
    /// `glEGLImageTargetRenderbufferStorageOES`.
    bind_image: unsafe extern "C" fn(u32, Ptr),
    program: Option<(&'static str, u32)>,
    _node: OwnedFd,
}

/// The GPU of the compositor (`dev`, as it says it): its render node and the
/// kernel driver that has it.
fn node(dev: u64) -> Option<(PathBuf, String)> {
    let at = PathBuf::from(format!("/sys/dev/char/{}:{}/device", libc::major(dev), libc::minor(dev)));
    let mut names = std::fs::read_dir(at.join("drm")).ok()?.flatten().map(|e| e.file_name());
    let name = names.find(|n| n.to_string_lossy().starts_with("renderD"))?;
    let driver = std::fs::read_link(at.join("driver")).ok()?;
    Some((Path::new("/dev/dri").join(name), driver.file_name()?.to_string_lossy().into_owned()))
}

/// EGL loads every driver there is unless it's told which: with two GPUs that
/// would wake up the other one. Before any thread and any EGL.
fn only(driver: &str) {
    let mine = if driver == "nvidia" { "10_nvidia.json" } else { "50_mesa.json" };
    let dirs = ["/etc/glvnd/egl_vendor.d", "/usr/share/glvnd/egl_vendor.d"];
    if let Some(file) = dirs.map(|d| Path::new(d).join(mine)).into_iter().find(|f| f.exists()) {
        std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", file);
    }
}

impl Gl {
    pub fn new(dev: u64) -> Result<Self, String> {
        let (path, driver) = node(dev).ok_or("no render node")?;
        only(&driver);
        let file = std::fs::OpenOptions::new().read(true).write(true).open(&path);
        let node: OwnedFd = file.map_err(|e| format!("{}: {e}", path.display()))?.into();
        let (gbm, egl, gl) = (Gbm::load()?, Egl::load()?, Gles::load()?);
        // SAFETY: the calls are the documented ones, on what they return.
        unsafe {
            let device = (gbm.gbm_create_device)(node.as_raw_fd());
            if device.is_null() {
                return Err("no GBM device".into());
            }
            // EGL_PLATFORM_GBM_KHR.
            let display = (egl.eglGetPlatformDisplay)(0x31D7, device, null());
            if display.is_null() || (egl.eglInitialize)(display, null_mut(), null_mut()) == 0 {
                return Err(format!("no EGL display ({:#x})", (egl.eglGetError)()));
            }
            // OpenGL ES 3, and no surface: only framebuffers of ours.
            (egl.eglBindAPI)(0x30A0);
            let context = (egl.eglCreateContext)(display, null_mut(), null_mut(), [0x3098, 3, 0x3038].as_ptr());
            if context.is_null() || (egl.eglMakeCurrent)(display, null_mut(), null_mut(), context) == 0 {
                return Err(format!("no GL context ({:#x})", (egl.eglGetError)()));
            }
            let f = (egl.eglGetProcAddress)(c"glEGLImageTargetRenderbufferStorageOES".as_ptr());
            if f.is_null() {
                return Err("no EGL images in GL".into());
            }
            let bind_image = std::mem::transmute::<Ptr, unsafe extern "C" fn(u32, Ptr)>(f);
            Ok(Self { gbm, egl, gl, device, display, bind_image, program: None, _node: node })
        }
    }

    pub fn renderer(&self) -> String {
        // SAFETY: a static string of the driver, or null.
        unsafe {
            let s = (self.gl.glGetString)(0x1F01);
            if s.is_null() {
                String::new()
            } else {
                CStr::from_ptr(s.cast()).to_string_lossy().into_owned()
            }
        }
    }

    fn shader(&self, what: u32, text: &str) -> Result<u32, String> {
        let text = CString::new(text).map_err(|e| e.to_string())?;
        // SAFETY: a NUL-terminated text, and a log as long as it says.
        unsafe {
            let s = (self.gl.glCreateShader)(what);
            (self.gl.glShaderSource)(s, 1, &text.as_ptr(), null());
            (self.gl.glCompileShader)(s);
            let mut ok = 0;
            (self.gl.glGetShaderiv)(s, 0x8B81, &mut ok);
            if ok == 0 {
                let mut log = [0u8; 1024];
                (self.gl.glGetShaderInfoLog)(s, log.len() as i32, null_mut(), log.as_mut_ptr().cast());
                return Err(CStr::from_bytes_until_nul(&log).map(|l| l.to_string_lossy().into_owned()).unwrap_or_default());
            }
            Ok(s)
        }
    }

    /// Have `kind` ready to draw.
    pub fn prepare(&mut self, kind: &'static Kind) -> Result<(), String> {
        if self.program.is_some_and(|p| p.0 == kind.name) {
            return Ok(());
        }
        let (v, f) = (self.shader(0x8B31, shaders::VERTEX)?, self.shader(0x8B30, &kind.fragment())?);
        // SAFETY: names that GL gave.
        unsafe {
            let program = (self.gl.glCreateProgram)();
            (self.gl.glAttachShader)(program, v);
            (self.gl.glAttachShader)(program, f);
            (self.gl.glLinkProgram)(program);
            (self.gl.glDeleteShader)(v);
            (self.gl.glDeleteShader)(f);
            let mut ok = 0;
            (self.gl.glGetProgramiv)(program, 0x8B82, &mut ok);
            if ok == 0 {
                return Err(format!("{} doesn't link", kind.name));
            }
            if let Some((_, old)) = self.program.replace((kind.name, program)) {
                (self.gl.glDeleteProgram)(old);
            }
        }
        Ok(())
    }

    /// An empty texture whose edges go on outside. `ours`: for pictures of
    /// the bar, in which blue comes first in memory: red and blue change
    /// places.
    pub fn texture(&self, (w, h): (u32, u32), ours: bool) -> Texture {
        let mut t = 0;
        let linear = [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x812F), (0x2803, 0x812F)];
        let places: &[(u32, i32)] = if ours { &[(0x8E42, 0x1905), (0x8E44, 0x1903)] } else { &[] };
        // SAFETY: names that GL gives, and no pixels yet.
        unsafe {
            (self.gl.glGenTextures)(1, &mut t);
            (self.gl.glBindTexture)(TEXTURE_2D, t);
            for (what, how) in linear.iter().chain(places) {
                (self.gl.glTexParameteri)(TEXTURE_2D, *what, *how);
            }
            (self.gl.glTexImage2D)(TEXTURE_2D, 0, RGBA8, w as i32, h as i32, 0, RGBA, BYTES, null());
        }
        Texture(t)
    }

    /// Some whole rows of a picture `width` wide (XRGB8888), from row `y`.
    pub fn rows(&self, t: &Texture, width: u32, y: u32, bytes: &[u8]) {
        let rows = bytes.len() / (width as usize * 4);
        // SAFETY: as many rows as there are bytes for; GL checks where they
        // go.
        unsafe {
            (self.gl.glBindTexture)(TEXTURE_2D, t.0);
            (self.gl.glTexSubImage2D)(TEXTURE_2D, 0, 0, y as i32, width as i32, rows as i32, RGBA, BYTES, bytes.as_ptr().cast());
        }
    }

    pub fn drop_texture(&self, t: Texture) {
        // SAFETY: a texture of ours, given up here.
        unsafe { (self.gl.glDeleteTextures)(1, &t.0) };
    }

    /// A buffer to draw in, laid out in one of the ways the compositor reads.
    pub fn target(&self, size: (u32, u32), modifiers: &[u64]) -> Result<Target, String> {
        const RENDERING: u32 = 1 << 2;
        let known: Vec<u64> = modifiers.iter().copied().filter(|m| *m != INVALID).collect();
        let mut bo = null_mut();
        // SAFETY: the calls are the documented ones, on what they return.
        unsafe {
            if !known.is_empty() {
                bo = (self.gbm.gbm_bo_create_with_modifiers2)(self.device, size.0, size.1, XRGB, known.as_ptr(), known.len() as c_uint, RENDERING);
            }
            if bo.is_null() && (known.is_empty() || modifiers.contains(&INVALID)) {
                bo = (self.gbm.gbm_bo_create)(self.device, size.0, size.1, XRGB, RENDERING);
            }
        }
        if bo.is_null() {
            return Err("no buffer to draw in".into());
        }
        let mut t = Target { bo, image: null_mut(), frame: 0, render: 0, size };
        match self.dress(&mut t) {
            Ok(()) => Ok(t),
            Err(e) => {
                self.drop_target(t);
                Err(e)
            }
        }
    }

    /// Its image in GL and a framebuffer around it.
    fn dress(&self, t: &mut Target) -> Result<(), String> {
        let (modifier, planes) = self.planes(t)?;
        // EGL_LINUX_DMA_BUF_EXT: fd, offset, stride and modifier of each plane.
        const PLANES: [[isize; 5]; 4] = [
            [0x3272, 0x3273, 0x3274, 0x3443, 0x3444],
            [0x3275, 0x3276, 0x3277, 0x3445, 0x3446],
            [0x3278, 0x3279, 0x327A, 0x3447, 0x3448],
            [0x3440, 0x3441, 0x3442, 0x3449, 0x344A],
        ];
        let mut want: Vec<isize> = vec![0x3057, t.size.0 as isize, 0x3056, t.size.1 as isize, 0x3271, XRGB as isize];
        for (k, p) in PLANES.iter().zip(&planes) {
            want.extend([k[0], p.fd.as_raw_fd() as isize, k[1], p.offset as isize, k[2], p.stride as isize]);
            if modifier != INVALID {
                want.extend([k[3], (modifier & 0xffff_ffff) as isize, k[4], (modifier >> 32) as isize]);
            }
        }
        want.push(0x3038);
        // SAFETY: a list that ends in EGL_NONE; the names are GL's.
        unsafe {
            t.image = (self.egl.eglCreateImage)(self.display, null_mut(), 0x3270, null_mut(), want.as_ptr());
            if t.image.is_null() {
                return Err(format!("the buffer doesn't go into GL ({:#x})", (self.egl.eglGetError)()));
            }
            (self.gl.glGenRenderbuffers)(1, &mut t.render);
            (self.gl.glBindRenderbuffer)(RENDERBUFFER, t.render);
            (self.bind_image)(RENDERBUFFER, t.image);
            (self.gl.glGenFramebuffers)(1, &mut t.frame);
            (self.gl.glBindFramebuffer)(FRAMEBUFFER, t.frame);
            (self.gl.glFramebufferRenderbuffer)(FRAMEBUFFER, COLOR0, RENDERBUFFER, t.render);
            match (self.gl.glCheckFramebufferStatus)(FRAMEBUFFER) {
                COMPLETE => Ok(()),
                e => Err(format!("can't draw in the buffer ({e:#x})")),
            }
        }
    }

    /// How a target is laid out: its modifier and its planes.
    pub fn planes(&self, t: &Target) -> Result<(u64, Vec<Plane>), String> {
        let plane = |i: c_int| {
            // SAFETY: a buffer of ours; the fd is new and ours.
            unsafe {
                let fd: RawFd = (self.gbm.gbm_bo_get_fd_for_plane)(t.bo, i);
                if fd < 0 {
                    return Err("the buffer can't be shared".to_owned());
                }
                let (offset, stride) = ((self.gbm.gbm_bo_get_offset)(t.bo, i), (self.gbm.gbm_bo_get_stride_for_plane)(t.bo, i));
                Ok(Plane { fd: OwnedFd::from_raw_fd(fd), offset, stride })
            }
        };
        // SAFETY: a buffer of ours.
        let (n, modifier) = unsafe { ((self.gbm.gbm_bo_get_plane_count)(t.bo), (self.gbm.gbm_bo_get_modifier)(t.bo)) };
        Ok((modifier, (0..n.clamp(1, 4)).map(plane).collect::<Result<_, _>>()?))
    }

    pub fn drop_target(&self, t: Target) {
        // SAFETY: what `target` made, given up here.
        unsafe {
            (self.gl.glDeleteFramebuffers)(1, &t.frame);
            (self.gl.glDeleteRenderbuffers)(1, &t.render);
            if !t.image.is_null() {
                (self.egl.eglDestroyImage)(self.display, t.image);
            }
            (self.gbm.gbm_bo_destroy)(t.bo);
        }
    }

    /// Draw a moment of the prepared transition, and wait until it is there:
    /// not every driver makes the compositor wait for it by itself.
    pub fn draw(&self, to: &Target, old: &Texture, new: &Texture, m: &Moment) -> Result<(), String> {
        self.mix(to.frame, to.size, old, new, m)
    }

    /// The same moment, kept as a picture.
    pub fn keep(&self, size: (u32, u32), old: &Texture, new: &Texture, m: &Moment) -> Result<Texture, String> {
        let t = self.texture(size, false);
        let mut frame = 0;
        // SAFETY: a texture of that size and a framebuffer only for it.
        unsafe {
            (self.gl.glGenFramebuffers)(1, &mut frame);
            (self.gl.glBindFramebuffer)(FRAMEBUFFER, frame);
            (self.gl.glFramebufferTexture2D)(FRAMEBUFFER, COLOR0, TEXTURE_2D, t.0, 0);
        }
        let done = self.mix(frame, size, old, new, m);
        // SAFETY: the one made above.
        unsafe { (self.gl.glDeleteFramebuffers)(1, &frame) };
        done.map(|()| t)
    }

    fn mix(&self, frame: u32, (w, h): (u32, u32), old: &Texture, new: &Texture, m: &Moment) -> Result<(), String> {
        let program = self.program.ok_or("nothing prepared")?.1;
        let gl = &self.gl;
        // SAFETY: names that GL gave.
        unsafe {
            (gl.glBindFramebuffer)(FRAMEBUFFER, frame);
            (gl.glViewport)(0, 0, w as i32, h as i32);
            (gl.glUseProgram)(program);
            let at = |name: &CStr| (gl.glGetUniformLocation)(program, name.as_ptr());
            for (i, (t, name)) in [(old, c"antes"), (new, c"despues")].into_iter().enumerate() {
                (gl.glActiveTexture)(0x84C0 + i as u32);
                (gl.glBindTexture)(TEXTURE_2D, t.0);
                (gl.glUniform1i)(at(name), i as i32);
            }
            (gl.glUniform1f)(at(c"p"), m.p);
            (gl.glUniform1f)(at(c"semilla"), m.seed);
            for (name, v) in [(c"px", (w as f32, h as f32)), (c"tam", m.size), (c"dir", m.dir), (c"centro", m.centre)] {
                (gl.glUniform2f)(at(name), v.0, v.1);
            }
            (gl.glDrawArrays)(4, 0, 3);
            (gl.glActiveTexture)(0x84C0);
            (gl.glFinish)();
            match (gl.glGetError)() {
                0 => Ok(()),
                e => Err(format!("GL error {e:#x}")),
            }
        }
    }
}
