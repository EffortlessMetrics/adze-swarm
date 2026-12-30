//! Compare the table builder and GLR driver with independent references.
//!
//! The first reference decides membership and enumerates derivations directly
//! from the grammar's rules, as a least fixpoint over input spans. It never
//! reads FIRST/FOLLOW sets, LR items or tables, and it interprets optional,
//! repeated, choice and sequence symbols without normalizing them. The second
//! is a precedence-climbing parser for operator expressions.
//!
//! Seeds are fixed, so a failure message is a complete reproduction. The
//! driver may refuse an input explicitly at its stack or reduction-cycle
//! limit. Those inputs are counted as inconclusive, never as agreement.

use adze_glr_core::{
    Driver, FirstFollowSets, Forest, ForestView, Level, LexicalInterference, ParseTable,
    ProductionPrecedence, StepPrecedences, build_lr1_automaton, build_lr1_automaton_with_steps,
};
use adze_ir::{
    Associativity, Grammar, PrecedenceKind, ProductionId, Rule, Symbol, SymbolId, Token,
    TokenPattern,
};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::iter;

const START: SymbolId = SymbolId(10);
const TERMINALS: u16 = 3;
const MAX_INPUT: usize = 4;
/// Skip exact tree comparison beyond this many derivations.
const MAX_TREES: usize = 300;

/// SplitMix64. Local, so the seed set never changes with a dependency.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % n as u64) as usize
    }

    fn id(&mut self, first: u16, count: u16) -> SymbolId {
        SymbolId(first + self.below(usize::from(count)) as u16)
    }
}

fn add_token(grammar: &mut Grammar, id: u16) {
    let name = format!("t{id}");
    grammar.tokens.insert(
        SymbolId(id),
        Token {
            pattern: TokenPattern::String(name.clone()),
            name,
            fragile: false,
        },
    );
}

fn rule(lhs: SymbolId, rhs: Vec<Symbol>, id: usize) -> Rule {
    Rule {
        lhs,
        rhs,
        precedence: None,
        associativity: None,
        fields: vec![],
        production_id: ProductionId(id as u16),
    }
}

fn table(grammar: &mut Grammar) -> ParseTable {
    let sets = FirstFollowSets::compute_normalized(grammar).expect("FIRST/FOLLOW");
    build_lr1_automaton(grammar, &sets).expect("LR(1) table")
}

/// The table that an imported grammar gets, with merged states.
fn merged_table(
    grammar: &mut Grammar,
    steps: &StepPrecedences,
    interference: &LexicalInterference,
) -> ParseTable {
    let sets = FirstFollowSets::compute_normalized(grammar).expect("FIRST/FOLLOW");
    build_lr1_automaton_with_steps(grammar, &sets, steps, interference).expect("merged table")
}

fn unranked_merged_table(grammar: &mut Grammar) -> ParseTable {
    merged_table(grammar, &StepPrecedences::default(), &BTreeSet::new())
}

fn parse(table: &ParseTable, input: &[u16]) -> Result<Forest, String> {
    let tokens = input
        .iter()
        .enumerate()
        .map(|(at, kind)| (u32::from(*kind), at as u32, at as u32 + 1));
    Driver::new(table)
        .parse_tokens(tokens)
        .map_err(|error| error.to_string())
}

/// What a tree calls a node: its rule, or its symbol. The children still tell
/// the rule, which a table with joined alternatives does not always name.
type Name = fn(symbol: u32, rule: usize) -> usize;
const BY_RULE: Name = |_, rule| rule;
const BY_SYMBOL: Name = |symbol, _| symbol as usize;

