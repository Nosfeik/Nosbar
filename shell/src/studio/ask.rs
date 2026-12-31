//! What is asked before an export is lost: closing the window while there is one,
//! or Escape when it has been going for a while. And before the captions of a
//! file take the place of the ones there are.

use std::time::Duration;

use super::app::{Msg, Studio};
use crate::editor::view::{coming, floating, named_button, scrim, strong, label, Look};
use crate::settings::tr;
use crate::ui::{self, Align, Element};
use crate::views::notch::kit;

/// Until then, stopping it loses nothing worth asking for.
const JUST: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Stop the export.
    Stop,
    /// And close the window.
    Close,
    /// Put the captions of a file.
    Bring,
    /// The keys that were recorded go, and there is no way back.
    DropKeys,
}

impl Studio {
    /// Escape while it exports.
    pub(super) fn stop_export(&mut self) {
        match &self.exporting {
            Some(j) if j.since.elapsed() > JUST => self.ask(Ask::Stop),
            Some(j) => j.stop.store(true, std::sync::atomic::Ordering::Relaxed),
            None => {}
        }
    }

    pub(super) fn ask(&mut self, a: Ask) {
        (self.asks, self.menu) = (Some(a), None);
        super::app::coming("ask");
    }

    pub(super) fn answer(&mut self, yes: bool) {
        match self.asks.take() {
            Some(Ask::Stop) if yes => {
                if let Some(j) = &self.exporting {
                    j.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Some(Ask::Close) if yes => self.leave(),
            Some(Ask::Bring) if yes => self.bring(false),
            Some(Ask::Bring) => self.brought = Vec::new(),
            Some(Ask::DropKeys) if yes => self.forget_keys(),
            _ => {}
        }
    }
}

fn bring() -> Element<Msg> {
    let b = |name: &str, look, msg, key: &str| named_button("", name, 40.0, look, Some(msg), key, "").expand(true).halign(Align::Fill);
    let card = ui::column(vec![
        strong(label(tr("Ya hay subtítulos", "There are already captions"), kit::TITLE)).halign(Align::Center),
        ui::row(vec![
            b(tr("Agregar", "Add"), Look::Raised, Msg::BringToo, "st_ask_add"),
            b(tr("Reemplazar", "Replace"), Look::On, Msg::Asked(true), "st_ask_yes"),
        ])
        .spacing(8.0)
        .homogeneous(true)
        .halign(Align::Fill),
    ])
    .spacing(18.0);
    asked(card)
}

fn asked(card: Element<Msg>) -> Element<Msg> {
    let card = floating(card, kit::PAD, kit::RADIUS).halign(Align::Center).valign(Align::Center).key("st_ask").with(|s| {
        s.width = Some(380.0);
        s.padding.top = 20.0;
    });
    coming(scrim(Msg::Asked(false), card), "ask", false)
}

pub fn view(st: &Studio) -> Option<Element<Msg>> {
    let keep = tr("Seguir exportando", "Keep exporting");
    let (title, yes, no) = match st.asks? {
        Ask::Bring => return Some(bring()),
        Ask::Stop => (tr("¿Detener la exportación?", "Stop the export?"), tr("Detener", "Stop"), keep),
        Ask::Close => (tr("¿Cerrar y detener la exportación?", "Close and stop the export?"), tr("Cerrar", "Close"), keep),
        Ask::DropKeys => (tr("¿Quitar las teclas para siempre?", "Remove the keys permanently?"), tr("Quitar", "Remove"), tr("Cancelar", "Cancel")),
    };
    let b = |name: &str, on: bool, key: &str| named_button("", name, 40.0, Look::Raised, Some(Msg::Asked(on)), key, "").expand(true).halign(Align::Fill);
    let card = ui::column(vec![
        strong(label(title, kit::TITLE)).halign(Align::Center),
        ui::row(vec![
            b(no, false, "st_ask_no"),
            b(yes, true, "st_ask_yes").on_release().with(|s| {
                s.background = Some(kit::alarm());
                s.color = Some(kit::bg());
            }),
        ])
        .spacing(8.0)
        .homogeneous(true)
        .halign(Align::Fill),
    ])
    .spacing(18.0);
    Some(asked(card))
}
