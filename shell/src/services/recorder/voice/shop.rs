//! The captions' models in the settings: which are here, and bringing,
//! stopping or deleting one. The same as the ones that take the noise away
//! (`recorder::noise`).

use super::super::shop::Shop;
use super::fetch::{Model, MODELS};
use crate::bus;
use serde_json::{json, Value};

pub const SETTING: &str = "recorder.captions.model";
pub const TOPIC: &str = "caption_models";

/// How a model is called.
pub fn title(id: &str) -> &'static str {
    match id {
        "tiny" => "Tiny",
        "small" => "Small",
        "medium" => "Medium",
        "turbo" => "Large v3 Turbo",
        _ => "Base",
    }
}

/// It can say in English what is said in another language.
pub fn translates(id: &str) -> bool {
    Model::named(id).is_ok_and(Model::translates)
}

pub use super::super::shop::Act;

static SHOP: Shop = Shop::new(TOPIC, topic);

/// `[{id, bytes, here, done, error}]`: `done` is null unless it is being
/// downloaded, and `error` why it could not be.
pub fn topic() -> Value {
    let of = |m: &Model| {
        json!({
            "id": m.name, "bytes": m.bytes, "here": m.here(),
            "done": SHOP.done(m.name),
            "error": SHOP.error(m.name),
        })
    };
    MODELS.iter().map(of).collect()
}

/// The settings are being opened: the editor may have brought one.
pub fn look() {
    SHOP.publish();
}

/// What a row asks for.
pub fn act(id: &str, what: Act) {
    let Ok(m) = Model::named(id) else { return };
    let before = super::settings().s(SETTING);
    // Who asks for a better one wants it, unless another was picked meanwhile.
    SHOP.act(m.name, title(m.name), m.remote(), what, move || {
        if super::settings().s(SETTING) == before {
            let set = ["settings", "set", SETTING, m.name].map(str::to_owned).into();
            bus::command(set, std::sync::mpsc::channel().0);
        }
    });
}
