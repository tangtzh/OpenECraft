use super::*;
use crate::model::checks::Level;
use crate::revision;

fn project() -> Project {
    crate::sample::demo_project()
}

fn agent() -> Maker<'static> {
    Maker { origin: Origin::Mcp, name: "MCP (test)", date: "2026-12-26", ..Maker::default() }
}

/// What `maker` gets for the change `f` of `before`.
fn step(before: &Project, maker: &Maker, f: impl FnOnce(&mut Project)) -> Result<Project, String> {
    let mut after = before.clone();
    f(&mut after);
    let mut ops: Vec<Op> = crate::engine::diff(before, &after).into_iter().map(Op::Typed).collect();
    settle(before, &mut after, &mut ops, maker)?;
    // What the gate wrote is in the ops of the step.
    let mut replayed = before.clone();
    replayed.apply_step(&ops).unwrap();
    assert_eq!(replayed.check_settings, after.check_settings);
    assert_eq!(replayed.inspection, after.inspection);
    assert_eq!(replayed.wiring_marks, after.wiring_marks);
    Ok(after)
}

fn released() -> Project {
    let mut prj = project();
    prj.workflow = Default::default();
    revision::create(&mut prj, "A", "2026-01-01", "Anna", "first", true);
    prj
}

#[test]
fn a_person_does_everything_and_nothing_is_recorded() {
    let prj = released();
    let done = step(&prj, &Maker::default(), |p| {
        revision::delete(p, p.revisions.len() - 1).unwrap();
        p.check_settings.agents = AgentPolicy::None;
        p.check_settings.set_enabled("safety", false);
        p.check_settings.accepted.push(Accepted { id: "safety.1:2:3".into(), user: "Anna".into(), ..Default::default() });
    })
    .unwrap();
    assert!(done.check_settings.agent_changes.is_empty());
}

#[test]
fn a_program_releases_nothing_and_touches_no_release() {
    let prj = released();
    let last = prj.revisions.len() - 1;
    type Edit = fn(&mut Project, usize);
    let edits: [(&str, Edit); 7] = [
        ("release", |p, _| revision::create(p, "B", "", "", "", false)),
        ("delete", |p, i| _ = revision::delete(p, i).unwrap()),
        ("edit", |p, i| revision::edit(p, i, None, Some("Bob"), None).unwrap()),
        ("pages", |p, i| Arc::make_mut(&mut p.revisions[i].pages.0).truncate(1)),
        ("approvers", |p, _| p.workflow.approvers.push("Bob".into())),
        ("index", |p, _| p.info.revision = "Z".into()),
        ("unlock", |p, _| p.pages[0].locked = false),
    ];
    for (name, f) in edits {
        assert!(step(&prj, &agent(), |p| f(p, last)).is_err(), "{name}");
    }
    // Preparing the next one works: a draft that takes the change of a released page.
    let id = prj.pages[0].id;
    let next = step(&prj, &agent(), |p| _ = revision::start_next(p, &[id], "", "").unwrap()).unwrap();
    assert_eq!(next.revisions.last().unwrap().state, State::Draft);
}

#[test]
fn starting_a_revision_where_nothing_is_released_would_release_one() {
    let mut prj = project();
    prj.revisions.clear();
    prj.pages[0].locked = true;
    let id = prj.pages[0].id;
    assert!(step(&prj, &agent(), |p| _ = revision::start_next(p, &[id], "", "").unwrap()).is_err());
}

#[test]
fn approvals_and_the_pages_under_review_stay() {
    let mut prj = project();
    prj.workflow.approvers = vec!["Anna".into()];
    revision::create(&mut prj, "R1", "", "", "", false);
    let i = prj.revisions.len() - 1;
    // Submitting prepares, deciding completes.
    let sent = step(&prj, &agent(), |p| revision::submit(p, i).unwrap()).unwrap();
    assert!(step(&sent, &agent(), |p| revision::decide(p, i, "Anna", "", true, "").unwrap()).is_err());
    assert!(step(&sent, &agent(), |p| Arc::make_mut(&mut p.revisions[i].pages.0).truncate(1)).is_err());
}

