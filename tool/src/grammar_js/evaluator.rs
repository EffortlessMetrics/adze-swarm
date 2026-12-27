//! Evaluate the declarative JavaScript found in Tree-sitter grammars.
//!
//! Upstream grammars build rules with their own constants, helper functions
//! and array methods. Matching source text cannot follow those, so this
//! module interprets them and returns the `grammar.json` document that
//! `tree-sitter generate` writes. Other importers then read that document.
//!
//! This is a subset of JavaScript, not a general engine. It has no access to
//! files, modules, the environment or the clock. Arrays and objects cannot be
//! changed after construction, which keeps every value acyclic. Work, output
//! size and nesting are bounded, and anything outside the subset is an error
//! that names its line.

use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use serde_json::{Map, Value as Json, json};
use std::collections::HashMap;
use std::rc::Rc;

mod lexer;
mod syntax;

use syntax::{Binding, Body, Expr, ExprKind, Function, Item, Kind, Pattern, Property, Statement};

/// Evaluated expressions in one grammar.
const MAX_STEPS: usize = 1_000_000;
/// Expressions, statements and calls that are active at the same time.
const MAX_DEPTH: usize = 192;
/// Nested rules, and nested arrays or objects.
const MAX_VALUE_DEPTH: usize = 64;
/// Rule nodes in the finished grammar, counting every expanded copy.
const MAX_RULE_NODES: usize = 1 << 20;
/// Text in the finished grammar, counted like the nodes.
const MAX_RULE_BYTES: usize = 1 << 24;
/// Elements or bytes that a new array or string may have for each step.
const STEP_SIZE: usize = 64;
/// Elements of one array and bytes of one string.
const MAX_LENGTH: usize = 1 << 20;

/// Evaluate `grammar.js` source and return its `grammar.json` document.
///
/// The document has the members `tree-sitter generate` writes: `optional(x)`
/// is a choice with a blank, named precedences stay strings and symbols in a
/// `precedences` list stay symbols. An omitted `extras` list becomes the
/// Tree-sitter default of one whitespace pattern.
///
/// # Errors
///
/// Unsupported JavaScript, a rule that Tree-sitter itself rejects and an
/// exhausted limit all return an error with the source line. Extending
/// another grammar and loading modules are not supported.
pub fn evaluate_grammar_js(source: &str) -> Result<Json> {
    // JavaScript reads every line break as one newline, also in a template.
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let program = syntax::parse_program(&lexer::tokenize(&source)?)?;
    let mut machine = Machine {
        scopes: vec![Scope::default()],
        steps: 0,
        depth: 0,
        exported: None,
        declared: None,
    };
    machine.run(&program, 0)?;
    match machine.exported {
        Some(Value::Grammar(grammar)) => {
            Ok(Rc::try_unwrap(grammar).unwrap_or_else(|shared| (*shared).clone()))
        }
        Some(_) => bail!("module.exports must be a grammar({{ ... }}) call"),
        None => bail!("grammar.js does not assign module.exports"),
    }
}

/// A scalar member of a rule. Rules share their text, because one long string
/// can take part in many of them.
#[derive(Clone)]
enum Attribute {
    Text(Rc<str>),
    Number(i32),
    Flag(bool),
}

impl Attribute {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Number(_) | Self::Flag(_) => None,
        }
    }

    fn to_json(&self) -> Json {
        match self {
            Self::Text(text) => json!(&**text),
            Self::Number(number) => json!(number),
            Self::Flag(flag) => json!(flag),
        }
    }
}

/// One rule expression in `grammar.json` form.
struct Node {
    kind: &'static str,
    attributes: Vec<(&'static str, Attribute)>,
    children: Children,
    size: usize,
    bytes: usize,
    depth: usize,
}

enum Children {
    None,
    Content(Rc<Node>),
    Members(Vec<Rc<Node>>),
}

impl Node {
    fn rule(
        kind: &'static str,
        attributes: Vec<(&'static str, Attribute)>,
        children: Children,
    ) -> Result<Value> {
        let nested = match &children {
            Children::None => &[],
            Children::Content(content) => std::slice::from_ref(content),
            Children::Members(members) => members.as_slice(),
        };
        let size = nested
            .iter()
            .fold(1usize, |sum, child| sum.saturating_add(child.size));
        let text = attributes.iter().filter_map(|(_, value)| value.text());
        let own = text.map(str::len).fold(0, usize::saturating_add);
        let bytes = nested
            .iter()
            .fold(own, |sum, child| sum.saturating_add(child.bytes));
        if bytes > MAX_RULE_BYTES {
            bail!("a rule expands to more than {MAX_RULE_BYTES} bytes of text");
        }
        let depth = 1 + nested.iter().map(|child| child.depth).max().unwrap_or(0);
        if size > MAX_RULE_NODES {
            bail!("a rule expands to more than {MAX_RULE_NODES} nodes");
        }
        if depth > MAX_VALUE_DEPTH {
            bail!("rules nest more than {MAX_VALUE_DEPTH} levels");
        }
        Ok(Value::Rule(Rc::new(Self {
            kind,
            attributes,
            children,
            size,
            bytes,
            depth,
        })))
    }

    fn to_json(&self) -> Json {
        let mut object = Map::new();
        object.insert("type".into(), self.kind.into());
        for (name, value) in &self.attributes {
            object.insert((*name).into(), value.to_json());
        }
        match &self.children {
            Children::None => {}
            Children::Content(content) => {
                object.insert("content".into(), content.to_json());
            }
            Children::Members(members) => {
                let members = members.iter().map(|member| member.to_json()).collect();
                object.insert("members".into(), Json::Array(members));
            }
        }
        Json::Object(object)
    }

    fn symbol_name(&self) -> Option<&Rc<str>> {
        match self.attributes.first() {
            Some(("name", Attribute::Text(name))) if self.kind == "SYMBOL" => Some(name),
            _ => None,
        }
    }
}

struct List {
    items: Vec<Value>,
    depth: usize,
}

struct Record {
    members: IndexMap<Rc<str>, Value>,
    depth: usize,
}

#[derive(Clone)]
enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    Str(Rc<str>),
    Regex {
        source: Rc<str>,
        flags: Rc<str>,
    },
    List(Rc<List>),
    Record(Rc<Record>),
    /// A closure names its scope by index. Scopes live until the evaluation
    /// ends, so a long chain of closures is never dropped recursively.
    Closure(Rc<Function>, usize),
    Builtin(&'static str),
    Symbols,
    Rule(Rc<Node>),
    /// `$.name` without a declaration. Only an alias may introduce the name.
    Undeclared(Rc<str>),
    Module,
    Exports,
    Grammar(Rc<Json>),
}

impl Value {
    fn depth(&self) -> usize {
        match self {
            Self::List(list) => list.depth,
            Self::Record(record) => record.depth,
            _ => 0,
        }
    }

