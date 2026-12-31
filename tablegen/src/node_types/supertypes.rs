//! A supertype stands for its subtypes: a list that names the supertype does
//! not repeat them.

use super::{NodeType, TypeRef};
use std::collections::{HashMap, HashSet};

/// The supertypes, each after the supertypes among its own subtypes.
fn innermost_first(rows: &[(TypeRef, Vec<TypeRef>)]) -> Vec<usize> {
    let rank: HashMap<&TypeRef, usize> = rows
        .iter()
        .enumerate()
        .map(|(index, (supertype, _))| (supertype, index))
        .collect();
    let mut order = Vec::with_capacity(rows.len());
    let mut seen = HashSet::new();
    let mut pending: Vec<(usize, bool)> = (0..rows.len()).rev().map(|row| (row, false)).collect();
    while let Some((row, finished)) = pending.pop() {
        if finished {
            order.push(row);
        } else if seen.insert(row)
            && let Some((_, subtypes)) = rows.get(row)
        {
            pending.push((row, true));
            let nested = subtypes.iter().filter_map(|subtype| rank.get(subtype));
            pending.extend(nested.map(|&row| (row, false)));
        }
    }
    order
}

pub(super) fn collapse(nodes: &mut [NodeType]) {
    let supertypes: Vec<(TypeRef, Vec<TypeRef>)> = nodes
        .iter()
        .filter_map(|node| {
            let name = TypeRef {
                type_name: node.type_name.clone(),
                named: node.named,
            };
            Some((name, node.subtypes.clone()?))
        })
        .collect();
    if supertypes.is_empty() {
        return;
    }
    let order = innermost_first(&supertypes);
    for node in nodes {
        let fields = node
            .fields
            .iter_mut()
            .flat_map(|fields| fields.values_mut());
        for info in fields.chain(&mut node.children) {
            for (supertype, subtypes) in order.iter().filter_map(|&row| supertypes.get(row)) {
                if info.types.contains(supertype) {
                    info.types
                        .retain(|kind| kind == supertype || !subtypes.contains(kind));
                }
            }
        }
    }
}
