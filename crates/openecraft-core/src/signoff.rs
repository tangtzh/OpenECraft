//! What stays with a person (D-H1): releases, approvals and safety sign-offs, and what programs may change of the
//! check settings ([`AgentPolicy`]). One gate for every way in: it reads the recorded ops of a step, so that the command,
//! plugin, script or tool that made the step does not matter (`docs/architecture/automation.md`, "Sign-offs and check
//! settings"). A step whose ops touch nothing it guards ([`Touched`]) costs a look at them; else only the guarded parts
//! are compared, never the pages.

use crate::engine::{Object, FieldValue, Op, Origin, PropRef, TypedOp, Value};
use crate::error_kind::{coded, ErrorKind};
use crate::history::History;
use crate::inspection::Field;
use crate::issue::{Issue, Severity};
use crate::model::checks::{Accepted, AgentChange, AgentPolicy, CheckEntry, CheckScheme, CheckSettings, Level};
use crate::model::inspection::{Inspection, TestResult};
use crate::model::revision::{Revision, State};
use crate::model::safety::SafetyFunction;
use crate::model::wiring::{WireCheck, WiringMark};
use crate::model::Project;
use openecraft_i18n::{tr, tr_const, tr_fmt};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The checks whose findings only a person accepts: functional safety, and short circuit with what has to withstand it.
/// The check of the short-circuit current rating (SCCR) goes here when there is one.
pub const SAFETY_CHECKS: &[&str] = &["safety", "short_circuit", "busbar_ratings", "assembly_ratings"];

/// The trade of the [`SAFETY_CHECKS`]: a scheme limited to others does not run them.
pub const SAFETY_TRADE: &str = "electrical";

/// The check of a message code (`check.hash`) or finding key (`check.hash:…`).
fn check_of(code: &str) -> &str {
    code.split(['.', ':', ' ']).next().unwrap_or_default()
}

pub fn is_safety(code: &str) -> bool {
    SAFETY_CHECKS.contains(&check_of(code))
}

/// The name of an agent that gave none.
const MCP: &str = "MCP";

/// The question to a person at the terminal (the command line only).
#[derive(Clone, Copy)]
pub struct Ask<'a> {
    /// Shows the text and takes the answer.
    pub confirm: fn(&str) -> bool,
    /// The finding with this key in the project as it is, found by running its check now: what is signed is what the
    /// project says, not what the caller wrote.
    pub finding: &'a dyn Fn(&Project, &str) -> Option<Issue>,
}

/// Who makes a step.
#[derive(Clone, Copy, Default)]
pub struct Maker<'a> {
    pub origin: Origin,
    /// The external plugin or stored script whose command it is.
    pub code: Option<&'a str>,
    /// The front end's name of the program ([`crate::history::Program`]); empty: by its origin.
    pub name: &'a str,
    pub date: &'a str,
    /// The person of this computer by its settings: who signs what is confirmed at the terminal.
    pub person: &'a str,
    /// Asks the person at the terminal whether to complete what the text names (the command line only).
    pub ask: Option<Ask<'a>>,
}

impl Maker<'_> {
    /// An edit in the editor that no plugin or script made.
    pub fn is_person(&self) -> bool {
        self.origin == Origin::Editor && self.code.is_none()
    }

    fn label(&self) -> String {
        let front = match (self.name.trim(), self.origin) {
            ("", Origin::Mcp) => MCP,
            ("", Origin::Cli) => "command line",
            ("", _) => "",
            (name, _) => name,
        };
        match self.code {
            // Started in the editor by hand or by an event: no agent has to do with it.
            Some(code) if front.is_empty() || matches!(self.origin, Origin::Editor | Origin::Plugin) => code.to_string(),
            Some(code) => format!("{code} ({front})"),
            None if front.is_empty() => "program".into(),
            None => front.to_string(),
        }
    }
}

/// The project fields that hold what the gate guards.
const GUARDED: &[&str] = &["revisions", "workflow", "protection", "review", "check_settings", "electrical", "inspection", "info", "standards", "library_ids", "wiring_marks"];

/// What of the guarded parts the ops of a step touch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Touched {
    fields: BTreeSet<&'static str>,
    /// Pages the step unlocks.
    unlocked: Vec<u64>,
    /// The page list is set whole (files that repeat ids): only the locks of the pages are compared.
    pages_replaced: bool,
}

impl Touched {
    pub fn of(ops: &[Op]) -> Touched {
        let mut t = Touched::default();
        for op in ops {
            match op {
                Op::Typed(TypedOp::SetField { after, .. }) => {
                    let name = after.name();
                    t.pages_replaced |= name == "pages";
                    t.fields.extend(GUARDED.iter().find(|g| **g == name));
                }
                Op::Typed(TypedOp::SetProp { object, prop: PropRef::PageLocked, after: Value::Flag(false), .. }) => t.unlocked.push(*object),
                Op::Typed(TypedOp::Update { object, before: Object::Page(was), after: Object::Page(is), .. }) if was.locked && !is.locked => t.unlocked.push(*object),
                Op::Typed(_) => {}
                // No step of a program: the project as a whole.
                Op::Rebase(_) | Op::ReplaceProject => {
                    t.fields.extend(GUARDED);
                    t.pages_replaced = true;
                }
            }
        }
        t
    }

    /// The step has nothing the gate guards.
    pub fn is_empty(&self) -> bool {
        *self == Touched::default()
    }

    fn has(&self, field: &str) -> bool {
        self.fields.contains(field)
    }

    /// The check scheme in use may come from a standard, found by its library ID.
    fn standards(&self) -> bool {
        self.has("standards") || self.has("library_ids")
    }
}

