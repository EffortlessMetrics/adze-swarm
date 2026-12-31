//! Find an optional part that keeps a leaf behind it out of reach.
//!
//! In `items: Vec<Item>, last: Leaf` the parser must decide that `items` is
//! empty before it reads the next token. If `Item` and `Leaf` have the same
//! pattern, the lexer always returns one of the two, and input that needs the
//! other one is refused. Written out, as `items last | last`, the parser has
//! nothing to decide early, and [`super::shared_patterns`] can give the two
//! leaves one token. A part is reported only if that works here, so grammars
//! that are ambiguous or need more lookahead stay silent.

use super::build_pipeline::BuildTable;
use super::conflicts::{is_hidden, symbol_name, symbol_text, visible_name};
use super::shared_patterns::{Choice, Scratch, equal_patterns, open_choices, unite, unranked};
use adze_glr_core::{Action, FirstFollowSets, ParseTable, conflict_inspection::effective_actions};
use adze_ir::{Grammar, Rule, RuleId, Symbol, SymbolId};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};

/// Parts to look at, as each one can need two more tables.
const PARTS: usize = 16;

/// A leaf that is out of reach, and how to write the grammar instead.
pub(super) struct HiddenLeaf {
    /// The leaf that the lexer does not return there
    pub(super) token: SymbolId,
    /// The equal leaf that it returns
    pub(super) winner: SymbolId,
    /// The advice, as the end of a sentence about the two
    pub(super) advice: String,
}

/// Each optional helper that must end before one of two equal patterns, with
/// the pairs of patterns: first the one that the lexer returns.
type Blocked = BTreeMap<SymbolId, BTreeSet<(SymbolId, SymbolId)>>;

pub(super) fn find(
    grammar: &Grammar,
    build: impl Fn(&Grammar, &FirstFollowSets) -> Result<BuildTable>,
) -> Result<Vec<HiddenLeaf>> {
    if grammar.optional_origins.is_empty() || equal_patterns(grammar).is_empty() {
        return Ok(Vec::new());
    }
    // A table that cannot be built here says nothing about the grammar.
    let Ok(table) = unranked(grammar, &build) else {
        return Ok(Vec::new());
    };
    let known = open_choices(&table.0);
    let mut found: Vec<HiddenLeaf> = Vec::new();
    for (helper, pairs) in blocked(grammar, &table.0).into_iter().take(PARTS) {
        for (winner, token) in reached(grammar, helper, &pairs, &known, &build)? {
            if found.iter().all(|leaf| leaf.token != token)
                && let Some(advice) = advice(grammar, helper)
            {
                found.push(HiddenLeaf {
                    token,
                    winner,
                    advice,
                });
            }
        }
    }
    Ok(found)
}

fn is_empty(rule: &Rule) -> bool {
    rule.rhs.iter().all(|symbol| *symbol == Symbol::Epsilon)
}

fn blocked(grammar: &Grammar, table: &ParseTable) -> Blocked {
    let rules: BTreeMap<RuleId, &Rule> = grammar.all_rules_with_ids().collect();
    let mut found = Blocked::new();
    for group in equal_patterns(grammar) {
        for row in &table.action_table {
            let cell = |id: &SymbolId| {
                let column = *table.symbol_to_index.get(id)?;
                row.get(column).filter(|cell| !cell.is_empty())
            };
            let mut allowed = group.iter().filter_map(|id| Some((*id, cell(id)?)));
            let Some(first) = allowed.next() else {
                continue;
            };
            for other in allowed {
                for action in [first.1, other.1]
                    .into_iter()
                    .flat_map(|c| effective_actions(c))
                {
                    if let Action::Reduce(rule) = action
                        && let Some(rule) = rules.get(&rule)
                        && is_empty(rule)
                        && grammar.optional_origins.contains_key(&rule.lhs)
                    {
                        found
                            .entry(rule.lhs)
                            .or_default()
                            .insert((first.0, other.0));
                    }
                }
            }
        }
    }
    found
}