    fn list(items: Vec<Value>) -> Result<Self> {
        if items.len() > MAX_LENGTH {
            bail!("an array has more than {MAX_LENGTH} elements");
        }
        let depth = Self::nest(items.iter())?;
        Ok(Self::List(Rc::new(List { items, depth })))
    }

    fn record(mut members: IndexMap<Rc<str>, Value>) -> Result<Self> {
        // JavaScript lists integer names first, in numeric order.
        let index = |name: &str| {
            let index = name.parse::<u32>().ok()?;
            (index != u32::MAX && index.to_string() == name).then_some(index)
        };
        members.sort_by_cached_key(|name, _| index(name).map_or((1, 0), |index| (0, index)));
        let depth = Self::nest(members.values())?;
        Ok(Self::Record(Rc::new(Record { members, depth })))
    }

    fn nest<'a>(values: impl Iterator<Item = &'a Value>) -> Result<usize> {
        let depth = 1 + values.map(Value::depth).max().unwrap_or(0);
        if depth > MAX_VALUE_DEPTH {
            bail!("arrays and objects nest more than {MAX_VALUE_DEPTH} levels");
        }
        Ok(depth)
    }

    fn string(value: String) -> Result<Self> {
        if value.len() > MAX_LENGTH {
            bail!("a string is longer than {MAX_LENGTH} bytes");
        }
        Ok(Self::Str(value.into()))
    }

    fn describe(&self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Null => "null",
            Self::Bool(_) => "a boolean",
            Self::Number(_) => "a number",
            Self::Str(_) => "a string",
            Self::Regex { .. } => "a regular expression",
            Self::List(_) => "an array",
            Self::Record(_) => "an object",
            Self::Closure(..) | Self::Builtin(_) => "a function",
            Self::Symbols => "the rule table `$`",
            Self::Rule(_) => "a rule",
            Self::Undeclared(_) => "an undeclared rule",
            Self::Module => "`module`",
            Self::Exports => "`module.exports`",
            Self::Grammar(_) => "a grammar",
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(value) => *value,
            Self::Number(value) => *value != 0.0 && !value.is_nan(),
            Self::Str(value) => !value.is_empty(),
            _ => true,
        }
    }

    fn text(&self) -> Result<Rc<str>> {
        Ok(match self {
            Self::Str(value) => value.clone(),
            Self::Number(value) => number_text(*value)?.into(),
            Self::Bool(value) => value.to_string().into(),
            Self::Null => "null".into(),
            other => bail!("cannot use {} as text", other.describe()),
        })
    }

    fn same(&self, other: &Self) -> Result<bool> {
        Ok(match (self, other) {
            (Self::Undefined, Self::Undefined) | (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::List(a), Self::List(b)) => Rc::ptr_eq(a, b),
            (Self::Record(a), Self::Record(b)) => Rc::ptr_eq(a, b),
            (Self::Builtin(a), Self::Builtin(b)) => a == b,
            (Self::Closure(a, x), Self::Closure(b, y)) => Rc::ptr_eq(a, b) && x == y,
            // Every `$.name` is a fresh object upstream, so comparing rules
            // there is false even for one name. Refuse the likely mistake.
            (Self::Rule(_), Self::Rule(_)) => bail!("rules cannot be compared"),
            // The rest have an identity that is not tracked here.
            _ if std::mem::discriminant(self) == std::mem::discriminant(other)
                && !matches!(self, Self::Builtin(_) | Self::Closure(..)) =>
            {
                bail!("cannot compare {} with another", self.describe())
            }
            _ => false,
        })
    }
}

/// A number as JavaScript writes it.
fn number_text(value: f64) -> Result<String> {
    if value.is_infinite() {
        return Ok(if value > 0.0 { "Infinity" } else { "-Infinity" }.into());
    }
    let size = value.abs();
    if size >= 1e21 || (size > 0.0 && size < 1e-6) {
        bail!("cannot use the number {value:e} as text");
    }
    // Negative zero loses its sign.
    Ok((value + 0.0).to_string())
}

#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    names: HashMap<Rc<str>, Variable>,
    /// A block inside a function, which `var` declarations look past.
    block: bool,
}

struct Variable {
    value: Value,
    kind: Kind,
}

/// What a statement did to the enclosing function.
enum Flow {
    Next,
    Return(Value),
}

struct Machine {
    scopes: Vec<Scope>,
    steps: usize,
    depth: usize,
    exported: Option<Value>,
    /// Names that `$` may refer to, once the grammar has declared them.
    declared: Option<std::collections::HashSet<Rc<str>>>,
}

const GLOBALS: &[&str] = &[
    "alias",
    "blank",
    "choice",
    "field",
    "grammar",
    "optional",
    "prec",
    "repeat",
    "repeat1",
    "reserved",
    "seq",
    "sym",
    "token",
    "RegExp",
    "RustRegex",
    "Error",
    "Object",
    "Array",
    "String",
];

/// Properties of a global that are functions of their own.
const STATICS: &[(&str, &str, &str)] = &[
    ("prec", "left", "prec.left"),
    ("prec", "right", "prec.right"),
    ("prec", "dynamic", "prec.dynamic"),
    ("token", "immediate", "token.immediate"),
    ("Object", "keys", "Object.keys"),
    ("Object", "values", "Object.values"),
    ("Object", "entries", "Object.entries"),
    ("Object", "fromEntries", "Object.fromEntries"),
    ("Array", "isArray", "Array.isArray"),
];

const GRAMMAR_MEMBERS: &[&str] = &[
    "name",
    "word",
    "rules",
    "extras",
    "conflicts",
    "precedences",
    "externals",
    "inline",
    "supertypes",
    "reserved",
];

