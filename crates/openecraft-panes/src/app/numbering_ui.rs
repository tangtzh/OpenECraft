//! Numbering dialogs: device tags (format, start, scope, preview) and pages; the settings of the
//! tags new devices get.

use crate::session::Session;
use openecraft_api::Plugins;
use openecraft_core::allocation::{DeviceTags, TagFormat};
use openecraft_core::engine::{FieldValue, Op, TypedOp};
use openecraft_core::model::Project;
use openecraft_core::numbering::{DeviceNumbering, PageNumbering};
use openecraft_core::structure;
use openecraft_i18n::{tr, tr_fmt};
use serde_json::json;

#[derive(Default)]
pub struct NumberingUi {
    pub show_devices: bool,
    pub show_pages: bool,
    pub devices: DeviceNumbering,
    pub pages: PageNumbering,
    /// Only the pages chosen in the page navigator.
    pub chosen_pages: bool,
    /// Only the current page instead of the whole project.
    pub current_page: bool,
    /// Letters filter as typed (`K, Q`).
    pub letters: String,
    /// The settings of new device tags as edited.
    pub tags: Option<TagsDraft>,
}

/// The settings of new device tags being edited: a format being typed may not be readable yet, so the draft is
/// written to the project only when it is.
#[derive(Clone, Debug, PartialEq)]
pub struct TagsDraft {
    pub draft: DeviceTags,
    /// The project's settings the draft was last equal to: when they change (undo), the draft follows.
    pub synced: DeviceTags,
    /// Identifying letters and format of a letter to add.
    pub letter: String,
    pub letter_format: String,
}

impl TagsDraft {
    /// The draft of the project's settings `now`, kept while they did not change.
    pub fn follow(draft: Option<TagsDraft>, now: &DeviceTags) -> TagsDraft {
        match draft {
            Some(d) if d.synced == *now => d,
            Some(d) => TagsDraft { draft: now.clone(), synced: now.clone(), ..d },
            None => TagsDraft { draft: now.clone(), synced: now.clone(), letter: String::new(), letter_format: String::new() },
        }
    }
}

/// What a device of the letter `K` gets by `format` on page 3 in column 4, row B, counted first: `-K03.4B` for
/// `letter & pad_digits(page, 2) & "." & column & row`; the reason when the format cannot be read.
pub fn tag_example(format: &str) -> Result<String, String> {
    let filled = TagFormat::parse(format)?.fill("K", "3", "4", "B");
    Ok(match filled.counter {
        Some((digits, after)) => format!("-{}{:0digits$}{after}", filled.head, 1),
        None => format!("-{}", filled.head),
    })
}

/// Writes the settings of new device tags `after` as an edit open until the gesture ends (one undo step); settings
/// that cannot be read are refused with the reason.
pub fn open_device_tags(session: &mut Session, after: DeviceTags) -> Result<(), String> {
    if after == session.prj.device_tags {
        return Ok(());
    }
    after.check()?;
    // Made from the project's own field: the op fits.
    let op = TypedOp::set_field(FieldValue::device_tags(session.prj.device_tags.clone()), FieldValue::device_tags(after));
    session.apply_ops(vec![Op::Typed(op)]).map_err(|e| e.to_string())
}

/// The name the commands find the page at row `i` by (its full name). A row the project no longer has is an error, so is
/// a page whose name the commands would read as another page or as none: blank, with a comma (they split lists at
/// it), untrimmed, or shared with another page. Then the page has to be renamed first.
pub fn page_name(prj: &Project, i: usize) -> Result<String, String> {
    let page = prj.pages.get(i).ok_or_else(|| tr_fmt!("No page {}", i + 1))?;
    let name = prj.page_full_name(page);
    if name.trim().is_empty() || name.contains(',') || structure::find_page(prj, &name) != Ok(Some(i)) {
        return Err(tr_fmt!("Page {} cannot be told apart by its name, rename it first", i + 1));
    }
    Ok(name)
}

fn page_names(session: &Session, rows: &[usize]) -> Result<Vec<String>, String> {
    rows.iter().map(|&i| page_name(&session.prj, i)).collect()
}