/// The rule and position of a part, if one rule holds it in front of another
/// symbol. `Option` and `Vec` fields each get a helper of their own.
fn place(grammar: &Grammar, helper: SymbolId) -> Option<(RuleId, &Rule, usize)> {
    let part = Symbol::NonTerminal(helper);
    let mut rules = grammar.all_rules_with_ids();
    let (id, rule) = rules.find(|(_, rule)| rule.rhs.contains(&part))?;
    let position = rule.rhs.iter().position(|symbol| *symbol == part)?;
    let once = rule.rhs.iter().filter(|symbol| **symbol == part).count() == 1
        && !rules.any(|(_, rule)| rule.rhs.contains(&part));
    let next = rule.rhs.get(position + 1)?;
    // Two variants with a list each would have two rules for equal lists.
    (once && list(grammar, next).is_none()).then_some((id, rule, position))
}

/// The pairs that become one token once the part has two forms.
fn reached(
    grammar: &Grammar,
    helper: SymbolId,
    pairs: &BTreeSet<(SymbolId, SymbolId)>,
    known: &BTreeSet<Choice>,
    build: &impl Fn(&Grammar, &FirstFollowSets) -> Result<BuildTable>,
) -> Result<Vec<(SymbolId, SymbolId)>> {
    let Some((mut split, sources)) = written_out(grammar, helper)? else {
        return Ok(Vec::new());
    };
    let Ok(table) = unranked(&split.0, build) else {
        return Ok(Vec::new());
    };
    let choices: Option<BTreeSet<Choice>> = open_choices(&table.0)
        .into_iter()
        .map(|(token, ending, goes_on)| {
            let source = |rule: &RuleId| *sources.get(usize::from(rule.0))?;
            Some((
                token,
                ending.iter().map(source).collect::<Option<_>>()?,
                goes_on,
            ))
        })
        .collect();
    if !choices.is_some_and(|choices| choices.is_subset(known))
        || !unite(&mut split.0, &table.0, build)?
    {
        return Ok(Vec::new());
    }
    let tokens = &split.0.tokens;
    let one = |(a, b): &&(SymbolId, SymbolId)| !tokens.contains_key(a) || !tokens.contains_key(b);
    Ok(pairs.iter().filter(one).copied().collect())
}

/// The grammar with a rule for the two forms, `part next | next`, and for each
/// of its rules the one it had before. It serves only to build a table.
#[allow(clippy::type_complexity)]
fn written_out(
    grammar: &Grammar,
    helper: SymbolId,
) -> Result<Option<(Scratch, Vec<Option<RuleId>>)>> {
    // An alias belongs to a position, and one part can hold another.
    let part = Symbol::NonTerminal(helper);
    let mut origins = grammar.optional_origins.values();
    if !grammar.alias_sequences.is_empty() || origins.any(|origin| origin.present == part) {
        return Ok(None);
    }
    let (Some(origin), Some((id, rule, position))) = (
        grammar.optional_origins.get(&helper),
        place(grammar, helper),
    ) else {
        return Ok(None);
    };
    let Some(next) = rule.rhs.get(position + 1) else {
        return Ok(None);
    };
    let ids = grammar.rules.keys().chain(grammar.tokens.keys());
    let ids = ids.chain(grammar.externals.iter().map(|token| &token.symbol_id));
    let highest = ids.map(|id| id.0).max().unwrap_or(0);
    // The automaton needs two more IDs of its own.
    if highest >= super::build_pipeline::MAX_AUTOMATON_SYMBOL {
        return Ok(None);
    }
    let owner = SymbolId(highest + 1);

    let mut copy = Scratch(grammar.clone());
    let split = &mut copy.0;
    split.optional_field_origins.clear();
    split.rules.shift_remove(&helper);
    split.rule_names.shift_remove(&helper);
    split.optional_origins.shift_remove(&helper);
    let mut sources = Vec::new();
    for (lhs, rules) in &mut split.rules {
        let known = grammar.all_rules_with_ids();
        let known = known.filter(|(_, rule)| rule.lhs == *lhs);
        for (rule, (source, _)) in rules.iter_mut().zip(known) {
            sources.push(Some(source));
            if source == id {
                rule.fields.clear();
                rule.rhs.remove(position + 1);
                if let Some(slot) = rule.rhs.get_mut(position) {
                    *slot = Symbol::NonTerminal(owner);
                }
            }
        }
    }
    split.rule_names.insert(owner, "_written_out".to_owned());
    for rhs in [
        vec![origin.present.clone(), next.clone()],
        vec![next.clone()],
    ] {
        sources.push(None);
        let production_id = super::alloc_production_id(split)?;
        split.add_rule(Rule {
            lhs: owner,
            rhs,
            precedence: None,
            associativity: None,
            fields: Vec::new(),
            production_id,
        });
    }
    split.symbol_registry = Some(split.try_build_registry()?);
    split.refresh_production_ids()?;
    Ok(Some((copy, sources)))
}

