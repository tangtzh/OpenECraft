use serde_json::json;

#[test]
fn the_table_commands_make_typed_steps_that_undo() {
    use crate::builtin::step_testing::{setup, step};
    use openecraft_core::model::{Cable, SymbolInst};
    let (p, prj) = setup();
    let word = prj.pages.iter().flat_map(|pg| &pg.texts).find(|t| !t.text.is_empty()).unwrap().text.clone();
    step(&p, &prj, "replace_text", json!({ "find": word, "replace": "Changed", "kinds": "text" }), true, &[]);
    step(&p, &prj, "table_replace", json!({ "table": "devices", "column": "Description", "replace": "Motor" }), true, &[]);
    let mut cabled = openecraft_core::model::Project::default();
    cabled.cables.push(Cable { id: 10, tag: "-Shared".into(), ..Default::default() });
    cabled.pages[0].symbols = vec![SymbolInst { id: 11, sym: "coil".into(), tag: "-Shared".into(), ..Default::default() }];
    step(&p, &cabled, "table_set", json!({ "table": "cables", "key": "10", "column": "Cable", "value": "-W20" }), true, &[]);
}

#[test]
fn a_connection_is_tracked_over_the_pages() {
    use crate::builtin::testing::*;
    let mut s = new_session();
    for (symbol, tag, y) in [("coil", "-K1", 40), ("coil", "-K2", 80)] {
        run(&mut s, "place_symbol", json!({ "page": "1", "symbol": symbol, "x": 100, "y": y, "tag": tag })).unwrap();
    }
    let wire = run(&mut s, "add_wire", json!({ "page": "1", "points": [[100, 44], [100, 76]] })).unwrap()["ids"][0].clone();
    for extent in ["net", "signal", "potential"] {
        let t = run(&mut s, "track_connection", json!({ "wire": wire, "extent": extent })).unwrap();
        assert_eq!((t["extent"].as_str(), &t["pages"][0]["wires"]), (Some(extent), &json!([wire])), "{t}");
        assert_eq!(t["points"], json!(["-K1:A2", "-K2:A1"]));
    }
    assert!(run(&mut s, "track_connection", json!({ "wire": wire, "extent": "all" })).unwrap_err().contains("net, signal or potential"));
    assert_eq!(run(&mut s, "track_connection", json!({ "wire": 999_999 })).unwrap_err(), "No wire with id 999999");
}

#[test]
fn find_and_replace_take_patterns_and_a_scope() {
    use crate::builtin::testing::*;
    let mut s = demo_session();
    let page = s.project().unwrap().pages.iter().position(|p| p.symbols.iter().any(|s| s.tag == "-K1")).unwrap();
    let name = openecraft_core::structure::page_full_name(&s.project().unwrap().pages[page]);
    let hits = run(&mut s, "find", json!({ "text": "K*", "mode": "wildcard", "kinds": "device", "pages": name })).unwrap();
    assert!(hits.as_array().unwrap().iter().any(|h| h["text"] == "-K1"), "{hits}");
    assert!(run(&mut s, "find", json!({ "text": "(K", "mode": "regex" })).unwrap_err().contains("(K"));
    assert!(run(&mut s, "find", json!({ "text": "K", "pages": "nope" })).is_err());
    assert!(run(&mut s, "find", json!({ "text": "K", "structure": "=NOPE" })).unwrap().as_array().unwrap().is_empty());
    s.project_mut().unwrap().pages[page].description = "Pump 12".into();
    let done = run(&mut s, "replace_text", json!({ "find": r"Pump (\d+)", "replace": "Fan $1", "mode": "regex", "pages": name, "kinds": "page" })).unwrap();
    assert_eq!((done["changed"].as_u64(), s.project().unwrap().pages[page].description.as_str()), (Some(1), "Fan 12"));
}

#[test]
fn replace_text_changes_only_the_hits_given() {
    use crate::builtin::testing::*;
    let mut s = demo_session();
    let pages: Vec<usize> = (0..3).collect();
    for i in &pages {
        s.project_mut().unwrap().pages[*i].description = "Zeta plan".into();
    }
    let hits = run(&mut s, "find", json!({ "text": "Zeta", "kinds": "page" })).unwrap();
    let keys: Vec<&str> = hits.as_array().unwrap().iter().map(|h| h["key"].as_str().unwrap()).collect();
    assert_eq!(keys.len(), 3);
    let done = run(&mut s, "replace_text", json!({ "find": "Zeta", "replace": "Eta", "hits": keys[1] })).unwrap();
    assert_eq!(done["changed"], 1);
    let now: Vec<&str> = pages.iter().map(|i| s.project().unwrap().pages[*i].description.as_str()).collect();
    assert_eq!(now, ["Zeta plan", "Eta plan", "Zeta plan"]);
    assert!(run(&mut s, "replace_text", json!({ "find": "Zeta", "replace": "Eta", "hits": "text:1" })).unwrap_err().contains("text:1"));
}

#[test]
fn find_shorts_names_the_wire_between_two_potentials() {
    use openecraft_core::geom::P;
    use openecraft_core::model::{Project, SymbolInst, Wire};
    let (p, _) = crate::builtin::step_testing::setup();
    let mut prj = Project::default();
    let at = |x: f32, y: f32| P { x, y };
    prj.pages[0].symbols = [(1, "pot_l1", "L1", 20.0), (2, "pot_l2", "L2", 60.0)].map(|(id, sym, label, x)| SymbolInst { id, sym: sym.into(), label: label.into(), pins: vec![String::new()], pos: at(x, 20.0), ..Default::default() }).into();
    prj.pages[0].wires = vec![Wire { id: 3, a: at(20.0, 24.0), b: at(60.0, 24.0), ..Default::default() }];
    let run = |prj: &Project| crate::builtin::step_testing::attempt(&p, prj, "find_shorts", serde_json::json!({})).0.unwrap();
    let found = run(&prj);
    assert_eq!(found["shorts"][0]["potentials"], serde_json::json!(["L1", "L2"]));
    assert_eq!(found["shorts"][0]["joints"], serde_json::json!([{ "kind": "wire", "page": prj.pages[0].name, "id": 3, "ends": [[20.0, 24.0], [60.0, 24.0]] }]));
    prj.pages[0].wires.clear();
    assert_eq!(run(&prj)["shorts"], serde_json::json!([]));
}