impl Machine {
    fn step(&mut self, line: usize) -> Result<()> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            bail!("line {line}: grammar.js evaluates more than {MAX_STEPS} expressions");
        }
        Ok(())
    }

    /// Count the size of a value that an expression or a call produced.
    fn charge(&mut self, value: &Value) {
        let length = match value {
            Value::Str(text) => text.len(),
            Value::List(list) => list.items.len(),
            Value::Record(record) => record.members.len(),
            // Each member can be a new rule, which takes far more memory than
            // an array element.
            Value::Rule(node) => match &node.children {
                Children::Members(members) => members.len().saturating_mul(STEP_SIZE),
                // A name is copied from the text that looked it up.
                Children::None => node.bytes,
                Children::Content(_) => 0,
            },
            Value::Undeclared(name) => name.len(),
            _ => 0,
        };
        self.steps = self.steps.saturating_add(length / STEP_SIZE);
    }

    fn descend<T>(&mut self, run: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth >= MAX_DEPTH {
            bail!("grammar.js calls and expressions nest more than {MAX_DEPTH} levels");
        }
        self.depth += 1;
        let result = run(self);
        self.depth -= 1;
        result
    }

    fn scope(&mut self, parent: usize, block: bool) -> usize {
        self.scopes.push(Scope {
            parent: Some(parent),
            block,
            names: HashMap::new(),
        });
        self.scopes.len() - 1
    }

    fn declare(
        &mut self,
        mut scope: usize,
        name: &Rc<str>,
        value: Value,
        kind: Kind,
    ) -> Result<()> {
        let mut current = self.scopes.get_mut(scope).context("missing scope")?;
        while kind == Kind::Var
            && current.block
            && let Some(parent) = current.parent
        {
            scope = parent;
            current = self.scopes.get_mut(scope).context("missing scope")?;
        }
        let variable = Variable { value, kind };
        if let Some(earlier) = current.names.insert(name.clone(), variable)
            && (kind, earlier.kind) != (Kind::Var, Kind::Var)
        {
            bail!("`{name}` is declared twice");
        }
        Ok(())
    }

    /// The value of a name that the current function declares.
    fn variable(&self, mut scope: usize, name: &str) -> Option<Value> {
        while let Some(current) = self.scopes.get(scope) {
            if let Some(variable) = current.names.get(name) {
                return Some(variable.value.clone());
            }
            scope = current.parent.filter(|_| current.block)?;
        }
        None
    }

    fn lookup(&self, mut scope: usize, name: &str) -> Option<Value> {
        while let Some(current) = self.scopes.get(scope) {
            if let Some(variable) = current.names.get(name) {
                return Some(variable.value.clone());
            }
            match current.parent {
                Some(parent) => scope = parent,
                None => break,
            }
        }
        if name == "module" {
            return Some(Value::Module);
        }
        GLOBALS
            .iter()
            .find(|global| **global == name)
            .map(|global| Value::Builtin(global))
    }

    fn assign(&mut self, mut scope: usize, name: &str, value: Value) -> Result<()> {
        while let Some(current) = self.scopes.get_mut(scope) {
            if let Some(variable) = current.names.get_mut(name) {
                if variable.kind == Kind::Const {
                    bail!("cannot assign to constant `{name}`");
                }
                variable.value = value;
                return Ok(());
            }
            match current.parent {
                Some(parent) => scope = parent,
                None => break,
            }
        }
        bail!("cannot assign to undeclared `{name}`")
    }

    fn run(&mut self, statements: &[Statement], scope: usize) -> Result<Flow> {
        // Function declarations are usable before the line that writes them.
        for statement in statements {
            if let Statement::Function(name, function) = statement {
                self.declare(
                    scope,
                    name,
                    Value::Closure(function.clone(), scope),
                    Kind::Let,
                )?;
            }
        }
        for statement in statements {
            if let Flow::Return(value) = self.descend(|this| this.statement(statement, scope))? {
                return Ok(Flow::Return(value));
            }
        }
        Ok(Flow::Next)
    }

    fn statement(&mut self, statement: &Statement, scope: usize) -> Result<Flow> {
        match statement {
            Statement::Function(..) => {}
            Statement::Declare { kind, bindings } => {
                for binding in bindings {
                    let value = match (&binding.default, &binding.pattern) {
                        (Some(value), _) => self.eval(value, scope)?,
                        // Repeating `var x;` keeps the value.
                        (None, Pattern::Name(name)) if *kind == Kind::Var => {
                            self.variable(scope, name).unwrap_or(Value::Undefined)
                        }
                        (None, _) => Value::Undefined,
                    };
                    self.bind(&binding.pattern, value, scope, *kind)?;
                }
            }
            Statement::Expression(expression) => {
                self.eval(expression, scope)?;
            }
            Statement::Return(value) => {
                return Ok(Flow::Return(match value {
                    Some(value) => self.eval(value, scope)?,
                    None => Value::Undefined,
                }));
            }
            Statement::If(condition, consequence, alternative) => {
                if self.eval(condition, scope)?.truthy() {
                    return self.descend(|this| this.statement(consequence, scope));
                }
                if let Some(alternative) = alternative {
                    return self.descend(|this| this.statement(alternative, scope));
                }
            }
            Statement::ForOf {
                kind,
                pattern,
                iterable,
                body,
            } => {
                let line = iterable.line;
                let values = self.eval(iterable, scope)?;
                for value in elements(&values).with_context(|| format!("line {line}"))? {
                    self.step(line)?;
                    let inner = self.scope(scope, true);
                    self.bind(pattern, value, inner, *kind)?;
                    let flow = self.descend(|this| this.statement(body, inner))?;
                    if let Flow::Return(_) = flow {
                        return Ok(flow);
                    }
                }
            }
            Statement::Throw(value) => {
                let line = value.line;
                let message = self.eval(value, scope)?;
                let message = message.text().unwrap_or_else(|_| "an error".into());
                bail!("line {line}: grammar.js threw: {message:.256}");
            }
            Statement::Block(statements) => {
                let inner = self.scope(scope, true);
                return self.run(statements, inner);
            }
        }
        Ok(Flow::Next)
    }

    fn bind_default(
        &mut self,
        binding: &Binding,
        value: Value,
        scope: usize,
        kind: Kind,
    ) -> Result<()> {
        let value = match (&value, &binding.default) {
            (Value::Undefined, Some(default)) => self.eval(default, scope)?,
            _ => value,
        };
        self.bind(&binding.pattern, value, scope, kind)
    }

    fn bind(&mut self, pattern: &Pattern, value: Value, scope: usize, kind: Kind) -> Result<()> {
        match pattern {
            Pattern::Name(name) => self.declare(scope, name, value, kind),
            Pattern::Array(bindings, rest) => {
                let mut values = elements(&value)?.into_iter();
                for binding in bindings {
                    let item = values.next().unwrap_or(Value::Undefined);
                    if let Some(binding) = binding {
                        self.bind_default(binding, item, scope, kind)?;
                    }
                }
                if let Some(rest) = rest {
                    self.bind(rest, Value::list(values.collect())?, scope, kind)?;
                }
                Ok(())
            }
            Pattern::Object(bindings) => {
                let Value::Record(record) = &value else {
                    bail!("cannot destructure {} as an object", value.describe());
                };
                for (name, binding) in bindings {
                    let item = record.members.get(name).cloned();
                    self.bind_default(binding, item.unwrap_or(Value::Undefined), scope, kind)?;
                }
                Ok(())
            }
        }
    }

    fn eval(&mut self, expression: &Expr, scope: usize) -> Result<Value> {
        self.step(expression.line)?;
        self.descend(|this| {
            let value = this.eval_kind(expression, scope)?;
            this.charge(&value);
            Ok(value)
        })
        .map_err(|error| {
            // The innermost failure already names the most useful line.
            if format!("{error:#}").starts_with("line ") {
                error
            } else {
                anyhow::anyhow!("line {}: {error:#}", expression.line)
            }
        })
    }

    fn eval_kind(&mut self, expression: &Expr, scope: usize) -> Result<Value> {
        Ok(match &expression.kind {
            ExprKind::Undefined => Value::Undefined,
            ExprKind::Null => Value::Null,
            ExprKind::Bool(value) => Value::Bool(*value),
            ExprKind::Number(value) => Value::Number(*value),
            ExprKind::Str(value) => Value::Str(value.clone()),
            ExprKind::Regex { source, flags } => Value::Regex {
                source: source.clone(),
                flags: regex_flags(flags)?,
            },
            ExprKind::Template {
                chunks,
                substitutions,
            } => {
                let mut text = String::new();
                let mut values = substitutions.iter();
                for chunk in chunks {
                    text.push_str(chunk);
                    if let Some(value) = values.next() {
                        text.push_str(&self.eval(value, scope)?.text()?);
                    }
                    if text.len() > MAX_LENGTH {
                        break;
                    }
                }
                Value::string(text)?
            }
            ExprKind::Ident(name) => self
                .lookup(scope, name)
                .with_context(|| format!("`{name}` is not defined"))?,
            ExprKind::Array(items) => Value::list(self.items(items, scope)?)?,
            ExprKind::Object(properties) => self.object(properties, scope)?,
            ExprKind::Function(function) => Value::Closure(function.clone(), scope),
            ExprKind::Unary(operator, operand) => {
                let value = self.eval(operand, scope)?;
                match (*operator, value) {
                    ("!", value) => Value::Bool(!value.truthy()),
                    ("-", Value::Number(value)) => Value::Number(-value),
                    ("+", Value::Number(value)) => Value::Number(value),
                    (_, value) => bail!("cannot apply `{operator}` to {}", value.describe()),
                }
            }
            ExprKind::Binary(operator, left, right) => {
                let left = self.eval(left, scope)?;
                let decided = match *operator {
                    "&&" => !left.truthy(),
                    "||" => left.truthy(),
                    "??" => !matches!(left, Value::Undefined | Value::Null),
                    _ => false,
                };
                if decided {
                    return Ok(left);
                }
                let right = self.eval(right, scope)?;
                if matches!(*operator, "&&" | "||" | "??") {
                    return Ok(right);
                }
                binary(operator, &left, &right)?
            }
            ExprKind::Conditional(condition, consequence, alternative) => {
                let branch = if self.eval(condition, scope)?.truthy() {
                    consequence
                } else {
                    alternative
                };
                self.eval(branch, scope)?
            }
            ExprKind::Assign(operator, target, value) => {
                // The target comes first, together with its current value.
                let object = match &target.kind {
                    ExprKind::Member(object, _) => self.eval(object, scope)?,
                    _ => Value::Undefined,
                };
                let arithmetic = operator.strip_suffix('=').filter(|op| !op.is_empty());
                let current = match (&target.kind, arithmetic) {
                    (_, None) => None,
                    (ExprKind::Member(_, name), _) => Some(self.member(&object, name)?),
                    _ => Some(self.eval(target, scope)?),
                };
                let mut value = self.eval(value, scope)?;
                if let (Some(arithmetic), Some(current)) = (arithmetic, current) {
                    value = binary(arithmetic, &current, &value)?;
                }
                match &target.kind {
                    ExprKind::Ident(name) => self.assign(scope, name, value.clone())?,
                    ExprKind::Member(_, name) => match object {
                        Value::Module if &**name == "exports" => {
                            if self.exported.replace(value.clone()).is_some() {
                                bail!("module.exports is assigned twice");
                            }
                        }
                        // Constants exported for dialects do not affect this
                        // grammar, for example `module.exports.PREC = PREC`.
                        Value::Exports => {}
                        other => bail!("cannot change a property of {}", other.describe()),
                    },
                    _ => bail!("unsupported assignment target"),
                }
                value
            }
            ExprKind::Member(object, name) => {
                let object = self.eval(object, scope)?;
                self.member(&object, name)?
            }
            ExprKind::Index(object, index) => {
                let object = self.eval(object, scope)?;
                let index = self.eval(index, scope)?;
                match (&object, &index) {
                    (Value::List(list), Value::Number(index)) => {
                        let position = (*index >= 0.0 && index.fract() == 0.0)
                            .then_some(*index as usize)
                            .and_then(|index| list.items.get(index));
                        position.cloned().unwrap_or(Value::Undefined)
                    }
                    (Value::Record(_), Value::Str(_) | Value::Number(_)) => {
                        self.member(&object, &index.text()?)?
                    }
                    (Value::Symbols, Value::Str(name)) => self.member(&object, name)?,
                    _ => bail!(
                        "cannot index {} with {}",
                        object.describe(),
                        index.describe()
                    ),
                }
            }
            ExprKind::Call(callee, arguments) => {
                if let ExprKind::Member(object, name) = &callee.kind {
                    let object = self.eval(object, scope)?;
                    let arguments = self.items(arguments, scope)?;
                    return match &object {
                        Value::List(list) => self.array_method(list, name, arguments),
                        Value::Str(text) => string_method(text, name, &arguments),
                        _ => {
                            let function = self.member(&object, name)?;
                            self.call(&function, arguments)
                                .with_context(|| format!("line {}: `{name}`", callee.line))
                        }
                    };
                }
                let function = self.eval(callee, scope)?;
                let arguments = self.items(arguments, scope)?;
                self.call(&function, arguments)?
            }
        })
    }

    fn items(&mut self, items: &[Item], scope: usize) -> Result<Vec<Value>> {
        let mut values = Vec::with_capacity(items.len());
        for item in items {
            let value = self.eval(&item.value, scope)?;
            if item.spread {
                values.extend(elements(&value)?);
                if values.len() > MAX_LENGTH {
                    bail!("an array has more than {MAX_LENGTH} elements");
                }
            } else {
                values.push(value);
            }
        }
        Ok(values)
    }

    fn object(&mut self, properties: &[Property], scope: usize) -> Result<Value> {
        let mut members = IndexMap::new();
        for property in properties {
            match property {
                Property::Named(name, value) => {
                    members.insert(name.clone(), self.eval(value, scope)?);
                }
                Property::Computed(name, value) => {
                    let name = self.eval(name, scope)?.text()?;
                    members.insert(name, self.eval(value, scope)?);
                }
                Property::Spread(value) => match self.eval(value, scope)? {
                    Value::Record(record) => members.extend(
                        record
                            .members
                            .iter()
                            .map(|(name, value)| (name.clone(), value.clone())),
                    ),
                    Value::Undefined | Value::Null => {}
                    other => bail!("cannot spread {} into an object", other.describe()),
                },
            }
        }
        Value::record(members)
    }

    fn member(&self, object: &Value, name: &str) -> Result<Value> {
        Ok(match object {
            Value::Symbols => {
                if let Some(declared) = &self.declared
                    && !declared.contains(name)
                {
                    return Ok(Value::Undeclared(name.into()));
                }
                Node::rule(
                    "SYMBOL",
                    vec![("name", Attribute::Text(name.into()))],
                    Children::None,
                )?
            }
            Value::Record(record) => record
                .members
                .get(name)
                .cloned()
                .unwrap_or(Value::Undefined),
            Value::List(list) if name == "length" => Value::Number(list.items.len() as f64),
            Value::Str(text) if name == "length" => {
                Value::Number(text.encode_utf16().count() as f64)
            }
            Value::Regex { source, .. } if name == "source" => Value::Str(source.clone()),
            Value::Regex { flags, .. } if name == "flags" => Value::Str(flags.clone()),
            Value::Module if name == "exports" => Value::Exports,
            Value::Builtin(global) => STATICS
                .iter()
                .find(|(owner, member, _)| owner == global && *member == name)
                .map(|(_, _, function)| Value::Builtin(function))
                .with_context(|| format!("`{global}.{name}` is not supported"))?,
            other => bail!("cannot read `{name}` of {}", other.describe()),
        })
    }

    fn call(&mut self, function: &Value, arguments: Vec<Value>) -> Result<Value> {
        match function {
            Value::Builtin(name) => {
                let value = self.builtin(name, arguments)?;
                self.charge(&value);
                Ok(value)
            }
            Value::Closure(function, parent) => {
                let scope = self.scope(*parent, false);
                let mut arguments = arguments.into_iter();
                for parameter in &function.parameters {
                    let value = arguments.next().unwrap_or(Value::Undefined);
                    self.bind_default(parameter, value, scope, Kind::Var)?;
                }
                if let Some(rest) = &function.rest {
                    self.bind(rest, Value::list(arguments.collect())?, scope, Kind::Var)?;
                }
                match &function.body {
                    Body::Expression(value) => self.eval(value, scope),
                    Body::Block(statements) => match self.run(statements, scope)? {
                        Flow::Return(value) => Ok(value),
                        Flow::Next => Ok(Value::Undefined),
                    },
                }
            }
            other => bail!("{} is not a function", other.describe()),
        }
    }

    fn array_method(
        &mut self,
        list: &Rc<List>,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value> {
        let items = &list.items;
        let first = arguments.first();
        match name {
            "concat" => {
                // One array can be an argument many times. Add up the lengths
                // before copying anything.
                let length = arguments.iter().fold(items.len(), |length, argument| {
                    length.saturating_add(match argument {
                        Value::List(more) => more.items.len(),
                        _ => 1,
                    })
                });
                if length > MAX_LENGTH {
                    bail!("an array has more than {MAX_LENGTH} elements");
                }
                let mut joined = Vec::with_capacity(length);
                joined.extend(items.iter().cloned());
                for argument in &arguments {
                    match argument {
                        Value::List(more) => joined.extend(more.items.iter().cloned()),
                        single => joined.push(single.clone()),
                    }
                }
                Value::list(joined)
            }
            "join" => {
                let separator = match first {
                    Some(separator) => separator.text()?,
                    None => ",".into(),
                };
                let mut text = String::new();
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        text.push_str(&separator);
                    }
                    if !matches!(item, Value::Undefined | Value::Null) {
                        text.push_str(&item.text()?);
                    }
                    if text.len() > MAX_LENGTH {
                        break;
                    }
                }
                Value::string(text)
            }
            "includes" => {
                if arguments.len() > 1 {
                    bail!("`includes` with a position is not supported");
                }
                for item in items {
                    if item.same(first.unwrap_or(&Value::Undefined))? {
                        return Ok(Value::Bool(true));
                    }
                }
                Ok(Value::Bool(false))
            }
            "slice" => {
                let range = slice_range(items.len(), &arguments)?;
                Value::list(items.get(range).unwrap_or_default().to_vec())
            }
            "flat" if arguments.is_empty() => flatten(items),
            "map" | "flatMap" | "filter" | "forEach" | "some" | "every" => {
                let callback = first.context("an array method needs a function")?;
                let mut results = Vec::new();
                for (index, item) in items.iter().enumerate() {
                    self.step(0)?;
                    let index = Value::Number(index as f64);
                    let whole = Value::List(list.clone());
                    let result = self.call(callback, vec![item.clone(), index, whole])?;
                    match name {
                        "map" | "flatMap" => results.push(result),
                        "filter" if result.truthy() => results.push(item.clone()),
                        "some" if result.truthy() => return Ok(Value::Bool(true)),
                        "every" if !result.truthy() => return Ok(Value::Bool(false)),
                        _ => {}
                    }
                }
                match name {
                    "flatMap" => flatten(&results),
                    "some" => Ok(Value::Bool(false)),
                    "every" => Ok(Value::Bool(true)),
                    "forEach" => Ok(Value::Undefined),
                    _ => Value::list(results),
                }
            }
            "reduce" => {
                let callback = first.context("reduce needs a function")?;
                let mut items = items.iter().enumerate();
                let mut total = match arguments.get(1) {
                    Some(initial) => initial.clone(),
                    None => items
                        .next()
                        .context("cannot reduce an empty array without an initial value")?
                        .1
                        .clone(),
                };
                for (index, item) in items {
                    self.step(0)?;
                    let index = Value::Number(index as f64);
                    let whole = Value::List(list.clone());
                    total = self.call(callback, vec![total, item.clone(), index, whole])?;
                }
                Ok(total)
            }
            _ => bail!("array method `{name}` is not supported"),
        }
    }

    fn builtin(&mut self, name: &'static str, mut arguments: Vec<Value>) -> Result<Value> {
        // Upstream lets `names.map(optional)` pass the index and the array.
        if matches!(arguments.as_slice(), [_, Value::Number(_), Value::List(_)])
            && matches!(
                name,
                "optional" | "repeat" | "repeat1" | "token" | "token.immediate"
            )
        {
            arguments.truncate(1);
        }
        let argument = |index: usize| arguments.get(index).unwrap_or(&Value::Undefined);
        let at_most = |limit: usize| -> Result<()> {
            if arguments.len() > limit {
                bail!(
                    "`{name}` takes {limit} argument(s) but received {}",
                    arguments.len()
                );
            }
            Ok(())
        };
        let content = |kind, attributes, value: &Value| {
            Node::rule(kind, attributes, Children::Content(rule(value)?))
        };
        let members = |kind, values: &[Value]| {
            let members = values.iter().map(rule).collect::<Result<_>>()?;
            Node::rule(kind, vec![], Children::Members(members))
        };
        let text = |index: usize, role: &str| match argument(index) {
            Value::Str(value) => Ok(value.clone()),
            other => bail!("`{name}` needs a string {role}, not {}", other.describe()),
        };
        match name {
            "seq" => members("SEQ", &arguments),
            "choice" => members("CHOICE", &arguments),
            "optional" => {
                at_most(1)?;
                let blank = Node::rule("BLANK", vec![], Children::None)?;
                members("CHOICE", &[argument(0).clone(), blank])
            }
            "blank" => {
                at_most(0)?;
                Node::rule("BLANK", vec![], Children::None)
            }
            "repeat" | "repeat1" | "token" | "token.immediate" => {
                at_most(1)?;
                let kind = match name {
                    "repeat" => "REPEAT",
                    "repeat1" => "REPEAT1",
                    "token" => "TOKEN",
                    _ => "IMMEDIATE_TOKEN",
                };
                content(kind, vec![], argument(0))
            }
            "prec" | "prec.left" | "prec.right" | "prec.dynamic" => {
                at_most(2)?;
                let implied = matches!(name, "prec.left" | "prec.right") && arguments.len() == 1;
                let (level, value) = if implied {
                    (Attribute::Number(0), argument(0))
                } else {
                    let level = match argument(0) {
                        Value::Number(level)
                            if level.fract() == 0.0
                                && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(level) =>
                        {
                            Attribute::Number(*level as i32)
                        }
                        Value::Str(label) if name != "prec.dynamic" => {
                            Attribute::Text(label.clone())
                        }
                        other => bail!(
                            "`{name}` needs an integer{} precedence, not {}",
                            if name == "prec.dynamic" {
                                ""
                            } else {
                                " or named"
                            },
                            other.describe()
                        ),
                    };
                    (level, argument(1))
                };
                let kind = match name {
                    "prec" => "PREC",
                    "prec.left" => "PREC_LEFT",
                    "prec.right" => "PREC_RIGHT",
                    _ => "PREC_DYNAMIC",
                };
                content(kind, vec![("value", level)], value)
            }
            "field" => {
                at_most(2)?;
                let label = text(0, "name")?;
                content("FIELD", vec![("name", Attribute::Text(label))], argument(1))
            }
            "alias" => {
                at_most(2)?;
                let (value, named) = match argument(1) {
                    Value::Str(value) => (value.clone(), false),
                    Value::Rule(node) => {
                        let name = node.symbol_name();
                        (
                            name.context("`alias` needs a string or `$.name`")?.clone(),
                            true,
                        )
                    }
                    Value::Undeclared(name) => (name.clone(), true),
                    other => bail!(
                        "`alias` needs a string or `$.name`, not {}",
                        other.describe()
                    ),
                };
                let attributes = vec![
                    ("named", Attribute::Flag(named)),
                    ("value", Attribute::Text(value)),
                ];
                content("ALIAS", attributes, argument(0))
            }
            "reserved" => {
                at_most(2)?;
                let context = text(0, "context name")?;
                let attributes = vec![("context_name", Attribute::Text(context))];
                content("RESERVED", attributes, argument(1))
            }
            "sym" => {
                at_most(1)?;
                self.member(&Value::Symbols, &text(0, "rule name")?)
            }
            "RegExp" => {
                at_most(2)?;
                let (source, flags) = match argument(0) {
                    Value::Regex { source, flags } => (source.clone(), flags.clone()),
                    Value::Str(source) => (source.clone(), "".into()),
                    other => bail!("cannot build a RegExp from {}", other.describe()),
                };
                let flags = match argument(1) {
                    Value::Undefined => flags,
                    _ => regex_flags(&text(1, "of flags")?)?,
                };
                // An empty literal would be a comment.
                let source = if source.is_empty() {
                    "(?:)".into()
                } else {
                    source
                };
                Ok(Value::Regex { source, flags })
            }
            "Error" => Ok(argument(0).clone()),
            "String" => {
                at_most(1)?;
                Ok(Value::Str(argument(0).text()?))
            }
            "Array.isArray" => Ok(Value::Bool(matches!(argument(0), Value::List(_)))),
            "Object.keys" | "Object.values" | "Object.entries" => {
                let Value::Record(record) = argument(0) else {
                    bail!("`{name}` needs an object, not {}", argument(0).describe());
                };
                let entries = record.members.iter().map(|(key, value)| {
                    let key = Value::Str(key.clone());
                    match name {
                        "Object.keys" => Ok(key),
                        "Object.values" => Ok(value.clone()),
                        _ => Value::list(vec![key, value.clone()]),
                    }
                });
                Value::list(entries.collect::<Result<_>>()?)
            }
            "Object.fromEntries" => {
                let mut result = IndexMap::new();
                for entry in elements(argument(0))? {
                    let Value::List(pair) = &entry else {
                        bail!("an entry must be an array, not {}", entry.describe());
                    };
                    let key = pair.items.first().context("an entry needs a key")?.text()?;
                    let value = pair.items.get(1).cloned().unwrap_or(Value::Undefined);
                    result.insert(key, value);
                }
                Value::record(result)
            }
            "grammar" => {
                if arguments.len() != 1 {
                    bail!("extending another grammar with `grammar(base, ...)` is not supported");
                }
                self.grammar(argument(0))
            }
            _ => bail!("`{name}` cannot be called"),
        }
    }

    /// Evaluate one role such as `extras`, which upstream writes as a
    /// function of the rule table.
    fn role(&mut self, options: &Record, name: &str) -> Result<Option<Vec<Value>>> {
        let Some(role) = options.members.get(name) else {
            return Ok(None);
        };
        self.table_function(role)
            .and_then(|value| elements(&value))
            .with_context(|| format!("invalid `{name}`"))
            .map(Some)
    }

    fn table_function(&mut self, function: &Value) -> Result<Value> {
        if !matches!(function, Value::Closure(..)) {
            bail!("expected a function of `$`, not {}", function.describe());
        }
        self.call(function, vec![Value::Symbols, Value::Undefined])
    }

    fn grammar(&mut self, options: &Value) -> Result<Value> {
        let Value::Record(options) = options else {
            bail!("`grammar` needs an object, not {}", options.describe());
        };
        for name in options.members.keys() {
            if !GRAMMAR_MEMBERS.contains(&&**name) {
                bail!("unknown grammar member `{name}`");
            }
        }
        let name = match options.members.get("name") {
            Some(Value::Str(name)) if !name.is_empty() => name.clone(),
            _ => bail!("a grammar needs a nonempty string `name`"),
        };
        let Some(Value::Record(rules)) = options.members.get("rules") else {
            bail!("a grammar needs a `rules` object");
        };

        self.declared = None;
        let externals = rule_rows(self.role(options, "externals")?.unwrap_or_default())
            .context("invalid `externals`")?;
        self.declared = Some(
            rules
                .members
                .keys()
                .cloned()
                .chain(
                    externals
                        .iter()
                        .filter_map(|node| node.symbol_name())
                        .cloned(),
                )
                .collect(),
        );

        let mut document = Map::new();
        document.insert("name".into(), json!(&*name));
        if let Some(word) = options.members.get("word") {
            let word = self.table_function(word).context("invalid `word`")?;
            let node = rule(&word).context("invalid `word`")?;
            let word = node.symbol_name().context("`word` must be `$.name`")?;
            document.insert("word".into(), json!(&**word));
        }

        let mut bodies = Map::new();
        let mut budget = Budget::default();
        for (rule_name, body) in &rules.members {
            let body = self
                .table_function(body)
                .and_then(|value| rule(&value))
                .with_context(|| format!("Failed to evaluate rule '{rule_name}'"))?;
            budget.charge(&body)?;
            bodies.insert(rule_name.to_string(), body.to_json());
        }
        document.insert("rules".into(), Json::Object(bodies));

        let extras = match self.role(options, "extras")? {
            Some(extras) => rule_rows(extras).context("invalid `extras`")?,
            None => rule_rows(vec![Value::Regex {
                source: r"\s".into(),
                flags: "".into(),
            }])?,
        };
        document.insert("extras".into(), budget.rows(&extras)?);

        let mut conflicts = Vec::new();
        for group in self.role(options, "conflicts")?.unwrap_or_default() {
            let names = elements(&group).and_then(|group| budget.names(group, "conflicts"))?;
            conflicts.push(json!(names));
        }
        document.insert("conflicts".into(), Json::Array(conflicts));

        let mut precedences = Vec::new();
        for group in self.role(options, "precedences")?.unwrap_or_default() {
            let group = elements(&group)
                .and_then(rule_rows)
                .context("invalid `precedences`")?;
            if group
                .iter()
                .any(|node| node.symbol_name().is_none() && node.kind != "STRING")
            {
                bail!("`precedences` lists may contain only names and `$.name` symbols");
            }
            precedences.push(budget.rows(&group)?);
        }
        document.insert("precedences".into(), Json::Array(precedences));
        document.insert("externals".into(), budget.rows(&externals)?);

        for role in ["inline", "supertypes"] {
            let names = budget.names(self.role(options, role)?.unwrap_or_default(), role)?;
            document.insert(role.into(), json!(names));
        }

        let mut reserved = Map::new();
        match options.members.get("reserved") {
            None => {}
            Some(Value::Record(sets)) => {
                for (set, words) in &sets.members {
                    let words = self
                        .table_function(words)
                        .and_then(|value| elements(&value))
                        .and_then(rule_rows)
                        .with_context(|| format!("invalid `reserved.{set}`"))?;
                    reserved.insert(set.to_string(), budget.rows(&words)?);
                }
            }
            Some(other) => bail!("`reserved` must be an object, not {}", other.describe()),
        }
        document.insert("reserved".into(), Json::Object(reserved));
        Ok(Value::Grammar(Rc::new(Json::Object(document))))
    }
}

