//! Print a typed Go tree in the notation of `go_ast_outline.go`, which prints
//! the tree of Go's own parser. Equal text means equal structure.

use adze_go::grammar::*;

pub fn source_file(file: &SourceFile) -> String {
    let mut out = format!("(file {}", file.package_clause.name.name);
    for item in &file.declarations {
        out.push('\n');
        out.push_str(&match &item.declaration {
            Declaration::Import(import) => list(
                "import",
                match &import.specs {
                    ImportSpecs::Single(spec) => vec![import_spec(spec)],
                    ImportSpecs::Group(group) => group
                        .specs
                        .iter()
                        .flat_map(|l| each(&l.first, &l.rest, |n| &n.spec, import_spec))
                        .collect(),
                },
            ),
            Declaration::Function(f) => list(
                "func",
                vec![
                    "_".into(),
                    f.name.name.clone(),
                    type_parameters(&f.type_parameters),
                    parameters(&f.parameters),
                    result(f.result.as_ref()),
                    f.body.as_ref().map_or("_".into(), block),
                ],
            ),
            Declaration::Method(f) => list(
                "func",
                vec![
                    parameters(&f.receiver),
                    f.name.name.clone(),
                    type_parameters(&f.type_parameters),
                    parameters(&f.parameters),
                    result(f.result.as_ref()),
                    f.body.as_ref().map_or("_".into(), block),
                ],
            ),
            Declaration::Local(local) => local_declaration(local),
        });
    }
    out.push(')');
    out
}

fn list(head: &str, items: Vec<String>) -> String {
    let mut out = format!("({head}");
    for item in items {
        out.push(' ');
        out.push_str(&item);
    }
    out.push(')');
    out
}

fn each<T, N>(
    first: &T,
    rest: &[N],
    item: impl Fn(&N) -> &T,
    print: impl Fn(&T) -> String,
) -> Vec<String> {
    std::iter::once(first)
        .chain(rest.iter().map(item))
        .map(print)
        .collect()
}

fn import_spec(spec: &ImportSpec) -> String {
    let alias = match &spec.alias {
        None => "_".into(),
        Some(ImportAlias::Dot(_)) => ".".into(),
        Some(ImportAlias::Name(name)) => name.name.clone(),
    };
    list("spec", vec![alias, string(&spec.path)])
}

fn local_declaration(declaration: &LocalDeclaration) -> String {
    match declaration {
        LocalDeclaration::Constant(d) => list(
            "const",
            match &d.specs {
                ConstSpecs::Single(spec) => vec![const_spec(spec)],
                ConstSpecs::Group(group) => group
                    .specs
                    .iter()
                    .flat_map(|l| each(&l.first, &l.rest, |n| &n.spec, const_spec))
                    .collect(),
            },
        ),
        LocalDeclaration::Variable(d) => list(
            "var",
            match &d.specs {
                VarSpecs::Single(spec) => vec![var_spec(spec)],
                VarSpecs::Group(group) => group
                    .specs
                    .iter()
                    .flat_map(|l| each(&l.first, &l.rest, |n| &n.spec, var_spec))
                    .collect(),
            },
        ),
        LocalDeclaration::Type(d) => list(
            "type",
            match &d.specs {
                TypeSpecs::Single(spec) => vec![type_spec(spec)],
                TypeSpecs::Group(group) => group
                    .specs
                    .iter()
                    .flat_map(|l| each(&l.first, &l.rest, |n| &n.spec, type_spec))
                    .collect(),
            },
        ),
    }
}

fn value_spec(
    names: &IdentifierList,
    type_name: Option<&Type>,
    value: Option<&Initializer>,
) -> String {
    list(
        "spec",
        vec![
            identifiers(names),
            type_name.map_or("_".into(), type_),
            value.map_or("()".into(), |v| expressions(&v.values)),
        ],
    )
}

fn const_spec(spec: &ConstSpec) -> String {
    value_spec(&spec.names, spec.type_name.as_ref(), spec.value.as_ref())
}