#[test]
fn a_protection_is_only_put_on() {
    let prj = project();
    let id = prj.pages[0].id;
    let on = step(&prj, &agent(), |p| _ = p.protection.objects.insert(id, Default::default())).unwrap();
    assert!(step(&on, &agent(), |p| p.protection.objects.clear()).is_err());
}

#[test]
fn safety_findings_are_accepted_by_a_person_and_others_under_the_own_name() {
    let prj = project();
    let accept = |id: &str, user: &str| Accepted { id: id.into(), user: user.into(), note: "checked".into(), ..Default::default() };
    for check in SAFETY_CHECKS {
        assert!(step(&prj, &agent(), |p| p.check_settings.accepted.push(accept(&format!("{check}.1a:2:3"), ""))).is_err(), "{check}");
    }
    let e = step(&prj, &agent(), |p| p.check_settings.accepted.push(accept("wires.1a:2:3", "Anna"))).unwrap_err();
    assert!(e.contains("own name"), "{e}");
    let done = step(&prj, &agent(), |p| p.check_settings.accepted.push(accept("wires.1a:2:3", ""))).unwrap();
    let a = done.check_settings.accepted.last().unwrap();
    assert_eq!((a.user.as_str(), a.date.as_str()), ("MCP (test)", "2026-12-26"));
    assert_eq!(done.check_settings.agent_changes.last().unwrap().setting, "accepted");
    // Applied from a copy an agent without a name worked on.
    let copy = step(&prj, &Maker { name: "", ..agent() }, |p| p.check_settings.accepted.push(accept("wires.1a:2:3", ""))).unwrap();
    let applied = step(&prj, &agent(), |p| *p = copy.clone()).unwrap();
    assert_eq!(applied.check_settings.accepted, done.check_settings.accepted);
    assert_eq!(applied.check_settings.agent_changes.iter().map(|c| (&c.name, &c.by)).collect::<Vec<_>>(), done.check_settings.agent_changes.iter().map(|c| (&c.name, &c.by)).collect::<Vec<_>>());
    // Pointed at another finding it is another acceptance.
    assert!(step(&done, &agent(), |p| p.check_settings.accepted.last_mut().unwrap().id = "safety.1a:2:3".into()).is_err());
    // Taken back it counts again: allowed.
    assert!(step(&done, &agent(), |p| p.check_settings.accepted.clear()).is_ok());
}

#[test]
fn the_inspection_report_is_filled_in_but_not_signed() {
    let mut prj = project();
    prj.inspection.results.push(TestResult { circuit: "-F1".into(), polarity: "ok".into(), tester: "Anna".into(), ..Default::default() });
    let edits: [fn(&mut Inspection); 8] = [
        |i| i.header.signed_by = "Anna".into(),
        |i| i.header.signed_on = "2026-12-26".into(),
        |i| i.header.inspector = "Anna".into(),
        |i| _ = i.header.checks.insert("labels".into(), "ok".into()),
        |i| _ = i.header.limits.insert("insulation".into(), 0.1),
        |i| i.results[0].polarity = "failed".into(),
        |i| i.results[0].tester = "Bob".into(),
        |i| i.results.clear(),
    ];
    for (n, f) in edits.into_iter().enumerate() {
        assert!(step(&prj, &agent(), |p| f(&mut p.inspection)).is_err(), "{n}");
    }
    let measured = |p: &mut Project| {
        p.inspection.results[0].insulation = "500".into();
        p.inspection.header.ze = "0.2".into();
    };
    step(&prj, &agent(), measured).unwrap();
    step(&prj, &agent(), |p| p.inspection.results[0].circuit = "-F2".into()).unwrap();
    // Signed: no change, which would take the signature away.
    prj.inspection.header.signed_by = "Anna".into();
    assert!(step(&prj, &agent(), measured).is_err());
    step(&prj, &agent(), |p| p.inspection.results[0].circuit = "-F2".into()).unwrap();
}

