//! The wiring order of nets with the shortest wires in the panel layout (roadmap F06.13): the connection points of a net as
//! one chain whose wires, led as [`super::wire_connections`] leads them, are together as short as can be.

use super::wire_connections;
use crate::netlist::{chained_pins, connection_key, order, Connection, Net, Netlist, PinRef};
use crate::model::Project;
use openecraft_i18n::tr_const;

/// The most connection points of a net to order.
pub const MOST_POINTS: usize = 40;
/// Up to this many every order is looked at; above, the best one found by exchanging stretches of the chain.
const EXACT: usize = 11;
/// A saving below this is none, mm.
const LEAST_SAVING: f32 = 1.0;

/// A shorter order of a net.
#[derive(Clone, Debug, PartialEq)]
pub struct Shorter {
    /// A wire of the net: its page and its id.
    pub wire: (usize, u64),
    pub net: String,
    pub points: Vec<PinRef>,
    /// The length of its wires together as they are and in this order, mm.
    pub before: f32,
    pub after: f32,
}

/// What [`shorter`] found, and the nets of three or more connection points it left as they are with the reason
/// (untranslated).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub shorter: Vec<Shorter>,
    pub left: Vec<(String, &'static str)>,
}

/// Shorter orders for the nets of `open` the wires `wires` are on, else for every net without a wiring order: one set by hand
/// is changed only where its net is asked for. A net whose targets are drawn ([`order::drawn`]) keeps them.
pub fn shorter(prj: &Project, open: &Netlist, conns: &[Connection], wires: Option<&[u64]>) -> Found {
    let mut out = Found::default();
    let index = crate::model::connection::Index::all(prj);
    for net in open.nets.iter().filter(|n| !n.fluid && !n.wires.is_empty()) {
        if wires.is_some_and(|w| !net.wires.iter().any(|x| w.contains(&x.1))) {
            continue;
        }
        let points = chained_pins(prj, net);
        if points.len() < 3 {
            continue;
        }
        let own: Vec<&Connection> = conns.iter().filter(|c| points.contains(&c.a) && points.contains(&c.b)).collect();
        let left = if order::drawn(prj, open, net) {
            Some(tr_const!("its targets are drawn"))
        } else if wires.is_none() && order::point_of(prj, &index, net).is_some() {
            Some(tr_const!("it has a wiring order"))
        } else if own.iter().any(|c| !c.joint.is_empty()) {
            Some(tr_const!("jumpers join its terminals"))
        } else if own.iter().any(|c| !c.cable.is_empty() || !c.harness.is_empty()) {
            Some(tr_const!("cables or harnesses run on it"))
        } else if points.len() > MOST_POINTS {
            Some(tr_const!("too many connection points"))
        } else {
            None
        };
        match left.map_or_else(|| of_net(prj, net, &points, &own), Err) {
            Ok(Some(s)) => out.shorter.push(s),
            Ok(None) => {}
            Err(reason) => out.left.push((net.name.clone(), reason)),
        }
    }
    out
}

fn of_net(prj: &Project, net: &Net, points: &[PinRef], own: &[&Connection]) -> Result<Option<Shorter>, &'static str> {
    let Some(&like) = own.first() else { return Ok(None) };
    let n = points.len();
    let at: Vec<(usize, usize)> = (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).collect();
    let between = |a: PinRef, b: PinRef| Connection { key: connection_key(prj, a, b), a, b, ..like.clone() };
    let lengths = |conns: &[Connection]| -> Option<Vec<f32>> {
        let wired = wire_connections(prj, conns);
        // Two on one busbar system, or bridged in their device, take no wire.
        let mut out = vec![0.0; conns.len()];
        wired.routed.iter().zip(&wired.routed_at).for_each(|(w, i)| out[*i] = w.length);
        wired.open.is_empty().then_some(out)
    };
    const NOT_PLACED: &str = tr_const!("not all its devices are placed where wires reach them");
    let mut far = vec![vec![0.0_f32; n]; n];
    let all: Vec<Connection> = at.iter().map(|&(i, j)| between(points[i], points[j])).collect();
    // One by one: the wire between two points of a device counts for every pair.
    for (&(i, j), c) in at.iter().zip(&all) {
        let l = lengths(std::slice::from_ref(c)).ok_or(NOT_PLACED)?[0];
        (far[i][j], far[j][i]) = (l, l);
    }
    let place = |p: PinRef| points.iter().position(|q| *q == p);
    let before: f32 = own.iter().filter_map(|c| Some(far[place(c.a)?][place(c.b)?])).sum();
    let chain = if n <= EXACT { exact(&far) } else { exchanged(&far) };
    let after = length(&far, &chain);
    let wire = net.wires[0];
    Ok((after + LEAST_SAVING < before).then(|| Shorter { wire, net: net.name.clone(), points: chain.into_iter().map(|i| points[i]).collect(), before, after }))
}

fn length(far: &[Vec<f32>], chain: &[usize]) -> f32 {
    chain.windows(2).map(|w| far[w[0]][w[1]]).sum()
}

/// The shortest chain through all points: for every set of points and its last one the shortest way.
fn exact(far: &[Vec<f32>]) -> Vec<usize> {
    let n = far.len();
    let mut best = vec![vec![(f32::INFINITY, usize::MAX); n]; 1 << n];
    (0..n).for_each(|i| best[1 << i][i] = (0.0, usize::MAX));
    for set in 1..1_usize << n {
        for last in (0..n).filter(|l| set & (1 << l) != 0) {
            let (so_far, _) = best[set][last];
            for next in (0..n).filter(|x| set & (1 << x) == 0) {
                let there = &mut best[set | (1 << next)][next];
                if so_far + far[last][next] < there.0 {
                    *there = (so_far + far[last][next], last);
                }
            }
        }
    }
    let mut set = (1 << n) - 1;
    let mut last = (0..n).min_by(|a, b| best[set][*a].0.total_cmp(&best[set][*b].0)).unwrap_or(0);
    let mut chain = Vec::with_capacity(n);
    while last != usize::MAX {
        chain.push(last);
        let from = best[set][last].1;
        set &= !(1 << last);
        last = from;
    }
    chain.reverse();
    chain
}

/// A short chain through many points: from each point on to the nearest one left, then stretches turned round while that
/// shortens it.
fn exchanged(far: &[Vec<f32>]) -> Vec<usize> {
    let n = far.len();
    let from = |start: usize| {
        let mut chain = vec![start];
        while chain.len() < n {
            let last = chain[chain.len() - 1];
            let next = (0..n).filter(|i| !chain.contains(i)).min_by(|a, b| far[last][*a].total_cmp(&far[last][*b]));
            chain.extend(next);
        }
        let mut better = true;
        while better {
            better = false;
            for i in 0..n - 1 {
                for j in i + 1..n {
                    let edge = |a: Option<usize>, b: Option<usize>| a.zip(b).map_or(0.0, |(a, b)| far[a][b]);
                    let (left, right) = (i.checked_sub(1).map(|k| chain[k]), chain.get(j + 1).copied());
                    let (a, b) = (Some(chain[i]), Some(chain[j]));
                    if edge(left, b) + edge(a, right) + 0.01 < edge(left, a) + edge(b, right) {
                        chain[i..=j].reverse();
                        better = true;
                    }
                }
            }
        }
        chain
    };
    (0..n).map(from).min_by(|a, b| length(far, a).total_cmp(&length(far, b))).unwrap_or_default()
}

#[cfg(test)]
mod tests;
