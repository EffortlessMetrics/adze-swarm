//! Name the rules and tokens behind each conflict in a parse table.

use adze_glr_core::{Action, ParseTable, StateId, conflict_inspection::effective_actions};
use adze_ir::{Grammar, PrecedenceKind, Rule, RuleId, Symbol, SymbolId, TokenPattern};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

/// Rules that the next token cannot tell apart.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GrammarConflict {
    /// Rules that can end before one of the tokens
    pub ending: Vec<String>,
    /// Rules that can go on with one of the tokens
    pub continuing: Vec<String>,
    /// Tokens at which the choice arises, as written in the grammar
    pub tokens: Vec<String>,
    /// Number of parse table cells with this choice
    pub cells: usize,
}

impl fmt::Display for GrammarConflict {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        const SHOWN: usize = 4;
        let list = |rules: &[String]| rules.join(" or ");
        if self.ending == self.continuing {
            write!(out, "{} can end or go on", list(&self.ending))?;
        } else {
            write!(out, "{} can end", list(&self.ending))?;
            if !self.continuing.is_empty() {
                write!(out, ", or {} can go on", list(&self.continuing))?;
            }
        }
        write!(out, ", at")?;
        for token in self.tokens.iter().take(SHOWN) {
            write!(out, " {token}")?;
        }
        match self.tokens.len().saturating_sub(SHOWN) {
            0 => Ok(()),
            more => write!(out, " and {more} more"),
        }
    }
}

/// One conflicted cell, with the rules that take part in it.
pub(super) struct Clash {
    pub(super) state: usize,
    pub(super) column: usize,
    /// `None` at the end of the input.
    token: Option<SymbolId>,
    ending: BTreeSet<RuleId>,
    continuing: BTreeSet<RuleId>,
}

pub(super) fn find(grammar: &Grammar, table: &ParseTable) -> Vec<Clash> {
    let end = table.symbol_to_index.get(&table.eof_symbol).copied();
    let mut kernels = None;
    let mut found = Vec::new();
    for (state, row) in table.action_table.iter().enumerate() {
        for (column, cell) in row.iter().enumerate() {
            let actions = effective_actions(cell);
            let (true, Some(&token)) = (actions.len() > 1, table.index_to_symbol.get(column))
            else {
                continue;
            };
            let ending = actions
                .iter()
                .filter_map(|action| match action {
                    Action::Reduce(rule) => Some(*rule),
                    _ => None,
                })
                .collect();
            let mut continuing = BTreeSet::new();
            if actions
                .iter()
                .any(|action| matches!(action, Action::Shift(_)))
            {
                let kernels = kernels.get_or_insert_with(|| Kernels::new(grammar, table));
                continuing = kernels.continuing(state, token);
            }
            found.push(Clash {
                state,
                column,
                token: (Some(column) != end).then_some(token),
                ending,
                continuing,
            });
        }
    }
    found
}

/// Combine cells that offer the same rules, keeping table order.
pub(super) fn describe<'a>(
    grammar: &Grammar,
    clashes: impl IntoIterator<Item = &'a Clash>,
) -> Vec<GrammarConflict> {
    let rules: BTreeMap<RuleId, &Rule> = grammar.all_rules_with_ids().collect();
    // One rule can take part in many clashes. Spell it out once.
    let mut texts: BTreeMap<RuleId, String> = BTreeMap::new();
    let mut names = |ids: &BTreeSet<RuleId>| -> Vec<String> {
        let mut names = BTreeSet::new();
        for id in ids {
            if let Some(rule) = rules.get(id) {
                let text = texts.entry(*id);
                names.insert(text.or_insert_with(|| rule_text(grammar, rule)).clone());
            }
        }
        names.into_iter().collect()
    };
    // Keep the order in which the table first shows each choice.
    let mut found: BTreeMap<_, (usize, GrammarConflict)> = BTreeMap::new();
    for clash in clashes {
        let key = (names(&clash.ending), names(&clash.continuing));
        let position = found.len();
        let (_, conflict) = found.entry(key).or_insert_with_key(|(ending, continuing)| {
            let conflict = GrammarConflict {
                ending: ending.clone(),
                continuing: continuing.clone(),
                tokens: Vec::new(),
                cells: 0,
            };
            (position, conflict)
        });
        conflict.cells += 1;
        let token = clash.token.map_or_else(
            || "end of input".to_owned(),
            |token| token_text(grammar, token),
        );
        if !conflict.tokens.contains(&token) {
            conflict.tokens.push(token);
        }
    }
    let mut found: Vec<_> = found.into_values().collect();
    found.sort_by_key(|(position, _)| *position);
    found.into_iter().map(|(_, conflict)| conflict).collect()
}