#[test]
fn the_setting_decides_about_check_settings() {
    let off = |check: &'static str| move |p: &mut Project| p.check_settings.set_enabled(check, false);
    let mut prj = project();
    // The default records: what, the value before, who and when.
    let done = step(&prj, &agent(), off("safety")).unwrap();
    let c = done.check_settings.agent_changes.iter().find(|c| c.setting == "check").unwrap();
    assert_eq!((c.before.as_str(), c.after.as_str(), c.by.as_str(), c.date.as_str()), ("on", "off", "MCP (test)", "2026-12-26"));
    assert!(c.name.starts_with("safety"));
    assert_eq!(changes_since_release(&done).len(), done.check_settings.agent_changes.len());

    prj.check_settings.agents = AgentPolicy::SuggestSafety;
    step(&prj, &agent(), off("wires")).unwrap();
    let edits: [fn(&mut Project); 7] = [
        |p| p.check_settings.set_enabled("safety", false),
        |p| p.check_settings.set_level("short_circuit.1a", Some(Level::Off)),
        |p| p.check_settings.active_mut().trades = vec!["fluid".into()],
        |p| p.check_settings.active_mut().change("safety", |e| e.severity = Some(Level::Info)),
        |p| p.check_settings.reopen_changed = !p.check_settings.reopen_changed,
        |p| p.electrical.standards.push("x".into()),
        |p| p.electrical.rule_sets.push(crate::model::rules::RuleSet { name: "x".into(), ..Default::default() }),
    ];
    for (n, f) in edits.into_iter().enumerate() {
        assert!(step(&prj, &agent(), f).is_err(), "{n}");
    }
    // A scheme that is not used may switch it off, using it may not.
    let made = step(&prj, &agent(), |p| {
        let mut s = CheckScheme { name: "weak".into(), ..Default::default() };
        s.change("safety", |e| e.enabled = false);
        p.check_settings.add(s);
    })
    .unwrap();
    let id = made.check_settings.schemes.iter().find(|s| s.name == "weak").unwrap().id.clone();
    assert!(step(&made, &agent(), |p| p.check_settings.scheme_id = id).is_err());

    prj.check_settings.agents = AgentPolicy::None;
    assert!(step(&prj, &agent(), off("wires")).is_err());
    assert!(step(&prj, &agent(), |p| p.check_settings.accepted.push(Accepted { id: "wires.1:2:3".into(), ..Default::default() })).is_err());
    step(&prj, &agent(), |p| p.info.name = "other".into()).unwrap();
}

/// A check scheme of a standard counts like one of the project (3.6 PR 7).
#[test]
fn the_check_scheme_of_a_standard_is_held_to_the_setting_too() {
    let mut prj = project();
    let scheme = |weak: bool| {
        let mut s = CheckScheme { name: "House".into(), ..Default::default() };
        if weak {
            s.change("safety", |e| e.enabled = false);
        }
        s
    };
    prj.standards.libraries.entry("acme".into()).or_default().check_scheme = vec![scheme(false)];
    prj.standards.libraries.entry("weak".into()).or_default().check_scheme = vec![scheme(true)];
    prj.standards.order = vec!["acme".into(), "weak".into()];
    prj.sync_library_ids(&prj.clone());
    prj.check_settings.scheme_id = prj.id_of_key("check_scheme", "House").unwrap();
    assert_eq!(prj.checks().scheme.map(|s| s.enabled("safety")), Some(true));
    let edits: [fn(&mut Project); 2] = [
        |p| p.standards.order = vec!["weak".into(), "acme".into()],
        |p| p.standards.libraries.get_mut("acme").unwrap().check_scheme[0].change("safety", |e| e.enabled = false),
    ];
    for (n, f) in edits.into_iter().enumerate() {
        prj.check_settings.agents = AgentPolicy::All;
        let done = step(&prj, &agent(), f).unwrap();
        assert!(!done.checks().is_enabled("safety"), "{n}");
        assert!(changes_since_release(&done).iter().any(|c| c.safety), "{n}: {:?}", done.check_settings.agent_changes);
        for policy in [AgentPolicy::SuggestSafety, AgentPolicy::None] {
            prj.check_settings.agents = policy;
            assert!(step(&prj, &agent(), f).is_err(), "{n} {policy:?}");
        }
    }
    // Another item of a standard is no check setting.
    step(&prj, &agent(), |p| p.standards.libraries.get_mut("acme").unwrap().revision_style.push(Default::default())).unwrap();
}

