use openecraft_core::sizing::*;

use openecraft_core::geom::p;
use openecraft_core::model::*;
use openecraft_core::netlist::Netlist;
use openecraft_core::parts::FnKind;
use openecraft_core::issue::Severity;
use crate::design_crate::sizing::{assign, circuit, sym, wire};
use openecraft_core::testkit::Kit;

#[test]
fn voltage_drop_of_a_motor_cable() {
    let mut prj = Project::new_default();
    for (i, x) in [100.0, 108.0, 116.0].into_iter().enumerate() {
        sym(&mut prj, "term", x, 100.0, "-X1", &(i + 1).to_string());
        wire(&mut prj, x, 104.0, x, 196.0, "");
        prj.pages[0].wires.last_mut().unwrap().cable = "-W1".into();
        prj.pages[0].wires.last_mut().unwrap().core = ["BN", "BK", "GY"][i].into();
    }
    sym(&mut prj, "motor3", 100.0, 200.0, "-M1", "");
    assign(&mut prj, "-M1", "ACME.MOT", FnKind::Motor3, "U1 V1 W1 PE", "1.9 A", "400 V");
    prj.cables.push(Cable { id: 900, tag: "-W1".into(), cores: "BN BK GY GNYE".into(), cross_section: "1.5 mm²".into(), length: 50.0, ..Default::default() });
    let an = openecraft_analysis::checked_analysis(&prj);
    let d = cable_drops(&prj, &an.connections);
    assert_eq!(d.len(), 1);
    let d = &d[0];
    assert_eq!((d.load.as_str(), d.current, d.voltage, d.three_phase), ("-M1", Some(1.9), Some(400.0), true));
    let du = 3f32.sqrt() * 1.9 * 50.0 * 0.0225 / 1.5;
    let (v, pct) = d.drop.unwrap();
    assert!((v - du).abs() < 1e-3 && (pct - du / 4.0).abs() < 1e-3);
    assert_eq!(d.ampacity, Some(13.5));
    assert!(!an.issues.iter().any(|i| i.message().contains("voltage drop")));
    assert_eq!(an.report(&prj, ReportKind::CableSizing).unwrap().rows.len(), 1);

    // 500 m of 1.5 mm² is too much.
    prj.cables[0].length = 500.0;
    let an = openecraft_analysis::checked_analysis(&prj);
    assert!(an.issues.iter().any(|i| i.severity == Severity::Warning && i.message().starts_with("-W1: voltage drop")));
}

#[test]
fn wires_behind_a_breaker_and_its_contacts_must_carry_its_current() {
    let (prj, _, load) = circuit("2.5 mm²", "1.5 mm²", "16 A");
    let nl = Netlist::build(&prj, true);
    let open = Netlist::build(&prj, false);
    let o = overloads(&prj, &nl, &open);
    assert_eq!(o.len(), 1, "{o:?}");
    assert_eq!((o[0].device.as_str(), o[0].rated, o[0].ampacity, o[0].target.1), ("-F1", 16.0, 13.5, load));
    let an = openecraft_analysis::checked_analysis(&prj);
    assert!(an.issues.iter().any(|i| i.severity == Severity::Error && i.message() == "Cross-section 1.5 mm² carries 13.5 A, less than the 16 A of -F1"));
    // A smaller breaker protects them.
    let (prj, _, _) = circuit("2.5 mm²", "1.5 mm²", "10 A");
    assert!(overloads(&prj, &Netlist::build(&prj, true), &Netlist::build(&prj, false)).is_empty());
}

/// L1 → -F1 → contactor -K1 → overload relay -F2 → motor -M1, one phase.
fn starter(breaker: &str, relay: &str, motor: &str, cross_section: &str) -> Kit {
    let mut k = Kit::new();
    let l1 = k.sym("pot_l1", 100.0, 20.0, "", "L1");
    let f1 = k.sym("cb1", 100.0, 40.0, "-F1", "");
    let k1 = k.sym("main1", 100.0, 60.0, "-K1", "");
    let f2 = k.sym("ol3", 100.0, 80.0, "-F2", "");
    let m1 = k.sym("motor3", 100.0, 110.0, "-M1", "");
    k.wire((l1, ""), (f1, "1"));
    for (a, b) in [((f1, "2"), (k1, "1")), ((k1, "2"), (f2, "1")), ((f2, "2"), (m1, "U1"))] {
        k.wire(a, b);
        k.prj.pages[0].wires.last_mut().unwrap().cross_section = cross_section.into();
    }
    k.part("-F1", FnKind::Breaker1, "1 2", |p| {
        p.current = breaker.into();
        p.tech_data = "Characteristic: C\nBreaking capacity: 10 kA\nLet-through energy: 0.1 kA: 5000; 10 kA: 28000".into();
    });
    k.part("-F2", FnKind::Overload, "1 2 3 4 5 6", |p| p.current = relay.into());
    k.part("-M1", FnKind::Motor3, "U1 V1 W1 PE", |p| p.current = motor.into());
    k
}

