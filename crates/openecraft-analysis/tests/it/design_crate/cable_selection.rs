use openecraft_core::cable_selection::{apply, find, need, plan, Need, Open, Range};
use openecraft_core::cablegen::{self, Options};
use openecraft_core::model::cable_selection::{CableChoice, CableSelection};
use openecraft_core::model::potentials::{PotentialDef, PotentialKind};
use openecraft_core::model::*;
use openecraft_core::netlist::{connections, Connection, Netlist};
use openecraft_core::parts::Part;
use openecraft_core::testkit::Kit;

fn part(prj: &mut Project, number: &str, cores: &str, section: &str, voltage: &str) {
    prj.parts.push(Part { number: number.into(), group: "Cables".into(), voltage: voltage.into(), tech_data: format!("Cores: {cores}\nCross-section: {section}"), ..Default::default() });
}

fn list(parts: &[(&str, f32)]) -> Vec<CableChoice> {
    parts.iter().map(|(part, max_voltage)| CableChoice { part: part.to_string(), max_voltage: *max_voltage }).collect()
}

fn drawn(prj: &Project) -> Vec<Connection> {
    connections(prj, &Netlist::build(prj, true), &Netlist::build(prj, false))
}

fn number(prj: &Project, need: &Need, list: &[CableChoice]) -> Option<String> {
    find(prj, need, list).map(|f| f.part.number)
}

/// The done-when of F09.9: 7 cores and a spare one take the first part of the list with 8.
#[test]
fn seven_cores_and_a_spare_take_the_first_part_with_eight() {
    let mut prj = Project::new_default();
    for (n, cores) in [("SEVEN", "1 2 3 4 5 6 7"), ("TWELVE", "1 2 3 4 5 6 7 8 9 10 11 12"), ("EIGHT", "1 2 3 4 5 6 7 8")] {
        part(&mut prj, n, cores, "1.5 mm²", "");
    }
    let seven = Need { cores: 7, spares: 1, ..Default::default() };
    assert_eq!(number(&prj, &seven, &list(&[("SEVEN", 0.0), ("EIGHT", 0.0), ("TWELVE", 0.0)])).as_deref(), Some("EIGHT"));
    assert_eq!(number(&prj, &seven, &list(&[("SEVEN", 0.0), ("TWELVE", 0.0), ("EIGHT", 0.0)])).as_deref(), Some("TWELVE"), "the first of the list");
    assert_eq!(number(&prj, &Need { spares: 0, ..seven.clone() }, &list(&[("SEVEN", 0.0)])).as_deref(), Some("SEVEN"));
    assert_eq!(number(&prj, &seven, &list(&[("SEVEN", 0.0)])), None);
}

#[test]
fn a_protective_core_carries_no_other_conductor() {
    let mut prj = Project::new_default();
    part(&mut prj, "4G", "1 2 3 GNYE", "1.5 mm²", "");
    part(&mut prj, "4X", "1 2 3 4", "1.5 mm²", "");
    part(&mut prj, "5G", "1 2 3 4 GNYE", "1.5 mm²", "");
    let all = list(&[("4G", 0.0), ("4X", 0.0), ("5G", 0.0)]);
    let need = |cores, protective| Need { cores, protective, ..Default::default() };
    assert_eq!(number(&prj, &need(3, 1), &all).as_deref(), Some("4G"));
    assert_eq!(number(&prj, &need(4, 0), &all).as_deref(), Some("4X"));
    assert_eq!(number(&prj, &need(3, 0), &all).as_deref(), Some("4X"), "one without a protective core first");
    assert_eq!(number(&prj, &need(4, 0), &list(&[("4G", 0.0), ("5G", 0.0)])).as_deref(), Some("5G"), "else one with it, its core left free");
    assert_eq!(number(&prj, &need(3, 1), &list(&[("4X", 0.0)])), None);
}

#[test]
fn the_lowest_voltage_that_suffices_and_no_thinner_cable() {
    let mut prj = Project::new_default();
    for (n, cs) in [("V300", "1.5 mm²"), ("V1000", "1.5 mm²"), ("V500", "1.5 mm²"), ("THIN", "0.75 mm²")] {
        part(&mut prj, n, "1 2", cs, "");
    }
    let all = list(&[("V300", 300.0), ("V1000", 1000.0), ("V500", 500.0)]);
    let at = |v| Need { cores: 2, voltage: Some(v), cross_section: Some(1.5), ..Default::default() };
    assert_eq!(number(&prj, &at(300.0), &all).as_deref(), Some("V300"));
    assert_eq!(number(&prj, &at(400.0), &all).as_deref(), Some("V500"));
    assert_eq!(number(&prj, &at(1500.0), &all), None);
    assert_eq!(number(&prj, &at(24.0), &list(&[("THIN", 0.0)])), None);
    // What nobody states is named, never a pass.
    let open = find(&prj, &Need { cores: 2, ..Default::default() }, &all).unwrap().open;
    assert!(open.contains(&Open::Voltage) && open.contains(&Open::CrossSection));
    assert!(find(&prj, &at(300.0), &all).unwrap().open.is_empty());
}