/// Describe conflicts that a parser without GLR settles by guessing.
///
/// `covered` holds the cells that another warning explains. A tie between
/// rules that all have a static level is left out, because plain `prec`
/// leaves that open on purpose.
pub(super) fn warning(
    grammar: &Grammar,
    clashes: &[Clash],
    covered: &BTreeSet<(usize, usize)>,
) -> Option<String> {
    let ranked: BTreeSet<RuleId> = grammar
        .all_rules_with_ids()
        .filter(|(_, rule)| matches!(rule.precedence, Some(PrecedenceKind::Static(_))))
        .map(|(id, _)| id)
        .collect();
    let open = clashes.iter().filter(|clash| {
        !covered.contains(&(clash.state, clash.column))
            && !clash
                .ending
                .union(&clash.continuing)
                .all(|rule| ranked.contains(rule))
    });
    let conflicts = describe(grammar, open);
    let first = conflicts.first()?;
    let more = match conflicts.len() - 1 {
        0 => String::new(),
        1 => " 1 more conflict is not shown.".to_owned(),
        count => format!(" {count} more conflicts are not shown."),
    };
    Some(format!(
        "grammar '{}' has a conflict: {first}. Without the `glr` feature the parser follows only one of these and can reject valid input.{more} Run `adze stats` on this file to list every conflict. Rewrite the rules so that the next token decides, or enable `glr` on the adze dependency.",
        grammar.name,
    ))
}

/// Name a rule the way its author wrote it.
///
/// Expansion adds hidden rules for `Option` and `Vec` fields. Those are shown
/// as `Item?` and `Item+` inside the rule that has the field.
fn rule_text(grammar: &Grammar, rule: &Rule) -> String {
    let name = symbol_name(grammar, rule.lhs);
    let alternatives = grammar.rules.get(&rule.lhs).map_or(0, Vec::len);
    if is_hidden(name) {
        let empty = rule.rhs.iter().all(|symbol| *symbol == Symbol::Epsilon);
        let text = if empty || alternatives == 1 || list_item(grammar, rule.lhs).is_some() {
            symbol_text(grammar, &Symbol::NonTerminal(rule.lhs), DEPTH)
        } else {
            sequence_text(grammar, &rule.rhs, DEPTH)
        };
        let empty = if empty { "empty " } else { "" };
        return match visible_owner(grammar, rule.lhs) {
            Some(owner) => format!("{empty}`{text}` in `{}`", symbol_name(grammar, owner)),
            None => format!("{empty}`{text}`"),
        };
    }
    if alternatives == 1 {
        return format!("`{name}`");
    }
    match rule.rhs.as_slice() {
        [] | [Symbol::Epsilon] => format!("empty `{name}`"),
        rhs => format!("`{name}: {}`", sequence_text(grammar, rhs, DEPTH)),
    }
}

/// How many hidden rules may be spelled out inside each other.
const DEPTH: usize = 2;
/// How many symbols of a sequence and alternatives of a hidden rule to show.
const SHOWN: usize = 8;

fn is_hidden(name: &str) -> bool {
    name.starts_with('_') || name.ends_with("_vec_contents")
}

/// The first visible rule that uses the hidden rule `symbol`.
fn visible_owner(grammar: &Grammar, symbol: SymbolId) -> Option<SymbolId> {
    let mut seen = BTreeSet::from([symbol]);
    let mut pending = VecDeque::from([symbol]);
    while let Some(symbol) = pending.pop_front() {
        let part = Symbol::NonTerminal(symbol);
        for rule in grammar.all_rules().filter(|rule| rule.rhs.contains(&part)) {
            if !is_hidden(symbol_name(grammar, rule.lhs)) {
                return Some(rule.lhs);
            }
            if seen.insert(rule.lhs) {
                pending.push_back(rule.lhs);
            }
        }
    }
    None
}