/// How the author knows a symbol in `rule`: by its field, its type or its text.
fn part_name(grammar: &Grammar, rule: &Rule, position: usize, symbol: &Symbol) -> String {
    // The field of an optional part can stand on its helper alone.
    let direct = rule.fields.iter().find(|(_, at)| *at == position);
    let field = direct.map(|(field, _)| *field).or_else(|| {
        let origins = &grammar.optional_field_origins;
        let mut inside = origins.iter().filter(|origin| {
            *symbol == Symbol::NonTerminal(origin.helper) && origin.source_rule.owner == rule.lhs
        });
        inside.next().map(|origin| origin.field)
    });
    let name = field.and_then(|field| grammar.fields.get(&field));
    // A field or leaf without a name of its own has a number, as in `Pair_0`.
    let own = |name: &&String| {
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
        stem.len() == name.len() || !stem.ends_with('_')
    };
    if let Some(name) = name.filter(own) {
        return name.clone();
    }
    let symbol = match symbol {
        Symbol::NonTerminal(id) => match grammar.optional_origins.get(id) {
            Some(origin) => &origin.present,
            None => symbol,
        },
        _ => symbol,
    };
    let type_name = |symbol: &Symbol| {
        let wrapper = grammar.wrapper_token_relations.iter();
        wrapper
            .filter(|(_, token)| *symbol == Symbol::Terminal(**token))
            .filter_map(|(id, _)| grammar.rule_names.get(id))
            .find(own)
            .cloned()
            .unwrap_or_else(|| symbol_text(grammar, symbol, 2))
    };
    // A list starts with its item, with or without a separator behind it.
    match list(grammar, symbol).and_then(|rules| rules.first()?.rhs.first()) {
        Some(item) => format!("{}+", type_name(item)),
        None => type_name(symbol),
    }
}

/// The rules of the hidden list that a `Vec` becomes.
fn list<'a>(grammar: &'a Grammar, symbol: &Symbol) -> Option<&'a Vec<Rule>> {
    match symbol {
        Symbol::NonTerminal(id) if is_hidden(symbol_name(grammar, *id)) => grammar.rules.get(id),
        _ => None,
    }
}

fn advice(grammar: &Grammar, helper: SymbolId) -> Option<String> {
    let (_, rule, position) = place(grammar, helper)?;
    let name = |at: usize| Some(part_name(grammar, rule, at, rule.rhs.get(at)?));
    let (part, next) = (name(position)?, name(position + 1)?);
    let owner = symbol_name(grammar, visible_name(grammar, rule.lhs)?);
    let present = &grammar.optional_origins.get(&helper)?.present;
    let list = if list(grammar, present).is_some() {
        format!(", with `#[adze::repeat(non_empty = true)]` on `{part}`")
    } else {
        String::new()
    };
    let is_all = rule.rhs.len() == 2
        && grammar
            .rules
            .get(&rule.lhs)
            .is_some_and(|all| all.len() == 1);
    let (made, used) = if is_all && symbol_name(grammar, rule.lhs) == owner {
        (format!("Make `{owner}` an enum"), String::new())
    } else {
        let used = format!(", and use it in `{owner}` in their place");
        ("Make an enum".to_owned(), used)
    };
    Some(format!(
        "comes first. The parser would have to know that `{part}` in `{owner}` is empty before it reads this text, so it refuses valid input. {made} with one variant for `{part}` and `{next}` and one for `{next}` alone{list}{used}"
    ))
}

