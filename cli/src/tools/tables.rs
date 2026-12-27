//! Table tools: the round trip through a CSV or Excel file (`table_get` is a tool of `openecraft_api::output`,
//! shared with the editor).

use super::{edit_copy, optional, param, Args, Kind, Tool};
use crate::session::Session;
use openecraft_core::netlist::Netlist;
use openecraft_core::tables::{self, scheme::Scheme};
use openecraft_i18n::{tr_const, tr_fmt};
use serde_json::{json, Value};
use openecraft_api::builtin::{integration::export_profile, tables::{KIND, kind}};

pub static TOOLS: &[Tool] = &[
    Tool {
        name: "table_import",
        help: tr_const!("Applies a CSV or Excel file (.xlsx) exported with table_get (and changed in a spreadsheet): the changed cells are set, and a row without a key, or a copied row with a new designation, makes a new device, cable, page or part"),
        params: &[KIND, param("path", Kind::Str, tr_const!("CSV or Excel file")), optional("scheme", Kind::Str, tr_const!("The table scheme (export profile) the file was written with")).no_file()],
        needs_project: true,
        run: table_import,
    },
];

fn table_import(s: &mut Session, a: &Args) -> Result<Value, String> {
    let kind = kind(a)?;
    let path = a.req("path");
    let bytes = std::fs::read(path).map_err(|e| tr_fmt!("Cannot read {}: {}", path, openecraft_i18n::io_error(&e)))?;
    let profile = a.str("scheme").filter(|n| !n.trim().is_empty()).map(|n| s.project().and_then(|prj| export_profile(&openecraft_core::fsys::Native, prj, n))).transpose()?;
    edit_copy(s, "table_import", |prj| {
        let (nl, open) = (Netlist::build(prj, true), Netlist::build(prj, false));
        let done = match &profile {
            Some(p) => {
                let scheme = Scheme::of_profile(prj, p)?;
                if scheme.kind != kind {
                    return Err(tr_fmt!("The scheme {} is of the table {}", p.name, scheme.kind.key()));
                }
                tables::apply_scheme(prj, &nl, &open, &scheme, &bytes)?
            }
            None => tables::apply_file(prj, &nl, &open, kind, &bytes)?,
        };
        Ok(json!({ "changed": done.changed, "created": done.created, "problems": done.problems }))
    })
}

#[cfg(test)]
mod tests;