/// What a step completes or changes that is left to a person.
#[derive(Clone, Debug, PartialEq)]
pub struct Sign {
    /// Why a program may not make the step and what a person has to do.
    pub reason: String,
    /// What exactly is signed, by name.
    pub what: Vec<String>,
    /// It accepts findings: their text comes from the caller and is not what is shown to who signs.
    findings: bool,
}

fn sign(reason: &str, what: Vec<String>) -> Option<Sign> {
    Some(Sign { reason: reason.to_string(), what, findings: false })
}

/// [`settle`] for the step `ops` on top of `history`, made by `origin` through the plugin or script `code`.
pub fn settle_step(history: &History, after: &mut Project, ops: &mut Vec<Op>, origin: Origin, code: Option<&str>, ask: Option<Ask>) -> Result<(), String> {
    let code = code.or_else(|| history.cause.as_ref().map(|c| c.plugin.as_str()));
    let program = &history.program;
    let maker = Maker { origin, code, name: &program.name, date: "", person: &program.person, ask };
    if maker.is_person() || Touched::of(ops).is_empty() {
        return Ok(());
    }
    let date = program.today.map(|today| today()).unwrap_or_default();
    settle(history.committed(), after, ops, &Maker { date: &date, ..maker })
}

/// Refuses the step `ops` from `before` to `after` when it completes what stays with a person, or changes check settings
/// its maker may not; else records in `after` what a program changed of them, as further ops of the step. A step of a
/// person passes as it is.
pub fn settle(before: &Project, after: &mut Project, ops: &mut Vec<Op>, maker: &Maker) -> Result<(), String> {
    let touched = Touched::of(ops);
    if maker.is_person() || touched.is_empty() {
        return Ok(());
    }
    if let Some(sign) = completed(before, after, &touched, false).or_else(|| not_allowed(before, after, &touched, &maker.label())) {
        // The answer of the person at the terminal makes it their step, under their own name.
        let Some(ask) = maker.ask.filter(|_| maker.origin == Origin::Cli) else { return Err(coded(ErrorKind::Refused, sign.reason)) };
        if maker.person.trim().is_empty() {
            return Err(coded(ErrorKind::Refused, tr("A sign-off needs your name: set project.identity in the settings of this computer, then run the command again").to_string()));
        }
        // Everything the step signs, each as the project has it.
        let found = found(before, after, &ask)?;
        let mut what = found.iter().map(|(_, i)| finding_text(after, i)).collect::<Vec<_>>();
        what.extend(signs(before, after, &touched, false).filter(|s| !s.findings).flat_map(|s| s.what));
        if !sign.findings && !what.iter().any(|w| sign.what.contains(w)) {
            what.extend(sign.what);
        }
        if before.inspection != after.inspection {
            what.push(report_text(after));
        }
        let what = what.iter().map(|w| format!("  {w}\n")).collect::<String>();
        let question = format!("{}\n{what}{}", sign.reason, tr_fmt!("Signed as: {}", maker.person));
        if !(ask.confirm)(&question) {
            return Err(coded(ErrorKind::Refused, sign.reason));
        }
        sign_as(before, after, ops, maker, &found);
        return Ok(());
    }
    // The verdicts a program gave on wires carry its name, whatever it wrote there.
    if touched.has("wiring_marks") {
        name_checks(before, after, ops, &maker.label(), maker.date);
    }
    let rules = touched.has("electrical") && (rules_of(before) != rules_of(after) || !level_changes(before, after).is_empty());
    if !touched.has("check_settings") && !rules && !touched.standards() {
        return Ok(());
    }
    let changes = check_changes(before, after);
    if changes.is_empty() && !touched.has("check_settings") && !rules {
        return Ok(());
    }
    let by = maker.label();
    let old = after.check_settings.clone();
    // What was accepted for a safety function was accepted for the level it had: by the finding, or by its text, as the
    // key of a finding accepted in another language is another one.
    let weaker = weakened(before, after);
    let lapsed = lapsed(before, &weaker);
    let about = |a: &Accepted| is_safety(&a.id) && weaker.iter().any(|f| !f.name.is_empty() && a.message.contains(&f.name));
    let s = &mut after.check_settings;
    s.accepted.retain(|a| !lapsed.contains(&a.id) && !about(a));
    for a in s.accepted.iter_mut().filter(|a| is_new(a, &before.check_settings.accepted)) {
        a.user.clone_from(&by);
        if a.date.is_empty() {
            a.date = maker.date.to_string();
        }
    }
    for x in s.suggestions.iter_mut().filter(|x| !before.check_settings.suggestions.contains(x)) {
        (x.by, x.date) = (by.clone(), maker.date.to_string());
    }
    // From the record before, whatever the program wrote there.
    s.agent_changes.clone_from(&before.check_settings.agent_changes);
    s.agent_changes.extend(changes.into_iter().map(|c| AgentChange { id: fresh_id(), by: by.clone(), date: maker.date.to_string(), ..c }));
    push_settings(old, after, ops);
    Ok(())
}

fn push_settings(old: CheckSettings, after: &Project, ops: &mut Vec<Op>) {
    if old != after.check_settings {
        ops.push(Op::Typed(TypedOp::set_field(FieldValue::check_settings(old), FieldValue::check_settings(after.check_settings.clone()))));
    }
}

/// The findings the step accepts, by their keys, as the project has them; refused for one it does not have.
fn found(before: &Project, after: &Project, ask: &Ask) -> Result<Vec<(String, Issue)>, String> {
    let new = after.check_settings.accepted.iter().filter(|a| is_new(a, &before.check_settings.accepted));
    new.map(|a| match (ask.finding)(after, &a.id) {
        Some(issue) => Ok((a.id.clone(), issue)),
        None => Err(coded(ErrorKind::NotFound, tr_fmt!("The project has no finding {} now: check it again", a.id))),
    })
    .collect()
}

