use super::*;
use crate::builtin_analysis;
use openecraft_core::cross_select;
use openecraft_core::sample;

/// Part and quantity over all groups.
fn totals(groups: &[Group]) -> BTreeMap<String, f32> {
    let mut out = BTreeMap::new();
    for l in groups.iter().flat_map(|g| &g.lines) {
        *out.entry(l.part.clone()).or_default() += l.quantity;
    }
    out
}

#[test]
fn every_grouping_gives_the_quantities_of_the_report() {
    for prj in std::iter::once(sample::demo_project()).chain(sample::EXAMPLES.iter().take(4).map(|e| (e.build)())) {
        let an = builtin_analysis(&prj);
        let main: BTreeMap<String, f32> = bom_groups(&prj, &an.index, &an.wiring, &an.connections).into_iter().map(|(p, g)| (p, g.qty)).collect();
        assert!(!main.is_empty());
        // The report as it is printed names every one of the parts.
        let printed = cross_select::bom(&prj, &an);
        assert!(main.keys().all(|p| printed.iter().any(|l| l.part == *p)));
        for by in GroupBy::ALL {
            let now = totals(&groups(&prj, &an, by));
            assert_eq!(now.keys().collect::<Vec<_>>(), main.keys().collect::<Vec<_>>(), "{by:?}");
            assert!(main.iter().all(|(p, q)| (now[p] - q).abs() < 1e-2), "{by:?}");
        }
    }
}

#[test]
fn a_line_names_the_part_references_that_can_be_edited() {
    let prj = sample::demo_project();
    let an = builtin_analysis(&prj);
    let all = groups(&prj, &an, GroupBy::None);
    assert_eq!(all.len(), 1);
    let mut found = 0;
    for l in &all[0].lines {
        for u in l.uses.iter().filter(|u| u.index > 0) {
            let held = &prj.devices[&u.tag].parts[u.index - 1];
            assert_eq!((held.number.as_str(), held.count), (l.part.as_str(), u.count));
            found += 1;
        }
    }
    assert!(found > 3);
}

#[test]
fn a_part_is_split_by_the_location_of_its_devices() {
    let mut prj = sample::demo_project();
    let part = prj.devices.iter().find_map(|(_, d)| d.parts.first()).unwrap().clone();
    // They have no symbol: their part counts for the whole device.
    for tag in ["=A1+L1-Z1", "=A1+L1-Z2", "=A2+L2-Z1"] {
        prj.devices.insert(tag.into(), openecraft_core::model::DeviceData { parts: vec![openecraft_core::parts::PartRef { count: 2, total: true, id: 0, ..part.clone() }], ..Default::default() });
    }
    prj.sync_device_ids();
    let an = builtin_analysis(&prj);
    let by = groups(&prj, &an, GroupBy::Location);
    let of = |title: &str| by.iter().find(|g| g.title == title).and_then(|g| g.lines.iter().find(|l| l.part == part.number)).map(|l| (l.quantity, l.uses.len()));
    assert_eq!((of("+L1"), of("+L2")), (Some((4.0, 2)), Some((2.0, 1))));
    let by = groups(&prj, &an, GroupBy::Structure);
    assert!(by.iter().any(|g| g.title == "=A2+L2"));
    assert!(by.iter().position(|g| g.title.is_empty()).is_none_or(|i| i == by.len() - 1), "without a structure last");
}
