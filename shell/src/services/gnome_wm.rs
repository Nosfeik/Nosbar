//! Workspaces and windows of GNOME Shell. The helper extension tells them
//! (`modulos/espacios.js`, topic `espacios`) whenever they change; here they
//! become the `wm` topic, and `workspace …` goes back as a method call.

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use super::wm::Wm;
use super::workspace::{self, Mode, Plan, Request, Target, Workspace};
use super::wsicons::{self, Known};
use super::{gnome, notify_policy};

pub struct Gnome;

#[derive(Default)]
struct State {
    /// The extension's last `espacios`.
    spaces: Value,
    /// Topic `privacidad`: the screen is shared; the primary monitor, where
    /// the notices show, is fullscreen.
    privacy: (bool, bool),
    /// The apps as `wsicons` knows them.
    apps: Option<HashMap<String, Known>>,
}

static STATE: Mutex<State> = Mutex::new(State { spaces: Value::Null, privacy: (false, false), apps: None });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

impl State {
    /// Tell `wsicons` the apps it doesn't know yet, before the UI asks.
    fn learn(&mut self) {
        let apps = self.apps.get_or_insert_default();
        let mut seen = HashSet::new();
        for w in list(&self.spaces, "espacios").iter().flat_map(|s| list(s, "ventanas")) {
            let id = text(w, "app");
            // One window speaks for its app.
            if !seen.insert(id) {
                continue;
            }
            let xid = w["xid"].as_u64().unwrap_or(0) as u32;
            let app = Known { name: text(w, "nombre").into(), icon: text(w, "icono").into(), xid };
            if apps.get(id) != Some(&app) {
                apps.insert(id.into(), app.clone());
                wsicons::known(id, app);
            }
        }
    }

    fn topic(&self) -> Value {
        topic(&self.spaces, self.privacy)
    }
}

/// `espacios` as the `wm` topic. The class of an app is its desktop id, so
/// two apps with the same WM_CLASS don't share an icon.
fn topic(v: &Value, (screen, covered): (bool, bool)) -> Value {
    let active = v["activo"].as_i64().unwrap_or(1);
    let full = list(v, "llenos");
    let mut sharing = screen;
    let mut empty = true;
    let spaces: Vec<Value> = list(v, "espacios")
        .iter()
        .map(|s| {
            let windows = list(s, "ventanas");
            empty &= s["n"] != active || windows.is_empty();
            sharing |= windows
                .iter()
                .any(|w| notify_policy::is_share_indicator(text(w, "clase"), text(w, "instancia"), text(w, "titulo")));
            let apps: Vec<Value> = windows
                .iter()
                .map(|w| json!({"class": w["app"], "instance": w["clase"], "title": w["titulo"], "window": w["id"]}))
                .collect();
            json!({
                "id": s["n"],
                "windows": apps.len(),
                "apps": apps,
                "top": s["ultima"].as_u64(),
                "urgent": windows.iter().any(|w| w["atencion"] == true),
            })
        })
        .collect();
    let monitors: serde_json::Map<String, Value> = list(v, "monitores")
        .iter()
        .map(|m| (text(m, "salida").to_owned(), json!({"active": m["activo"], "from": m["de"], "to": m["a"]})))
        .collect();
    json!({
        "workspaces": spaces,
        "active": active,
        // Which one each monitor shows and which ones are its own. Empty when
        // all of them are of the primary one.
        "monitors": monitors,
        "active_empty": empty,
        // The monitor the user is on or the one of the notices: a video on
        // another one is no reason to be quiet here.
        "fullscreen": covered || full.contains(&v["foco"]),
        // The extension lowers the bar of that monitor by itself.
        "bar_fullscreen": false,
        "fullscreen_on": full,
        "sharing": sharing,
        "mode": "default",
        "overview": v["vista"] == true,
    })
}

fn workspaces(v: &Value) -> Vec<Workspace> {
    let monitors = list(v, "monitores");
    list(v, "espacios")
        .iter()
        .map(|s| {
            let num = s["n"].as_i64().unwrap_or(-1);
            let own = |m: &&Value| m["de"].as_i64() <= Some(num) && Some(num) <= m["a"].as_i64();
            let its = monitors.iter().find(own);
            Workspace {
                id: num as u64,
                num,
                name: num.to_string(),
                output: its.map(|m| text(m, "salida").to_owned()).unwrap_or_default(),
                visible: its.unwrap_or(v)["activo"] == num,
                focused: v["activo"] == num,
                windows: list(s, "ventanas").iter().filter_map(|w| w["id"].as_u64()).collect(),
            }
        })
        .collect()
}

