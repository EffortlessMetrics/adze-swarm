//! Check the values that the mini-language grammar returns.

use comprehensive_example::grammar::{self, Expr, Item, Program, Statement, StringLiteral};

const SAMPLE: &str = include_str!("../examples/sample.mini");

fn program(source: &str) -> Program {
    grammar::parse(source).unwrap_or_else(|errors| {
        panic!("{}", errors[0].display_with_source(source));
    })
}

/// Parse one expression and print it with explicit parentheses.
fn grouped(source: &str) -> String {
    let mut parsed = program(&format!("fn f() {{ {source}; }}"));
    let Some(Item::Function(mut function)) = parsed.items.pop() else {
        panic!("expected a function");
    };
    assert_eq!(function.body.statements.len(), 1);
    let Some(Statement::Expr(statement)) = function.body.statements.pop() else {
        panic!("expected an expression");
    };
    show(&statement.value)
}

fn list<'a>(values: impl IntoIterator<Item = &'a Expr>) -> String {
    let values: Vec<_> = values.into_iter().map(show).collect();
    values.join(", ")
}

fn show(expr: &Expr) -> String {
    let infix =
        |left: &Expr, op: &str, right: &Expr| format!("({} {op} {})", show(left), show(right));
    match expr {
        Expr::Assign(l, _, r) => infix(l, "=", r),
        Expr::Or(l, _, r) => infix(l, "||", r),
        Expr::And(l, _, r) => infix(l, "&&", r),
        Expr::Equal(l, _, r) => infix(l, "==", r),
        Expr::NotEqual(l, _, r) => infix(l, "!=", r),
        Expr::Less(l, _, r) => infix(l, "<", r),
        Expr::Greater(l, _, r) => infix(l, ">", r),
        Expr::Add(l, _, r) => infix(l, "+", r),
        Expr::Sub(l, _, r) => infix(l, "-", r),
        Expr::Mul(l, _, r) => infix(l, "*", r),
        Expr::Div(l, _, r) => infix(l, "/", r),
        Expr::Negate(_, value) => format!("(-{})", show(value)),
        Expr::Not(_, value) => format!("(!{})", show(value)),
        Expr::Call(function, arguments) => {
            format!("{}({})", show(function), list(&arguments.values))
        }
        Expr::Field(object, _, field) => format!("{}.{}", show(object), field.name),
        Expr::Index(object, _, index, _) => format!("{}[{}]", show(object), show(index)),
        Expr::Group(_, value, _) => show(value),
        Expr::Struct(literal) => {
            let fields: Vec<_> = literal
                .fields
                .iter()
                .map(|field| format!("{}: {}", field.name.name, show(&field.value)))
                .collect();
            format!("{} {{ {} }}", literal.name.name, fields.join(", "))
        }
        Expr::Array(array) => format!("[{}]", list(&array.elements)),
        Expr::True(()) => "true".to_owned(),
        Expr::False(()) => "false".to_owned(),
        Expr::Number(number) => number.value.to_string(),
        Expr::String(string) => format!("\"{}\"", string.value),
        Expr::Name(name) => name.name.clone(),
    }
}

#[test]
fn sample_has_the_declared_items() {
    let names: Vec<_> = program(SAMPLE)
        .items
        .into_iter()
        .map(|item| match item {
            Item::Struct(def) => ("struct", def.name.name, def.fields.len()),
            Item::Function(function) => ("fn", function.name.name, function.params.len()),
        })
        .collect();
    let expected = [
        ("struct", "Point", 2),
        ("struct", "Rectangle", 3),
        ("fn", "distance", 2),
        ("fn", "area", 1),
        ("fn", "main", 0),
    ];
    assert_eq!(
        names,
        expected.map(|(kind, name, n)| (kind, name.to_owned(), n))
    );
}