fn var_spec(spec: &VarSpec) -> String {
    match &spec.binding {
        VarBinding::Typed(typed) => {
            value_spec(&spec.names, Some(&typed.type_name), typed.value.as_ref())
        }
        VarBinding::Inferred(value) => value_spec(&spec.names, None, Some(value)),
    }
}

fn type_spec(spec: &TypeSpec) -> String {
    list(
        "spec",
        vec![
            spec.name.name.clone(),
            type_parameters(&spec.type_parameters),
            if spec.alias.is_some() { "=" } else { "_" }.into(),
            type_(&spec.type_name),
        ],
    )
}

fn identifiers(names: &IdentifierList) -> String {
    let names: Vec<_> = names.names.iter().map(|n| n.name.as_str()).collect();
    format!("({})", names.join(" "))
}

fn field(names: &str, type_name: String, tag: Option<&StringLiteral>) -> String {
    let mut items = vec![names.to_string(), type_name];
    items.extend(tag.map(string));
    list("field", items)
}

fn type_parameters(parameters: &Option<TypeParameters>) -> String {
    parameters.as_ref().map_or("_".into(), |p| {
        list(
            "fields",
            p.groups
                .iter()
                .map(|g| field(&identifiers(&g.names), constraint(&g.constraint), None))
                .collect(),
        )
    })
}

fn constraint(constraint: &Constraint) -> String {
    let mut terms = constraint.terms.iter().map(|term| match term {
        ConstraintTerm::Exact(exact) => type_(exact),
        ConstraintTerm::Underlying(underlying) => {
            list("un", vec!["~".into(), type_(&underlying.type_name)])
        }
    });
    let first = terms.next().unwrap();
    terms.fold(first, |left, right| {
        list("bin", vec!["|".into(), left, right])
    })
}

fn parameters(parameters: &ParameterList) -> String {
    let parameter = |p: &ParameterType| match p {
        ParameterType::Single(single) => type_(single),
        ParameterType::Variadic(variadic) => list("ellipsis", vec![type_(&variadic.element)]),
    };
    list(
        "fields",
        match &parameters.parameters {
            None => vec![],
            Some(Parameters::Named(named)) => named
                .groups
                .iter()
                .map(|g| field(&identifiers(&g.names), parameter(&g.type_name), None))
                .collect(),
            Some(Parameters::Unnamed(unnamed)) => unnamed
                .types
                .iter()
                .map(|t| field("()", parameter(t), None))
                .collect(),
        },
    )
}

fn result(result: Option<&FunctionResult>) -> String {
    match result {
        None => "_".into(),
        Some(FunctionResult::Parameters(list)) => parameters(list),
        Some(FunctionResult::Type(single)) => {
            list("fields", vec![field("()", unparenthesized(single), None)])
        }
    }
}

fn type_(type_name: &Type) -> String {
    match type_name {
        Type::Plain(plain) => unparenthesized(plain),
        Type::Parenthesized(inner) => list("paren", vec![type_(&inner.type_name)]),
    }
}

fn unparenthesized(type_name: &UnparenthesizedType) -> String {
    match type_name {
        UnparenthesizedType::Named(named) => named_type(named),
        UnparenthesizedType::Pointer(pointer) => list("star", vec![type_(&pointer.target)]),
        UnparenthesizedType::Literal(literal) => type_literal(literal),
    }
}

fn named_type(named: &NamedType) -> String {
    let name = match &named.name {
        TypeName::Local(name) => name.name.clone(),
        TypeName::Qualified(q) => list("sel", vec![q.package.name.clone(), q.name.name.clone()]),
    };
    match &named.arguments {
        None => name,
        Some(arguments) => list(
            "index",
            std::iter::once(name)
                .chain(arguments.types.iter().map(type_))
                .collect(),
        ),
    }
}