/// Every tree below a node as `(name child child ...)`, with terminals as
/// bare symbol IDs. A derivation that needed error recovery gives none.
fn trees(forest: &Forest, view: &dyn ForestView, id: u32, name: Name) -> Vec<String> {
    let meta = view.error_meta(id);
    if meta.missing || meta.is_error {
        return Vec::new();
    }
    let kind = view.kind(id);
    let Some(rule) = forest.reduction_rule(id) else {
        return vec![kind.to_string()];
    };
    let later = forest.later_derivations(id);
    iter::once((view.best_children(id), rule))
        .chain(later.iter().map(|(children, rule)| (&children[..], *rule)))
        .flat_map(|(children, rule)| {
            let start = vec![format!("({}", name(kind, usize::from(rule.0)))];
            let texts = children.iter().fold(start, |prefixes, child| {
                let below = trees(forest, view, *child, name);
                prefixes
                    .iter()
                    .flat_map(|prefix| below.iter().map(move |tree| format!("{prefix} {tree}")))
                    .collect()
            });
            texts.into_iter().map(|text| text + ")")
        })
        .collect()
}

/// Trees that consume the input as written, without error recovery.
fn clean_trees(forest: &Forest, name: Name) -> Vec<String> {
    let view = forest.view();
    view.roots()
        .iter()
        .flat_map(|root| trees(forest, view, *root, name))
        .collect()
}

// ---------------------------------------------------------------------------
// Random context-free grammars
// ---------------------------------------------------------------------------

fn random_symbol(rng: &mut Rng, nonterminals: u16, depth: usize) -> Symbol {
    let choices = if depth == 0 { 8 } else { 13 };
    let kind = rng.below(choices);
    let mut nested = || random_symbol(rng, nonterminals, depth - 1);
    match kind {
        8 => Symbol::Optional(Box::new(nested())),
        9 => Symbol::Repeat(Box::new(nested())),
        10 => Symbol::RepeatOne(Box::new(nested())),
        11 => Symbol::Choice(vec![nested(), nested()]),
        12 => Symbol::Sequence(vec![nested(), nested()]),
        5..=7 => Symbol::NonTerminal(rng.id(START.0, nonterminals)),
        _ => Symbol::Terminal(rng.id(1, TERMINALS)),
    }
}

fn random_grammar(seed: u64, symbol_depth: usize) -> Grammar {
    let mut rng = Rng(seed);
    let mut grammar = Grammar::new("random".into());
    (1..=TERMINALS).for_each(|id| add_token(&mut grammar, id));
    let nonterminals = 1 + rng.below(3) as u16;
    let mut next_rule = 0;
    for lhs in (START.0..START.0 + nonterminals).map(SymbolId) {
        grammar.rule_names.insert(lhs, format!("n{}", lhs.0));
        let mut alternatives: Vec<Vec<Symbol>> = Vec::new();
        for _ in 0..1 + rng.below(3) {
            let length = [0, 1, 1, 2, 2, 3, 3][rng.below(7)];
            let mut rhs: Vec<_> = (0..length)
                .map(|_| random_symbol(&mut rng, nonterminals, symbol_depth))
                .collect();
            if rhs.is_empty() {
                rhs.push(Symbol::Epsilon);
            }
            if !alternatives.contains(&rhs) {
                alternatives.push(rhs.clone());
                grammar.add_rule(rule(lhs, rhs, next_rule));
                next_rule += 1;
            }
        }
    }
    grammar.start_symbol = Some(START);
    grammar
}

/// For each nonterminal and start position, a bit set of end positions.
struct Chart<'a> {
    input: &'a [u16],
    ends: HashMap<(SymbolId, usize), u32>,
}

impl<'a> Chart<'a> {
    fn new(grammar: &Grammar, input: &'a [u16]) -> Self {
        let mut chart = Self {
            input,
            ends: HashMap::new(),
        };
        loop {
            let mut changed = false;
            for rule in grammar.all_rules() {
                for start in 0..=input.len() {
                    let found = chart.sequence(&rule.rhs, 1 << start);
                    let known = chart.ends.entry((rule.lhs, start)).or_default();
                    changed |= *known | found != *known;
                    *known |= found;
                }
            }
            if !changed {
                return chart;
            }
        }
    }

    fn nonterminal(&self, symbol: SymbolId, start: usize) -> u32 {
        self.ends.get(&(symbol, start)).copied().unwrap_or(0)
    }

    fn derives(&self, symbol: SymbolId, start: usize, end: usize) -> bool {
        self.nonterminal(symbol, start) >> end & 1 == 1
    }

