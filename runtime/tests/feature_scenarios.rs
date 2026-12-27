//! Runs the scenarios in `tests/features/*.feature` against generated parsers.
//!
//! Each step is matched by its wording, so editing an input or an expected
//! tree in a feature file changes what is tested. A step this file does not
//! know fails the test instead of being skipped.
//!
//! `@glr` marks a scenario that needs the `glr` feature, and `@no-glr` one that
//! describes a build without it. Run both profiles to cover every scenario:
//!
//! ```text
//! cargo test -p adze --test feature_scenarios
//! cargo test -p adze --test feature_scenarios --features glr
//! ```

#![cfg(feature = "pure-rust")]

use std::fmt;
use std::path::Path;

use adze::__private::{EngineDispatch, engine_dispatch_for_language};
use adze::document::AdzeDocument;
use adze::errors::ParseError;
use adze::pure_parser::TSLanguage;
use adze_example::{
    ambiguous_expr, arithmetic, operator_levels, right_associative_power, typed_ast_contract,
};
use adze_glr_core::Action;
use adze_glr_core::conflict_inspection::state_has_conflicts;
use adze_ir::StateId;

type Parsed<T> = Result<T, Vec<ParseError>>;

/// An expression reduced to its grouping. Prints as `((1 * 2) * 3)`.
#[derive(Debug)]
enum Tree {
    Leaf(String),
    Infix(Box<Tree>, String, Box<Tree>),
}

impl Tree {
    fn infix(left: Tree, operator: &str, right: Tree) -> Self {
        Self::Infix(Box::new(left), operator.to_string(), Box::new(right))
    }

    fn value(&self) -> Result<i32, String> {
        match self {
            Self::Leaf(text) => text.parse().map_err(|_| format!("{text} has no value")),
            Self::Infix(left, operator, right) => {
                let (left, right) = (left.value()?, right.value()?);
                match operator.as_str() {
                    "+" => Ok(left + right),
                    "-" => Ok(left - right),
                    "*" => Ok(left * right),
                    other => Err(format!("no arithmetic for {other}")),
                }
            }
        }
    }
}

impl fmt::Display for Tree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Leaf(text) => f.write_str(text),
            Self::Infix(left, operator, right) => write!(f, "({left} {operator} {right})"),
        }
    }
}

struct Fixture {
    language: &'static TSLanguage,
    tree: fn(&str) -> Parsed<Tree>,
    document: fn(&str) -> Parsed<AdzeDocument>,
}

fn fixture(name: &str) -> Option<Fixture> {
    fn arithmetic_tree(expr: arithmetic::grammar::Expression) -> Tree {
        use arithmetic::grammar::Expression::{Mul, Number, Sub};
        match expr {
            Number(n) => Tree::Leaf(n.to_string()),
            Sub(l, (), r) => Tree::infix(arithmetic_tree(*l), "-", arithmetic_tree(*r)),
            Mul(l, (), r) => Tree::infix(arithmetic_tree(*l), "*", arithmetic_tree(*r)),
        }
    }
    fn addition_tree(expr: typed_ast_contract::grammar::Expr) -> Tree {
        use typed_ast_contract::grammar::Expr::{Add, Number};
        match expr {
            Number(n) => Tree::Leaf(n.to_string()),
            Add(l, (), r) => Tree::infix(addition_tree(*l), "+", addition_tree(*r)),
        }
    }
    fn power_tree(expr: right_associative_power::grammar::Expr) -> Tree {
        use right_associative_power::grammar::Expr::{Number, Pow};
        match expr {
            Number(n) => Tree::Leaf(n.to_string()),
            Pow(l, (), r) => Tree::infix(power_tree(*l), "^", power_tree(*r)),
        }
    }
    fn levels_tree(expr: operator_levels::grammar::Expr) -> Tree {
        use operator_levels::grammar::Expr::*;
        let (left, operator, right) = match expr {
            Number(n) => return Tree::Leaf(n.to_string()),
            Name(name) => return Tree::Leaf(name),
            Group((), inner, ()) => return levels_tree(*inner),
            Assign(l, (), r) => (l, "=", r),
            Or(l, (), r) => (l, "or", r),
            And(l, (), r) => (l, "and", r),
            Equal(l, (), r) => (l, "==", r),
            Add(l, (), r) => (l, "+", r),
            Mul(l, (), r) => (l, "*", r),
            Pow(l, (), r) => (l, "^", r),
        };
        Tree::infix(levels_tree(*left), operator, levels_tree(*right))
    }
    fn ambiguous_tree(expr: ambiguous_expr::grammar::Expr) -> Tree {
        use ambiguous_expr::grammar::Expr::{Binary, Number};
        match expr {
            Number(n) => Tree::Leaf(n.to_string()),
            Binary(l, op, r) => Tree::infix(ambiguous_tree(*l), &op, ambiguous_tree(*r)),
        }
    }

    Some(match name {
        "arithmetic" => Fixture {
            language: arithmetic::grammar::language(),
            tree: |input| arithmetic::grammar::parse(input).map(arithmetic_tree),
            document: arithmetic::grammar::parse_document,
        },
        "addition" => Fixture {
            language: typed_ast_contract::grammar::language(),
            tree: |input| typed_ast_contract::grammar::parse(input).map(addition_tree),
            document: typed_ast_contract::grammar::parse_document,
        },
        "power" => Fixture {
            language: right_associative_power::grammar::language(),
            tree: |input| right_associative_power::grammar::parse(input).map(power_tree),
            document: right_associative_power::grammar::parse_document,
        },
        "operator levels" => Fixture {
            language: operator_levels::grammar::language(),
            tree: |input| operator_levels::grammar::parse(input).map(levels_tree),
            document: operator_levels::grammar::parse_document,
        },
        "ambiguous" => Fixture {
            language: ambiguous_expr::grammar::language(),
            tree: |input| ambiguous_expr::grammar::parse(input).map(ambiguous_tree),
            document: ambiguous_expr::grammar::parse_document,
        },
        "Python" => Fixture {
            language: adze_python_subset::grammar::language(),
            tree: |input| {
                adze_python_subset::grammar::parse(input).map(|_| Tree::Leaf(input.to_string()))
            },
            document: adze_python_subset::grammar::parse_document,
        },
        _ => return None,
    })
}

