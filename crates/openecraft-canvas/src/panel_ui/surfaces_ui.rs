//! The mounting surfaces among the properties of an enclosure (roadmap F16.4): what each carries, and
//! the exchange of the equipment of two of them with the list of what does not fit there.

use super::{PanelUi, View};
use openecraft_core::model::Project;
use openecraft_core::panel::surfaces::{self, Misfit};
use openecraft_core::panel::{types, EnclosureExt, Face, PanelItem};
use openecraft_i18n::{tr, tr_fmt};

/// What the section keeps between frames.
#[derive(Clone, Debug, Default)]
pub struct Exchange {
    /// The surface the one shown is exchanged with.
    with: Option<Face>,
    done: Option<Done>,
}

/// The last exchange.
#[derive(Clone, Debug)]
struct Done {
    enclosure: u64,
    /// The items and copper bars it moved.
    ids: Vec<u64>,
    /// The items as `misfits` was found for them.
    items: Vec<PanelItem>,
    misfits: Vec<Misfit>,
}

impl PanelUi {
    /// Exchanges the equipment of the surface shown for that of `with`, or moves it there, and shows
    /// where it went.
    pub(super) fn exchange_surface(&mut self, prj: &mut Project, ei: usize, with: Face, one_way: bool) {
        match surfaces::exchange(prj, ei, self.face, with, one_way) {
            Ok(done) => {
                let n = done.moved.len() + done.bars.len();
                self.status = if done.misfits.is_empty() { tr_fmt!("{} items moved", n) } else { tr_fmt!("{} items moved, {} problems", n, done.misfits.len()) };
                let e = &prj.layout.enclosures[ei];
                self.exchange.done = Some(Done { enclosure: e.id, ids: [done.moved, done.bars].concat(), items: e.items.clone(), misfits: done.misfits });
                self.exchange.with = Some(self.face);
                self.front_face(with, false);
            }
            Err(e) => self.status = e,
        }
    }

    pub(super) fn surfaces_section(&mut self, ui: &mut egui::Ui, prj: &mut Project, ei: usize) {
        let e = &prj.layout.enclosures[ei];
        let faces = types::mounting_faces(e);
        if faces.len() < 2 {
            return;
        }
        let count = |f: Face| e.items.iter().filter(|i| i.face == f).count();
        let mut show = None;
        let mut asked = None;
        let mut select = None;
        egui::CollapsingHeader::new(tr("Mounting surfaces")).id_salt("surfaces").show(ui, |ui| {
            for &f in faces.iter().filter(|f| count(**f) > 0 || **f == self.face) {
                if ui.selectable_label(self.face == f && self.view == View::Front, tr_fmt!("{} ({} items)", e.face_title(f), count(f))).clicked() {
                    show = Some(f);
                }
            }
            let with = self.exchange.with.filter(|f| *f != self.face && faces.contains(f)).or_else(|| faces.iter().copied().find(|f| *f != self.face));
            let Some(mut with) = with.filter(|_| faces.contains(&self.face)) else { return };
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Other surface"));
                egui::ComboBox::from_id_salt("exchange_with").selected_text(e.face_title(with)).show_ui(ui, |ui| {
                    for &f in faces.iter().filter(|f| **f != self.face) {
                        ui.selectable_value(&mut with, f, e.face_title(f));
                    }
                });
                self.exchange.with = Some(with);
                let hint = tr("Everything on the two surfaces changes places, cutouts and copper bars too; each item keeps its distance from the left top corner. What does not fit there is listed");
                if ui.add_enabled(count(self.face) + count(with) > 0, egui::Button::new(tr("Exchange"))).on_hover_text(hint).clicked() {
                    asked = Some((with, false));
                }
                if ui.add_enabled(count(self.face) > 0, egui::Button::new(tr("Move over"))).on_hover_text(tr("Everything on the surface shown goes to the other one, what is there stays")).clicked() {
                    asked = Some((with, true));
                }
            });
            let Some(done) = self.exchange.done.as_mut().filter(|d| d.enclosure == e.id) else { return };
            // What was put right since is no longer listed.
            if done.items != e.items {
                done.misfits = surfaces::misfits(prj, ei, &done.ids);
                done.items.clone_from(&e.items);
            }
            if !done.misfits.is_empty() {
                ui.label(tr("Does not fit after the exchange:"));
            }
            for m in &done.misfits {
                let text = egui::RichText::new(&m.reason).color(crate::style::warning());
                if ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_text(tr("Selects the items")).clicked() {
                    select = Some(m.items.iter().copied().filter(|id| e.item(*id).is_some()).collect());
                }
            }
        });
        if let Some(ids) = select {
            self.selection = ids;
        }
        if let Some(f) = show {
            self.front_face(f, false);
        }
        if let Some((with, one_way)) = asked {
            self.exchange_surface(prj, ei, with, one_way);
        }
    }
}

#[cfg(test)]
mod tests;
