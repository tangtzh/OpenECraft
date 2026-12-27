//! Electrical sizing: current-carrying capacity of the wires behind protective
//! devices (IEC 60204-1, table 6, installation method B2, copper, PVC, 40 °C,
//! corrected for the installation conditions of the project) and the voltage drop of
//! cables to their loads. Rated currents come from the parts (`Current` field, e.g.
//! "16 A" or the setting range "2.5 - 4 A") unless one is set for the device ([`crate::ratings`]); fuse bases and fuse switch disconnectors
//! protect at the rated current of the fuse links put into them ([`FUSE_LINK`]). Every wire
//! counts with its own cross-section; what cannot be checked (no cross-section, one the table
//! does not have, no rated current, no length) is not verified, which is a warning.
//! A project of a US standard is sized with the tables and rules of NFPA 79 and NFPA 70 instead
//! ([`crate::conductors::of`], [`nfpa`]).

use std::borrow::Cow;
use crate::electrical::{Conditions, ConditionsExt};
use openecraft_i18n::{tr_const, tr_fmt};
use crate::model::*;
pub use crate::units::{check_rating, parse_current, parse_voltage};
use crate::netlist::{Connection, Net, Netlist, PinRef};
use crate::functions::kind_of;
use crate::parts::{FnKind, Part};
use crate::potentials::{joined_net, short_between, Source};
use crate::ratings::{keep_symbols, main_part, OwnRatings};
pub use crate::functions::{declared_partner, primary_partner};
use crate::issue::{Issue, IssueText, Severity, Verdict};
use crate::symbols::{ContactKind, Func};
use crate::conductors::{self, Gap, Size, Tables};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
pub use motors::{motor_overloads, overload_setting, relay_wires, MotorOverload};
use parallel::{Parallel, Share};

mod joined;
mod motors;
mod parallel;

/// Current-carrying capacity (A) per cross-section (mm²), IEC 60204-1 table 6, B2.
fn table() -> &'static [(f32, f32)] {
    static TABLE: std::sync::OnceLock<Vec<(f32, f32)>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let iec = conductors::by_id(conductors::IEC_60204_1).expect("the tables shipped with the program");
        iec.ampacity[0].rows.iter().filter_map(|r| Some((r.key.mm2(), r.values[0]?))).collect()
    })
}

mod nfpa;

pub use crate::model::rules::VOLTAGE_DROP_LIMIT;

/// Current-carrying capacity of a copper cross-section after IEC 60204-1; `None` above the table.
/// Smaller sections than the table are scaled down from 0.75 mm².
pub fn ampacity(mm2: f32) -> Option<f32> {
    let t = table();
    if mm2 <= 0.0 {
        return None;
    }
    if mm2 < t[0].0 {
        return Some(t[0].1 * mm2 / t[0].0);
    }
    t.iter().rev().find(|(cs, _)| mm2 >= *cs - 0.001).filter(|_| mm2 <= t[t.len() - 1].0 + 0.001).map(|x| x.1)
}

/// The cross-sections of the IEC table, mm².
pub fn sections() -> impl Iterator<Item = f32> {
    table().iter().map(|x| x.0)
}

/// The NFPA tables of the project; `None`: it is sized with IEC 60204-1. `Err`: it names tables
/// this version does not have.
fn nfpa_tables(prj: &Project) -> Result<Option<&'static Tables>, Gap> {
    conductors::of(prj).map(|t| (!t.metric()).then_some(t)).ok_or(Gap::Tables)
}

/// Current-carrying capacity under the installation conditions of the project.
pub fn capacity(prj: &Project, mm2: f32) -> Option<f32> {
    match nfpa_tables(prj) {
        Ok(None) => ampacity(mm2).map(|i| i * prj.electrical.conditions.factor()),
        Ok(Some(t)) => t.capacity(prj, Size::Mm2(mm2), None).ok().map(|c| c.current),
        Err(_) => None,
    }
}

/// A conductor of `mm2` carries `current` under the installation conditions of the project
/// (`None`: not known, the table ends below it and its last cross-section does not carry it).
pub fn carries(prj: &Project, mm2: f32, current: f32) -> Option<bool> {
    let enough = |iz: f32| iz + 0.01 >= current;
    match capacity(prj, mm2) {
        Some(iz) => Some(enough(iz)),
        None if !matches!(nfpa_tables(prj), Ok(None)) => None,
        // Above the table: it carries at least what the last cross-section does.
        None => (mm2 > 0.0 && sections().last().and_then(|last| capacity(prj, last)).is_some_and(enough)).then_some(true),
    }
}

/// A conductor of `mm2` may be behind a protective device of `rated` A (`None`: not known, or only
/// with the next standard rating, which NFPA 70, 240.4(B) does not allow for several socket outlets).
pub fn protects(prj: &Project, mm2: f32, rated: f32) -> Option<bool> {
    match nfpa_tables(prj) {
        Ok(None) => Some(capacity(prj, mm2)? >= rated),
        Ok(Some(t)) => {
            let c = t.capacity(prj, Size::Mm2(mm2), None).ok()?;
            let with = |sockets: bool| nfpa::protected(t, &c, rated, false, sockets);
            if with(true) == with(false) { Some(with(true)) } else { None }
        }
        Err(_) => None,
    }
}

/// A part of the project or the built-in catalog, a variant resolved (roadmap 2.22).
pub fn part<'a>(prj: &'a Project, number: &str) -> Option<Cow<'a, Part>> {
    crate::parts::find_part(prj, None, number)
}

pub fn device_parts<'a>(prj: &'a Project, tag: &str) -> Vec<Cow<'a, Part>> {
    prj.devices.get(tag).map(|d| d.parts.iter().filter_map(|r| part(prj, &r.number)).collect()).unwrap_or_default()
}

pub(crate) const PROTECTIVE: [FnKind; 7] =
    [FnKind::Breaker1, FnKind::Breaker2, FnKind::Breaker3, FnKind::Breaker4, FnKind::MotorProtection, FnKind::Fuse, FnKind::Fuse3];

/// A protective device by its function definition ([`kind_of`]).
pub fn is_protective(prj: &Project, s: &SymbolInst) -> bool {
    kind_of(prj, s).is_some_and(|k| PROTECTIVE.contains(&k))
}

/// The current passes through these from one designation to the next (1 → 2).
pub fn passes_current(prj: &Project, s: &SymbolInst) -> bool {
    matches!(
        kind_of(prj, s),
        Some(FnKind::MainContacts3 | FnKind::MainContacts4 | FnKind::MainContact | FnKind::Overload | FnKind::Disconnector3 | FnKind::Disconnector4 | FnKind::ResidualCurrent)
    )
        || prj.symbol(&s.sym).is_some_and(|d| s.func(&d) == Func::Aux(ContactKind::MainNo))
        || (is_protective(prj, s) && isolates_only(prj, &s.tag))
}

/// Subgroup of the fuse links (NH, D, cylindrical) put into fuse bases and fuse switch
/// disconnectors.
pub const FUSE_LINK: &str = "Fuse link";