    fn accepts(&self) -> bool {
        self.derives(START, 0, self.input.len())
    }

    fn sequence(&self, symbols: &[Symbol], from: u32) -> u32 {
        symbols
            .iter()
            .fold(from, |from, symbol| self.symbol(symbol, from))
    }

    fn symbol(&self, symbol: &Symbol, from: u32) -> u32 {
        let starts = (0..=self.input.len()).filter(|start| from >> start & 1 == 1);
        match symbol {
            Symbol::Terminal(id) | Symbol::External(id) => starts
                .filter(|start| self.input.get(*start) == Some(&id.0))
                .fold(0, |ends, start| ends | 1 << (start + 1)),
            Symbol::NonTerminal(id) => {
                starts.fold(0, |ends, start| ends | self.nonterminal(*id, start))
            }
            Symbol::Epsilon => from,
            Symbol::Optional(inner) => from | self.symbol(inner, from),
            Symbol::Repeat(inner) => self.repeat(inner, from),
            Symbol::RepeatOne(inner) => self.repeat(inner, self.symbol(inner, from)),
            Symbol::Choice(arms) => arms
                .iter()
                .fold(0, |ends, arm| ends | self.symbol(arm, from)),
            Symbol::Sequence(parts) => self.sequence(parts, from),
        }
    }

    fn repeat(&self, inner: &Symbol, mut ends: u32) -> u32 {
        loop {
            let next = ends | self.symbol(inner, ends);
            if next == ends {
                return ends;
            }
            ends = next;
        }
    }
}

/// Every derivation of a span in a normalized grammar. `None` means there
/// are infinitely many, or more than [`MAX_TREES`].
struct Derivations<'a> {
    rules: Vec<&'a Rule>,
    chart: &'a Chart<'a>,
    active: Vec<(SymbolId, usize, usize)>,
    name: Name,
}

impl Derivations<'_> {
    fn nonterminal(&mut self, symbol: SymbolId, start: usize, end: usize) -> Option<Vec<String>> {
        if !self.chart.derives(symbol, start, end) {
            return Some(Vec::new());
        }
        if self.active.contains(&(symbol, start, end)) {
            return None;
        }
        self.active.push((symbol, start, end));
        let (name, mut trees) = (self.name, Vec::new());
        for id in 0..self.rules.len() {
            let rule = self.rules[id];
            if rule.lhs == symbol {
                let bodies = self.sequence(&rule.rhs, start, end)?;
                trees.extend(
                    bodies
                        .into_iter()
                        .map(|body| format!("({}{body})", name(symbol.0.into(), id))),
                );
            }
        }
        self.active.pop();
        (trees.len() <= MAX_TREES).then_some(trees)
    }

    fn sequence(&mut self, symbols: &[Symbol], start: usize, end: usize) -> Option<Vec<String>> {
        // A split that cannot complete must not be mistaken for a cycle.
        if self.chart.sequence(symbols, 1 << start) >> end & 1 == 0 {
            return Some(Vec::new());
        }
        let Some((head, tail)) = symbols.split_first() else {
            return Some(vec![String::new()]);
        };
        match head {
            Symbol::Epsilon => self.sequence(tail, start, end),
            Symbol::Terminal(id) => Some(
                self.sequence(tail, start + 1, end)?
                    .into_iter()
                    .map(|rest| format!(" {}{rest}", id.0))
                    .collect(),
            ),
            Symbol::NonTerminal(id) => {
                let mut bodies = Vec::new();
                for middle in start..=end {
                    if !self.chart.derives(*id, start, middle) {
                        continue;
                    }
                    let rests = self.sequence(tail, middle, end)?;
                    if rests.is_empty() {
                        continue;
                    }
                    for tree in self.nonterminal(*id, start, middle)? {
                        bodies.extend(rests.iter().map(|rest| format!(" {tree}{rest}")));
                    }
                    if bodies.len() > MAX_TREES {
                        return None;
                    }
                }
                Some(bodies)
            }
            other => panic!("normalization left {other:?} in a rule"),
        }
    }
}

