//! The current of a motor (NFPA 70, 430.6): that of the table for its horsepower, for the conductors and
//! the protective device; that of its nameplate for the overload protection. NFPA 79 refers to the tables;
//! that 430.6 holds with it too is our reading.

use super::*;

/// Up to this speed the nameplate of a motor may be far from the table, rpm (NFPA 70, 430.6(A)(1)).
const SLOW: f32 = 1200.0;

/// W of a horsepower.
const WATTS: f32 = 745.7;

/// The currents of a motor.
#[derive(Clone, Debug, Default)]
pub(in crate::sizing) struct Motor {
    /// What its conductors are sized by, A.
    pub conductor: Option<f32>,
    /// What its protective device is chosen by, A.
    pub device: Option<f32>,
    /// On its nameplate, A.
    pub nameplate: Option<f32>,
    pub hp: Option<f32>,
    /// Where `conductor` is from.
    pub from: String,
    /// Why the current is not surely the one the standard asks for.
    pub open: Option<IssueText>,
}

/// The power a motor states.
struct Power {
    hp: f32,
    /// How far a row of the table may be from it.
    within: f32,
    text: String,
}

impl Power {
    fn of_watts(watts: f32) -> Power {
        let hp = watts / WATTS;
        Power { hp, within: hp * 0.001, text: format!("{} kW", (watts / 10.0).round() / 100.0) }
    }

    /// `10 hp`, `7.5 kW / 10 hp`, `7.5 kW`.
    fn parse(text: &str) -> Option<Power> {
        let lower = text.to_ascii_lowercase();
        if let Some(at) = lower.find("hp") {
            let own = lower[..at].rsplit(['(', ';']).next()?.rsplit(" / ").next()?;
            return horsepower(own).map(|hp| Power { hp, within: 0.01, text: text.trim().into() });
        }
        crate::loads::parse_power(text).filter(|w| *w > 0.0).map(Power::of_watts)
    }
}

impl Motor {
    pub fn of(prj: &Project, tables: &Tables, tag: &str, kind: FnKind) -> Motor {
        let nameplate = motors::motor_current(prj, tag, kind);
        let own = OwnRatings::of(prj, tag, kind);
        let plain = || match own.current {
            Some(_) => tr("rated current set for the device"),
            None => tr("current of the part"),
        };
        let mut out = Motor { conductor: nameplate, nameplate, from: plain().into(), ..Motor::default() };
        let phases = match kind {
            FnKind::Motor3 => 3,
            FnKind::Motor1 => 1,
            // The rules for DC motors are not checked.
            _ => return out,
        };
        out.device = nameplate;
        let Some(table) = tables.motor_table(phases) else { return out };
        let parts = device_parts(prj, tag);
        let provides = |p: &&Cow<Part>| p.functions.iter().any(|f| f.kind == kind);
        let any = parts.iter().any(|p| provides(&p));
        let mut chosen = parts.iter().filter(|p| !any || provides(p));
        let volts = chosen.clone().find_map(|p| parse_voltage(&p.voltage)).unwrap_or(prj.electrical.supply.voltage);
        let power = own.power.map(Power::of_watts).or_else(|| chosen.find_map(|p| Power::parse(&p.power)));
        let name = format!("{}, {}", tables.rules().title(), crate::conductors::table_name(&table.table));
        let Some(power) = power else {
            out.open = nameplate.map(|i| IssueText::new(tr_const!("{}: not verified, its horsepower is missing: calculated with the {} A of its nameplate, not with {}"), &[&tag, &amps(i), &name]));
            return out;
        };
        out.hp = Some(power.hp);
        let Some(listed) = table.current(power.hp, volts, power.within) else {
            if table.largest(volts).is_some_and(|most| power.hp > most) {
                out.from = nameplate.map(|i| tr_fmt!("{} A of its nameplate, its power is above {}", amps(i), name)).unwrap_or_default();
            } else {
                out.open = Some(match nameplate {
                    Some(i) => IssueText::new(tr_const!("{}: not verified, {} at {} V is not in {}: calculated with the {} A of its nameplate"), &[&tag, &power.text, &volts, &name, &amps(i)]),
                    None => IssueText::new(tr_const!("{}: not verified, {} at {} V is not in {} and its rated current is missing"), &[&tag, &power.text, &volts, &name]),
                });
            }
            return out;
        };
        let speed = crate::properties::number_in_unit(prj, &crate::properties::Object::Device(tag.into()), "device.speed").map(|v| v as f32);
        let slow = speed.filter(|v| *v > 0.0 && *v + 0.5 < SLOW);
        out.conductor = Some(nameplate.map_or(listed, |i| i.max(listed)));
        out.device = Some(listed);
        out.from = match (nameplate, slow) {
            (Some(i), Some(speed)) => {
                out.device = Some(listed.min(i));
                tr_fmt!("at {} rpm the larger of its nameplate, {} A, and {}, {} A, for the conductors, the smaller for the protective device", speed.round(), amps(i), name, amps(listed))
            }
            (None, Some(speed)) => {
                out.open = Some(IssueText::new(tr_const!("{}: not verified, its rated current is missing: at {} rpm that of {} may not be enough"), &[&tag, &speed.round(), &name]));
                name
            }
            (Some(i), None) if i > listed + 0.01 => tr_fmt!("{} A of its nameplate, above the {} A of {}, which hold for the protective device", amps(i), amps(listed), name),
            _ => name,
        };
        out
    }
}

#[cfg(test)]
mod tests;