#[test]
fn a_program_changes_neither_the_setting_nor_the_record() {
    let mut prj = project();
    for (from, to) in [(AgentPolicy::None, AgentPolicy::All), (AgentPolicy::All, AgentPolicy::None)] {
        prj.check_settings.agents = from;
        assert!(step(&prj, &agent(), |p| p.check_settings.agents = to).is_err());
        assert!(step(&prj, &agent(), |p| p.check_settings = CheckSettings { agents: to, ..Default::default() }).is_err());
    }
    prj.check_settings.agents = AgentPolicy::All;
    let done = step(&prj, &agent(), |p| p.check_settings.set_enabled("wires", false)).unwrap();
    let cleared = step(&done, &agent(), |p| p.check_settings.agent_changes.clear()).unwrap();
    assert_eq!(cleared.check_settings.agent_changes, done.check_settings.agent_changes);
}

#[test]
fn only_the_command_line_asks() {
    let prj = released();
    let i = prj.revisions.len() - 1;
    let run = |origin, ask: fn(&str) -> bool| step(&prj, &Maker { origin, ask: asked(ask), person: "Kim", ..agent() }, |p| _ = revision::delete(p, i).unwrap());
    assert!(run(Origin::Cli, |_| true).is_ok());
    assert!(run(Origin::Cli, |_| false).is_err());
    assert!(run(Origin::Mcp, |_| true).is_err());
    assert!(run(Origin::Plugin, |_| true).is_err());
}

#[test]
fn code_in_the_editor_is_no_person() {
    let prj = released();
    let i = prj.revisions.len() - 1;
    let maker = Maker { code: Some("acme"), ..Maker::default() };
    assert!(step(&prj, &maker, |p| _ = revision::delete(p, i).unwrap()).is_err());
    let done = step(&prj, &maker, |p| p.check_settings.set_enabled("wires", false)).unwrap();
    assert_eq!(done.check_settings.agent_changes[0].by, "acme");
}

#[test]
fn a_project_without_the_setting_lets_programs_change_all() {
    let s: CheckSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(s.agents, AgentPolicy::All);
    assert!(!serde_json::to_string(&s).unwrap().contains("agents"));
    // One of a newer build is taken strictly.
    let s: CheckSettings = serde_json::from_str(r#"{"agents":"ask_first"}"#).unwrap();
    assert_eq!(s.agents, AgentPolicy::None);
}

#[test]
fn the_record_starts_anew_with_a_release() {
    let prj = project();
    let done = step(&prj, &agent(), |p| p.check_settings.set_enabled("wires", false)).unwrap();
    let mut next = done.clone();
    next.workflow = Default::default();
    revision::create(&mut next, "A", "", "", "", false);
    assert!(changes_since_release(&next).is_empty());
    let more = step(&next, &agent(), |p| p.check_settings.set_enabled("emc", false)).unwrap();
    assert_eq!(changes_since_release(&more).len(), 1);
    assert!(change_text(changes_since_release(&more)[0]).contains("emc"));
}

#[test]
fn a_step_without_a_guarded_part_is_told_by_its_ops() {
    let prj = released();
    let touched = |f: fn(&mut Project)| {
        let mut after = prj.clone();
        f(&mut after);
        Touched::of(&crate::engine::diff(&prj, &after).into_iter().map(Op::Typed).collect::<Vec<_>>())
    };
    assert!(touched(|p| p.pages.iter_mut().flat_map(|pg| &mut pg.symbols).next().unwrap().pos.x += 5.0).is_empty());
    assert!(touched(|p| p.pages[0].description = "x".into()).is_empty());
    assert!(touched(|p| p.cables.clear()).is_empty());
    assert!(!touched(|p| p.pages[0].locked = false).is_empty());
    assert!(!touched(|p| p.inspection.header.ze = "1".into()).is_empty());
    assert!(!touched(|p| p.protection.objects.insert(1, Default::default()).map_or((), |_| ())).is_empty());
}

#[test]
fn undo_and_redo_of_a_program_neither_remove_nor_bring_back_a_sign_off() {
    let before = project();
    let ops = |a: &Project, b: &Project| crate::engine::diff(a, b).into_iter().map(Op::Typed).collect::<Vec<_>>();
    let mut release = before.clone();
    release.workflow = Default::default();
    revision::create(&mut release, "Z", "", "", "", true);
    let mut signed = before.clone();
    signed.inspection.header.signed_by = "Anna".into();
    let mut accepted = before.clone();
    accepted.check_settings.accepted.push(Accepted { id: "safety.1:2:3".into(), ..Default::default() });
    for (name, after) in [("release", &release), ("signature", &signed), ("policy", &{ let mut p = before.clone(); p.check_settings.agents = AgentPolicy::None; p })] {
        for own in [true, false] {
            assert!(moved(after, &ops(after, &before), own).is_some(), "undo {name}");
            assert!(moved(&before, &ops(&before, after), own).is_some(), "redo {name}");
        }
    }
    // The acceptance taken back makes the finding count again; brought back it is a sign-off.
    assert!(moved(&accepted, &ops(&accepted, &before), false).is_none());
    assert!(moved(&before, &ops(&before, &accepted), false).is_some());
    let mut drawn = before.clone();
    drawn.pages[0].description = "x".into();
    assert!(moved(&drawn, &ops(&drawn, &before), false).is_none());
    // Its own protection a program may take back.
    let mut on = before.clone();
    on.protection.objects.insert(before.pages[0].id, Default::default());
    assert!(moved(&on, &ops(&on, &before), true).is_none() && moved(&on, &ops(&on, &before), false).is_some());
}

fn no_finding(_: &Project, _: &str) -> Option<Issue> {
    None
}

fn asked(confirm: fn(&str) -> bool) -> Option<Ask<'static>> {
    Some(Ask { confirm, finding: &no_finding })
}