/// A finding as it is signed: its level, its text and its place.
pub fn finding_text(prj: &Project, i: &Issue) -> String {
    let level = match i.severity {
        Severity::Error => tr("Error"),
        Severity::Warning => tr("Warning"),
        Severity::Info => tr("Info"),
    };
    match i.target.and_then(|t| prj.pages.get(t.0)) {
        Some(page) => tr_fmt!("Accept the finding ({}, page {}): {}", level, page.name, i.message()),
        None => tr_fmt!("Accept the finding ({}): {}", level, i.message()),
    }
}

/// What the inspection report of the project comes to with what is entered.
fn report_text(prj: &Project) -> String {
    let an = crate::analysis::Analysis::build(prj);
    let r = crate::inspection::Report::of(prj, &an.netlist, &an.connections);
    let passed = r.circuits.iter().filter(|c| c.verdict == crate::inspection::Verdict::Passed).count();
    tr_fmt!("Result of the inspection report: {}, {} of {} circuits passed", r.verdict.title(), passed, r.circuits.len())
}

/// What the person at the terminal confirmed carries their name by the settings of the computer, not the one a parameter gave.
fn sign_as(before: &Project, after: &mut Project, ops: &mut Vec<Op>, maker: &Maker, found: &[(String, Issue)]) {
    let old = after.check_settings.clone();
    for a in after.check_settings.accepted.iter_mut().filter(|a| is_new(a, &before.check_settings.accepted)) {
        (a.user, a.date) = (maker.person.to_string(), maker.date.to_string());
        if let Some((_, issue)) = found.iter().find(|(id, _)| *id == a.id) {
            (a.message, a.content) = (issue.message(), issue.content_key());
        }
    }
    push_settings(old, after, ops);
    name_checks(before, after, ops, maker.person, maker.date);
    let (was, is) = (&before.inspection.header, &after.inspection.header);
    if is.signed_by != was.signed_by && !is.signed_by.is_empty() && is.signed_by != maker.person {
        let old = after.inspection.clone();
        after.inspection.header.signed_by = maker.person.to_string();
        ops.push(Op::Typed(TypedOp::set_field(FieldValue::inspection(old), FieldValue::inspection(after.inspection.clone()))));
    }
}

/// What of the step from `before` to `after` stays with a person. `own`: a program takes back or brings again a step of
/// its own, which may take off a protection it put on.
pub fn completed(before: &Project, after: &Project, touched: &Touched, own: bool) -> Option<Sign> {
    signs(before, after, touched, own).next()
}

/// All that [`completed`] looks for, one kind after another.
fn signs<'a>(before: &'a Project, after: &'a Project, touched: &'a Touched, own: bool) -> impl Iterator<Item = Sign> + 'a {
    let written = ["revisions", "workflow", "review", "info"].iter().any(|f| touched.has(f));
    let kinds: [Box<dyn FnOnce() -> Option<Sign> + 'a>; 7] = [
        Box::new(|| policy(before, after)),
        Box::new(move || if written { revisions(before, after) } else { None }),
        Box::new(|| unlocked(before, after, touched)),
        Box::new(move || if own { None } else { unprotected(before, after) }),
        Box::new(|| accepted(before, after)),
        Box::new(|| inspected(&before.inspection, &after.inspection)),
        Box::new(|| wiring_checked(before, after)),
    ];
    kinds.into_iter().filter_map(|kind| kind())
}

fn policy(before: &Project, after: &Project) -> Option<Sign> {
    let (was, is) = (before.check_settings.agents, after.check_settings.agents);
    let reason = tr("What programs may change of the check settings is set by a person: in the check settings of the editor");
    let mut what = Vec::new();
    if was != is {
        what.push(format!("set_agent_check_policy: {} › {}", was.key(), is.key()));
    }
    let (was, is) = (before.check_settings.person_checks_wiring, after.check_settings.person_checks_wiring);
    if was != is {
        what.push(format!("set_wiring_check_policy: agents={} › agents={}", !was, !is));
    }
    if what.is_empty() { None } else { sign(reason, what) }
}

/// The marks of `of` whose verdict is not one of `other`: given, changed or taken back. The mark of a renamed device
/// keeps its verdict.
fn verdicts_only_in<'a>(of: &'a [WiringMark], other: &[WiringMark]) -> Vec<(usize, &'a WiringMark, &'a WireCheck)> {
    let ends = |a: &WiringMark, b: &WiringMark| (a.from == b.from && a.to == b.to) || (a.from == b.to && a.to == b.from);
    let renamed = |m: &WiringMark| {
        let same = |o: &WiringMark| WiringMark { from: m.from.clone(), to: m.to.clone(), ..o.clone() } == *m;
        !other.iter().any(|o| ends(o, m)) && other.iter().any(|o| same(o) && !of.iter().any(|n| ends(n, o)))
    };
    let kept = |m: &WiringMark| other.iter().any(|o| ends(o, m) && o.check == m.check) || renamed(m);
    of.iter().enumerate().filter_map(|(i, m)| Some((i, m, m.check.as_ref()?))).filter(|(_, m, _)| !kept(m)).collect()
}

/// Verdicts on wires, where the project leaves them to a person.
fn wiring_checked(before: &Project, after: &Project) -> Option<Sign> {
    let (was, is) = (&before.wiring_marks, &after.wiring_marks);
    if !before.check_settings.person_checks_wiring || was == is {
        return None;
    }
    let line = |m: &WiringMark| tr_fmt!("Check of the wire {} – {}", m.from, m.to);
    let mut what: Vec<String> = verdicts_only_in(is, was).into_iter().map(|(_, m, _)| line(m)).collect();
    what.extend(verdicts_only_in(was, is).into_iter().map(|(_, m, _)| line(m)).filter(|w| !what.contains(w)).collect::<Vec<_>>());
    if what.is_empty() {
        return None;
    }
    sign(tr("Whether a wired wire is correct is left to a person by the check settings of this project: in the wiring assistant of the editor"), what)
}

