//! Evaluate the declarative JavaScript found in Tree-sitter grammars.
//!
//! Upstream grammars build rules with their own constants, helper functions
//! and array methods. Matching source text cannot follow those, so this
//! module interprets them and returns the `grammar.json` document that
//! `tree-sitter generate` writes. Other importers then read that document.
//!
//! This is a subset of JavaScript, not a general engine. It has no access to
//! the environment or the clock. Only [`evaluate_grammar_js_file`] reads files,
//! and only the `.js` files that the grammar requires. An array can grow, but
//! never so that it contains itself, which keeps every value acyclic. Work,
//! output size and nesting are bounded, and anything outside the subset is an
//! error that names its line.

use anyhow::{Context, Result, bail};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Map, Value as Json, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

mod lexer;
mod modules;
mod syntax;

use syntax::{
    Binding, Body, Expr, ExprKind, Function, Import, Item, Kind, Pattern, Property, Statement,
};

/// The grammar stopped itself, or used up a limit. Reading its source in
/// another way would only hide that.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(super) struct Stopped(String);

/// Give `error` the text `message`, and keep whether the grammar stopped.
fn reworded(error: &anyhow::Error, message: String) -> anyhow::Error {
    if error.is::<Stopped>() {
        Stopped(message).into()
    } else {
        anyhow::Error::msg(message)
    }
}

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
/// Files in one grammar, counting `grammar.js`.
const MAX_MODULES: usize = 64;
/// Steps that one `require` call counts for.
const REQUIRE_STEPS: usize = 256;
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
/// exhausted limit all return an error with the source line. Source text has
/// no location, so `require` is an error too. Use [`evaluate_grammar_js_file`]
/// for a grammar with modules.
pub fn evaluate_grammar_js(source: &str) -> Result<Json> {
    evaluate(source, None).map(|grammar| grammar.document)
}

/// A grammar that [`evaluate_grammar_js_file`] read from disk.
#[derive(Debug, Clone)]
pub struct EvaluatedGrammar {
    /// The `grammar.json` document.
    pub document: Json,
    /// The canonical path of every file that was read, `grammar.js` first. A
    /// build script should print `cargo::rerun-if-changed` for each of them.
    pub files: Vec<PathBuf>,
}

/// Evaluate a `grammar.js` file together with the modules it requires.
///
/// The document is the one [`evaluate_grammar_js`] describes. A grammar that
/// extends another one also has an `inherits` member with the base's name.
///
/// `require` and `import` find a relative module from the file that loads it. Any other
/// name is looked up in the `node_modules` directory of each ancestor, and then
/// beside the package that contains the file. The exact path, `.js` and
/// `/index.js` are tried in this order. Only `.js` and `.mjs` files are
/// read, each of them once, and `package.json` is not consulted.
///
/// # Errors
///
/// In addition to the errors of [`evaluate_grammar_js`], a file that cannot be
/// read, a missing module and modules that require each other in a cycle are
/// errors. A line in a required module is followed by the path of its file.
pub fn evaluate_grammar_js_file(path: &Path) -> Result<EvaluatedGrammar> {
    evaluate(&modules::read(path)?, Some(path))
}