/// A command somebody prepared with a harmless text: the person sees, and signs, what the project says.
#[test]
fn the_question_shows_the_finding_of_the_project_and_the_name_of_the_settings() {
    fn found(_: &Project, key: &str) -> Option<Issue> {
        (key == "safety.1a:2:3").then(|| Issue::plain(Severity::Error, "Stop reaches PL a, PL e is required".to_string(), Some((0, 0))))
    }
    fn told(question: &str) -> bool {
        ["Stop reaches PL a, PL e is required", "Error", "Kim"].iter().all(|w| question.contains(w)) && !question.contains("typo")
    }
    let prj = project();
    let cli = Maker { origin: Origin::Cli, person: "Kim", date: "2026-12-26", ask: Some(Ask { confirm: told, finding: &found }), ..Maker::default() };
    let accept = |id: &'static str| move |p: &mut Project| p.check_settings.accepted.push(Accepted { id: id.into(), message: "A typo in a text".into(), user: "Anna".into(), ..Default::default() });
    let done = step(&prj, &cli, accept("safety.1a:2:3")).unwrap();
    let a = done.check_settings.accepted.last().unwrap();
    assert_eq!((a.user.as_str(), a.message.as_str()), ("Kim", "Stop reaches PL a, PL e is required"));
    assert!(!a.content.is_empty());
    // Nothing the project does not say is signed, whatever the answer; also not beside something else.
    let yes = Maker { ask: Some(Ask { confirm: |_| true, finding: &found }), ..cli };
    assert!(step(&prj, &yes, accept("safety.1a:9:9")).is_err());
    let both = |p: &mut Project| {
        p.check_settings.agents = AgentPolicy::None;
        accept("safety.1a:9:9")(p);
    };
    assert!(step(&prj, &yes, both).is_err());
    // All that a step signs is named, not only the first of it.
    let all = Maker { ask: Some(Ask { confirm: |q| q.contains("set_agent_check_policy") && q.contains("PL e is required"), finding: &found }), ..cli };
    let both = |p: &mut Project| {
        p.check_settings.agents = AgentPolicy::None;
        accept("safety.1a:2:3")(p);
    };
    step(&prj, &all, both).unwrap();
    // Without a name nobody signs, whatever the answer.
    let e = step(&prj, &Maker { person: " ", ..yes }, |p| p.inspection.header.signed_by = "Anna".into()).unwrap_err();
    assert!(e.contains("project.identity"), "{e}");
    // The report is signed with the result it has.
    let done = step(&prj, &Maker { ask: asked(|q| q.contains("Kim") && q.contains("Result of the inspection report")), ..cli }, |p| p.inspection.header.signed_by = "Anna".into()).unwrap();
    assert_eq!(done.inspection.header.signed_by, "Kim");
}

