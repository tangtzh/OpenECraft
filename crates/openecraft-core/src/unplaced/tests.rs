use super::*;
use crate::sample::demo_project;

#[test]
fn plc_channels_without_symbol() {
    let prj = demo_project();
    let channels = plc_channels(&prj);
    let a1: Vec<&Unplaced> = channels.iter().filter(|c| c.tag == "-A1").collect();
    assert!(!a1.is_empty(), "the 16 inputs of -A1 are not all placed");
    assert!(a1.iter().all(|c| c.symbol == "plc_in"));
    assert!(!a1.iter().any(|c| c.label == "I0.0" || c.label == "I0.2"), "placed channels are left out");
    assert!(a1.iter().any(|c| c.label == "I0.3"));
    assert!(channels.iter().any(|c| c.tag == "-A2" && c.symbol == "plc_out"));
}

#[test]
fn part_functions_not_used_yet() {
    let prj = demo_project();
    let funcs = device_functions(&prj, None);
    // -K1 has an auxiliary contact block (2 NO + 2 NC) of which not all contacts are drawn.
    let k1: Vec<&Unplaced> = funcs.iter().filter(|f| f.tag == "-K1").collect();
    assert!(!k1.is_empty(), "{funcs:?}");
    assert!(k1.iter().all(|f| crate::symbols::builtin(f.symbol).is_some()));
    assert!(!funcs.iter().any(|f| f.tag == "-A1" || f.tag == "-X1"), "PLC points and terminals are listed elsewhere");
    assert_eq!(symbol_for(FnKind::No), Some("no"));
    assert_eq!(symbol_for(FnKind::Coil), Some("coil"));
}

#[test]
fn defined_potentials_without_a_connection_point_are_unplaced() {
    let mut prj = crate::sample::demo_project();
    for pg in &mut prj.pages {
        pg.symbols.retain(|s| s.label != "L2");
    }
    prj.potentials.retain(|p| p.name != "L2");
    let before = potentials(&prj).len();
    prj.potentials.push(crate::model::potentials::PotentialDef { name: "L2".into(), description: "Phase 2".into(), ..Default::default() });
    prj.potentials.push(crate::model::potentials::PotentialDef { name: "+48V".into(), ..Default::default() });
    let list = potentials(&prj);
    assert_eq!(list.len(), before + 2);
    let l2 = list.iter().find(|u| u.label == "L2").unwrap();
    assert_eq!((l2.symbol, l2.title.as_str()), ("pot_l2", "L2  Phase 2"));
    assert_eq!(list.iter().find(|u| u.label == "+48V").unwrap().symbol, "pot");
}

#[test]
fn parts_are_placed_with_the_symbol_of_their_main_function() {
    let parts = crate::parts::default_catalog();
    let get = |n: &str| parts.iter().find(|p| p.number == n).unwrap();
    let (sym, pins) = part_symbol(get("GEN.LMP-GN-24")).expect("lamp");
    assert_eq!(crate::parts::kind_of_symbol(sym), Some(FnKind::Signal));
    assert_eq!(pins, vec!["X1".to_string(), "X2".to_string()]);
    assert_eq!(part_symbol(&crate::parts::Part::default()), None);
}

#[test]
fn generic_functions_are_placed_as_black_boxes_not_as_earth_electrodes() {
    // A drive from an EDZ without a usable macro: its connection points are generic functions.
    let generic = |pins: &str| crate::parts::FunctionTemplate::new(FnKind::Generic, pins);
    let mut drive = crate::parts::Part { number: "SIE.DRIVE".into(), functions: vec![generic("L1 L1"), generic("L2 L2")], ..Default::default() };
    let (sym, pins) = part_symbol(&drive).unwrap();
    assert_eq!((sym, pins), ("box1", vec!["L1".to_string(), "L1".to_string()]));
    assert_eq!(crate::parts::kind_of_symbol(sym), Some(FnKind::Generic), "the box uses the generic function");
    drive.functions[0] = generic("X136.1 X136.2 X136.3");
    assert_eq!(part_symbol(&drive).unwrap().0, "box2");
    drive.functions[0] = generic("1 2 3 4 5 6 7 8 9");
    assert_eq!(part_symbol(&drive).unwrap().0, "box4");
    assert_ne!(symbol_for(FnKind::Generic), Some("earth_electrode"));
}

#[test]
fn a_project_symbol_stands_for_a_part_with_the_same_connection_points() {
    use crate::symlib::{UserPin, UserSymbol};
    let mut prj = Project::default();
    let pin = |label: &str| UserPin { label: label.into(), ..Default::default() };
    for (key, pins) in [("user:cb", vec![pin("2"), pin("1")]), ("user:three", vec![pin("1"), pin("2"), pin("3")]), ("user:blank", vec![pin(""), pin("")])] {
        prj.symbols.push(UserSymbol { key: key.into(), pins, ..Default::default() });
    }
    let mut part = crate::parts::catalog().iter().find(|p| p.number == "GEN.MCB-1P-C6").unwrap().clone();
    assert_eq!(part_symbol_as(&prj, &part, "user:cb"), Ok(("user:cb", vec!["2".to_string(), "1".to_string()])), "in any order, as the symbol names them");
    assert_eq!(part_symbol_as(&prj, &part, "user:blank").unwrap().1, ["1", "2"], "unnamed points take the function's designations");
    assert_eq!(part_symbol_as(&prj, &part, "user:three"), Err(Mismatch::Pins(vec!["1".into(), "2".into(), "3".into()])));
    assert_eq!(part_symbol_as(&prj, &part, "user:none"), Err(Mismatch::Unknown));
    part.functions.clear();
    assert!(part_symbol_as(&prj, &part, "user:three").is_ok(), "a part without connection points takes any symbol");
}