/// Evaluate source that was read from `path`, if it is known.
pub(super) fn evaluate(source: &str, path: Option<&Path>) -> Result<EvaluatedGrammar> {
    let path = path.map(modules::canonical).transpose()?;
    let mut machine = Machine {
        building: false,
        scopes: Vec::new(),
        modules: Vec::new(),
        steps: 0,
        depth: 0,
        declared: None,
        held: Vec::new(),
    };
    let exports = match machine.load(source, path)? {
        // Tree-sitter imports the file and prefers its default export.
        Value::Record(record) => record.get("default"),
        other => Some(other),
    };
    match exports.map(|value| machine.settle(value)).transpose()? {
        Some(Value::Grammar(grammar)) => Ok(EvaluatedGrammar {
            document: grammar.to_json(),
            files: machine.modules.into_iter().filter_map(|m| m.path).collect(),
        }),
        None if machine.modules.first().is_some_and(Module::is_empty) => {
            bail!("grammar.js does not assign module.exports")
        }
        _ => bail!("module.exports must be a grammar({{ ... }}) call"),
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

    /// A property of the object that upstream represents a rule with.
    fn member(&self, name: &str) -> Result<Value> {
        let own = self.attributes.iter().find(|(own, _)| *own == name);
        Ok(match (name, &self.children) {
            ("type", _) => Value::Str(self.kind.into()),
            ("content", Children::Content(content)) => Value::Rule(content.clone()),
            ("members", Children::Members(members)) => Value::List(Rc::new(List {
                items: RefCell::new(members.iter().cloned().map(Value::Rule).collect()),
                depth: Cell::new(1),
                held: Cell::new(false),
                of_rule: true,
            })),
            _ => match own.map(|(_, value)| value) {
                None => Value::Undefined,
                Some(Attribute::Text(text)) => Value::Str(text.clone()),
                Some(Attribute::Flag(value)) => Value::Bool(*value),
                Some(Attribute::Number(value)) => Value::Number(f64::from(*value)),
            },
        })
    }

    /// Every property, for an object that copies this rule.
    fn members(&self) -> Result<Members> {
        let own = self.attributes.iter().map(|(name, _)| *name);
        let nested = match &self.children {
            Children::None => None,
            Children::Content(_) => Some("content"),
            Children::Members(_) => Some("members"),
        };
        let names = std::iter::once("type").chain(own).chain(nested);
        let member = |name| Ok((Rc::from(name), self.member(name)?));
        names.map(member).collect()
    }

    /// Read a rule that the grammar wrote as an object, such as
    /// `{ ...original, members: [...] }`.
    fn from_record(record: &Record) -> Result<Value> {
        let mut members = record.members();
        let Some(Value::Str(kind)) = members.shift_remove("type") else {
            bail!("expected a rule, but this object has no `type`");
        };
        let shape = SHAPES.iter().find(|(name, ..)| **name == *kind);
        let (kind, names, nested) =
            *shape.with_context(|| format!("unknown rule type `{kind:.64}`"))?;
        // Tree-sitter does not turn a string in such an object into a rule.
        let part = |value: &Value| match value {
            Value::Rule(_) | Value::Record(_) => rule(value),
            other => bail!("a {kind} object contains {}, not a rule", other.describe()),
        };
        let mut attributes = Vec::new();
        for name in names {
            let value = match (*name, members.shift_remove(*name)) {
                ("flags", None | Some(Value::Undefined)) => continue,
                ("named", Some(Value::Bool(value))) => Attribute::Flag(value),
                ("value", Some(value)) if kind.starts_with("PREC") => {
                    level(&value, kind == "PREC_DYNAMIC")
                        .with_context(|| format!("invalid `value` in a {kind} object"))?
                }
                ("name" | "value" | "flags" | "context_name", Some(Value::Str(text))) => {
                    Attribute::Text(text)
                }
                _ => bail!("a {kind} object needs a valid `{name}`"),
            };
            attributes.push((*name, value));
        }
        let children = match nested {
            None => Children::None,
            Some(name) => match (name, members.shift_remove(name)) {
                ("content", Some(value)) => Children::Content(part(&value)?),
                (_, Some(Value::List(list))) => {
                    Children::Members(list.items().iter().map(part).collect::<Result<_>>()?)
                }
                _ => bail!("a {kind} object needs a valid `{name}`"),
            },
        };
        if let Some(name) = members.keys().next() {
            bail!("a {kind} object has an unknown member `{name:.64}`");
        }
        Self::rule(kind, attributes, children)
    }

    fn symbol_name(&self) -> Option<&Rc<str>> {
        match self.attributes.first() {
            Some(("name", Attribute::Text(name))) if self.kind == "SYMBOL" => Some(name),
            _ => None,
        }
    }
}

/// The attributes of each kind of rule, and the member that holds other rules.
const SHAPES: &[(&str, &[&str], Option<&str>)] = &[
    ("BLANK", &[], None),
    ("STRING", &["value"], None),
    ("PATTERN", &["value", "flags"], None),
    ("SYMBOL", &["name"], None),
    ("SEQ", &[], Some("members")),
    ("CHOICE", &[], Some("members")),
    ("REPEAT", &[], Some("content")),
    ("REPEAT1", &[], Some("content")),
    ("TOKEN", &[], Some("content")),
    ("IMMEDIATE_TOKEN", &[], Some("content")),
    ("PREC", &["value"], Some("content")),
    ("PREC_LEFT", &["value"], Some("content")),
    ("PREC_RIGHT", &["value"], Some("content")),
    ("PREC_DYNAMIC", &["value"], Some("content")),
    ("FIELD", &["name"], Some("content")),
    ("ALIAS", &["named", "value"], Some("content")),
    ("RESERVED", &["context_name"], Some("content")),
];

/// The level of a rule. Only `prec.dynamic` has no named ones.
fn level(value: &Value, dynamic: bool) -> Result<Attribute> {
    Ok(match value {
        Value::Number(level)
            if level.fract() == 0.0
                && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(level) =>
        {
            Attribute::Number(*level as i32)
        }
        Value::Str(label) if !dynamic => Attribute::Text(label.clone()),
        other => bail!(
            "expected an integer{} precedence, not {}",
            if dynamic { "" } else { " or named" },
            other.describe()
        ),
    })
}

/// An array, which `push` may extend.
///
/// The depth of an array is greater than the depth of each item. A container
/// relies on that number, so an array that is `held` by one keeps its depth.
/// This rules out cycles and bounds the recursion when a value is dropped.
struct List {
    items: RefCell<Vec<Value>>,
    depth: Cell<usize>,
    held: Cell<bool>,
    /// A copy of the members of a rule. Pushing to it would not reach the rule.
    of_rule: bool,
}

impl List {
    fn len(&self) -> usize {
        self.items.borrow().len()
    }

    fn get(&self, index: usize) -> Option<Value> {
        self.items.borrow().get(index).cloned()
    }

    /// A copy, so that no borrow is active while a callback runs.
    fn items(&self) -> Vec<Value> {
        self.items.borrow().clone()
    }

    fn push(&self, values: Vec<Value>) -> Result<usize> {
        if self.of_rule {
            bail!("cannot push to the members of a rule");
        }
        // This marks the new items as held, and so also an array that is
        // pushed into itself.
        let depth = Value::nest(values.iter())?.max(self.depth.get());
        if self.held.get() && depth > self.depth.get() {
            bail!("cannot push a nested array or object into an array that another value contains");
        }
        let mut items = self.items.borrow_mut();
        if items.len().saturating_add(values.len()) > MAX_LENGTH {
            bail!("an array has more than {MAX_LENGTH} elements");
        }
        items.extend(values);
        self.depth.set(depth);
        Ok(items.len())
    }
}

type Members = IndexMap<Rc<str>, Value>;

/// An object, which `Object.assign` may extend. Its depth follows the rule
/// that [`List`] describes.
struct Record {
    members: RefCell<Members>,
    depth: Cell<usize>,
    held: Cell<bool>,
}

impl Record {
    fn get(&self, name: &str) -> Option<Value> {
        self.members.borrow().get(name).cloned()
    }

    /// A copy, so that no borrow is active while a callback runs.
    fn members(&self) -> Members {
        self.members.borrow().clone()
    }

    fn assign(&self, values: Members) -> Result<()> {
        let depth = Value::nest(values.values())?.max(self.depth.get());
        if self.held.get() && depth > self.depth.get() {
            bail!(
                "cannot assign a nested array or object to an object that another value contains"
            );
        }
        let mut members = self.members.borrow_mut();
        if members.len().saturating_add(values.len()) > MAX_LENGTH {
            bail!("an object has more than {MAX_LENGTH} members");
        }
        members.extend(values);
        sort_members(&mut members);
        self.depth.set(depth);
        Ok(())
    }
}

/// JavaScript lists integer names first, in numeric order.
fn sort_members(members: &mut Members) {
    let index = |name: &str| {
        let index = name.parse::<u32>().ok()?;
        (index != u32::MAX && index.to_string() == name).then_some(index)
    };
    members.sort_by_cached_key(|name, _| index(name).map_or((1, 0), |index| (0, index)));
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
    /// `module`, `module.exports` and `require` of the module with this index.
    Module(usize),
    Exports(usize),
    Require(usize),
    Grammar(Rc<Grammar>),
}

impl Value {
    fn depth(&self) -> usize {
        match self {
            Self::List(list) => list.depth.get(),
            Self::Record(record) => record.depth.get(),
            _ => 0,
        }
    }

    fn list(items: Vec<Value>) -> Result<Self> {
        if items.len() > MAX_LENGTH {
            bail!("an array has more than {MAX_LENGTH} elements");
        }
        let depth = Self::nest(items.iter())?;
        Ok(Self::List(Rc::new(List {
            items: items.into(),
            depth: depth.into(),
            held: false.into(),
            of_rule: false,
        })))
    }

    fn names(names: &[String]) -> Result<Self> {
        let symbols = names.iter().map(|name| symbol(name));
        Self::list(symbols.collect::<Result<_>>()?)
    }

    fn rules(rules: &[Rc<Node>]) -> Result<Self> {
        Self::list(rules.iter().cloned().map(Self::Rule).collect())
    }

    fn record(mut members: Members) -> Result<Self> {
        sort_members(&mut members);
        let depth = Self::nest(members.values())?;
        Ok(Self::Record(Rc::new(Record {
            members: members.into(),
            depth: depth.into(),
            held: false.into(),
        })))
    }

    /// The depth of a container that takes hold of these values.
    fn nest<'a>(values: impl Iterator<Item = &'a Value>) -> Result<usize> {
        let hold = |value: &'a Value| {
            match value {
                Self::List(list) => list.held.set(true),
                Self::Record(record) => record.held.set(true),
                _ => {}
            }
            value.depth()
        };
        let depth = 1 + values.map(hold).max().unwrap_or(0);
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
            Self::Closure(..) | Self::Builtin(_) | Self::Require(_) => "a function",
            Self::Symbols => "the rule table `$`",
            Self::Rule(_) => "a rule",
            Self::Undeclared(_) => "an undeclared rule",
            Self::Module(_) => "`module`",
            Self::Exports(_) => "`module.exports`",
            Self::Grammar(_) => "a grammar",
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::Str(_) => "string",
            Self::Closure(..) | Self::Builtin(_) | Self::Require(_) => "function",
            _ => "object",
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
    /// Index of the module that contains the source text.
    module: usize,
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

/// One evaluated file. The first one is `grammar.js` itself.
#[derive(Default)]
struct Module {
    /// Canonical, unless only the source text is known.
    path: Option<PathBuf>,
    /// The value assigned to `module.exports`, which is never an `Exports`.
    exports: Option<Value>,
    /// Properties set on `module.exports`, such as constants for dialects.
    members: IndexMap<Rc<str>, Value>,
    /// The statement and the local name behind each name that `export` gives
    /// away. A variable can be declared later, so they are read at the end.
    exported: Vec<(usize, Rc<str>, Rc<str>)>,
    /// The file has `import` or `export` statements.
    standard: bool,
    /// What `require` returns, once the file has run to its end.
    result: Option<Value>,
}

impl Module {
    fn is_empty(&self) -> bool {
        self.exports.is_none() && self.members.is_empty()
    }
}

/// The result of `grammar(...)`, in the form that an extension starts from.
#[derive(Default)]
struct Grammar {
    name: Rc<str>,
    inherits: Option<Rc<str>>,
    word: Option<String>,
    rules: IndexMap<Rc<str>, Rc<Node>>,
    extras: Vec<Rc<Node>>,
    conflicts: Vec<Vec<String>>,
    precedences: Vec<Vec<Rc<Node>>>,
    externals: Vec<Rc<Node>>,
    inline: Vec<String>,
    supertypes: Vec<String>,
    reserved: IndexMap<Rc<str>, Vec<Rc<Node>>>,
}

impl Grammar {
    /// Charge every rule before `to_json` expands the shared ones.
    fn charge(&self) -> Result<()> {
        let mut nodes = 0usize;
        let mut bytes = 0usize;
        let rules = self.rules.values().chain(&self.extras);
        let rules = rules.chain(self.precedences.iter().flatten());
        let rules = rules.chain(&self.externals);
        for node in rules.chain(self.reserved.values().flatten()) {
            nodes = nodes.saturating_add(node.size);
            bytes = bytes.saturating_add(node.bytes);
        }
        let names = self.conflicts.iter().flatten();
        for name in names.chain(&self.inline).chain(&self.supertypes) {
            nodes = nodes.saturating_add(1);
            bytes = bytes.saturating_add(name.len());
        }
        if nodes > MAX_RULE_NODES {
            bail!("the grammar expands to more than {MAX_RULE_NODES} nodes");
        }
        if bytes > MAX_RULE_BYTES {
            bail!("the grammar expands to more than {MAX_RULE_BYTES} bytes of text");
        }
        Ok(())
    }

    fn to_json(&self) -> Json {
        let rows = |nodes: &[Rc<Node>]| -> Json { nodes.iter().map(|n| n.to_json()).collect() };
        let mut document = Map::new();
        document.insert("name".into(), json!(&*self.name));
        if let Some(base) = &self.inherits {
            document.insert("inherits".into(), json!(&**base));
        }
        if let Some(word) = &self.word {
            document.insert("word".into(), json!(word));
        }
        let rules = self.rules.iter();
        let rules = rules.map(|(name, rule)| (name.to_string(), rule.to_json()));
        document.insert("rules".into(), Json::Object(rules.collect()));
        document.insert("extras".into(), rows(&self.extras));
        document.insert("conflicts".into(), json!(self.conflicts));
        let precedences = self.precedences.iter().map(|list| rows(list)).collect();
        document.insert("precedences".into(), precedences);
        document.insert("externals".into(), rows(&self.externals));
        document.insert("inline".into(), json!(self.inline));
        document.insert("supertypes".into(), json!(self.supertypes));
        let reserved = self.reserved.iter();
        let reserved = reserved.map(|(set, words)| (set.to_string(), rows(words)));
        document.insert("reserved".into(), Json::Object(reserved.collect()));
        Json::Object(document)
    }
}

struct Machine {
    /// A `grammar` call is running the functions of its options.
    building: bool,
    scopes: Vec<Scope>,
    modules: Vec<Module>,
    steps: usize,
    depth: usize,
    /// Names that `$` may refer to, once the grammar has declared them.
    declared: Option<std::collections::HashSet<Rc<str>>>,
    /// The objects of the optional chains that are being evaluated.
    held: Vec<Value>,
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
    ("Object", "assign", "Object.assign"),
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
            bail!(Stopped(format!(
                "line {line}: grammar.js evaluates more than {MAX_STEPS} expressions"
            )));
        }
        Ok(())
    }

    /// Count the size of a value that an expression or a call produced.
    fn charge(&mut self, value: &Value) {
        let length = match value {
            Value::Str(text) => text.len(),
            Value::List(list) => list.len(),
            Value::Record(record) => record.members.borrow().len(),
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
            bail!(Stopped(format!(
                "grammar.js calls and expressions nest more than {MAX_DEPTH} levels"
            )));
        }
        self.depth += 1;
        let result = run(self);
        self.depth -= 1;
        result
    }

    /// Name a line, and the file as well unless it is `grammar.js`.
    fn place(&self, line: usize, scope: usize) -> String {
        let module = self.scopes.get(scope).map_or(0, |scope| scope.module);
        let path = self.modules.get(module).and_then(|m| m.path.as_ref());
        match path.filter(|_| module > 0) {
            Some(path) => format!("line {line} of {}", path.display()),
            None => format!("line {line}"),
        }
    }

    /// Run one file and return what `require` gives for it.
    fn load(&mut self, source: &str, path: Option<PathBuf>) -> Result<Value> {
        let module = self.modules.len();
        self.modules.push(Module {
            path,
            ..Module::default()
        });
        // The parser runs on the stack that the pending calls already use, and
        // one of its levels takes about as much as two of theirs.
        // JavaScript reads every line break as one newline, also in a template.
        let source = source.replace("\r\n", "\n").replace('\r', "\n");
        let program = syntax::parse_program(&lexer::tokenize(&source)?, self.depth / 2)?;
        self.scopes.push(Scope {
            module,
            ..Scope::default()
        });
        let scope = self.scopes.len() - 1;
        self.module(module)?.standard = program.iter().any(|statement| {
            matches!(
                statement,
                Statement::Import(_) | Statement::ExportDefault(_) | Statement::Export(..)
            )
        });
        self.run(&program, scope)?;
        for (line, local, name) in std::mem::take(&mut self.module(module)?.exported) {
            let value = self.variable(scope, &local).with_context(|| {
                format!("{}: `{local}` is not declared", self.place(line, scope))
            })?;
            self.export_name(module, name, value).map_err(|error| {
                reworded(&error, format!("{}: {error:#}", self.place(line, scope)))
            })?;
        }
        let exports = Value::Exports(module);
        let result = match self.settle(exports.clone())? {
            record @ Value::Record(_) => record,
            // Constants beside a grammar or a function are still reachable.
            _ if !self.module(module)?.members.is_empty() => exports,
            value => value,
        };
        self.module(module)?.result = Some(result.clone());
        Ok(result)
    }

    fn module(&mut self, index: usize) -> Result<&mut Module> {
        self.modules.get_mut(index).context("missing module")
    }

    /// The value behind `module.exports`. Any other value stays as it is.
    fn settle(&self, value: Value) -> Result<Value> {
        let Value::Exports(module) = value else {
            return Ok(value);
        };
        let module = self.modules.get(module).context("missing module")?;
        match &module.exports {
            None => Value::record(module.members.clone()),
            Some(Value::Record(record)) if !module.members.is_empty() => {
                let mut members = record.members();
                members.extend(module.members.clone());
                Value::record(members)
            }
            Some(value) => Ok(value.clone()),
        }
    }

    fn export(&mut self, module: usize, value: Value) -> Result<()> {
        // `module.exports = require('./other')` also passes on the properties.
        let members = match &value {
            Value::Exports(other) => self.module(*other)?.members.clone(),
            _ => IndexMap::new(),
        };
        let value = self.settle(value)?;
        let module = self.module(module)?;
        if module.exports.replace(value).is_some() {
            bail!("module.exports is assigned twice");
        }
        module.members = members;
        Ok(())
    }

    fn export_name(&mut self, module: usize, name: Rc<str>, value: Value) -> Result<()> {
        let module = self.module(module)?;
        if module.members.contains_key(&name) {
            bail!("`{name}` is exported twice");
        }
        module.members.insert(name, value);
        Ok(())
    }

    fn import(&mut self, import: &Import, scope: usize) -> Result<()> {
        let from = self.scopes.get(scope).map_or(0, |scope| scope.module);
        let source = &import.module;
        let value = self.require(from, &[Value::Str(source.clone())])?;
        let path = modules::resolve(
            source,
            self.module(from)?.path.as_deref().unwrap_or(Path::new("")),
        )?;
        let standard = self
            .modules
            .iter()
            .any(|module| module.standard && module.path.as_ref() == Some(&path));
        // A module that assigns `module.exports` has that as its default.
        let get = |name: &str| match name {
            "default" if !standard => Ok(value.clone()),
            _ => match self.member(&value, name)? {
                Value::Undefined => bail!("module `{source}` does not export `{name}`"),
                value => Ok(value),
            },
        };
        let mut names = Vec::new();
        for (name, local) in &import.names {
            names.push((local, get(name)?));
        }
        if let Some(local) = &import.namespace {
            let mut members = match self.settle(value.clone())? {
                Value::Record(record) => record.members(),
                _ => Members::new(),
            };
            if !standard {
                members.insert("default".into(), value.clone());
            }
            names.push((local, Value::record(members)?));
        }
        for (local, value) in names {
            self.declare(scope, local, value, Kind::Const)?;
        }
        Ok(())
    }

    fn require(&mut self, module: usize, arguments: &[Value]) -> Result<Value> {
        let specifier = match arguments {
            [Value::Str(specifier)] => specifier,
            _ => bail!("`require` needs a string"),
        };
        let from = self.module(module)?.path.clone();
        let from = from.context(
            "`require` needs the location of grammar.js, which evaluate_grammar_js_file receives",
        )?;
        // Each call looks at the file system, also for a loaded module.
        self.steps = self.steps.saturating_add(REQUIRE_STEPS);
        let path = modules::resolve(specifier, &from)?;
        let loaded = |module: &Module| module.path.as_ref() == Some(&path);
        if let Some(index) = self.modules.iter().position(loaded) {
            let module = self.module(index)?;
            return module.result.clone().with_context(|| {
                // Every unfinished module is waiting for the next one.
                let waiting = self.modules.iter().skip(index);
                let waiting = waiting.filter(|module| module.result.is_none());
                let mut chain = String::new();
                for path in waiting.filter_map(|module| module.path.as_ref()) {
                    chain.push_str(&format!("{} -> ", path.display()));
                }
                format!("a module requires itself: {chain}{}", path.display())
            });
        }
        if self.modules.len() >= MAX_MODULES {
            bail!("grammar.js requires more than {MAX_MODULES} modules");
        }
        let source = modules::read(&path)?;
        self.descend(|this| this.load(&source, Some(path.clone())))
            .map_err(|error| {
                // The innermost failure names its line, and the file unless the
                // text could not be parsed at all.
                let text = format!("{error:#}");
                let place = text.split(": ").next().unwrap_or_default();
                if place.starts_with("line ") && place.contains(" of ") {
                    error
                } else {
                    reworded(&error, format!("{}: {text}", path.display()))
                }
            })
    }

    fn scope(&mut self, parent: usize, block: bool) -> usize {
        let module = self.scopes.get(parent).map_or(0, |scope| scope.module);
        self.scopes.push(Scope {
            parent: Some(parent),
            block,
            names: HashMap::new(),
            module,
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
        let module = self.scopes.get(scope)?.module;
        while let Some(current) = self.scopes.get(scope) {
            if let Some(variable) = current.names.get(name) {
                return Some(variable.value.clone());
            }
            match current.parent {
                Some(parent) => scope = parent,
                None => break,
            }
        }
        match name {
            // Node.js does not define these two beside `import` or `export`.
            "module" | "exports" if self.modules.get(module)?.standard => None,
            "module" => Some(Value::Module(module)),
            "exports" => Some(Value::Exports(module)),
            "require" => Some(Value::Require(module)),
            _ => GLOBALS
                .iter()
                .find(|global| **global == name)
                .map(|global| Value::Builtin(global)),
        }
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
        // Imports and function declarations are usable before the line that
        // writes them.
        for statement in statements {
            if let Statement::Import(import) = statement {
                self.import(import, scope).map_err(|error| {
                    // The failure may already name a line of the other file.
                    let text = format!("{error:#}");
                    if text.starts_with("line ") {
                        error
                    } else {
                        let place = self.place(import.line, scope);
                        reworded(&error, format!("{place}: {text}"))
                    }
                })?;
            }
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
            Statement::Function(..) | Statement::Import(_) => {}
            Statement::Export(line, names) => {
                let module = self.scopes.get(scope).map_or(0, |scope| scope.module);
                let names = names.iter().cloned();
                let names = names.map(|(local, name)| (*line, local, name));
                self.module(module)?.exported.extend(names);
            }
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
                let values = match self.eval(iterable, scope)? {
                    // The loop also visits items that its body pushes.
                    Value::List(list) => list,
                    other => {
                        let items = elements(&other).with_context(|| self.place(line, scope))?;
                        match Value::list(items)? {
                            Value::List(list) => list,
                            _ => bail!("expected an array"),
                        }
                    }
                };
                let mut index = 0;
                while let Some(value) = values.get(index) {
                    index += 1;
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
                let place = self.place(line, scope);
                bail!(Stopped(format!(
                    "{place}: grammar.js threw: {message:.256}"
                )));
            }
            Statement::ExportDefault(value) => {
                let exports = self.eval(value, scope)?;
                let module = self.scopes.get(scope).map_or(0, |scope| scope.module);
                let place = self.place(value.line, scope);
                let exports = self.settle(exports)?;
                // `require` of such a module gives an object with this member.
                self.export_name(module, "default".into(), exports)
                    .map_err(|error| reworded(&error, format!("{place}: {error:#}")))?;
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
                if !matches!(value, Value::Record(_) | Value::Exports(_)) {
                    bail!("cannot destructure {} as an object", value.describe());
                }
                for (name, binding) in bindings {
                    let item = self.member(&value, name)?;
                    self.bind_default(binding, item, scope, kind)?;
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
                let place = self.place(expression.line, scope);
                reworded(&error, format!("{place}: {error:#}"))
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
            ExprKind::Ident(name) => {
                let value = self
                    .lookup(scope, name)
                    .with_context(|| format!("`{name}` is not defined"))?;
                if let Value::Exports(module) = value
                    && &**name == "exports"
                    && self.module(module)?.exports.is_some()
                {
                    // It still names the object that nobody can reach now.
                    bail!("`exports` is no longer `module.exports`");
                }
                value
            }
            ExprKind::Array(items) => Value::list(self.items(items, scope)?)?,
            ExprKind::Object(properties) => self.object(properties, scope)?,
            ExprKind::Function(function) => Value::Closure(function.clone(), scope),
            ExprKind::Unary("typeof", operand) => {
                // The one operator that accepts a name without a declaration.
                if let ExprKind::Ident(name) = &operand.kind
                    && self.lookup(scope, name).is_none()
                {
                    return Ok(Value::Str("undefined".into()));
                }
                let value = self.eval(operand, scope)?;
                Value::Str(self.settle(value)?.type_name().into())
            }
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
                self.assignment(operator, target, value, scope)?
            }
            ExprKind::Member(object, name) => {
                let object = self.eval(object, scope)?;
                self.member(&object, name)?
            }
            ExprKind::Index(object, index) => {
                let object = self.eval(object, scope)?;
                let index = self.eval(index, scope)?;
                self.index(&object, &index)?
            }
            ExprKind::Optional(object, rest) => match self.eval(object, scope)? {
                Value::Undefined | Value::Null => Value::Undefined,
                object => {
                    self.held.push(object);
                    let value = self.eval(rest, scope);
                    self.held.pop();
                    value?
                }
            },
            ExprKind::Held => self.held.last().cloned().context("missing object")?,
            ExprKind::Call(callee, arguments) => {
                if let ExprKind::Member(object, name) = &callee.kind {
                    let object = self.eval(object, scope)?;
                    let arguments = self.items(arguments, scope)?;
                    return match &object {
                        Value::List(list) => self.array_method(list, name, arguments),
                        Value::Str(text) => string_method(text, name, &arguments),
                        _ => {
                            let function = self.member(&object, name)?;
                            self.call(&function, arguments).with_context(|| {
                                format!("{}: `{name}`", self.place(callee.line, scope))
                            })
                        }
                    };
                }
                let function = self.eval(callee, scope)?;
                let arguments = self.items(arguments, scope)?;
                self.call(&function, arguments)?
            }
        })
    }

    // The arms of `eval_kind` share one stack frame, so the larger ones are
    // functions of their own.
    fn assignment(
        &mut self,
        operator: &str,
        target: &Expr,
        value: &Expr,
        scope: usize,
    ) -> Result<Value> {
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
                Value::Module(module) if &**name == "exports" => {
                    self.export(module, value.clone())?;
                }
                // Constants exported for dialects, for example
                // `module.exports.PREC = PREC`.
                Value::Exports(module) => {
                    let members = &mut self.module(module)?.members;
                    members.insert(name.clone(), value.clone());
                }
                other => bail!("cannot change a property of {}", other.describe()),
            },
            _ => bail!("unsupported assignment target"),
        }
        Ok(value)
    }

    fn index(&self, object: &Value, index: &Value) -> Result<Value> {
        Ok(match (object, index) {
            (Value::List(list), Value::Number(index)) => {
                let position = (*index >= 0.0 && index.fract() == 0.0)
                    .then_some(*index as usize)
                    .and_then(|index| list.get(index));
                position.unwrap_or(Value::Undefined)
            }
            (Value::Record(_), Value::Str(_) | Value::Number(_)) => {
                self.member(object, &index.text()?)?
            }
            (
                Value::Symbols | Value::Builtin(_) | Value::Exports(_) | Value::Rule(_),
                Value::Str(name),
            ) => self.member(object, name)?,
            _ => bail!(
                "cannot index {} with {}",
                object.describe(),
                index.describe()
            ),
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
                Property::Spread(value) => match self
                    .eval(value, scope)
                    .and_then(|value| self.settle(value))?
                {
                    Value::Record(record) => members.extend(record.members()),
                    Value::Rule(node) => members.extend(node.members()?),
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
                symbol(name)?
            }
            Value::Record(record) => record.get(name).unwrap_or(Value::Undefined),
            Value::List(list) if name == "length" => Value::Number(list.len() as f64),
            Value::Str(text) if name == "length" => {
                Value::Number(text.encode_utf16().count() as f64)
            }
            Value::Regex { source, .. } if name == "source" => Value::Str(source.clone()),
            Value::Regex { flags, .. } if name == "flags" => Value::Str(flags.clone()),
            Value::Rule(node) => node.member(name)?,
            Value::Module(module) if name == "exports" => Value::Exports(*module),
            Value::Exports(module) => {
                let module = self.modules.get(*module).context("missing module")?;
                match (module.members.get(name), &module.exports) {
                    (Some(value), _) => value.clone(),
                    (None, None) => Value::Undefined,
                    (None, Some(value)) => self.member(value, name)?,
                }
            }
            // An exported function or grammar may lack a helper that a
            // dialect of another version expects.
            Value::Grammar(_) => bail!("the grammar module does not export `{name}`"),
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
            Value::Require(module) => self.require(*module, &arguments),
            Value::Exports(_) => {
                let function = self.settle(function.clone())?;
                self.call(&function, arguments)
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
        if name == "push" {
            return Ok(Value::Number(list.push(arguments)? as f64));
        }
        let items = &list.items();
        let first = arguments.first();
        match name {
            "concat" => {
                // One array can be an argument many times. Add up the lengths
                // before copying anything.
                let length = arguments.iter().fold(items.len(), |length, argument| {
                    length.saturating_add(match argument {
                        Value::List(more) => more.len(),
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
                        Value::List(more) => joined.extend(more.items()),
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
                        "map" => results.push(result),
                        // Copy the items now. The callback may still add to an
                        // array that it returns.
                        "flatMap" => {
                            flatten_into(&mut results, &result);
                            if results.len() > MAX_LENGTH {
                                break;
                            }
                        }
                        "filter" if result.truthy() => results.push(item.clone()),
                        "some" if result.truthy() => return Ok(Value::Bool(true)),
                        "every" if !result.truthy() => return Ok(Value::Bool(false)),
                        _ => {}
                    }
                }
                match name {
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
        // The first argument of `Object.assign` is changed, not read.
        let target = usize::from(name == "Object.assign");
        for argument in arguments.iter_mut().skip(target) {
            if let Value::Exports(_) = argument {
                *argument = self.settle(argument.clone())?;
            }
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
                    let dynamic = name == "prec.dynamic";
                    let level = level(argument(0), dynamic)
                        .with_context(|| format!("invalid level in `{name}`"))?;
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
                    Value::Str(text) => (regex_source(text).into(), "".into()),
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
                let members = record.members.borrow();
                let entries = members.iter().map(|(key, value)| {
                    let key = Value::Str(key.clone());
                    match name {
                        "Object.keys" => Ok(key),
                        "Object.values" => Ok(value.clone()),
                        _ => Value::list(vec![key, value.clone()]),
                    }
                });
                Value::list(entries.collect::<Result<_>>()?)
            }
            "Object.assign" => {
                let target = argument(0);
                for source in arguments.iter().skip(1) {
                    let members = match source {
                        Value::Record(record) => record.members(),
                        Value::Undefined | Value::Null => continue,
                        other => bail!("cannot assign the members of {}", other.describe()),
                    };
                    // Each source is copied and sorted, however little the
                    // target grows.
                    self.steps = self.steps.saturating_add(members.len());
                    match target {
                        Value::Record(record) => record.assign(members)?,
                        // `settle` sorts these when something reads them.
                        Value::Exports(module) => {
                            let exports = &mut self.module(*module)?.members;
                            if exports.len().saturating_add(members.len()) > MAX_LENGTH {
                                bail!("an object has more than {MAX_LENGTH} members");
                            }
                            exports.extend(members);
                        }
                        other => bail!("cannot change the properties of {}", other.describe()),
                    }
                }
                Ok(target.clone())
            }
            "Object.fromEntries" => {
                let mut result = IndexMap::new();
                for entry in elements(argument(0))? {
                    let Value::List(pair) = &entry else {
                        bail!("an entry must be an array, not {}", entry.describe());
                    };
                    let key = pair.get(0).context("an entry needs a key")?.text()?;
                    let value = pair.get(1).unwrap_or(Value::Undefined);
                    result.insert(key, value);
                }
                Value::record(result)
            }
            "grammar" => {
                at_most(2)?;
                match argument(1) {
                    Value::Undefined => self.grammar(argument(0), None),
                    options => match argument(0) {
                        Value::Grammar(base) => self.grammar(options, Some(base)),
                        other => bail!(
                            "`grammar(base, ...)` extends {}, but needs the result of `grammar`",
                            other.describe()
                        ),
                    },
                }
            }
            _ => bail!("`{name}` cannot be called"),
        }
    }

    /// Evaluate one role such as `extras`, which upstream writes as a
    /// function of the rule table and of the list that the base grammar has.
    fn role(
        &mut self,
        options: &Members,
        name: &str,
        previous: impl FnOnce() -> Result<Value>,
    ) -> Result<Option<Vec<Value>>> {
        let Some(role) = options.get(name) else {
            return Ok(None);
        };
        previous()
            .and_then(|previous| self.table_function(role, previous))
            .and_then(|value| elements(&value))
            .with_context(|| format!("invalid `{name}`"))
            .map(Some)
    }

    fn table_function(&mut self, function: &Value, previous: Value) -> Result<Value> {
        if !matches!(function, Value::Closure(..)) {
            bail!("expected a function of `$`, not {}", function.describe());
        }
        self.call(function, vec![Value::Symbols, previous])
    }

    /// Build a grammar as `grammar` in Tree-sitter's `dsl.js` does. A role that
    /// the options omit is the base's. The order of the calls is observable,
    /// because the functions may push to a shared array.
    fn grammar(&mut self, options: &Value, base: Option<&Grammar>) -> Result<Value> {
        let Value::Record(options) = options else {
            bail!("`grammar` needs an object, not {}", options.describe());
        };
        let options = options.members();
        for name in options.keys() {
            if !GRAMMAR_MEMBERS.contains(&&**name) {
                bail!("unknown grammar member `{name}`");
            }
        }
        let name = match options.get("name") {
            Some(Value::Str(name)) if !name.is_empty() => name.clone(),
            _ => bail!("a grammar needs a nonempty string `name`"),
        };
        let Some(Value::Record(rules)) = options.get("rules") else {
            bail!("a grammar needs a `rules` object");
        };
        let rules = rules.members();
        let root;
        let inherits = base.map(|base| base.name.clone());
        let base = match base {
            Some(base) => base,
            None => {
                root = Grammar {
                    extras: rule_rows(vec![Value::Regex {
                        source: r"\s".into(),
                        flags: "".into(),
                    }])?,
                    ..Grammar::default()
                };
                &root
            }
        };

        // A nested call would replace the names that `$` accepts here.
        if std::mem::replace(&mut self.building, true) {
            bail!("`grammar` cannot be called by a rule of another grammar");
        }
        self.declared = None;
        let externals = match self.role(&options, "externals", || Value::rules(&base.externals))? {
            Some(externals) => rule_rows(externals).context("invalid `externals`")?,
            None => base.externals.clone(),
        };
        let external_names = externals.iter().filter_map(|node| node.symbol_name());
        let rule_names = rules.keys().chain(base.rules.keys()).cloned();
        self.declared = Some(rule_names.chain(external_names.cloned()).collect());

        let mut bodies = base.rules.clone();
        for (rule_name, body) in &rules {
            // A rule that the base lacks receives `undefined`, as upstream.
            let previous = base.rules.get(rule_name).cloned();
            let previous = previous.map_or(Value::Undefined, Value::Rule);
            let body = self
                .table_function(body, previous)
                .and_then(|value| rule(&value))
                .with_context(|| format!("Failed to evaluate rule '{rule_name}'"))?;
            bodies.insert(rule_name.clone(), body);
        }

        let mut reserved = base.reserved.clone();
        match options.get("reserved") {
            None => {}
            Some(Value::Record(sets)) => {
                for (set, words) in &sets.members() {
                    let previous = base.reserved.get(set);
                    let words = previous
                        .map_or(Ok(Value::Undefined), |words| Value::rules(words))
                        .and_then(|previous| self.table_function(words, previous))
                        .and_then(|value| elements(&value))
                        .and_then(rule_rows)
                        .with_context(|| format!("invalid `reserved.{set}`"))?;
                    reserved.insert(set.clone(), words);
                }
            }
            Some(other) => bail!("`reserved` must be an object, not {}", other.describe()),
        }

        let extras = match self.role(&options, "extras", || Value::rules(&base.extras))? {
            Some(extras) => rule_rows(extras).context("invalid `extras`")?,
            None => base.extras.clone(),
        };

        let word = match options.get("word") {
            Some(word) => {
                let word = self
                    .table_function(word, Value::Undefined)
                    .and_then(|word| rule(&word))
                    .context("invalid `word`")?;
                let word = word.symbol_name().context("`word` must be `$.name`")?;
                Some(word.to_string())
            }
            None => base.word.clone(),
        };

        let previous = || {
            let groups = base.conflicts.iter().map(|group| Value::names(group));
            Value::list(groups.collect::<Result<_>>()?)
        };
        let conflicts = match self.role(&options, "conflicts", previous)? {
            Some(groups) => {
                let group = |group| elements(group).and_then(|group| names(&group, "conflicts"));
                groups.iter().map(group).collect::<Result<_>>()?
            }
            None => base.conflicts.clone(),
        };

        let inline = match self.role(&options, "inline", || Value::names(&base.inline))? {
            Some(mut inline) => {
                // Upstream warns about a name without a rule and goes on.
                inline.retain(|value| !matches!(value, Value::Undeclared(_)));
                let unique: IndexSet<_> = names(&inline, "inline")?.into_iter().collect();
                unique.into_iter().collect()
            }
            None => base.inline.clone(),
        };
        let previous = || Value::names(&base.supertypes);
        let supertypes = match self.role(&options, "supertypes", previous)? {
            Some(supertypes) => names(&supertypes, "supertypes")?,
            None => base.supertypes.clone(),
        };

        let previous = || {
            let lists = base.precedences.iter().map(|list| Value::rules(list));
            Value::list(lists.collect::<Result<_>>()?)
        };
        let precedences = match self.role(&options, "precedences", previous)? {
            Some(lists) => {
                let list = |list| elements(list).and_then(rule_rows);
                let lists: Vec<_> = lists
                    .iter()
                    .map(list)
                    .collect::<Result<_>>()
                    .context("invalid `precedences`")?;
                let named = |node: &Rc<Node>| node.symbol_name().is_some() || node.kind == "STRING";
                if !lists.iter().flatten().all(named) {
                    bail!("`precedences` lists may contain only names and `$.name` symbols");
                }
                lists
            }
            None => base.precedences.clone(),
        };
        self.building = false;
        self.declared = None;

        let grammar = Grammar {
            name,
            inherits,
            word,
            rules: bodies,
            extras,
            conflicts,
            precedences,
            externals,
            inline,
            supertypes,
            reserved,
        };
        grammar.charge()?;
        Ok(Value::Grammar(Rc::new(grammar)))
    }
}

fn names(values: &[Value], role: &str) -> Result<Vec<String>> {
    let name = |(index, value): (usize, &Value)| {
        let node = rule(value).with_context(|| format!("invalid {role}[{index}]"))?;
        let name = node.symbol_name();
        name.map(|name| name.to_string())
            .with_context(|| format!("{role}[{index}] must name a rule ($.rule)"))
    };
    values.iter().enumerate().map(name).collect()
}

fn symbol(name: &str) -> Result<Value> {
    Node::rule(
        "SYMBOL",
        vec![("name", Attribute::Text(name.into()))],
        Children::None,
    )
}

/// The `source` of a regular expression built from text. JavaScript escapes
/// what a literal could not contain, and `grammar.json` has the escaped form.
fn regex_source(text: &str) -> String {
    if text.is_empty() {
        return "(?:)".into();
    }
    let mut source = String::with_capacity(text.len());
    let mut class = false;
    let mut escaped = false;
    for ch in text.chars() {
        let line_break = match ch {
            '\n' => "n",
            '\r' => "r",
            '\u{2028}' => "u2028",
            '\u{2029}' => "u2029",
            _ => "",
        };
        if !escaped && (!line_break.is_empty() || (ch == '/' && !class)) {
            source.push('\\');
        }
        if line_break.is_empty() {
            source.push(ch);
        } else {
            source.push_str(line_break);
        }
        match ch {
            _ if escaped => {}
            '[' => class = true,
            ']' => class = false,
            _ => {}
        }
        escaped = ch == '\\' && !escaped;
    }
    source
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
        Value::Record(record) => Node::from_record(record)?,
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
        Value::List(list) => Ok(list.items()),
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
        flatten_into(&mut flat, item);
        if flat.len() > MAX_LENGTH {
            break;
        }
    }
    Value::list(flat)
}

fn flatten_into(flat: &mut Vec<Value>, item: &Value) {
    match item {
        Value::List(inner) => flat.extend(inner.items()),
        single => flat.push(single.clone()),
    }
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
