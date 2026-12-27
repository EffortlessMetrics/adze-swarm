//! Prints a typed program as one compact expression per statement, so that a
//! test can state the whole expected grouping as text.

use adze_javascript::grammar::*;

pub fn render(program: &Program) -> String {
    list(&program.body).collect::<Vec<_>>().join("\n")
}

fn node(name: &str, parts: impl IntoIterator<Item = String>) -> String {
    let mut out = format!("({name}");
    for part in parts {
        out.push(' ');
        out.push_str(&part);
    }
    out.push(')');
    out
}

fn list(body: &[Statement]) -> impl Iterator<Item = String> + '_ {
    body.iter().map(statement)
}

fn block(body: &BlockStatement) -> String {
    node("block", list(&body.body))
}

fn statement(value: &Statement) -> String {
    match value {
        Statement::Simple(s) => simple(&s.kind),
        Statement::Jump(s) => node(
            match s.keyword {
                JumpKeyword::Return(_) => "return",
                JumpKeyword::Break(_) => "break",
                JumpKeyword::Continue(_) => "continue",
            },
            [],
        ),
        Statement::Function(f) => function_declaration(f),
        Statement::Class(c) => class_declaration(c),
        Statement::If(IfStatement::If {
            condition,
            consequent,
            ..
        }) => node("if", [values(condition), statement(consequent)]),
        Statement::If(IfStatement::IfElse {
            condition,
            consequent,
            alternate,
            ..
        }) => node(
            "if",
            [
                values(condition),
                statement(consequent),
                statement(alternate),
            ],
        ),
        Statement::For(s) => node(
            "for",
            [
                match &s.init {
                    None => "_".into(),
                    Some(ForInit::Variable(v)) => variable(v),
                    Some(ForInit::Expression(e)) => sequence(e),
                },
                s.test.as_ref().map_or("_".into(), values),
                s.update.as_ref().map_or("_".into(), sequence),
                statement(&s.body),
            ],
        ),
        Statement::ForIn(s) => {
            let (name, source) = match &s.source {
                ForInSource::In(source) => ("for-in", values(&source.object)),
                ForInSource::Of(source) => ("for-of", assigned(&source.iterable)),
            };
            node(name, [binding(&s.left), source, statement(&s.body)])
        }
        Statement::ForAwait(s) => node(
            "for-await",
            [binding(&s.left), assigned(&s.right), statement(&s.body)],
        ),
        Statement::While(s) => node("while", [values(&s.condition), statement(&s.body)]),
        Statement::Switch(s) => node(
            "switch",
            [values(&s.value)]
                .into_iter()
                .chain(s.cases.iter().map(|case| {
                    let label = match &case.label {
                        SwitchLabel::Case(c) => values(&c.test),
                        SwitchLabel::Default(_) => "default".into(),
                    };
                    node("case", [label].into_iter().chain(list(&case.body)))
                })),
        ),
        Statement::Try(s) => {
            let finally = |f: &FinallyClause| node("finally", [block(&f.body)]);
            let mut parts = vec![block(&s.body)];
            match &s.handler {
                TryHandler::Finally(f) => parts.push(finally(f)),
                TryHandler::Catch(c) => {
                    parts.push(node(
                        "catch",
                        c.parameter
                            .iter()
                            .map(|p| pattern(&p.pattern))
                            .chain([block(&c.body)]),
                    ));
                    parts.extend(c.finally.iter().map(finally));
                }
            }
            node("try", parts)
        }
        Statement::Labeled(s) => node("label", [s.label.name.clone(), statement(&s.statement)]),
        Statement::Block(b) => block(b),
        Statement::ExportDeclaration(e) => match &e.item {
            ExportedDeclaration::Function(f) => node("export", [function_declaration(f)]),
            ExportedDeclaration::Class(c) => node("export", [class_declaration(c)]),
            ExportedDeclaration::Default(d) => node(
                "export-default",
                [match &d.value {
                    DefaultDeclaration::Function(f) => function(f),
                    DefaultDeclaration::Class(c) => class(c),
                }],
            ),
        },
        Statement::Empty(_) => "(empty)".into(),
    }
}

fn module_name(name: &ModuleName) -> String {
    match name {
        ModuleName::Identifier(i) => i.name.clone(),
        ModuleName::String(s) => string(s),
    }
}