/// Puts the name `by` and the date on the verdicts on wires the step gave.
fn name_checks(before: &Project, after: &mut Project, ops: &mut Vec<Op>, by: &str, date: &str) {
    let given: Vec<usize> = verdicts_only_in(&after.wiring_marks, &before.wiring_marks).into_iter().map(|(i, ..)| i).collect();
    let old = after.wiring_marks.clone();
    for i in given {
        if let Some(c) = &mut after.wiring_marks[i].check {
            (c.by, c.date) = (by.to_string(), date.to_string());
        }
    }
    if old != after.wiring_marks {
        ops.push(Op::Typed(TypedOp::set_field(FieldValue::wiring_marks(old), FieldValue::wiring_marks(after.wiring_marks.clone()))));
    }
}

/// The step `ops` takes a branch or the journal over: refused for a program when it brings a sign-off, whoever signed it
/// there. A person at the terminal is asked; the names of who signed stay.
pub fn take_over(history: &History, after: &Project, ops: &[Op], origin: Origin, ask: Option<Ask>) -> Result<(), String> {
    if origin == Origin::Editor && history.cause.is_none() {
        return Ok(());
    }
    let brought = brought(history.committed(), after, ops);
    if brought.is_empty() {
        return Ok(());
    }
    let reason = tr("This brings releases or safety sign-offs, which only a person takes over: in the editor, after looking at them");
    let question = || format!("{reason}\n{}", brought.iter().map(|w| format!("  {w}\n")).collect::<String>());
    match ask.filter(|_| origin == Origin::Cli) {
        Some(ask) if (ask.confirm)(&question()) => Ok(()),
        _ => Err(coded(ErrorKind::Refused, reason.to_string())),
    }
}

/// The releases and sign-offs the step `ops` brings, by name: what a person who takes a branch over is told.
pub fn brought(before: &Project, after: &Project, ops: &[Op]) -> Vec<String> {
    let touched = Touched::of(ops);
    if touched.is_empty() {
        return Vec::new();
    }
    signs(before, after, &touched, false).flat_map(|s| s.what).collect()
}

/// Why a program may not undo or do again the step `ops`, on `prj` as it is: it would bring back or remove what a person
/// signed. `own`: the step is of a program.
pub fn moved(prj: &Project, ops: &[Op], own: bool) -> Option<String> {
    let touched = Touched::of(ops);
    if touched.is_empty() {
        return None;
    }
    // The guarded fields alone, without the pages.
    let before = Project {
        revisions: prj.revisions.clone(),
        workflow: prj.workflow.clone(),
        protection: prj.protection.clone(),
        review: prj.review.clone(),
        check_settings: prj.check_settings.clone(),
        electrical: prj.electrical.clone(),
        inspection: prj.inspection.clone(),
        info: prj.info.clone(),
        standards: prj.standards.clone(),
        library_ids: prj.library_ids.clone(),
        subprojects: prj.subprojects.clone(),
        wiring_marks: prj.wiring_marks.clone(),
        ..Project::default()
    };
    let mut after = before.clone();
    let guarded = |op: &&Op| matches!(op, Op::Typed(TypedOp::SetField { after, .. }) if GUARDED.contains(&after.name()));
    // An op that does not fit is told by the undo itself.
    if ops.iter().filter(guarded).any(|op| op.apply(&mut after).is_err()) {
        return None;
    }
    completed(&before, &after, &touched, own).map(|sign| coded(ErrorKind::Refused, sign.reason))
}

/// The step `ops` changed the data of a signed inspection report, which took its signature away: what to tell.
pub fn signature_cleared(before: &Project, after: &Project, ops: &[Op]) -> Option<String> {
    let (was, is) = (&before.inspection, &after.inspection);
    let signed = |i: &Inspection| !i.header.signed_by.is_empty() || !i.header.signed_on.is_empty();
    if !Touched::of(ops).has("inspection") || !signed(was) || signed(is) {
        return None;
    }
    // Taken away by hand, with nothing else changed, it is no surprise.
    let bare = Inspection { header: crate::model::inspection::Header { signed_by: String::new(), signed_on: String::new(), rev: is.header.rev, ..was.header.clone() }, ..was.clone() };
    (bare != *is).then(|| tr_fmt!("The inspection report was changed: the signature of {} was taken away, sign it again", was.header.signed_by))
}

