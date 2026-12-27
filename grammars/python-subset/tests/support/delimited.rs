//! Public Python subset regressions for whitespace inside paired delimiters.
use super::{ParseOutcome, parse, py, selected};
use py::{CompoundStatement, Expression, PrimaryExpression, SimpleStmt, Statement};

fn check(source: &str, assert_values: impl Fn(&py::Module)) {
    let raw = selected(|| parse(source)).unwrap_or_else(|error| panic!("{source:?}: {error}"));
    assert_eq!(raw.kind(), "Module");
    assert!(!raw.has_error());
    let document = selected(|| py::parse_document(source)).unwrap();
    assert_eq!(document.outcome(), ParseOutcome::Complete, "{source:?}");
    assert_eq!(document.source_bytes(), source.as_bytes());
    assert!(document.diagnostics().is_empty());
    let direct = selected(|| py::parse(source)).unwrap();
    assert_values(&direct);
    assert_values(&document.ast::<py::Module>().unwrap());
}

fn identifier(value: &Expression) -> &str {
    let Expression::Primary(PrimaryExpression::Identifier(id)) = value else {
        panic!("expected an identifier");
    };
    &id.name
}

fn assignment(statements: &[Statement]) -> &Expression {
    let [Statement::Simple(statement)] = statements else {
        panic!("expected a single simple statement");
    };
    let SimpleStmt::Assignment(assignment) = &statement.statement else {
        panic!("expected an assignment");
    };
    assert_eq!(identifier(&assignment.target), "x");
    &assignment.value
}

fn sum(value: &Expression, left: &str, right: &str) {
    let Expression::Binary(binary) = value else {
        panic!("expected a sum")
    };
    assert_eq!(identifier(&binary.left), left);
    assert!(matches!(binary.operator, py::BinaryOperator::Add(_)));
    assert_eq!(identifier(&binary.right), right);
}

fn nested_list(mut value: &Expression, depth: usize) {
    for _ in 0..depth {
        let Expression::Primary(PrimaryExpression::List(list)) = value else {
            panic!("expected a list")
        };
        let [item] = list.elements.as_slice() else {
            panic!("one element per list")
        };
        value = item;
    }
    sum(value, "i", "j");
}

#[test]
fn whitespace_before_an_operator_does_not_end_a_collection() {
    for source in [
        "x = [i+j]\n",
        "x = [i + j]\n",
        "x = [ i + j ]\n",
        "x = [i  +  j]\n",
        "x = [i\t+\tj]\n",
        "x = [\n  i + j\n]\n",
    ] {
        check(source, |module| {
            nested_list(assignment(&module.statements), 1)
        });
    }
    check("x = [[[[[i + j]]]]]\n", |module| {
        nested_list(assignment(&module.statements), 5)
    });
    check("x = (i + j)\n", |module| {
        let Expression::Primary(PrimaryExpression::Tuple(tuple)) = assignment(&module.statements)
        else {
            panic!("expected the subset's parenthesized expression")
        };
        let [item] = tuple.elements.as_slice() else {
            panic!("one expression")
        };
        sum(item, "i", "j");
    });
    check("x = {i: j + k}\n", |module| {
        let Expression::Primary(PrimaryExpression::Dict(dict)) = assignment(&module.statements)
        else {
            panic!("expected a dictionary")
        };
        let [item] = dict.items.as_slice() else {
            panic!("one entry")
        };
        assert_eq!(identifier(&item.key), "i");
        sum(&item.value, "j", "k");
    });
}

