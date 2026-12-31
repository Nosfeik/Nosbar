//! Notification policy (Ajustes → Notificaciones): do not disturb (manual,
//! by schedule, automatic in fullscreen or while the screen is shared),
//! per-app rules and grouping of the notification center. Pure logic; the
//! server in `notifications.rs` holds the state.
//!
//! Screen sharing on X11 has no system-wide signal (browsers and Zoom grab
//! the screen with plain X requests, no PipeWire node). The heuristic is the
//! sharing indicator window those apps map while sharing, read from the i3
//! tree the `i3` service already refreshes on every window event (titles
//! included), so it costs no polling:
//! - Chromium, Chrome, Brave, Edge, Vivaldi: "<site> is sharing your screen."
//!   / "… está compartiendo tu pantalla." (also "a window", "a tab").
//! - Firefox: the "Sharing Indicator" / "Indicador de compartir" window.
//! - Zoom: its `as_toolbar` sharing toolbar.
//! - OBS while recording or streaming has no window signal; not covered.

use serde_json::Value;

/// Saved notifications (history) kept across restarts.
pub const HISTORY_MAX: usize = 100;
/// Popups the notch shows at once.
pub const NOTCH_STACK: usize = 3;
/// An app's notifications fold into one group above this count.
pub const GROUP_OVER: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rule {
    #[default]
    Normal,
    /// Straight to the history, never a popup.
    Mute,
    /// Shows its popup even with do not disturb on, first in the stack.
    High,
}

impl Rule {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "normal" => Some(Self::Normal),
            "mute" => Some(Self::Mute),
            "high" => Some(Self::High),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Mute => "mute",
            Self::High => "high",
        }
    }
}

/// Characters an app name can't carry inside the rules string.
fn clean_app(app: &str) -> String {
    app.chars()
        .filter(|c| !matches!(c, ',' | '=' | '\n' | '\r'))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// `notifications.rules`: "Discord=mute, Slack=high". Unknown rules and empty
/// names are skipped; the last rule of an app wins.
pub fn parse_rules(s: &str) -> Vec<(String, Rule)> {
    let mut out: Vec<(String, Rule)> = Vec::new();
    for part in s.split(',') {
        let Some((app, rule)) = part.split_once('=') else { continue };
        let app = clean_app(app);
        let Some(rule) = Rule::parse(rule) else { continue };
        if app.is_empty() {
            continue;
        }
        out.retain(|(a, _)| !a.eq_ignore_ascii_case(&app));
        if rule != Rule::Normal {
            out.push((app, rule));
        }
    }
    out
}

pub fn format_rules(rules: &[(String, Rule)]) -> String {
    rules
        .iter()
        .filter(|(_, r)| *r != Rule::Normal)
        .map(|(a, r)| format!("{a}={}", r.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The rules string with `app` set to `rule` (Normal removes it).
pub fn with_rule(rules: &str, app: &str, rule: Rule) -> String {
    let app = clean_app(app);
    let mut list = parse_rules(rules);
    list.retain(|(a, _)| !a.eq_ignore_ascii_case(&app));
    if rule != Rule::Normal && !app.is_empty() {
        list.push((app, rule));
    }
    format_rules(&list)
}

pub fn rule_for(rules: &[(String, Rule)], app: &str) -> Rule {
    let app = app.trim();
    rules
        .iter()
        .find(|(a, _)| a.eq_ignore_ascii_case(app))
        .map_or(Rule::Normal, |(_, r)| *r)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Popup time when the app doesn't ask for one.
    pub timeout_ms: u64,
    /// Do not disturb every day between these minutes of the day.
    pub schedule: Option<(u16, u16)>,
    pub auto_fullscreen: bool,
    pub auto_sharing: bool,
    pub rules: Vec<(String, Rule)>,
    /// Popups on screen at once; the rest wait their turn.
    pub stack: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            timeout_ms: 5000,
            schedule: None,
            auto_fullscreen: false,
            auto_sharing: false,
            rules: Vec::new(),
            stack: usize::MAX,
        }
    }
}

/// What the rest of the desktop is doing (from the i3 service).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub fullscreen: bool,
    pub sharing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Manual,
    Schedule,
    Fullscreen,
    Sharing,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Schedule => "schedule",
            Self::Fullscreen => "fullscreen",
            Self::Sharing => "sharing",
        }
    }
}