/// Subgroup of the solid links put into fuse bases and fuse switch disconnectors in
/// place of fuse links: the device isolates (the isolation of a transformer metering),
/// it does not protect.
pub const SOLID_LINK: &str = "Solid link";

/// A fuse base or fuse switch disconnector fitted with solid links.
pub fn isolates_only(prj: &Project, tag: &str) -> bool {
    !tag.is_empty() && device_parts(prj, tag).iter().any(|p| p.subgroup == SOLID_LINK)
}

/// The fuse link of a device (the one with the highest rated current), if it has one, with the ratings set for the
/// device.
pub fn fuse_link<'a>(prj: &'a Project, tag: &str) -> Option<Cow<'a, Part>> {
    let current = |p: &Part| parse_current(&p.current).unwrap_or(0.0);
    let link = device_parts(prj, tag).into_iter().filter(|p| p.subgroup == FUSE_LINK).max_by(|a, b| current(a).total_cmp(&current(b)))?;
    OwnRatings::of(prj, tag, FnKind::Fuse).on(Some(link)).filter(|p| parse_current(&p.current).is_some())
}

/// Rated current of a protective device: that of its fuse links, otherwise the largest
/// rated current of its protective parts ([`protective_parts`]).
pub fn protective_current(prj: &Project, tag: &str) -> Option<f32> {
    rated_current(prj, tag, None)
}

/// [`protective_current`] for a caller that holds the symbol of the device already.
fn rated_current(prj: &Project, tag: &str, symbol: Option<&SymbolInst>) -> Option<f32> {
    if isolates_only(prj, tag) {
        return None;
    }
    if let Some(link) = fuse_link(prj, tag) {
        return parse_current(&link.current);
    }
    protective_parts(prj, tag, symbol).into_iter().filter_map(|(p, _)| parse_current(&p.current)).reduce(f32::max)
}

/// The parts of the device `tag` that protect, with their protective function, chosen
/// for the device as a whole: the parts whose function templates name a protective
/// function. Only when none does, the main part of the device ([`main_part`]) if it has
/// no function templates at all, as parts of the EPLAN Data
/// Portal come, with the function of the protective symbol the device is drawn with
/// (`symbol`, else looked up by the tag). Accessories never protect this way, and fuse
/// bases are left out of it: without templates their links cannot be told from the base.
/// A rated current set for the device is that of these parts, and enough for a device
/// that has none.
pub(crate) fn protective_parts<'a>(prj: &'a Project, tag: &str, symbol: Option<&SymbolInst>) -> Vec<(Cow<'a, Part>, FnKind)> {
    if tag.is_empty() {
        return Vec::new();
    }
    let own = OwnRatings::of(prj, tag, FnKind::Breaker1);
    let templated: Vec<(Cow<Part>, FnKind)> =
        device_parts(prj, tag).into_iter().filter_map(|p| p.functions.iter().find(|f| PROTECTIVE.contains(&f.kind)).map(|f| f.kind).map(|k| (p, k))).collect();
    if !templated.is_empty() {
        return templated.into_iter().filter_map(|(p, k)| Some((own.on(Some(p))?, k))).collect();
    }
    let main = main_part(prj, tag).filter(|p| p.functions.is_empty());
    if main.is_none() && own.current.is_none() {
        return Vec::new();
    }
    let fuse = |k: &FnKind| matches!(k, FnKind::Fuse | FnKind::Fuse3);
    let kinds: Vec<FnKind> = match symbol {
        Some(s) => kind_of(prj, s).into_iter().collect(),
        None => prj.pages.iter().flat_map(|pg| &pg.symbols).filter(|s| s.tag == tag).filter_map(|s| kind_of(prj, s)).collect(),
    };
    let protective = || kinds.iter().copied().filter(|k| PROTECTIVE.contains(k));
    let kind = protective().find(|k| !fuse(k) && main.is_some()).or_else(|| protective().next().filter(|_| own.current.is_some()));
    kind.and_then(|k| Some((own.on(main)?, k))).into_iter().collect()
}

/// Smallest cross-section of the table that carries `current` under the installation
/// conditions of the project (mm²); `None` above the table.
pub fn cross_section_for(prj: &Project, current: f32) -> Option<f32> {
    sections().find(|&a| capacity(prj, a).is_some_and(|iz| iz + 0.01 >= current))
}

/// Gives the wires behind protective devices that carry less than the device lets
/// through the smallest cross-section that carries it (wires of cables keep the
/// cross-section of their cable). Returns the number of wires changed.
pub fn size_wires(prj: &mut Project) -> usize {
    let (nl, open) = (Netlist::build(prj, true), Netlist::build(prj, false));
    // The wires of a cable core, as their connections read them from the core rows.
    let connections = crate::netlist::cored(prj, &nl, &open);
    let mut needed: BTreeMap<(usize, u64), f32> = BTreeMap::new();
    let mut sizes: BTreeMap<(usize, u64), Size> = BTreeMap::new();
    let metric = matches!(nfpa_tables(prj), Ok(None));
    let found = loading(prj, &nl, &open, &connections);
    let mut enlarge = |w: (usize, u64), size: Size| {
        sizes.entry(w).and_modify(|s| if size.mm2() > s.mm2() { *s = size }).or_insert(size);
    };
    found.sizes.into_iter().for_each(|(w, size)| enlarge(w, size));
    for o in found.thin {
        for w in o.wires {
            if metric {
                let rated = needed.entry(w).or_insert(0.0);
                *rated = rated.max(o.rated);
            } else if let Some(size) = o.size {
                enlarge(w, size);
            }
        }
    }
    let cabled: HashSet<(usize, u64)> = {
        let cores = crate::netlist::wire_cores(&connections);
        let wires = prj.pages.iter().enumerate().flat_map(|(pi, pg)| pg.wires.iter().map(move |w| (pi, w)));
        wires.filter(|&(pi, w)| !crate::netlist::wire_core(&cores, pi, w).0.is_empty()).map(|(pi, w)| (pi, w.id)).collect()
    };
    let mut changed = 0;
    let metric = needed.into_iter().filter_map(|(w, rated)| Some((w, Size::Mm2(cross_section_for(prj, rated)?))));
    for ((pi, wid), size) in metric.chain(sizes).collect::<Vec<_>>() {
        if let Some(w) = prj.pages[pi].wires.iter_mut().find(|w| w.id == wid && !cabled.contains(&(pi, wid))) {
            w.cross_section = size.label();
            changed += 1;
        }
    }
    changed
}

pub fn designation_number(s: &SymbolInst, pin: usize) -> Option<u32> {
    s.pins.get(pin)?.trim().parse().ok()
}

/// The function definition of the symbol passes the current and has pairs of its own that
/// do not fit it ([`crate::functions::fitting_pairs`]): they are not used.
pub fn unfitting_pairs(prj: &Project, s: &SymbolInst) -> bool {
    crate::functions::of_symbol(prj, s).is_some_and(|d| crate::functions::passes_through(d.kind) && !crate::functions::fitting_pairs(prj, d))
}