fn publish(st: &State) {
    if st.spaces.is_null() {
        return;
    }
    let topic = st.topic();
    super::notifications::set_context(topic["fullscreen"] == true, topic["sharing"] == true);
    crate::bus::publish("wm", &topic);
}

/// `workspaces.split`, at start and when it changes: the extension does it
/// (gnome/nosbar@nosfeik/reparto.js).
pub fn split(on: bool) {
    if gnome::serves("espacios.repartir") {
        gnome::send("espacios.repartir", json!({"si": on}));
    }
}

/// The monitor the user was on at the last change, without asking.
pub(crate) fn focused_monitor() -> Option<String> {
    state().spaces["foco"].as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The monitor under the pointer. Asks the shell: never on the UI thread.
pub(crate) fn pointer_monitor() -> Option<String> {
    let at = gnome::call_for("monitor", Value::Null, Duration::from_millis(500)).ok();
    at.as_ref().and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned).or_else(focused_monitor)
}

fn mode_word(mode: Mode) -> &'static str {
    match mode {
        Mode::Switch => "switch",
        Mode::Move => "move",
        Mode::Send => "send",
    }
}

fn plan(spaces: &[Workspace], req: Request) -> Option<Plan> {
    let current = spaces.iter().position(|w| w.focused);
    // A step stays on its monitor; a number goes to any of them.
    let output = current.map(|i| spaces[i].output.as_str()).filter(|_| !matches!(req.target, Target::Number(_)));
    let own: Vec<Workspace> = spaces.iter().filter(|w| output.is_none_or(|o| w.output == o)).cloned().collect();
    let (to, exists, _) = workspace::resolve(&own, own.iter().position(|w| w.focused), req.target)?;
    // Past the last one there is nothing to step to (with dynamic
    // workspaces that one is the empty one GNOME keeps at the end). A
    // number goes to the shell, which knows if it can make it.
    if exists.is_none() && !matches!(req.target, Target::Number(_)) {
        return None;
    }
    Some(Plan {
        from: current.map_or(-1, |i| spaces[i].num),
        to,
        command: format!("{} {to}", mode_word(req.mode)),
        marks: Vec::new(),
    })
}

impl Wm for Gnome {
    fn start(&self) {
        gnome::subscribe("espacios", |v| {
            let mut st = state();
            st.spaces = v.clone();
            st.learn();
            publish(&st);
        });
        gnome::subscribe("dock", |v| crate::bus::publish("dock", &json!({"side": v["lado"], "room": v["ocupa"]})));
        gnome::subscribe("privacidad", |v| {
            let mut st = state();
            let now = (v["pantalla"] == true, v["completa"] == true);
            if std::mem::replace(&mut st.privacy, now) != now {
                publish(&st);
            }
        });
    }

    fn workspaces(&self) -> Result<Vec<Workspace>, String> {
        // Asked, not remembered: several steps in a row each count from
        // where the one before left.
        gnome::call("espacios", Value::Null).map(|v| workspaces(&v))
    }

