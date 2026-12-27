//! GLR mode must parse the text it was given, choose between derivations the
//! way its strategy says, and return an error where it cannot.

use adze_glr_core::{Action, FirstFollowSets, ParseTable, StateId, SymbolId, build_lr1_automaton};
use adze_ir::{Grammar, ProductionId, Rule, Symbol, Token as IrToken, TokenPattern as IrPattern};
use adze_runtime::forest_converter::{ConversionError, DisambiguationStrategy, ForestConverter};
use adze_runtime::glr_engine::{GLRConfig, GLREngine, ParseForest};
use adze_runtime::language::SymbolMetadata;
use adze_runtime::tokenizer::{Matcher, TokenPattern, Tokenizer, TokenizerError, WhitespaceMode};
use adze_runtime::{Node, ParseErrorKind, Parser, Token};
use std::time::Duration;

fn table(
    name: &str,
    tokens: &[(u16, &str)],
    rules: &[(u16, &str, Vec<Vec<Symbol>>)],
) -> &'static ParseTable {
    let mut grammar = Grammar::new(name.to_string());
    for (id, text) in tokens {
        grammar.tokens.insert(
            SymbolId(*id),
            IrToken {
                name: (*text).to_string(),
                pattern: IrPattern::String((*text).to_string()),
                fragile: false,
            },
        );
    }
    let mut production = 0;
    for (lhs, name, alternatives) in rules {
        let lhs = SymbolId(*lhs);
        grammar.rule_names.insert(lhs, (*name).to_string());
        for rhs in alternatives {
            grammar.rules.entry(lhs).or_default().push(Rule {
                lhs,
                rhs: rhs.clone(),
                precedence: None,
                associativity: None,
                production_id: ProductionId(production),
                fields: vec![],
            });
            production += 1;
        }
    }
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    Box::leak(Box::new(build_lr1_automaton(&grammar, &sets).unwrap()))
}

fn t(id: u16) -> Symbol {
    Symbol::Terminal(SymbolId(id))
}

fn n(id: u16) -> Symbol {
    Symbol::NonTerminal(SymbolId(id))
}

fn literal(id: u16, text: &str) -> TokenPattern {
    TokenPattern {
        symbol_id: SymbolId(id),
        matcher: Matcher::Literal(text.to_string()),
        is_keyword: false,
    }
}

fn regex(id: u16, pattern: &str) -> TokenPattern {
    TokenPattern {
        symbol_id: SymbolId(id),
        matcher: Matcher::Regex(regex::Regex::new(pattern).unwrap()),
        is_keyword: false,
    }
}

fn parser(table: &'static ParseTable, patterns: Vec<TokenPattern>) -> Parser {
    let mut parser = Parser::new();
    parser.set_glr_table(table).unwrap();
    parser.set_token_patterns(patterns).unwrap();
    parser
}

/// `expr -> NUMBER | expr '-' expr` without precedence, so it is ambiguous.
fn ambiguous_table() -> &'static ParseTable {
    table(
        "ambiguous",
        &[(1, "NUMBER"), (2, "-")],
        &[(3, "expr", vec![vec![t(1)], vec![n(3), t(2), n(3)]])],
    )
}

fn subtraction_patterns() -> Vec<TokenPattern> {
    vec![regex(1, r"^\d+"), literal(2, "-")]
}

fn subtraction_forest(input: &str) -> ParseForest {
    let tokens = Tokenizer::new(subtraction_patterns(), WhitespaceMode::Skip)
        .scan(input.as_bytes())
        .unwrap();
    GLREngine::new(ambiguous_table(), GLRConfig::default())
        .parse(&tokens)
        .unwrap()
}

/// Write the tree with one pair of brackets for each subtraction.
fn grouping(node: Node<'_>, source: &str) -> String {
    match node.child_count() {
        0 => source[node.byte_range()].to_string(),
        1 => grouping(node.child(0).unwrap(), source),
        _ => format!(
            "({})",
            (0..node.child_count())
                .map(|i| grouping(node.child(i).unwrap(), source))
                .collect::<String>()
        ),
    }
}

fn convert(input: &str, strategy: DisambiguationStrategy) -> Result<String, ConversionError> {
    let tree =
        ForestConverter::new(strategy).to_tree(&subtraction_forest(input), input.as_bytes())?;
    Ok(grouping(tree.root_node(), input))
}

#[test]
fn test_prefer_shift_groups_to_the_right() {
    let shift = DisambiguationStrategy::PreferShift;
    assert_eq!(convert("1-2-3", shift).unwrap(), "(1-(2-3))");
    assert_eq!(convert("1-2-3-4-5", shift).unwrap(), "(1-(2-(3-(4-5))))");
}