/// The part of the finished document that is already spoken for.
#[derive(Default)]
struct Budget {
    nodes: usize,
    bytes: usize,
}

impl Budget {
    fn charge(&mut self, node: &Node) -> Result<()> {
        self.nodes = self.nodes.saturating_add(node.size);
        self.bytes = self.bytes.saturating_add(node.bytes);
        if self.nodes > MAX_RULE_NODES {
            bail!("the grammar expands to more than {MAX_RULE_NODES} nodes");
        }
        if self.bytes > MAX_RULE_BYTES {
            bail!("the grammar expands to more than {MAX_RULE_BYTES} bytes of text");
        }
        Ok(())
    }

    fn rows(&mut self, nodes: &[Rc<Node>]) -> Result<Json> {
        let row = |node: &Rc<Node>| {
            self.charge(node)?;
            Ok(node.to_json())
        };
        Ok(Json::Array(nodes.iter().map(row).collect::<Result<_>>()?))
    }

    fn names(&mut self, values: Vec<Value>, role: &str) -> Result<Vec<String>> {
        let name = |(index, value): (usize, &Value)| {
            let node = rule(value).with_context(|| format!("invalid {role}[{index}]"))?;
            self.charge(&node)?;
            let name = node.symbol_name();
            name.map(|name| name.to_string())
                .with_context(|| format!("{role}[{index}] must name a rule ($.rule)"))
        };
        values.iter().enumerate().map(name).collect()
    }
}