fn specifiers(list: Option<&ModuleSpecifierList>) -> Vec<String> {
    let one = |s: &ModuleSpecifier| {
        let name = module_name(&s.name);
        let alias = s
            .alias
            .as_ref()
            .map_or(name.clone(), |a| module_name(&a.name));
        node("name", [name, alias])
    };
    match list {
        None => Vec::new(),
        Some(ModuleSpecifierList::Only(s)) => vec![one(s)],
        Some(ModuleSpecifierList::Items { items, last }) => items
            .iter()
            .map(|item| &item.specifier)
            .chain(last)
            .map(one)
            .collect(),
    }
}

fn binding(left: &ForBinding) -> String {
    match left {
        ForBinding::Declaration(d) => node(var_kind(&d.kind), [pattern(&d.target)]),
        ForBinding::Target(t) => target(t),
        ForBinding::Object(o) => object(o),
    }
}

fn var_kind(kind: &VarKind) -> &'static str {
    match kind {
        VarKind::Var(_) => "var",
        VarKind::Let(_) => "let",
        VarKind::Const(_) => "const",
    }
}

fn variable(v: &VariableDeclaration) -> String {
    node(
        var_kind(&v.kind),
        v.declarations
            .iter()
            .map(|d| defaulted(pattern(&d.target), d.init.as_ref())),
    )
}

fn defaulted(target: String, init: Option<&Initializer>) -> String {
    match init {
        None => target,
        Some(init) => node("=", [target, assigned(&init.value)]),
    }
}

fn simple(kind: &SimpleStatementKind) -> String {
    let label = |l: &Option<Identifier>| l.as_ref().map(|l| l.name.clone());
    match kind {
        SimpleStatementKind::Expression(e) => sequence(e),
        SimpleStatementKind::Variable(v) => variable(v),
        SimpleStatementKind::Return(r) => node("return", r.value.as_ref().map(values)),
        SimpleStatementKind::Throw(t) => node("throw", [values(&t.value)]),
        SimpleStatementKind::Break(b) => node("break", label(&b.label)),
        SimpleStatementKind::Continue(c) => node("continue", label(&c.label)),
        SimpleStatementKind::DoWhile(s) => node("do", [statement(&s.body), values(&s.condition)]),
        SimpleStatementKind::Import(i) => {
            let mut parts = Vec::new();
            if let Some(clause) = &i.clause {
                match &clause.bindings {
                    ImportBindings::Default(d) => parts.push(node("default", [d.name.clone()])),
                    ImportBindings::Namespace(n) => parts.push(node("*", [n.local.name.clone()])),
                    ImportBindings::Named(n) => parts.extend(specifiers(n.list.as_ref())),
                    ImportBindings::DefaultAndNamespace(n) => {
                        parts.push(node("default", [n.default.name.clone()]));
                        parts.push(node("*", [n.namespace.local.name.clone()]));
                    }
                    ImportBindings::DefaultAndNamed(n) => {
                        parts.push(node("default", [n.default.name.clone()]));
                        parts.extend(specifiers(n.named.list.as_ref()));
                    }
                }
            }
            parts.push(string(&i.source));
            node("import", parts)
        }
        SimpleStatementKind::Export(e) => match &e.item {
            ExportItem::Variable(v) => node("export", [variable(v)]),
            ExportItem::Named(n) => node(
                "export",
                specifiers(n.list.as_ref())
                    .into_iter()
                    .chain(n.source.iter().map(|s| string(&s.path))),
            ),
            ExportItem::All(a) => node(
                "export*",
                a.alias
                    .iter()
                    .map(|a| module_name(&a.name))
                    .chain([string(&a.source.path)]),
            ),
            ExportItem::Default(d) => node(
                "export-default",
                [match &d.value {
                    DefaultValue::Object(o) => object(o),
                    DefaultValue::Expression(e) => expression(e),
                }],
            ),
        },
    }
}

fn sequence(e: &ExpressionStatement) -> String {
    comma(expression(&e.expression), &e.rest)
}

fn values(s: &Sequence) -> String {
    comma(assigned(&s.first), &s.rest)
}

fn comma(first: String, rest: &[SequenceItem]) -> String {
    if rest.is_empty() {
        first
    } else {
        node(
            ",",
            [first]
                .into_iter()
                .chain(rest.iter().map(|item| assigned(&item.expression))),
        )
    }
}

