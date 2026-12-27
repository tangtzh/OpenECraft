//! Bill of materials pane (F13.13): every part of the project with its quantity, grouped, with the devices
//! that need it; quantities are changed and parts replaced from here.

use crate::session::Session;
use egui::RichText;
use openecraft_analysis::bill::{groups, Group, GroupBy, Line, Use};
use openecraft_api::Plugins;
use openecraft_i18n::{lang, tr, tr_fmt, Lang};
use openecraft_ui::icons::{self, Icon};
use serde_json::json;

#[derive(Default)]
pub struct BillUi {
    pub by: GroupBy,
    pub filter: String,
    /// The groups and the analysis, the grouping and the language they were made of.
    made: Option<((u64, GroupBy, Lang), Vec<Group>)>,
    /// The quantity being typed or dragged: device, place of the part reference and value.
    typed: Option<(String, usize, u32)>,
}

/// What the pane asks of the app after drawing.
#[derive(Default, Debug, PartialEq)]
pub struct BillOut {
    /// Show the device on its page or in the panel layout.
    pub jump: Option<String>,
    /// Open the part selection for the device, to replace the part.
    pub replace: Option<(String, String)>,
    pub error: Option<String>,
}

/// Sets the quantity of the part reference `index` (from 1) of the device `tag` by the command
/// `set_device_part_quantity`, as one undo step.
pub fn set_quantity(session: &mut Session, plugins: &Plugins, tag: &str, index: usize, count: u32) -> Result<(), String> {
    super::plugins_ui::run_named(session, plugins, "set_device_part_quantity", json!({ "tag": tag, "index": index, "count": count })).map(|_| ())
}

fn amount(n: f32) -> String {
    if n.fract().abs() < 1e-3 { format!("{n:.0}") } else { format!("{n:.2}") }
}

pub fn bill_pane(session: &mut Session, plugins: &Plugins, st: &mut BillUi, ui: &mut egui::Ui) -> BillOut {
    let mut out = BillOut::default();
    let mut done = None;
    openecraft_ui::ui_kit::toolbar(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("Group by"));
            egui::ComboBox::from_id_salt("bill_by").selected_text(st.by.title()).show_ui(ui, |ui| {
                for by in GroupBy::ALL {
                    ui.selectable_value(&mut st.by, by, by.title());
                }
            });
            ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text(tr("Filter parts")).desired_width(160.0));
        });
    });
    let key = (session.analysis.id, st.by, lang());
    // While the project is ahead of its analysis the list stays as it was: the places would not fit.
    if st.made.as_ref().is_none_or(|(k, _)| *k != key) && !session.analysis.behind {
        st.made = Some((key, groups(&session.prj, &session.analysis, st.by)));
    }
    let made = st.made.as_ref().map(|(_, g)| g.as_slice()).unwrap_or_default();
    let shown: Vec<(&Group, Vec<&Line>)> = made.iter().map(|g| (g, g.lines.iter().filter(|l| l.matches(&st.filter)).collect::<Vec<_>>())).filter(|(_, l)| !l.is_empty()).collect();
    if shown.is_empty() {
        ui.weak(if made.is_empty() { tr("No device has a part yet.") } else { tr("No part matches the filter.") });
        return out;
    }
    let typed = &mut st.typed;
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        for (g, lines) in shown {
            if st.by == GroupBy::None {
                lines.into_iter().for_each(|l| line_ui(ui, l, &g.title, typed, &mut done, &mut out));
                continue;
            }
            let title = if g.title.is_empty() { tr("Without a value") } else { &g.title };
            egui::CollapsingHeader::new(RichText::new(tr_fmt!("{} ({} parts)", title, lines.len())).strong()).id_salt(("bill", &g.title)).default_open(true).show(ui, |ui| {
                lines.into_iter().for_each(|l| line_ui(ui, l, &g.title, typed, &mut done, &mut out));
            });
        }
    });
    if let Some((tag, index, count)) = done {
        out.error = set_quantity(session, plugins, &tag, index, count).err();
    }
    out
}

fn line_ui(ui: &mut egui::Ui, l: &Line, group: &str, typed: &mut Option<(String, usize, u32)>, done: &mut Option<(String, usize, u32)>, out: &mut BillOut) {
    let head = format!("{} {}   {}   {}", amount(l.quantity), l.unit, l.part, l.description);
    let r = egui::CollapsingHeader::new(head.trim_end()).id_salt(("bill_line", group, &l.part)).show(ui, |ui| {
        let data = [&l.manufacturer, &l.type_number].into_iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
        if !data.is_empty() {
            ui.weak(data);
        }
        for (n, u) in l.uses.iter().enumerate() {
            ui.push_id(n, |ui| use_ui(ui, l, u, typed, done, out));
        }
        if !l.others.is_empty() {
            ui.weak(tr_fmt!("Also for: {}", l.others.join(", ")));
        }
        for (part, n) in &l.components {
            ui.weak(tr_fmt!("Contains {} × {}", amount(*n), part));
        }
    });
    if !l.known {
        r.header_response.on_hover_text(tr("The project has no data of this part"));
    }
}

fn use_ui(ui: &mut egui::Ui, l: &Line, u: &Use, typed: &mut Option<(String, usize, u32)>, done: &mut Option<(String, usize, u32)>, out: &mut BillOut) {
    ui.horizontal(|ui| {
        if u.index == 0 {
            ui.label(amount(u.quantity)).on_hover_text(tr("Counted from the terminal strip"));
        } else {
            let here = |t: &(String, usize, u32)| t.0 == u.tag && t.1 == u.index;
            let mut count = typed.as_ref().filter(|t| here(t)).map_or(u.count, |t| t.2);
            let r = ui.add(egui::DragValue::new(&mut count).range(1..=100_000).clamp_existing_to_range(false));
            if r.changed() {
                *typed = Some((u.tag.clone(), u.index, count));
            }
            if !r.dragged() && !r.has_focus() {
                if let Some(t) = typed.take_if(|t| here(t)) {
                    if t.2 != u.count {
                        *done = Some(t);
                    }
                }
            }
            if (u.quantity - u.count as f32).abs() > 1e-3 {
                ui.weak(format!("= {}", amount(u.quantity))).on_hover_text(tr("Counted once per terminal of the strip"));
            }
        }
        if ui.link(RichText::new(&u.tag).monospace()).on_hover_text(tr("Shows the device")).clicked() {
            out.jump = Some(u.tag.clone());
        }
        if u.index > 0 && icons::button(ui, Icon::ReplaceSymbol, tr("Replace the part…")).clicked() {
            out.replace = Some((u.tag.clone(), l.part.clone()));
        }
    });
}

#[cfg(test)]
mod tests;