fn rule_rows(values: Vec<Value>) -> Result<Vec<Rc<Node>>> {
    values.iter().map(rule).collect()
}

/// The conversion upstream applies to every rule argument.
fn rule(value: &Value) -> Result<Rc<Node>> {
    let node = match value {
        Value::Rule(node) => return Ok(node.clone()),
        Value::Str(text) => Node::rule(
            "STRING",
            vec![("value", Attribute::Text(text.clone()))],
            Children::None,
        )?,
        Value::Regex { source, flags } => {
            let mut attributes = vec![("value", Attribute::Text(source.clone()))];
            if !flags.is_empty() {
                attributes.push(("flags", Attribute::Text(flags.clone())));
            }
            Node::rule("PATTERN", attributes, Children::None)?
        }
        Value::Undeclared(name) => {
            bail!("`$.{name}` is not a rule or an external token of this grammar")
        }
        other => bail!(
            "expected a rule, a string or a regular expression, not {}",
            other.describe()
        ),
    };
    match node {
        Value::Rule(node) => Ok(node),
        other => bail!("expected a rule, not {}", other.describe()),
    }
}

/// Write regular expression flags in the order that JavaScript reports them.
fn regex_flags(flags: &str) -> Result<Rc<str>> {
    let mut sorted: Vec<_> = flags.chars().collect();
    sorted.sort_unstable();
    let repeated = sorted.windows(2).any(|pair| pair.first() == pair.last());
    if repeated
        || sorted.iter().any(|flag| !"dgimsuvy".contains(*flag))
        || (sorted.contains(&'u') && sorted.contains(&'v'))
    {
        bail!("invalid regular expression flags `{flags}`");
    }
    Ok(sorted.into_iter().collect::<String>().into())
}

