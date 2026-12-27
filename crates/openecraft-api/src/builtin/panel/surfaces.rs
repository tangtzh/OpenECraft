//! The commands of the surfaces of enclosures and items ([`openecraft_core::panel::surfaces`]).

use crate::builtin::common::enclosure_index;
use crate::params::Args;
use crate::Ctx;
use openecraft_core::model::Project;
use openecraft_core::panel::surfaces::{self, Misfit, Of, Surface, SurfaceRef};
use openecraft_core::panel::{enclosure_part, types, Enclosure, EnclosureExt};
use openecraft_core::parts::{self, PartsDb};
use openecraft_i18n::tr_fmt;
use serde_json::{json, Value};

fn surface_json(e: &Enclosure, s: &Surface) -> Value {
    let (face, item, takes_items) = match s.of {
        Of::Face(f) => (Some(e.face_key(f)), None, types::takes_items(e, f)),
        Of::Item(id, _) => (None, Some(id), false),
    };
    let [origin, right, down, normal] = s.frame;
    json!({
        "key": s.key.to_string(),
        "enclosure": e.name,
        "title": s.title,
        "face": face,
        "item": item,
        "takes_items": takes_items,
        "origin": origin, "right": right, "down": down, "normal": normal,
        "size": [s.size.0, s.size.1],
    })
}

pub(super) fn list(prj: &Project, a: &Args) -> Result<Value, String> {
    if let Some(text) = a.str("key") {
        let found = SurfaceRef::parse(text).and_then(|key| surfaces::find(prj, &key));
        let (ei, s) = found.ok_or_else(|| crate::coded(crate::ErrorKind::NotFound, tr_fmt!("No surface {}", text)))?;
        return Ok(json!([surface_json(&prj.layout.enclosures[ei], &s)]));
    }
    let only = a.str("enclosure").map(|name| enclosure_index(prj, name)).transpose()?;
    let chosen = prj.layout.enclosures.iter().enumerate().filter(|(i, _)| only.is_none_or(|k| k == *i));
    let shown = |s: &Surface| matches!(s.of, Of::Face(_)) || a.flag("items");
    Ok(chosen.flat_map(|(_, e)| surfaces::surfaces(prj, e).into_iter().filter(shown).map(|s| surface_json(e, &s)).collect::<Vec<_>>()).collect())
}

fn misfits_json(list: &[Misfit]) -> Value {
    list.iter().map(|m| json!({ "items": m.items, "reason": m.reason })).collect()
}

pub(super) fn exchange(ctx: &mut Ctx, a: &Args) -> Result<Value, String> {
    ctx.edit(|prj| {
        let ei = enclosure_index(prj, a.req("enclosure"))?;
        super::moving(prj, ei, |prj| {
            let e = &prj.layout.enclosures[ei];
            let face = |name: &str| e.face_from_key(a.req(name)).ok_or_else(|| crate::coded(crate::ErrorKind::NotFound, tr_fmt!("Unknown face: {}", a.req(name))));
            let done = surfaces::exchange(prj, ei, face("face")?, face("other")?, a.flag("one_way"))?;
            Ok(json!({
                "moved": done.moved,
                "copper_bars_moved": done.bars.len(),
                "misfits": misfits_json(&done.misfits),
            }))
        })
    })
}

pub(super) fn exchange_part(ctx: &mut Ctx, a: &Args) -> Result<Value, String> {
    ctx.edit(|prj| {
        let ei = enclosure_index(prj, a.req("enclosure"))?;
        let number = a.req("part").trim();
        if !prj.parts.iter().any(|p| p.number == number) {
            parts::ensure_in_project(prj, &PartsDb::new(parts::bundled::default_parts()), number);
        }
        super::moving(prj, ei, |prj| {
            let before = enclosure_part::exchange(prj, ei, number)?;
            let e = &prj.layout.enclosures[ei];
            Ok(json!({
                "enclosure": e.name,
                "part": e.part,
                "part_before": before.part,
                "size": [e.width, e.height, e.depth],
                "misfits": misfits_json(&enclosure_part::misfits(prj, ei, &before)),
            }))
        })
    })
}