#[test]
fn a_cleared_signature_is_told() {
    let mut signed = project();
    signed.inspection.header.signed_by = "Anna".into();
    let cleared = |f: fn(&mut Project)| {
        let mut after = signed.clone();
        f(&mut after);
        let ops: Vec<Op> = crate::engine::diff(&signed, &after).into_iter().map(Op::Typed).collect();
        signature_cleared(&signed, &after, &ops)
    };
    assert!(cleared(|p| _ = crate::inspection::set_header_all(p, [("ze", "0.3")]).unwrap()).unwrap().contains("Anna"));
    assert!(cleared(|p| p.inspection.header.signed_by.clear()).is_none(), "by hand");
    assert!(cleared(|p| p.pages[0].description = "x".into()).is_none());
}

#[test]
fn a_program_takes_over_no_branch_that_brings_a_sign_off() {
    let before = project();
    let history = History::new(&before);
    let mut drawn = before.clone();
    drawn.pages[0].description = "x".into();
    let mut signed = drawn.clone();
    signed.inspection.header.signed_by = "Anna".into();
    signed.check_settings.accepted.push(Accepted { id: "safety.1:2:3".into(), user: "Anna".into(), ..Default::default() });
    let run = |after: &Project, origin, ask: Option<fn(&str) -> bool>| {
        let ops: Vec<Op> = crate::engine::diff(&before, after).into_iter().map(Op::Typed).collect();
        (take_over(&history, after, &ops, origin, ask.and_then(asked)), super::brought(&before, after, &ops))
    };
    let (taken, brought) = run(&signed, Origin::Mcp, Some(|_| true));
    assert!(taken.is_err());
    assert_eq!(brought.len(), 2, "all of them are told: {brought:?}");
    assert!(run(&signed, Origin::Cli, None).0.is_err());
    assert!(run(&signed, Origin::Cli, Some(|q| q.contains("safety.1:2:3") && q.contains("Sign the inspection report"))).0.is_ok());
    assert!(run(&signed, Origin::Editor, None).0.is_ok());
    let (taken, brought) = run(&drawn, Origin::Mcp, None);
    assert!(taken.is_ok() && brought.is_empty());
}

#[test]
fn a_lower_performance_level_goes_the_way_of_a_safety_check() {
    use crate::model::safety::{Pl, SafetyFunction};
    let function = |name: &str, required| SafetyFunction { name: name.into(), required, ..Default::default() };
    let mut prj = project();
    prj.electrical.safety = vec![function("Stop", Pl::D), function("Door", Pl::C)];
    // Both accepted by a person.
    for f in prj.electrical.safety.clone() {
        for mut i in crate::safety::problems_of(&prj, &f) {
            i.check = "safety".into();
            prj.check_settings.accepted.push(Accepted { id: i.finding_key(), message: f.name.clone(), user: "Anna".into(), ..Default::default() });
        }
    }
    let of = |p: &Project, name: &str| p.check_settings.accepted.iter().filter(|a| a.message == name).count();
    assert!(of(&prj, "Stop") > 0 && of(&prj, "Door") > 0);
    let lower: fn(&mut Project) = |p| p.electrical.safety[0].required = Pl::B;
    let remove: fn(&mut Project) = |p| _ = p.electrical.safety.remove(0);
    let rename: fn(&mut Project) = |p| p.electrical.safety[0].name = "Halt".into();
    let raise: fn(&mut Project) = |p| p.electrical.safety[0].required = Pl::E;
    let add: fn(&mut Project) = |p| p.electrical.safety.push(SafetyFunction { name: "New".into(), ..Default::default() });
    for (f, after) in [(lower, "PL b"), (remove, ""), (rename, "")] {
        let done = step(&prj, &agent(), f).unwrap();
        let c = done.check_settings.agent_changes.iter().find(|c| c.setting == "safety_function" && c.name == "Stop").unwrap();
        assert_eq!((c.before.as_str(), c.after.as_str()), ("PL d", after));
        assert_eq!((of(&done, "Stop"), of(&done, "Door")), (0, of(&prj, "Door")), "only its own acceptance lapses");
    }
    let raised = step(&prj, &agent(), raise).unwrap();
    assert_eq!(raised.check_settings.agent_changes.len(), 1);
    assert_eq!(of(&raised, "Stop"), of(&prj, "Stop"));
    for policy in [AgentPolicy::SuggestSafety, AgentPolicy::None] {
        prj.check_settings.agents = policy;
        for (n, f) in [lower, remove, rename].into_iter().enumerate() {
            assert!(step(&prj, &agent(), f).is_err(), "{policy:?} {n}");
        }
        assert!(step(&prj, &agent(), raise).is_ok() && step(&prj, &agent(), add).is_ok(), "{policy:?}");
    }
}