/// The repeated symbol of a hidden list rule without a separator.
fn list_item(grammar: &Grammar, list: SymbolId) -> Option<&Symbol> {
    let [first, more] = grammar.rules.get(&list)?.as_slice() else {
        return None;
    };
    let ([item], [again, next]) = (first.rhs.as_slice(), more.rhs.as_slice()) else {
        return None;
    };
    (*again == Symbol::NonTerminal(list) && item == next).then_some(item)
}

fn sequence_text(grammar: &Grammar, symbols: &[Symbol], depth: usize) -> String {
    let mut parts: Vec<_> = symbols
        .iter()
        .take(SHOWN)
        .map(|symbol| symbol_text(grammar, symbol, depth))
        .collect();
    if symbols.len() > SHOWN {
        parts.push("...".to_owned());
    }
    parts.join(" ")
}

fn symbol_text(grammar: &Grammar, symbol: &Symbol, depth: usize) -> String {
    let id = match symbol {
        Symbol::NonTerminal(id) => *id,
        Symbol::Terminal(id) | Symbol::External(id) => {
            return match grammar.tokens.get(id).map(|token| &token.pattern) {
                Some(TokenPattern::String(text)) => format!("{text:?}"),
                Some(TokenPattern::Regex(pattern)) => format!("/{pattern}/"),
                None => external_name(grammar, *id).to_owned(),
            };
        }
        _ => return "...".to_owned(),
    };
    let name = symbol_name(grammar, id);
    if !is_hidden(name) {
        return name.to_owned();
    }
    let Some(depth) = depth.checked_sub(1) else {
        return "...".to_owned();
    };
    if let Some(item) = list_item(grammar, id) {
        return format!("{}+", symbol_text(grammar, item, depth));
    }
    let rules = grammar
        .rules
        .get(&id)
        .map_or_else(Default::default, Vec::as_slice);
    let mut parts = Vec::new();
    let empty = |rule: &Rule| rule.rhs.iter().all(|symbol| *symbol == Symbol::Epsilon);
    for rule in rules.iter().filter(|rule| !empty(rule)) {
        if parts.len() == SHOWN {
            parts.push("...".to_owned());
            break;
        }
        parts.push(sequence_text(grammar, &rule.rhs, depth));
    }
    let optional = if rules.iter().any(empty) { "?" } else { "" };
    match parts.as_slice() {
        [] => name.to_owned(),
        [part] if optional.is_empty() || !part.contains(' ') => format!("{part}{optional}"),
        parts => format!("({}){optional}", parts.join(" | ")),
    }
}

fn external_name(grammar: &Grammar, id: SymbolId) -> &str {
    let mut externals = grammar.externals.iter();
    externals
        .find(|external| external.symbol_id == id)
        .map_or_else(|| symbol_name(grammar, id), |external| &external.name)
}

pub(super) fn symbol_name(grammar: &Grammar, id: SymbolId) -> &str {
    grammar.rule_names.get(&id).map_or("?", String::as_str)
}

pub(super) fn token_text(grammar: &Grammar, id: SymbolId) -> String {
    match grammar.tokens.get(&id).map(|token| &token.pattern) {
        Some(TokenPattern::String(text)) => format!("`{text}`"),
        Some(TokenPattern::Regex(pattern)) => format!("`/{pattern}/`"),
        None => format!("`{}`", external_name(grammar, id)),
    }
}

/// The rules in progress in each state.
///
/// A parse table does not keep its item sets. Every path into a state reads
/// the same symbols of the same rules, so one path is enough to restore them.
struct Kernels<'a> {
    rules: BTreeMap<RuleId, &'a Rule>,
    by_symbol: BTreeMap<SymbolId, Vec<RuleId>>,
    states: Vec<BTreeSet<(RuleId, usize)>>,
}

