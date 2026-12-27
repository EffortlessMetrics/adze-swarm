//! Prints a typed module in the layout of CPython's `ast` module, so that its
//! grouping can be compared with an independent parser. The expected text
//! comes from `tests/cpython_ast.py`.
//!
//! A node is `(Class field ...)` in CPython's field order, a list is
//! `[item ...]` and a missing value is `_`. Expression contexts, type comments
//! and `AnnAssign.simple` are left out. Literals keep their source text.

use adze_python::grammar::*;

struct Printer<'a> {
    source: &'a str,
}

/// Print one statement per line.
pub fn render(source: &str, module: &Module) -> String {
    let printer = Printer { source };
    let statements: Vec<_> = module
        .statements
        .iter()
        .flat_map(|statement| printer.statement(statement))
        .collect();
    statements.join("\n")
}

fn node<const N: usize>(class: &str, fields: [String; N]) -> String {
    let mut out = format!("({class}");
    for field in fields {
        out.push(' ');
        out.push_str(&field);
    }
    out.push(')');
    out
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    let items: Vec<_> = items.into_iter().collect();
    format!("[{}]", items.join(" "))
}

fn maybe(value: Option<String>) -> String {
    value.unwrap_or_else(|| "_".into())
}

fn name(identifier: &Identifier) -> String {
    node("Name", [identifier.name.clone()])
}

fn dotted(path: &DottedName) -> String {
    let parts: Vec<_> = path.parts.iter().map(|part| part.name.as_str()).collect();
    parts.join(".")
}

fn alias(alias: &Option<ImportAlias>) -> String {
    maybe(alias.as_ref().map(|alias| alias.name.name.clone()))
}

/// The elements of a list with an optional trailing comma.
macro_rules! elements {
    ($list:expr, $kind:ident, $field:ident) => {
        match $list {
            $kind::Only(only) => vec![only],
            $kind::Items { items, last } => {
                items.iter().map(|item| &item.$field).chain(last).collect()
            }
        }
    };
}