fn function_type(function: &FunctionType) -> String {
    let (inputs, output) = match &function.signature {
        Signature::Returning(signature) => (&signature.parameters, Some(&*signature.result)),
        Signature::Plain(parameters) => (parameters, None),
    };
    list("functype", vec![parameters(inputs), result(output)])
}

fn type_literal(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::Slice(slice) => list("array", vec!["_".into(), type_(&slice.element)]),
        TypeLiteral::Array(array) => {
            let length = match &array.length {
                ArrayLength::Inferred(_) => "...".into(),
                ArrayLength::Fixed(length) => expression(length),
            };
            list("array", vec![length, type_(&array.element)])
        }
        TypeLiteral::Map(map) => list("map", vec![type_(&map.key), type_(&map.value)]),
        TypeLiteral::Channel(channel) => match &channel.element {
            ChannelElement::Any(element) => list("chan", vec!["both".into(), type_(element)]),
            ChannelElement::SendOnly(send) => {
                list("chan", vec!["send".into(), type_(&send.element)])
            }
        },
        TypeLiteral::Receive(channel) => list("chan", vec!["recv".into(), type_(&channel.element)]),
        TypeLiteral::Function(function) => function_type(function),
        TypeLiteral::Struct(structure) => list(
            "struct",
            structure
                .fields
                .iter()
                .flat_map(|l| each(&l.first, &l.rest, |n| &n.field, struct_field))
                .collect(),
        ),
        TypeLiteral::Interface(interface) => list(
            "interface",
            interface
                .elements
                .iter()
                .flat_map(|l| each(&l.first, &l.rest, |n| &n.element, interface_element))
                .collect(),
        ),
    }
}

fn struct_field(declared: &StructField) -> String {
    let tag = declared.tag.as_ref();
    match &declared.declaration {
        FieldDeclaration::Named(named) => {
            field(&identifiers(&named.names), type_(&named.type_name), tag)
        }
        FieldDeclaration::Embedded(embedded) => {
            let type_name = match &embedded.type_name {
                EmbeddedType::Value(named) => named_type(named),
                EmbeddedType::Pointer(pointer) => list("star", vec![named_type(&pointer.target)]),
            };
            field("()", type_name, tag)
        }
    }
}

fn interface_element(element: &InterfaceElement) -> String {
    match element {
        InterfaceElement::Method(method) => {
            let signature = list(
                "functype",
                vec![
                    parameters(&method.parameters),
                    result(method.result.as_ref()),
                ],
            );
            field(&format!("({})", method.name.name), signature, None)
        }
        InterfaceElement::Constraint(terms) => field("()", constraint(terms), None),
    }
}

fn block(block: &Block) -> String {
    list("block", statements(block.statements.as_deref()))
}

fn statements(statements: Option<&StatementList>) -> Vec<String> {
    statements.map_or(vec![], |l| {
        each(&l.first, &l.rest, |n| &n.statement, statement)
    })
}

fn statement(node: &Statement) -> String {
    let branch = |word: &str, label: Option<&Identifier>| {
        list(
            "branch",
            vec![word.into(), label.map_or("_".into(), |l| l.name.clone())],
        )
    };
    match node {
        Statement::Declaration(declaration) => list("decl", vec![local_declaration(declaration)]),
        Statement::Simple(simple) => simple_statement(simple),
        Statement::Return(r) => list("return", r.values.as_ref().map_or(vec![], each_expression)),
        Statement::If(node) => if_statement(node),
        Statement::For(node) => for_statement(node),
        Statement::Switch(node) => {
            let (initializer, kind) = match &node.header {
                SwitchHeader::Plain(kind) => ("_".into(), kind),
                SwitchHeader::Initialized(both) => {
                    (simple_statement(&both.initializer.statement), &both.kind)
                }
            };
            switch(initializer, kind)
        }
        Statement::Select(select) => list(
            "select",
            select
                .clauses
                .iter()
                .map(|clause| {
                    let guard = match &clause.guard {
                        CommunicationGuard::Case(case) => simple_statement(&case.statement),
                        CommunicationGuard::Default(_) => "default".into(),
                    };
                    clause_(guard, clause.statements.as_deref())
                })
                .collect(),
        ),
        Statement::Go(node) => list("go", vec![expression(&node.call)]),
        Statement::Defer(node) => list("defer", vec![expression(&node.call)]),
        Statement::Block(node) => block(node),
        Statement::Labeled(node) => list(
            "label",
            vec![node.label.name.clone(), statement(&node.statement)],
        ),
        Statement::Break(node) => branch("break", node.label.as_ref()),
        Statement::Continue(node) => branch("continue", node.label.as_ref()),
        Statement::Goto(node) => branch("goto", Some(&node.label)),
        Statement::Fallthrough(_) => branch("fallthrough", None),
    }
}