#[test]
fn test_prefer_reduce_groups_to_the_left() {
    let reduce = DisambiguationStrategy::PreferReduce;
    assert_eq!(convert("1-2-3", reduce).unwrap(), "((1-2)-3)");
    assert_eq!(convert("1-2-3-4-5", reduce).unwrap(), "((((1-2)-3)-4)-5)");
}

#[test]
fn test_every_derivation_is_counted() {
    let reject = DisambiguationStrategy::RejectAmbiguity;
    // Catalan numbers: the ways to bracket two, three and four subtractions.
    for (input, expected) in [("1-2-3", 2), ("1-2-3-4", 5), ("1-2-3-4-5", 14)] {
        match convert(input, reject) {
            Err(ConversionError::AmbiguousForest { count }) => assert_eq!(count, expected),
            other => panic!("{input}: {other:?}"),
        }
    }
    assert_eq!(convert("1-2", reject).unwrap(), "(1-2)");
}

#[test]
fn test_zero_width_token_counts_as_a_shift() {
    // start -> marker | gap marker;  gap -> <empty>
    let table = table(
        "marker",
        &[(1, "marker")],
        &[
            (2, "start", vec![vec![t(1)], vec![n(3), t(1)]]),
            (3, "gap", vec![vec![]]),
        ],
    );
    let marker = Token {
        kind: 1,
        start: 0,
        end: 0,
    };
    let forest = GLREngine::new(table, GLRConfig::default())
        .parse(&[marker, Token { kind: 0, ..marker }])
        .unwrap();
    let children = |strategy| {
        let tree = ForestConverter::new(strategy)
            .to_tree(&forest, b"")
            .unwrap();
        tree.root_node().child_count()
    };
    assert_eq!(forest.root_count(), 2);
    assert_eq!(children(DisambiguationStrategy::PreferShift), 1);
    assert_eq!(children(DisambiguationStrategy::PreferReduce), 2);
}

#[test]
fn test_fork_limit_counts_branches_that_only_reduce() {
    let mut forked = table(
        "reductions",
        &[(1, "a")],
        &[
            (2, "start", vec![vec![n(3)], vec![n(4)]]),
            (3, "left", vec![vec![t(1)]]),
            (4, "right", vec![vec![t(1)]]),
        ],
    )
    .clone();
    // The table builder resolves this conflict, so put both reductions back.
    let shifted = forked
        .action_table
        .iter()
        .position(|row| {
            row.iter()
                .flatten()
                .any(|action| matches!(action, Action::Reduce(rule) if forked.rules[rule.0 as usize].lhs.0 > 2))
        })
        .unwrap();
    let eof = forked.symbol_to_index[&forked.eof_symbol];
    let reductions = (0..forked.rules.len())
        .filter(|&rule| forked.rules[rule].lhs.0 == 3 || forked.rules[rule].lhs.0 == 4)
        .map(|rule| Action::Reduce(adze_ir::RuleId(rule as u16)))
        .collect::<Vec<_>>();
    assert_eq!(reductions.len(), 2);
    forked.action_table[shifted][eof] = vec![Action::Fork(reductions)];
    let forked: &'static ParseTable = Box::leak(Box::new(forked));

    let tokens = Tokenizer::new(vec![literal(1, "a")], WhitespaceMode::Skip)
        .scan(b"a")
        .unwrap();
    let parse = |max_forks| {
        let config = GLRConfig {
            max_forks,
            ..Default::default()
        };
        GLREngine::new(forked, config).parse(&tokens)
    };
    assert_eq!(parse(2).unwrap().root_count(), 2);
    let error = parse(1).unwrap_err();
    assert!(error.to_string().contains("Fork limit"), "{error}");
}

#[test]
fn test_precedence_strategy_refuses_a_choice_it_cannot_make() {
    let precedence = DisambiguationStrategy::Precedence;
    let error = convert("1-2-3", precedence).unwrap_err();
    assert!(error.to_string().contains("precedence"), "{error}");
    assert_eq!(convert("1-2", precedence).unwrap(), "(1-2)");
}

#[test]
fn test_input_without_token_patterns_is_an_error() {
    // `start -> <empty> | 'a'` accepts the empty input only when it is empty.
    let nullable = table(
        "nullable",
        &[(1, "a")],
        &[(2, "start", vec![vec![], vec![t(1)]])],
    );
    let mut parser = Parser::new();
    parser.set_glr_table(nullable).unwrap();
    assert!(parser.parse("", None).is_ok());
    let error = parser.parse("zzz", None).unwrap_err();
    assert!(error.to_string().contains("token patterns"), "{error}");
}

#[test]
fn test_symbol_metadata_reaches_the_tree() {
    let mut parser = parser(ambiguous_table(), subtraction_patterns());
    let meta = |is_terminal, is_visible| SymbolMetadata {
        is_terminal,
        is_visible,
        is_supertype: false,
    };
    parser
        .set_symbol_metadata(vec![
            meta(true, false),
            meta(true, true),
            meta(true, false),
            meta(false, true),
        ])
        .unwrap();
    let tree = parser.parse("1-2", None).unwrap();
    let language = tree.language().unwrap();
    assert!(language.is_terminal(2) && !language.is_visible(2));
    assert_eq!(language.symbol_for_name("expr", true), Some(3));
    assert!(!tree.root_node().child(1).unwrap().is_named());
    assert_eq!(tree.root_node().named_child_count(), 2);
}