/// Three wires and a protective conductor from the terminals to a motor, on a generated cable.
fn motor() -> Project {
    let mut k = Kit::new();
    let m = k.sym("motor3", 60.0, 150.0, "+FIELD-M1", "");
    let def = k.prj.symbol("motor3").unwrap();
    for (i, pin) in def.pins.iter().enumerate() {
        let x = def.pin_world(i, openecraft_core::geom::p(60.0, 150.0), 0, false).x;
        let t = k.sym("term", x, 60.0, "+CAB-X1", &(i + 1).to_string());
        let point = k.prj.pages[0].symbols.iter().find(|s| s.id == t).unwrap().pins[1].clone();
        k.wire((t, &point), (m, pin.label));
    }
    let conns = drawn(&k.prj);
    cablegen::generate(&mut k.prj, &conns, &Options::default());
    k.prj
}

#[test]
fn a_run_gives_the_parts_and_the_cores_keep_their_conductors() {
    let mut prj = motor();
    part(&mut prj, "PE_FIRST", "GNYE BN BK GY BU", "1.5 mm²", "");
    let set = CableSelection { list: list(&[("PE_FIRST", 0.0)]), ..Default::default() };
    let conns = drawn(&prj);
    let tag = prj.cables[0].tag.clone();
    let wanted = need(&prj, &conns, &prj.cables[0], 0, 0);
    assert_eq!((wanted.cores, wanted.protective), (3, 1));
    let run = plan(&prj, &conns, &set, &Range::default());
    assert_eq!(run.len(), 1);
    apply(&mut prj, &conns, &tag, &run[0].found.as_ref().unwrap().part);
    let conns = drawn(&prj);
    let on: Vec<&Connection> = conns.iter().filter(|c| c.cable == tag).collect();
    assert_eq!(on.len(), 4, "every connection has a core");
    for c in on {
        let pe = [c.a, c.b].iter().any(|p| prj.pages[p.page].symbols[p.sym].pins[p.pin] == "PE");
        assert_eq!(c.core == "GNYE", pe, "{}", c.core);
    }
    assert_eq!(prj.cables[0].part, "PE_FIRST");
    // Chosen by hand only: no run touches it; one made by hand is taken when asked for.
    prj.cables[0].manual_part = true;
    assert!(plan(&prj, &conns, &set, &Range { manual: true, ..Default::default() }).is_empty());
    (prj.cables[0].manual_part, prj.cables[0].generated) = (false, false);
    assert!(plan(&prj, &conns, &set, &Range::default()).is_empty());
    assert_eq!(plan(&prj, &conns, &set, &Range { manual: true, ..Default::default() }).len(), 1);
}

#[test]
fn the_need_takes_the_highest_voltage_and_the_spares_from_their_limit() {
    let mut prj = motor();
    let conns = drawn(&prj);
    let c = prj.cables[0].clone();
    let open = need(&prj, &conns, &c, 2, 5);
    assert_eq!((open.spares, open.voltage, open.voltage_open), (0, None, true), "4 cores in use, spares from 5");
    assert_eq!(need(&prj, &conns, &c, 2, 4).spares, 2);
    let names: Vec<String> = conns.iter().filter(|k| k.cable == c.tag).map(|k| k.net.clone()).collect();
    for (name, voltage) in names.iter().zip(["230 V AC", "400 V AC", "24 V DC", "24 V DC"]) {
        prj.potentials.push(PotentialDef { name: name.clone(), kind: PotentialKind::Other, voltage: voltage.into(), ..Default::default() });
    }
    let known = need(&prj, &conns, &c, 0, 0);
    assert!(known.voltage.is_some_and(|v| v >= 230.0) && !known.voltage_open);
}

/// A phase on the green-yellow core has its colour, but needs a core for a phase.
#[test]
fn a_phase_on_the_protective_core_counts_as_a_phase() {
    let mut prj = motor();
    let (phase, pe) = {
        let rows = &prj.cables[0].core_rows;
        let on = |name: &str| rows.iter().find(|r| r.name == name).unwrap().connection;
        (on("1"), on("GNYE"))
    };
    for r in &mut prj.cables[0].core_rows {
        r.connection = match r.name.as_str() { "1" => pe, "GNYE" => phase, _ => r.connection };
    }
    let conns = drawn(&prj);
    let wanted = need(&prj, &conns, &prj.cables[0], 0, 0);
    assert_eq!((wanted.cores, wanted.protective), (3, 1));
    let part = Part { number: "4G".into(), group: "Cables".into(), tech_data: "Cores: 1 2 3 GNYE".into(), ..Default::default() };
    let tag = prj.cables[0].tag.clone();
    apply(&mut prj, &conns, &tag, &part);
    assert_eq!(prj.cables[0].core_row("GNYE").unwrap().connection, pe, "each is on its kind of core now");
}