fn revisions(before: &Project, after: &Project) -> Option<Sign> {
    fn of(p: &Project, state: State) -> impl Iterator<Item = &Revision> {
        p.revisions.iter().filter(move |r| r.state == state)
    }
    // Shared as long as nobody wrote them: the pages are compared only where a step wrote those of a revision.
    let same_pages = |a: &Revision, b: &Revision| Arc::ptr_eq(&a.pages.0, &b.pages.0) || a.pages == b.pages;
    let same = |a: &Revision, b: &Revision| {
        (&a.name, &a.date, &a.author, &a.description, a.round) == (&b.name, &b.date, &b.author, &b.description, b.round) && same_pages(a, b) && (Arc::ptr_eq(&a.project.0, &b.project.0) || a.project == b.project)
    };
    let (was, is): (Vec<_>, Vec<_>) = (of(before, State::Released).collect(), of(after, State::Released).collect());
    let lost: Vec<_> = was.iter().filter(|r| !is.iter().any(|n| same(r, n))).map(|r| tr_fmt!("Change or delete the released revision {}", r.name)).collect();
    if !lost.is_empty() {
        return sign(tr("A released revision is changed or deleted by a person only: in the Revisions pane of the editor"), lost);
    }
    if is.len() > was.len() {
        let new = is.iter().filter(|r| !was.iter().any(|n| same(r, n))).map(|r| tr_fmt!("Release revision {}", r.name)).collect();
        return sign(tr("Releasing a revision is left to a person: release it in the Revisions pane of the editor, then a program can start the next one as a draft"), new);
    }
    let reviewed = |r: &Revision| of(after, State::InReview).filter(|n| n.name == r.name && n.round == r.round).all(|n| same_pages(r, n));
    if before.workflow != after.workflow || before.review.approvals != after.review.approvals || !of(before, State::InReview).all(reviewed) {
        let mut what: Vec<_> = after.review.approvals.iter().filter(|a| !before.review.approvals.contains(a)).map(|a| tr_fmt!("Decide on revision {} as {}", a.revision, a.user)).collect();
        if what.is_empty() {
            what.push(tr_fmt!("Approvers: {}", after.workflow.approvers.join(", ")));
        }
        return sign(tr("Approvals, the approvers and the pages under review are left to a person: in the Revisions pane of the editor"), what);
    }
    if !was.is_empty() && before.info.revision != after.info.revision {
        return sign(set_by_release(), vec![format!("{} › {}", before.info.revision, after.info.revision)]);
    }
    None
}

/// Why a program does not write the revision index of a project with a released revision.
pub fn set_by_release() -> &'static str {
    tr("The revision index of a project with a released revision is set by its release, which is left to a person")
}

/// Released pages without a revision that takes their changes.
fn unlocked(before: &Project, after: &Project, touched: &Touched) -> Option<Sign> {
    let mut pages = touched.unlocked.clone();
    if touched.pages_replaced {
        let locked: BTreeSet<u64> = before.pages.iter().filter(|p| p.locked).map(|p| p.id).collect();
        pages.extend(after.pages.iter().filter(|p| !p.locked && locked.contains(&p.id)).map(|p| p.id));
    }
    pages.retain(|id| before.subproject_holding(*id).is_none());
    if pages.is_empty() || after.revisions.iter().any(|r| matches!(r.state, State::Draft | State::InReview)) {
        return None;
    }
    let names = after.pages.iter().filter(|p| pages.contains(&p.id)).map(|p| tr_fmt!("Unlock page {}", p.name)).collect();
    sign(tr("Released pages are unlocked by a person, or by starting the next revision"), names)
}

fn unprotected(before: &Project, after: &Project) -> Option<Sign> {
    let (was, is) = (&before.protection, &after.protection);
    if was == is {
        return None;
    }
    let off: Vec<_> = was.objects.keys().filter(|id| !is.objects.contains_key(id)).chain(was.devices.keys().filter(|id| !is.devices.contains_key(id))).collect();
    let name = |id: u64| before.pages.iter().find(|p| p.id == id).map(|p| p.name.as_str()).or_else(|| before.names.tag_of(id)).map_or_else(|| id.to_string(), str::to_string);
    (!off.is_empty()).then(|| sign(tr("A protection is taken off by a person only: in the editor"), off.iter().map(|id| tr_fmt!("Take the protection off {}", name(**id))).collect())).flatten()
}

/// The acceptance is not among `before` as it is.
fn is_new(a: &Accepted, before: &[Accepted]) -> bool {
    // `keyed` follows from the checks.
    !before.iter().any(|b| Accepted { keyed: a.keyed, ..b.clone() } == *a)
}

fn accepted(before: &Project, after: &Project) -> Option<Sign> {
    let (was, is) = (&before.check_settings.accepted, &after.check_settings.accepted);
    if was == is {
        return None;
    }
    let new: Vec<_> = is.iter().filter(|a| is_safety(&a.id) && is_new(a, was)).map(|a| tr_fmt!("Accept the finding {}: {}", a.id, a.message)).collect();
    if new.is_empty() {
        return None;
    }
    sign(tr("A finding of a safety check is accepted by a person only: accept it in the Messages pane of the editor, or suggest it with suggest_check_change"), new).map(|s| Sign { findings: true, ..s })
}

/// The answers that are a verdict and the names of who gave them.
fn verdicts(r: &TestResult) -> Vec<&str> {
    Field::ALL.into_iter().filter(|f| f.is_answer() || *f == Field::Tester).map(|f| f.get(r)).collect()
}

fn inspected(before: &Inspection, after: &Inspection) -> Option<Sign> {
    if before == after {
        return None;
    }
    let (b, a) = (&before.header, &after.header);
    // A renamed device keeps its results.
    let renamed = |was: &TestResult, now: &TestResult| TestResult { circuit: now.circuit.clone(), ..was.clone() } == *now;
    if !b.signed_by.is_empty() || !b.signed_on.is_empty() {
        let kept = a == b && before.sources.len() == after.sources.len() && before.results.len() == after.results.len() && before.results.iter().zip(&after.results).all(|(was, now)| renamed(was, now));
        let what = || vec![tr_fmt!("Change the inspection report signed by {}", b.signed_by)];
        return if kept { None } else { sign(tr("The inspection report is signed: a change takes the signature away, which is left to a person"), what()) };
    }
    let named = |h: &crate::model::inspection::Header| (h.signed_by.clone(), h.signed_on.clone(), h.inspector.clone(), h.imd.clone(), h.checks.clone(), h.own_checks.clone());
    let same = |now: &TestResult| match before.result(&now.circuit) {
        Some(was) => verdicts(was) == verdicts(now),
        None => verdicts(now).iter().all(|v| v.is_empty()) || before.results.iter().any(|was| after.result(&was.circuit).is_none() && renamed(was, now)),
    };
    let lost = |was: &TestResult| verdicts(was).iter().any(|v| !v.is_empty()) && after.result(&was.circuit).is_none() && !after.results.iter().any(|now| renamed(was, now));
    if named(b) != named(a) || b.limits != a.limits || !after.results.iter().all(same) || before.results.iter().any(lost) {
        let signed = b.signed_by != a.signed_by || b.signed_on != a.signed_on;
        let what = if signed { tr("Sign the inspection report") } else { tr("Enter names, answers or limits of the inspection report") };
        return sign(tr("The inspector, the tester, the answers OK and Not OK, the limits and the signature of the inspection report are left to a person: enter them in the editor. A program fills in the measured values"), vec![what.to_string()]);
    }
    None
}