fn pattern(p: &Pattern) -> String {
    match p {
        Pattern::Identifier(i) => i.name.clone(),
        Pattern::Object(o) => {
            let property = |p: &PatternProperty| match p {
                PatternProperty::Shorthand(s) => node(
                    "prop",
                    [
                        s.name.name.clone(),
                        defaulted(s.name.name.clone(), s.default.as_ref()),
                    ],
                ),
                PatternProperty::KeyValue(k) => {
                    node("prop", [property_name(&k.key), element(&k.value)])
                }
            };
            let last = |l: &ObjectPatternLast| match l {
                ObjectPatternLast::Property(p) => property(p),
                ObjectPatternLast::Rest(r) => rest(r),
            };
            let parts = match &o.list {
                None => Vec::new(),
                Some(ObjectPatternList::Only(l)) => vec![last(l)],
                Some(ObjectPatternList::Items { items, last: end }) => items
                    .iter()
                    .map(|i| property(&i.property))
                    .chain(end.iter().map(last))
                    .collect(),
            };
            node("object", parts)
        }
        Pattern::Array(a) => {
            let parts = match &a.list {
                None => Vec::new(),
                Some(ArrayPatternList::Only(l)) => vec![pattern_last(l)],
                Some(ArrayPatternList::Items { items, last }) => items
                    .iter()
                    .map(|i| i.element.as_ref().map_or("_".into(), element))
                    .chain(last.iter().map(pattern_last))
                    .collect(),
            };
            node("array", parts)
        }
    }
}

fn element(e: &BindingElement) -> String {
    defaulted(pattern(&e.target), e.default.as_ref())
}

fn rest(r: &RestPattern) -> String {
    node("...", [pattern(&r.target)])
}

fn pattern_last(l: &PatternLast) -> String {
    match l {
        PatternLast::Element(e) => element(e),
        PatternLast::Rest(r) => rest(r),
    }
}

fn parameters(p: &FormalParameters) -> String {
    let parts: Vec<_> = match &p.list {
        None => Vec::new(),
        Some(FormalParameterList::Only(l)) => vec![pattern_last(l)],
        Some(FormalParameterList::Items { items, last }) => items
            .iter()
            .map(|i| element(&i.parameter))
            .chain(last.iter().map(pattern_last))
            .collect(),
    };
    node("params", parts)
}

fn function_name(is_async: bool, generator: bool) -> &'static str {
    match (is_async, generator) {
        (false, false) => "function",
        (true, false) => "async-function",
        (false, true) => "function*",
        (true, true) => "async-function*",
    }
}

fn function_declaration(f: &FunctionDeclaration) -> String {
    node(
        function_name(f.is_async.is_some(), f.generator.is_some()),
        [
            f.name.name.clone(),
            parameters(&f.parameters),
            block(&f.body),
        ],
    )
}

fn function(f: &FunctionExpression) -> String {
    node(
        function_name(f.is_async.is_some(), f.generator.is_some()),
        [
            f.name.as_ref().map_or("_".into(), |n| n.name.clone()),
            parameters(&f.parameters),
            block(&f.body),
        ],
    )
}

fn class_parts(
    name: Option<&Identifier>,
    base: Option<&ClassHeritage>,
    body: &ClassBody,
) -> String {
    let member = |prefix: &str, e: &ClassElement| match e {
        ClassElement::Method(m) => method(prefix, m),
        ClassElement::Field(f) => node(
            &format!("{prefix}field"),
            [property_name(&f.name)]
                .into_iter()
                .chain(f.init.iter().map(|i| assigned(&i.value))),
        ),
    };
    node(
        "class",
        [
            name.map_or("_".into(), |n| n.name.clone()),
            base.map_or("_".into(), |b| postfix(&b.superclass)),
        ]
        .into_iter()
        .chain(body.members.iter().filter_map(|m| match m {
            ClassMember::Instance(e) => Some(member("", e)),
            ClassMember::Static(s) => Some(member("static-", &s.element)),
            ClassMember::StaticBlock(b) => Some(node("static", [block(&b.body)])),
            ClassMember::Empty(_) => None,
        })),
    )
}

