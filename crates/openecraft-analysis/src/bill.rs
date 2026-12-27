//! The bill of materials as data to look at and to edit (F13.13): its lines as the report counts them
//! (`reports::bom_groups`), each with the part references of the devices behind it, grouped by the
//! manufacturer, the product group or the structure.

use crate::reports::bom_groups;
use openecraft_core::analysis::Analysis;
use openecraft_core::bill::{bill_of_parts, Scope};
use openecraft_core::model::{natural_cmp, Project};
use openecraft_core::parts::find_part;
use openecraft_core::structure::{self, Aspect, Dt};
use openecraft_i18n::{tr, tr_const};
use std::collections::BTreeMap;

/// What the lines are grouped by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupBy {
    #[default]
    None,
    Manufacturer,
    ProductGroup,
    /// The structure of the devices (`=A1+L1`).
    Structure,
    /// The location of the devices (`+L1`).
    Location,
}

impl GroupBy {
    pub const ALL: [GroupBy; 5] = [GroupBy::None, GroupBy::Manufacturer, GroupBy::ProductGroup, GroupBy::Structure, GroupBy::Location];
    pub const KEYS: [&'static str; 5] = ["none", "manufacturer", "product_group", "structure", "location"];

    pub fn from_key(key: &str) -> Option<GroupBy> {
        GroupBy::ALL.into_iter().zip(GroupBy::KEYS).find(|(_, k)| *k == key).map(|(g, _)| g)
    }

    pub fn title(self) -> &'static str {
        tr(match self {
            GroupBy::None => tr_const!("Not grouped"),
            GroupBy::Manufacturer => tr_const!("Manufacturer"),
            GroupBy::ProductGroup => tr_const!("Product group"),
            GroupBy::Structure => tr_const!("Structure"),
            GroupBy::Location => tr_const!("Location"),
        })
    }

    fn by_device(self) -> bool {
        matches!(self, GroupBy::Structure | GroupBy::Location)
    }
}

/// A part reference of a device that a line counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    pub tag: String,
    /// Its place among the parts of the device, from 1 (`set_device_part_quantity`); 0 for the material
    /// of a terminal strip without a reference (end brackets, jumpers), which cannot be edited.
    pub index: usize,
    /// The quantity the line counts for it: a terminal part counts per terminal of its strip.
    pub quantity: f32,
    /// The quantity the reference holds.
    pub count: u32,
}

/// A part of the project with everything that needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub part: String,
    pub type_number: String,
    pub description: String,
    pub manufacturer: String,
    pub product_group: String,
    pub unit: String,
    /// Whether the part data is in the project or the shipped catalog.
    pub known: bool,
    pub quantity: f32,
    /// The part references of the devices.
    pub uses: Vec<Use>,
    /// What else needs it: cables, harnesses, the panel layout, the wiring and the markers.
    pub others: Vec<String>,
    /// The components of an assembly, with their quantity in this line.
    pub components: Vec<(String, f32)>,
}

