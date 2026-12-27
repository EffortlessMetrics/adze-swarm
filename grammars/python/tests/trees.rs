//! Checks the grouping in the typed tree, not only acceptance. The expected
//! trees come from CPython's own parser: `python3 tests/cpython_ast.py FILE`,
//! or `--code` with a program on the standard input.

#[path = "support/ast.rs"]
mod ast;

use adze::document::ParseOutcome;
use adze::extract_budget::with_depth_limit;
use adze_python::grammar::{self, Module};

fn assert_trees(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let module = grammar::parse(source).unwrap_or_else(|errors| panic!("{source}: {errors:?}"));
        assert_eq!(ast::render(source, &module), *expected, "{source}");
    }
}

macro_rules! fixture {
    ($name:literal) => {
        (
            include_str!(concat!("fixtures/", $name, ".py")),
            include_str!(concat!("fixtures/", $name, ".tree")).trim_end(),
        )
    };
}

#[test]
fn everyday_source_files_match_cpython() {
    assert_trees(&[
        fixture!("calculator"),
        fixture!("inventory"),
        fixture!("server"),
        (
            include_str!("../../../golden-tests/python/fixtures/long_expression.py"),
            include_str!("fixtures/long_expression.tree").trim_end(),
        ),
    ]);
}

#[test]
fn rare_syntax_matches_cpython() {
    assert_trees(&[
        fixture!("joined_lines"),
        fixture!("rare_syntax"),
        fixture!("soft_keywords"),
        fixture!("strings"),
        fixture!("with_items"),
    ]);
}

#[test]
fn joined_lines_may_end_in_a_carriage_return() {
    for name in [fixture!("joined_lines"), fixture!("with_items")] {
        let source = name.0.replace('\n', "\r\n");
        let module = grammar::parse(&source).unwrap_or_else(|errors| panic!("{errors:?}"));
        assert_eq!(ast::render(&source, &module), name.1);
    }
}

#[test]
fn a_document_holds_the_same_tree() {
    let (source, expected) = fixture!("inventory");
    let document = grammar::parse_document(source).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete);
    assert_eq!(document.source_bytes(), source.as_bytes());
    let module = document.ast::<Module>().unwrap();
    assert_eq!(ast::render(source, &module), expected);
}

#[test]
fn operators_of_one_level_group_from_the_left() {
    assert_trees(&[
        (
            "1 + 2 + 3",
            "(Expr (BinOp (BinOp (Constant 1) Add (Constant 2)) Add (Constant 3)))",
        ),
        (
            "a - b - c + d",
            "(Expr (BinOp (BinOp (BinOp (Name a) Sub (Name b)) Sub (Name c)) Add (Name d)))",
        ),
        (
            "a / b * c % d // e @ f",
            "(Expr (BinOp (BinOp (BinOp (BinOp (BinOp (Name a) Div (Name b)) Mult (Name c)) Mod (Name d)) FloorDiv (Name e)) MatMult (Name f)))",
        ),
        (
            "a << b >> c",
            "(Expr (BinOp (BinOp (Name a) LShift (Name b)) RShift (Name c)))",
        ),
        (
            "a | b | c",
            "(Expr (BinOp (BinOp (Name a) BitOr (Name b)) BitOr (Name c)))",
        ),
        (
            "a.b(c)[d].e",
            "(Expr (Attribute (Subscript (Call (Attribute (Name a) b) [(Name c)] []) (Name d)) e))",
        ),
    ]);
}