#[cfg(test)]
mod tests {
    use crate::pure_rust_builder::shadowed::tests::shadowed;

    const ITEM: &str = r#"pub struct Item(#[adze::leaf(pattern = "[ef]")] ());"#;

    #[test]
    fn test_a_list_before_an_equal_leaf_is_listed_with_the_forms_to_write() {
        let source = r#"
            #[adze::language]
            pub struct List { items: Vec<Item>, #[adze::leaf(pattern = "[ef]")] last: () }"#;
        let (list, warning) = shadowed(&format!("{source}{ITEM}"));
        assert_eq!(
            list,
            [
                "`/[ef]/` in `List` can be out of reach, because `/[ef]/` in `Item` reads the same text and comes first. The parser would have to know that `items` in `List` is empty before it reads this text, so it refuses valid input. Make `List` an enum with one variant for `items` and `last` and one for `last` alone, with `#[adze::repeat(non_empty = true)]` on `items`"
            ]
        );
        assert_eq!(warning.unwrap(), format!("grammar 'g': {}.", list[0]));

        let advised = r#"
            #[adze::language]
            pub enum List {
                Many(
                    #[adze::repeat(non_empty = true)] Vec<Item>,
                    #[adze::leaf(pattern = "[ef]")] (),
                ),
                One(#[adze::leaf(pattern = "[ef]")] ()),
            }"#;
        assert_eq!(shadowed(&format!("{advised}{ITEM}")), (vec![], None));
    }

    #[test]
    fn test_a_part_inside_a_longer_rule_gets_an_enum_of_its_own() {
        let call = r#"
            #[adze::language]
            pub struct Call {
                #[adze::leaf(text = "(")]
                open: (),
                sign: Option<Item>,
                #[adze::leaf(pattern = "[ef]")]
                last: (),
                #[adze::leaf(text = ")")]
                close: (),
            }"#;
        let (list, _) = shadowed(&format!("{call}{ITEM}"));
        assert_eq!(list.len(), 1, "{list:?}");
        assert!(
            list[0].ends_with(
                "Make an enum with one variant for `sign` and `last` and one for `last` alone, and use it in `Call` in their place"
            ),
            "{list:?}"
        );
        let advised = r#"
            #[adze::language]
            pub struct Call {
                #[adze::leaf(text = "(")]
                open: (),
                rest: Rest,
                #[adze::leaf(text = ")")]
                close: (),
            }
            pub enum Rest {
                Both(Item, #[adze::leaf(pattern = "[ef]")] ()),
                Last(#[adze::leaf(pattern = "[ef]")] ()),
            }"#;
        assert_eq!(shadowed(&format!("{advised}{ITEM}")), (vec![], None));
    }

    #[test]
    fn test_a_part_that_is_not_the_cause_is_not_listed() {
        for source in [
            // The next token decides.
            r##"
            #[adze::language]
            pub struct List {
                items: Vec<Item>,
                #[adze::leaf(text = "#")]
                mark: (),
                #[adze::leaf(pattern = "[ef]")]
                last: (),
            }"##,
            // One type is one token already. That is a conflict.
            "#[adze::language] pub struct List { items: Vec<Item>, last: Item }",
            // A single letter has two readings, also when written out.
            r#"
            #[adze::language]
            pub struct Pair { first: Option<Item>, #[adze::leaf(pattern = "[ef]")] last: Option<()> }"#,
        ] {
            let (list, _) = shadowed(&format!("{source}{ITEM}"));
            let hidden: Vec<_> = list
                .iter()
                .filter(|it| it.contains("out of reach"))
                .collect();
            assert!(hidden.is_empty(), "{hidden:?}");
        }
    }
}
