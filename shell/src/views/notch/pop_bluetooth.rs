//! Bluetooth devices, under their icon (widgets/nets.rs).

use super::super::{Msg, State};
use super::widgets::nets::{self, List};
use super::POP;
use crate::ui::{Element, KeyPress, Screen};

pub fn size(st: &State, screen: Screen) -> (f32, f32) {
    nets::menu_size(st, List::Bluetooth, screen)
}

pub fn view(st: &State, _screen: Screen) -> Element<Msg> {
    nets::menu(st, List::Bluetooth)
}

pub fn opened(st: &mut State) -> Vec<Msg> {
    nets::enter(st, List::Bluetooth, POP)
}

pub fn closed(st: &mut State) -> Vec<Msg> {
    nets::leave(st, POP)
}

/// None = not handled (Escape then closes).
pub fn key(st: &mut State, key: &KeyPress) -> Option<Vec<Msg>> {
    nets::key(st, key)
}

pub fn typed(_st: &mut State, _text: String) -> Vec<Msg> {
    Vec::new()
}

pub fn submit(_st: &mut State) -> Vec<Msg> {
    Vec::new()
}

pub fn topic(_st: &mut State, _name: &str) -> Vec<Msg> {
    Vec::new()
}
