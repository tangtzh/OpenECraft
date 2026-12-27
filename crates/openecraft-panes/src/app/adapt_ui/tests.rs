use super::*;
use openecraft_core::sample::demo_project;

fn state() -> (AdaptPages, Project) {
    let mut target = demo_project();
    target.structures.aspects = vec![Aspect::Location];
    let mut source = demo_project();
    source.pages.iter_mut().for_each(|p| p.function = "A1".into());
    let chosen: Vec<usize> = (0..source.pages.len()).filter(|&i| !source.pages[i].symbols.is_empty() && transfer::copies(source.pages[i].kind)).take(2).collect();
    (AdaptPages::new(source, chosen, Some((None, None)), &target), target)
}

#[test]
fn the_dialog_starts_without_the_aspects_the_target_does_not_use_and_can_go_back() {
    let (mut state, target) = state();
    let function = state.source.pages[state.chosen[0]].function.clone();
    assert!(state.rows.iter().all(|r| r.structure.function.is_empty()));
    let at = target.pages.len();
    let made = state.preview(&target, 0, at).clone().unwrap();
    assert!(made.pages.iter().all(|p| !p.to.contains('=') && p.from.contains('=')), "{:?}", made.pages);
    state.reset();
    assert!(state.adapt().is_plain());
    assert_eq!(state.rows[0].structure.function, function);
}

#[test]
fn the_preview_follows_the_changes_and_names_what_is_wrong() {
    let (mut state, target) = state();
    let at = target.pages.len();
    state.rows[0].name = "900".into();
    assert_eq!(state.preview(&target, 0, at).as_ref().unwrap().pages[0].name, "900");
    state.rows[1].name = "900".into();
    assert!(state.preview(&target, 0, at).is_err(), "two copies of one name");
    state.rows[1].name.clear();
    let tag = state.preview(&target, 0, at).as_ref().unwrap().tags[0].0.clone();
    state.tags.insert(tag.clone(), "+NEW-K999".into());
    assert!(state.preview(&target, 0, at).as_ref().unwrap().tags.contains(&(tag, "+NEW-K999".into())));
}

#[test]
fn drawing_the_dialog_changes_nothing() {
    let (mut state, target) = state();
    let rows = state.rows.clone();
    let ctx = egui::Context::default();
    for _ in 0..2 {
        ctx.run_ui(egui::RawInput::default(), |ui| assert_eq!(adapt_pages(ui, &mut state, &target, 0, target.pages.len()), None)).textures_delta.clear();
    }
    assert_eq!(state.rows, rows);
}
