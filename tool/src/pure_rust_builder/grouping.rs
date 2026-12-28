//! Find operators whose grouping the declared precedence leaves open.

use super::conflicts::{symbol_name, token_text};
use adze_glr_core::{Action, FirstFollowSets, ParseTable};
use adze_ir::{Grammar, PrecedenceKind, Rule, RuleId, Symbol, SymbolId};
use std::collections::{BTreeMap, BTreeSet};

/// Describe the first operand that two rules can both claim, if any.
///
/// In `a - b - c` the middle operand can end the first subtraction or start
/// the second. A parser without GLR then continues, so it groups from the
/// right without telling the author. Other conflicts, such as a declaration
/// that looks like an expression, are not reported. Neither is a tie between
/// two ranked rules, because plain `prec` leaves that open on purpose.
/// The table cells that the description fully explains come with it.
pub(super) fn undecided(
    grammar: &Grammar,
    table: &ParseTable,
    first_follow: &FirstFollowSets,
) -> Option<(String, BTreeSet<(usize, usize)>)> {
    let rules: BTreeMap<RuleId, &Rule> = grammar.all_rules_with_ids().collect();
    // Rules that continue after an operand, by the symbol of that operand.
    let mut continuing: BTreeMap<SymbolId, Vec<&Rule>> = BTreeMap::new();
    for rule in rules.values().filter(|rule| rule.rhs.len() > 1) {
        if let Some(Symbol::NonTerminal(operand)) = rule.rhs.first() {
            continuing.entry(*operand).or_default().push(rule);
        }
    }
    let begins = |symbol: &Symbol, token: SymbolId| match symbol {
        Symbol::Terminal(id) | Symbol::External(id) => *id == token,
        Symbol::NonTerminal(id) => first_follow
            .first(*id)
            .is_some_and(|first| first.contains(usize::from(token.0))),
        _ => false,
    };

    // Undecided operators that follow the rule `ended` at `token`.
    let pairs = |ended: RuleId, token: SymbolId| -> Vec<_> {
        let Some(ended) = rules.get(&ended).filter(|rule| rule.rhs.len() > 1) else {
            return Vec::new();
        };
        let Some(Symbol::NonTerminal(operand)) = ended.rhs.last() else {
            return Vec::new();
        };
        let same_level = unit_closure(grammar, *operand);
        if !same_level.contains(&ended.lhs) {
            return Vec::new();
        }
        let next = continuing.get(operand).into_iter().flatten();
        next.filter(|next| {
            same_level.contains(&next.lhs)
                && next.rhs.get(1).is_some_and(|symbol| begins(symbol, token))
                && !(ranked(ended) && ranked(next))
        })
        .map(|next| (ended.lhs, next.lhs, token))
        .collect()
    };

    let mut found = BTreeSet::new();
    let mut cells = BTreeSet::new();
    for (column, &token) in table.index_to_symbol.iter().enumerate() {
        for (state, row) in table.action_table.iter().enumerate() {
            let Some(cell) = row.get(column) else {
                continue;
            };
            if super::conflicts::decided(cell) {
                continue;
            }
            let actions = || {
                cell.iter().flat_map(|action| match action {
                    Action::Fork(actions) => actions.as_slice(),
                    other => std::slice::from_ref(other),
                })
            };
            if !actions().any(|action| matches!(action, Action::Shift(_))) {
                continue;
            }
            let mut explained = true;
            for action in actions() {
                let Action::Reduce(id) = action else { continue };
                let known = pairs(*id, token);
                explained &= !known.is_empty();
                found.extend(known);
            }
            if explained {
                cells.insert((state, column));
            }
        }
    }

    let &(ended, next, token) = found.first()?;
    let token = token_text(grammar, token);
    let more = match found.len() - 1 {
        0 => String::new(),
        1 => " The same applies to 1 more pair.".to_owned(),
        count => format!(" The same applies to {count} more pairs."),
    };
    let text = format!(
        "grammar '{}' does not say how `{}` groups with a following `{}` at {token}. Without the `glr` feature the later operator takes the shared operand. Put prec_left, prec_right or prec on both rules.{more}",
        grammar.name,
        symbol_name(grammar, ended),
        symbol_name(grammar, next),
    );
    Some((text, cells))
}