/// The conductor passes through from `pin` to this one, whatever the kind of the device:
/// the other end of the primary of a current transformer, a pair declared by the
/// function definition ([`declared_partner`]).
pub fn conductor_partner(prj: &Project, s: &SymbolInst, pin: usize) -> Option<usize> {
    primary_partner(s, pin).or_else(|| declared_partner(prj, s, pin))
}

/// [`partner_pin`] with the pairs declared by the function definition first.
pub fn through_partner(prj: &Project, s: &SymbolInst, pin: usize) -> Option<usize> {
    conductor_partner(prj, s, pin).or_else(|| partner_pin(s, pin))
}

/// Pin of the other side of a pass-through or protective device (1 ↔ 2, 3 ↔ 4 …),
/// the other end of the primary of a current transformer.
pub fn partner_pin(s: &SymbolInst, pin: usize) -> Option<usize> {
    if let Some(j) = primary_partner(s, pin) {
        return Some(j);
    }
    let d = designation_number(s, pin)?;
    let partner = if d % 2 == 1 { d + 1 } else { d - 1 };
    (0..s.pins.len()).find(|&j| designation_number(s, j) == Some(partner))
}

/// Ids of the symbols of the mains fed at their even connection points (drawn with
/// the supply at 2, 4, 6, as a switch through which the power flows upwards): walking
/// breadth first from the phase potentials through protective and pass-through
/// devices and the primaries of current transformers, each device is reached first
/// at the side that faces the supply.
pub fn fed_at_even(prj: &Project, nl: &Netlist) -> BTreeSet<u64> {
    let phase = |name: &str| crate::potentials::net_kind(prj, name) == crate::model::potentials::PotentialKind::L;
    let mut queue: VecDeque<usize> = nl.nets.iter().enumerate().filter(|(_, n)| n.named && phase(crate::potentials::common_name(prj, n).unwrap_or(&n.name))).map(|(i, _)| i).collect();
    let mut seen: BTreeSet<usize> = queue.iter().copied().collect();
    let (mut entered, mut out) = (BTreeSet::new(), BTreeSet::new());
    while let Some(n) = queue.pop_front() {
        for p in &nl.nets[n].pins {
            let s = &prj.pages[p.page].symbols[p.sym];
            if !passes_current(prj, s) && !is_protective(prj, s) && conductor_partner(prj, s, p.pin).is_none() {
                continue;
            }
            let Some(j) = through_partner(prj, s, p.pin) else { continue };
            if let Some(d) = designation_number(s, p.pin) {
                if entered.insert(s.id) && d % 2 == 0 {
                    out.insert(s.id);
                }
            }
            if let Some(&m) = nl.pin_net.get(&(s.id, j)) {
                if seen.insert(m) {
                    queue.push_back(m);
                }
            }
        }
    }
    out
}

/// The connection point `pin` is on the line side of its device (`None`: it has no
/// designation number): the odd designations, the even ones of a device fed at them
/// (`turned`, [`fed_at_even`]).
pub fn on_line_side(s: &SymbolInst, pin: usize, turned: &BTreeSet<u64>) -> Option<bool> {
    designation_number(s, pin).map(|d| (d % 2 == 1) != turned.contains(&s.id))
}

/// Nets (of the netlist with bridged terminals) behind a protective device symbol:
/// from its load side ([`on_line_side`]) through main contacts and overload relays.
pub fn protected_nets(prj: &Project, nl: &Netlist, page: usize, sym: usize, turned: &BTreeSet<u64>) -> BTreeSet<usize> {
    let s = &prj.pages[page].symbols[sym];
    let mut todo: Vec<usize> =
        (0..s.pins.len()).filter(|&i| on_line_side(s, i, turned) == Some(false)).filter_map(|i| nl.pin_net.get(&(s.id, i)).copied()).collect();
    let mut seen = BTreeSet::new();
    while let Some(n) = todo.pop() {
        if !seen.insert(n) {
            continue;
        }
        for p in &nl.nets[n].pins {
            let other = &prj.pages[p.page].symbols[p.sym];
            if other.id == s.id {
                continue;
            }
            if let Some(&m) = conductor_partner(prj, other, p.pin).and_then(|j| nl.pin_net.get(&(other.id, j))) {
                todo.push(m);
                continue;
            }
            if !passes_current(prj, other) {
                continue;
            }
            if let Some(&m) = partner_pin(other, p.pin).and_then(|j| nl.pin_net.get(&(other.id, j))) {
                todo.push(m);
            }
        }
    }
    seen
}

/// A wire or cable whose cross-section carries less than its protective device lets through.
#[derive(Clone, Debug, PartialEq)]
pub struct Overload {
    pub device: String,
    pub rated: f32,
    pub cross_section: String,
    pub ampacity: f32,
    /// The first of `wires`.
    pub target: (usize, u64),
    /// The wires (page, id) of the connection that have this cross-section and are not protected otherwise.
    pub wires: Vec<(usize, u64)>,
    /// The smallest size of the NFPA tables that fits.
    pub size: Option<Size>,
    /// The table, the column and the factors of the capacity.
    pub basis: String,
    /// The finding, where it is another than the one of IEC.
    text: Option<IssueText>,
}

impl Overload {
    pub fn message(&self) -> IssueText {
        self.text.clone().unwrap_or_else(|| {
            IssueText::new(
                tr_const!("Cross-section {} carries {} A, less than the {} A of {}"),
                &[&self.cross_section, &format!("{:.1}", self.ampacity), &format!("{}", self.rated), &self.device],
            )
        })
    }
}

/// The wires (page, id) of a connection with the cross-section each is made with: its own, that of
/// its cable core or cable, of its run, its connection class, its potential, the project default
/// ([`crate::potentials::net_values`]).
fn wire_sections(prj: &Project, nl: &Netlist, net: &Net, cores: &crate::netlist::WireCores, passed: &mut HashMap<usize, Option<String>>) -> Vec<((usize, u64), String)> {
    let mut values: HashMap<u64, crate::potentials::WireProps> = crate::potentials::net_values(prj, nl, net, passed).into_iter().collect();
    net.wires
        .iter()
        .filter_map(|&(pi, id)| {
            let mut props = values.remove(&id)?;
            // A core only its row in the cable names, not the wire.
            if let Some(&(cable, core)) = cores.get(&(pi, id)) {
                let w = prj.pages[pi].wires.iter().find(|w| w.id == id)?;
                if w.cable.is_empty() {
                    props = crate::potentials::core_props(prj, cable, core, Some(w), props);
                }
            }
            // A short circuit has no definition; the default is not what its wires are made with.
            if props.cross_section_source == Source::Default && joined_net(nl, &props.potential).is_some_and(|n| short_between(prj, n).is_some()) {
                props.cross_section.clear();
            }
            Some(((pi, id), props.cross_section))
        })
        .collect()
}