#[test]
fn test_empty_rule_is_placed_where_it_was_reduced() {
    // start -> 'a' gap 'b';  gap -> <empty>
    let gap = table(
        "gap",
        &[(1, "a"), (2, "b")],
        &[
            (3, "start", vec![vec![t(1), n(4), t(2)]]),
            (4, "gap", vec![vec![]]),
        ],
    );
    let tree = parser(gap, vec![literal(1, "aaa"), literal(2, "b")])
        .parse("aaa b", None)
        .unwrap();
    let empty = tree.root_node().child(1).unwrap();
    assert_eq!((empty.kind(), empty.byte_range()), ("gap", 3..3));
}

#[test]
fn test_token_ids_do_not_have_to_be_consecutive() {
    let sparse = table(
        "sparse",
        &[(3, "a"), (9, "b")],
        &[(5, "start", vec![vec![t(3), t(9)]])],
    );
    let tree = parser(sparse, vec![literal(3, "a"), literal(9, "b")])
        .parse("ab", None)
        .unwrap();
    let root = tree.root_node();
    assert_eq!((root.kind(), root.child_count()), ("start", 2));
}

#[test]
fn test_fork_cell_runs_every_branch() {
    let shift = Action::Shift(StateId(1));
    let forked: &'static ParseTable = Box::leak(Box::new(ParseTable {
        state_count: 2,
        symbol_count: 2,
        action_table: vec![
            vec![vec![], vec![Action::Fork(vec![Action::Error, shift])]],
            vec![vec![Action::Accept], vec![]],
        ],
        goto_table: vec![vec![], vec![]],
        ..Default::default()
    }));
    let tree = parser(forked, vec![literal(1, "a")])
        .parse("a", None)
        .unwrap();
    assert_eq!(tree.root_node().byte_range(), 0..1);
}

#[test]
fn test_forest_node_limit_is_enforced() {
    let tokens: Vec<Token> = Tokenizer::new(subtraction_patterns(), WhitespaceMode::Skip)
        .scan(b"1-2-3-4")
        .unwrap();
    let config = GLRConfig {
        max_forest_nodes: 5,
        ..Default::default()
    };
    let error = GLREngine::new(ambiguous_table(), config)
        .parse(&tokens)
        .unwrap_err();
    assert!(error.to_string().contains("node limit"), "{error}");
}

#[test]
fn test_expired_timeout_is_reported() {
    let mut parser = parser(ambiguous_table(), subtraction_patterns());
    parser.set_timeout(Duration::ZERO);
    let error = parser.parse("1-2", None).unwrap_err();
    assert!(matches!(error.kind, ParseErrorKind::Timeout), "{error:?}");
    parser.set_timeout(Duration::from_secs(600));
    assert!(parser.parse("1-2", None).is_ok());
}

#[test]
fn test_syntax_error_location_counts_lines() {
    let mut parser = parser(ambiguous_table(), subtraction_patterns());
    let location = parser
        .parse("1-\n2\n 3", None)
        .unwrap_err()
        .location
        .unwrap();
    assert_eq!(
        (location.byte_offset, location.line, location.column),
        (6, 3, 2)
    );
}

#[test]
fn test_skip_mode_skips_whitespace_without_a_pattern() {
    let kinds = |mode| {
        Tokenizer::new(subtraction_patterns(), mode)
            .scan("1 -\u{a0}\n2 ".as_bytes())
            .map(|tokens| tokens.iter().map(|token| token.kind).collect::<Vec<_>>())
    };
    assert_eq!(kinds(WhitespaceMode::Skip).unwrap(), [1, 2, 1, 0]);
    assert!(matches!(
        kinds(WhitespaceMode::Preserve),
        Err(TokenizerError::InvalidToken { position: 1, .. })
    ));
}

#[test]
fn test_invalid_utf8_is_reported_where_it_is() {
    let error = Tokenizer::new(subtraction_patterns(), WhitespaceMode::Skip)
        .scan(b"1-2\xff")
        .unwrap_err();
    let TokenizerError::InvalidToken { position, .. } = error;
    assert_eq!(position, 3);
}

#[test]
fn test_empty_match_is_not_a_token() {
    // Run last on purpose if it regresses: the old scanner never returned.
    let error = Tokenizer::new(vec![regex(1, r"^\d*")], WhitespaceMode::Skip)
        .scan(b"1x")
        .unwrap_err();
    let TokenizerError::InvalidToken { position, .. } = error;
    assert_eq!(position, 1);
}
