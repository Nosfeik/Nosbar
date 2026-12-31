//! GNOME: the helper extension reads the clipboard into files of
//! XDG_RUNTIME_DIR and tells us their names (topic `clip`); it also puts an
//! entry back and pastes it (`copiar`, `pegar`; docs/GNOME.md).

use super::*;
use crate::services::gnome as bridge;

pub(super) fn start() {
    let (tx, rx) = channel::<Value>();
    bridge::subscribe("clip", move |v| {
        let _ = tx.send(v.clone());
    });
    thread::spawn(move || {
        sweep();
        publish();
        for v in rx {
            take(&v);
        }
    });
}

fn take(v: &Value) {
    let at = v["hora"].as_i64().unwrap_or_else(now);
    let read = |part: &str| {
        let file = v[part].as_str()?;
        let bytes = std::fs::read(file).ok();
        let _ = std::fs::remove_file(file);
        bytes.map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    let (files, text, html) = (read("uris"), read("texto"), read("html"));
    if let Some(item) = files.and_then(|f| files_item(&f, at)) {
        add(item);
    } else if let Some(text) = text {
        if !text.trim_matches(|c: char| c == '\0' || c.is_whitespace()).is_empty() {
            let title = html.filter(|_| Kind::of_text(&text) == Kind::Link);
            take_text(&text, title.and_then(|h| content::link_title(&h, text.trim())), at);
        } else if v["memoria"] != true {
            forget(at);
        }
    } else if let Some(image) = v["imagen"].as_str() {
        take_image(Path::new(image), at);
    } else if let Some(html) = html {
        take_text(&content::plain(&html), None, at);
    }
}

/// An app emptied the clipboard, as password managers do some time after a
/// copy: if the last one could be a password, it goes too.
fn forget(at: i64) {
    let secret = with(|h| {
        let last = h.items.iter().filter(|i| !i.pinned).max_by_key(|i| i.at)?;
        let token = last.kind == Kind::Text && last.data.len() <= 128 && !last.data.trim().contains(char::is_whitespace);
        (token && at - last.at <= 600).then_some(last.id)
    });
    if let Some(id) = secret {
        delete(|i| i.id == id);
    }
}

/// What `copiar` and `pegar` take. Long texts go in a file: the shell reads
/// the bridge's lines in its main loop.
fn contents(item: &Item) -> Result<Value, String> {
    Ok(match item.kind {
        Kind::Image => json!({"archivo": item.data, "tipo": "image/png"}),
        Kind::Files => json!({"texto": item.data, "tipo": "text/uri-list"}),
        _ if item.data.len() <= 64 << 10 => json!({"texto": item.data}),
        _ => {
            let file = live_dir().join(format!("s-{}", item.id));
            private_dir(&live_dir())
                .and_then(|()| write_private(&file, item.data.as_bytes()))
                .map_err(|e| format!("clipboard: {e}"))?;
            json!({"archivo": file, "tipo": "text/plain;charset=utf-8", "quita": true})
        }
    })
}

/// What the shell takes from us is not reported back: move it here.
fn used(item: &Item) {
    with(|h| h.touch(&item.sum, None, now()));
    publish();
}

pub(super) fn copy(item: &Item) -> Result<(), String> {
    bridge::send("copiar", contents(item)?);
    used(item);
    Ok(())
}

pub(super) fn paste(item: &Item) -> Result<(), String> {
    let mut what = contents(item)?;
    if item.kind == Kind::Files {
        // A terminal takes text: the paths.
        what["terminal"] = json!(content::quoted(&item.files()));
    }
    bridge::send("pegar", what);
    used(item);
    Ok(())
}