/// CPython reads sums of this length. Each operator nests two typed levels.
#[test]
fn a_raised_depth_limit_accepts_a_sum_of_five_thousand_terms() {
    const TERMS: usize = 5_000;
    const DEPTH: usize = 2 * TERMS + 100;
    let source = format!("total = {}\n", vec!["a"; TERMS].join(" + "));
    assert!(grammar::parse(&source).is_err());
    std::thread::Builder::new()
        .stack_size(DEPTH * 2048)
        .spawn(move || {
            let module = with_depth_limit(DEPTH, || grammar::parse(&source)).unwrap();
            assert_eq!(
                ast::render(&source, &module).matches("BinOp").count(),
                TERMS - 1
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn operator_levels_group_as_in_the_language_reference() {
    assert_trees(&[
        (
            "a + b * c - d",
            "(Expr (BinOp (BinOp (Name a) Add (BinOp (Name b) Mult (Name c))) Sub (Name d)))",
        ),
        (
            "a | b ^ c & d << e + f * g",
            "(Expr (BinOp (Name a) BitOr (BinOp (Name b) BitXor (BinOp (Name c) BitAnd (BinOp (Name d) LShift (BinOp (Name e) Add (BinOp (Name f) Mult (Name g))))))))",
        ),
        (
            "-a ** -b ** c",
            "(Expr (UnaryOp USub (BinOp (Name a) Pow (UnaryOp USub (BinOp (Name b) Pow (Name c))))))",
        ),
        (
            "not a == b",
            "(Expr (UnaryOp Not (Compare (Name a) [Eq] [(Name b)])))",
        ),
        (
            "a or b and not c or d",
            "(Expr (BoolOp Or [(Name a) (BoolOp And [(Name b) (UnaryOp Not (Name c))]) (Name d)]))",
        ),
        (
            "a < b <= c != d",
            "(Expr (Compare (Name a) [Lt LtE NotEq] [(Name b) (Name c) (Name d)]))",
        ),
        (
            "a not in b is not c",
            "(Expr (Compare (Name a) [NotIn IsNot] [(Name b) (Name c)]))",
        ),
        (
            "a if b else c if d else e",
            "(Expr (IfExp (Name b) (Name a) (IfExp (Name d) (Name c) (Name e))))",
        ),
        (
            "lambda: a if b else c",
            "(Expr (Lambda (arguments [] [] _ [] [] _ []) (IfExp (Name b) (Name a) (Name c))))",
        ),
        (
            "await a ** b",
            "(Expr (BinOp (Await (Name a)) Pow (Name b)))",
        ),
    ]);
}

#[test]
fn assignment_targets_and_values() {
    assert_trees(&[
        ("a = b = c", "(Assign [(Name a) (Name b)] (Name c))"),
        (
            "a, *b = c, d",
            "(Assign [(Tuple [(Name a) (Starred (Name b))])] (Tuple [(Name c) (Name d)]))",
        ),
        (
            "a.b[c] += 1, 2",
            "(AugAssign (Subscript (Attribute (Name a) b) (Name c)) Add (Tuple [(Constant 1) (Constant 2)]))",
        ),
        ("a: int = 1", "(AnnAssign (Name a) (Name int) (Constant 1))"),
        ("(a) = 1", "(Assign [(Name a)] (Constant 1))"),
        (
            "x = yield a, b",
            "(Assign [(Name x)] (Yield (Tuple [(Name a) (Name b)])))",
        ),
    ]);
}

#[test]
fn commas_make_tuples_and_parentheses_do_not() {
    assert_trees(&[
        ("(a)", "(Expr (Name a))"),
        ("(a,)", "(Expr (Tuple [(Name a)]))"),
        ("()", "(Expr (Tuple []))"),
        ("a,", "(Expr (Tuple [(Name a)]))"),
        ("[a, b,]", "(Expr (List [(Name a) (Name b)]))"),
        ("{a, b}", "(Expr (Set [(Name a) (Name b)]))"),
        ("{}", "(Expr (Dict [] []))"),
        (
            "{a: b, **c}",
            "(Expr (Dict [(Name a) _] [(Name b) (Name c)]))",
        ),
        (
            "x[a:b, ::c]",
            "(Expr (Subscript (Name x) (Tuple [(Slice (Name a) (Name b) _) (Slice _ _ (Name c))])))",
        ),
        ("x[a,]", "(Expr (Subscript (Name x) (Tuple [(Name a)])))"),
    ]);
}

#[test]
fn line_ends_blank_lines_and_comments_do_not_change_the_tree() {
    let plain = "if a:\n    b\n    if c:\n        d\nelse:\n    e\nf\n";
    let expected = "(If (Name a) [(Expr (Name b)) (If (Name c) [(Expr (Name d))] [])] \
                    [(Expr (Name e))])\n(Expr (Name f))";
    for source in [
        plain.to_owned(),
        plain.trim_end().to_owned(),
        plain.replace('\n', "\r\n"),
        plain.replace("    ", "\t"),
        plain.replace('\n', "\n\n   \n"),
        plain.replace('\n', "  # note\n# note\n            # note\n"),
        format!("\u{feff}{plain}"),
        format!("\n\n{plain}\n    # end"),
        plain.replace("if a:", "if \\\n  a:"),
        plain.replace("if a:", "if (\n# note\na\n):"),
    ] {
        let module = grammar::parse(&source).unwrap_or_else(|e| panic!("{source:?}: {e:?}"));
        assert_eq!(ast::render(&source, &module), expected, "{source:?}");
    }
}

/// CPython refuses each of these programs too.
#[test]
fn malformed_programs_are_refused_where_they_go_wrong() {
    let cases = [
        ("x = a b\n", 6),
        ("pass pass\n", 5),
        ("x = 1 +\n", 8),
        ("x = (1\n", 7),
        ("x = [1)\n", 6),
        ("class = 1\n", 6),
        ("print \"x\"\n", 6),
        ("def f(:\n    pass\n", 6),
        ("for x + 1 in y: pass\n", 6),
        ("x = 08\n", 5),
        ("x = 1__0\n", 5),
        ("x = 'abc\n", 4),
        ("x = f'{a'\n", 8),
        ("try:\n    a\nb\n", 11),
        // Indentation.
        ("if a:\nb\n", 6),
        ("  x = 1\n", 2),
        ("x = 1\n    y = 2\n", 10),
        ("if a:\n        b\n    c\n", 20),
        ("if a:\n    b\n        c\n", 20),
        ("if a:\n    b\n  \\\n    c\n", 20),
    ];
    let mut found = Vec::new();
    for (source, _) in cases {
        let Err(errors) = grammar::parse(source) else {
            panic!("accepted {source:?}");
        };
        found.push((source, errors[0].start));
        assert!(adze_python::parse(source).is_err(), "{source:?}");
        let document = grammar::parse_document(source).unwrap();
        assert_ne!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert!(document.ast::<Module>().is_err(), "{source:?}");
    }
    assert_eq!(found, cases);
}

/// The README lists these limits. Update it when one of them goes away.
#[test]
fn some_programs_that_cpython_refuses_are_accepted() {
    for source in [
        "x = if\n",
        "a + 1 = 2\n",
        "f(a=1, b)\n",
        "def f(a=1, b): pass\n",
        "return\n",
        "x\n\\\n",
    ] {
        assert!(grammar::parse(source).is_ok(), "{source:?}");
    }
}
