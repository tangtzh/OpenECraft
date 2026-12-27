use super::*;
use crate::rows;
use openecraft_core::index::Index;
use openecraft_core::forms::{ReportRoot, ViewDef};

fn line(property: &str, operator: Operator, value: &str) -> Criterion {
    Criterion { property: property.into(), operator, value: value.into(), not: false }
}

#[test]
fn the_lines_are_read_back_from_their_expression() {
    let all = [
        line("device.location", Operator::Is, "CAB1"),
        line("device.tag", Operator::Is, "-K*; -Q?"),
        line("device.description", Operator::Contains, "pump \"a\""),
        Criterion { not: true, ..line("device.rated_power", Operator::Greater, "2 kW") },
        line("device.rated_current", Operator::Less, "10"),
        Criterion { not: true, ..line("device.description", Operator::Empty, "") },
    ];
    for any in [false, true] {
        for n in 1..=all.len() {
            for from in 0..=all.len() - n {
                let c = Criteria { lines: all[from..from + n].to_vec(), any: any && n > 1 };
                let read = Criteria::read(&c.expression()).unwrap_or_else(|| panic!("{}", c.expression()));
                assert_eq!(read, c, "{}", c.expression());
            }
        }
    }
    assert_eq!(Criteria::read(""), Some(Criteria::default()));
}

#[test]
fn an_expression_that_is_no_lines_stays_one() {
    for filter in ["count(device.parts) > 1", "device.tag & \"x\"", "if true { true }", "ilike(device.tag, \"a\") and (ilike(device.tag, \"b\") or is_empty(device.location))", "device.parts &"] {
        assert_eq!(Criteria::read(filter), None, "{filter}");
    }
}

#[test]
fn a_line_without_a_property_or_a_value_says_nothing() {
    let c = Criteria { lines: vec![line("", Operator::Contains, "x"), line("device.tag", Operator::Contains, " "), line("device.tag", Operator::Is, "-K1")], any: false };
    assert_eq!(c.expression(), "ilike(device.tag, \"-K1\")");
}

#[test]
fn the_lines_keep_the_devices_they_say() {
    let mut prj = openecraft_core::sample::demo_project();
    openecraft_core::properties::set(&mut prj, &openecraft_core::properties::Object::Device("-K1".into()), "device.rated_voltage", "24").unwrap();
    openecraft_core::properties::set(&mut prj, &openecraft_core::properties::Object::Device("-Q1".into()), "device.rated_voltage", "400").unwrap();
    let kept = |lines: Vec<Criterion>, any| {
        let def = ViewDef { name: "x".into(), root: ReportRoot::Device, filter: Criteria { lines, any }.expression(), ..Default::default() };
        let found = rows(&prj, &Index::build(&prj), &def).unwrap();
        // Only a comparison may meet a value it cannot read, which is told.
        assert!(found.error.is_none() || def.filter.contains(" > "), "{}: {:?}", def.filter, found.error);
        found.rows.iter().map(|r| match &r.object {
            openecraft_core::properties::Object::Device(tag) => tag.clone(),
            o => format!("{o:?}"),
        }).collect::<Vec<_>>()
    };
    let everything = kept(Vec::new(), false).len();
    assert_eq!(kept(vec![line("device.tag", Operator::Is, "-k1")], false), ["-K1"], "in any case");
    assert_eq!(kept(vec![line("device.tag", Operator::Is, "-K1; -Q1")], false).len(), 2);
    let not = Criterion { not: true, ..line("device.tag", Operator::Is, "-K1") };
    assert_eq!(kept(vec![not], false).len(), everything - 1);
    assert_eq!(kept(vec![line("device.tag", Operator::Is, "-K1"), line("device.tag", Operator::Is, "-Q1")], true).len(), 2);
    assert_eq!(kept(vec![line("device.tag", Operator::Contains, "K"), line("device.rated_voltage", Operator::Less, "50 V")], false), ["-K1"]);
    // Devices without the value, or with a range of a data sheet, do not count as greater.
    let greater = kept(vec![line("device.rated_voltage", Operator::Greater, "50 V")], false);
    assert!(greater.contains(&"-Q1".to_string()) && !greater.contains(&"-K1".to_string()) && greater.len() < everything);
}