fn clause_(guard: String, body: Option<&StatementList>) -> String {
    list(
        "clause",
        std::iter::once(guard).chain(statements(body)).collect(),
    )
}

fn if_statement(node: &IfStatement) -> String {
    let (initializer, condition) = match &node.header {
        IfHeader::Condition(condition) => ("_".into(), condition),
        IfHeader::Initialized(both) => (
            simple_statement(&both.initializer.statement),
            &both.condition,
        ),
    };
    let otherwise = match node.else_clause.as_ref().map(|clause| &clause.body) {
        None => "_".into(),
        Some(ElseBody::If(node)) => if_statement(node),
        Some(ElseBody::Block(node)) => block(node),
    };
    list(
        "if",
        vec![
            initializer,
            expression(condition),
            block(&node.body),
            otherwise,
        ],
    )
}

fn for_statement(node: &ForStatement) -> String {
    let body = block(&node.body);
    let plain = |init: String, condition: String, post: String| {
        list("for", vec![init, condition, post, body.clone()])
    };
    match &node.header {
        None => plain("_".into(), "_".into(), "_".into()),
        Some(ForHeader::Condition(condition)) => {
            plain("_".into(), expression(condition), "_".into())
        }
        Some(ForHeader::Clause(clause)) => plain(
            match &clause.initializer {
                ForInitializer::Missing => "_".into(),
                ForInitializer::Present(initializer) => simple_statement(&initializer.statement),
            },
            match &clause.condition {
                ForCondition::Missing => "_".into(),
                ForCondition::Present(present) => expression(&present.condition),
            },
            clause.post.as_ref().map_or("_".into(), simple_statement),
        ),
        Some(ForHeader::Range(range)) => {
            let (targets, operator) = match &range.target {
                None => ("()".into(), "_"),
                Some(RangeTarget::Define(define)) => (expressions(&define.names), ":="),
                Some(RangeTarget::Assign(assign)) => (expressions(&assign.targets), "="),
            };
            list(
                "range",
                vec![targets, operator.into(), expression(&range.value), body],
            )
        }
    }
}

fn switch(initializer: String, kind: &SwitchKind) -> String {
    match kind {
        SwitchKind::Expression(node) => {
            let mut items = vec![
                initializer,
                node.value.as_ref().map_or("_".into(), expression),
            ];
            items.extend(node.clauses.iter().map(|clause| {
                let guard = match &clause.guard {
                    ExpressionCaseGuard::Case(case) => expressions(&case.values),
                    ExpressionCaseGuard::Default(_) => "default".into(),
                };
                clause_(guard, clause.statements.as_deref())
            }));
            list("switch", items)
        }
        SwitchKind::Type(node) => {
            let guard = |value: &TypeSwitchValue| {
                list("assert", vec![primary(&value.value), "type".into()])
            };
            let mut items = vec![
                initializer,
                match &node.guard {
                    TypeSwitchGuard::Bound(bound) => list(
                        "assign",
                        vec![
                            ":=".into(),
                            expressions(&bound.name),
                            format!("({})", guard(&bound.value)),
                        ],
                    ),
                    TypeSwitchGuard::Plain(value) => list("expr", vec![guard(value)]),
                },
            ];
            items.extend(node.clauses.iter().map(|clause| {
                let guard = match &clause.guard {
                    TypeCaseGuard::Case(case) => {
                        format!(
                            "({})",
                            case.types.iter().map(type_).collect::<Vec<_>>().join(" ")
                        )
                    }
                    TypeCaseGuard::Default(_) => "default".into(),
                };
                clause_(guard, clause.statements.as_deref())
            }));
            list("typeswitch", items)
        }
    }
}