fn elements(value: &Value) -> Result<Vec<Value>> {
    match value {
        Value::List(list) => Ok(list.items.clone()),
        Value::Str(text) => Ok(text
            .chars()
            .map(|ch| Value::Str(ch.to_string().into()))
            .collect()),
        other => bail!("expected an array, not {}", other.describe()),
    }
}

fn flatten(items: &[Value]) -> Result<Value> {
    let mut flat = Vec::new();
    for item in items {
        match item {
            Value::List(inner) => flat.extend(inner.items.iter().cloned()),
            single => flat.push(single.clone()),
        }
        if flat.len() > MAX_LENGTH {
            break;
        }
    }
    Value::list(flat)
}

fn slice_range(length: usize, arguments: &[Value]) -> Result<std::ops::Range<usize>> {
    let bound = |index: usize, default: usize| match arguments.get(index) {
        None | Some(Value::Undefined) => Ok(default),
        Some(Value::Number(value)) if value.fract() == 0.0 => Ok(if *value < 0.0 {
            length.saturating_sub(value.abs() as usize)
        } else {
            (*value as usize).min(length)
        }),
        Some(other) => bail!("slice needs integers, not {}", other.describe()),
    };
    let start = bound(0, 0)?;
    Ok(start..bound(1, length)?.max(start))
}

