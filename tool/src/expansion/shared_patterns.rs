//! A lexer chooses a single terminal before it can see the next symbol.
//! Two private digit matchers at the same position can otherwise discard
//! one of `digits '+'` and `digits '-'` before shifting the operator.
use super::LexicalExpansion;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Matcher<'a> {
    Literal(&'a str),
    Pattern(&'a str),
}

struct Arm<'a> {
    wrappers: Vec<&'a mut Value>,
    suffix: char,
}

// Inspect only mandatory fields whose lexical helpers were created by
// this very constructor. References to user types, precedence wrappers,
// lists and optional fields do not prove a direct terminal position.
fn signature<'a, 'm>(
    member: &'m mut Value,
    own: &Range<usize>,
    rules: &'a Map<String, Value>,
    lexical: &LexicalExpansion,
    word: Option<&str>,
) -> Option<(Vec<Matcher<'a>>, Arm<'m>)> {
    if member.get("type")? != "SEQ" {
        return None;
    }
    let fields = member.get_mut("members")?.as_array_mut()?;
    let mut prefix = Vec::with_capacity(fields.len());
    let mut wrappers = Vec::with_capacity(fields.len());
    for field in fields {
        if field.get("type")? != "FIELD" {
            return None;
        }
        let symbol = field.get_mut("content")?;
        if symbol.get("type")? != "SYMBOL" {
            return None;
        }
        let slot = symbol.get_mut("name")?;
        let name = slot.as_str()?;
        let index = lexical.wrappers.get_index_of(name)?;
        if !own.contains(&index)
            || Some(name) == word
            || lexical.declared_types.as_ref()?.contains(name)
        {
            return None;
        }
        let leaf = rules.get(name)?;
        let value = leaf.get("value")?.as_str()?;
        wrappers.push(slot);
        prefix.push(match leaf.get("type")?.as_str()? {
            "STRING" => Matcher::Literal(value),
            "PATTERN" => Matcher::Pattern(value),
            _ => return None,
        });
    }
    let Matcher::Literal(end) = prefix.pop()? else {
        return None;
    };
    let suffix = end.chars().next()?;
    wrappers.pop()?;
    prefix
        .iter()
        .any(|key| matches!(key, Matcher::Pattern(_)))
        .then_some((prefix, Arm { wrappers, suffix }))
}

/// Share the shift at the inline use site only. Keep every declared rule
/// and its own backing terminal, and keep FIELD labels on each alternative.
pub(super) fn factor(
    members: &mut [Value],
    ranges: &[Range<usize>],
    rules: &Map<String, Value>,
    lexical: &LexicalExpansion,
    word: Option<&str>,
) {
    let mut groups = BTreeMap::new();
    for (member, own) in members.iter_mut().zip(ranges) {
        if let Some((key, arm)) = signature(member, own, rules, lexical, word) {
            groups.entry(key).or_insert_with(Vec::new).push(arm);
        }
    }
    for arms in groups.values_mut() {
        // Distinct initial characters prove disjoint literal suffixes.
        // Never combine alternatives that might need wrapper identity.
        let mut starts = BTreeSet::new();
        if !arms.iter().all(|arm| starts.insert(arm.suffix)) {
            continue;
        }
        // Include any earlier literals as well. Tree-sitter otherwise
        // tries to reduce those wrappers before seeing the operator.
        let Some((first, rest)) = arms.split_first_mut() else {
            continue;
        };
        for arm in rest {
            for (slot, original) in arm.wrappers.iter_mut().zip(&first.wrappers) {
                **slot = (**original).clone();
            }
        }
    }
}