fn simple_statement(node: &SimpleStatement) -> String {
    match node {
        SimpleStatement::Expression(value) => list("expr", vec![expression(value)]),
        SimpleStatement::Send(send) => list(
            "send",
            vec![expression(&send.channel), expression(&send.value)],
        ),
        SimpleStatement::Increment(step) => {
            list("incdec", vec!["++".into(), expression(&step.operand)])
        }
        SimpleStatement::Decrement(step) => {
            list("incdec", vec!["--".into(), expression(&step.operand)])
        }
        SimpleStatement::Assignment(assign) => {
            let operator = match assign.operator {
                AssignmentOperator::Assign => "=",
                AssignmentOperator::Add => "+=",
                AssignmentOperator::Subtract => "-=",
                AssignmentOperator::Multiply => "*=",
                AssignmentOperator::Divide => "/=",
                AssignmentOperator::Remainder => "%=",
                AssignmentOperator::BitAnd => "&=",
                AssignmentOperator::BitOr => "|=",
                AssignmentOperator::BitXor => "^=",
                AssignmentOperator::ShiftLeft => "<<=",
                AssignmentOperator::ShiftRight => ">>=",
                AssignmentOperator::BitClear => "&^=",
            };
            list(
                "assign",
                vec![
                    operator.into(),
                    expressions(&assign.targets),
                    expressions(&assign.values),
                ],
            )
        }
        SimpleStatement::ShortVariable(define) => list(
            "assign",
            vec![
                ":=".into(),
                expressions(&define.names),
                expressions(&define.values),
            ],
        ),
    }
}

fn each_expression(values: &ExpressionList) -> Vec<String> {
    values.expressions.iter().map(expression).collect()
}

fn expressions(values: &ExpressionList) -> String {
    format!("({})", each_expression(values).join(" "))
}

fn expression(node: &Expression) -> String {
    let binary = |operator: &str, left: &Expression, right: &Expression| {
        list(
            "bin",
            vec![operator.into(), expression(left), expression(right)],
        )
    };
    match node {
        Expression::Or(l, _, r) => binary("||", l, r),
        Expression::And(l, _, r) => binary("&&", l, r),
        Expression::Equal(l, _, r) => binary("==", l, r),
        Expression::NotEqual(l, _, r) => binary("!=", l, r),
        Expression::Less(l, _, r) => binary("<", l, r),
        Expression::LessEqual(l, _, r) => binary("<=", l, r),
        Expression::Greater(l, _, r) => binary(">", l, r),
        Expression::GreaterEqual(l, _, r) => binary(">=", l, r),
        Expression::Add(l, _, r) => binary("+", l, r),
        Expression::Subtract(l, _, r) => binary("-", l, r),
        Expression::BitOr(l, _, r) => binary("|", l, r),
        Expression::BitXor(l, _, r) => binary("^", l, r),
        Expression::Multiply(l, _, r) => binary("*", l, r),
        Expression::Divide(l, _, r) => binary("/", l, r),
        Expression::Remainder(l, _, r) => binary("%", l, r),
        Expression::ShiftLeft(l, _, r) => binary("<<", l, r),
        Expression::ShiftRight(l, _, r) => binary(">>", l, r),
        Expression::BitAnd(l, _, r) => binary("&", l, r),
        Expression::BitClear(l, _, r) => binary("&^", l, r),
        Expression::Unary(unary) => {
            let operand = expression(&unary.operand);
            let operator = match unary.operator {
                UnaryOperator::Plus => "+",
                UnaryOperator::Negate => "-",
                UnaryOperator::Not => "!",
                UnaryOperator::Complement => "^",
                UnaryOperator::AddressOf => "&",
                UnaryOperator::Receive => "<-",
                UnaryOperator::Dereference => return list("star", vec![operand]),
            };
            list("un", vec![operator.into(), operand])
        }
        Expression::Primary(node) => primary(node),
        Expression::Type(literal) => type_literal(literal),
    }
}

