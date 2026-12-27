use super::*;
use openecraft_core::model::Project;

fn draw(session: &mut Session, plugins: &Plugins, st: &mut BillUi) -> BillOut {
    let mut out = BillOut::default();
    let ctx = egui::Context::default();
    for _ in 0..2 {
        ctx.run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 1200.))), ..Default::default() }, |ui| {
            out = bill_pane(session, plugins, st, ui);
        })
        .drop_without_applying_deltas();
    }
    out
}

#[test]
fn drawing_the_pane_writes_nothing_in_every_grouping() {
    let plugins = Plugins::new(Vec::<String>::new());
    let mut session = Session::new(openecraft_core::sample::demo_project(), None);
    let (rev, writes) = (session.history.rev, session.prj.writes());
    let mut st = BillUi::default();
    for by in GroupBy::ALL {
        st.by = by;
        assert_eq!(draw(&mut session, &plugins, &mut st), BillOut::default());
        assert!(!st.made.as_ref().unwrap().1.is_empty());
    }
    assert_eq!((session.history.rev, session.prj.writes(), session.has_open_ops()), (rev, writes, false));
}

#[test]
fn a_quantity_is_one_undo_step_and_the_list_follows() {
    let plugins = Plugins::new(Vec::<String>::new());
    let mut session = Session::new(openecraft_core::sample::demo_project(), None);
    let mut st = BillUi::default();
    session.wait_opened(&plugins);
    draw(&mut session, &plugins, &mut st);
    let of = |st: &BillUi, part: &str| st.made.as_ref().unwrap().1.iter().flat_map(|g| &g.lines).find(|l| l.part == part).unwrap().clone();
    let (part, used) = st.made.as_ref().unwrap().1.iter().flat_map(|g| &g.lines).find_map(|l| Some((l.part.clone(), l.uses.iter().find(|u| u.index > 0 && u.quantity == u.count as f32)?.clone()))).unwrap();
    let (before, rev, total) = (Project::clone(&session.prj), session.history.rev, of(&st, &part).quantity);
    set_quantity(&mut session, &plugins, &used.tag, used.index, used.count + 3).unwrap();
    assert_eq!(session.history.rev, rev + 1);
    session.refresh(&plugins, false);
    draw(&mut session, &plugins, &mut st);
    assert_eq!(of(&st, &part).quantity, total + 3.0);
    session.undo();
    assert_eq!(Project::clone(&session.prj), before);
    assert!(set_quantity(&mut session, &plugins, "-NOPE1", 1, 2).is_err());
}