/// The rated current of the protective devices other than `tag` whose line side is among
/// `pins` of a connection (`None`: there is none): the conductor to them is protected
/// against overload at its end (IEC 60364-4-43, 433.2.2), as a tap from a busbar to a
/// circuit breaker is. Not when it feeds the line side of a contact or switch too, or
/// of a protective device without a rated current (a fuse switch with solid links,
/// which may be fed from either side, is neither). An overload relay counts with its setting, also
/// behind a contactor ([`motors::relay_ahead`]).
fn protected_at_end(prj: &Project, nl: &Netlist, pins: &[PinRef], tag: &str, turned: &BTreeSet<u64>) -> Option<f32> {
    let mut rated: Option<f32> = None;
    for p in pins {
        let s = &prj.pages[p.page].symbols[p.sym];
        if s.tag == tag || on_line_side(s, p.pin, turned) != Some(true) {
            continue;
        }
        if let Some(set) = motors::relay_ahead(prj, nl, *p, turned, &mut BTreeSet::new()) {
            rated = Some(rated.map_or(set, |x| x.max(set)));
        } else if is_protective(prj, s) && !isolates_only(prj, &s.tag) && !s.tag.is_empty() {
            let r = rated_current(prj, &s.tag, Some(s))?;
            rated = Some(rated.map_or(r, |x| x.max(r)));
        } else if (passes_current(prj, s) || declared_partner(prj, s, p.pin).is_some()) && !is_protective(prj, s) {
            return None;
        }
    }
    rated
}

/// Wire `wire` of the connection `net` behind `tag` is protected against overload at its end: all
/// that is fed through it are protective devices of at most `iz` A ([`protected_at_end`]), or surge
/// protective devices alone, which draw no load current (a tap straight from a busbar to them). The
/// connection is cut at the wire, so that a tap is not taken as protected by a device another
/// branch leads to; where the drawing does not tell the sides, the whole connection counts.
fn protected_ahead(prj: &Project, nl: &Netlist, net: &Net, tag: &str, turned: &BTreeSet<u64>, wire: (usize, u64), iz: f32) -> bool {
    let within = |pins: &[PinRef]| protected_at_end(prj, nl, pins, tag, turned).is_some_and(|r| r <= iz + 0.01);
    let surge = |p: &PinRef| kind_of(prj, &prj.pages[p.page].symbols[p.sym]) == Some(FnKind::SurgeProtection);
    // Most connections end at no smaller device at all.
    if !net.pins.iter().any(|p| surge(p) || within(&[*p])) {
        return false;
    }
    let Some(sides) = crate::wirenum::cut(prj, net, wire) else { return within(&net.pins) };
    let symbol = |p: &PinRef| &prj.pages[p.page].symbols[p.sym];
    // The current comes from the device, the load side of another or an unknown side of a pass-through device ...
    let feeds = |p: &PinRef| {
        let s = symbol(p);
        let through = passes_current(prj, s) || is_protective(prj, s) || conductor_partner(prj, s, p.pin).is_some();
        s.tag == tag || (through && on_line_side(s, p.pin, turned) != Some(true))
    };
    let known = net.pins.iter().any(feeds);
    // ... else over a terminal or from another page.
    let source = |p: &PinRef| if known { feeds(p) } else { prj.symbol(&symbol(p).sym).is_none_or(|d| symbol(p).func(&d).is_feedthrough() || !symbol(p).func(&d).has_tag()) };
    sides.iter().all(|(a, b)| [a, b].into_iter().any(|side| !side.iter().any(source) && (within(side) || (!side.is_empty() && side.iter().all(surge)))))
}

/// Connections behind protective devices with a cross-section too small for the
/// rated current of the device; not those protected at their end by a smaller device
/// ([`protected_ahead`]). A connection drawn with several cross-sections is checked at each.
pub fn overloads(prj: &Project, nl: &Netlist, open: &Netlist) -> Vec<Overload> {
    wires(prj, nl, open).thin
}

/// A check that is not verified and the wire (page, id) it is about.
pub type Unverified = (IssueText, (usize, u64));

/// What [`overloads`] cannot check, with the wire it is about: wires without a cross-section or with
/// one the table does not have, protective devices without a rated current.
pub fn unverified(prj: &Project, nl: &Netlist, open: &Netlist) -> Vec<Unverified> {
    wires(prj, nl, open).unknown
}

/// The wires behind the protective devices.
#[derive(Clone, Debug, Default)]
pub struct Loading {
    /// Wires too thin ([`overloads`]).
    pub thin: Vec<Overload>,
    /// What cannot be checked ([`unverified`]).
    pub unknown: Vec<Unverified>,
    /// Protective devices too large for the motors behind them (NFPA), with a wire of the circuit.
    pub devices: Vec<Unverified>,
    /// Statements of a person a result rests on.
    pub notes: Vec<Unverified>,
    /// The settings the project lacks and that decide, with the devices and a wire: told once each.
    undecided: BTreeMap<&'static str, (BTreeSet<String>, (usize, u64))>,
    /// Wires not verified, and the size that fits with what the project states.
    sizes: Vec<((usize, u64), Size)>,
    /// The protective devices behind another one, by symbol, and the motor protection switches with
    /// their tag and a wire.
    behind: HashSet<u64>,
    switches: Vec<(u64, String, (usize, u64))>,
    /// The overload relays and motor protection switches whose setting is judged by the rules of NFPA.
    overloads: BTreeSet<String>,
}

/// The cores of a cable that may carry current, spare ones too; `None` up to three, as the tables have them.
fn count_cores(cable: &Cable) -> Option<u32> {
    let protective = |c: &String| matches!(c.to_ascii_uppercase().replace(['/', '-'], "").as_str(), "GNYE" | "YEGN" | "PE" | "GN" | "GND");
    let n = cable.core_list().iter().filter(|c| !protective(c)).count() as u32;
    (n > 3).then_some(n)
}

impl Loading {
    fn not_verified(&mut self, text: IssueText, wire: (usize, u64)) {
        if !self.unknown.iter().any(|u| u.0 == text) {
            self.unknown.push((text, wire));
        }
    }

    fn undecided(&mut self, gap: Gap, device: &str, wire: (usize, u64)) {
        self.undecided.entry(gap.title()).or_insert_with(|| (BTreeSet::new(), wire)).0.insert(device.into());
    }

    /// The missing settings as one finding each.
    fn finish(mut self) -> Loading {
        for (id, tag, wire) in std::mem::take(&mut self.switches) {
            if !self.behind.contains(&id) {
                let text = tr_const!("{}: not verified, a motor protection switch as the only device has to be listed as a combination motor controller (type E or F)");
                self.not_verified(IssueText::new(text, &[&tag]), wire);
            }
        }
        for (gap, (devices, wire)) in std::mem::take(&mut self.undecided) {
            let more = devices.len().saturating_sub(5);
            let mut names = devices.into_iter().take(5).collect::<Vec<_>>().join(", ");
            if more > 0 {
                names = tr_fmt!("{} and {} more", names, more);
            }
            self.unknown.push((IssueText::new(tr_const!("Not verified, {}: it decides about {}"), &[&gap, &names]), wire));
        }
        self
    }
}