fn all_inputs() -> Vec<Vec<u16>> {
    let mut inputs = vec![Vec::new()];
    let mut from = 0;
    for _ in 0..MAX_INPUT {
        let to = inputs.len();
        for prefix in from..to {
            for terminal in 1..=TERMINALS {
                let mut input = inputs[prefix].clone();
                input.push(terminal);
                inputs.push(input);
            }
        }
        from = to;
    }
    inputs
}

#[derive(Default, Debug)]
struct Tally {
    rejected: usize,
    trees_compared: usize,
    unbounded: usize,
    refused_at_limit: usize,
}

fn compare_random_grammars(
    seeds: std::ops::Range<u64>,
    symbol_depth: usize,
    table: fn(&mut Grammar) -> ParseTable,
    name: Name,
) -> Tally {
    let inputs = all_inputs();
    let mut tally = Tally::default();
    for seed in seeds {
        let authored = random_grammar(seed, symbol_depth);
        let mut normalized = authored.clone();
        let table = table(&mut normalized);
        for input in &inputs {
            let case = || {
                format!(
                    "seed {seed}, input {input:?}, grammar {:#?}",
                    authored.rules
                )
            };
            let valid = Chart::new(&authored, input).accepts();
            let chart = Chart::new(&normalized, input);
            assert_eq!(chart.accepts(), valid, "normalization: {}", case());

            let forest = match parse(&table, input) {
                Ok(forest) => forest,
                Err(error) if error.contains("parse aborted") => {
                    tally.refused_at_limit += 1;
                    continue;
                }
                Err(error) => {
                    assert!(!valid, "refused a valid input with {error}: {}", case());
                    tally.rejected += 1;
                    continue;
                }
            };
            let trees = clean_trees(&forest, name);
            if !valid {
                assert!(
                    trees.is_empty(),
                    "accepted an invalid input as {trees:?}: {}",
                    case()
                );
                tally.rejected += 1;
                continue;
            }
            for root in forest.view().roots() {
                let span = forest.view().span(*root);
                assert_eq!((span.start, span.end as usize), (0, input.len()));
            }
            let found: BTreeSet<_> = trees.iter().cloned().collect();
            assert_eq!(found.len(), trees.len(), "repeated tree: {}", case());
            let mut derivations = Derivations {
                rules: normalized.all_rules().collect(),
                chart: &chart,
                active: Vec::new(),
                name,
            };
            let Some(expected) = derivations.nonterminal(START, 0, input.len()) else {
                assert!(!trees.is_empty(), "no tree: {}", case());
                tally.unbounded += 1;
                continue;
            };
            assert_eq!(found, expected.into_iter().collect(), "{}", case());
            tally.trees_compared += 1;
        }
    }
    tally
}

#[test]
fn random_primitive_grammars_match_the_reference() {
    let tally = compare_random_grammars(0..600, 0, table, BY_RULE);
    println!("{tally:?}");
    assert!(tally.trees_compared > 1_000, "{tally:?}");
    assert!(tally.rejected > 10_000, "{tally:?}");
}

#[test]
fn random_composite_grammars_match_the_reference() {
    let tally = compare_random_grammars(0..300, 2, table, BY_RULE);
    println!("{tally:?}");
    assert!(tally.trees_compared > 800, "{tally:?}");
    assert!(tally.rejected > 5_000, "{tally:?}");
}

#[test]
fn merged_primitive_grammars_match_the_reference() {
    let tally = compare_random_grammars(0..600, 0, unranked_merged_table, BY_SYMBOL);
    println!("{tally:?}");
    assert!(tally.trees_compared > 1_000, "{tally:?}");
    assert!(tally.rejected > 10_000, "{tally:?}");
}

#[test]
fn merged_composite_grammars_match_the_reference() {
    let tally = compare_random_grammars(0..300, 2, unranked_merged_table, BY_SYMBOL);
    println!("{tally:?}");
    assert!(tally.trees_compared > 800, "{tally:?}");
    assert!(tally.rejected > 5_000, "{tally:?}");
}