fn binary(operator: &str, left: &Value, right: &Value) -> Result<Value> {
    Ok(match (operator, left, right) {
        ("===", ..) => Value::Bool(left.same(right)?),
        ("!==", ..) => Value::Bool(!left.same(right)?),
        // Loose equality differs only by coercion. Admit the common null test
        // and operands of one type, where both operators agree.
        ("==" | "!=", ..) => {
            let empty = |value: &Value| matches!(value, Value::Undefined | Value::Null);
            let equal = if empty(left) || empty(right) {
                empty(left) && empty(right)
            } else if std::mem::discriminant(left) == std::mem::discriminant(right) {
                left.same(right)?
            } else {
                bail!(
                    "`{operator}` compares {} with {}. Use `===`",
                    left.describe(),
                    right.describe()
                )
            };
            Value::Bool(equal == (operator == "=="))
        }
        ("+", Value::Number(a), Value::Number(b)) => Value::Number(a + b),
        ("+", Value::Str(_), _) | ("+", _, Value::Str(_)) => {
            Value::string(format!("{}{}", left.text()?, right.text()?))?
        }
        ("-", Value::Number(a), Value::Number(b)) => Value::Number(a - b),
        ("*", Value::Number(a), Value::Number(b)) => Value::Number(a * b),
        ("/", Value::Number(a), Value::Number(b)) => Value::Number(a / b),
        ("%", Value::Number(a), Value::Number(b)) => Value::Number(a % b),
        ("<", Value::Number(a), Value::Number(b)) => Value::Bool(a < b),
        (">", Value::Number(a), Value::Number(b)) => Value::Bool(a > b),
        ("<=", Value::Number(a), Value::Number(b)) => Value::Bool(a <= b),
        (">=", Value::Number(a), Value::Number(b)) => Value::Bool(a >= b),
        _ => bail!(
            "cannot apply `{operator}` to {} and {}",
            left.describe(),
            right.describe()
        ),
    })
}