/// [`overloads`], [`unverified`] and the protective devices too large for their motors.
pub fn wires(prj: &Project, nl: &Netlist, open: &Netlist) -> Loading {
    loading(prj, nl, open, &crate::netlist::cored(prj, nl, open)).finish()
}

/// [`wires`]; `conns`: the connections of the project, those of the cables at least.
fn loading(prj: &Project, nl: &Netlist, open: &Netlist, conns: &[Connection]) -> Loading {
    let _kept = keep_symbols(prj);
    let mut out = Loading::default();
    let tables = nfpa_tables(prj);
    if let Ok(Some(_)) = tables {
        if let Some((pi, w)) = prj.pages.iter().enumerate().find_map(|(pi, p)| Some((pi, p.wires.first()?))) {
            out.notes.push((IssueText::new(tr_const!("Neutral and other return conductors are not checked against the protective devices"), &[]), (pi, w.id)));
        }
        // Once for each drive and transformer, whatever protects it.
        for (pi, pg) in prj.pages.iter().enumerate().filter(|(_, p)| prj.analysed(p)) {
            for s in pg.symbols.iter().filter(|s| !s.tag.is_empty()) {
                if let Some(text) = nfpa::unchecked(&s.tag, kind_of(prj, s)) {
                    out.not_verified(text, (pi, s.id));
                }
            }
            for si in 0..pg.symbols.len() {
                if let Some(text) = nfpa::bare_supply(prj, nl, (pi, si)) {
                    out.not_verified(text, (pi, pg.symbols[si].id));
                }
            }
        }
    }
    let turned = fed_at_even(prj, nl);
    let cores = crate::netlist::wire_cores(conns);
    let (mut sections, mut passed) = (HashMap::new(), HashMap::new());
    let relays = motors::behind_relays(prj, nl, &turned);
    let parallel = Parallel::new(prj, conns);
    let mut told: HashSet<(String, String)> = HashSet::new();
    let mut trees = nfpa::Trees::default();
    let counts: HashMap<&str, u32> = prj.cables.iter().filter_map(|c| Some((c.tag.as_str(), count_cores(c)?))).collect();
    for (pi, pg) in prj.pages.iter().enumerate().filter(|(_, p)| prj.analysed(p)) {
        for (si, s) in pg.symbols.iter().enumerate() {
            if !is_protective(prj, s) || s.tag.is_empty() || isolates_only(prj, &s.tag) {
                continue;
            }
            // Each once for a device and a cross-section.
            let mut not_verified = |out: &mut Loading, text: &'static str, cs: &str, wire: (usize, u64)| {
                if told.insert((s.tag.clone(), format!("{text}{cs}"))) {
                    let args: [&dyn std::fmt::Display; 2] = [&s.tag, &cs];
                    out.unknown.push((IssueText::new(text, &args[..if cs.is_empty() { 1 } else { 2 }]), wire));
                }
            };
            let nets = protected_nets(prj, nl, pi, si, &turned);
            let Some(rated) = rated_current(prj, &s.tag, Some(s)) else {
                if let Some(&wire) = nets.iter().flat_map(|&n| &nl.nets[n].wires).next() {
                    not_verified(&mut out, tr_const!("{}: not verified, rated current missing: the wires behind it are not checked"), "", wire);
                }
                continue;
            };
            let mut of_net = |on: usize| sections.entry(on).or_insert_with(|| wire_sections(prj, nl, &open.nets[on], &cores, &mut passed)).clone();
            match tables {
                Ok(None) => {}
                Ok(Some(t)) => {
                    let wiring = nfpa::Wiring { nl, open, turned: &turned, cores: &cores, counts: &counts };
                    nfpa::device(prj, t, &wiring, ((pi, si), rated), &mut trees, &mut of_net, &mut out);
                    continue;
                }
                Err(gap) => {
                    if let Some(&wire) = nets.iter().flat_map(|&n| &nl.nets[n].wires).next() {
                        out.not_verified(IssueText::new(tr_const!("{}: not verified, {}"), &[&s.tag, &gap.title()]), wire);
                    }
                    continue;
                }
            }
            let mut checked: HashSet<usize> = HashSet::new();
            for n in nets {
                // Behind an overload relay its setting counts.
                let relay = relays.get(&n);
                let rated = relay.copied().flatten().map_or(rated, |set| set.min(rated));
                for (_, wid) in &nl.nets[n].wires {
                    let Some(&on) = open.wire_net.get(wid) else { continue };
                    if !checked.insert(on) {
                        continue;
                    }
                    let mut thin: Vec<Overload> = Vec::new();
                    for (wire, cs) in &of_net(on) {
                        let mm2 = crate::production::cross_section_mm2(cs);
                        match mm2.and_then(|a| carries(prj, a, rated)) {
                            Some(true) => {}
                            Some(false) => {
                                let iz = mm2.and_then(|a| capacity(prj, a)).unwrap_or(0.0);
                                if protected_ahead(prj, nl, &open.nets[on], &s.tag, &turned, *wire, iz) {
                                    continue;
                                }
                                if relay == Some(&None) {
                                    not_verified(&mut out, tr_const!("{}: not verified, no setting of the overload relay in front of the wires of {} behind it"), cs, *wire);
                                    continue;
                                }
                                let iz = match parallel.wire(*wire) {
                                    Some(Share::Alike(n)) if iz * n as f32 + 0.01 >= rated => continue,
                                    Some(Share::Alike(n)) => iz * n as f32,
                                    None if !parallel::in_a_ring(prj, &open.nets[on], *wire) => iz,
                                    _ => {
                                        not_verified(&mut out, tr_const!("{}: not verified, conductors of {} in parallel or in a ring behind it, how the current divides is not known"), cs, *wire);
                                        continue;
                                    }
                                };
                                match thin.iter_mut().find(|o| o.cross_section == *cs) {
                                    Some(o) => o.wires.push(*wire),
                                    None => thin.push(Overload { device: s.tag.clone(), rated, cross_section: cs.clone(), ampacity: iz, target: *wire, wires: vec![*wire], size: None, basis: conductors::iec_basis(prj, mm2), text: None }),
                                }
                            }
                            None if cs.trim().is_empty() => not_verified(&mut out, tr_const!("{}: not verified, cross-section of wires behind it missing"), "", *wire),
                            None => not_verified(&mut out, tr_const!("{}: not verified, no current-carrying capacity known for the cross-section {} behind it"), cs, *wire),
                        }
                    }
                    out.thin.extend(thin);
                }
            }
        }
    }
    out
}