impl<'a> Kernels<'a> {
    fn new(grammar: &'a Grammar, table: &ParseTable) -> Self {
        let rules: BTreeMap<RuleId, &Rule> = grammar.all_rules_with_ids().collect();
        let mut by_symbol: BTreeMap<SymbolId, Vec<RuleId>> = BTreeMap::new();
        for (id, rule) in &rules {
            by_symbol.entry(rule.lhs).or_default().push(*id);
        }
        let mut states = vec![BTreeSet::new(); table.action_table.len()];
        let initial = usize::from(table.initial_state.0);
        if let Some(kernel) = states.get_mut(initial) {
            let start = by_symbol.get(&table.start_symbol).into_iter().flatten();
            kernel.extend(start.map(|&rule| (rule, 0)));
        }
        let mut pending = VecDeque::from([initial]);
        while let Some(state) = pending.pop_front() {
            let Some(kernel) = states.get(state) else {
                continue;
            };
            let mut advanced: BTreeMap<&Symbol, BTreeSet<(RuleId, usize)>> = BTreeMap::new();
            let mut opened = BTreeSet::new();
            let mut items: Vec<_> = kernel.iter().copied().collect();
            while let Some((id, dot)) = items.pop() {
                let Some(next) = rules.get(&id).and_then(|rule| rule.rhs.get(dot)) else {
                    continue;
                };
                advanced.entry(next).or_default().insert((id, dot + 1));
                if let Symbol::NonTerminal(symbol) = next
                    && opened.insert(*symbol)
                {
                    let starts = by_symbol.get(symbol).into_iter().flatten();
                    items.extend(starts.map(|&rule| (rule, 0)));
                }
            }
            for (symbol, kernel) in advanced {
                for target in targets(table, state, symbol) {
                    if let Some(slot) = states.get_mut(usize::from(target.0))
                        && slot.is_empty()
                    {
                        slot.clone_from(&kernel);
                        pending.push_back(usize::from(target.0));
                    }
                }
            }
        }
        Self {
            rules,
            by_symbol,
            states,
        }
    }

    /// Rules in progress in `state` that shift `token` next.
    fn continuing(&self, state: usize, token: SymbolId) -> BTreeSet<RuleId> {
        let mut found = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = self.states.get(state).into_iter().flatten().collect();
        let mut opened: Vec<(RuleId, usize)> = Vec::new();
        loop {
            let next = pending.pop().copied().or_else(|| opened.pop());
            let Some((id, dot)) = next else { return found };
            let Some(rule) = self.rules.get(&id) else {
                continue;
            };
            let Some(symbol) = rule.rhs.get(dot) else {
                continue;
            };
            if !seen.insert((id, dot)) || !self.shifts(symbol, token) {
                continue;
            }
            // Before the first token only the start rule is in progress. If
            // it stands for another rule, the choice is between that rule's
            // alternatives.
            match (dot, rule.rhs.as_slice()) {
                (0, [Symbol::NonTerminal(target)]) => {
                    let rules = self.by_symbol.get(target).into_iter().flatten();
                    opened.extend(rules.map(|&rule| (rule, 0)));
                }
                _ => {
                    found.insert(id);
                }
            }
        }
    }

    /// Whether `token` can be shifted at the start of `symbol`. An empty rule
    /// in front of the token must be reduced first, so it doesn't count.
    fn shifts(&self, symbol: &Symbol, token: SymbolId) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![symbol];
        while let Some(symbol) = pending.pop() {
            match symbol {
                Symbol::Terminal(id) | Symbol::External(id) if *id == token => return true,
                Symbol::NonTerminal(id) if seen.insert(*id) => {
                    let rules = self.by_symbol.get(id).into_iter().flatten();
                    let rules = rules.filter_map(|rule| self.rules.get(rule));
                    pending.extend(rules.filter_map(|rule| rule.rhs.first()));
                }
                _ => {}
            }
        }
        false
    }
}