/// Describe the first level placed on a rule that is only one token.
///
/// Such a rule has no operands, so its level cannot order two operators.
/// A level on `Multiply` in `enum Operator { Multiply, Add }` is one example.
pub(super) fn level_without_operands(module: &syn::ItemMod) -> Option<String> {
    fn adze_name(attr: &syn::Attribute) -> Option<&syn::Ident> {
        let mut segments = attr.path().segments.iter();
        match (segments.next(), segments.next(), segments.next()) {
            (Some(krate), Some(name), None) if krate.ident == "adze" => Some(&name.ident),
            _ => None,
        }
    }
    let is = |attr: &syn::Attribute, names: &[&str]| {
        adze_name(attr).is_some_and(|found| names.iter().any(|name| found == name))
    };
    let check = |attrs: &[syn::Attribute], fields: &syn::Fields, name: String| {
        let level = attrs
            .iter()
            .find(|attr| is(attr, &["prec", "prec_left", "prec_right"]))?;
        let mut parsed = fields
            .iter()
            .filter(|field| !field.attrs.iter().any(|attr| is(attr, &["skip"])));
        let first = parsed.next();
        let is_token = attrs
            .iter()
            .chain(first.into_iter().flat_map(|field| &field.attrs))
            .any(|attr| is(attr, &["leaf"]));
        let attribute = adze_name(level)?;
        (is_token && parsed.next().is_none()).then(|| {
            format!(
                "`{attribute}` on `{name}` does not group operators, because the rule is a single token. Put it on the rule that also holds the operands, with one such rule for each level."
            )
        })
    };
    let (_, items) = module.content.as_ref()?;
    items.iter().find_map(|item| match item {
        syn::Item::Struct(item) => check(&item.attrs, &item.fields, item.ident.to_string()),
        syn::Item::Enum(item) => item.variants.iter().find_map(|variant| {
            let name = format!("{}::{}", item.ident, variant.ident);
            check(&variant.attrs, &variant.fields, name)
        }),
        _ => None,
    })
}

fn ranked(rule: &Rule) -> bool {
    matches!(rule.precedence, Some(PrecedenceKind::Static(_)))
}

/// `symbol` and every rule that can stand in for it alone.
fn unit_closure(grammar: &Grammar, symbol: SymbolId) -> BTreeSet<SymbolId> {
    let mut found = BTreeSet::from([symbol]);
    let mut pending = vec![symbol];
    while let Some(symbol) = pending.pop() {
        for rule in grammar.rules.get(&symbol).into_iter().flatten() {
            if let [Symbol::NonTerminal(target)] = rule.rhs.as_slice()
                && found.insert(*target)
            {
                pending.push(*target);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use crate::pure_rust_builder::{
        BuildOptions, BuildWarning, ScannerBuild, build_crate_grammars,
    };
    use std::path::Path;

    fn warnings(items: &str) -> Vec<String> {
        let source = format!("#[adze::grammar(\"g\")] mod grammar {{ {items} }}");
        let file = syn::parse_file(&source).unwrap();
        let out = tempfile::tempdir().unwrap();
        let options = BuildOptions {
            out_dir: out.path().to_string_lossy().into_owned(),
            emit_artifacts: false,
            compress_tables: true,
        };
        let mut found = Vec::new();
        build_crate_grammars(
            Path::new("lib.rs"),
            &file,
            None,
            options,
            ScannerBuild::Scanner,
            |warning| {
                if let BuildWarning::Grouping(text) = warning {
                    found.push(text.to_owned());
                }
            },
        )
        .unwrap();
        found
    }

    fn binary(level: &str, operator_level: &str) -> Vec<String> {
        warnings(&format!(
            r##"
            #[adze::language]
            pub enum Expr {{
                Number(#[adze::leaf(pattern = r"[0-9]+")] String),
                {level}
                Binary(Box<Expr>, Operator, Box<Expr>),
            }}
            pub enum Operator {{
                {operator_level}
                Multiply(#[adze::leaf(text = "*")] ()),
                Add(#[adze::leaf(text = "+")] ()),
            }}
            "##
        ))
    }

    #[test]
    fn reports_a_binary_rule_without_a_level() {
        let found = binary("", "");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("`Expr_Binary`") || found[0].contains("`Expr`"));
        assert!(found[0].contains("1 more pair"), "{found:?}");
        for level in ["prec_left(1)", "prec_right(1)", "prec(1)"] {
            assert!(binary(&format!("#[adze::{level}]"), "").is_empty());
        }
    }

    #[test]
    fn reports_a_level_on_the_operator_itself() {
        let found = binary("#[adze::prec_left(1)]", "#[adze::prec_left(2)]");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("`prec_left` on `Operator::Multiply`"));
    }

    #[test]
    fn intended_ambiguity_is_not_reported() {
        // `x x;` can declare or call. An optional `else` can belong to either
        // `if`. Neither shares an operand between two operators.
        let found = warnings(
            r##"
            #[adze::language]
            pub enum Statement {
                If(
                    #[adze::leaf(text = "if")] (),
                    Box<Statement>,
                    Option<Else>,
                ),
                Declare(Name, Name, #[adze::leaf(text = ";")] ()),
                Call(Value, Value, #[adze::leaf(text = ";")] ()),
            }
            pub struct Else {
                #[adze::leaf(text = "else")]
                keyword: (),
                body: Box<Statement>,
            }
            pub struct Name(#[adze::leaf(text = "x")] ());
            pub struct Value { name: Name }
            "##,
        );
        assert!(found.is_empty(), "{found:?}");
    }
}