/// Voltage drop of a cable to its load.
#[derive(Clone, Debug, PartialEq)]
pub struct CableDrop {
    pub cable: String,
    pub length: f32,
    pub cross_section: String,
    /// The load at the cable's ends with the highest rated current; empty: none has one.
    pub load: String,
    /// A load at the cable's ends whose parts state no rated current.
    pub unrated: Option<String>,
    /// Without a load at its ends: a protective device or a load that may be fed over it, which is not
    /// followed.
    pub behind: Option<String>,
    /// The drawing does not tell what it connects ([`joined::Joined::untraced`]).
    pub untraced: bool,
    pub current: Option<f32>,
    pub voltage: Option<f32>,
    pub three_phase: bool,
    /// Voltage drop in V and in % of the voltage.
    pub drop: Option<(f32, f32)>,
    /// Current-carrying capacity, of the cables in parallel together.
    pub ampacity: Option<f32>,
    /// It is in parallel with cables of another cross-section or length, or with some cores only: how the
    /// current divides is not known.
    pub uneven: bool,
    /// The cable carries what the load needs ([`carries`]).
    pub carries: Option<bool>,
    /// The current its conductors have to carry: that of the load, 125 % of it for a motor or a
    /// drive after the NFPA.
    pub need: Option<f32>,
    /// The table, the column and the factors of the capacity.
    pub basis: String,
    /// Why the capacity is not known, after the NFPA tables.
    gap: Option<Gap>,
    /// The load is a drive or a transformer, whose rules after the NFPA are not checked yet.
    unchecked: Option<IssueText>,
}

impl CableDrop {
    /// The data the checks need and nobody gave; nothing for a cable without a load.
    pub fn missing(&self) -> Vec<IssueText> {
        let mut out = Vec::new();
        if self.untraced {
            out.push(IssueText::new(tr_const!("{}: not verified, the drawing does not tell which connections it has"), &[&self.cable]));
            return out;
        }
        if let Some(load) = &self.unrated {
            out.push(IssueText::new(tr_const!("{}: not verified, rated current of the load {} missing"), &[&self.cable, load]));
        }
        if let Some(behind) = &self.behind {
            out.push(IssueText::new(tr_const!("{}: voltage drop not verified, {} may be fed over it, the current is not known"), &[&self.cable, behind]));
        }
        if self.current.is_none() {
            return out;
        }
        if self.uneven {
            out.push(IssueText::new(tr_const!("{}: not verified, in parallel with cables of another cross-section or length"), &[&self.cable]));
            return out;
        }
        if crate::production::cross_section_mm2(&self.cross_section).is_none() {
            out.push(IssueText::new(tr_const!("{}: not verified, cross-section missing or unreadable"), &[&self.cable]));
        } else if let Some(text) = self.gap_text() {
            out.push(text);
        } else if self.carries.is_none() {
            out.push(IssueText::new(tr_const!("{}: not verified, no current-carrying capacity known for its cross-section {}"), &[&self.cable, &self.cross_section]));
        }
        out.extend(self.unchecked.clone());
        if self.length <= 0.0 {
            out.push(IssueText::new(tr_const!("{}: voltage drop not verified, length missing"), &[&self.cable]));
        }
        if self.voltage.is_none_or(|u| u <= 0.0) {
            out.push(IssueText::new(tr_const!("{}: voltage drop not verified, voltage of the load {} missing"), &[&self.cable, &self.load]));
        }
        out
    }

    /// Why its capacity is not known, after the NFPA tables.
    fn gap_text(&self) -> Option<IssueText> {
        let gap = self.gap.filter(|_| self.carries.is_none())?;
        Some(IssueText::new(tr_const!("{}: not verified, cross-section {}: {}"), &[&self.cable, &self.cross_section, &gap.title()]))
    }

    /// The result with the voltage drop limit `limit` (%); `None` without a load.
    pub fn verdict(&self, limit: f32) -> Option<Verdict> {
        if self.current.is_none() && self.unrated.is_none() && self.behind.is_none() && !self.untraced {
            return None;
        }
        let failed = self.carries == Some(false) || self.drop.is_some_and(|d| d.1 > limit);
        Some(Verdict::of(failed, !self.missing().is_empty()))
    }
}

/// Of a cable: Ω per metre of a conductor (NFPA), its capacity, the current it has to carry, the basis of the capacity and
/// why it is not known.
fn judged(prj: &Project, tables: Result<Option<&Tables>, Gap>, cable: &Cable, current: Option<f32>, motor: bool, source: String) -> (Option<f32>, Option<f32>, Option<f32>, String, Option<Gap>) {
    let mm2 = crate::production::cross_section_mm2(&cable.cross_section);
    match tables {
        Ok(None) => (None, mm2.and_then(|a| capacity(prj, a)), current, conductors::iec_basis(prj, mm2), None),
        Ok(Some(t)) => {
            let size = Size::parse(&cable.cross_section);
            let need = current.map(|i| if motor { i * t.motor_conductor.as_ref().map_or(1.0, |m| m.percent / 100.0) } else { i });
            let z = size.and_then(|s| t.impedance(prj.electrical.conditions.material, s));
            let per_m = z.map(|z| z.0 / 1000.0);
            let cores = count_cores(cable);
            match size.ok_or(Gap::Value).and_then(|s| t.capacity(prj, s, cores)) {
                Ok(c) => {
                    let gap = size.zip(need).filter(|x| c.current + 0.01 < x.1).and_then(|(s, i)| t.undecided(prj, s, cores, |c| c.current + 0.01 >= i));
                    let drop = z.map(|z| tr_fmt!("impedance: {}, {}", t.rules().title(), conductors::table_name(z.1)));
                    (per_m, Some(c.current), need, [Some(c.basis.text()), drop, Some(source).filter(|s| !s.is_empty())].into_iter().flatten().collect::<Vec<_>>().join("; "), gap)
                }
                Err(gap) => (per_m, None, need, t.title(), Some(gap)),
            }
        }
        Err(gap) => (None, None, current, String::new(), Some(gap)),
    }
}