/// Why the setting of the project ([`AgentPolicy`]) does not let a program make the step.
fn not_allowed(before: &Project, after: &Project, touched: &Touched, by: &str) -> Option<Sign> {
    if !touched.has("check_settings") && !touched.has("electrical") && !touched.standards() {
        return None;
    }
    let (was, is) = (&before.check_settings, &after.check_settings);
    // A program that ran on a copy has the name of its copy in it.
    let own = |user: &str| user.is_empty() || user == by || user == MCP;
    let named: Vec<_> = is.accepted.iter().filter(|a| !own(&a.user) && is_new(a, &was.accepted)).map(|a| tr_fmt!("Accept the finding {}: {}", a.id, a.message)).collect();
    if !named.is_empty() {
        return sign(tr("A program accepts a finding under its own name: leave out user"), named).map(|s| Sign { findings: true, ..s });
    }
    let what = || check_changes(before, after).iter().map(|c| format!("{} {}: {} › {}", setting_title(&c.setting), c.name, c.before, c.after)).collect::<Vec<_>>();
    match was.agents {
        AgentPolicy::SuggestSafety if !weakened(before, after).is_empty() || rules_of(before) != rules_of(after) || safety(before) != safety(after) => {
            sign(tr("This project lets programs only suggest changes of the safety checks and the rule sets, and lower performance levels of the safety functions: use suggest_check_change, a person confirms it in the check settings of the editor"), what())
        }
        // A safety function added or asked more of is a design edit, no check setting.
        AgentPolicy::None if !weakened(before, after).is_empty() || check_changes(before, after).iter().any(|c| c.setting != SAFETY_FUNCTION) => sign(tr("This project lets programs change no check settings: use suggest_check_change, a person confirms it in the check settings of the editor"), what()),
        _ => None,
    }
}

/// The kind of a recorded change of the required level of a safety function.
const SAFETY_FUNCTION: &str = "safety_function";

/// The safety functions whose required performance level differs, with the level before and after; empty: none.
fn level_changes(before: &Project, after: &Project) -> Vec<(String, String, String)> {
    let (was, is) = (&before.electrical.safety, &after.electrical.safety);
    let names: BTreeSet<&str> = was.iter().chain(is).map(|f| f.name.as_str()).collect();
    let levels = |list: &[SafetyFunction], name: &str| {
        let mut all: Vec<_> = list.iter().filter(|f| f.name == name).map(|f| f.required).collect();
        all.sort();
        all.iter().map(|l| format!("PL {}", l.title())).collect::<Vec<_>>().join(", ")
    };
    names.into_iter().map(|n| (n.to_string(), levels(was, n), levels(is, n))).filter(|(_, was, is)| was != is).collect()
}

/// The safety functions the step removes or asks a lower performance level of (one renamed is removed under its name).
fn weakened<'a>(before: &'a Project, after: &Project) -> Vec<&'a SafetyFunction> {
    let mut left: Vec<&SafetyFunction> = after.electrical.safety.iter().collect();
    left.sort_by_key(|f| f.required);
    let mut was: Vec<&SafetyFunction> = before.electrical.safety.iter().collect();
    was.sort_by_key(|f| f.required);
    // Each stands for one before: files may repeat a name.
    was.retain(|f| match left.iter().position(|n| n.name == f.name && n.required >= f.required) {
        Some(at) => {
            left.remove(at);
            false
        }
        None => true,
    });
    was
}

/// The keys of the findings about `functions` as `prj` has them.
fn lapsed(prj: &Project, functions: &[&SafetyFunction]) -> BTreeSet<String> {
    if functions.is_empty() || prj.check_settings.accepted.is_empty() {
        return BTreeSet::new();
    }
    let named = |f: &&SafetyFunction| functions.iter().any(|w| w.name == f.name);
    prj.electrical.safety.iter().filter(named).flat_map(|f| crate::safety::problems_of(prj, f)).flat_map(|mut i| {
        i.check = "safety".into();
        std::iter::once(i.finding_key()).chain(i.former_key())
    }).collect()
}

/// The settings in effect for the safety checks, with the scheme in use from whichever standard it comes.
fn safety(p: &Project) -> impl PartialEq + use<> {
    let s = p.checks();
    let checks: Vec<_> = SAFETY_CHECKS.iter().map(|c| (s.is_enabled(c), s.level(c))).collect();
    let levels: BTreeMap<_, _> = s.message_levels().into_iter().filter(|(k, _)| is_safety(k)).collect();
    let types: BTreeMap<_, _> = s.scheme.map(|a| a.types.iter().filter(|(k, _)| is_safety(k)).map(|(k, t)| (k.clone(), *t)).collect()).unwrap_or_default();
    (checks, levels, types, s.keeps_trade(SAFETY_TRADE), s.settings.reopen_changed)
}

