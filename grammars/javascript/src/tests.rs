use super::grammar::{
    self, AdditiveOperator, AssignmentTarget, AssignmentValue, BinaryExpression, EqualityOperator,
    Expression, ExpressionStatement, Identifier, Literal, NumberLiteral, Pattern,
    PostfixExpression, PrimaryExpression, Program, SimpleStatementKind, Statement,
    StatementExpression, StatementList, VarKind, VariableDeclaration,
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

fn statements(program: &Program) -> &[Statement] {
    match &program.body {
        Some(StatementList::Statements {
            statements,
            unterminated: None,
        }) => statements,
        _ => panic!("expected terminated statements"),
    }
}

fn declaration(statement: &Statement) -> &VariableDeclaration {
    let Statement::Simple(simple) = statement else {
        panic!("expected a simple statement");
    };
    let SimpleStatementKind::Variable(declaration) = &simple.kind else {
        panic!("expected a declaration");
    };
    declaration
}

fn expression(statement: &Statement) -> &StatementExpression {
    let Statement::Simple(simple) = statement else {
        panic!("expected a simple statement");
    };
    let SimpleStatementKind::Expression(ExpressionStatement { expression, rest }) = &simple.kind
    else {
        panic!("expected an expression statement");
    };
    assert!(rest.is_empty());
    expression
}

fn primary(expression: &Expression) -> &PrimaryExpression {
    let Expression::Postfix(PostfixExpression::Primary(primary)) = expression else {
        panic!("expected a primary expression");
    };
    primary
}

fn number(expression: &Expression) -> &str {
    let PrimaryExpression::Literal(Literal::Number(NumberLiteral::Decimal(literal))) =
        primary(expression)
    else {
        panic!("expected a decimal literal");
    };
    &literal.value
}

fn assigned_number(value: &AssignmentValue) -> &str {
    let AssignmentValue::Expression(StatementExpression::Operand(operand)) = value else {
        panic!("expected a plain operand");
    };
    number(operand)
}

fn name(pattern: &Pattern) -> &str {
    let Pattern::Identifier(Identifier { name }) = pattern else {
        panic!("expected an identifier");
    };
    name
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
        let [statement] = statements(&ast) else {
            panic!("expected one declaration for {source:?}");
        };
        let declaration = declaration(statement);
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
                    name(&d.target),
                    d.init.as_ref().map(|init| assigned_number(&init.value)),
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
        let [statement] = statements(&ast) else {
            panic!("expected one assignment");
        };
        let StatementExpression::Assignment(outer) = expression(statement) else {
            panic!("expected an assignment");
        };
        let mut assignment = outer;
        let mut actual = Vec::new();
        let value = loop {
            let AssignmentTarget::Identifier(target) = &assignment.left else {
                panic!("expected an identifier target");
            };
            actual.push(target.name.as_str());
            match &assignment.right {
                AssignmentValue::Expression(StatementExpression::Assignment(inner)) => {
                    assignment = inner;
                }
                value => break value,
            }
        };
        assert_eq!(actual, targets);
        assert_eq!(assigned_number(value), literal);
    }
}

#[test]
fn test_assignment_keeps_binary_rhs_and_equality_is_an_expression() {
    let ast = program("let x=1; x = x + 1; x == 2;");
    let [_, write, compare] = statements(&ast) else {
        panic!("expected a declaration, an assignment and an equality expression");
    };
    let StatementExpression::Assignment(write) = expression(write) else {
        panic!("expected an assignment");
    };
    let AssignmentValue::Expression(StatementExpression::Operand(Expression::Binary(sum))) =
        &write.right
    else {
        panic!("expected a binary assignment value");
    };
    let StatementExpression::Operand(Expression::Binary(equality)) = expression(compare) else {
        panic!("expected equality to remain an expression");
    };
    let BinaryExpression::Additive {
        left: addend,
        operator: AdditiveOperator::Add(_),
        right: one,
    } = sum.as_ref()
    else {
        panic!("expected an addition");
    };
    let BinaryExpression::Equality {
        left: compared,
        operator: EqualityOperator::Equal(_),
        right: two,
    } = equality.as_ref()
    else {
        panic!("expected an equality");
    };
    assert_eq!((number(one), number(two)), ("1", "2"));
    for operand in [addend, compared] {
        let PrimaryExpression::Identifier(id) = primary(operand) else {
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
        "f() = 2;",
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