/// `from == to` is an empty window. Wraps past midnight (22 → 7).
pub fn in_window(now: u16, from: u16, to: u16) -> bool {
    match from.cmp(&to) {
        std::cmp::Ordering::Equal => false,
        std::cmp::Ordering::Less => (from..to).contains(&now),
        std::cmp::Ordering::Greater => now >= from || now < to,
    }
}

/// Minutes from `now` to the next schedule edge (1..=1440).
pub fn minutes_to_edge(now: u16, from: u16, to: u16) -> u16 {
    let until = |edge: u16| (edge + 1440 - now % 1440 - 1) % 1440 + 1;
    until(from).min(until(to))
}

/// Why do not disturb is on, or None. Manual wins, then the schedule.
pub fn dnd_reason(manual: bool, cfg: &Config, ctx: Context, now_min: u16) -> Option<Reason> {
    if manual {
        Some(Reason::Manual)
    } else if cfg.schedule.is_some_and(|(f, t)| in_window(now_min, f, t)) {
        Some(Reason::Schedule)
    } else if cfg.auto_sharing && ctx.sharing {
        Some(Reason::Sharing)
    } else if cfg.auto_fullscreen && ctx.fullscreen {
        Some(Reason::Fullscreen)
    } else {
        None
    }
}

/// Does a new notification get a popup? `urgent` = the bar's own warnings
/// (low battery) and answers (a take that was thrown away), which do not wait
/// for do not disturb.
pub fn shows_popup(rule: Rule, dnd: Option<Reason>, urgent: bool) -> bool {
    match rule {
        Rule::Mute => false,
        Rule::High => true,
        Rule::Normal => urgent || dnd.is_none(),
    }
}

// ---------------------------------------------------------------- sharing

/// A window that only exists while an app shares the screen.
pub fn is_share_indicator(class: &str, instance: &str, title: &str) -> bool {
    let class = class.to_ascii_lowercase();
    let t = title.to_lowercase();
    if instance == "as_toolbar" || (class == "zoom" && t == "as_toolbar") {
        return true;
    }
    // Browser windows of a page end in " - <browser>" / " — Mozilla Firefox",
    // so a page titled "x is sharing your screen" never matches.
    const PAGE_SUFFIXES: &[&str] = &[
        "google chrome", "chromium", "brave", "microsoft edge", "vivaldi", "opera", "mozilla firefox", "librewolf", "floorp",
    ];
    if PAGE_SUFFIXES.iter().any(|s| t.trim_end().ends_with(s)) {
        return false;
    }
    if class.contains("firefox") || class.contains("librewolf") || class.contains("floorp") {
        // The indicator is its own toplevel, not a browser ("Navigator") window.
        return instance != "Navigator" && (t.contains("sharing indicator") || t.contains("indicador de compartir"));
    }
    // Chromium family only: the floating "Stop sharing" bar.
    const CHROMIUM: &[&str] = &["chrome", "chromium", "brave", "edge", "vivaldi", "opera"];
    if !CHROMIUM.iter().any(|c| class.contains(c)) {
        return false;
    }
    (t.contains(" is sharing ") && (t.contains("your screen") || t.contains("a window") || t.contains("a tab") || t.contains("this tab")))
        || (t.contains("está compartiendo") && (t.contains("pantalla") || t.contains("ventana") || t.contains("pestaña")))
}

/// Any window in the i3 tree is a sharing indicator.
pub fn sharing_in_tree(node: &Value) -> bool {
    let props = &node["window_properties"];
    if node["window"].is_u64()
        && is_share_indicator(
            props["class"].as_str().unwrap_or(""),
            props["instance"].as_str().unwrap_or(""),
            node["name"].as_str().or_else(|| props["title"].as_str()).unwrap_or(""),
        )
    {
        return true;
    }
    ["nodes", "floating_nodes"]
        .iter()
        .filter_map(|k| node[*k].as_array())
        .flatten()
        .any(sharing_in_tree)
}

// ---------------------------------------------------------------- grouping