/// The numbering as the command applies it: a blank format is the default one. The preview of the dialog uses this
/// too, so that it lists the tags the command gives.
pub fn effective(opts: &DeviceNumbering) -> DeviceNumbering {
    let mut opts = opts.clone();
    if opts.format.trim().is_empty() {
        opts.format = DeviceNumbering::default().format;
    }
    opts
}

/// Numbers the device tags as `opts` says by the command `renumber_devices` of the devices plugin, as one undo step
/// after an edit still open; with the plugin switched off, or when the command refuses (a placeholder it does not
/// know), nothing changes. Gives how many tags changed.
pub fn number_devices(session: &mut Session, plugins: &Plugins, opts: &DeviceNumbering) -> Result<usize, String> {
    let pages = page_names(session, &opts.pages)?;
    let opts = effective(opts);
    let mut args = json!({ "format": opts.format, "start": opts.start, "step": opts.step, "letters": opts.letters.join(","), "terminals": !opts.skip_terminals, "only_open": opts.only_open });
    if !pages.is_empty() {
        args["pages"] = pages.join(",").into();
    }
    let answer = super::plugins_ui::run_named(session, plugins, "renumber_devices", args)?;
    Ok(answer["renamed"].as_array().map_or(0, Vec::len))
}

/// The new names of the pages beside the old ones, those another page has then too in red with that page.
pub fn page_plan(ui: &mut egui::Ui, prj: &Project, plan: &[(usize, String)], clashes: &[(usize, usize)]) {
    if plan.is_empty() {
        return;
    }
    let red = ui.visuals().error_fg_color;
    if !clashes.is_empty() {
        ui.colored_label(red, if clashes.len() == 1 { tr("1 page would get a name another page has. Choose another start, step or all pages.").to_string() } else { tr_fmt!("{} pages would get a name another page has. Choose another start, step or all pages.", clashes.len()) });
    }
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::vertical().id_salt("page_plan").max_height(260.0).show_rows(ui, row, plan.len(), |ui, rows| {
        for (i, name) in &plan[rows] {
            let page = &prj.pages[*i];
            let text = egui::RichText::new(format!("{} › {name}   {}", prj.page_full_name(page), page.description)).monospace();
            match clashes.iter().find(|(c, _)| c == i) {
                Some((_, other)) => ui.colored_label(red, text).on_hover_text(tr_fmt!("Page {} has this name then too", prj.page_full_name(&prj.pages[*other]))),
                None => ui.label(text),
            };
        }
    });
}

/// What happens to the sub-pages, as one choice.
pub fn subpage_choice(ui: &mut egui::Ui, opts: &mut PageNumbering) {
    let title = |(keep, count): (bool, bool)| match (keep, count) {
        (true, false) => tr("Keep them with the page before (3.a, 3.1)"),
        (true, true) => tr("Count them from 1 for every page"),
        (false, _) => tr("Turn them into pages"),
    };
    let mut now = (opts.subpages, opts.subpages && opts.count_subpages);
    egui::ComboBox::from_id_salt("subpage_numbering").width(260.0).selected_text(title(now)).show_ui(ui, |ui| {
        for choice in [(true, false), (true, true), (false, false)] {
            ui.selectable_value(&mut now, choice, title(choice));
        }
    });
    (opts.subpages, opts.count_subpages) = now;
}

/// Numbers the pages as `opts` says by the command `renumber_pages` of the pages plugin, as one undo step after an
/// edit still open. Gives how many pages got a new name.
pub fn number_pages(session: &mut Session, plugins: &Plugins, opts: &PageNumbering) -> Result<usize, String> {
    let pages = page_names(session, &opts.pages)?;
    let mut args = json!({ "start": opts.start, "step": opts.step, "per_structure": opts.per_structure, "subpages": opts.subpages, "count_subpages": opts.count_subpages, "keep_interval": opts.keep_interval, "keep_text": opts.keep_text, "sections": opts.sections });
    if !pages.is_empty() {
        args["pages"] = pages.join(",").into();
    }
    let answer = super::plugins_ui::run_named(session, plugins, "renumber_pages", args)?;
    Ok(answer["renamed"].as_u64().unwrap_or(0) as usize)
}