impl Line {
    /// Whether the line has `text` in its number, type, description or manufacturer; empty matches all.
    pub fn matches(&self, text: &str) -> bool {
        let text = text.trim().to_lowercase();
        text.is_empty() || [&self.part, &self.type_number, &self.description, &self.manufacturer].iter().any(|t| t.to_lowercase().contains(&text))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Empty when nothing is grouped or the lines have no value for it.
    pub title: String,
    pub lines: Vec<Line>,
}

/// The lines of the bill of materials in groups, both in natural order, the group without a title last.
/// The quantities of a part over all groups are those of the report.
pub fn groups(prj: &Project, an: &Analysis, by: GroupBy) -> Vec<Group> {
    let mut uses: BTreeMap<String, Vec<Use>> = BTreeMap::new();
    for r in bill_of_parts(prj, &an.index, Scope::Project).into_iter().filter(|r| !r.is_component()) {
        let held = prj.devices.get(&r.tag).and_then(|d| d.parts.iter().position(|p| p.id == r.row && r.row != 0).map(|i| (i + 1, d.parts[i].count)));
        let (index, count) = held.unwrap_or_default();
        uses.entry(r.part).or_default().push(Use { tag: r.tag, index, quantity: r.quantity, count });
    }
    let mut out: BTreeMap<String, Vec<Line>> = BTreeMap::new();
    for (part, g) in bom_groups(prj, &an.index, &an.wiring, &an.connections) {
        let data = find_part(prj, None, &part);
        let mut line = Line { known: data.is_some(), quantity: g.qty, uses: uses.remove(&part).unwrap_or_default(), components: g.components, ..Default::default() };
        if let Some(p) = data {
            line.type_number.clone_from(&p.type_number);
            line.description.clone_from(&p.description);
            line.manufacturer.clone_from(&p.manufacturer);
            line.product_group.clone_from(&p.group);
            line.unit.clone_from(&p.quantity_unit);
        }
        line.others = g.used.into_iter().filter(|t| !line.uses.iter().any(|u| u.tag == *t)).collect();
        line.others.sort_by(|a, b| natural_cmp(a, b));
        line.others.dedup();
        line.part = part;
        if !by.by_device() {
            let title = match by {
                GroupBy::Manufacturer => line.manufacturer.clone(),
                GroupBy::ProductGroup => line.product_group.clone(),
                _ => String::new(),
            };
            out.entry(title).or_default().push(line);
            continue;
        }
        for (title, line) in split(prj, an, by, line) {
            out.entry(title).or_default().push(line);
        }
    }
    let mut out: Vec<Group> = out.into_iter().map(|(title, lines)| Group { title, lines }).collect();
    out.sort_by(|a, b| a.title.is_empty().cmp(&b.title.is_empty()).then_with(|| natural_cmp(&a.title, &b.title)));
    for g in &mut out {
        g.lines.sort_by(|a, b| natural_cmp(&a.part, &b.part));
    }
    out
}

/// The line in one piece per structure of its devices; what no device needs stays in the piece without one.
fn split(prj: &Project, an: &Analysis, by: GroupBy, line: Line) -> BTreeMap<String, Line> {
    let total: f32 = line.quantity;
    let mut out: BTreeMap<String, Line> = BTreeMap::new();
    let data = Line { quantity: 0.0, uses: Vec::new(), others: Vec::new(), components: Vec::new(), ..line.clone() };
    let mut counted = 0.0;
    for u in line.uses {
        let piece = out.entry(place(prj, an, by, &u.tag)).or_insert_with(|| data.clone());
        piece.quantity += u.quantity;
        counted += u.quantity;
        piece.uses.push(u);
    }
    let rest = total - counted;
    if rest.abs() > 1e-3 || !line.others.is_empty() || out.is_empty() {
        let piece = out.entry(String::new()).or_insert(data);
        piece.quantity += rest;
        piece.others = line.others;
    }
    for piece in out.values_mut().filter(|p| total > 0.0 && p.quantity > 0.0) {
        piece.components = line.components.iter().map(|(part, n)| (part.clone(), n * piece.quantity / total)).collect();
    }
    out
}

/// The structure or the location of a device: of its tag, completed by the page of its first symbol.
fn place(prj: &Project, an: &Analysis, by: GroupBy, tag: &str) -> String {
    let page = an.index.devices.get(tag).and_then(|d| d.mains.first().or_else(|| d.others.first())).and_then(|l| prj.pages.get(l.page));
    let dt = Dt::parse(&page.map_or_else(|| tag.to_string(), |pg| structure::complete(pg, tag)));
    match by {
        GroupBy::Location if dt.location.is_empty() => String::new(),
        GroupBy::Location => Aspect::Location.format(&dt.location),
        _ => dt.structure(),
    }
}

#[cfg(test)]
mod tests;