impl Printer<'_> {
    // ---- Statements ----

    fn statement(&self, statement: &Statement) -> Vec<String> {
        vec![match statement {
            Statement::Simple(line) => return self.line(line),
            Statement::Misindented(_) => "(Misindented)".into(),
            Statement::If(s) => self.conditional(&s.condition, &s.body, &s.elifs, &s.orelse),
            Statement::While(s) => node(
                "While",
                [
                    self.named(&s.condition),
                    self.block(&s.body),
                    self.orelse(&s.orelse),
                ],
            ),
            Statement::For(s) => self.for_loop("For", s),
            Statement::AsyncFor(s) => self.for_loop("AsyncFor", &s.statement),
            Statement::Try(s) => self.try_statement(s),
            Statement::With(s) => self.with("With", s),
            Statement::AsyncWith(s) => self.with("AsyncWith", &s.statement),
            Statement::Match(s) => self.match_statement(s),
            Statement::Function(f) => self.function("FunctionDef", f, &[]),
            Statement::AsyncFunction(f) => self.function("AsyncFunctionDef", &f.function, &[]),
            Statement::Class(c) => self.class(c, &[]),
            Statement::Decorated(d) => match &d.definition {
                Definition::Function(f) => self.function("FunctionDef", f, &d.decorators),
                Definition::AsyncFunction(f) => {
                    self.function("AsyncFunctionDef", &f.function, &d.decorators)
                }
                Definition::Class(c) => self.class(c, &d.decorators),
            },
        }]
    }

    fn line(&self, line: &SimpleLine) -> Vec<String> {
        elements!(&line.statements, SimpleStatements, statement)
            .into_iter()
            .map(|statement| self.simple(statement))
            .collect()
    }

    fn block(&self, block: &Block) -> String {
        match block {
            Block::Inline(line) => list(self.line(line)),
            Block::Indented(body) => list(body.statements.iter().flat_map(|s| self.statement(s))),
        }
    }

    fn orelse(&self, clause: &Option<ElseClause>) -> String {
        clause
            .as_ref()
            .map_or("[]".into(), |clause| self.block(&clause.body))
    }

    fn conditional(
        &self,
        condition: &NamedExpression,
        body: &Block,
        elifs: &[ElifClause],
        orelse: &Option<ElseClause>,
    ) -> String {
        let rest = match elifs.split_first() {
            None => self.orelse(orelse),
            Some((next, rest)) => {
                list([self.conditional(&next.condition, &next.body, rest, orelse)])
            }
        };
        node("If", [self.named(condition), self.block(body), rest])
    }

    fn for_loop(&self, class: &str, s: &ForStatement) -> String {
        node(
            class,
            [
                self.targets(&s.target),
                self.expressions(&s.iterable),
                self.block(&s.body),
                self.orelse(&s.orelse),
            ],
        )
    }

    fn try_statement(&self, s: &TryStatement) -> String {
        let finally = |clause: &FinallyClause| self.block(&clause.body);
        match &s.tail {
            TryTail::Finally(clause) => node(
                "Try",
                [
                    self.block(&s.body),
                    "[]".into(),
                    "[]".into(),
                    finally(clause),
                ],
            ),
            TryTail::Except(tail) => {
                let star = tail.handlers.iter().any(|handler| handler.star.is_some());
                let handlers = tail.handlers.iter().map(|handler| {
                    let caught = handler.caught.as_ref();
                    node(
                        "ExceptHandler",
                        [
                            maybe(caught.map(|c| self.expression(&c.exception))),
                            maybe(caught.map(|c| alias(&c.alias))),
                            self.block(&handler.body),
                        ],
                    )
                });
                node(
                    if star { "TryStar" } else { "Try" },
                    [
                        self.block(&s.body),
                        list(handlers),
                        self.orelse(&tail.orelse),
                        tail.finally.as_ref().map_or("[]".into(), finally),
                    ],
                )
            }
        }
    }

    fn with(&self, class: &str, s: &WithStatement) -> String {
        let items: Vec<&WithItem> = match &s.items {
            WithItems::Plain(plain) => plain.items.iter().collect(),
            WithItems::Parenthesized(p) => elements!(&p.items, ParenthesizedWithItems, item),
        };
        let items = items.into_iter().map(|item| {
            let (context, target) = match item {
                WithItem::Plain(context) => (context, None),
                WithItem::Aliased(item) => (&item.context, Some(self.target(&item.target))),
            };
            node("withitem", [self.expression(context), maybe(target)])
        });
        node(class, [list(items), self.block(&s.body)])
    }

    fn decorators(&self, decorators: &[Decorator]) -> String {
        list(decorators.iter().map(|d| self.named(&d.expression)))
    }

    fn function(&self, class: &str, f: &FunctionDefinition, decorators: &[Decorator]) -> String {
        let mut arguments = Parameters::default();
        if let Some(parameters) = &f.parameters {
            for parameter in elements!(parameters, ParameterList, parameter) {
                let annotated = |name: &Identifier, annotation: &Option<Annotation>| {
                    let annotation = annotation.as_ref().map(|a| self.expression(&a.annotation));
                    node("arg", [name.name.clone(), maybe(annotation)])
                };
                match parameter {
                    Parameter::Named(p) => arguments.named(
                        annotated(&p.name, &p.annotation),
                        p.default.as_ref().map(|d| self.expression(&d.value)),
                    ),
                    Parameter::Variadic(p) => {
                        let annotation = p.annotation.as_ref().map(|a| self.element(&a.annotation));
                        let name = p.name.name.clone();
                        arguments.variadic(Some(node("arg", [name, maybe(annotation)])));
                    }
                    Parameter::Keywords(p) => {
                        arguments.keywords = Some(annotated(&p.name, &p.annotation));
                    }
                    Parameter::KeywordOnly(_) => arguments.variadic(None),
                    Parameter::PositionalOnly(_) => arguments.positional_only(),
                }
            }
        }
        node(
            class,
            [
                f.name.name.clone(),
                arguments.render(),
                self.block(&f.body),
                self.decorators(decorators),
                maybe(f.returns.as_ref().map(|r| self.expression(&r.annotation))),
                self.type_parameters(&f.type_parameters),
            ],
        )
    }

    fn class(&self, c: &ClassDefinition, decorators: &[Decorator]) -> String {
        let [bases, keywords] = match &c.arguments {
            Some(arguments) => self.arguments(arguments),
            None => ["[]".into(), "[]".into()],
        };
        node(
            "ClassDef",
            [
                c.name.name.clone(),
                bases,
                keywords,
                self.block(&c.body),
                self.decorators(decorators),
                self.type_parameters(&c.type_parameters),
            ],
        )
    }

    fn type_parameters(&self, parameters: &Option<TypeParameters>) -> String {
        let Some(parameters) = parameters else {
            return "[]".into();
        };
        let expression = |d: &DefaultValue| self.expression(&d.value);
        list(
            elements!(&parameters.list, TypeParameterList, parameter)
                .into_iter()
                .map(|parameter| match parameter {
                    TypeParameter::Plain(p) => node(
                        "TypeVar",
                        [
                            p.name.name.clone(),
                            maybe(
                                p.annotation
                                    .as_ref()
                                    .map(|a| self.expression(&a.annotation)),
                            ),
                            maybe(p.default.as_ref().map(expression)),
                        ],
                    ),
                    TypeParameter::Variadic(p) => node(
                        "TypeVarTuple",
                        [
                            p.name.name.clone(),
                            maybe(p.default.as_ref().map(|d| self.element(&d.value))),
                        ],
                    ),
                    TypeParameter::Specification(p) => node(
                        "ParamSpec",
                        [
                            p.name.name.clone(),
                            maybe(p.default.as_ref().map(expression)),
                        ],
                    ),
                }),
        )
    }

    fn simple(&self, statement: &SimpleStatement) -> String {
        match statement {
            SimpleStatement::Expression(value) => node("Expr", [self.value(value)]),
            SimpleStatement::Assignment(s) => node(
                "Assign",
                [
                    list(s.targets.iter().map(|t| self.expressions(&t.target))),
                    self.value(&s.value),
                ],
            ),
            SimpleStatement::Annotated(s) => node(
                "AnnAssign",
                [
                    self.expressions(&s.target),
                    self.expression(&s.annotation),
                    maybe(s.value.as_ref().map(|v| self.value(&v.value))),
                ],
            ),
            SimpleStatement::Augmented(s) => {
                let operator = match s.operator {
                    AugmentedOperator::Add => "Add",
                    AugmentedOperator::Subtract => "Sub",
                    AugmentedOperator::Multiply => "Mult",
                    AugmentedOperator::MatrixMultiply => "MatMult",
                    AugmentedOperator::Divide => "Div",
                    AugmentedOperator::FloorDivide => "FloorDiv",
                    AugmentedOperator::Modulo => "Mod",
                    AugmentedOperator::Power => "Pow",
                    AugmentedOperator::LeftShift => "LShift",
                    AugmentedOperator::RightShift => "RShift",
                    AugmentedOperator::BitAnd => "BitAnd",
                    AugmentedOperator::BitXor => "BitXor",
                    AugmentedOperator::BitOr => "BitOr",
                };
                node(
                    "AugAssign",
                    [
                        self.expressions(&s.target),
                        operator.into(),
                        self.value(&s.value),
                    ],
                )
            }
            SimpleStatement::Return(s) => node(
                "Return",
                [maybe(s.value.as_ref().map(|v| self.expressions(v)))],
            ),
            SimpleStatement::Raise(s) => {
                let raised = s.exception.as_ref();
                node(
                    "Raise",
                    [
                        maybe(raised.map(|r| self.expression(&r.value))),
                        maybe(
                            raised
                                .and_then(|r| r.cause.as_ref())
                                .map(|c| self.expression(&c.value)),
                        ),
                    ],
                )
            }
            SimpleStatement::Pass(_) => "(Pass)".into(),
            SimpleStatement::Break(_) => "(Break)".into(),
            SimpleStatement::Continue(_) => "(Continue)".into(),
            SimpleStatement::Delete(s) => node(
                "Delete",
                [list(match &s.targets {
                    TargetList::One(target) => vec![self.target(target)],
                    TargetList::Tuple(tuple) => self.target_tuple(tuple),
                })],
            ),
            SimpleStatement::Global(s) => {
                node("Global", [list(s.names.iter().map(|n| n.name.clone()))])
            }
            SimpleStatement::Nonlocal(s) => {
                node("Nonlocal", [list(s.names.iter().map(|n| n.name.clone()))])
            }
            SimpleStatement::Assert(s) => node(
                "Assert",
                [
                    self.expression(&s.test),
                    maybe(s.message.as_ref().map(|m| self.expression(&m.value))),
                ],
            ),
            SimpleStatement::Import(s) => node(
                "Import",
                [list(s.modules.iter().map(|m| {
                    node("alias", [dotted(&m.name), alias(&m.alias)])
                }))],
            ),
            SimpleStatement::ImportFrom(s) => self.import_from(s),
            SimpleStatement::TypeAlias(s) => node(
                "TypeAlias",
                [
                    name(&s.name),
                    self.type_parameters(&s.parameters),
                    self.expression(&s.value),
                ],
            ),
        }
    }

    fn import_from(&self, s: &ImportFromStatement) -> String {
        let (module, level) = match &s.module {
            ImportSource::Absolute(module) => (Some(module), 0),
            ImportSource::Relative(relative) => (
                relative.name.as_ref(),
                relative
                    .dots
                    .iter()
                    .map(|dots| match dots {
                        ImportDots::One => 1,
                        ImportDots::Three => 3,
                    })
                    .sum(),
            ),
        };
        let names: Vec<&ImportedName> = match &s.names {
            ImportedNames::All(_) => Vec::new(),
            ImportedNames::Names(names) => names.names.iter().collect(),
            ImportedNames::Parenthesized(names) => {
                elements!(&names.names, ParenthesizedNames, name)
            }
        };
        let names = match &s.names {
            ImportedNames::All(_) => "[(alias * _)]".into(),
            _ => list(
                names
                    .into_iter()
                    .map(|n| node("alias", [n.name.name.clone(), alias(&n.alias)])),
            ),
        };
        node(
            "ImportFrom",
            [maybe(module.map(dotted)), names, level.to_string()],
        )
    }

    // ---- Pattern matching ----

    fn match_statement(&self, s: &MatchStatement) -> String {
        let subject = match &s.subject {
            MatchSubject::Named(value) => self.named(value),
            MatchSubject::Sequence(items) => node("Tuple", [list(self.sequence(items))]),
        };
        let cases = s.cases.iter().map(|case| {
            node(
                "match_case",
                [
                    self.patterns(&case.pattern),
                    maybe(case.guard.as_ref().map(|g| self.named(&g.condition))),
                    self.block(&case.body),
                ],
            )
        });
        node("Match", [subject, list(cases)])
    }

    fn pattern_element(&self, element: &PatternElement) -> String {
        match element {
            PatternElement::Pattern(pattern) => self.pattern(pattern),
            PatternElement::Starred(star) => node(
                "MatchStar",
                [maybe(
                    Some(star.name.name.clone()).filter(|name| name != "_"),
                )],
            ),
        }
    }

    fn pattern_sequence(&self, patterns: Option<&PatternList>) -> String {
        let patterns = patterns.map_or(Vec::new(), |patterns| {
            elements!(patterns, PatternList, element)
        });
        node(
            "MatchSequence",
            [list(patterns.into_iter().map(|p| self.pattern_element(p)))],
        )
    }

    /// One pattern without a comma stands for itself.
    fn patterns(&self, patterns: &PatternList) -> String {
        match patterns {
            PatternList::Only(PatternElement::Pattern(pattern)) => self.pattern(pattern),
            _ => self.pattern_sequence(Some(patterns)),
        }
    }

    fn pattern(&self, pattern: &Pattern) -> String {
        let matched = match pattern.alternatives.as_slice() {
            [only] => self.closed_pattern(only),
            many => node(
                "MatchOr",
                [list(many.iter().map(|p| self.closed_pattern(p)))],
            ),
        };
        match &pattern.alias {
            None => matched,
            Some(alias) => node("MatchAs", [matched, alias.name.name.clone()]),
        }
    }

    fn path(&self, path: &DottedName) -> String {
        let mut parts = path.parts.iter();
        let first = parts.next().map(name).unwrap_or_default();
        parts.fold(first, |value, part| {
            node("Attribute", [value, part.name.clone()])
        })
    }

    fn closed_pattern(&self, pattern: &ClosedPattern) -> String {
        match pattern {
            ClosedPattern::Name(path) => match path.parts.as_slice() {
                [only] => node(
                    "MatchAs",
                    [
                        "_".into(),
                        maybe(Some(only.name.clone()).filter(|name| name != "_")),
                    ],
                ),
                _ => node("MatchValue", [self.path(path)]),
            },
            ClosedPattern::Class(class) => {
                let (mut positional, mut names, mut values) = (vec![], vec![], vec![]);
                if let Some(arguments) = &class.arguments {
                    for argument in elements!(arguments, ClassPatternArguments, argument) {
                        match argument {
                            ClassPatternArgument::Positional(p) => positional.push(self.pattern(p)),
                            ClassPatternArgument::Keyword(k) => {
                                names.push(k.name.name.clone());
                                values.push(self.pattern(&k.pattern));
                            }
                        }
                    }
                }
                node(
                    "MatchClass",
                    [
                        self.path(&class.name),
                        list(positional),
                        list(names),
                        list(values),
                    ],
                )
            }
            ClosedPattern::Constant(value) => node("MatchSingleton", [constant(value).to_owned()]),
            ClosedPattern::Number(_) | ClosedPattern::Strings(_) => {
                node("MatchValue", [self.pattern_key(pattern)])
            }
            ClosedPattern::Group(group) => match &group.patterns {
                Some(patterns) => self.patterns(patterns),
                None => self.pattern_sequence(None),
            },
            ClosedPattern::List(patterns) => self.pattern_sequence(patterns.patterns.as_ref()),
            ClosedPattern::Mapping(mapping) => {
                let (mut keys, mut patterns, mut rest) = (vec![], vec![], None);
                if let Some(entries) = &mapping.entries {
                    for entry in elements!(entries, MappingPatternEntries, entry) {
                        match entry {
                            MappingPatternEntry::Pair(pair) => {
                                keys.push(self.pattern_key(&pair.key));
                                patterns.push(self.pattern(&pair.pattern));
                            }
                            MappingPatternEntry::Rest(r) => rest = Some(r.name.name.clone()),
                        }
                    }
                }
                node("MatchMapping", [list(keys), list(patterns), maybe(rest)])
            }
        }
    }

    /// A literal or a dotted name as an expression.
    fn pattern_key(&self, pattern: &ClosedPattern) -> String {
        match pattern {
            ClosedPattern::Name(path) => self.path(path),
            ClosedPattern::Strings(strings) => self.strings(strings),
            ClosedPattern::Constant(value) => node("Constant", [constant(value).to_owned()]),
            ClosedPattern::Number(number) => {
                let literal = |n: &NumberLiteral| node("Constant", [n.text.clone()]);
                let mut value = literal(&number.real);
                if number.negative.is_some() {
                    value = node("UnaryOp", ["USub".into(), value]);
                }
                match &number.imaginary {
                    None => value,
                    Some(part) => {
                        let operator = match part.sign {
                            ImaginarySign::Plus => "Add",
                            ImaginarySign::Minus => "Sub",
                        };
                        node("BinOp", [value, operator.into(), literal(&part.value)])
                    }
                }
            }
            other => self.closed_pattern(other),
        }
    }

    // ---- Lists ----

    fn value(&self, value: &ExpressionValue) -> String {
        match value {
            ExpressionValue::List(list) => self.expressions(list),
            ExpressionValue::Yield(value) => self.yielded(value),
        }
    }

    fn yielded(&self, value: &YieldExpression) -> String {
        match value {
            YieldExpression::From(y) => node("YieldFrom", [self.expression(&y.value)]),
            YieldExpression::Value(y) => node(
                "Yield",
                [maybe(y.value.as_ref().map(|v| self.expressions(v)))],
            ),
        }
    }

    fn expressions(&self, value: &ExpressionList) -> String {
        match value {
            ExpressionList::One(element) => self.element(element),
            ExpressionList::Tuple(tuple) => {
                let items = tuple.items.iter().map(|item| &item.element);
                node(
                    "Tuple",
                    [list(items.chain(&tuple.last).map(|e| self.element(e)))],
                )
            }
        }
    }

    fn element(&self, element: &Element) -> String {
        match element {
            Element::Expression(value) => self.expression(value),
            Element::Starred(star) => self.starred(star),
        }
    }

    fn starred(&self, star: &StarredExpression) -> String {
        node("Starred", [self.operation(&star.value)])
    }

    fn targets(&self, targets: &TargetList) -> String {
        match targets {
            TargetList::One(target) => self.target(target),
            TargetList::Tuple(tuple) => node("Tuple", [list(self.target_tuple(tuple))]),
        }
    }

    fn target_tuple(&self, tuple: &TargetTuple) -> Vec<String> {
        let items = tuple.items.iter().map(|item| &item.target);
        items.chain(&tuple.last).map(|t| self.target(t)).collect()
    }

    fn target(&self, target: &Target) -> String {
        match target {
            Target::Plain(target) => self.postfix(target),
            Target::Starred(star) => node("Starred", [self.postfix(&star.target)]),
        }
    }

    fn sequence(&self, sequence: &Sequence) -> Vec<String> {
        let items = sequence.items.iter().map(|item| &item.element);
        items
            .chain(&sequence.last)
            .map(|e| self.sequence_element(e))
            .collect()
    }

    fn sequence_element(&self, element: &SequenceElement) -> String {
        match element {
            SequenceElement::Named(value) => self.named(value),
            SequenceElement::Starred(star) => self.starred(star),
        }
    }

    // ---- Expressions ----

    fn named(&self, value: &NamedExpression) -> String {
        match value {
            NamedExpression::Expression(value) => self.expression(value),
            NamedExpression::Walrus(walrus) => node(
                "NamedExpr",
                [name(&walrus.name), self.expression(&walrus.value)],
            ),
        }
    }

    fn expression(&self, value: &Expression) -> String {
        match value {
            Expression::Boolean(value) => self.disjunction(value),
            Expression::Conditional(c) => node(
                "IfExp",
                [
                    self.disjunction(&c.condition),
                    self.disjunction(&c.body),
                    self.expression(&c.orelse),
                ],
            ),
            Expression::Lambda(lambda) => {
                let mut arguments = Parameters::default();
                if let Some(parameters) = &lambda.parameters {
                    let plain = |name: &Identifier| node("arg", [name.name.clone(), "_".into()]);
                    for parameter in elements!(parameters, LambdaParameters, parameter) {
                        match parameter {
                            LambdaParameter::Named(p) => arguments.named(
                                plain(&p.name),
                                p.default.as_ref().map(|d| self.expression(&d.value)),
                            ),
                            LambdaParameter::Variadic(p) => {
                                arguments.variadic(Some(plain(&p.name)));
                            }
                            LambdaParameter::Keywords(p) => {
                                arguments.keywords = Some(plain(&p.name));
                            }
                            LambdaParameter::KeywordOnly(_) => arguments.variadic(None),
                            LambdaParameter::PositionalOnly(_) => arguments.positional_only(),
                        }
                    }
                }
                node(
                    "Lambda",
                    [arguments.render(), self.expression(&lambda.body)],
                )
            }
        }
    }

    fn disjunction(&self, value: &Disjunction) -> String {
        let boolean = match value {
            Disjunction::Operation(value) => return self.operation(value),
            Disjunction::Boolean(value) => &**value,
        };
        // CPython joins `a or b or c` into one node.
        let mut values = Vec::new();
        let mut rest = boolean;
        let class = loop {
            let (class, left, right) = match rest {
                BooleanExpression::Not { operand, .. } => {
                    return node("UnaryOp", ["Not".into(), self.disjunction(operand)]);
                }
                BooleanExpression::Or { left, right, .. } => ("Or", left, right),
                BooleanExpression::And { left, right, .. } => ("And", left, right),
            };
            values.push(self.disjunction(right));
            match (class, left) {
                ("Or", Disjunction::Boolean(next))
                    if matches!(**next, BooleanExpression::Or { .. }) =>
                {
                    rest = next;
                }
                ("And", Disjunction::Boolean(next))
                    if matches!(**next, BooleanExpression::And { .. }) =>
                {
                    rest = next;
                }
                _ => {
                    values.push(self.disjunction(left));
                    break class;
                }
            }
        };
        values.reverse();
        node("BoolOp", [class.into(), list(values)])
    }

    fn operation(&self, value: &Operation) -> String {
        match value {
            Operation::Postfix(value) => self.postfix(value),
            Operation::Comparison(value) => self.comparison(value),
            Operation::Binary(value) => self.binary(value),
            Operation::Unary(value) => {
                let (class, operand) = match &**value {
                    UnaryExpression::Negative { operand, .. } => ("USub", operand),
                    UnaryExpression::Positive { operand, .. } => ("UAdd", operand),
                    UnaryExpression::Invert { operand, .. } => ("Invert", operand),
                };
                node("UnaryOp", [class.into(), self.operation(operand)])
            }
            Operation::Await(value) => node("Await", [self.postfix(&value.value)]),
        }
    }

    fn comparison(&self, value: &Comparison) -> String {
        let (mut operators, mut values) = (Vec::new(), Vec::new());
        let mut rest = value;
        let first = loop {
            let (class, left, right) = match rest {
                Comparison::Equal { left, right, .. } => ("Eq", left, right),
                Comparison::NotEqual { left, right, .. } => ("NotEq", left, right),
                Comparison::Less { left, right, .. } => ("Lt", left, right),
                Comparison::LessEqual { left, right, .. } => ("LtE", left, right),
                Comparison::Greater { left, right, .. } => ("Gt", left, right),
                Comparison::GreaterEqual { left, right, .. } => ("GtE", left, right),
                Comparison::In { left, right, .. } => ("In", left, right),
                Comparison::NotIn { left, right, .. } => ("NotIn", left, right),
                Comparison::Is { left, right, .. } => ("Is", left, right),
                Comparison::IsNot { left, right, .. } => ("IsNot", left, right),
            };
            operators.push(class.to_owned());
            values.push(self.operation(right));
            match left {
                Operation::Comparison(next) => rest = next,
                _ => break self.operation(left),
            }
        };
        operators.reverse();
        values.reverse();
        node("Compare", [first, list(operators), list(values)])
    }

    fn binary(&self, value: &BinaryExpression) -> String {
        let (class, left, right) = match value {
            BinaryExpression::BitOr { left, right, .. } => ("BitOr", left, right),
            BinaryExpression::BitXor { left, right, .. } => ("BitXor", left, right),
            BinaryExpression::BitAnd { left, right, .. } => ("BitAnd", left, right),
            BinaryExpression::LeftShift { left, right, .. } => ("LShift", left, right),
            BinaryExpression::RightShift { left, right, .. } => ("RShift", left, right),
            BinaryExpression::Add { left, right, .. } => ("Add", left, right),
            BinaryExpression::Subtract { left, right, .. } => ("Sub", left, right),
            BinaryExpression::Multiply { left, right, .. } => ("Mult", left, right),
            BinaryExpression::MatrixMultiply { left, right, .. } => ("MatMult", left, right),
            BinaryExpression::Divide { left, right, .. } => ("Div", left, right),
            BinaryExpression::FloorDivide { left, right, .. } => ("FloorDiv", left, right),
            BinaryExpression::Modulo { left, right, .. } => ("Mod", left, right),
            BinaryExpression::Power { left, right, .. } => ("Pow", left, right),
        };
        node(
            "BinOp",
            [self.operation(left), class.into(), self.operation(right)],
        )
    }

    fn postfix(&self, value: &Postfix) -> String {
        match value {
            Postfix::Atom(atom) => self.atom(atom),
            Postfix::Attribute(a) => node(
                "Attribute",
                [self.postfix(&a.value), a.attribute.name.clone()],
            ),
            Postfix::Call(call) => {
                let [positional, keywords] = self.arguments(&call.arguments);
                node("Call", [self.postfix(&call.function), positional, keywords])
            }
            Postfix::Subscript(s) => {
                let index = match &s.index {
                    SubscriptList::Only(only @ (Subscript::Index(_) | Subscript::Slice(_))) => {
                        self.subscript(only)
                    }
                    many => {
                        let items = elements!(many, SubscriptList, subscript);
                        node(
                            "Tuple",
                            [list(items.into_iter().map(|item| self.subscript(item)))],
                        )
                    }
                };
                node("Subscript", [self.postfix(&s.value), index])
            }
        }
    }

    fn subscript(&self, value: &Subscript) -> String {
        let bound = |value: &Option<Expression>| maybe(value.as_ref().map(|v| self.expression(v)));
        match value {
            Subscript::Index(value) => self.named(value),
            Subscript::Starred(star) => self.starred(star),
            Subscript::Slice(slice) => node(
                "Slice",
                [
                    bound(&slice.lower),
                    bound(&slice.upper),
                    slice.step.as_ref().map_or("_".into(), |s| bound(&s.value)),
                ],
            ),
        }
    }

    /// Positional arguments and keywords, each in source order.
    fn arguments(&self, arguments: &Arguments) -> [String; 2] {
        let (mut positional, mut keywords) = (Vec::new(), Vec::new());
        if let Some(arguments) = &arguments.list {
            for argument in elements!(arguments, ArgumentList, argument) {
                match argument {
                    Argument::Positional(value) => positional.push(self.named(value)),
                    Argument::Generator(g) => positional.push(self.generator("GeneratorExp", g)),
                    Argument::Starred(star) => {
                        positional.push(node("Starred", [self.expression(&star.value)]));
                    }
                    Argument::Keyword(k) => keywords.push(node(
                        "keyword",
                        [k.name.name.clone(), self.expression(&k.value)],
                    )),
                    Argument::Keywords(k) => {
                        keywords.push(node("keyword", ["_".into(), self.expression(&k.value)]));
                    }
                }
            }
        }
        [list(positional), list(keywords)]
    }

    // ---- Atoms ----

    fn atom(&self, atom: &Atom) -> String {
        match atom {
            Atom::Name(identifier) => name(identifier),
            Atom::Number(number) => node("Constant", [number.text.clone()]),
            Atom::Strings(strings) => self.strings(strings),
            Atom::Constant(value) => node("Constant", [constant(value).to_owned()]),
            Atom::Ellipsis(_) => "(Constant ...)".into(),
            Atom::Parenthesized(p) => match &p.content {
                None => "(Tuple [])".into(),
                Some(ParenthesizedContent::Expression(value)) => self.named(value),
                Some(ParenthesizedContent::Tuple(items)) => {
                    node("Tuple", [list(self.sequence(items))])
                }
                Some(ParenthesizedContent::Generator(g)) => self.generator("GeneratorExp", g),
                Some(ParenthesizedContent::Yield(value)) => self.yielded(value),
            },
            Atom::List(display) => match &display.content {
                None => "(List [])".into(),
                Some(content) => self.collection("List", "ListComp", content),
            },
            Atom::Brace(display) => match &display.content {
                None => "(Dict [] [])".into(),
                Some(BraceContent::Set(content)) => self.collection("Set", "SetComp", content),
                Some(BraceContent::Dictionary(entries)) => {
                    let (mut keys, mut values) = (Vec::new(), Vec::new());
                    for entry in elements!(entries, DictionaryEntries, entry) {
                        match entry {
                            DictionaryEntry::Pair(pair) => {
                                keys.push(self.expression(&pair.key));
                                values.push(self.expression(&pair.value));
                            }
                            DictionaryEntry::Unpacked(k) => {
                                keys.push("_".into());
                                values.push(self.expression(&k.value));
                            }
                        }
                    }
                    node("Dict", [list(keys), list(values)])
                }
                Some(BraceContent::Comprehension(c)) => node(
                    "DictComp",
                    [
                        self.expression(&c.pair.key),
                        self.expression(&c.pair.value),
                        self.clauses(&c.clauses),
                    ],
                ),
            },
        }
    }

    fn collection(&self, class: &str, comprehension: &str, content: &CollectionContent) -> String {
        match content {
            CollectionContent::One(element) => {
                node(class, [list([self.sequence_element(element)])])
            }
            CollectionContent::Many(items) => node(class, [list(self.sequence(items))]),
            CollectionContent::Comprehension(g) => self.generator(comprehension, g),
        }
    }

    fn generator(&self, class: &str, generator: &GeneratorContent) -> String {
        node(
            class,
            [
                self.named(&generator.element),
                self.clauses(&generator.clauses),
            ],
        )
    }

    fn clauses(&self, clauses: &[ComprehensionClause]) -> String {
        list(clauses.iter().map(|clause| {
            let conditions = clause.conditions.iter();
            node(
                "comprehension",
                [
                    self.targets(&clause.target),
                    self.disjunction(&clause.iterable),
                    list(conditions.map(|c| self.disjunction(&c.condition))),
                    u8::from(clause.is_async.is_some()).to_string(),
                ],
            )
        }))
    }

    /// Adjacent literals share one node: the source text of each piece in
    /// order, then the replacement fields.
    fn strings(&self, strings: &StringLiterals) -> String {
        let (mut texts, mut fields) = (Vec::new(), Vec::new());
        for part in &strings.parts {
            match part {
                StringPart::Plain(literal) => texts.push(literal.text.clone()),
                StringPart::Formatted(string) => {
                    texts.push(self.text(string.start.span));
                    for part in &string.parts {
                        match part {
                            FStringPart::Text(text) => texts.push(self.text(text.text.span)),
                            FStringPart::Field(field) => {
                                fields.push(self.field(field, &mut texts));
                            }
                        }
                    }
                }
            }
        }
        if strings
            .parts
            .iter()
            .any(|part| matches!(part, StringPart::Formatted(_)))
        {
            node("JoinedStr", [list(texts), list(fields)])
        } else {
            node("Constant", [list(texts)])
        }
    }

    fn text(&self, (start, end): (usize, usize)) -> String {
        self.source[start..end].to_owned()
    }

    fn field(&self, field: &FStringField, texts: &mut Vec<String>) -> String {
        let value = self.value(&field.value);
        let format = field.format.as_ref().map(|format| {
            let mut fields = Vec::new();
            for part in &format.parts {
                match part {
                    FStringFormatPart::Text(text) => texts.push(self.text(text.text.span)),
                    FStringFormatPart::Field(field) => fields.push(self.field(field, texts)),
                }
            }
            list(fields)
        });
        let conversion = field.conversion.as_ref();
        // `{x=}` without a format or conversion prints the repr.
        let conversion = match conversion {
            Some(conversion) => conversion.name.name.clone(),
            None if field.debug.is_some() && field.format.is_none() => "r".into(),
            None => "_".into(),
        };
        node("FormattedValue", [value, conversion, maybe(format)])
    }
}