fn class_declaration(c: &ClassDeclaration) -> String {
    class_parts(Some(&c.name), c.heritage.as_ref(), &c.body)
}

fn class(c: &ClassExpression) -> String {
    class_parts(c.name.as_ref(), c.heritage.as_ref(), &c.body)
}

fn method(prefix: &str, m: &MethodDefinition) -> String {
    let (kind, m) = match m {
        MethodDefinition::Plain(m) => ("method", m),
        MethodDefinition::Modified(m) => (
            match &m.modifier {
                MethodModifier::Get(_) | MethodModifier::GetBeforeLineBreak(_) => "get",
                MethodModifier::Set(_) | MethodModifier::SetBeforeLineBreak(_) => "set",
                MethodModifier::Async(_) => "async-method",
                MethodModifier::Generator(_) => "method*",
                MethodModifier::AsyncGenerator(_) => "async-method*",
            },
            &m.method,
        ),
    };
    node(
        &format!("{prefix}{kind}"),
        [
            property_name(&m.name),
            parameters(&m.parameters),
            block(&m.body),
        ],
    )
}

fn property_name(name: &PropertyName) -> String {
    match name {
        PropertyName::Identifier(i) => i.name.clone(),
        PropertyName::Private(p) => p.name.clone(),
        PropertyName::String(s) => string(s),
        PropertyName::Number(n) => number(n),
        PropertyName::Computed(c) => node("computed", [assigned(&c.expression)]),
        PropertyName::Get(_) => "get".into(),
        PropertyName::Set(_) => "set".into(),
        PropertyName::Static(_) => "static".into(),
        PropertyName::Async(_) => "async".into(),
    }
}

pub fn assigned(value: &AssignmentValue) -> String {
    match value {
        AssignmentValue::Expression(e) => expression(e),
        AssignmentValue::Object(o) => object(o),
        AssignmentValue::Function(f) => function(f),
        AssignmentValue::Class(c) => class(c),
        AssignmentValue::LiteralChain(chain) => literal_chain(chain),
        AssignmentValue::ObjectAssignment(a) => node("=", [object(&a.left), assigned(&a.right)]),
    }
}

fn literal_chain(chain: &LiteralChain) -> String {
    chain
        .links
        .iter()
        .fold(literal_head(&chain.head), |base, link| match link {
            ChainLink::Member(m) => member(base, m),
            ChainLink::Call(c) => call("call", base, c),
        })
}

fn literal_head(value: &BraceLiteral) -> String {
    match value {
        BraceLiteral::Object(o) => object(o),
        BraceLiteral::Function(f) => function(f),
        BraceLiteral::Class(c) => class(c),
    }
}

fn expression(value: &StatementExpression) -> String {
    match value {
        StatementExpression::Operand(e) => operand(e),
        StatementExpression::Assignment(a) => node(
            assignment_operator(&a.operator),
            [target(&a.left), assigned(&a.right)],
        ),
        StatementExpression::Conditional(c) => node(
            "?",
            [
                operand(&c.test),
                assigned(&c.consequent),
                assigned(&c.alternate),
            ],
        ),
        StatementExpression::LiteralOperand(d) => node(
            match &d.operator {
                LiteralOperator::Or(_) => "||",
                LiteralOperator::And(_) => "&&",
                LiteralOperator::Coalesce(_) => "??",
                LiteralOperator::Equality(o) => equality(o),
                LiteralOperator::Relational(o) => relational(o),
                LiteralOperator::Additive(o) => additive(o),
            },
            [operand(&d.left), literal_head(&d.right)],
        ),
        StatementExpression::LiteralUnary(u) => {
            node(unary_operator(&u.operator), [literal_chain(&u.operand)])
        }
        StatementExpression::Arrow(a) => arrow("=>", a),
        StatementExpression::AsyncArrow(a) => arrow("async=>", &a.arrow),
        StatementExpression::Yield(y) => node("yield", y.value.as_deref().map(assigned)),
        StatementExpression::YieldDelegate(y) => node("yield*", [assigned(&y.value)]),
    }
}

fn target(value: &AssignmentTarget) -> String {
    match value {
        AssignmentTarget::Identifier(i) => i.name.clone(),
        AssignmentTarget::Async(_) => "async".into(),
        AssignmentTarget::Member(m) => member(postfix(&m.object), &m.property),
        AssignmentTarget::Array(a) => array(a),
    }
}

