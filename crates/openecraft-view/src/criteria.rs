//! The filter of a view as lines to fill in (F23.5): a property, an operator and a value each, all of
//! them or any of them. They are written as an expression of the format language and read back from it,
//! so that a view has one filter however it was made; one that is no such lines stays an expression.

use openecraft_core::format_lang::{parse, print, Bin, Expr, Kind, Un};
use openecraft_i18n::{tr, tr_const};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operator {
    /// Has the text anywhere, in any case.
    #[default]
    Contains,
    /// Is one of the patterns, separated by semicolons, in any case; `*` stands for any characters, `?` for one.
    Is,
    Less,
    Greater,
    /// Has no value.
    Empty,
}

impl Operator {
    pub const ALL: [Operator; 5] = [Operator::Contains, Operator::Is, Operator::Less, Operator::Greater, Operator::Empty];

    pub fn title(self) -> &'static str {
        tr(match self {
            Operator::Contains => tr_const!("contains"),
            Operator::Is => tr_const!("is"),
            Operator::Less => tr_const!("less than"),
            Operator::Greater => tr_const!("greater than"),
            Operator::Empty => tr_const!("is empty"),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Criterion {
    /// The property or field of the object as the format language names it (`device.location`).
    pub property: String,
    pub operator: Operator,
    pub value: String,
    /// The line holds where the comparison does not.
    pub not: bool,
}

/// The lines of a filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Criteria {
    pub lines: Vec<Criterion>,
    /// One line is enough; else all of them have to hold.
    pub any: bool,
}

/// A text as the format language writes it.
fn quoted(text: &str) -> String {
    print(&Expr { kind: Kind::Text(text.into()), span: Default::default() })
}

impl Criterion {
    /// The line as an expression; `None` while it says nothing (no property, no value).
    fn expression(&self) -> Option<String> {
        let (p, v) = (self.property.trim(), self.value.trim());
        if p.is_empty() || (v.is_empty() && self.operator != Operator::Empty) {
            return None;
        }
        let bare = match self.operator {
            Operator::Contains => format!("contains(lower({p}), {})", quoted(&v.to_lowercase())),
            Operator::Is => {
                let of: Vec<String> = v.split(';').map(str::trim).filter(|v| !v.is_empty()).map(|v| format!("ilike({p}, {})", quoted(v))).collect();
                match of.as_slice() {
                    [] => return None,
                    [one] => one.clone(),
                    _ => format!("({})", of.join(" or ")),
                }
            }
            // An object without the value is neither less nor greater.
            Operator::Less | Operator::Greater => format!("(not is_empty({p}) and {p} {} {})", if self.operator == Operator::Less { "<" } else { ">" }, amount(v)),
            Operator::Empty => format!("is_empty({p})"),
        };
        Some(if self.not { format!("not {bare}") } else { bare })
    }

    fn read(e: &Expr) -> Option<Criterion> {
        if let Kind::Unary(Un::Not, inner) = &e.kind {
            return Some(Criterion { not: true, ..Criterion::read(inner)? });
        }
        let line = |property: &Expr, operator, value: String| Some(Criterion { property: path(property)?, operator, value, not: false });
        match &e.kind {
            Kind::Call(name, args) if name == "contains" => match (&args.first()?.value.kind, &args.get(1)?.value.kind) {
                (Kind::Call(lower, of), Kind::Text(v)) if lower == "lower" => line(&of.first()?.value, Operator::Contains, v.clone()),
                _ => None,
            },
            Kind::Call(name, args) if name == "ilike" => match &args.get(1)?.value.kind {
                Kind::Text(v) => line(&args.first()?.value, Operator::Is, v.clone()),
                _ => None,
            },
            Kind::Call(name, args) if name == "is_empty" => line(&args.first()?.value, Operator::Empty, String::new()),
            Kind::Binary(Bin::Or, a, b) => {
                let (a, b) = (Criterion::read(a)?, Criterion::read(b)?);
                let alike = a.operator == Operator::Is && b.operator == Operator::Is && a.property == b.property && !a.not && !b.not;
                alike.then(|| Criterion { value: format!("{}; {}", a.value, b.value), ..a })
            }
            Kind::Binary(Bin::And, _, compared) => match &compared.kind {
                Kind::Binary(op @ (Bin::Lt | Bin::Gt), p, v) => {
                    let value = match &v.kind {
                        Kind::Text(t) => t.clone(),
                        _ => print(v),
                    };
                    line(p, if *op == Bin::Lt { Operator::Less } else { Operator::Greater }, value)
                }
                _ => None,
            },
            _ => None,
        }
    }
}

/// A value to compare with: a number or a quantity as written (`2 kW`), else a text.
fn amount(v: &str) -> String {
    match parse(v).map(|e| e.kind) {
        Ok(Kind::Num(_) | Kind::Quantity(..)) => v.to_string(),
        _ => quoted(v),
    }
}

fn path(e: &Expr) -> Option<String> {
    matches!(e.kind, Kind::Path(_)).then(|| print(e))
}

impl Criteria {
    /// The filter of a view; empty without a line that says something.
    pub fn expression(&self) -> String {
        let lines: Vec<String> = self.lines.iter().filter_map(Criterion::expression).collect();
        lines.join(if self.any { " or " } else { " and " })
    }

    /// The lines of a filter; `None` when it is an expression they cannot say.
    pub fn read(filter: &str) -> Option<Criteria> {
        if filter.trim().is_empty() {
            return Some(Criteria::default());
        }
        let whole = parse(filter).ok()?;
        let same = |c: &Criteria| parse(&c.expression()).is_ok_and(|e| print(&e) == print(&whole));
        [Bin::And, Bin::Or].into_iter().find_map(|joined| {
            let mut parts = Vec::new();
            split(&whole, joined, &mut parts);
            let lines: Option<Vec<Criterion>> = parts.into_iter().map(Criterion::read).collect();
            // Alternatives of one property are one line, also beside others.
            Some(Criteria { lines: lines?, any: joined == Bin::Or }).filter(same)
        })
    }
}

/// The operands of a chain of `op`, but for the pair of a comparison and its guard and the alternatives
/// of one property, which are one line.
fn split<'a>(e: &'a Expr, op: Bin, out: &mut Vec<&'a Expr>) {
    match &e.kind {
        Kind::Binary(b, x, y) if *b == op && !guarded(x, y) && !(op == Bin::Or && Criterion::read(e).is_some()) => {
            split(x, op, out);
            split(y, op, out);
        }
        _ => out.push(e),
    }
}

/// `not is_empty(p)` before a comparison of `p`: one line, not two.
fn guarded(x: &Expr, y: &Expr) -> bool {
    let of = match &x.kind {
        Kind::Unary(Un::Not, inner) => match &inner.kind {
            Kind::Call(name, args) if name == "is_empty" => args.first().and_then(|a| path(&a.value)),
            _ => None,
        },
        _ => None,
    };
    matches!(&y.kind, Kind::Binary(Bin::Lt | Bin::Gt, p, _) if of.is_some() && path(p) == of)
}

#[cfg(test)]
mod tests;