fn constant(value: &Constant) -> &'static str {
    match value {
        Constant::True => "True",
        Constant::False => "False",
        Constant::None => "None",
    }
}

/// CPython's `arguments` node.
#[derive(Default)]
struct Parameters {
    positional_only: Vec<String>,
    positional: Vec<String>,
    variadic: Option<String>,
    keyword_only: Vec<String>,
    keyword_defaults: Vec<String>,
    keywords: Option<String>,
    defaults: Vec<String>,
    after_star: bool,
}

impl Parameters {
    fn named(&mut self, parameter: String, default: Option<String>) {
        if self.after_star {
            self.keyword_only.push(parameter);
            self.keyword_defaults.push(maybe(default));
        } else {
            self.positional.push(parameter);
            self.defaults.extend(default);
        }
    }

    fn variadic(&mut self, parameter: Option<String>) {
        self.variadic = parameter;
        self.after_star = true;
    }

    fn positional_only(&mut self) {
        self.positional_only = std::mem::take(&mut self.positional);
    }

    fn render(self) -> String {
        node(
            "arguments",
            [
                list(self.positional_only),
                list(self.positional),
                maybe(self.variadic),
                list(self.keyword_only),
                list(self.keyword_defaults),
                maybe(self.keywords),
                list(self.defaults),
            ],
        )
    }
}
