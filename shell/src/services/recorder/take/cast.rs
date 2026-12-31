//! A stream of the screen from Mutter itself (`org.gnome.Mutter.ScreenCast`):
//! no dialog and no portal. An area is painted again for the stream, which is
//! what lets the extension leave our controls out of it, and a window comes
//! from its own buffer, whatever is over it.
//!
//! On Hyprland it comes from its portal backend, one of ours: `share.rs`.

use std::collections::HashMap;

use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{OwnedObjectPath, Value};
use zbus::{MatchRule, MessageType};

use super::share;
use crate::services::screenshot::geom::Rect;

const DEST: &str = "org.gnome.Mutter.ScreenCast";
const ROOT: &str = "/org/gnome/Mutter/ScreenCast";
const SESSION: &str = "org.gnome.Mutter.ScreenCast.Session";
const STREAM: &str = "org.gnome.Mutter.ScreenCast.Stream";
/// The pointer is not in the picture: it goes in its own file.
const HIDDEN: u32 = 0;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// In the desktop's logical pixels.
    Area(Rect),
    /// Mutter's id of a window.
    Window(u64),
    /// What Hyprland shares, as its portal calls it.
    Shared(String),
}

/// Runs until it is dropped.
pub struct Cast {
    _from: From,
    pub node: u32,
}

/// Who gives it. It ends with this.
enum From {
    Mutter(#[allow(dead_code)] Mutter),
    Hyprland(#[allow(dead_code)] share::Share),
}

struct Mutter {
    conn: Connection,
    session: OwnedObjectPath,
}

impl Cast {
    pub fn start(source: &Source) -> Result<Self, String> {
        if let Source::Shared(what) = source {
            let (s, node) = share::start(what)?;
            return Ok(Self { _from: From::Hyprland(s), node });
        }
        begin(source).map_err(|e| format!("ScreenCast: {e}"))
    }
}

fn begin(source: &Source) -> zbus::Result<Cast> {
    // Its own connection: Mutter ends the session with it.
    let conn = Connection::session()?;
    let none = HashMap::<&str, Value>::new;
    let session: OwnedObjectPath =
        conn.call_method(Some(DEST), ROOT, Some(DEST), "CreateSession", &(none(),))?.body().deserialize()?;
    let mut props = none();
    props.insert("cursor-mode", Value::from(HIDDEN));
    props.insert("is-recording", Value::from(true));
    let stream = match source {
        Source::Area(r) => conn.call_method(Some(DEST), &session, Some(SESSION), "RecordArea", &(r.x, r.y, r.w, r.h, props))?,
        Source::Window(id) => {
            props.insert("window-id", Value::from(*id));
            conn.call_method(Some(DEST), &session, Some(SESSION), "RecordWindow", &(props,))?
        }
        Source::Shared(what) => return Err(zbus::Error::Failure(format!("{what}: not from here"))),
    };
    let stream: OwnedObjectPath = stream.body().deserialize()?;
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(STREAM)?
        .member("PipeWireStreamAdded")?
        .path(stream.as_str())?
        .build();
    let mut added = MessageIterator::for_match_rule(rule, &conn, Some(2))?;
    conn.call_method(Some(DEST), &session, Some(SESSION), "Start", &())?;
    // Mutter always says one or the other; closing the connection ends the wait.
    let msg = added.next().transpose()?.ok_or_else(|| zbus::Error::Failure("no stream".into()))?;
    let node: u32 = msg.body().deserialize()?;
    Ok(Cast { _from: From::Mutter(Mutter { conn, session }), node })
}

impl Drop for Mutter {
    fn drop(&mut self) {
        let _ = self.conn.call_method(Some(DEST), &self.session, Some(SESSION), "Stop", &());
    }
}