fn paren_items(items: &ParenthesizedItems) -> Vec<String> {
    match items {
        ParenthesizedItems::First(i) => vec![assigned(&i.value)],
        ParenthesizedItems::Next(n) => {
            let mut out = paren_items(&n.previous);
            out.push(assigned(&n.item.value));
            out
        }
    }
}

fn arrow(name: &str, a: &ArrowFunction) -> String {
    let params = match &a.parameters {
        ArrowParameters::Identifier(i) => vec![i.name.clone()],
        ArrowParameters::List(p) => match p {
            ParenthesizedExpression::Single { value, .. } => vec![assigned(value)],
            ParenthesizedExpression::Sequence { items, last, .. } => {
                let mut out = paren_items(items);
                out.push(assigned(last));
                out
            }
        },
        ArrowParameters::Empty(_) => Vec::new(),
        ArrowParameters::TrailingComma(p) => paren_items(&p.items),
        ArrowParameters::Rest(p) => vec![rest(&p.rest)],
        ArrowParameters::ItemsAndRest(p) => {
            let mut out = paren_items(&p.items);
            out.push(rest(&p.rest));
            out
        }
    };
    let body = match &a.body {
        ArrowBody::Block(b) => block(b),
        ArrowBody::Expression(e) => expression(e),
        ArrowBody::Function(f) => function(f),
        ArrowBody::Class(c) => class(c),
    };
    node(name, [node("params", params), body])
}

fn operand(value: &Expression) -> String {
    match value {
        Expression::Postfix(p) => postfix(p),
        Expression::Binary(b) => binary(b),
        Expression::Unary(u) => node(unary_operator(&u.operator), [operand(&u.argument)]),
        Expression::Update(u) => {
            let sign = |o: &UpdateOperator| match o {
                UpdateOperator::Increment(_) => "++",
                UpdateOperator::Decrement(_) => "--",
            };
            match u.as_ref() {
                UpdateExpression::Prefix(u) => {
                    node(&format!("{}pre", sign(&u.operator)), [target(&u.argument)])
                }
                UpdateExpression::Postfix(u) => {
                    node(&format!("post{}", sign(&u.operator)), [target(&u.argument)])
                }
            }
        }
        Expression::BareNew(n) => node("new", [callee(&n.callee)]),
    }
}

fn unary_operator(value: &UnaryOperator) -> &'static str {
    match value {
        UnaryOperator::Not(_) => "!",
        UnaryOperator::BitNot(_) => "~",
        UnaryOperator::Minus(_) => "neg",
        UnaryOperator::Plus(_) => "pos",
        UnaryOperator::TypeOf(_) => "typeof",
        UnaryOperator::Void(_) => "void",
        UnaryOperator::Delete(_) => "delete",
        UnaryOperator::Await(_) => "await",
    }
}

fn binary(value: &BinaryExpression) -> String {
    let (operator, left, right) = match value {
        BinaryExpression::Coalesce { left, right, .. } => ("??", left, right),
        BinaryExpression::LogicalOr { left, right, .. } => ("||", left, right),
        BinaryExpression::LogicalAnd { left, right, .. } => ("&&", left, right),
        BinaryExpression::BitwiseOr { left, right, .. } => ("|", left, right),
        BinaryExpression::BitwiseXor { left, right, .. } => ("^", left, right),
        BinaryExpression::BitwiseAnd { left, right, .. } => ("&", left, right),
        BinaryExpression::Equality {
            left,
            operator,
            right,
        } => (equality(operator), left, right),
        BinaryExpression::PrivateIn { left, right, .. } => {
            return node("in", [left.name.clone(), operand(right)]);
        }
        BinaryExpression::Relational {
            left,
            operator,
            right,
        } => (relational(operator), left, right),
        BinaryExpression::Shift {
            left,
            operator,
            right,
        } => (
            match operator {
                ShiftOperator::Left(_) => "<<",
                ShiftOperator::Right(_) => ">>",
                ShiftOperator::UnsignedRight(_) => ">>>",
            },
            left,
            right,
        ),
        BinaryExpression::Additive {
            left,
            operator,
            right,
        } => (additive(operator), left, right),
        BinaryExpression::Multiplicative {
            left,
            operator,
            right,
        } => (
            match operator {
                MultiplicativeOperator::Multiply(_) => "*",
                MultiplicativeOperator::Divide(_) => "/",
                MultiplicativeOperator::Remainder(_) => "%",
            },
            left,
            right,
        ),
        BinaryExpression::Exponent { left, right, .. } => ("**", left, right),
    };
    node(operator, [operand(left), operand(right)])
}