/// Voltage drop and current-carrying capacity of every cable.
pub fn cable_drops(prj: &Project, conns: &[Connection]) -> Vec<CableDrop> {
    let _kept = keep_symbols(prj);
    let mut out = Vec::new();
    let parallel = Parallel::new(prj, conns);
    let joined = joined::Joined::new(prj, conns);
    let tables = nfpa_tables(prj);
    for cable in &prj.cables {
        let on: Vec<&Connection> = conns.iter().filter(|c| c.cable == cable.tag).collect();
        // The load: the device at the cable's ends with the highest rated current
        // (terminals, plugs, protective devices, meters and current transformers are no
        // loads). A junction box is none either (its rating is that of its terminals): a
        // cable ending at it carries the loads of the cables starting there, as far as the
        // cables know their source and target (`place_installation`; a cable drawn in
        // the schematic passes on none). The load and the cable it was found at.
        let mut load: Option<(String, f32, Option<f32>, &str)> = None;
        // A load whose parts state no rated current.
        let mut silent: Option<&str> = None;
        // A protective device it feeds: the loads behind it are not followed.
        let mut device: Option<&str> = None;
        let mut passed: HashSet<PinRef> = HashSet::new();
        // After the NFPA: the load is a motor or a drive.
        let mut motor = false;
        let mut source = String::new();
        let mut unchecked = None;
        let mut tags: Vec<&str> = Vec::new();
        let end = |tag: &str, key: &str| prj.cables.iter().find(|c| c.tag == tag).and_then(|c| c.own(prj, key)).map(|v| v.into_owned());
        // What only the protective conductor reaches (a residual current device on the PE rail) draws no current.
        let mut queue: Vec<(PinRef, &str)> = on.iter().filter(|c| !crate::potentials::is_protective(prj, &c.net)).flat_map(|c| [(c.a, cable.tag.as_str()), (c.b, cable.tag.as_str())]).collect();
        let mut cables: Vec<&str> = vec![cable.tag.as_str()];
        let mut boxes: Vec<&str> = Vec::new();
        let mut k = 0;
        while k < queue.len() {
            let (p, by) = queue[k];
            k += 1;
            let s = &prj.pages[p.page].symbols[p.sym];
            if matches!(s.sym.as_str(), "jbox" | "jbox3" | "inst_junction") {
                if s.tag.is_empty() || end(by, "cable.target").as_deref() != Some(s.tag.as_str()) || boxes.contains(&s.tag.as_str()) {
                    continue;
                }
                boxes.push(&s.tag);
                let at_box = |c: &&Connection| [c.a, c.b].iter().any(|q| prj.pages[q.page].symbols[q.sym].tag == s.tag);
                let leaving: Vec<&str> = conns.iter().filter(at_box).map(|c| c.cable.as_str()).filter(|t| !t.is_empty()).collect();
                for t in leaving {
                    if cables.contains(&t) || end(t, "cable.source").as_deref() != Some(s.tag.as_str()) {
                        continue;
                    }
                    cables.push(t);
                    queue.extend(conns.iter().filter(|c| c.cable == t).flat_map(|c| [(c.a, t), (c.b, t)]));
                }
                continue;
            }
            // The current passes a contactor, an overload relay or a switch to the load behind it.
            let line = on_line_side(s, p.pin, &BTreeSet::new());
            if passes_current(prj, s) || conductor_partner(prj, s, p.pin).is_some() {
                if let Some(pin) = through_partner(prj, s, p.pin).filter(|_| line != Some(false) && !joined::neutral_pole(s, p.pin)) {
                    queue.extend(joined.reach(PinRef { pin, ..p }, &mut passed).into_iter().map(|q| (q, by)));
                }
                continue;
            }
            if line == Some(true) && is_protective(prj, s) {
                device.get_or_insert(&s.tag);
            }
            let func = prj.symbol(&s.sym).map(|d| s.func(&d));
            let measuring = matches!(kind_of(prj, s), Some(FnKind::Meter | FnKind::CurrentTransformer));
            if func.is_some_and(|f| f.is_feedthrough()) || is_protective(prj, s) || measuring || tags.contains(&s.tag.as_str()) {
                continue;
            }
            tags.push(&s.tag);
            // The parts providing the function at the cable (the motor operator on a
            // circuit breaker, not the breaker), all parts if none does.
            let parts = device_parts(prj, &s.tag);
            let kind = kind_of(prj, s);
            let provides = |p: &Part| kind.is_some_and(|k| p.functions.iter().any(|f| f.kind == k));
            let any = parts.iter().any(|p| provides(p));
            let mains = kind.is_some_and(|k| crate::loads::MAINS_LOADS.contains(&k));
            if let Ok(Some(t)) = tables {
                let voltage = parts.iter().filter(|p| provides(p)).chain(&parts).find_map(|p| parse_voltage(&p.voltage));
                let rated = nfpa::load_current(prj, t, &s.tag, kind);
                if silent.is_none() && rated.is_none() && mains {
                    silent = Some(&s.tag);
                }
                if let Some((i, from)) = rated.filter(|c| load.as_ref().is_none_or(|l| c.0 > l.1)) {
                    load = Some((s.tag.clone(), i, voltage, by));
                    source = tr_fmt!("current of {}: {}", s.tag, from);
                    if let Some(duty) = t.duty().filter(|_| matches!(kind, Some(FnKind::Motor3 | FnKind::Motor1))) {
                        source = tr_fmt!("{}, starting duty {} assumed", source, duty);
                    }
                    unchecked = nfpa::unchecked(&s.tag, kind);
                    motor = matches!(kind, Some(FnKind::Motor3 | FnKind::Motor1 | FnKind::MotorDc | FnKind::FrequencyConverter | FnKind::SoftStarter));
                }
                continue;
            }
            let own = OwnRatings::of(prj, &s.tag, kind.unwrap_or(FnKind::Generic));
            // A device without parts by the ratings set for it.
            let bare = own.on(None).filter(|_| parts.is_empty());
            let potential = || on.iter().find_map(|c| prj.potential(&c.net).and_then(|d| parse_voltage(&d.voltage)));
            let by_power = |p: &Part| kind.filter(|_| own.power.is_some()).and_then(|k| crate::ratings::current_of(prj, p, k, potential()));
            // A heater draws its power at its voltage; on three phases it is less.
            let heater = |p: &Part| Some(crate::loads::parse_power(&p.power)? / parse_voltage(&p.voltage).filter(|u| *u > 0.0)?);
            let rated = |p: &Part| parse_current(&p.current).or_else(|| by_power(p)).or_else(|| heater(p).filter(|_| kind == Some(FnKind::Heater)));
            let chosen: Vec<Cow<Part>> = parts.into_iter().filter(|p| !any || provides(p)).filter_map(|p| own.on(Some(p))).chain(bare).collect();
            if silent.is_none() && mains && chosen.iter().all(|p| rated(p).is_none()) {
                silent = Some(&s.tag);
            }
            for part in chosen {
                if let Some(i) = rated(&part) {
                    if load.as_ref().is_none_or(|l| i > l.1) {
                        load = Some((s.tag.clone(), i, parse_voltage(&part.voltage), by));
                    }
                }
            }
        }
        // Three-phase where the cable and the cable at its load are (a single-phase load
        // behind a junction box on a five-core feeder draws on one phase).
        let phases = |t: &str| conns.iter().filter(|c| c.cable == t && !crate::potentials::is_protective(prj, &c.net)).map(|c| c.core.as_str()).collect::<BTreeSet<&str>>().len();
        let three_phase = phases(&cable.tag) >= 3 && load.as_ref().is_none_or(|l| phases(l.3) >= 3);
        let voltage = load.as_ref().and_then(|l| l.2).or_else(|| on.iter().find_map(|c| prj.potential(&c.net).and_then(|d| parse_voltage(&d.voltage))));
        let mm2 = crate::production::cross_section_mm2(&cable.cross_section);
        let current = load.as_ref().map(|l| l.1);
        // Cables in parallel share the current after the IEC. The NFPA tables judge each of them with all of it.
        let (alike, uneven) = match parallel.cable(&cable.tag) {
            Some(Share::Alike(n)) if matches!(tables, Ok(None)) => (n as f32, false),
            Some(Share::Uneven) => (1.0, true),
            _ => (1.0, false),
        };
        let untraced = joined.untraced(&cable.tag, &on);
        let uneven = uneven || untraced;
        let ways = if three_phase { 3f32.sqrt() } else { 2.0 };
        let (per_m, ampacity, need, basis, gap) = judged(prj, tables, cable, current, motor, source);
        let ampacity = ampacity.map(|iz| iz * alike);
        let drop = match (current, voltage) {
            (Some(i), Some(u)) if cable.length > 0.0 && u > 0.0 && !uneven => match tables {
                Ok(None) => mm2.map(|a| ways * i / alike * cable.length * prj.electrical.conditions.rho_hot() / a),
                _ => per_m.map(|r| ways * i * cable.length * r),
            }
            .map(|du| (du, du / u * 100.0)),
            _ => None,
        };
        out.push(CableDrop {
            cable: cable.tag.clone(),
            length: cable.length,
            cross_section: cable.cross_section.clone(),
            load: load.as_ref().map(|l| l.0.clone()).unwrap_or_default(),
            unrated: silent.map(String::from),
            behind: if load.is_none() && silent.is_none() { device.map(String::from).or_else(|| joined.load_of(&on)) } else { None },
            current,
            voltage,
            three_phase,
            drop,
            ampacity,
            uneven,
            untraced,
            carries: match tables {
                _ if uneven => None,
                Ok(None) => mm2.zip(current).and_then(|(a, i)| carries(prj, a, i / alike)),
                _ if gap.is_some() => None,
                _ => ampacity.zip(need).map(|(iz, i)| iz + 0.01 >= i),
            },
            need,
            basis,
            gap,
            unchecked,
        });
    }
    out
}