fn string_method(text: &str, name: &str, arguments: &[Value]) -> Result<Value> {
    let argument = || {
        arguments
            .first()
            .with_context(|| format!("string method `{name}` needs an argument"))?
            .text()
    };
    match name {
        "toUpperCase" => Value::string(text.to_uppercase()),
        "toLowerCase" => Value::string(text.to_lowercase()),
        "trim" => Value::string(text.trim().to_owned()),
        "concat" => {
            let mut joined = text.to_owned();
            for value in arguments {
                joined.push_str(&value.text()?);
                if joined.len() > MAX_LENGTH {
                    break;
                }
            }
            Value::string(joined)
        }
        "includes" | "startsWith" | "endsWith" | "split" if arguments.len() > 1 => {
            bail!("string method `{name}` is only supported with one argument")
        }
        "includes" => Ok(Value::Bool(text.contains(&*argument()?))),
        "startsWith" => Ok(Value::Bool(text.starts_with(&*argument()?))),
        "endsWith" => Ok(Value::Bool(text.ends_with(&*argument()?))),
        "split" => {
            let separator = argument()?;
            if separator.is_empty() {
                // Upstream splits between UTF-16 units, inside such a character.
                if let Some(ch) = text.chars().find(|ch| ch.len_utf16() > 1) {
                    bail!("cannot split `{ch}` into single characters");
                }
                return Value::list(elements(&Value::Str(text.into()))?);
            }
            Value::list(
                text.split(&*separator)
                    .map(|part| Value::Str(part.into()))
                    .collect(),
            )
        }
        // Offsets count UTF-16 units upstream. ASCII text has one per byte.
        "slice" if text.is_ascii() => {
            let range = slice_range(text.len(), arguments)?;
            Value::string(text.get(range).unwrap_or_default().to_owned())
        }
        _ => bail!("string method `{name}` is not supported"),
    }
}