fn assignment_operator(value: &AssignmentOperator) -> &'static str {
    match value {
        AssignmentOperator::Assign(_) => "=",
        AssignmentOperator::Add(_) => "+=",
        AssignmentOperator::Subtract(_) => "-=",
        AssignmentOperator::Multiply(_) => "*=",
        AssignmentOperator::Divide(_) => "/=",
        AssignmentOperator::Remainder(_) => "%=",
        AssignmentOperator::Power(_) => "**=",
        AssignmentOperator::ShiftLeft(_) => "<<=",
        AssignmentOperator::ShiftRight(_) => ">>=",
        AssignmentOperator::UnsignedShiftRight(_) => ">>>=",
        AssignmentOperator::BitAnd(_) => "&=",
        AssignmentOperator::BitXor(_) => "^=",
        AssignmentOperator::BitOr(_) => "|=",
        AssignmentOperator::And(_) => "&&=",
        AssignmentOperator::Or(_) => "||=",
        AssignmentOperator::Coalesce(_) => "??=",
    }
}

fn postfix(value: &PostfixExpression) -> String {
    match value {
        PostfixExpression::Primary(p) => primary(p),
        PostfixExpression::Call(c) => call("call", postfix(&c.callee), &c.arguments),
        PostfixExpression::OptionalCall(c) => call("?.call", postfix(&c.callee), &c.arguments),
        PostfixExpression::Member(m) => member(postfix(&m.object), &m.property),
        PostfixExpression::New(n) => call("new", callee(&n.callee), &n.arguments),
        PostfixExpression::TaggedTemplate(t) => {
            node("tag", [postfix(&t.tag), template(&t.template)])
        }
        PostfixExpression::ImportCall(c) => call("call", "import".into(), &c.arguments),
        PostfixExpression::ImportMeta(m) => {
            node(".", ["import".into(), member_name(&m.property.property)])
        }
        PostfixExpression::NewTarget(n) => {
            node(".", ["new".into(), member_name(&n.property.property)])
        }
    }
}

fn member_name(name: &MemberName) -> String {
    match name {
        MemberName::Identifier(i) => i.name.clone(),
        MemberName::Private(p) => p.name.clone(),
    }
}

fn member(object: String, property: &MemberProperty) -> String {
    match property {
        MemberProperty::Dot(p) => node(".", [object, member_name(&p.property)]),
        MemberProperty::OptionalDot(p) => node("?.", [object, member_name(&p.property)]),
        MemberProperty::Bracket(p) => node("[]", [object, values(&p.property)]),
        MemberProperty::OptionalBracket(p) => node("?.[]", [object, values(&p.property.property)]),
    }
}

fn callee(value: &NewCallee) -> String {
    match value {
        NewCallee::Primary(p) => primary(p),
        NewCallee::Member(m) => member(callee(&m.object), &m.property),
    }
}

fn item(value: &Element) -> String {
    match value {
        Element::Value(v) => assigned(v),
        Element::Spread(s) => node("...", [assigned(&s.argument)]),
    }
}

fn call(name: &str, callee: String, arguments: &Arguments) -> String {
    let parts: Vec<_> = match &arguments.list {
        None => Vec::new(),
        Some(ArgumentList::Only(e)) => vec![item(e)],
        Some(ArgumentList::Items { items, last }) => items
            .iter()
            .map(|i| &i.argument)
            .chain(last)
            .map(item)
            .collect(),
    };
    node(name, [callee].into_iter().chain(parts))
}

fn array(value: &ArrayExpression) -> String {
    let parts = match &value.list {
        None => Vec::new(),
        Some(ArrayList::Only(e)) => vec![item(e)],
        Some(ArrayList::Items { items, last }) => items
            .iter()
            .map(|i| i.element.as_ref().map_or("_".into(), item))
            .chain(last.iter().map(item))
            .collect(),
    };
    node("array", parts)
}