/// Levels, sides and scores for about half of the productions.
fn random_steps(rng: &mut Rng, grammar: &Grammar) -> StepPrecedences {
    let mut steps = StepPrecedences::default();
    for rule in grammar.all_rules() {
        if rng.below(2) == 0 {
            continue;
        }
        let side = [None, Some(Associativity::Left), Some(Associativity::Right)][rng.below(3)];
        let level = match rng.below(3) {
            0 => Level::Unranked,
            _ => Level::Number(rng.below(5) as i16 - 2),
        };
        let precedence = ProductionPrecedence {
            steps: vec![(level, side); rule.rhs.len()],
            dynamic: 0,
        };
        steps.productions.insert(rule.production_id, precedence);
    }
    steps
}

/// If any token can take text from any other, no state may gain a token. So
/// that table keeps apart what the usual one merges, and both must agree.
#[test]
fn merging_states_changes_no_tree_where_levels_settle_conflicts() {
    let inputs = all_inputs();
    let every_pair: LexicalInterference = (1..=TERMINALS)
        .flat_map(|a| (1..=TERMINALS).map(move |b| (SymbolId(a), SymbolId(b))))
        .collect();
    let (mut merged_states, mut trees_compared) = (0, 0);
    for seed in 0..600 {
        let mut grammar = random_grammar(seed, if seed % 2 == 0 { 0 } else { 2 });
        FirstFollowSets::compute_normalized(&mut grammar).expect("FIRST/FOLLOW");
        let steps = random_steps(&mut Rng(!seed), &grammar);
        let merged = merged_table(&mut grammar.clone(), &steps, &BTreeSet::new());
        let apart = merged_table(&mut grammar.clone(), &steps, &every_pair);
        merged_states += apart.state_count - merged.state_count;
        for input in &inputs {
            let trees = |table| match parse(table, input) {
                Err(error) if error.contains("parse aborted") => None,
                Err(_) => Some(BTreeSet::new()),
                Ok(forest) => Some(clean_trees(&forest, BY_SYMBOL).into_iter().collect()),
            };
            let (Some(expected), Some(found)) = (trees(&apart), trees(&merged)) else {
                continue;
            };
            assert_eq!(
                found, expected,
                "seed {seed}, input {input:?}, {steps:?}, {:#?}",
                grammar.rules
            );
            trees_compared += found.len();
        }
    }
    println!("{merged_states} states merged, {trees_compared} trees");
    assert!(merged_states > 100 && trees_compared > 1_000);
}

// ---------------------------------------------------------------------------
// Operator precedence and associativity
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fix {
    Infix,
    Prefix,
    Postfix,
}

#[derive(Clone, Copy, Debug)]
struct Operator {
    token: u16,
    fix: Fix,
    level: i16,
    assoc: Associativity,
    rule: usize,
}

/// Precedence climbing. `context` is the operator still waiting for its
/// right operand.
struct Climber<'a> {
    operators: &'a [Operator],
    input: &'a [u16],
    at: usize,
}

impl Climber<'_> {
    fn next_operator(&self, prefix: bool) -> Option<Operator> {
        let token = *self.input.get(self.at)?;
        self.operators
            .iter()
            .find(|op| op.token == token && (op.fix == Fix::Prefix) == prefix)
            .copied()
    }

    fn expression(&mut self, context: Option<Operator>) -> Option<String> {
        let mut left = if let Some(op) = self.next_operator(true) {
            self.at += 1;
            let operand = self.expression(Some(op))?;
            format!("({} {} {operand})", op.rule, op.token)
        } else if self.input.get(self.at) == Some(&1) {
            self.at += 1;
            format!("({} 1)", self.operators.len())
        } else {
            return None;
        };
        while let Some(op) = self.next_operator(false) {
            if let Some(waiting) = context {
                match op.level.cmp(&waiting.level) {
                    Ordering::Less => return Some(left),
                    Ordering::Equal if waiting.assoc == Associativity::Left => return Some(left),
                    _ => {}
                }
            }
            self.at += 1;
            left = if op.fix == Fix::Postfix {
                format!("({} {left} {})", op.rule, op.token)
            } else {
                let right = self.expression(Some(op))?;
                format!("({} {left} {} {right})", op.rule, op.token)
            };
        }
        Some(left)
    }
}

