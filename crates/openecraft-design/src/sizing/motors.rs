//! Overload protection of motor circuits: what the relays and motor protection switches are set to,
//! the wires that rely on a relay and the motors behind each.

use super::*;

/// A device is set to the rated current of the motor behind it; up to this many times it is rounding.
const ROUNDING: f32 = 1.05;

/// Above this many times the current of its motors a device is taken not to protect them. A limit of
/// our own, not a value of a standard.
pub const SET_TOO_HIGH: f32 = 1.2;

/// The rated current, A, the project states for the device itself.
pub(super) fn stated_current(prj: &Project, tag: &str) -> Option<f32> {
    let object = crate::properties::Object::Device(tag.into());
    crate::properties::number_in_unit(prj, &object, "device.rated_current").map(|v| v as f32).filter(|v| *v > 0.0)
}

/// The lowest and the highest current, A, the overload protection of the device `tag` can be set to:
/// its current setting where the project states it, else the setting range of its parts.
pub fn overload_setting(prj: &Project, tag: &str) -> Option<(f32, f32)> {
    let object = crate::properties::Object::Device(tag.into());
    if let Some(set) = crate::properties::number_in_unit(prj, &object, "device.current_setting").map(|v| v as f32).filter(|v| *v > 0.0) {
        return Some((set, set));
    }
    let ranges = device_parts(prj, tag).into_iter().filter(|p| p.functions.is_empty() || p.functions.iter().any(|f| matches!(f.kind, FnKind::Overload | FnKind::MotorProtection)));
    ranges.filter_map(|p| Some((lowest(&p.current)?, parse_current(&p.current)?))).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// The lowest value of a setting range ("2.5 - 4 A" → 2.5, "4 A" → 4).
fn lowest(text: &str) -> Option<f32> {
    let range = &text[..text.find('A')?];
    range.replace(',', ".").split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|x| x.parse::<f32>().ok()).reduce(f32::min)
}

/// An overload relay or a motor protection switch and the motors it protects.
#[derive(Clone, Debug, PartialEq)]
pub struct MotorOverload {
    pub device: String,
    /// Page and id of its symbol.
    pub target: (usize, u64),
    /// An overload relay; else a motor protection switch.
    pub relay: bool,
    /// [`overload_setting`].
    pub setting: Option<(f32, f32)>,
    /// The motors behind it with their rated current: of the device where the project states it, else of its parts.
    pub motors: Vec<(String, Option<f32>)>,
}

impl MotorOverload {
    /// The current of the motors behind it together (`None`: that of one is missing).
    pub fn current(&self) -> Option<f32> {
        self.motors.iter().map(|m| m.1).sum()
    }

    /// It can be set to the current of its motors (`None`: no data).
    pub fn suits(&self) -> Option<bool> {
        Some(self.setting?.0 <= self.current()? * ROUNDING + 0.01)
    }

    /// It is not set far above the current of its motors, [`SET_TOO_HIGH`] (`None`: no data).
    pub fn protects(&self) -> Option<bool> {
        Some(self.setting?.0 <= self.current()? * SET_TOO_HIGH + 0.01)
    }
}

/// The overload protection of every motor circuit: the device nearest to the motors, over the
/// contactors between them.
pub fn motor_overloads(prj: &Project, nl: &Netlist) -> Vec<MotorOverload> {
    let turned = fed_at_even(prj, nl);
    let mut out: Vec<(MotorOverload, BTreeSet<usize>)> = Vec::new();
    for (pi, si, s) in devices(prj, &[FnKind::Overload, FnKind::MotorProtection]) {
        let nets = protected_nets(prj, nl, pi, si, &turned);
        match out.iter_mut().find(|o| o.0.device == s.tag) {
            Some(o) => o.1.extend(nets),
            None => {
                let relay = kind_of(prj, s) == Some(FnKind::Overload);
                out.push((MotorOverload { device: s.tag.clone(), target: (pi, s.id), relay, setting: overload_setting(prj, &s.tag), motors: Vec::new() }, nets));
            }
        }
    }
    let relays: BTreeSet<usize> = out.iter().filter(|o| o.0.relay).flat_map(|o| o.1.iter().copied()).collect();
    for (o, nets) in &mut out {
        // Behind a switch with a relay after it the relay protects the motor.
        for p in nets.iter().filter(|n| o.relay || !relays.contains(n)).flat_map(|&n| &nl.nets[n].pins) {
            let s = &prj.pages[p.page].symbols[p.sym];
            if matches!(kind_of(prj, s), Some(FnKind::Motor3 | FnKind::Motor1 | FnKind::MotorDc)) && !s.tag.is_empty() && !o.motors.iter().any(|m| m.0 == s.tag) {
                o.motors.push((s.tag.clone(), stated_current(prj, &s.tag).or_else(|| device_parts(prj, &s.tag).iter().filter_map(|p| parse_current(&p.current)).reduce(f32::max))));
            }
        }
    }
    out.into_iter().map(|o| o.0).filter(|o| !o.motors.is_empty()).collect()
}

/// The devices of one of the kinds in the schematic: page, index and symbol.
fn devices<'a>(prj: &'a Project, kinds: &'a [FnKind]) -> impl Iterator<Item = (usize, usize, &'a SymbolInst)> {
    let pages = prj.pages.iter().enumerate().filter(|(_, p)| prj.analysed(p));
    let symbols = pages.flat_map(|(pi, p)| p.symbols.iter().enumerate().map(move |(si, s)| (pi, si, s)));
    symbols.filter(|(_, _, s)| !s.tag.is_empty() && kind_of(prj, s).is_some_and(|k| kinds.contains(&k)))
}