#[test]
fn operators_group_by_precedence() {
    for (source, expected) in [
        ("1 + 2 * 3", "(1 + (2 * 3))"),
        ("8 - 3 - 1", "((8 - 3) - 1)"),
        ("(1 + 2) * 3", "((1 + 2) * 3)"),
        ("a = b = 1", "(a = (b = 1))"),
        ("a || b && c == d < e", "(a || (b && (c == (d < e))))"),
        ("-a.b(1, 2)[3] + !c", "((-a.b(1, 2)[3]) + (!c))"),
        ("a - -b", "(a - (-b))"),
        ("a + b[0] * g(c)", "(a + (b[0] * g(c)))"),
        (
            "p = Point { x: 0.5, y: [1, true] }",
            "(p = Point { x: 0.5, y: [1, true] })",
        ),
    ] {
        assert_eq!(grouped(source), expected, "{source}");
    }
}

#[test]
fn keywords_can_start_a_name() {
    assert_eq!(
        grouped("letter = iffy + returned"),
        "(letter = (iffy + returned))"
    );
}

#[test]
fn comment_markers_inside_a_string_are_text() {
    assert_eq!(
        grouped(
            r#"s = "a \" // b" // comment
        "#
        ),
        r#"(s = "a \" // b")"#
    );
}

#[test]
fn asking_the_wrong_node_for_a_string_is_an_error() {
    let document = grammar::parse_document("fn f() {}").expect("document");
    assert!(document.diagnostics().is_empty());
    assert!(document.ast::<StringLiteral>().is_err());
    let root = document.tree().root().node_id();
    assert!(document.ast_from_node::<StringLiteral>(root).is_err());

    // A lone quote is both a prefix and a suffix of itself.
    assert!(grammar::parse("fn f() { \"; }").is_err());
    assert_eq!(grouped(r#"s = """#), r#"(s = "")"#);
}

#[test]
fn only_a_whole_string_token_converts_to_a_string() {
    for (literals, expected) in [
        (r#""a"+"b""#, vec!["a", "b"]),
        (r#"""+"\"""#, vec!["", r#"\""#]),
        (r#""\\"+"c""#, vec![r"\\", "c"]),
    ] {
        let source = format!("fn f(){{{literals};}}");
        let document = grammar::parse_document(&source).expect("document");
        assert!(document.diagnostics().is_empty(), "{source}");

        let mut found = Vec::new();
        let mut refused = 0;
        let mut pending = vec![document.tree().root()];
        while let Some(node) = pending.pop() {
            pending.extend((0..node.child_count()).filter_map(|i| node.child(i)));
            let string = document.ast_from_node::<StringLiteral>(node.node_id());
            match node.kind_name().unwrap_or_default() {
                "StringLiteral" => found.push(string.expect("a string node").into_value().value),
                kind @ ("ExprStatement" | "Expr_Add") => {
                    assert!(string.is_err(), "{kind} in {source}");
                    refused += 1;
                }
                _ => {}
            }
        }
        found.sort();
        let mut expected = expected;
        expected.sort();
        assert_eq!(found, expected, "{source}");
        assert_eq!(refused, 2, "{source}");
    }
}

#[test]
fn optional_parts_can_be_absent() {
    assert!(program("").items.is_empty());
    let source = "fn f() { return; if (a) {} else { b(); } while (c) {} } struct Empty {}";
    let parsed = program(source);
    let Item::Function(function) = &parsed.items[0] else {
        panic!("expected a function");
    };
    assert!(function.return_type.is_none());
    let [
        Statement::Return(empty),
        Statement::If(branch),
        Statement::While(_),
    ] = &function.body.statements[..]
    else {
        panic!("unexpected statements: {:?}", function.body.statements);
    };
    assert!(empty.value.is_none());
    assert_eq!(
        branch
            .else_clause
            .as_ref()
            .map(|e| e.block.statements.len()),
        Some(1)
    );
}

#[test]
fn a_missing_semicolon_is_reported_at_the_next_token() {
    let source = "fn f() { return 1 }";
    let errors = grammar::parse(source).expect_err("missing semicolon");
    assert_eq!(errors[0].byte_span(), 18..19);
    assert!(errors[0].expected.iter().any(|token| token == ";"));
}
