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