fn errors(k: &Kit) -> Vec<String> {
    let issues = openecraft_analysis::checked_analysis(&k.prj).issues;
    issues.into_iter().filter(|i| i.severity == Severity::Error && (i.check == "cable_sizing" || i.check == "short_circuit")).map(|i| i.message()).collect()
}

#[test]
fn an_overload_relay_protects_the_wires_before_and_behind_it() {
    // 1.5 mm² carries 13.5 A: enough for the setting of 12 A, not for the breaker of 35 A.
    let k = starter("35 A", "9 - 12 A", "11 A", "1.5 mm²");
    assert_eq!(errors(&k), Vec::<String>::new());
    // Without the relay's setting it is not known; set higher than the wires carry it is wrong.
    let nl = |k: &Kit| (Netlist::build(&k.prj, true), Netlist::build(&k.prj, false));
    let unset = starter("35 A", "", "11 A", "1.5 mm²");
    let (bridged, open) = nl(&unset);
    assert!(unverified(&unset.prj, &bridged, &open).iter().any(|u| u.0.text().starts_with("-F1: not verified, no setting of the overload relay")));
    let high = starter("35 A", "16 - 24 A", "20 A", "1.5 mm²");
    let (bridged, open) = nl(&high);
    let found = overloads(&high.prj, &bridged, &open);
    assert!(found.iter().any(|o| o.rated == 24.0) && found.iter().any(|o| o.rated == 35.0), "{found:?}");
}

#[test]
fn wires_that_rely_on_a_relay_have_to_withstand_the_short_circuit() {
    // k²S² of 0.75 mm²: 7439 A²s, below what the breaker lets through at 10 kA.
    let k = starter("35 A", "2.8 - 4 A", "3.5 A", "0.75 mm²");
    assert!(errors(&k).iter().any(|m| m == "-F1: lets through 28000 A²s, the wires of 0.75 mm² withstand 7439 A²s"), "{:?}", errors(&k));
}

#[test]
fn an_overload_device_set_far_above_its_motor_does_not_protect_it() {
    let k = starter("63 A", "25 - 40 A", "4.8 A", "10 mm²");
    assert_eq!(errors(&k), ["-F2: set to 25 A or more, -M1 takes 4.8 A: no protection against overload (above 1.2 times the current, a limit of OpenECraft, not of a standard)"]);
    let o = motor_overloads(&k.prj, &Netlist::build(&k.prj, true));
    assert_eq!((o.len(), o[0].device.as_str(), o[0].relay, o[0].setting, o[0].protects()), (1, "-F2", true, Some((25.0, 40.0)), Some(false)));
    assert_eq!(errors(&starter("63 A", "4 - 6 A", "4.8 A", "10 mm²")), Vec::<String>::new());
    // The setting the project states counts before the range.
    let mut k = k;
    openecraft_core::properties::set(&mut k.prj, &openecraft_core::properties::Object::Device("-F2".into()), "device.current_setting", "4.8").unwrap();
    assert_eq!(errors(&k), Vec::<String>::new());
    let unknown = |k: &Kit| openecraft_analysis::checked_analysis(&k.prj).issues.into_iter().filter(|i| i.severity == Severity::Warning).map(|i| i.message()).collect::<Vec<_>>();
    let cannot = |range: &str| unknown(&starter("63 A", range, "4.8 A", "10 mm²")).iter().any(|m| m.starts_with("-F2: cannot be set to the 4.8 A of -M1"));
    assert_eq!([cannot("4 - 6 A"), cannot("5 - 8 A"), cannot("5.5 - 8 A"), cannot("6 - 9 A")], [false, false, true, false]);
    let missing = "-F2: not verified, rated current of the motor -M1 missing: its overload protection".to_string();
    let mut k = starter("63 A", "4 - 6 A", "", "10 mm²");
    assert!(unknown(&k).contains(&missing));
    // The current stated for the motor itself is enough.
    let set = |k: &mut Kit, a: &str| openecraft_core::properties::set(&mut k.prj, &openecraft_core::properties::Object::Device("-M1".into()), "device.rated_current", a).unwrap();
    set(&mut k, "4.8");
    assert!(!unknown(&k).contains(&missing) && errors(&k).is_empty());
    set(&mut k, "2");
    assert!(errors(&k)[0].starts_with("-F2: set to 4 A or more, -M1 takes 2 A"), "{:?}", errors(&k));
}