#[derive(Debug)]
struct Scenario {
    name: String,
    tags: Vec<String>,
    steps: Vec<String>,
}

impl Scenario {
    /// Whether the scenario describes the profile this test was built with.
    fn applies(&self) -> Result<bool, String> {
        for tag in &self.tags {
            let wanted = match tag.as_str() {
                "@glr" => cfg!(feature = "glr"),
                "@no-glr" => !cfg!(feature = "glr"),
                other => return Err(format!("unknown tag {other}")),
            };
            if !wanted {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Read the part of Gherkin these files use: tags, scenarios and plain steps.
fn scenarios(feature: &str) -> Result<Vec<Scenario>, String> {
    let mut found: Vec<Scenario> = Vec::new();
    let mut tags = Vec::new();
    let mut in_feature = false;
    for (index, line) in feature.lines().enumerate() {
        let line = line.trim();
        let step = ["Given ", "When ", "Then ", "And ", "But "]
            .iter()
            .find_map(|keyword| line.strip_prefix(keyword));
        if line.is_empty() || line.starts_with('#') {
            continue;
        } else if line.starts_with('@') {
            tags = line.split_whitespace().map(str::to_string).collect();
        } else if let Some(name) = line.strip_prefix("Scenario: ") {
            found.push(Scenario {
                name: name.to_string(),
                tags: std::mem::take(&mut tags),
                steps: Vec::new(),
            });
        } else if let (Some(step), Some(scenario)) = (step, found.last_mut()) {
            scenario.steps.push(step.to_string());
        } else if line.starts_with("Feature: ") && !in_feature {
            in_feature = true;
        } else if !in_feature || !found.is_empty() {
            // Free text is allowed only between `Feature:` and the first scenario.
            return Err(format!("line {}: cannot read {line:?}", index + 1));
        }
    }
    Ok(found)
}

fn quoted(text: &str) -> Option<String> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    Some(inner.replace("\\n", "\n"))
}

fn expect<T: PartialEq + fmt::Debug>(actual: T, expected: T) -> Result<(), String> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("expected {expected:?}, got {actual:?}"))
    }
}

fn run(scenario: &Scenario) -> Result<(), String> {
    let mut grammar = None;
    let mut input = None;
    let mut checks = 0;
    for step in &scenario.steps {
        let outcome = if let Some(name) = step
            .strip_prefix("the ")
            .and_then(|rest| rest.strip_suffix(" grammar"))
        {
            grammar = fixture(name);
            grammar
                .is_some()
                .then_some(())
                .ok_or(format!("no fixture for {name:?}"))
        } else if let Some(text) = step.strip_prefix("I parse ") {
            input = quoted(text);
            input.is_some().then_some(()).ok_or("unquoted input".into())
        } else {
            checks += 1;
            let grammar = grammar.as_ref().ok_or("no grammar was given")?;
            check(step, grammar, input.as_deref())
        };
        outcome.map_err(|error| format!("{step}: {error}"))?;
    }
    if checks == 0 {
        return Err("the scenario checks nothing".to_string());
    }
    Ok(())
}