/// The installation conditions the current-carrying capacities rest on while they are still the ones a
/// new project has.
pub fn assumed_conditions(prj: &Project) -> Option<IssueText> {
    let (c, preset) = (&prj.electrical.conditions, Conditions::default());
    (c.ambient == preset.ambient && c.grouped == preset.grouped)
        .then(|| IssueText::new(tr_const!("Current-carrying capacities: the preset {} °C ambient temperature and {} loaded circuit without others beside it are assumed"), &[&c.ambient, &c.grouped]))
}

/// The voltage drop a cable must keep and the one the standard of the project only recommends (NFPA 70), %.
/// A US project has a limit only where a rule set gives one.
pub fn drop_limits(prj: &Project) -> (f32, Option<&'static conductors::VoltageDrop>) {
    let limit = crate::rules::limits(prj).voltage_drop;
    let recommended = nfpa_tables(prj).ok().flatten().and_then(|t| t.rules().voltage_drop.as_ref());
    let set = recommended.is_none() || crate::rules::active(prj).iter().any(|r| r.limits.voltage_drop.is_some());
    (if set { limit } else { f32::INFINITY }, recommended)
}

/// Check messages: wires and cables too thin (errors), voltage drops above the limit and what is not verified.
pub fn problems(prj: &Project, nl: &Netlist, open: &Netlist, conns: &[Connection]) -> Vec<Issue> {
    let (limit, recommended) = drop_limits(prj);
    let mut v = Vec::new();
    let mut found = loading(prj, nl, open, conns);
    let cables = cable_drops(prj, conns);
    // The settings missing are told once for the wires and the cables.
    let undecided = |d: &CableDrop| !d.uneven && d.carries.is_none() && d.gap.is_some_and(Gap::setting);
    for d in cables.iter().filter(|d| d.current.is_some() && undecided(d)) {
        let Some(gap) = d.gap else { continue };
        found.undecided(gap, &d.cable, (0, 0));
    }
    let Loading { thin, unknown, devices, notes, overloads, .. } = found.finish();
    v.extend(notes.into_iter().map(|(text, wire)| text.issue(Severity::Info, Some(wire))));
    let set = |id: &[&str]| prj.electrical.standards.iter().any(|s| id.contains(&s.as_str()));
    if set(&["iec60204-1"]) && set(&["nfpa79", "ul508a", "nfpa70"]) {
        let used = conductors::of(prj).map(Tables::title).unwrap_or_default();
        v.push(IssueText::new(tr_const!("Rule sets of IEC and NFPA are both active: the conductors are sized with {}"), &[&used]).issue(Severity::Info, None));
    }
    let mut issue = |error: bool, message: String, target| v.push(Issue::plain(if error { Severity::Error } else { Severity::Warning }, message, target));
    for o in thin {
        let message = o.message().text();
        issue(true, message, Some(o.target));
    }
    for (text, wire) in devices {
        issue(true, text.text(), Some(wire));
    }
    for d in &cables {
        if let (Some(i), Some(iz), Some(need)) = (d.current, d.ampacity, d.need.filter(|_| !d.uneven)) {
            if d.carries == Some(false) && recommended.is_some() {
                let message = tr_fmt!("{}: {} carries {} A, the load {} of {} A needs {} A ({})", d.cable, d.cross_section, nfpa::amps(iz), d.load, nfpa::amps(i), nfpa::amps(need), d.basis);
                issue(true, message, None);
            } else if iz + 0.01 < need && recommended.is_none() {
                issue(true, tr_fmt!("{}: {} carries {} A, the load {} needs {} A", d.cable, d.cross_section, format!("{iz:.1}"), d.load, format!("{i}")), None);
            }
        }
        let Some((du, pct)) = d.drop else { continue };
        if pct > limit {
            issue(false, tr_fmt!("{}: voltage drop {} V ({} %) above {} %", d.cable, format!("{du:.1}"), format!("{pct:.1}"), limit), None);
        } else if let Some(r) = recommended.filter(|r| pct > r.branch) {
            let message = tr_fmt!("{}: voltage drop {} V ({} %) above the {} % NFPA 70 recommends (a recommendation, not a requirement)", d.cable, format!("{du:.1}"), format!("{pct:.1}"), r.branch);
            issue(false, message, None);
        }
    }
    let known: Vec<IssueText> = unknown.iter().map(|u| u.0.clone()).collect();
    v.extend(unknown.into_iter().map(|(text, wire)| text.issue(Severity::Warning, Some(wire).filter(|w| w.1 != 0))));
    for d in &cables {
        // The setting is told already, what else is missing is not.
        let told = d.gap_text().filter(|_| undecided(d));
        v.extend(d.missing().into_iter().filter(|text| !known.contains(text) && told.as_ref() != Some(text)).map(|text| text.issue(Severity::Warning, None)));
    }
    v.extend(motors::problems(prj, nl, &overloads).into_iter().map(|(severity, text, target)| text.issue(severity, Some(target))));
    if prj.pages.iter().filter(|p| prj.analysed(p)).flat_map(|p| &p.symbols).any(|s| is_protective(prj, s)) || cables.iter().any(|d| d.current.is_some()) {
        v.extend(assumed_conditions(prj).map(|text| text.issue(Severity::Info, None)));
    }
    v
}