/// -F1 of 100 A feeding heater -E1 over the cables (tag, cross-section, length).
fn parallel(cables: &[(&str, &str, f32)]) -> Kit {
    let mut k = Kit::new();
    let l1 = k.sym("pot_l1", 100.0, 20.0, "", "L1");
    let f1 = k.sym("cb1", 100.0, 40.0, "-F1", "");
    let e1 = k.sym("heater", 100.0, 80.0, "-E1", "");
    k.wire((l1, ""), (f1, "1"));
    for (i, (tag, cross_section, length)) in cables.iter().enumerate() {
        if i == 0 {
            k.core((f1, "2"), (e1, "1"), tag, "1");
        } else {
            // Beside the first one, between the same points.
            let (a, b) = (p(100.0, 44.0), k.prj.pages[0].wires.last().unwrap().b);
            for (a, b) in [(a, p(140.0, a.y)), (p(140.0, a.y), p(140.0, b.y)), (p(140.0, b.y), b)] {
                let id = k.prj.new_id();
                let mut w = Wire { id, a, b, core: "1".into(), ..Default::default() };
                w.set_cable(*tag);
                k.prj.pages[0].wires.push(w);
            }
        }
        k.cable(tag, "1 2 GNYE", cross_section, *length);
    }
    k.part("-F1", FnKind::Breaker1, "1 2", |p| p.current = "100 A".into());
    k.part("-E1", FnKind::Heater, "1 2", |p| {
        p.current = "95 A".into();
        p.voltage = "230 V AC".into();
    });
    k
}

#[test]
fn conductors_in_parallel_count_together_where_they_are_alike() {
    // 16 mm² carries 60 A, two of them 120 A.
    let sizing = |k: &Kit| -> Vec<String> {
        let issues = openecraft_analysis::checked_analysis(&k.prj).issues;
        issues.into_iter().filter(|i| i.check == "cable_sizing" && i.severity != Severity::Info).map(|i| i.message()).collect()
    };
    assert!(sizing(&parallel(&[("-W1", "16 mm²", 10.0)])).iter().any(|m| m.contains("carries 60.0 A")));
    // One cable with two cores between the breaker and the heater, on a way of its own each.
    let mut k = parallel(&[("-W1", "16 mm²", 10.0)]);
    let (a, b) = (k.prj.pages[0].wires[1].a, k.prj.pages[0].wires[1].b);
    k.prj.pages[0].wires.pop();
    let (c, d) = (p(a.x, a.y + 8.0), p(b.x, b.y - 8.0));
    for (a, b) in [(a, c), (d, b), (c, d), (c, p(140.0, c.y)), (p(140.0, c.y), p(140.0, d.y)), (p(140.0, d.y), d)] {
        let id = k.prj.new_id();
        k.prj.pages[0].wires.push(Wire { id, a, b, explicit_junctions: Some(true), ..Default::default() });
    }
    let ends = (k.prj.pages[0].symbols[1].id, k.prj.pages[0].symbols[2].id);
    let key = openecraft_core::model::connection::ConnectionKey::new((ends.0, 1), (ends.1, 0));
    for core in ["1", "2"] {
        let id = k.prj.new_id();
        k.prj.cables[0].core_row_mut(core, || id).unwrap().connection = Some(key);
    }
    assert_eq!(sizing(&k), Vec::<String>::new());
    k.prj.cables[0].cross_section = "6 mm²".into();
    assert!(sizing(&k).iter().any(|m| m == "-W1: 6 mm² carries 64.0 A, the load -E1 needs 95 A"), "{:?}", sizing(&k));
    // Cables beside each other whose connections the drawing does not tell.
    let two = sizing(&parallel(&[("-W1", "16 mm²", 10.0), ("-W2", "16 mm²", 25.0)]));
    assert!(two.iter().any(|m| m.starts_with("-F1: not verified, conductors of 16 mm² in parallel")), "{two:?}");
    assert!(["-W1", "-W2"].iter().all(|w| two.contains(&format!("{w}: not verified, the drawing does not tell which connections it has"))), "{two:?}");
}

