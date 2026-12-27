use openecraft_i18n::tr_fmt;
use super::App;
use openecraft_core::tables::TableKind;
pub(crate) use openecraft_panes::app::tables_ui::*;

impl App {
    /// Applies a CSV or Excel file to the table it was exported from.
    pub(super) fn import_table(&mut self, ctx: &egui::Context, kind: TableKind, bytes: &[u8]) {
        let scheme = std::mem::take(&mut self.tables_ui.importing);
        match import_csv(&mut self.session, &self.plugins, kind, &scheme, bytes) {
            Ok(done) => {
                let n = done.changed;
                let text = match (done.created.is_empty(), done.problems.is_empty()) {
                    (true, true) => tr_fmt!("{} cells changed", n),
                    (true, false) => tr_fmt!("{} cells changed, {} problems: {}", n, done.problems.len(), done.problems.join("; ")),
                    (false, true) => tr_fmt!("{} cells changed, new: {}", n, done.created.join(", ")),
                    (false, false) => tr_fmt!("{} cells changed, new: {}, {} problems: {}", n, done.created.join(", "), done.problems.len(), done.problems.join("; ")),
                };
                self.notify(ctx, text)
            }
            Err(e) => self.notify_error(ctx, tr_fmt!("Table import failed: {}", e)),
        }
    }
}

#[cfg(test)]
mod tests;
