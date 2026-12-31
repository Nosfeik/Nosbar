//! PAM authentication through the system's libpam, loaded with dlopen so
//! only the lock process maps it (the bar daemon never does) and no crate
//! is added. Same service as i3lock (`/etc/pam.d/i3lock`), so faillock and
//! the rest of `system-auth` behave exactly as they do with i3lock.
//!
//! The password is handed to PAM only inside the conversation callback, in
//! a malloc'd copy that libpam zeroes and frees (`_pam_drop_reply`). It is
//! never logged; PAM's info and error texts are returned to show them.
//!
//! Only pam_authenticate decides (plus pam_setcred to refresh, like i3lock
//! and swaylock); no pam_acct_mgmt. `/etc/pam.d/i3lock` has only an `auth`
//! line, so its account stack falls to `other`, which is pam_deny on Arch:
//! calling it would mean the screen never unlocks. The session's account was
//! already checked at login.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::OnceLock;

use super::state::Secret;

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_REFRESH_CRED: c_int = 0x0010;
const PAM_MAX_NUM_MSG: c_int = 32;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type ConvFn = unsafe extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int;

#[repr(C)]
struct PamConv {
    conv: Option<ConvFn>,
    appdata_ptr: *mut c_void,
}

type StartFn = unsafe extern "C" fn(*const c_char, *const c_char, *const PamConv, *mut *mut c_void) -> c_int;
type HandleFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type StrerrorFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const c_char;

struct Lib {
    start: StartFn,
    authenticate: HandleFn,
    setcred: HandleFn,
    end: HandleFn,
    strerror: StrerrorFn,
}

// The function pointers come from a library that is never unloaded.
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

fn dl_error() -> String {
    // SAFETY: dlerror returns a thread-local string or null.
    let e = unsafe { libc::dlerror() };
    if e.is_null() {
        "unknown error".into()
    } else {
        unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned()
    }
}

fn load() -> Result<Lib, String> {
    // SAFETY: plain dlopen/dlsym; every symbol is checked for null and has
    // the prototype of <security/pam_appl.h>.
    unsafe {
        let h = libc::dlopen(c"libpam.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if h.is_null() {
            return Err(format!("libpam: {}", dl_error()));
        }
        let sym = |name: &CStr| -> Result<*mut c_void, String> {
            let p = libc::dlsym(h, name.as_ptr());
            if p.is_null() {
                Err(format!("libpam: {}: {}", name.to_string_lossy(), dl_error()))
            } else {
                Ok(p)
            }
        };
        Ok(Lib {
            start: std::mem::transmute::<*mut c_void, StartFn>(sym(c"pam_start")?),
            authenticate: std::mem::transmute::<*mut c_void, HandleFn>(sym(c"pam_authenticate")?),
            setcred: std::mem::transmute::<*mut c_void, HandleFn>(sym(c"pam_setcred")?),
            end: std::mem::transmute::<*mut c_void, HandleFn>(sym(c"pam_end")?),
            strerror: std::mem::transmute::<*mut c_void, StrerrorFn>(sym(c"pam_strerror")?),
        })
    }
}

fn lib() -> Result<&'static Lib, String> {
    static LIB: OnceLock<Result<Lib, String>> = OnceLock::new();
    LIB.get_or_init(load).as_ref().map_err(Clone::clone)
}

/// Load libpam now (before the screen is covered): if it can't be loaded
/// the lock exits with an error and the script falls back to i3lock.
pub fn preload() -> Result<(), String> {
    lib().map(|_| ())
}

/// The PAM service: i3lock's, or `login` if i3lock isn't installed (an
/// unknown service falls to `other`, which denies everything on Arch and
/// would never unlock).
pub fn service() -> &'static CStr {
    let exists = |name: &str| {
        ["/etc/pam.d", "/usr/lib/pam.d"]
            .iter()
            .any(|d| std::path::Path::new(d).join(name).is_file())
    };
    if exists("i3lock") || !exists("login") {
        c"i3lock"
    } else {
        c"login"
    }
}

/// The user running the lock (getpwuid, like i3lock).
pub fn user_name() -> Result<CString, String> {
    let uid = unsafe { libc::getuid() };
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    let mut buf = vec![0 as c_char; 16 * 1024];
    // SAFETY: getpwuid_r writes into `pw`/`buf`, both alive for the call.
    let r = unsafe { libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) };
    if r != 0 || out.is_null() || pw.pw_name.is_null() {
        return Err(format!("no passwd entry for uid {uid}"));
    }
    Ok(unsafe { CStr::from_ptr(pw.pw_name) }.to_owned())
}

struct ConvData<'a> {
    password: &'a [u8],
    messages: Vec<String>,
}

/// Free a partially filled response array, zeroing the copies.
unsafe fn drop_replies(replies: *mut PamResponse, n: usize) {
    for i in 0..n {
        let r = replies.add(i);
        if !(*r).resp.is_null() {
            let len = libc::strlen((*r).resp);
            for j in 0..len {
                std::ptr::write_volatile((*r).resp.add(j), 0);
            }
            libc::free((*r).resp as *mut c_void);
        }
    }
    libc::free(replies as *mut c_void);
}