#[test]
fn a_comma_after_whitespace_still_separates_values() {
    check("x = [ α + β , γ ]\r\n", |module| {
        let Expression::Primary(PrimaryExpression::List(list)) = assignment(&module.statements)
        else {
            panic!("expected a list")
        };
        let [addition, last] = list.elements.as_slice() else {
            panic!("two elements")
        };
        sum(addition, "α", "β");
        assert_eq!(identifier(last), "γ");
    });
    check("x = f( i + j , k )\n", |module| {
        let Expression::Call(call) = assignment(&module.statements) else {
            panic!("expected a call")
        };
        assert_eq!(identifier(&call.function), "f");
        let [addition, last] = call.arguments.args.as_slice() else {
            panic!("two arguments")
        };
        sum(addition, "i", "j");
        assert_eq!(identifier(last), "k");
    });
    check("def f( a , b ): pass\n", |module| {
        let [Statement::Compound(CompoundStatement::Function(function))] =
            module.statements.as_slice()
        else {
            panic!("expected a function")
        };
        let [first, second] = function.parameters.params.as_slice() else {
            panic!("two parameters")
        };
        assert_eq!(
            (first.name.name.as_str(), second.name.name.as_str()),
            ("a", "b")
        );
    });
    check("class C( A , B ): pass\n", |module| {
        let [Statement::Compound(CompoundStatement::Class(class))] = module.statements.as_slice()
        else {
            panic!("expected a class")
        };
        let [first, second] = class.bases.as_ref().unwrap().bases.as_slice() else {
            panic!("two bases")
        };
        assert_eq!((identifier(first), identifier(second)), ("A", "B"));
    });
    check("x = [ ]\n", |module| {
        let Expression::Primary(PrimaryExpression::List(list)) = assignment(&module.statements)
        else {
            panic!("expected a list")
        };
        assert!(list.elements.is_empty());
    });
    for (source, present) in [("class C: pass\n", false), ("class C( ): pass\n", true)] {
        check(source, |module| {
            let [Statement::Compound(CompoundStatement::Class(class))] =
                module.statements.as_slice()
            else {
                panic!("expected a class")
            };
            assert_eq!(class.bases.is_some(), present);
            if let Some(bases) = &class.bases {
                assert!(bases.bases.is_empty());
            }
        });
    }
}

fn block(suite: &py::Suite) -> &[Statement] {
    let py::Suite::Block(block) = suite else {
        panic!("expected multiline body")
    };
    &block.body.statements
}

#[test]
fn unchanged_nested_fixture_keeps_the_inner_assignment() {
    let source = include_str!("../../../../golden-tests/python/fixtures/deeply_nested.py");
    check(source, |module| {
        let mut body = module.statements.as_slice();
        for name in ["a", "b", "c", "d", "e"] {
            let [Statement::Compound(CompoundStatement::Function(function))] = body else {
                panic!("expected function {name} in {} statements", body.len());
            };
            assert_eq!(function.name.name, name);
            assert!(function.parameters.params.is_empty());
            body = block(&function.body);
        }
        for _ in 0..3 {
            let [Statement::Compound(CompoundStatement::If(branch))] = body else {
                panic!("expected if in {} statements", body.len());
            };
            assert!(matches!(
                branch.condition,
                Expression::Primary(PrimaryExpression::Literal(py::Literal::Boolean(
                    py::BooleanLiteral::True(_)
                )))
            ));
            body = block(&branch.body);
        }
        for name in ["i", "j"] {
            let [Statement::Compound(CompoundStatement::For(loop_))] = body else {
                panic!("expected loop {name} in {} statements", body.len());
            };
            assert_eq!(loop_.target.name, name);
            let Expression::Call(range) = &loop_.iter else {
                panic!("range call")
            };
            assert_eq!(identifier(&range.function), "range");
            let [Expression::Primary(PrimaryExpression::Literal(py::Literal::Number(bound)))] =
                range.arguments.args.as_slice()
            else {
                panic!("one numeric argument")
            };
            assert_eq!(bound.value, "10");
            body = block(&loop_.body);
        }
        let [first, Statement::Simple(last)] = body else {
            panic!("assignment and return")
        };
        nested_list(assignment(std::slice::from_ref(first)), 5);
        let SimpleStmt::Return(ret) = &last.statement else {
            panic!("expected return")
        };
        assert_eq!(identifier(ret.value.as_ref().unwrap()), "x");
    });
}

#[test]
fn whitespace_does_not_supply_an_operator_operand_or_close_token() {
    for suffix in ["\0", "😀"] {
        let prefix = "x = [ α + β , γ ]";
        let source = format!("{prefix}{suffix}");
        super::assert_failed_once(&source, prefix.len()..source.len());
    }
    for source in [
        "x = [i + ]\n",
        "x = [i j]\n",
        "x = f( a , , b )\n",
        "x = [i + j \n",
    ] {
        assert!(selected(|| parse(source)).is_err(), "{source:?}");
        assert!(selected(|| py::parse(source)).is_err(), "{source:?}");
        let document = selected(|| py::parse_document(source)).unwrap();
        assert_ne!(document.outcome(), ParseOutcome::Complete, "{source:?}");
        assert!(document.ast::<py::Module>().is_err());
        assert!(!document.diagnostics().is_empty());
    }
}