/// The name of the check scheme in use, with its standard when it is not General; `s`: the [`upgraded`] settings of `p`.
fn in_use(p: &Project, s: &CheckSettings) -> String {
    let scheme = p.checks().scheme;
    let from = |list: &[CheckScheme]| scheme.is_some_and(|x| list.iter().any(|y| std::ptr::eq(x, y)));
    match p.standards.libraries.iter().find(|(_, l)| from(&l.check_scheme)) {
        Some((standard, _)) => format!("{} ({standard})", scheme.map(|x| x.name.as_str()).unwrap_or_default()),
        None => s.schemes.iter().find(|x| x.id == s.scheme_id).map(|x| x.name.clone()).unwrap_or_default(),
    }
}

/// The check schemes of General, the [`upgraded`] settings `s` of `p`, by their IDs, and those of the other standards by
/// their names, each with the name it is shown with.
fn schemes<'a>(p: &'a Project, s: &'a CheckSettings) -> BTreeMap<(&'a str, &'a str), (String, &'a CheckScheme)> {
    let own = s.schemes.iter().map(|x| (("", x.id.as_str()), (x.name.clone(), x)));
    let others = p.standards.libraries.iter().flat_map(|(standard, l)| l.check_scheme.iter().map(move |x| ((standard.as_str(), x.name.as_str()), (format!("{}, {standard}", x.name), x))));
    own.chain(others).collect()
}

fn rules_of(p: &Project) -> (&[String], &[crate::model::rules::RuleSet]) {
    (&p.electrical.standards, &p.electrical.rule_sets)
}

/// With the fields of earlier versions in the scheme, as a command leaves them.
fn upgraded(s: &CheckSettings) -> CheckSettings {
    let mut s = s.clone();
    s.upgrade();
    s
}

const NO_SCHEME: &CheckScheme = &CheckScheme { id: String::new(), name: String::new(), origin: String::new(), description: String::new(), checks: BTreeMap::new(), levels: BTreeMap::new(), types: BTreeMap::new(), trades: Vec::new() };

/// What differs in the check settings and the rule sets, without who and when.
pub fn check_changes(before: &Project, after: &Project) -> Vec<AgentChange> {
    let (was, is) = (upgraded(&before.check_settings), upgraded(&after.check_settings));
    let mut out = Vec::new();
    let weaker: BTreeSet<&str> = weakened(before, after).iter().map(|f| f.name.as_str()).collect();
    let reach = safety(before) != safety(after);
    let mut note = |setting: &str, name: String, before: String, after: String| {
        if before != after {
            let safety = match setting {
                "check" | "level" | "type" => is_safety(&name),
                "rule_set" => true,
                SAFETY_FUNCTION => weaker.contains(name.as_str()),
                _ => reach,
            };
            out.push(AgentChange { setting: setting.into(), name, safety, before, after, ..AgentChange::default() });
        }
    };
    note("scheme_in_use", String::new(), in_use(before, &was), in_use(after, &is));
    note("reopen_changed", String::new(), on(was.reopen_changed), on(is.reopen_changed));
    let (old, new) = (schemes(before, &was), schemes(after, &is));
    let ids: BTreeSet<_> = old.keys().chain(new.keys()).collect();
    for id in ids {
        let (b, a) = (old.get(id), new.get(id));
        note("scheme", String::new(), b.map(|s| s.0.clone()).unwrap_or_default(), a.map(|s| s.0.clone()).unwrap_or_default());
        // A deleted scheme says nothing about single checks any more.
        let Some((shown, a)) = a else { continue };
        let b = b.map_or(NO_SCHEME, |s| s.1);
        let of = |name: &str| format!("{name} ({shown})");
        let checks: BTreeSet<&String> = b.checks.keys().chain(a.checks.keys()).collect();
        for c in checks {
            note("check", of(c), entry_text(c, b.checks.get(c)), entry_text(c, a.checks.get(c)));
        }
        let levels: BTreeSet<&String> = b.levels.keys().chain(a.levels.keys()).collect();
        for code in levels {
            let text = |s: &CheckScheme| s.levels.get(code).map(|l| l.key().to_string()).unwrap_or_default();
            note("level", of(code), text(b), text(a));
        }
        let types: BTreeSet<&String> = b.types.keys().chain(a.types.keys()).collect();
        for code in types {
            let text = |s: &CheckScheme| s.types.get(code).map(|t| t.key().to_string()).unwrap_or_default();
            note("type", of(code), text(b), text(a));
        }
        note("trades", shown.clone(), b.trades.join(", "), a.trades.join(", "));
    }
    let (rb, ra) = (&before.electrical, &after.electrical);
    let standards: BTreeSet<&String> = rb.standards.iter().chain(&ra.standards).collect();
    for id in standards {
        note("rule_set", id.clone(), on(rb.standards.contains(id)), on(ra.standards.contains(id)));
    }
    let names: BTreeSet<&str> = rb.rule_sets.iter().chain(&ra.rule_sets).map(|r| r.name.as_str()).collect();
    for name in names {
        let find = |e: &'_ crate::model::electrical::Electrical| e.rule_sets.iter().position(|r| r.name == name);
        let (b, a) = (find(rb).map(|i| &rb.rule_sets[i]), find(ra).map(|i| &ra.rule_sets[i]));
        let state = |r: Option<&crate::model::rules::RuleSet>| r.map(|r| on(r.active)).unwrap_or_default();
        // Other limits or rules under the same name: the set before, so that nothing of it is lost.
        let content = |r: Option<&crate::model::rules::RuleSet>| r.and_then(|r| serde_json::to_string(r).ok()).unwrap_or_default();
        let other = |x: &crate::model::rules::RuleSet, y: &crate::model::rules::RuleSet| crate::model::rules::RuleSet { active: y.active, ..x.clone() } != *y;
        if a.zip(b).is_some_and(|(a, b)| other(a, b)) || (b.is_some() && a.is_none()) {
            note("rule_set", name.to_string(), content(b), content(a));
        } else {
            note("rule_set", name.to_string(), state(b), state(a));
        }
    }
    for (name, was, is) in level_changes(before, after) {
        note(SAFETY_FUNCTION, name, was, is);
    }
    for a in is.accepted.iter().filter(|a| is_new(a, &was.accepted)) {
        let old = was.accepted.iter().find(|b| b.id == a.id);
        let text = |a: &Accepted| if a.note.is_empty() { a.message.clone() } else { format!("{}: {}", a.message, a.note) };
        out.push(AgentChange { setting: "accepted".into(), name: a.id.clone(), before: old.map(text).unwrap_or_default(), after: text(a), ..AgentChange::default() });
    }
    out
}