fn check(step: &str, grammar: &Fixture, input: Option<&str>) -> Result<(), String> {
    let input = || input.ok_or("nothing was parsed".to_string());
    let tree = || (grammar.tree)(input()?).map_err(|errors| format!("{errors:?}"));
    let document = || (grammar.document)(input()?).map_err(|errors| format!("{errors:?}"));

    if let Some(expected) = step.strip_prefix("the tree is ") {
        let actual = tree()?.to_string();
        if expected.split(" or else ").any(|option| option == actual) {
            Ok(())
        } else {
            Err(format!("got {actual}"))
        }
    } else if let Some(expected) = step.strip_prefix("the value is ") {
        let expected = expected.parse().map_err(|_| "not a number".to_string())?;
        expect(tree()?.value()?, expected)
    } else if let Some(expected) = step.strip_prefix("parsing fails at bytes ") {
        let Err(errors) = (grammar.tree)(input()?) else {
            return Err("it parsed".to_string());
        };
        let first = errors.first().ok_or("no error was reported")?;
        let actual = format!("{}..{}", first.start, first.end);
        expect(actual.as_str(), expected)
    } else if let Some(count) = step.strip_suffix(" complete readings are recorded") {
        let count = count.parse().map_err(|_| "not a number".to_string())?;
        let document = document()?;
        let readings = document.ambiguities().iter().map(|a| a.alternatives.len());
        expect(readings.sum::<usize>(), count)
    } else if step == "the parse is complete with no diagnostics" {
        tree()?;
        let document = document()?;
        expect(document.outcome().as_str(), "complete")?;
        expect(document.diagnostics().len(), 0)?;
        expect(document.tree().root().byte_range(), 0..input()?.len())
    } else if step == "the parse table has conflicts" {
        expect(has_conflicts(grammar.language), true)
    } else if step == "the parse table has no conflicts" {
        expect(has_conflicts(grammar.language), false)
    } else if step == "the deterministic LR engine is selected" {
        let engine = engine_dispatch_for_language(grammar.language);
        expect(engine, EngineDispatch::DeterministicLr)
    } else if step == "the streaming GLR engine is selected" {
        let engine = engine_dispatch_for_language(grammar.language);
        expect(engine, EngineDispatch::StreamingGlr)
    } else if step == "state 0 can both shift and reduce" {
        let table = adze::decoder::decode_parse_table(grammar.language);
        let cells = table.action_table.first().ok_or("the table is empty")?;
        let actions: Vec<_> = cells.iter().flat_map(|cell| flatten(cell)).collect();
        let shift = actions.iter().any(|a| matches!(a, Action::Shift(_)));
        let reduce = actions.iter().any(|a| matches!(a, Action::Reduce(_)));
        expect((shift, reduce), (true, true))
    } else {
        Err("unknown step".to_string())
    }
}

fn has_conflicts(language: &'static TSLanguage) -> bool {
    let table = adze::decoder::decode_parse_table(language);
    (0..table.state_count).any(|state| state_has_conflicts(&table, StateId(state as u16)))
}

fn flatten(cell: &[Action]) -> Vec<&Action> {
    cell.iter()
        .flat_map(|action| match action {
            Action::Fork(branches) => flatten(branches),
            single => vec![single],
        })
        .collect()
}

/// Run the scenarios for this profile. Returns how many ran, or every failure.
fn run_feature(feature: &str) -> Result<usize, Vec<String>> {
    let scenarios = scenarios(feature).map_err(|error| vec![error])?;
    let mut ran = 0;
    let mut failures = Vec::new();
    for scenario in &scenarios {
        let outcome = scenario.applies().and_then(|applies| {
            if applies {
                ran += 1;
                run(scenario)
            } else {
                Ok(())
            }
        });
        if let Err(error) = outcome {
            failures.push(format!("{}\n    {error}", scenario.name));
        }
    }
    if failures.is_empty() {
        Ok(ran)
    } else {
        Err(failures)
    }
}

#[test]
fn feature_file_scenarios_hold() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/features");
    let mut files = 0;
    let mut failures = Vec::new();
    for entry in std::fs::read_dir(directory).expect("feature directory") {
        let path = entry.expect("directory entry").path();
        if path
            .extension()
            .is_none_or(|extension| extension != "feature")
        {
            continue;
        }
        files += 1;
        let text = std::fs::read_to_string(&path).expect("feature file");
        match run_feature(&text) {
            Ok(0) => failures.push(format!("{}: no scenario ran", path.display())),
            Ok(ran) => println!("{}: {ran} scenarios ran", path.display()),
            Err(errors) => {
                failures.extend(errors.iter().map(|e| format!("{}: {e}", path.display())));
            }
        }
    }
    assert!(files > 0, "no feature files were found");
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// The runner must refuse what it cannot check, or a typo would pass.
#[test]
fn runner_reports_wrong_and_unreadable_scenarios() {
    let given = "Feature: f\nScenario: s\nGiven the arithmetic grammar\nWhen I parse \"1 - 2\"\n";
    assert_eq!(
        run_feature(&format!("{given}Then the tree is (1 - 2)")),
        Ok(1)
    );
    for (steps, reason) in [
        ("Then the tree is (2 - 1)", "got (1 - 2)"),
        ("Then the value is 1", "expected 1, got -1"),
        ("Then parsing fails at bytes 0..1", "it parsed"),
        ("Then the tree looks fine", "unknown step"),
        ("", "checks nothing"),
        ("Examples:", "cannot read"),
        ("@later\nScenario: t", "unknown tag @later"),
    ] {
        let errors = run_feature(&format!("{given}{steps}")).expect_err(steps);
        assert!(errors.join("\n").contains(reason), "{steps:?}: {errors:?}");
    }
}