fn object(value: &ObjectExpression) -> String {
    let one = |m: &ObjectMember| match m {
        ObjectMember::KeyValue(k) => node("prop", [property_name(&k.key), assigned(&k.value)]),
        ObjectMember::Shorthand(i) => node("prop", [i.name.clone(), i.name.clone()]),
        ObjectMember::ShorthandDefault(d) => node(
            "prop",
            [
                d.name.name.clone(),
                defaulted(d.name.name.clone(), Some(&d.default)),
            ],
        ),
        ObjectMember::Method(m) => method("", m),
        ObjectMember::Spread(s) => node("...", [assigned(&s.argument)]),
    };
    let parts = match &value.list {
        None => Vec::new(),
        Some(ObjectList::Only(m)) => vec![one(m)],
        Some(ObjectList::Items { items, last }) => items
            .iter()
            .map(|i| &i.member)
            .chain(last)
            .map(one)
            .collect(),
    };
    node("object", parts)
}

fn jsx_namespaced(name: &JsxNamespacedName) -> String {
    format!("{}:{}", name.namespace.name, name.name.name)
}

fn jsx_name(name: &JsxName) -> String {
    match name {
        JsxName::Simple(i) => i.name.clone(),
        JsxName::Namespaced(n) => jsx_namespaced(n),
        JsxName::Member(m) => m
            .properties
            .iter()
            .fold(m.object.name.clone(), |object, p| {
                node(".", [object, p.name.name.clone()])
            }),
    }
}

fn jsx_tag(tag: &JsxTag) -> Vec<String> {
    let mut parts = vec![jsx_name(&tag.name)];
    parts.extend(tag.attributes.iter().map(|attribute| match attribute {
        JsxAttribute::Spread(s) => node("...", [assigned(&s.spread.argument)]),
        JsxAttribute::Named(a) => {
            let name = match &a.name {
                JsxAttributeName::Simple(i) => i.name.clone(),
                JsxAttributeName::Namespaced(n) => jsx_namespaced(n),
            };
            let value = a.value.as_ref().map(|init| match &init.value {
                JsxAttributeValue::String(s) => s.value.clone(),
                JsxAttributeValue::Expression(e) => node("expr", [assigned(&e.value)]),
                JsxAttributeValue::Element(e) => jsx(e),
            });
            node("attr", [name].into_iter().chain(value))
        }
    }));
    parts
}

/// Text without the delimiter that its token starts with.
fn jsx_text(token: &str) -> Option<String> {
    let text = &token[1..];
    (!text.is_empty()).then(|| format!("«{text}»"))
}

fn jsx_paired(start: &JsxStart, children: &[JsxChild], close: &JsxClose) -> String {
    let (name, mut parts) = match &start.tag {
        JsxStartTag::Fragment(_) => (None, vec!["_".into()]),
        JsxStartTag::Element(tag) => (Some(jsx_name(&tag.name)), jsx_tag(tag)),
    };
    assert_eq!(name, close.name.as_ref().map(jsx_name), "closing tag");
    parts.extend(jsx_text(&start.text.text));
    for child in children {
        let (child, text) = match child {
            JsxChild::Empty(c) => (node("jsx", jsx_tag(&c.tag)), &c.text.text),
            JsxChild::Paired(c) => (jsx_paired(&c.start, &c.children, &c.close), &c.text.text),
            JsxChild::Expression(c) => (node("expr", c.value.iter().map(item)), &c.text.text),
        };
        parts.push(child);
        parts.extend(jsx_text(text));
    }
    node("jsx", parts)
}

fn jsx(element: &JsxElement) -> String {
    match element {
        JsxElement::Empty(e) => node("jsx", jsx_tag(&e.tag)),
        JsxElement::Paired(e) => jsx_paired(&e.start, &e.children, &e.close),
    }
}