/// Two or three operator tokens over three levels. One token can be both
/// infix and prefix, like `-`, with a different level for each use.
fn random_operators(rng: &mut Rng) -> Vec<Operator> {
    let levels = [-5, 0, 7].map(|level| {
        let assoc = [Associativity::Left, Associativity::Right][rng.below(2)];
        (level, assoc)
    });
    let mut operators = Vec::new();
    for token in 2..4 + rng.below(2) as u16 {
        let uses: &[Fix] = match rng.below(5) {
            0 | 1 => &[Fix::Infix],
            2 => &[Fix::Infix, Fix::Prefix],
            3 => &[Fix::Prefix],
            _ => &[Fix::Postfix],
        };
        for fix in uses {
            let (level, assoc) = levels[rng.below(levels.len())];
            operators.push(Operator {
                token,
                fix: *fix,
                level,
                assoc,
                rule: operators.len(),
            });
        }
    }
    operators
}

fn operator_grammar(operators: &[Operator]) -> Grammar {
    let mut grammar = Grammar::new("operators".into());
    (1..=4).for_each(|id| add_token(&mut grammar, id));
    grammar.rule_names.insert(START, "expression".into());
    let operand = || Symbol::NonTerminal(START);
    for op in operators {
        let token = Symbol::Terminal(SymbolId(op.token));
        let rhs = match op.fix {
            Fix::Infix => vec![operand(), token, operand()],
            Fix::Prefix => vec![token, operand()],
            Fix::Postfix => vec![operand(), token],
        };
        grammar.add_rule(Rule {
            precedence: Some(PrecedenceKind::Static(op.level)),
            associativity: Some(op.assoc),
            ..rule(START, rhs, op.rule)
        });
    }
    let number = vec![Symbol::Terminal(SymbolId(1))];
    grammar.add_rule(rule(START, number, operators.len()));
    grammar.start_symbol = Some(START);
    grammar
}

/// Mostly well-formed, with an occasional replaced token.
fn random_expression(rng: &mut Rng, operators: &[Operator]) -> Vec<u16> {
    let length = 1 + rng.below(9);
    let mut input = Vec::new();
    let mut need_operand = true;
    while input.len() < length || (need_operand && input.len() < 12) {
        let mut choices: Vec<_> = operators
            .iter()
            .filter(|op| (op.fix == Fix::Prefix) == need_operand)
            .map(|op| (op.token, op.fix != Fix::Postfix))
            .collect();
        if need_operand {
            choices.push((1, false));
        }
        if choices.is_empty() {
            break;
        }
        let (token, next) = choices[rng.below(choices.len())];
        input.push(token);
        need_operand = next;
    }
    if rng.below(10) == 0 {
        let at = rng.below(input.len());
        input[at] = 1 + rng.below(4) as u16;
    }
    input
}

#[test]
fn operator_grouping_matches_precedence_climbing() {
    let mut valid = 0;
    let mut invalid = 0;
    for seed in 0..150 {
        let mut rng = Rng(seed);
        let operators = random_operators(&mut rng);
        let table = table(&mut operator_grammar(&operators));
        for _ in 0..100 {
            let input = random_expression(&mut rng, &operators);
            let mut climber = Climber {
                operators: &operators,
                input: &input,
                at: 0,
            };
            let expected: Vec<_> = climber
                .expression(None)
                .filter(|_| climber.at == input.len())
                .into_iter()
                .collect();
            let found = match parse(&table, &input) {
                Ok(forest) => clean_trees(&forest, BY_RULE),
                // These short expressions never need more than the limits. An
                // aborted parse is not evidence that the input is invalid.
                Err(error) if error.contains("parse aborted") => {
                    panic!("seed {seed}, input {input:?}, operators {operators:?}: {error}")
                }
                Err(_) => Vec::new(),
            };
            assert_eq!(
                found, expected,
                "seed {seed}, input {input:?}, operators {operators:?}"
            );
            if expected.is_empty() {
                invalid += 1;
            } else {
                valid += 1;
            }
        }
    }
    assert!(valid > 10_000 && invalid > 300, "{valid} {invalid}");
}