fn primary(node: &PrimaryExpression) -> String {
    match node {
        PrimaryExpression::Name(name) => name.name.clone(),
        PrimaryExpression::Literal(value) => match value {
            Literal::Integer(integer) => match integer {
                IntegerLiteral::Decimal(n) => &n.value,
                IntegerLiteral::Hexadecimal(n) => &n.value,
                IntegerLiteral::Octal(n) => &n.value,
                IntegerLiteral::Binary(n) => &n.value,
            }
            .clone(),
            Literal::Float(FloatLiteral::Decimal(n)) => n.value.clone(),
            Literal::Float(FloatLiteral::Hexadecimal(n)) => n.value.clone(),
            Literal::Imaginary(n) => n.value.clone(),
            Literal::String(s) => string(s),
            Literal::Rune(r) => r.value.clone(),
        },
        PrimaryExpression::Function(function) => list(
            "funclit",
            vec![function_type(&function.signature), block(&function.body)],
        ),
        PrimaryExpression::Composite(composite) => {
            let type_name = match &composite.type_name {
                CompositeType::Named(named) => primary(named),
                CompositeType::Literal(literal) => type_literal(literal),
            };
            literal_value(type_name, &composite.value)
        }
        PrimaryExpression::Parenthesized(inner) => {
            list("paren", vec![expression(&inner.expression)])
        }
        PrimaryExpression::Selector(selector) => list(
            "sel",
            vec![primary(&selector.operand), selector.field.name.clone()],
        ),
        PrimaryExpression::Subscript(node) => {
            let operand = primary(&node.operand);
            match &node.subscript {
                Subscript::Index(index) => list(
                    "index",
                    std::iter::once(operand)
                        .chain(each_expression(&index.arguments))
                        .collect(),
                ),
                Subscript::Slice(slice) => {
                    let bound = |b: Option<&Expression>| b.map_or("_".into(), expression);
                    list(
                        "slice",
                        vec![
                            operand,
                            bound(slice.low.as_ref()),
                            bound(slice.high.as_ref()),
                            bound(slice.capacity.as_ref().map(|c| &c.value)),
                        ],
                    )
                }
            }
        }
        PrimaryExpression::TypeAssertion(node) => list(
            "assert",
            vec![primary(&node.operand), type_(&node.type_name)],
        ),
        PrimaryExpression::Call(call) => {
            let mut items = vec![primary(&call.function)];
            items.extend(call.arguments.iter().flat_map(each_expression));
            items.extend(call.spread.map(|()| "...".into()));
            list("call", items)
        }
        PrimaryExpression::Conversion(node) => list(
            "call",
            vec![type_literal(&node.type_name), expression(&node.operand)],
        ),
    }
}

fn literal_value(type_name: String, value: &LiteralValue) -> String {
    let element = |value: &ElementValue| match value {
        ElementValue::Expression(value) => expression(value),
        ElementValue::Literal(value) => literal_value("_".into(), value),
    };
    let mut items = vec![type_name];
    items.extend(value.elements.iter().map(|item| match item {
        LiteralElement::Keyed(keyed) => {
            list("kv", vec![element(&keyed.key), element(&keyed.value)])
        }
        LiteralElement::Value(value) => element(value),
    }));
    list("lit", items)
}

fn string(literal: &StringLiteral) -> String {
    match literal {
        StringLiteral::Interpreted(s) => s.value.clone(),
        StringLiteral::Raw(s) => s.value.clone(),
    }
}