#[test]
fn a_load_without_a_rated_current_is_named_with_its_cable() {
    let mut k = parallel(&[("-W1", "35 mm²", 10.0)]);
    let e1 = k.prj.parts.len() - 1;
    k.prj.parts[e1].current.clear();
    let drops = |k: &Kit| cable_drops(&k.prj, &openecraft_core::analysis::Analysis::build(&k.prj).connections);
    let d = &drops(&k)[0];
    assert_eq!((d.missing()[0].text().as_str(), d.verdict(5.0)), ("-W1: not verified, rated current of the load -E1 missing", Some(openecraft_core::issue::Verdict::NotVerified)));
    // The current stated for the load itself is enough.
    let heater = openecraft_core::properties::Object::Device("-E1".into());
    openecraft_core::properties::set(&mut k.prj, &heater, "device.rated_current", "40").unwrap();
    assert_eq!((drops(&k)[0].current, drops(&k)[0].missing().len()), (Some(40.0), 0));
    openecraft_core::properties::set(&mut k.prj, &heater, "device.rated_current", "").unwrap();
    // Nothing at the end of the cable is no load.
    k.prj.pages[0].symbols.last_mut().unwrap().sym = "term".into();
    let d = &drops(&k)[0];
    assert_eq!((d.missing().len(), d.verdict(5.0)), (0, None));
}

#[test]
fn the_preset_installation_conditions_are_listed_as_assumed() {
    let mut k = parallel(&[("-W1", "50 mm²", 10.0)]);
    let said = "Current-carrying capacities: the preset 40 °C ambient temperature and 1 loaded circuit without others beside it are assumed";
    let has = |k: &Kit| openecraft_analysis::checked_analysis(&k.prj).issues.iter().any(|i| i.severity == Severity::Info && i.message() == said);
    assert!(has(&k));
    k.prj.electrical.conditions.ambient = 35.0;
    assert!(!has(&k));
}

#[test]
fn the_load_of_a_cable_is_the_motor_behind_the_contactor_and_the_relay() {
    let mut k = starter("35 A", "4 - 6 A", "4.8 A", "1.5 mm²");
    // The breaker, and a cable from it to the contactor.
    let w = k.prj.pages[0].wires[1].id;
    k.prj.pages[0].wires.iter_mut().find(|x| x.id == w).unwrap().set_cable("-W1");
    k.cable("-W1", "1 2 GNYE", "1.5 mm²", 10.0);
    let motor = k.prj.parts.len() - 1;
    k.prj.parts[motor].voltage = "400 V AC".into();
    let drops = |k: &Kit| cable_drops(&k.prj, &openecraft_core::analysis::Analysis::build(&k.prj).connections);
    let d = &drops(&k)[0];
    assert_eq!((d.load.as_str(), d.current, d.missing().len()), ("-M1", Some(4.8), 0), "{d:?}");
    // Up to the terminal before a load the load is not at its end, but not left out either.
    let mut k = parallel(&[("-W1", "35 mm²", 10.0)]);
    let x1 = k.sym("term", 100.0, 60.0, "-X1", "1");
    let f1 = k.prj.pages[0].symbols[1].id;
    let end = k.prj.pages[0].wires.pop().unwrap().b;
    k.core((f1, "2"), (x1, ""), "-W1", "1");
    let id = k.prj.new_id();
    k.prj.pages[0].wires.push(Wire { id, a: p(100.0, 64.0), b: end, ..Default::default() });
    let d = &drops(&k)[0];
    assert_eq!(d.missing().iter().map(|t| t.text()).collect::<Vec<_>>(), ["-W1: voltage drop not verified, -E1 may be fed over it, the current is not known"]);
}