/// What the check of the overload protection of the motors finds, with the symbol it is about. Not for the devices
/// `judged` by the rules of NFPA already.
pub(super) fn problems(prj: &Project, nl: &Netlist, judged: &BTreeSet<String>) -> Vec<(Severity, IssueText, (usize, u64))> {
    let mut out = Vec::new();
    for o in motor_overloads(prj, nl).into_iter().filter(|o| !judged.contains(&o.device)) {
        let motors = o.motors.iter().map(|m| m.0.as_str()).collect::<Vec<_>>().join(", ");
        for (motor, _) in o.motors.iter().filter(|m| m.1.is_none()) {
            out.push((Severity::Warning, IssueText::new(tr_const!("{}: not verified, rated current of the motor {} missing: its overload protection"), &[&o.device, motor]), o.target));
        }
        match (o.setting, o.current()) {
            // A motor protection switch without a current is named with the wires behind it.
            (None, _) if o.relay => out.push((Severity::Warning, IssueText::new(tr_const!("{}: not verified, setting range or current setting missing: the overload protection of {}"), &[&o.device, &motors]), o.target)),
            (Some((low, _)), Some(current)) if o.protects() == Some(false) => {
                let text = tr_const!("{}: set to {} A or more, {} takes {} A: no protection against overload (above {} times the current, a limit of OpenECraft, not of a standard)");
                out.push((Severity::Error, IssueText::new(text, &[&o.device, &low, &motors, &current, &SET_TOO_HIGH]), o.target));
            }
            (Some((low, _)), Some(current)) if o.suits() == Some(false) => {
                let text = tr_const!("{}: cannot be set to the {} A of {}, its lowest setting is {} A");
                out.push((Severity::Warning, IssueText::new(text, &[&o.device, &current, &motors, &low]), o.target));
            }
            _ => {}
        }
    }
    out
}

/// The nets behind an overload relay with the highest current it can be set to (`None`: not known).
/// A net behind several relays carries what the one set highest lets through.
pub(super) fn behind_relays(prj: &Project, nl: &Netlist, turned: &BTreeSet<u64>) -> HashMap<usize, Option<f32>> {
    let mut out: HashMap<usize, Option<f32>> = HashMap::new();
    for (pi, si, s) in devices(prj, &[FnKind::Overload]) {
        let set = overload_setting(prj, &s.tag).map(|x| x.1);
        for n in protected_nets(prj, nl, pi, si, turned) {
            out.entry(n).and_modify(|x| *x = x.zip(set).map(|(a, b)| a.max(b))).or_insert(set);
        }
    }
    out
}

/// The connection point is on the line side of an overload relay, or of a contact or switch with
/// nothing but such relays behind it: the highest current they can be set to. The conductor to it is
/// protected against overload at its end (IEC 60364-4-43, 433.2.1); against short circuits the device
/// in front of it has to protect it ([`crate::shortcircuit`]).
pub(super) fn relay_ahead(prj: &Project, nl: &Netlist, p: PinRef, turned: &BTreeSet<u64>, seen: &mut BTreeSet<usize>) -> Option<f32> {
    let s = &prj.pages[p.page].symbols[p.sym];
    if on_line_side(s, p.pin, turned) != Some(true) || is_protective(prj, s) {
        return None;
    }
    if kind_of(prj, s) == Some(FnKind::Overload) {
        return overload_setting(prj, &s.tag).map(|x| x.1);
    }
    if !passes_current(prj, s) {
        return None;
    }
    let n = *nl.pin_net.get(&(s.id, partner_pin(s, p.pin)?))?;
    if !seen.insert(n) {
        return None;
    }
    let mut most: Option<f32> = None;
    for q in &nl.nets[n].pins {
        let other = &prj.pages[q.page].symbols[q.sym];
        let joint = prj.symbol(&other.sym).is_none_or(|d| other.func(&d).is_feedthrough() || !other.func(&d).has_tag());
        // Terminals, and the load side of the contacts beside it (reversing contactors).
        if joint || (passes_current(prj, other) && on_line_side(other, q.pin, turned) == Some(false)) {
            continue;
        }
        let set = relay_ahead(prj, nl, *q, turned, seen)?;
        most = Some(most.map_or(set, |x| x.max(set)));
    }
    most
}

/// The cross-sections (mm²) of the wires on `nets` that are no cable and carry less than the `rated`
/// current of the device in front of them because an overload relay protects them: the device still has
/// to protect them against short circuits. Not the taps to protective devices.
pub fn relay_wires(prj: &Project, nl: &Netlist, conns: &[Connection], nets: &BTreeSet<usize>, rated: f32) -> Vec<f32> {
    let symbol = |p: &PinRef| &prj.pages[p.page].symbols[p.sym];
    if !nets.iter().flat_map(|&n| &nl.nets[n].pins).any(|p| kind_of(prj, symbol(p)) == Some(FnKind::Overload)) {
        return Vec::new();
    }
    let turned = fed_at_even(prj, nl);
    let tap = |p: &PinRef| is_protective(prj, symbol(p)) && on_line_side(symbol(p), p.pin, &turned) == Some(true);
    let on = |p: &PinRef| nl.pin_net.get(&(symbol(p).id, p.pin)).is_some_and(|n| nets.contains(n));
    let wires = conns.iter().filter(|k| k.cable.is_empty() && k.joint.is_empty() && (on(&k.a) || on(&k.b)) && !tap(&k.a) && !tap(&k.b));
    let mut out: Vec<f32> = wires.filter_map(|k| crate::production::cross_section_mm2(&k.cross_section)).filter(|&a| carries(prj, a, rated) == Some(false)).collect();
    out.sort_by(f32::total_cmp);
    out.dedup();
    out
}
