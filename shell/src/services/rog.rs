//! asusd on the system bus. Reads tolerate unavailable firmware attributes;
//! writes are allowlisted and revalidated against fresh firmware limits.
use crate::settings::tr;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::proxy::CacheProperties;

const DEST: &str = "xyz.ljones.Asusd";
const ROOT: &str = "/xyz/ljones";
const PLATFORM: &str = "xyz.ljones.Platform";
const ARMOURY: &str = "xyz.ljones.AsusArmoury";
const AURA: &str = "xyz.ljones.Aura";
const ATTRS: &[&str] = &[
    "panel_overdrive",
    "gpu_mux_mode",
    "dgpu_disable",
    "nv_base_tgp",
    "nv_dynamic_boost",
    "nv_temp_target",
    "nv_tgp",
    "ppt_pl1_spl",
    "ppt_pl2_sppt",
    "ppt_pl3_fppt",
];
static ACCESS: Mutex<()> = Mutex::new(());
type Eight = (u8, u8, u8, u8, u8, u8, u8, u8);
type RawCurve = (String, Eight, Eight, bool);
type Led = (u32, u32, (u8, u8, u8), (u8, u8, u8), String, String);

pub fn profile_name(id: u32) -> String {
    // rog-platform/src/platform.rs PlatformProfile, also checked with asusctl profile get/list.
    match id {
        0 => tr("Equilibrado", "Balanced").into(),
        1 => tr("Rendimiento", "Performance").into(),
        2 => tr("Silencioso", "Quiet").into(),
        3 => tr("Bajo consumo", "Low power").into(),
        4 => tr("Personalizado", "Custom").into(),
        _ => crate::i18n::with(tr("Perfil {}", "Profile {}"), &id),
    }
}
/// Firmware sometimes appends the board identifier twice to product_name.
pub fn model_name(product: &str) -> String {
    let product = product.trim();
    if let Some((name, board)) = product.rsplit_once('_') {
        if name.split_whitespace().last() == Some(board) {
            return name.into();
        }
    }
    product.into()
}
fn eight(v: &[u8]) -> Eight {
    (v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7])
}
/// Least power of a point of a curve (0..=255). asusd and the driver only ask
/// that it does not go down, so eight zeros would pass: this climbs from 70°
/// to 40 % at 100°, where the quietest factory curves end. The last point
/// counts for anything hotter.
pub fn least_pwm(point: usize, temp: u8) -> u8 {
    let temp = if point >= 7 { 100 } else { temp.min(100) };
    (u32::from(temp.saturating_sub(70)) * 102 / 30) as u8
}
fn validated_curve(v: &Value) -> Result<RawCurve, String> {
    let read = |key: &str| -> Result<Vec<u8>, String> {
        let a = v[key]
            .as_array()
            .filter(|a| a.len() == 8)
            .ok_or_else(|| tr(tr("La curva requiere ocho puntos", "The curve needs eight points"), "The curve needs eight points"))?;
        a.iter()
            .map(|n| {
                n.as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(|| tr("Temperatura y PWM deben estar entre 0 y 255", "Temperature and PWM must be between 0 and 255").into())
            })
            .collect()
    };
    let temp = read("temp")?;
    let pwm = read("pwm")?;
    if temp.windows(2).any(|w| w[0] >= w[1]) {
        return Err(tr("Las temperaturas deben ser estrictamente crecientes", "Each temperature must be higher than the one before").into());
    }
    if pwm.windows(2).any(|w| w[0] > w[1]) || (0..8).any(|i| pwm[i] < least_pwm(i, temp[i])) {
        return Err(tr("Muy poca ventilación en caliente", "Too little cooling when hot").into());
    }
    Ok((
        v["name"].as_str().ok_or_else(|| tr(tr("Ventilador inválido", "Invalid fan"), "Invalid fan"))?.into(),
        eight(&pwm),
        eight(&temp),
        v["enabled"].as_bool().ok_or_else(|| tr(tr("Estado inválido", "Invalid state"), "Invalid state"))?,
    ))
}
fn fresh<'a>(c: &'a Connection, path: &'a str, interface: &'a str) -> zbus::Result<Proxy<'a>> {
    zbus::blocking::proxy::Builder::new(c)
        .destination(DEST)?
        .path(path)?
        .interface(interface)?
        .cache_properties(CacheProperties::No)
        .build()
}
fn prop<T>(p: &Proxy<'_>, name: &str) -> Option<T>
where
    T: TryFrom<zbus::zvariant::OwnedValue>,
    T::Error: Into<zbus::Error>,
{
    p.get_property(name).ok()
}
/// The charge limits the firmware honors: with any other one it charges to
/// 100 % and says nothing (`charge_control_end_threshold` keeps the number).
pub const CHARGE_LIMITS: [i64; 3] = [60, 80, 100];

/// asusd gives every keyboard the static mode and its color, a white one
/// and a model it doesn't know too. Those with colors can also cycle them.
fn takes_colour(modes: &[u32]) -> bool {
    const STATIC: u32 = 0;
    const RAINBOW_CYCLE: u32 = 2;
    modes.contains(&STATIC) && modes.contains(&RAINBOW_CYCLE)
}
fn aura_path(c: &Connection) -> Option<String> {
    let p = fresh(c, "/xyz/ljones/aura", "org.freedesktop.DBus.Introspectable").ok()?;
    let xml: String = p.call("Introspect", &()).ok()?;
    xml.split("<node name=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .find(|s| !s.contains('/'))
        .map(|s| format!("/xyz/ljones/aura/{s}"))
}
fn bytes(v: Eight) -> [u8; 8] {
    [v.0, v.1, v.2, v.3, v.4, v.5, v.6, v.7]
}
fn curve(raw: RawCurve) -> Value {
    let pwm = bytes(raw.1);
    let temp = bytes(raw.2);
    json!({"name":raw.0,"pwm":pwm,"temp":temp,"enabled":raw.3})
}
/// No X11 dependency: content-addressed SVG, rasterized by the engine at its actual scale.
pub fn chart_path(fan: &Value) -> Option<String> {
    let temp = fan["temp"].as_array()?;
    let pwm = fan["pwm"].as_array()?;
    if temp.len() != 8 || pwm.len() != 8 {
        return None;
    }
    let points = temp
        .iter()
        .zip(pwm)
        .map(|(t, p)| {
            format!(
                "{:.1},{:.1}",
                12.0 + (t.as_f64().unwrap_or(30.0) - 30.0).clamp(0.0, 70.0) / 70.0 * 184.0,
                62.0 - p.as_f64().unwrap_or(0.0).clamp(0.0, 255.0) / 255.0 * 54.0
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    points.hash(&mut hash);
    let fg = crate::theme::fg();
    fg.hash(&mut hash);
    let fg = format!("#{:02x}{:02x}{:02x}", fg.r, fg.g, fg.b);
    let dir = super::util::cache_dir().join("rog");
    let path = dir.join(format!("{:016x}.svg", hash.finish()));
    if !path.exists() {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="208" height="76" viewBox="0 0 208 76"><path d="M12 8V62H196 M12 35H196 M104 8V62" fill="none" stroke="{fg}" stroke-opacity=".12"/><polyline points="{points}" fill="none" stroke="{fg}" stroke-width="2" stroke-linejoin="round"/>{}</svg>"##,
            points
                .split(' ')
                .map(|p| {
                    let (x, y) = p.split_once(',').unwrap();
                    format!(r##"<circle cx="{x}" cy="{y}" r="2.5" fill="{fg}"/>"##)
                })
                .collect::<String>()
        );
        crate::settings::write_atomic(&path, svg).ok()?;
    }
    Some(path.to_string_lossy().into_owned())
}
fn snapshot(c: &Connection) -> zbus::Result<Value> {
    let p = fresh(c, ROOT, PLATFORM)?;
    // Use a required property as the availability probe (no auto-starting command).
    let profile: u32 = p.get_property("PlatformProfile")?;
    let choices = prop::<Vec<u32>>(&p, "PlatformProfileChoices").unwrap_or_default();
    let ppt = prop::<bool>(&p, "EnablePptGroup").unwrap_or(false);
    let mut attrs = serde_json::Map::new();
    for name in ATTRS {
        let path = format!("{ROOT}/asus_armoury/{name}");
        if let Ok(a) = fresh(c, &path, ARMOURY) {
            let current = prop::<i32>(&a, "CurrentValue");
            let min = prop::<i32>(&a, "MinValue");
            let max = prop::<i32>(&a, "MaxValue");
            let possible = prop::<Vec<i32>>(&a, "PossibleValues").unwrap_or_default();
            attrs.insert((*name).into(),json!({"value":current,"min":min,"max":max,"possible":possible,
                "step":prop::<i32>(&a,"ScalarIncrement").filter(|n| *n>0).unwrap_or(1),
                "writable": !matches!(*name,"gpu_mux_mode"|"dgpu_disable"|"nv_base_tgp") && current.is_some(),
                "hint":if current.is_none() {tr("Lectura no disponible; grupo PPT desactivado o firmware sin soporte", "No reading; the PPT group is off or the firmware doesn't support it")} else {""}}));
        };
    }
    let keyboard = aura_path(c).and_then(|path| {
        let a = fresh(c,&path,AURA).ok()?;
        let led = prop::<Led>(&a,"LedModeData");
        let modes = prop::<Vec<u32>>(&a,"SupportedBasicModes").unwrap_or_default();
        Some(json!({"path":path,"brightness":prop::<u32>(&a,"Brightness"),
            "levels":prop::<Vec<u32>>(&a,"SupportedBrightness").unwrap_or_default(),
            "static_colour":takes_colour(&modes) && led.is_some(),
            "colour":led.map(|l| [l.2.0,l.2.1,l.2.2])}))
    });
    let fans = fresh(c, ROOT, "xyz.ljones.FanCurves")
        .ok()
        .and_then(|f| f.call::<_, _, Vec<RawCurve>>("FanCurveData", &profile).ok())
        .map(|curves| {
            curves
                .into_iter()
                .map(|r| {
                    let mut v = curve(r);
                    v["chart_path"] = json!(chart_path(&v));
                    v
                })
                .collect::<Vec<_>>()
        });
    Ok(
        json!({"available":true,"model":model_name(&std::fs::read_to_string("/sys/class/dmi/id/product_name").unwrap_or_else(|_|"ROG".into())),
        "profile":profile,"profile_name":profile_name(profile),"profiles":choices.into_iter().map(|id|json!({"id":id,"name":profile_name(id)})).collect::<Vec<_>>(),
        "on_ac":prop::<u32>(&p,"PlatformProfileOnAc"),"on_battery":prop::<u32>(&p,"PlatformProfileOnBattery"),
        "auto_ac":prop::<bool>(&p,"ChangePlatformProfileOnAc"),"auto_battery":prop::<bool>(&p,"ChangePlatformProfileOnBattery"),
        "charge_limit":prop::<u8>(&p,"ChargeControlEndThreshold"),"ppt_enabled":ppt,"keyboard":keyboard,"attrs":attrs,"fans":fans,"error":null}),
    )
}
pub fn read_topic() -> Value {
    let _guard = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
    Connection::system()
        .and_then(|c| snapshot(&c))
        .unwrap_or_else(|_| json!({"available":false}))
}
pub fn refresh() {
    crate::bus::publish("rog", &read_topic());
}
/// The last time the bar asked for a profile, here or in power-profiles-daemon.
static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
pub(super) fn asked() {
    *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}
/// Whether a new profile came from outside: Fn+F5, which the kernel answers.
/// On GNOME no shortcut runs `rog osd`.
fn from_outside(before: &Value, now: &Value, asked: Option<Duration>) -> bool {
    before.is_u64() && now.is_u64() && before != now && asked.is_none_or(|t| t > Duration::from_secs(2))
}
fn profile_osd() {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    crate::bus::publish("osd", &json!({"kind": "profile", "seq": SEQ.fetch_add(1, Ordering::Relaxed) + 1}));
}
// The listener owns a separate connection: register two narrow bus rules rather
// than waking for unrelated system traffic. The iterator is installed first.
fn signals(c: &Connection) -> zbus::Result<MessageIterator> {
    let messages = MessageIterator::from(c);
    let dbus = zbus::blocking::fdo::DBusProxy::new(c)?;
    dbus.add_match_rule(
        zbus::MatchRule::builder()
            .msg_type(zbus::MessageType::Signal)
            .sender(DEST)?
            .interface("org.freedesktop.DBus.Properties")?
            .member("PropertiesChanged")?
            .path_namespace(ROOT)?
            .build(),
    )?;
    dbus.add_match_rule(
        zbus::MatchRule::builder()
            .msg_type(zbus::MessageType::Signal)
            .sender("org.freedesktop.DBus")?
            .interface("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .add_arg(DEST)?
            .build(),
    )?;
    Ok(messages)
}
pub fn start() {
    std::thread::Builder::new()
        .name("rog".into())
        .spawn(|| {
            let Ok(c) = Connection::system() else {
                crate::bus::publish("rog", &json!({"available":false}));
                return;
            };
            // Subscribe before the first read. Include NameOwnerChanged for daemon restarts.
            let Ok(signals) = signals(&c) else {
                refresh();
                return;
            };
            refresh();
            for msg in signals.flatten() {
                let h = msg.header();
                let relevant = h.path().is_some_and(|p| p.as_str().starts_with(ROOT))
                    && h.member()
                        .is_some_and(|m| m.as_str() == "PropertiesChanged");
                let owner = h.member().is_some_and(|m| m.as_str() == "NameOwnerChanged")
                    && msg
                        .body()
                        .deserialize::<(String, String, String)>()
                        .is_ok_and(|v| v.0 == DEST);
                if relevant || owner {
                    let last = crate::bus::last("rog").and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or_default();
                    let now = read_topic();
                    crate::bus::publish("rog", &now);
                    let asked = ASKED.lock().unwrap_or_else(|e| e.into_inner()).map(|t| t.elapsed());
                    if crate::session::full() && from_outside(&last["profile"], &now["profile"], asked) {
                        profile_osd();
                    }
                }
            }
            crate::bus::publish("rog", &json!({"available":false}));
        })
        .expect("start rog service");
}
fn number(s: &str) -> Result<u32, String> {
    s.parse().map_err(|_| tr("Valor numérico inválido", "Invalid number").into())
}
fn allowed_profile(p: &Proxy<'_>, s: &str) -> Result<u32, String> {
    let id = number(s)?;
    if prop::<Vec<u32>>(p, "PlatformProfileChoices")
        .unwrap_or_default()
        .contains(&id)
    {
        Ok(id)
    } else {
        Err(tr("Perfil no disponible", "Profile not available").into())
    }
}
fn valid_attr(name: &str, a: &Value, value: i32) -> bool {
    if !ATTRS.contains(&name)
        || matches!(name, "gpu_mux_mode" | "dgpu_disable" | "nv_base_tgp")
        || a["value"].as_i64().is_none()
    {
        return false;
    }
    let possible = a["possible"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if !possible.is_empty() {
        return possible.iter().any(|v| v.as_i64() == Some(value as i64));
    }
    let (Some(min), Some(max)) = (a["min"].as_i64(), a["max"].as_i64()) else {
        return false;
    };
    min >= 0
        && max > min
        && (min..=max).contains(&(value as i64))
        && (value as i64 - min) % a["step"].as_i64().unwrap_or(1).max(1) == 0
}
fn write(c: &Connection, args: &[&str]) -> Result<(), String> {
    if !super::guard::system_bus_allowed(&format!("dbus asusd rog {}", args.join(" "))) {
        return Ok(());
    }
    let p = fresh(c, ROOT, PLATFORM).map_err(|e| e.to_string())?;
    let result: zbus::Result<()> = match args {
        [key @ ("profile"|"on-ac"|"on-battery"),value] => {
            let id=allowed_profile(&p,value)?;
            p.set_property(match *key {"on-ac"=>"PlatformProfileOnAc","on-battery"=>"PlatformProfileOnBattery",_=>"PlatformProfile"},id).map_err(Into::into)
        }
        // asusd's own AC/battery profile switch, both directions at once.
        ["auto", value] => {
            let on = match *value { "true" => true, "false" => false, _ => return Err(tr("Valor booleano inválido", "Expected true or false").into()) };
            p.set_property("ChangePlatformProfileOnAc", on)
                .and_then(|()| p.set_property("ChangePlatformProfileOnBattery", on))
                .map_err(Into::into)
        }
        ["charge-limit",value] => { let n=number(value)?; if !CHARGE_LIMITS.contains(&i64::from(n)) {return Err(tr("El límite debe ser 60, 80 o 100", "The limit must be 60, 80 or 100").into());} p.set_property("ChargeControlEndThreshold",n as u8).map_err(Into::into) }
        ["full-charge"] => p.call("OneShotFullCharge",&()),
        ["brightness",value] => {
            let n=number(value)?;
            let path=aura_path(c).ok_or_else(|| tr("Teclado no disponible", "Keyboard not available"))?;
            let a=fresh(c,&path,AURA).map_err(|e|e.to_string())?;
            if !prop::<Vec<u32>>(&a,"SupportedBrightness").unwrap_or_default().contains(&n) { return Err(tr("Brillo no disponible", "Brightness not available").into()); }
            a.set_property("Brightness",n).map_err(Into::into)
        }
        ["colour",r,g,b] => {
            let rgb=(u8::try_from(number(r)?).map_err(|_|tr("Color inválido", "Invalid color"))?,u8::try_from(number(g)?).map_err(|_|tr("Color inválido", "Invalid color"))?,u8::try_from(number(b)?).map_err(|_|tr("Color inválido", "Invalid color"))?);
            let path=aura_path(c).ok_or_else(|| tr("Teclado no disponible", "Keyboard not available"))?;
            let a=fresh(c,&path,AURA).map_err(|e|e.to_string())?;
            if !prop::<Vec<u32>>(&a,"SupportedBasicModes").unwrap_or_default().contains(&0) {return Err(tr("Color fijo no disponible", "Static color not available").into());}
            let mut led=prop::<Led>(&a,"LedModeData").ok_or_else(|| tr(tr("Color no disponible", "Color not available"), "Color not available"))?;
            led.1=0; led.2=rgb;
            a.set_property("LedModeData",led).map_err(Into::into)
        }
        ["attr",name,value] => {
            // Validate before constructing any writable proxy, including the reboot-only attributes.
            let n=value.parse::<i32>().map_err(|_|tr("Valor inválido", "Invalid value"))?;
            let data=snapshot(c).map_err(|e|e.to_string())?;
            if !valid_attr(name,&data["attrs"][*name],n) {return Err(tr("Control de solo lectura o valor fuera de rango", "This control is read-only or the value is out of range").into());}
            let path=format!("{ROOT}/asus_armoury/{name}");
            let a=fresh(c,&path,ARMOURY).map_err(|e|e.to_string())?;
            a.set_property("CurrentValue",n).map_err(Into::into)
        }
        ["ppt", value] => {
            let enabled = match *value { "true" => true, "false" => false, _ => return Err(tr("Valor booleano inválido", "Expected true or false").into()) };
            p.set_property("EnablePptGroup", enabled).map_err(Into::into)
        }
        [key @ ("fan-curve" | "fan-defaults"), profile, rest @ ..] => {
            let id = allowed_profile(&p, profile)?;
            if p.get_property::<u32>("PlatformProfile").map_err(|e| e.to_string())? != id {
                return Err(tr("El perfil cambió; vuelve a editar la curva", "The profile changed; edit the curve again").into());
            }
            let f = fresh(c, ROOT, "xyz.ljones.FanCurves").map_err(|e| e.to_string())?;
            match (*key, rest) {
                ("fan-defaults", []) => f.call("SetCurvesToDefaults", &id),
                ("fan-curve", [payload]) => {
                    let v: Value = serde_json::from_str(payload).map_err(|_| tr("Curva inválida", "Invalid curve"))?;
                    let curve = validated_curve(&v)?;
                    let current: Vec<RawCurve> = f.call("FanCurveData", &id).map_err(|e| e.to_string())?;
                    if !current.iter().any(|c| c.0 == curve.0) {
                        return Err(tr("Ese ventilador no está en este perfil", "This profile doesn't have that fan").into());
                    }
                    f.call("SetFanCurve", &(id, curve))
                }
                _ => return Err(tr("Argumentos de curva inválidos", "Invalid curve arguments").into()),
            }
        }
        ["fans",value] => {
            let enabled=match *value {"true"=>true,"false"=>false,_=>return Err(tr("Valor booleano inválido", "Expected true or false").into())};
            let id=p.get_property::<u32>("PlatformProfile").map_err(|e|e.to_string())?;
            fresh(c,ROOT,"xyz.ljones.FanCurves").map_err(|e|e.to_string())?.call("SetFanCurvesEnabled",&(id,enabled))
        }
        _ => return Err("usage: rog profile|on-ac|on-battery|auto|charge-limit|full-charge|brightness|colour|attr|fans|ppt|fan-curve|fan-defaults".into()),
    };
    result.map_err(|e| e.to_string())
}
pub fn command(args: &[&str]) -> Result<(), String> {
    // `rog osd`: Fn+F5 already changed the profile in the kernel; reread it
    // and show the profile osd.
    if args == ["osd"] {
        refresh();
        profile_osd();
        return Ok(());
    }
    asked();
    let _guard = ACCESS.lock().unwrap_or_else(|e| e.into_inner());
    let c = Connection::system().map_err(|e| e.to_string())?;
    let result = write(&c, args);
    let mut data = snapshot(&c).unwrap_or_else(|_| json!({"available":false}));
    if let Err(e) = &result {
        data["error"] = json!(e);
    }
    crate::bus::publish("rog", &data);
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_deduplicates_only_a_repeated_board_suffix() {
        assert_eq!(
            model_name("ROG Zephyrus G14 GA402XV_GA402XV\n"),
            "ROG Zephyrus G14 GA402XV"
        );
        assert_eq!(model_name("ROG Other_Board"), "ROG Other_Board");
    }
    #[test]
    fn a_white_keyboard_has_no_colors() {
        // Unknown to asusd, white (GA401I) and RGB (G513I).
        assert!(!takes_colour(&[0]));
        assert!(!takes_colour(&[0, 1, 10]));
        assert!(takes_colour(&[0, 1, 2, 3, 10]));
    }
    #[test]
    fn only_a_profile_from_outside_shows_the_osd() {
        let sec = |s: u64| Some(Duration::from_secs(s));
        assert!(from_outside(&json!(0), &json!(1), None));
        assert!(from_outside(&json!(0), &json!(1), sec(9)));
        assert!(!from_outside(&json!(0), &json!(1), sec(0)));
        assert!(!from_outside(&json!(1), &json!(1), None));
        // asusd starting, or gone.
        assert!(!from_outside(&Value::Null, &json!(1), None));
        assert!(!from_outside(&json!(1), &Value::Null, None));
    }
    #[test]
    fn mapping_uses_ids_not_choice_positions() {
        assert_eq!(
            [3, 2, 0, 1].map(profile_name),
            ["Low power", "Quiet", "Balanced", "Performance"]
        );
        crate::i18n::install(false);
        assert_eq!([2, 99].map(profile_name), ["Silencioso", "Perfil 99"]);
    }
    #[test]
    fn curves_preserve_pwm_then_temperature() {
        let v = curve((
            "CPU".into(),
            (0, 30, 60, 90, 120, 150, 200, 255),
            (20, 30, 40, 50, 60, 70, 80, 90),
            true,
        ));
        assert_eq!(v["pwm"][7], 255);
        assert_eq!(v["temp"][0], 20);
        assert_eq!(v["enabled"], true);
    }
    #[test]
    fn a_curve_that_would_cook_the_laptop_is_refused() {
        let ok = |temp: [u8; 8], pwm: [u8; 8]| validated_curve(&json!({"name": "CPU", "temp": temp, "pwm": pwm, "enabled": true})).is_ok();
        // The quietest ones of a factory.
        assert!(ok([0, 52, 56, 60, 64, 68, 72, 76], [0, 2, 28, 38, 58, 63, 81, 102]));
        assert!(ok([0, 54, 58, 62, 65, 68, 71, 74], [0, 2, 7, 25, 45, 51, 81, 104]));
        let hot = [30, 40, 50, 60, 70, 80, 90, 100];
        assert!(ok(hot, [0, 0, 0, 0, 0, 40, 80, 102]));
        assert!(!ok(hot, [0; 8]));
        assert!(!ok(hot, [0, 0, 0, 0, 0, 0, 0, 255]), "off at 90°");
        assert!(!ok(hot, [0, 0, 0, 0, 200, 180, 190, 255]), "slower as it heats");
        assert!(!ok([10, 20, 30, 40, 45, 50, 55, 60], [0; 8]), "the last one counts for the rest");
    }
    #[test]
    fn firmware_bounds_and_read_only_enforced() {
        let a = json!({"value":50,"min":20,"max":100,"possible":[],"step":5});
        assert!(valid_attr("nv_tgp", &a, 55));
        for (name, n) in [
            ("gpu_mux_mode", 50),
            ("dgpu_disable", 50),
            ("unknown", 50),
            ("nv_tgp", 101),
            ("nv_tgp", 52),
        ] {
            assert!(!valid_attr(name, &a, n));
        }
        assert!(!valid_attr(
            "nv_tgp",
            &json!({"value":null,"min":20,"max":100}),
            50
        ));
        assert!(valid_attr(
            "panel_overdrive",
            &json!({"value":1,"min":-1,"max":-1,"possible":[0,1]}),
            0
        ));
    }
}