#[derive(Debug, PartialEq)]
pub enum Item<'a> {
    One(&'a Value),
    /// In list order, shown where the app's first notification is.
    Group { app: String, items: Vec<&'a Value> },
}

/// The center list (in display order) with apps of more than `over`
/// notifications folded into one group.
pub fn group<'a>(list: &[&'a Value], over: usize) -> Vec<Item<'a>> {
    let app = |n: &Value| n["app_name"].as_str().unwrap_or("").trim().to_owned();
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for n in list {
        *counts.entry(app(n).to_lowercase()).or_default() += 1;
    }
    let mut out: Vec<Item<'a>> = Vec::new();
    let mut slot: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for n in list {
        let name = app(n);
        let key = name.to_lowercase();
        if key.is_empty() || counts[&key] <= over {
            out.push(Item::One(n));
            continue;
        }
        match slot.get(&key) {
            Some(&i) => {
                if let Item::Group { items, .. } = &mut out[i] {
                    items.push(n);
                }
            }
            None => {
                slot.insert(key, out.len());
                out.push(Item::Group { app: name, items: vec![n] });
            }
        }
    }
    out
}

/// Stable id of a group for the "expanded" UI state.
pub fn group_id(app: &str) -> i64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.to_lowercase().hash(&mut h);
    (h.finish() >> 2) as i64 | 1
}

