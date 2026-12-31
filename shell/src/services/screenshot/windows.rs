//! Window mode of the capture bar: the windows i3 shows right now, read from
//! its layout tree (GET_TREE), so a click picks the window under the pointer
//! on the frozen screen.

use serde_json::Value;

use super::geom::Rect;

fn rect(n: &Value) -> Option<Rect> {
    let r = &n["rect"];
    let v = |k: &str| r[k].as_i64().map(|v| v as i32);
    Some(Rect::new(v("x")?, v("y")?, v("width")?, v("height")?)).filter(|r| !r.is_empty())
}

fn list<'a>(n: &'a Value, key: &str) -> &'a [Value] {
    n[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// The child shown first: what is visible in a tabbed or stacked container
/// and the visible workspace of an output.
fn focused<'a>(n: &'a Value, children: &'a [Value]) -> Option<&'a Value> {
    let id = n["focus"].as_array().and_then(|f| f.first()).and_then(Value::as_u64);
    children
        .iter()
        .find(|c| id.is_some() && c["id"].as_u64() == id)
        .or_else(|| children.first())
}

/// Windows under `n` that can be seen, in tree order.
fn shown(n: &Value, out: &mut Vec<Rect>) {
    if n["window"].as_u64().is_some() {
        out.extend(rect(n));
        return;
    }
    let kids = list(n, "nodes");
    match n["layout"].as_str() {
        // Only the open tab: the others share its place.
        Some("tabbed" | "stacked") => {
            if let Some(k) = focused(n, kids) {
                shown(k, out);
            }
        }
        _ => kids.iter().for_each(|k| shown(k, out)),
    }
}

fn fullscreen(n: &Value, mode: i64, out: &mut Vec<Rect>) {
    // i3 marks every workspace as fullscreen in its output: not a window.
    if n["type"] != "workspace" && n["fullscreen_mode"].as_i64() == Some(mode) {
        shown(n, out);
        return;
    }
    for k in list(n, "nodes").iter().chain(list(n, "floating_nodes")) {
        fullscreen(k, mode, out);
    }
}

/// Visible windows (root coordinates) with the one on top first: a
/// fullscreen window, then the floating ones (i3 keeps the raised one last),
/// then the tiled ones of the workspace each output shows.
pub fn visible(tree: &Value) -> Vec<Rect> {
    let mut out = Vec::new();
    fullscreen(tree, 2, &mut out);
    for output in list(tree, "nodes") {
        if output["type"] != "output" || output["name"] == "__i3" {
            continue;
        }
        let Some(content) = list(output, "nodes").iter().find(|n| n["name"] == "content") else {
            continue;
        };
        let Some(ws) = focused(content, list(content, "nodes")) else {
            continue;
        };
        fullscreen(ws, 1, &mut out);
        for f in list(ws, "floating_nodes").iter().rev() {
            shown(f, &mut out);
        }
        shown(ws, &mut out);
    }
    let mut seen = Vec::with_capacity(out.len());
    for r in out {
        if !seen.contains(&r) {
            seen.push(r);
        }
    }
    seen
}

/// The window under (x, y), if any.
pub fn at(windows: &[Rect], x: i32, y: i32) -> Option<Rect> {
    windows.iter().find(|r| r.contains(x, y)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn win(id: u64, x: i32, y: i32, w: i32, h: i32) -> Value {
        json!({"id": id, "window": id * 100, "nodes": [], "floating_nodes": [],
               "rect": {"x": x, "y": y, "width": w, "height": h}})
    }

    fn tree() -> Value {
        let tabs = json!({"id": 20, "layout": "tabbed", "focus": [22, 21], "window": null,
            "rect": {"x": 1280, "y": 0, "width": 1280, "height": 1600},
            "nodes": [win(21, 1280, 30, 1280, 1570), win(22, 1280, 30, 1280, 1570)]});
        let ws1 = json!({"id": 10, "type": "workspace", "fullscreen_mode": 1, "layout": "splith", "window": null,
            "nodes": [win(11, 0, 0, 1280, 1600), tabs],
            "floating_nodes": [
                {"id": 30, "type": "floating_con", "nodes": [win(31, 100, 100, 400, 300)]},
                {"id": 32, "type": "floating_con", "nodes": [win(33, 300, 200, 400, 300)]}
            ]});
        let ws2 = json!({"id": 12, "type": "workspace", "fullscreen_mode": 1, "layout": "splith",
            "nodes": [win(13, 0, 0, 2560, 1600)], "floating_nodes": []});
        let ws3 = json!({"id": 40, "type": "workspace", "fullscreen_mode": 1, "layout": "splitv", "focus": [41],
            "nodes": [win(41, 2560, 0, 1920, 1080)], "floating_nodes": []});
        json!({"id": 1, "type": "root", "nodes": [
            {"id": 2, "type": "output", "name": "__i3", "nodes": [
                {"id": 3, "type": "con", "name": "content", "nodes": [
                    {"id": 4, "type": "workspace", "fullscreen_mode": 1, "nodes": [win(5, 0, 0, 800, 600)], "floating_nodes": []}
                ]}
            ]},
            {"id": 6, "type": "output", "name": "eDP-1", "nodes": [
                {"id": 7, "type": "dockarea", "name": "topdock", "nodes": []},
                {"id": 8, "type": "con", "name": "content", "focus": [10, 12], "nodes": [ws2, ws1]}
            ]},
            {"id": 9, "type": "output", "name": "HDMI-1", "nodes": [
                {"id": 14, "type": "con", "name": "content", "focus": [40], "nodes": [ws3]}
            ]}
        ]})
    }

    #[test]
    fn only_what_each_output_shows_with_floating_on_top() {
        let v = visible(&tree());
        assert_eq!(
            v,
            vec![
                Rect::new(300, 200, 400, 300), // raised last: on top
                Rect::new(100, 100, 400, 300),
                Rect::new(0, 0, 1280, 1600),
                Rect::new(1280, 30, 1280, 1570), // the open tab only
                Rect::new(2560, 0, 1920, 1080),
            ]
        );
        // The hidden workspace (13) and the scratchpad (5) are not there.
        assert!(!v.contains(&Rect::new(0, 0, 2560, 1600)));
        assert!(!v.contains(&Rect::new(0, 0, 800, 600)));
    }

    #[test]
    fn click_picks_the_window_on_top() {
        let v = visible(&tree());
        assert_eq!(at(&v, 350, 250), Some(Rect::new(300, 200, 400, 300)));
        assert_eq!(at(&v, 150, 150), Some(Rect::new(100, 100, 400, 300)));
        assert_eq!(at(&v, 50, 1500), Some(Rect::new(0, 0, 1280, 1600)));
        assert_eq!(at(&v, 2000, 900), Some(Rect::new(1280, 30, 1280, 1570)));
        assert_eq!(at(&v, 3000, 1200), None); // under the smaller monitor
        assert_eq!(at(&[], 1, 1), None);
    }

    #[test]
    fn fullscreen_covers_its_workspace() {
        let mut t = tree();
        t["nodes"][1]["nodes"][1]["nodes"][1]["nodes"][0]["fullscreen_mode"] = json!(1);
        let v = visible(&t);
        assert_eq!(v[0], Rect::new(0, 0, 1280, 1600));
        assert_eq!(at(&v, 350, 250), Some(Rect::new(0, 0, 1280, 1600)));
        assert_eq!(visible(&Value::Null), Vec::<Rect>::new());
    }
}