/// The conversation: the password for every prompt, info/error texts kept.
unsafe extern "C" fn conversation(
    num_msg: c_int,
    msg: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata: *mut c_void,
) -> c_int {
    if num_msg <= 0 || num_msg > PAM_MAX_NUM_MSG || msg.is_null() || resp.is_null() || appdata.is_null() {
        return PAM_CONV_ERR;
    }
    let data = &mut *(appdata as *mut ConvData);
    let n = num_msg as usize;
    let replies = libc::calloc(n, std::mem::size_of::<PamResponse>()) as *mut PamResponse;
    if replies.is_null() {
        return PAM_BUF_ERR;
    }
    for i in 0..n {
        // Linux-PAM passes an array of pointers to messages.
        let m = *msg.add(i);
        if m.is_null() {
            drop_replies(replies, n);
            return PAM_CONV_ERR;
        }
        match (*m).msg_style {
            PAM_PROMPT_ECHO_OFF | PAM_PROMPT_ECHO_ON => {
                let len = data.password.len();
                let p = libc::malloc(len + 1) as *mut u8;
                if p.is_null() {
                    drop_replies(replies, n);
                    return PAM_BUF_ERR;
                }
                std::ptr::copy_nonoverlapping(data.password.as_ptr(), p, len);
                *p.add(len) = 0;
                (*replies.add(i)).resp = p as *mut c_char;
            }
            PAM_ERROR_MSG | PAM_TEXT_INFO => {
                if !(*m).msg.is_null() {
                    let text = CStr::from_ptr((*m).msg).to_string_lossy();
                    let text: String = text.chars().filter(|c| !c.is_control()).collect();
                    if !text.trim().is_empty() {
                        data.messages.push(text.trim().to_string());
                    }
                }
            }
            _ => {
                drop_replies(replies, n);
                return PAM_CONV_ERR;
            }
        }
    }
    *resp = replies;
    PAM_SUCCESS
}

/// Check `secret` for `user`. Err carries PAM's messages (maybe none).
/// Blocks for as long as PAM does (pam_unix waits ~2 s after a failure):
/// call it from the auth thread, never the UI thread.
pub fn authenticate(service: &CStr, user: &CStr, secret: &Secret) -> Result<(), Vec<String>> {
    let lib = lib().map_err(|e| vec![e])?;
    let mut data = ConvData { password: secret.as_bytes(), messages: Vec::new() };
    let conv = PamConv {
        conv: Some(conversation),
        appdata_ptr: &mut data as *mut ConvData as *mut c_void,
    };
    let mut h: *mut c_void = std::ptr::null_mut();
    // SAFETY: `conv` and `data` outlive the handle (pam_end below).
    let r = unsafe { (lib.start)(service.as_ptr(), user.as_ptr(), &conv, &mut h) };
    if r != PAM_SUCCESS || h.is_null() {
        return Err(vec![format!("PAM: pam_start failed ({r})")]);
    }
    let r = unsafe { (lib.authenticate)(h, 0) };
    let ok = r == PAM_SUCCESS;
    if ok {
        // Like i3lock: refresh Kerberos tickets and the like; not fatal.
        unsafe { (lib.setcred)(h, PAM_REFRESH_CRED) };
    } else if data.messages.is_empty() {
        let e = unsafe { (lib.strerror)(h, r) };
        if !e.is_null() {
            eprintln!("nosbar: lock: {}", unsafe { CStr::from_ptr(e) }.to_string_lossy());
        }
    }
    unsafe { (lib.end)(h, r) };
    let messages = std::mem::take(&mut data.messages);
    if ok {
        Ok(())
    } else {
        Err(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_answers_prompts_and_keeps_messages() {
        let pw = b"s3cret";
        let mut data = ConvData { password: pw, messages: Vec::new() };
        let prompt = PamMessage { msg_style: PAM_PROMPT_ECHO_OFF, msg: c"Password: ".as_ptr() };
        let info = PamMessage { msg_style: PAM_ERROR_MSG, msg: c"The account is locked\n".as_ptr() };
        let mut msgs: [*const PamMessage; 2] = [&prompt, &info];
        let mut resp: *mut PamResponse = std::ptr::null_mut();
        let r = unsafe {
            conversation(2, msgs.as_mut_ptr(), &mut resp, &mut data as *mut ConvData as *mut c_void)
        };
        assert_eq!(r, PAM_SUCCESS);
        let answer = unsafe { CStr::from_ptr((*resp).resp) };
        assert_eq!(answer.to_bytes(), pw);
        assert!(unsafe { (*resp.add(1)).resp }.is_null());
        assert_eq!(data.messages, ["The account is locked"]);
        unsafe { drop_replies(resp, 2) };
        // Unknown styles and bad counts are refused.
        let odd = PamMessage { msg_style: 99, msg: c"?".as_ptr() };
        let mut msgs: [*const PamMessage; 1] = [&odd];
        let r = unsafe {
            conversation(1, msgs.as_mut_ptr(), &mut resp, &mut data as *mut ConvData as *mut c_void)
        };
        assert_eq!(r, PAM_CONV_ERR);
        let r = unsafe { conversation(0, msgs.as_mut_ptr(), &mut resp, &mut data as *mut ConvData as *mut c_void) };
        assert_eq!(r, PAM_CONV_ERR);
    }

    #[test]
    fn user_and_service_resolve() {
        assert!(!user_name().unwrap().to_bytes().is_empty());
        let s = service();
        assert!(s == c"i3lock" || s == c"login");
    }
}