/// The channels of each card in a project with the symbols of that card alone.
fn channels_card_by_card(prj: &Project) -> Vec<Unplaced> {
    crate::plc::cards(prj)
        .into_iter()
        .flat_map(|card| {
            let mut alone = prj.clone();
            for pg in &mut alone.pages {
                pg.symbols.retain(|s| s.tag == card);
            }
            plc_channels(&alone).into_iter().filter(move |u| u.tag == card).collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn the_channels_of_a_card_do_not_depend_on_the_other_cards() {
    let samples = std::iter::once(demo_project()).chain(crate::sample::EXAMPLES.iter().map(|e| (e.build)()));
    let mut found = 0;
    for (i, prj) in samples.enumerate() {
        let channels = plc_channels(&prj);
        found += channels.len();
        assert_eq!(channels, channels_card_by_card(&prj), "sample {i}");
    }
    assert!(found > 5, "{found}");
}

#[test]
fn the_time_for_the_channels_grows_with_the_number_of_cards_only() {
    let prj = crate::sample::bench_project(2000, 2026);
    let start = std::time::Instant::now();
    assert!(plc_channels(&prj).len() > 50_000);
    assert!(start.elapsed() < openecraft_base::timing::limit(std::time::Duration::from_secs(3)), "{:?}", start.elapsed());
}

fn create(prj: &mut Project, tag: &str, count: u32, part: &str) -> Result<Vec<String>, String> {
    let new = NewDevices { first: tag.into(), count, description: "Pump".into(), part: part.into() };
    create_devices(prj, &PartsDb::new(crate::parts::default_catalog()), &new, true)
}

#[test]
fn devices_without_a_symbol_are_listed_until_they_are_placed() {
    let mut prj = demo_project();
    let listed = |prj: &Project| devices(prj, &Index::build(prj)).into_iter().cloned().collect::<Vec<_>>();
    let before = listed(&prj);
    assert_eq!(create(&mut prj, "-Q90", 2, "GEN.LMP-GN-24").unwrap(), ["-Q90", "-Q91"]);
    let mut now = listed(&prj);
    now.retain(|t| !before.contains(t));
    assert_eq!(now, ["-Q90", "-Q91"]);
    assert_eq!((prj.devices["-Q91"].description.as_str(), prj.devices["-Q91"].parts[0].number.as_str()), ("Pump", "GEN.LMP-GN-24"));
    let first = &open_functions(&prj, None, "-Q90")[0];
    assert_eq!((first.tag.as_str(), first.pins.len()), ("-Q90", 2));
    // A symbol with the tag, on any page, takes it off the list; without it the device is back with its data.
    let mut s = prj.pages.iter().flat_map(|p| &p.symbols).find(|s| s.tag == "-K1").unwrap().clone();
    s.id = prj.new_id();
    s.set_tag("-Q90");
    let id = s.id;
    prj.pages[0].symbols.push(s);
    assert!(!listed(&prj).contains(&"-Q90".to_string()));
    prj.pages[0].symbols.retain(|s| s.id != id);
    assert!(listed(&prj).contains(&"-Q90".to_string()));
}

#[test]
fn a_row_of_tags_counts_on_the_last_number_and_keeps_its_zeros() {
    let prj = demo_project();
    assert_eq!(new_tags(&prj, "=A1-K08", 3).unwrap(), ["=A1-K08", "=A1-K09", "=A1-K10"]);
    assert_eq!(new_tags(&prj, " -MAIN ", 1).unwrap(), ["-MAIN"]);
    for (tag, count) in [("-MAIN", 2), ("K90", 1), ("-K90", 0), ("-K90", MAX_NEW + 1), ("-K4294967295", 2), ("-K99999999999", 2)] {
        assert!(new_tags(&prj, tag, count).is_err(), "{tag} x {count}");
    }
}

#[test]
fn nothing_is_created_when_a_tag_or_the_part_does_not_fit() {
    let mut prj = demo_project();
    let before = prj.to_json();
    // -K1 is placed: a row that meets it is refused as a whole.
    assert!(create(&mut prj, "-K0", 2, "").unwrap_err().contains("-K1"));
    assert!(create(&mut prj, "-K90", 1, "NO.SUCH.PART").is_err());
    assert_eq!(prj.to_json(), before);
}

#[test]
fn a_function_kept_unplaced_stands_for_its_template_and_goes_with_its_device() {
    let mut prj = demo_project();
    let open = |prj: &Project| open_functions(prj, None, "-K1").len();
    let before = (open(&prj), device_functions(&prj, None).len());
    let first = open_functions(&prj, None, "-K1").remove(0);
    let id = crate::placement_ops::create_unplaced(&mut prj, "-K1", first.symbol, &first.pins, "").unwrap();
    assert_eq!((open(&prj), device_functions(&prj, None).len()), (before.0 - 1, before.1 - 1), "listed once, not as a function of the part too");
    assert_eq!(stored(&prj).iter().map(|u| (u.id, u.pins.clone())).collect::<Vec<_>>(), [(id, first.pins)]);
    // A device with nothing but kept functions has no symbol.
    crate::placement_ops::create_unplaced(&mut prj, "-K90", "coil", &[], "").unwrap();
    assert!(devices(&prj, &Index::build(&prj)).iter().any(|t| *t == "-K90"));
    crate::cross_select::delete_device(&mut prj, "-K90");
    assert!(prj.unplaced_functions().all(|s| s.tag != "-K90") && !prj.devices.contains_key("-K90"));
}