    fn switch(&self, req: Request) -> Result<Option<Plan>, String> {
        let plan = plan(&self.workspaces()?, req);
        if let Some(p) = plan.as_ref().filter(|_| !req.dry_run) {
            gnome::call("espacio", json!({"n": p.to, "modo": mode_word(req.mode)}))?;
        }
        Ok(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, app: &str, class: &str, title: &str) -> Value {
        json!({"id": id, "app": app, "clase": class, "instancia": class, "nombre": app, "icono": "", "titulo": title})
    }

    fn sample() -> Value {
        let mut call = window(13, "org.telegram.desktop", "TelegramDesktop", "Telegram");
        call["atencion"] = json!(true);
        json!({
            "activo": 2, "llenos": ["HDMI-A-1"], "foco": "eDP-1", "vista": false,
            "espacios": [
                {"n": 1, "ventanas": [window(11, "kitty", "kitty", "~"), window(12, "burpsuite", "install4j-burp-StartBurp", "Burp")], "ultima": 1},
                {"n": 2, "ventanas": [], "ultima": -1},
                {"n": 3, "ventanas": [call], "ultima": 0},
            ],
        })
    }

    #[test]
    fn the_shells_workspaces_become_the_wm_topic() {
        let t = topic(&sample(), (false, false));
        assert_eq!(t["active"], 2);
        assert_eq!(t["active_empty"], true);
        assert_eq!(t["workspaces"][0]["windows"], 2);
        assert_eq!(t["workspaces"][0]["top"], 1);
        assert_eq!(
            t["workspaces"][0]["apps"][1],
            json!({"class": "burpsuite", "instance": "install4j-burp-StartBurp", "title": "Burp", "window": 12})
        );
        assert_eq!(t["workspaces"][1]["top"], Value::Null);
        assert_eq!((&t["workspaces"][0]["urgent"], &t["workspaces"][2]["urgent"]), (&json!(false), &json!(true)));
        // Fullscreen on the other monitor: only that one is listed.
        assert_eq!((&t["fullscreen"], &t["fullscreen_on"]), (&json!(false), &json!(["HDMI-A-1"])));
        // The one of the notices, with the user on another.
        assert_eq!(topic(&sample(), (false, true))["fullscreen"], true);
        assert_eq!(t["sharing"], false);
        let mut v = sample();
        v["foco"] = json!("HDMI-A-1");
        v["activo"] = json!(1);
        let t = topic(&v, (true, false));
        assert_eq!((&t["fullscreen"], &t["sharing"], &t["active_empty"]), (&json!(true), &json!(true), &json!(false)));
    }

    #[test]
    fn a_browsers_share_indicator_counts_as_sharing() {
        let mut v = sample();
        v["espacios"][0]["ventanas"][0]["clase"] = json!("zoom");
        v["espacios"][0]["ventanas"][0]["titulo"] = json!("as_toolbar");
        assert_eq!(topic(&v, (false, false))["sharing"], true);
    }

    #[test]
    fn steps_stop_at_the_last_workspace_and_numbers_go_through() {
        let wss = workspaces(&sample());
        let to = |target| plan(&wss, Request { target, mode: Mode::Switch, dry_run: false }).map(|p| p.to);
        assert_eq!(to(Target::Next), Some(3));
        assert_eq!(to(Target::Prev), Some(1));
        assert_eq!(to(Target::Number(7)), Some(7));
        let mut v = sample();
        v["activo"] = json!(3);
        let last = workspaces(&v);
        let next = |target| plan(&last, Request { target, mode: Mode::Move, dry_run: false });
        assert_eq!(next(Target::Next), None);
        assert_eq!(next(Target::Prev).map(|p| p.command), Some("move 2".into()));
        // All on one monitor: around the end to the first one.
        assert_eq!(next(Target::NextOnOutput).map(|p| p.to), Some(1));
    }

    /// Two monitors with their own: the laptop on 2, the other on 5, where the
    /// user is.
    fn split() -> Value {
        let mut v = sample();
        v["activo"] = json!(5);
        v["foco"] = json!("HDMI-A-1");
        v["monitores"] = json!([
            {"salida": "eDP-1", "activo": 2, "de": 1, "a": 3},
            {"salida": "HDMI-A-1", "activo": 5, "de": 4, "a": 6},
        ]);
        let more = [json!({"n": 4, "ventanas": [], "ultima": -1}), json!({"n": 5, "ventanas": [], "ultima": -1}), json!({"n": 6, "ventanas": [], "ultima": -1})];
        v["espacios"].as_array_mut().unwrap().extend(more);
        v
    }

    #[test]
    fn each_monitor_says_which_one_it_shows() {
        assert_eq!(topic(&sample(), (false, false))["monitors"], json!({}));
        let t = topic(&split(), (false, false));
        assert_eq!(t["monitors"], json!({"eDP-1": {"active": 2, "from": 1, "to": 3}, "HDMI-A-1": {"active": 5, "from": 4, "to": 6}}));
        assert_eq!((&t["active"], &t["fullscreen"]), (&json!(5), &json!(true)));
        let wss = workspaces(&split());
        let of = |i: usize| (wss[i].output.as_str(), wss[i].visible, wss[i].focused);
        assert_eq!([of(0), of(1), of(4)], [("eDP-1", false, false), ("eDP-1", true, false), ("HDMI-A-1", true, true)]);
    }

    #[test]
    fn a_step_stays_on_its_monitor() {
        let to = |active: i64, target| {
            let mut v = split();
            v["activo"] = json!(active);
            plan(&workspaces(&v), Request { target, mode: Mode::Switch, dry_run: false }).map(|p| p.to)
        };
        assert_eq!((to(5, Target::Next), to(6, Target::Next)), (Some(6), None));
        assert_eq!((to(4, Target::Prev), to(3, Target::Next)), (None, None));
        assert_eq!((to(6, Target::NextOnOutput), to(1, Target::PrevOnOutput)), (Some(4), Some(3)));
        // Nothing with windows on the second one, and the ones of the first are not its own.
        assert_eq!(to(5, Target::SwipePrev), None);
        assert_eq!(to(2, Target::Number(6)), Some(6));
    }

    #[test]
    fn any_state_of_the_shell_is_a_topic() {
        let mut r = crate::garbage::Rng::new(9);
        for _ in 0..500 {
            let mut v = split();
            crate::garbage::mangle(&mut v, &mut r, 8);
            topic(&v, (r.one_in(2), r.one_in(2)));
            workspaces(&v);
        }
    }
}