/// The one safeguard of the default: what a program did to a safety check stands first and stays until the release.
#[test]
fn a_weakened_safety_check_stays_listed_until_the_release() {
    let set = |check: &'static str, on: bool| move |p: &mut Project| p.check_settings.set_enabled(check, on);
    let names = |p: &Project| changes_since_release(p).iter().filter(|c| c.setting == "check").map(|c| (check_of(&c.name).to_string(), c.after.clone(), c.safety)).collect::<Vec<_>>();
    let mut prj = project();
    prj.workflow = Default::default();
    // Switched off and on again, then another check: the safety check stands first, both of its changes are there.
    let mut p = prj.clone();
    for f in [set("safety", false), set("safety", true)] {
        p = step(&p, &agent(), f).unwrap();
    }
    p = step(&p, &agent(), set("wires", false)).unwrap();
    let safety = |after: &str| ("safety".to_string(), after.to_string(), true);
    assert_eq!(names(&p), [safety("on"), safety("off"), ("wires".to_string(), "off".to_string(), false)]);
    // Saved and opened.
    let kept = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(names(&kept), names(&p));
    assert_eq!(kept.check_settings.agent_changes, p.check_settings.agent_changes);
    let (folder, _) = crate::storage::join(&crate::storage::split(&p).unwrap()).unwrap();
    assert_eq!(folder.check_settings.agent_changes, p.check_settings.agent_changes);
    // Merged with a side on which a program changed something else: the records of both.
    for start in [prj.clone(), p.clone()] {
        let ours = step(&start, &agent(), set("short_circuit", false)).unwrap();
        let theirs = step(&start, &agent(), set("emc", false)).unwrap();
        let files = |p: &Project| crate::storage::split(p).unwrap();
        let (merged, conflicts) = crate::storage::merge::merge_files(&files(&start), &files(&ours), &files(&theirs));
        assert!(!conflicts.iter().any(|c| c.contains("agent_changes")), "{conflicts:?}");
        let merged = crate::storage::join(&merged).unwrap().0;
        for side in [&ours, &theirs] {
            assert!(side.check_settings.agent_changes.iter().all(|c| merged.check_settings.agent_changes.contains(c)));
        }
        assert!(changes_since_release(&merged)[0].safety);
    }
    // Gone with the release that a person made after seeing it, and only then.
    let mut out = p.clone();
    revision::create(&mut out, "Z", "", "", "", false);
    assert!(changes_since_release(&out).is_empty());
    assert_eq!(out.check_settings.agent_changes.len(), p.check_settings.agent_changes.len(), "the record itself stays");
    let later = step(&out, &agent(), set("safety", false)).unwrap();
    assert_eq!(names(&later), [safety("off")]);
}

#[test]
fn what_the_settings_hide_of_the_safety_checks_is_counted() {
    use crate::model::safety::SafetyFunction;
    let mut prj = project();
    prj.electrical.safety = vec![SafetyFunction { name: "Stop".into(), ..Default::default() }];
    let an = crate::analysis::Analysis::build(&prj);
    assert!(hidden(&prj, &an).is_empty(), "nothing is hidden");
    // Every check of the list can be counted.
    let mut all = prj.clone();
    SAFETY_CHECKS.iter().for_each(|c| all.check_settings.set_enabled(c, false));
    let counts = hidden(&all, &an);
    assert!(counts.iter().any(|(c, n)| *c == "safety" && *n == crate::safety::problems(&prj).len()), "{counts:?}");
    let mut lowered = prj.clone();
    lowered.check_settings.active_mut().change("safety", |e| e.severity = Some(Level::Info));
    assert_eq!(hidden(&lowered, &an), [("safety", 1)]);
    lowered.check_settings.active_mut().change("safety", |e| e.severity = Some(Level::Error));
    assert!(hidden(&lowered, &an).is_empty(), "a higher level hides nothing");
    let mut trades = prj.clone();
    trades.check_settings.active_mut().trades = vec!["fluid".into()];
    assert!(hidden(&trades, &an).iter().any(|(c, _)| *c == "safety"));
}

