use super::grammar::{
    self, AssignmentValue, BinaryOperator, Expression, Literal, PrimaryExpression, Program,
    Statement, VarKind,
};
use adze::pure_parser::Parser;

fn parse(source: &str) -> adze::pure_parser::ParseResult {
    let mut parser = Parser::new();
    parser.set_language(grammar::language()).unwrap();
    parser.parse_bytes(source.as_bytes())
}

fn program(source: &str) -> Program {
    let parsed = parse(source);
    assert!(parsed.errors.is_empty(), "{source:?}: {:?}", parsed.errors);
    let root = parsed.root.expect("complete input must have a root");
    assert_eq!(root.kind(), "Program");
    assert_eq!((root.start_byte, root.end_byte), (0, source.len()));
    grammar::parse(source).expect("typed extraction")
}

fn number(expression: &Expression) -> &str {
    let Expression::Primary(PrimaryExpression::Literal(Literal::Number(literal))) = expression
    else {
        panic!("expected a numeric literal");
    };
    &literal.value
}

#[test]
fn test_variable_declarations_keep_each_identifier_and_initializer() {
    for (source, expected) in [
        ("let x = 1;", vec![("x", Some("1"))]),
        (
            "let x = 1, y = 2;",
            vec![("x", Some("1")), ("y", Some("2"))],
        ),
        ("var a, b;", vec![("a", None), ("b", None)]),
        ("const answer = 42;", vec![("answer", Some("42"))]),
        (
            "let a=10,b,c=30;",
            vec![("a", Some("10")), ("b", None), ("c", Some("30"))],
        ),
    ] {
        let ast = program(source);
        let [Statement::Variable(declaration)] = ast.statements.as_slice() else {
            panic!("expected one declaration for {source:?}");
        };
        match &declaration.kind {
            VarKind::Var(_) => assert!(source.starts_with("var ")),
            VarKind::Let(_) => assert!(source.starts_with("let ")),
            VarKind::Const(_) => assert!(source.starts_with("const ")),
        }
        let actual: Vec<_> = declaration
            .declarations
            .iter()
            .map(|d| {
                (
                    d.id.name.as_str(),
                    d.init.as_ref().map(|init| number(&init.expression)),
                )
            })
            .collect();
        assert_eq!(actual, expected, "{source:?}");
    }
}

#[test]
fn test_assignment_statements_keep_identifiers_and_associate_to_the_right() {
    for (source, targets, literal) in [
        ("x = 1;", vec!["x"], "1"),
        ("a=b=c=42;", vec!["a", "b", "c"], "42"),
    ] {
        let ast = program(source);
        let [Statement::Assignment(statement)] = ast.statements.as_slice() else {
            panic!("expected one assignment");
        };
        let mut assignment = &statement.assignment;
        let mut actual = Vec::new();
        let value = loop {
            actual.push(assignment.left.name.as_str());
            match &assignment.right {
                AssignmentValue::Assignment(inner) => assignment = inner,
                AssignmentValue::Expression(value) => break value,
            }
        };
        assert_eq!(actual, targets);
        assert_eq!(number(value), literal);
    }
}

#[test]
fn test_assignment_keeps_binary_rhs_and_equality_is_an_expression() {
    let ast = program("let x=1; x = x + 1; x == 2;");
    let [
        Statement::Variable(_),
        Statement::Assignment(write),
        Statement::Expression(compare),
    ] = ast.statements.as_slice()
    else {
        panic!("expected a declaration, an assignment and an equality expression");
    };
    assert_eq!(write.assignment.left.name, "x");
    let AssignmentValue::Expression(Expression::Binary(sum)) = &write.assignment.right else {
        panic!("expected a binary assignment value");
    };
    let Expression::Binary(equality) = &compare.expression else {
        panic!("expected equality to remain an expression");
    };
    assert!(matches!(sum.operator, BinaryOperator::Add(_)));
    assert!(matches!(equality.operator, BinaryOperator::Equal(_)));
    assert_eq!(number(&sum.right), "1");
    assert_eq!(number(&equality.right), "2");
    for operand in [&sum.left, &equality.left] {
        let Expression::Primary(PrimaryExpression::Identifier(id)) = operand else {
            panic!("expected an identifier on the left");
        };
        assert_eq!(id.name, "x");
    }
}

#[test]
fn test_invalid_declarations_and_assignment_targets_report_errors() {
    for source in [
        "let x = 12abc;",
        "let x y;",
        "let a = 1 b = 2;",
        "var a b;",
        "var ,a;",
        "var a,,b;",
        "var a,;",
        "let ;",
        "let a = ;",
        "x = ;",
        "1 = 2;",
        "x + y = z;",
        "x.y = 2;",
        "f() = 2;",
        "let z = x = 2;",
    ] {
        let parsed = parse(source);
        assert!(!parsed.errors.is_empty(), "accepted {source:?}");
        assert!(
            grammar::parse(source).is_err(),
            "extracted a recovered tree for {source:?}"
        );
    }
}

#[test]
fn test_whitespace_variants_parse_without_errors() {
    for source in [";\n", "; ;", ";\r\n", "  ;  ", "; ;\n", ";;", "; ;;"] {
        let result = parse(source);
        assert!(result.root.is_some(), "expected parse root for {source:?}");
        assert!(result.errors.is_empty(), "{source:?}: {:?}", result.errors);
    }
}
