use super::super::testkit::click;
use super::*;

#[test]
fn a_filtered_copy_of_a_built_in_view_is_one_step_and_the_pane_can_show_it() {
    let plugins = Plugins::new(Vec::<String>::new());
    let mut session = Session::new(openecraft_core::sample::demo_project(), None);
    let mut views = pane_views::PaneViews::default();
    let shown = views.shown(&plugins, &session.prj, ReportRoot::Device);
    let mut st = ViewFilter::new(&session.prj, &shown);
    assert!(st.copy && st.text.is_none() && st.lines.lines.len() == 1);
    st.lines.lines[0] = Criterion { property: "device.tag".into(), operator: Operator::Is, value: "-K*".into(), not: false };
    let rev = session.history.rev;
    let name = st.save(&mut session, &plugins).unwrap();
    assert_eq!(session.history.rev, rev + 1);
    views.choose(&ReportRoot::Device, &name);
    let now = views.shown(&plugins, &session.prj, ReportRoot::Device);
    assert_eq!((now.name.as_str(), now.levels.len()), (name.as_str(), shown.levels.len()));
    // Opened again, its lines are there, and it is changed in place.
    let again = ViewFilter::new(&session.prj, &now);
    assert!(!again.copy);
    assert_eq!(again.lines, st.lines);
    assert_eq!(again.save(&mut session, &plugins).unwrap(), name);
    // Another copy of the built-in view takes another name.
    assert_ne!(st.save(&mut session, &plugins).unwrap(), name);
}

#[test]
fn an_expression_the_lines_cannot_say_is_edited_as_text() {
    let prj = openecraft_core::sample::demo_project();
    let def = ViewDef { name: "x".into(), root: ReportRoot::Device, filter: "count(device.parts) > 1".into(), ..Default::default() };
    let mut st = ViewFilter::new(&prj, &def);
    assert_eq!(st.text.as_deref(), Some("count(device.parts) > 1"));
    let ctx = egui::Context::default();
    assert!(!click(&ctx, "As an expression", egui::Modifiers::NONE, &mut |ui| st.ui(ui, &prj)));
    assert!(st.text.is_some() && st.error.is_some());
    assert!(click(&ctx, "Save", egui::Modifiers::NONE, &mut |ui| st.ui(ui, &prj)));
}