fn on(b: bool) -> String {
    if b { "on" } else { "off" }.into()
}

/// What a scheme says about `check`: on or off, its level and its category.
fn entry_text(check: &str, e: Option<&CheckEntry>) -> String {
    let default = CheckEntry { enabled: crate::model::checks::on_by_default(check), ..CheckEntry::default() };
    let e = e.unwrap_or(&default);
    let mut out = on(e.enabled);
    if let Some(l) = e.severity {
        out = format!("{out}, {}", l.key());
    }
    if !e.category.is_empty() {
        out = format!("{out}, {}", e.category);
    }
    out
}

/// The title of the kind of setting of a change ([`AgentChange::setting`]) in the current language.
pub fn setting_title(setting: &str) -> &str {
    match setting {
        "check" => tr(tr_const!("Check")),
        "level" => tr(tr_const!("Message level")),
        "type" => tr(tr_const!("Type of check")),
        "trades" => tr(tr_const!("Trades")),
        "scheme" => tr(tr_const!("Check scheme")),
        "scheme_in_use" => tr(tr_const!("Check scheme in use")),
        "reopen_changed" => tr(tr_const!("Show accepted messages again when their text changes")),
        SAFETY_FUNCTION => tr(tr_const!("Safety function")),
        "rule_set" => tr(tr_const!("Rule set")),
        "accepted" => tr(tr_const!("Accepted message")),
        other => other,
    }
}

/// A change as one line: what, the values, by whom and when.
pub fn change_text(c: &AgentChange) -> String {
    let value = |v: &str| if v.is_empty() { "–".to_string() } else { v.chars().take(120).collect() };
    let what = if c.name.is_empty() { setting_title(&c.setting).to_string() } else { format!("{} {}", setting_title(&c.setting), c.name) };
    tr_fmt!("{}: {} › {}, by {} {}", what, value(&c.before), value(&c.after), c.by, c.date)
}

/// A number for a new record or suggestion: random, within what every reader of JSON keeps exact.
pub fn fresh_id() -> u64 {
    1 + (crate::uuid::random() >> 12)
}

/// What programs changed of the check settings since the last release: what a person looks at before the next one, those
/// of the safety checks first, the newest first of each. A record is told from those of the release by its ID, so it stays
/// after a change back and after a merge. All of them when nothing is released, or by a build that kept no project with
/// the release.
pub fn changes_since_release(prj: &Project) -> Vec<&AgentChange> {
    let kept = crate::revision::last_released_index(prj).and_then(|i| crate::compare::kept_project(prj, i));
    let seen: BTreeSet<u64> = kept.iter().flat_map(|p| &p.check_settings.agent_changes).map(|c| c.id).collect();
    let mut out: Vec<&AgentChange> = prj.check_settings.agent_changes.iter().rev().filter(|c| !seen.contains(&c.id)).collect();
    out.sort_by_key(|c| !c.safety);
    out
}

/// How many findings of each safety check the settings in effect hide or show at a lower level than the check gives them,
/// without the checks that hide none. It runs these checks: for a view that shows it, once per change of the project.
pub fn hidden(prj: &Project, an: &crate::analysis::Analysis) -> Vec<(&'static str, usize)> {
    let s = prj.checks();
    let runs = |check: &str| s.is_enabled(check) && s.keeps_trade(SAFETY_TRADE);
    // Nothing to hide: the usual case costs nothing.
    let lowers = |check: &str| !runs(check) || s.scheme.is_some_and(|a| a.checks.get(check).is_some_and(|e| e.severity.is_some()) || a.levels.keys().any(|k| check_of(k) == check));
    SAFETY_CHECKS.iter().filter(|c| lowers(c)).filter_map(|&check| {
        let weaker = |mut i: crate::issue::Issue| {
            i.check = check.into();
            !runs(check) || match s.level(&i.code()) {
                Some(Level::Off) => true,
                Some(Level::Info) => i.severity != Severity::Info,
                Some(Level::Warning) => i.severity == Severity::Error,
                Some(Level::Error) | None => false,
            }
        };
        let n = findings(check, prj, an).into_iter().filter(|i| weaker(i.clone())).count();
        (n > 0).then_some((check, n))
    }).collect()
}

/// What the safety check `check` finds, whatever the check settings say.
fn findings(check: &str, prj: &Project, an: &crate::analysis::Analysis) -> Vec<crate::issue::Issue> {
    let (nl, conns) = (&an.netlist, an.connections.as_slice());
    match check {
        "safety" => crate::safety::problems(prj),
        "short_circuit" => crate::shortcircuit::problems(prj, nl, conns),
        "busbar_ratings" => crate::shortcircuit::busbar_problems(prj, nl, conns, &crate::shortcircuit::busbar_systems(prj, nl)),
        "assembly_ratings" => crate::assembly::problems(prj, nl, conns),
        other => unreachable!("the safety check {other} has no function here"),
    }
}

#[cfg(test)]
mod tests;