/// Apps seen in the history plus those with a rule, sorted, no duplicates.
pub fn known_apps(list: &[Value], rules: &[(String, Rule)]) -> Vec<String> {
    let mut apps: Vec<String> = Vec::new();
    let names = list
        .iter()
        .filter_map(|n| n["app_name"].as_str())
        .map(str::trim)
        .chain(rules.iter().map(|(a, _)| a.as_str()));
    for a in names {
        let a = clean_app(a);
        if !a.is_empty() && !apps.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
            apps.push(a);
        }
    }
    apps.sort_by_key(|a| a.to_lowercase());
    apps
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rules_parse_format_and_edit() {
        let r = parse_rules(" Discord = mute ,Slack=high, x=bogus, =mute, Discord=high, Telegram=normal");
        assert_eq!(r, vec![("Slack".into(), Rule::High), ("Discord".into(), Rule::High)]);
        assert_eq!(format_rules(&r), "Slack=high, Discord=high");
        assert_eq!(rule_for(&r, "discord"), Rule::High);
        assert_eq!(rule_for(&r, "Firefox"), Rule::Normal);
        let s = with_rule("Slack=high", "Spot,ify=", Rule::Mute);
        assert_eq!(s, "Slack=high, Spotify=mute");
        assert_eq!(with_rule(&s, "slack", Rule::Normal), "Spotify=mute");
        assert_eq!(parse_rules(""), vec![]);
    }

    #[test]
    fn schedule_window_wraps_midnight() {
        let h = |x: u16| x * 60;
        assert!(in_window(h(23), h(22), h(7)));
        assert!(in_window(h(3), h(22), h(7)));
        assert!(!in_window(h(7), h(22), h(7)));
        assert!(!in_window(h(12), h(22), h(7)));
        assert!(in_window(h(13), h(13), h(14)));
        assert!(!in_window(h(14), h(13), h(14)));
        assert!(!in_window(h(5), h(5), h(5)));
        assert_eq!(minutes_to_edge(h(21) + 30, h(22), h(7)), 30);
        assert_eq!(minutes_to_edge(h(22), h(22), h(7)), 9 * 60);
        assert_eq!(minutes_to_edge(h(6) + 59, h(22), h(7)), 1);
        assert_eq!(minutes_to_edge(h(5), h(5), h(5)), 1440);
    }

    #[test]
    fn dnd_reasons_and_popups() {
        let cfg = Config { schedule: Some((22 * 60, 7 * 60)), auto_fullscreen: true, auto_sharing: true, ..Config::default() };
        // Built-in: only the manual switch.
        let fs0 = Context { fullscreen: true, sharing: true };
        assert_eq!(dnd_reason(false, &Config::default(), fs0, 23 * 60), None);
        let idle = Context::default();
        let fs = Context { fullscreen: true, sharing: false };
        let share = Context { fullscreen: true, sharing: true };
        assert_eq!(dnd_reason(false, &cfg, idle, 600), None);
        assert_eq!(dnd_reason(true, &cfg, idle, 600), Some(Reason::Manual));
        assert_eq!(dnd_reason(false, &cfg, idle, 23 * 60), Some(Reason::Schedule));
        assert_eq!(dnd_reason(false, &cfg, fs, 600), Some(Reason::Fullscreen));
        assert_eq!(dnd_reason(false, &cfg, share, 600), Some(Reason::Sharing));
        let off = Config { auto_fullscreen: false, auto_sharing: false, schedule: None, ..cfg };
        assert_eq!(dnd_reason(false, &off, share, 23 * 60), None);

        assert!(shows_popup(Rule::Normal, None, false));
        assert!(!shows_popup(Rule::Normal, Some(Reason::Fullscreen), false));
        assert!(shows_popup(Rule::Normal, Some(Reason::Manual), true));
        assert!(shows_popup(Rule::High, Some(Reason::Manual), false));
        assert!(!shows_popup(Rule::Mute, None, true));
    }

    #[test]
    fn sharing_indicators() {
        assert!(is_share_indicator("Google-chrome", "google-chrome", "meet.google.com is sharing your screen."));
        assert!(is_share_indicator("Brave-browser", "brave-browser", "teams.microsoft.com está compartiendo tu pantalla."));
        assert!(is_share_indicator("firefox", "Toolkit", "Firefox — Sharing Indicator"));
        assert!(is_share_indicator("zoom", "as_toolbar", "as_toolbar"));
        assert!(!is_share_indicator("firefox", "Navigator", "How sharing works - Mozilla Firefox"));
        assert!(!is_share_indicator("kitty", "kitty", "vim notes"));
        assert!(!is_share_indicator("Google-chrome", "google-chrome", "Who is sharing a flat? - Google Chrome"));
        // Pages and other apps whose title only looks like the indicator.
        assert!(!is_share_indicator("Google-chrome", "google-chrome", "Bob is sharing your screen. - Google Chrome"));
        assert!(!is_share_indicator("Brave-browser", "brave-browser", "Ana está compartiendo tu pantalla - Brave"));
        assert!(!is_share_indicator("kitty", "kitty", "meet.google.com is sharing your screen."));
        assert!(!is_share_indicator("firefox", "Navigator", "Sharing Indicator — Mozilla Firefox"));
        assert!(!is_share_indicator("firefox", "Navigator", "Sharing indicator"));
        let tree = json!({"nodes": [{"type": "workspace", "nodes": [
            {"window": 1, "name": "x", "window_properties": {"class": "kitty"}}],
            "floating_nodes": [{"nodes": [{"window": 2, "name": "meet.google.com is sharing your screen.",
                "window_properties": {"class": "Chromium"}}]}]}]});
        assert!(sharing_in_tree(&tree));
        assert!(!sharing_in_tree(&json!({"nodes": [{"window": 1, "name": "x"}]})));
    }

    #[test]
    fn groups_apps_over_three() {
        let n = |id: u32, app: &str| json!({"id": id, "app_name": app});
        let list = [n(9, "Discord"), n(8, "Firefox"), n(7, "discord"), n(6, "Discord"), n(5, "Firefox"), n(4, "Discord"), n(3, "")];
        let refs: Vec<&Value> = list.iter().collect();
        let g = group(&refs, GROUP_OVER);
        assert_eq!(g.len(), 4);
        match &g[0] {
            Item::Group { app, items } => {
                assert_eq!(app, "Discord");
                assert_eq!(items.iter().map(|v| v["id"].as_u64().unwrap()).collect::<Vec<_>>(), [9, 7, 6, 4]);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(g[1], Item::One(&list[1]));
        assert_eq!(g[3], Item::One(&list[6]));
        // Three of an app stay single.
        let few: Vec<&Value> = list[..4].iter().collect();
        assert!(group(&few, GROUP_OVER).iter().all(|i| matches!(i, Item::One(_))));
        assert_eq!(group_id("Discord"), group_id("discord"));
        assert_ne!(group_id("Discord"), 0);
    }

    #[test]
    fn known_apps_merge_history_and_rules() {
        let list = [json!({"app_name": "firefox"}), json!({"app_name": "Discord"}), json!({"app_name": " "})];
        let rules = parse_rules("discord=mute, Slack=high");
        assert_eq!(known_apps(&list, &rules), ["Discord", "firefox", "Slack"]);
    }

    #[test]
    fn garbage_rules_and_trees() {
        for text in crate::garbage::texts_like("Discord=mute, Slack = high, ñ=normal", 300) {
            parse_rules(&format_rules(&parse_rules(&text)));
            is_share_indicator(&text, &text, &text);
        }
    }
}