/// The demo with two wired wires, the first found correct by Anna; `person`: only a person checks.
fn wired(person: bool) -> (Project, Vec<crate::panel::RoutedWire>) {
    use crate::wiring::{set_check, set_state, State};
    let mut prj = project();
    let wires = crate::analysis::Analysis::build(&prj).wiring[..2].to_vec();
    wires.iter().for_each(|w| set_state(&mut prj, w, State::Wired, "").unwrap());
    set_check(&mut prj, &wires[0], Some(crate::wiring::Verdict::Correct), "Anna", "2026-01-01", "").unwrap();
    prj.check_settings.person_checks_wiring = person;
    (prj, wires)
}

#[test]
fn a_program_checks_wires_under_its_own_name() {
    use crate::wiring::{set_check, verdict_of, Verdict};
    let (prj, wires) = wired(false);
    for verdict in [Verdict::Correct, Verdict::Wrong] {
        // Whatever name and date it writes.
        let after = step(&prj, &agent(), |p| set_check(p, &wires[1], Some(verdict), "Anna", "1999-01-01", "").unwrap()).unwrap();
        let c = verdict_of(&after, &wires[1]).unwrap();
        assert_eq!((c.verdict, c.by.as_str(), c.date.as_str()), (verdict, "MCP (test)", "2026-12-26"));
        assert_eq!(verdict_of(&after, &wires[0]).unwrap().by, "Anna", "the verdict of a person stays hers");
    }
    // The verdict of a person replaced, or only given another name: that of the program.
    let after = step(&prj, &agent(), |p| set_check(p, &wires[0], Some(Verdict::Correct), "Kim", "", "").unwrap()).unwrap();
    assert_eq!(verdict_of(&after, &wires[0]).unwrap().by, "MCP (test)");
    let after = step(&prj, &Maker::default(), |p| set_check(p, &wires[1], Some(Verdict::Correct), "Kim", "2026-12-27", "").unwrap()).unwrap();
    assert_eq!(verdict_of(&after, &wires[1]).unwrap().by, "Kim", "a person in the editor");
}

#[test]
fn the_check_of_the_wiring_can_be_left_to_a_person() {
    use crate::wiring::{set_check, set_state, verdict_of, State, Verdict};
    let (prj, wires) = wired(true);
    let refused = |f: &dyn Fn(&mut Project)| step(&prj, &agent(), f).unwrap_err();
    assert!(refused(&|p| set_check(p, &wires[1], Some(Verdict::Correct), "Anna", "", "").unwrap()).contains("left to a person"));
    refused(&|p| set_check(p, &wires[1], Some(Verdict::Wrong), "Anna", "", "").unwrap());
    // Nor does it take one back or change who gave it.
    refused(&|p| set_check(p, &wires[0], None, "", "", "").unwrap());
    refused(&|p| set_state(p, &wires[0], State::Open, "").unwrap());
    refused(&|p| p.wiring_marks.clear());
    refused(&|p| p.wiring_marks[0].check.as_mut().unwrap().by = "Kim".into());
    // Wiring itself is no verdict, and a renamed device keeps the one it has.
    step(&prj, &agent(), |p| set_state(p, &wires[1], State::Problem, "").unwrap()).unwrap();
    let tag = wires[0].from.split(':').next().unwrap().to_string();
    let after = step(&prj, &agent(), |p| crate::ops::rename_device(p, &tag, "-K77")).unwrap();
    assert_eq!(after.wiring_marks[0].check.as_ref().unwrap().by, "Anna");
    let after = step(&prj, &Maker::default(), |p| set_check(p, &wires[1], Some(Verdict::Correct), "Kim", "", "").unwrap()).unwrap();
    assert_eq!(verdict_of(&after, &wires[1]).unwrap().by, "Kim");
}

#[test]
fn only_a_person_says_who_checks_the_wiring() {
    for person in [false, true] {
        let (prj, _) = wired(person);
        let change = |p: &mut Project| p.check_settings.person_checks_wiring = !person;
        assert!(step(&prj, &agent(), change).is_err());
        step(&prj, &Maker::default(), change).unwrap();
    }
}
