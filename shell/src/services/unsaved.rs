//! Something of the user could not be written (a full disk, a folder without
//! permission): a notification says so once, until it can be written again.

use std::collections::HashSet;
use std::sync::Mutex;

use super::notifications;
use crate::i18n::tr;

static TOLD: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

/// True the first time `what` fails since the last time it worked.
fn first(what: &'static str, failed: bool) -> bool {
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    let told = told.get_or_insert_default();
    if failed {
        return told.insert(what);
    }
    told.remove(what);
    false
}

/// `what` is its name in Spanish and in English.
pub fn check<E: std::fmt::Display>(what: (&'static str, &'static str), res: &Result<(), E>) {
    if let Err(e) = res {
        eprintln!("nosbar: {}: {e}", what.1);
    }
    let failed = first(what.1, res.is_err());
    if let (true, Err(e)) = (failed && crate::settings::live(), res) {
        let (app, title) = (tr(what.0, what.1), tr("No se pudieron guardar los cambios", "Couldn't save the changes"));
        // The reason first: the path takes the whole card.
        let e = e.to_string();
        let body = e.split_once(": ").map_or_else(|| e.clone(), |(path, why)| format!("{why}\n{path}"));
        notifications::post_urgent(app, title, &body, Some("drive-harddisk"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_is_said_once_until_it_works() {
        let seen: Vec<bool> = [true, true, false, false, true].into_iter().map(|failed| super::first("a test", failed)).collect();
        assert_eq!(seen, [true, false, false, false, true]);
    }
}
