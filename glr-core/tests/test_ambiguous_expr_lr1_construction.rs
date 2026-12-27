//! Cross-check LR(1) conflict reporting against the parses that survive EOF.
//! Left recursion alone does not make a grammar ambiguous.

#[path = "support/trees.rs"]
mod trees;
use trees::trees;

use adze_glr_core::{
    Driver, FirstFollowSets, Forest, ParseTable, build_lr1_automaton,
    conflict_inspection::{ConflictType, count_conflicts},
};
use adze_ir::{Grammar, builder::GrammarBuilder};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn build(grammar: &Grammar) -> TestResult<ParseTable> {
    Ok(build_lr1_automaton(
        grammar,
        &FirstFollowSets::compute(grammar)?,
    )?)
}

fn token(grammar: &Grammar, name: &str) -> TestResult<adze_ir::SymbolId> {
    grammar
        .tokens
        .iter()
        .find_map(|(&id, item)| (item.name == name).then_some(id))
        .ok_or_else(|| format!("unknown token {name}").into())
}

fn parse(table: &ParseTable, names: &[&str]) -> TestResult<Forest> {
    let tokens = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let id = token(&table.grammar, name)?;
            let start = u32::try_from(index)?;
            Ok((u32::from(id.0), start, start + 1))
        })
        .collect::<TestResult<Vec<_>>>()?;
    let forest = Driver::new(table).parse_tokens(tokens)?;
    #[cfg(any(feature = "test_helpers", feature = "test-api"))]
    assert_eq!(forest.debug_error_stats(), (false, 0, 0));
    let view = forest.view();
    assert!(!view.roots().is_empty());
    for &root in view.roots() {
        assert_eq!(view.kind(root), u32::from(table.start_symbol.0));
        assert_eq!(
            view.span(root).start..view.span(root).end,
            0..u32::try_from(names.len())?
        );
    }
    Ok(forest)
}

#[test]
fn test_ambiguous_expr_lr1_construction() -> TestResult {
    // Either operand can itself be a binary expression.
    let grammar = GrammarBuilder::new("ambiguous_expr")
        .token("NUMBER", r"\d+")
        .token("OP", r"[-+*/]")
        .rule("expr", vec!["binary"])
        .rule("expr", vec!["NUMBER"])
        .rule("binary", vec!["expr", "OP", "expr"])
        .start("expr")
        .try_build()?;
    let table = build(&grammar)?;
    let op = token(&grammar, "OP")?;
    let conflicts = count_conflicts(&table);
    assert_eq!(conflicts.shift_reduce, 1);
    assert_eq!(conflicts.reduce_reduce, 0);
    assert_eq!(conflicts.conflict_details[0].symbol, op);
    assert_eq!(
        conflicts.conflict_details[0].conflict_type,
        ConflictType::ShiftReduce
    );

    let forest = parse(&table, &["NUMBER", "OP", "NUMBER", "OP", "NUMBER"])?;
    let view = forest.view();
    let mut split_points = Vec::new();
    for tree in trees(&forest) {
        let [binary] = tree.children(tree.root) else {
            return Err("expected an expression wrapping a binary operation".into());
        };
        let [left, operator, right] = tree.children(*binary) else {
            return Err("expected both operands around an operator".into());
        };
        assert_eq!(view.kind(*operator), u32::from(op.0));
        assert_eq!(view.span(*left).end, view.span(*operator).start);
        assert_eq!(view.span(*operator).end, view.span(*right).start);
        split_points.push(view.span(*operator).start);
    }
    split_points.sort_unstable();
    assert_eq!(split_points, [1, 3]);
    Ok(())
}

#[test]
fn test_simple_non_ambiguous_grammar() -> TestResult {
    let grammar = GrammarBuilder::new("simple")
        .token("x", "x")
        .rule("S", vec!["A"])
        .rule("A", vec!["x"])
        .start("S")
        .try_build()?;
    let table = build(&grammar)?;
    assert!(count_conflicts(&table).conflict_details.is_empty());
    assert_eq!(parse(&table, &["x"])?.view().roots().len(), 1);
    Ok(())
}

#[test]
fn test_left_recursive_grammar() -> TestResult {
    // E → E + n | n has a terminal on the right. Only (n+n)+n is possible.
    let grammar = GrammarBuilder::new("left_recursive")
        .token("n", r"\d+")
        .token("+", r"\+")
        .rule("E", vec!["E", "+", "n"])
        .rule("E", vec!["n"])
        .start("E")
        .try_build()?;
    let table = build(&grammar)?;
    assert!(count_conflicts(&table).conflict_details.is_empty());
    let forest = parse(&table, &["n", "+", "n", "+", "n"])?;
    let view = forest.view();
    let [root] = view.roots() else {
        return Err("expected a single expression".into());
    };
    let [left, plus, number] = view.best_children(*root) else {
        return Err("expected E + n".into());
    };
    assert_eq!(view.kind(*left), view.kind(*root));
    assert_eq!(view.span(*left).start..view.span(*left).end, 0..3);
    assert_eq!(view.span(*plus).start..view.span(*plus).end, 3..4);
    assert_eq!(view.span(*number).start..view.span(*number).end, 4..5);
    Ok(())
}