fn primary(value: &PrimaryExpression) -> String {
    match value {
        PrimaryExpression::Identifier(i) => i.name.clone(),
        PrimaryExpression::Jsx(e) => jsx(e),
        PrimaryExpression::Async(_) => "async".into(),
        PrimaryExpression::Literal(Literal::String(s)) => string(s),
        PrimaryExpression::Literal(Literal::Number(n)) => number(n),
        PrimaryExpression::Literal(Literal::Boolean(BooleanLiteral::True(_))) => "true".into(),
        PrimaryExpression::Literal(Literal::Boolean(BooleanLiteral::False(_))) => "false".into(),
        PrimaryExpression::Literal(Literal::Null(_)) => "null".into(),
        PrimaryExpression::Parenthesized(p) => match p.as_ref() {
            ParenthesizedExpression::Single { value, .. } => assigned(value),
            ParenthesizedExpression::Sequence { items, last, .. } => {
                node(",", paren_items(items).into_iter().chain([assigned(last)]))
            }
        },
        PrimaryExpression::Array(a) => array(a),
        PrimaryExpression::Template(t) => template(t),
        PrimaryExpression::Regex(r) => regex(r),
        PrimaryExpression::This(_) => "this".into(),
        PrimaryExpression::Super(_) => "super".into(),
    }
}

fn string(value: &StringLiteral) -> String {
    match value {
        StringLiteral::SingleQuoted(s) => s.value.clone(),
        StringLiteral::DoubleQuoted(s) => s.value.clone(),
    }
}

fn number(value: &NumberLiteral) -> String {
    match value {
        NumberLiteral::Decimal(n) => n.value.clone(),
        NumberLiteral::Hex(n) => n.value.clone(),
        NumberLiteral::Binary(n) => n.value.clone(),
        NumberLiteral::Octal(n) => n.value.clone(),
        NumberLiteral::Separated(n) => n.value.clone(),
        NumberLiteral::BigInt(n) => n.value.clone(),
    }
}

/// Literal text is printed between guillemets, with substitutions between.
fn template(value: &TemplateLiteral) -> String {
    let mut parts = Vec::new();
    let mut text = value.start.text[1..].to_string();
    for part in &value.parts {
        match part {
            TemplatePart::Substitution(s) => {
                parts.push(format!("«{text}»"));
                parts.push(values(&s.expression));
                text = s.text.text[1..].to_string();
            }
            TemplatePart::EscapedBacktick(p) => text.push_str(&p.text),
            TemplatePart::EscapedDollar(p) => text.push_str(&p.text),
            TemplatePart::EscapedBackslash(p) => text.push_str(&p.text),
            TemplatePart::Escape(p) => text.push_str(&p.text),
            TemplatePart::Dollar(p) => {
                text.push('$');
                if let Some(after) = &p.text {
                    text.push_str(&after.text);
                }
            }
        }
    }
    parts.push(format!("«{text}»"));
    node("template", parts)
}

fn regex(value: &RegexLiteral) -> String {
    let mut out = value.start.text.clone();
    for part in &value.parts {
        match part {
            RegexPart::EscapedSlash(p) => out.push_str(&p.text),
            RegexPart::EscapedBracket(p) => out.push_str(&p.text),
            RegexPart::EscapedBackslash(p) => out.push_str(&p.text),
            RegexPart::Escape(p) => out.push_str(&p.text),
            RegexPart::Class(c) => {
                out.push_str(&c.start.text);
                for part in &c.parts {
                    out.push_str(match part {
                        RegexClassPart::EscapedBracket(p) => &p.text,
                        RegexClassPart::EscapedBackslash(p) => &p.text,
                        RegexClassPart::Escape(p) => &p.text,
                    });
                }
                out.push_str(&c.end.text);
            }
        }
    }
    out.push('/');
    if let Some(flags) = &value.flags {
        out.push_str(&flags.name);
    }
    out
}

fn equality(operator: &EqualityOperator) -> &'static str {
    match operator {
        EqualityOperator::Equal(_) => "==",
        EqualityOperator::NotEqual(_) => "!=",
        EqualityOperator::StrictEqual(_) => "===",
        EqualityOperator::StrictNotEqual(_) => "!==",
    }
}

fn relational(operator: &RelationalOperator) -> &'static str {
    match operator {
        RelationalOperator::Less(_) => "<",
        RelationalOperator::Greater(_) => ">",
        RelationalOperator::LessEqual(_) => "<=",
        RelationalOperator::GreaterEqual(_) => ">=",
        RelationalOperator::InstanceOf(_) => "instanceof",
        RelationalOperator::In(_) => "in",
    }
}

fn additive(operator: &AdditiveOperator) -> &'static str {
    match operator {
        AdditiveOperator::Add(_) => "+",
        AdditiveOperator::Subtract(_) => "-",
    }
}