fn targets(table: &ParseTable, state: usize, symbol: &Symbol) -> Vec<StateId> {
    let Ok(state) = u16::try_from(state).map(StateId) else {
        return Vec::new();
    };
    match symbol {
        Symbol::NonTerminal(id) => table.goto(state, *id).into_iter().collect(),
        Symbol::Terminal(id) | Symbol::External(id) => effective_actions(table.actions(state, *id))
            .into_iter()
            .filter_map(|action| match action {
                Action::Shift(target) => Some(target),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use crate::pure_rust_builder::{
        BuildOptions, BuildWarning, ScannerBuild, build_crate_grammars,
    };
    use std::path::Path;

    /// The conflicts of a grammar as text, and its conflict warning.
    fn conflicts(items: &str) -> (Vec<String>, Option<String>) {
        let source = format!("#[adze::grammar(\"g\")] mod grammar {{ {items} }}");
        let file = syn::parse_file(&source).unwrap();
        let out = tempfile::tempdir().unwrap();
        let options = BuildOptions {
            out_dir: out.path().to_string_lossy().into_owned(),
            emit_artifacts: false,
            compress_tables: true,
        };
        let mut found = None;
        let results = build_crate_grammars(
            Path::new("lib.rs"),
            &file,
            None,
            options,
            ScannerBuild::Scanner,
            |warning| {
                if let BuildWarning::Conflict(text) = warning {
                    assert!(found.replace(text.to_owned()).is_none());
                }
            },
        )
        .unwrap();
        let stats = &results[0].build_stats;
        let cells: usize = stats.conflicts.iter().map(|conflict| conflict.cells).sum();
        assert_eq!(cells, stats.conflict_cells);
        let list = stats.conflicts.iter().map(ToString::to_string).collect();
        (list, found)
    }

    // `_e` has one alternative per operator, and each one uses `_e` twice.
    #[test]
    fn a_hidden_rule_with_many_alternatives_is_cut_short() {
        use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
        let expression = SymbolId(1000);
        let mut grammar = Grammar::new("operators".into());
        grammar.rule_names.insert(expression, "_e".into());
        for id in 0..200 {
            let token = Token {
                name: format!("o{id}"),
                pattern: TokenPattern::String(format!("o{id}")),
                fragile: false,
            };
            grammar.tokens.insert(SymbolId(id), token);
            let operand = Symbol::NonTerminal(expression);
            grammar.add_rule(Rule {
                lhs: expression,
                rhs: vec![operand.clone(), Symbol::Terminal(SymbolId(id)), operand],
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: ProductionId(id),
            });
        }
        let last = grammar.rules[&expression].last().unwrap();
        let text = super::rule_text(&grammar, last);
        assert!(text.contains(r#"| ... "o7" ... | ...)"#), "{text}");
        assert!(text.contains(r#") "o199" ("#), "{text}");
        assert!(!text.contains(r#""o8""#), "{text}");
        assert!(text.len() < 5_000, "{} bytes", text.len());
    }

    #[test]
    fn names_rules_that_end_at_the_same_token() {
        let (list, warning) = conflicts(
            r#"
            #[adze::language]
            pub struct Program { statements: Vec<Statement> }
            pub enum Statement {
                Local(#[adze::leaf(text = "local")] (), Name, #[adze::leaf(text = "=")] (), Expr),
                Call(Call),
            }
            pub enum Expr { Prefix(Box<Prefix>) }
            pub enum Prefix {
                Var(Name),
                Paren(#[adze::leaf(text = "(")] (), Box<Expr>, #[adze::leaf(text = ")")] ()),
                Call(Box<Call>),
            }
            pub struct Call {
                callee: Box<Prefix>,
                #[adze::leaf(text = "(")]
                open: (),
                #[adze::leaf(text = ")")]
                close: (),
            }
            pub struct Name(#[adze::leaf(pattern = "[a-z]+")] String);
            "#,
        );
        assert_eq!(
            list,
            [
                "`Prefix_Call` or `Statement_Call` can end, at `(`",
                "`Expr_Prefix` can end, or `Call` can go on, at `(`",
            ]
        );
        let warning = warning.unwrap();
        assert!(warning.contains(&list[0]), "{warning}");
        assert!(warning.contains("1 more conflict is not shown"));
    }

    #[test]
    fn names_the_alternative_that_takes_the_first_token() {
        let (list, _) = conflicts(
            r#"
            #[adze::language]
            pub struct Root(Choice);
            pub enum Choice {
                // Another length, so that both variants stay inline.
                Marked(Option<Mark>, End),
                Triple(End, End, End),
            }
            pub struct Mark(#[adze::leaf(text = "+")] ());
            pub struct End(#[adze::leaf(text = ";")] ());
            "#,
        );
        assert_eq!(
            list,
            [
                "empty `\"+\"?` in `Choice` can end, or `Choice: \";\" \";\" \";\"` can go on, at `;`"
            ]
        );
    }

    #[test]
    fn grouping_warning_leaves_an_unrelated_rule_to_the_conflict_warning() {
        let (list, warning) = conflicts(
            r#"
            #[adze::language]
            pub enum Root {
                Value(Expr),
                Marked(Other, Minus, #[adze::leaf(text = "!")] ()),
            }
            pub enum Expr { Sub(Box<Expr>, Minus, Box<Expr>), Name(Name) }
            pub struct Other(Expr, Minus, Expr);
            pub struct Minus(#[adze::leaf(text = "-")] ());
            pub struct Name(#[adze::leaf(pattern = "[a-z]+")] String);
            "#,
        );
        let warning = warning.unwrap_or_else(|| panic!("no warning for {list:?}"));
        assert!(warning.contains("`Other`"), "{warning}");
    }

    #[test]
    fn end_of_input_need_not_be_symbol_zero() {
        use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
        use adze_ir::{SymbolId, builder::GrammarBuilder};
        // s -> x | y, x -> t, y -> t. Both rules can end after `t`.
        let mut grammar = GrammarBuilder::new("zero")
            .token("t", "t")
            .rule("s", vec!["x"])
            .rule("s", vec!["y"])
            .rule("x", vec!["t"])
            .rule("y", vec!["t"])
            .start("s")
            .build();
        let (&old, _) = grammar.tokens.first().unwrap();
        let zero = SymbolId(0);
        let token = grammar.tokens.shift_remove(&old).unwrap();
        grammar.tokens.insert(zero, token);
        grammar.rule_names.shift_remove(&old);
        for rule in grammar.rules.values_mut().flatten() {
            for symbol in &mut rule.rhs {
                if *symbol == adze_ir::Symbol::Terminal(old) {
                    *symbol = adze_ir::Symbol::Terminal(zero);
                }
            }
        }
        let sets = FirstFollowSets::compute(&grammar).unwrap();
        let table = build_lr1_automaton(&grammar, &sets).unwrap();
        assert_ne!(table.eof_symbol, zero);
        let found = super::describe(&grammar, &super::find(&grammar, &table));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].tokens, ["end of input"]);
    }

    #[test]
    fn shows_optional_and_repeated_fields_as_written() {
        let (list, warning) = conflicts(
            r#"
            #[adze::language]
            pub struct Table {
                first: Name,
                rest: Vec<Next>,
                trailing: Option<Separator>,
                #[adze::leaf(text = "}")]
                close: (),
            }
            pub struct Next { separator: Separator, name: Name }
            pub struct Separator(#[adze::leaf(text = ",")] ());
            pub struct Name(#[adze::leaf(pattern = "[a-z]+")] String);
            "#,
        );
        assert_eq!(
            list,
            [
                "empty `Next+?` in `Table` can end, or `Table` can go on, at `,`",
                "`Next+` in `Table` can end or go on, at `,`",
            ]
        );
        assert!(warning.is_some());
    }

    fn binary(level: &str) -> (Vec<String>, Option<String>) {
        conflicts(&format!(
            r##"
            #[adze::language]
            pub enum Expr {{
                Number(#[adze::leaf(pattern = "[0-9]+")] String),
                {level}
                Sub(Box<Expr>, #[adze::leaf(text = "-")] (), Box<Expr>),
            }}
            "##
        ))
    }

    #[test]
    fn grouping_and_ranked_ties_are_listed_without_a_conflict_warning() {
        // The grouping warning already covers this case.
        let open = "`Expr: Expr \"-\" Expr` can end or go on, at `-`";
        assert_eq!(binary(""), (vec![open.to_owned()], None));
        // A variant with a level becomes a rule of its own.
        let tie = "`Expr_Sub` can end or go on, at `-`";
        assert_eq!(binary("#[adze::prec(1)]"), (vec![tie.to_owned()], None));
        assert_eq!(binary("#[adze::prec_left(1)]"), (Vec::new(), None));
    }
}
