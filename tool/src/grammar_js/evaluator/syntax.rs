//! Syntax tree and parser for the evaluated JavaScript subset.

use super::lexer::{Token, TokenKind};
use anyhow::{Result, bail};
use std::rc::Rc;

/// Bound recursion in the parser and in every walk over its trees.
pub(super) const MAX_SYNTAX_DEPTH: usize = 96;

#[derive(Debug)]
pub(super) struct Expr {
    pub(super) line: usize,
    pub(super) kind: ExprKind,
}

#[derive(Debug)]
pub(super) enum ExprKind {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    Str(Rc<str>),
    Regex {
        source: Rc<str>,
        flags: Rc<str>,
    },
    Template {
        chunks: Vec<Rc<str>>,
        substitutions: Vec<Expr>,
    },
    Ident(Rc<str>),
    Array(Vec<Item>),
    Object(Vec<Property>),
    Function(Rc<Function>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    Assign(&'static str, Box<Expr>, Box<Expr>),
    Member(Box<Expr>, Rc<str>),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Item>),
    /// `object?.rest`. The rest of the chain starts from `Held`, which stands
    /// for the object. It is skipped if the object is null or undefined.
    Optional(Box<Expr>, Box<Expr>),
    Held,
}

/// One array element, call argument or object spread.
#[derive(Debug)]
pub(super) struct Item {
    pub(super) spread: bool,
    pub(super) value: Expr,
}

#[derive(Debug)]
pub(super) enum Property {
    Named(Rc<str>, Expr),
    Computed(Expr, Expr),
    Spread(Expr),
}

#[derive(Debug)]
pub(super) enum Pattern {
    Name(Rc<str>),
    Array(Vec<Option<Binding>>, Option<Box<Pattern>>),
    Object(Vec<(Rc<str>, Binding)>),
}

#[derive(Debug)]
pub(super) struct Binding {
    pub(super) pattern: Pattern,
    pub(super) default: Option<Expr>,
}

#[derive(Debug)]
pub(super) struct Function {
    pub(super) parameters: Vec<Binding>,
    pub(super) rest: Option<Pattern>,
    pub(super) body: Body,
}

#[derive(Debug)]
pub(super) enum Body {
    Expression(Expr),
    Block(Vec<Statement>),
}

/// How a declaration binds its names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Const,
    Let,
    /// Shared by the whole function, and may be repeated.
    Var,
}

impl Kind {
    fn of(word: &str) -> Option<Self> {
        match word {
            "const" => Some(Self::Const),
            "let" => Some(Self::Let),
            "var" => Some(Self::Var),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(super) enum Statement {
    Declare {
        kind: Kind,
        bindings: Vec<Binding>,
    },
    Function(Rc<str>, Rc<Function>),
    Expression(Expr),
    Return(Option<Expr>),
    If(Expr, Box<Statement>, Option<Box<Statement>>),
    ForOf {
        kind: Kind,
        pattern: Pattern,
        iterable: Expr,
        body: Box<Statement>,
    },
    Throw(Expr),
    Import(Import),
    ExportDefault(Expr),
    /// The local name and the exported name of each variable.
    Export(usize, Vec<(Rc<str>, Rc<str>)>),
    Block(Vec<Statement>),
}

/// `import default, * as namespace from 'module'`, or with a list of names in
/// place of the namespace.
#[derive(Debug)]
pub(super) struct Import {
    pub(super) line: usize,
    pub(super) module: Rc<str>,
    pub(super) namespace: Option<Rc<str>>,
    /// The exported name and the local name of each variable.
    pub(super) names: Vec<(Rc<str>, Rc<str>)>,
}

/// Parse a file, counting levels of nesting from `depth`.
pub(super) fn parse_program(tokens: &[Token], depth: usize) -> Result<Vec<Statement>> {
    let mut parser = Parser {
        tokens,
        position: 0,
        depth,
        top: depth + 1,
    };
    let mut program = Vec::new();
    while !matches!(parser.kind(), TokenKind::End) {
        parser.statement(&mut program)?;
    }
    Ok(program)
}

struct Parser<'a> {
    tokens: &'a [Token],
    position: usize,
    depth: usize,
    /// Depth of the statements that no block contains.
    top: usize,
}

const END: Token = Token {
    kind: TokenKind::End,
    line: 0,
    after_newline: false,
};

// Words that would otherwise parse as an ordinary name and change meaning.
const UNSUPPORTED_WORDS: &[&str] = &[
    "async",
    "await",
    "class",
    "delete",
    "do",
    "import",
    "export",
    "in",
    "instanceof",
    "super",
    "switch",
    "this",
    "try",
    "typeof",
    "void",
    "while",
    "with",
    "yield",
    "break",
    "continue",
];

const KEYWORDS: &[&str] = &[
    "const", "else", "for", "function", "if", "let", "new", "return", "throw", "var",
];

/// Whether a variable can have this name.
fn is_name(word: &str) -> bool {
    !KEYWORDS.contains(&word) && !UNSUPPORTED_WORDS.contains(&word)
}

/// Lower rows bind more loosely.
const BINARY: &[&[&str]] = &[
    &["??", "||"],
    &["&&"],
    &["==", "!=", "===", "!=="],
    &["<", ">", "<=", ">="],
    &["+", "-"],
    &["*", "/", "%"],
];

impl<'a> Parser<'a> {
    fn token(&self) -> &'a Token {
        self.tokens.get(self.position).unwrap_or(&END)
    }

    fn kind(&self) -> &'a TokenKind {
        &self.token().kind
    }

    fn line(&self) -> usize {
        self.token().line
    }

    fn is(&self, punct: &str) -> bool {
        matches!(self.kind(), TokenKind::Punct(p) if *p == punct)
    }

    fn is_word(&self, word: &str) -> bool {
        matches!(self.kind(), TokenKind::Ident(name) if &**name == word)
    }

    fn eat(&mut self, punct: &str) -> bool {
        let found = self.is(punct);
        self.position += usize::from(found);
        found
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(word);
        self.position += usize::from(found);
        found
    }

    fn require(&mut self, punct: &str) -> Result<()> {
        if !self.eat(punct) {
            bail!(
                "line {}: expected `{punct}`, found {}",
                self.line(),
                self.describe()
            );
        }
        Ok(())
    }

    fn describe(&self) -> String {
        match self.kind() {
            TokenKind::Ident(name) => format!("`{name:.48}`"),
            TokenKind::Punct(punct) => format!("`{punct}`"),
            TokenKind::Number(value) => format!("`{value}`"),
            TokenKind::Str(value) => format!("string {:.48}", format!("{value:?}")),
            TokenKind::Regex { .. } => "a regular expression".into(),
            TokenKind::Template { .. } => "a template literal".into(),
            TokenKind::End => "the end of the file".into(),
        }
    }

    fn descend<T>(&mut self, parse: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth >= MAX_SYNTAX_DEPTH {
            bail!(
                "line {}: grammar.js nests more than {MAX_SYNTAX_DEPTH} levels",
                self.line()
            );
        }
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    fn end_statement(&mut self) -> Result<()> {
        if self.eat(";") || self.is("}") || matches!(self.kind(), TokenKind::End) {
            return Ok(());
        }
        if self.token().after_newline {
            return Ok(());
        }
        bail!(
            "line {}: expected `;`, found {}",
            self.line(),
            self.describe()
        )
    }

    fn block(&mut self) -> Result<Vec<Statement>> {
        self.require("{")?;
        let mut statements = Vec::new();
        while !self.eat("}") {
            if matches!(self.kind(), TokenKind::End) {
                bail!("expected `}}` before the end of the file");
            }
            self.statement(&mut statements)?;
        }
        Ok(statements)
    }

    fn nested_statement(&mut self) -> Result<Statement> {
        let mut statements = Vec::new();
        self.statement(&mut statements)?;
        Ok(Statement::Block(statements))
    }

    fn statement(&mut self, out: &mut Vec<Statement>) -> Result<()> {
        self.descend(|this| this.statement_inner(out))
    }

    fn statement_inner(&mut self, out: &mut Vec<Statement>) -> Result<()> {
        if self.eat(";") {
            return Ok(());
        }
        if self.is("{") {
            out.push(Statement::Block(self.block()?));
            return Ok(());
        }
        let line = self.line();
        let TokenKind::Ident(word) = self.kind() else {
            out.push(Statement::Expression(self.expression()?));
            return self.end_statement();
        };
        match &**word {
            "const" | "let" | "var" => {
                self.position += 1;
                let kind = Kind::of(word).unwrap_or(Kind::Let);
                let mut bindings = Vec::new();
                loop {
                    let binding = self.binding()?;
                    if kind == Kind::Const && binding.default.is_none() {
                        bail!("line {line}: a const declaration needs a value");
                    }
                    bindings.push(binding);
                    if !self.eat(",") {
                        break;
                    }
                }
                out.push(Statement::Declare { kind, bindings });
                self.end_statement()
            }
            "function" => {
                self.position += 1;
                let name = self.name()?;
                let function = self.function()?;
                out.push(Statement::Function(name, function));
                Ok(())
            }
            "return" => {
                self.position += 1;
                let empty = self.is(";")
                    || self.is("}")
                    || self.token().after_newline
                    || matches!(self.kind(), TokenKind::End);
                let value = if empty {
                    None
                } else {
                    Some(self.expression()?)
                };
                out.push(Statement::Return(value));
                self.end_statement()
            }
            "throw" => {
                self.position += 1;
                out.push(Statement::Throw(self.expression()?));
                self.end_statement()
            }
            "if" => {
                self.position += 1;
                self.require("(")?;
                let condition = self.expression()?;
                self.require(")")?;
                let consequence = Box::new(self.nested_statement()?);
                let alternative = if self.eat_word("else") {
                    Some(Box::new(self.nested_statement()?))
                } else {
                    None
                };
                out.push(Statement::If(condition, consequence, alternative));
                Ok(())
            }
            "for" => {
                self.position += 1;
                self.require("(")?;
                let kind = match self.kind() {
                    TokenKind::Ident(word) => Kind::of(word),
                    _ => None,
                };
                let Some(kind) = kind else {
                    bail!("line {line}: only `for (const item of list)` loops are supported");
                };
                self.position += 1;
                let pattern = self.pattern()?;
                if !self.eat_word("of") {
                    bail!("line {line}: only `for (const item of list)` loops are supported");
                }
                let iterable = self.expression()?;
                self.require(")")?;
                let body = Box::new(self.nested_statement()?);
                out.push(Statement::ForOf {
                    kind,
                    pattern,
                    iterable,
                    body,
                });
                Ok(())
            }
            "export" if self.depth == self.top => {
                self.position += 1;
                self.export(line, out)
            }
            "import" if self.depth == self.top => {
                self.position += 1;
                let import = self.import(line)?;
                out.push(Statement::Import(import));
                self.end_statement()
            }
            _ => {
                out.push(Statement::Expression(self.expression()?));
                self.end_statement()
            }
        }
    }

    /// Parse what follows `export`.
    fn export(&mut self, line: usize, out: &mut Vec<Statement>) -> Result<()> {
        if self.eat_word("default") {
            if self.is_word("function")
                && let Some(TokenKind::Ident(name)) =
                    self.tokens.get(self.position + 1).map(|token| &token.kind)
            {
                self.statement(out)?;
                out.push(Statement::Export(
                    line,
                    vec![(name.clone(), "default".into())],
                ));
                return Ok(());
            }
            out.push(Statement::ExportDefault(self.expression()?));
            return self.end_statement();
        }
        if self.eat("{") {
            let names = self.module_names()?;
            if self.is_word("from") {
                bail!("line {line}: `export ... from` is not supported");
            }
            out.push(Statement::Export(line, names));
            return self.end_statement();
        }
        let declares = ["const", "let", "var", "function"];
        if !declares.iter().any(|word| self.is_word(word)) {
            bail!(
                "line {line}: expected `default`, a declaration or a list of names after `export`, found {}",
                self.describe()
            );
        }
        self.statement(out)?;
        let mut names = Vec::new();
        match out.last() {
            Some(Statement::Function(name, _)) => names.push((name.clone(), name.clone())),
            Some(Statement::Declare { bindings, .. }) => {
                for binding in bindings {
                    let Pattern::Name(name) = &binding.pattern else {
                        bail!("line {line}: only plain names can be exported");
                    };
                    names.push((name.clone(), name.clone()));
                }
            }
            _ => {}
        }
        out.push(Statement::Export(line, names));
        Ok(())
    }

    /// Parse what follows `import`.
    fn import(&mut self, line: usize) -> Result<Import> {
        let mut names = Vec::new();
        let mut namespace = None;
        if !matches!(self.kind(), TokenKind::Str(_)) {
            let mut more = true;
            if !self.is("*") && !self.is("{") {
                names.push(("default".into(), self.name()?));
                more = self.eat(",");
            }
            if more && self.eat("*") {
                if !self.eat_word("as") {
                    bail!("line {line}: expected `as`, found {}", self.describe());
                }
                namespace = Some(self.name()?);
            } else if more {
                self.require("{")?;
                names.extend(self.module_names()?);
            }
            if !self.eat_word("from") {
                bail!("line {line}: expected `from`, found {}", self.describe());
            }
        }
        let locals = names.iter().map(|(_, local)| local).chain(&namespace);
        for local in locals {
            if !is_name(local) || &**local == "default" {
                bail!("line {line}: expected a name, found `{local}`");
            }
        }
        let TokenKind::Str(module) = self.kind() else {
            bail!(
                "line {line}: `import` needs a string, found {}",
                self.describe()
            );
        };
        self.position += 1;
        Ok(Import {
            line,
            module: module.clone(),
            namespace,
            names,
        })
    }

    /// Parse `a, b as c }`. A name without `as` stands for both sides.
    fn module_names(&mut self) -> Result<Vec<(Rc<str>, Rc<str>)>> {
        let mut names = Vec::new();
        while !self.eat("}") {
            let first = self.module_name()?;
            let second = if self.eat_word("as") {
                self.module_name()?
            } else {
                first.clone()
            };
            names.push((first, second));
            if !self.eat(",") {
                self.require("}")?;
                break;
            }
        }
        Ok(names)
    }

    /// Unlike a variable, an exported name can be a word such as `default`.
    fn module_name(&mut self) -> Result<Rc<str>> {
        let TokenKind::Ident(name) = self.kind() else {
            bail!(
                "line {}: expected a name, found {}",
                self.line(),
                self.describe()
            );
        };
        self.position += 1;
        Ok(name.clone())
    }

    fn name(&mut self) -> Result<Rc<str>> {
        if let TokenKind::Ident(name) = self.kind()
            && is_name(name)
        {
            self.position += 1;
            return Ok(name.clone());
        }
        bail!(
            "line {}: expected a name, found {}",
            self.line(),
            self.describe()
        )
    }

    fn binding(&mut self) -> Result<Binding> {
        let pattern = self.pattern()?;
        let default = if self.eat("=") {
            Some(self.expression()?)
        } else {
            None
        };
        Ok(Binding { pattern, default })
    }

    fn pattern(&mut self) -> Result<Pattern> {
        self.descend(|this| {
            if this.eat("[") {
                let mut items = Vec::new();
                let mut rest = None;
                while !this.eat("]") {
                    if this.eat(",") {
                        items.push(None);
                        continue;
                    }
                    if this.eat("...") {
                        rest = Some(Box::new(this.pattern()?));
                        this.require("]")?;
                        break;
                    }
                    items.push(Some(this.binding()?));
                    if !this.eat(",") {
                        this.require("]")?;
                        break;
                    }
                }
                return Ok(Pattern::Array(items, rest));
            }
            if this.eat("{") {
                let mut members = Vec::new();
                while !this.eat("}") {
                    let key = this.name()?;
                    let binding = if this.eat(":") {
                        this.binding()?
                    } else {
                        let default = if this.eat("=") {
                            Some(this.expression()?)
                        } else {
                            None
                        };
                        Binding {
                            pattern: Pattern::Name(key.clone()),
                            default,
                        }
                    };
                    members.push((key, binding));
                    if !this.eat(",") {
                        this.require("}")?;
                        break;
                    }
                }
                return Ok(Pattern::Object(members));
            }
            Ok(Pattern::Name(this.name()?))
        })
    }

    fn parameters(&mut self) -> Result<(Vec<Binding>, Option<Pattern>)> {
        self.require("(")?;
        let mut parameters = Vec::new();
        while !self.eat(")") {
            if self.eat("...") {
                let rest = self.pattern()?;
                self.require(")")?;
                return Ok((parameters, Some(rest)));
            }
            parameters.push(self.binding()?);
            if !self.eat(",") {
                self.require(")")?;
                break;
            }
        }
        Ok((parameters, None))
    }

    fn function(&mut self) -> Result<Rc<Function>> {
        let (parameters, rest) = self.parameters()?;
        let body = Body::Block(self.descend(Self::block)?);
        Ok(Rc::new(Function {
            parameters,
            rest,
            body,
        }))
    }

    fn arrow_body(&mut self) -> Result<Body> {
        if self.token().after_newline {
            bail!("line {}: a line break cannot come before `=>`", self.line());
        }
        self.require("=>")?;
        self.descend(|this| {
            if this.is("{") {
                Ok(Body::Block(this.block()?))
            } else {
                Ok(Body::Expression(this.expression()?))
            }
        })
    }

    /// Whether the parenthesis at the cursor encloses arrow parameters.
    fn arrow_ahead(&self) -> bool {
        let mut depth = 0usize;
        for (index, token) in self.tokens.iter().enumerate().skip(self.position) {
            match &token.kind {
                TokenKind::Punct("(" | "[" | "{") => depth += 1,
                TokenKind::Punct(")" | "]" | "}") => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return self
                            .tokens
                            .get(index + 1)
                            .is_some_and(|next| next.kind == TokenKind::Punct("=>"));
                    }
                }
                TokenKind::End => return false,
                _ => {}
            }
        }
        false
    }

    fn expression(&mut self) -> Result<Expr> {
        self.descend(Self::assignment)
    }

    fn assignment(&mut self) -> Result<Expr> {
        let line = self.line();
        let arrow = |parameters, rest, body| Expr {
            line,
            kind: ExprKind::Function(Rc::new(Function {
                parameters,
                rest,
                body,
            })),
        };
        if self.is("(") && self.arrow_ahead() {
            let (parameters, rest) = self.parameters()?;
            return Ok(arrow(parameters, rest, self.arrow_body()?));
        }
        if matches!(self.kind(), TokenKind::Ident(_))
            && self
                .tokens
                .get(self.position + 1)
                .is_some_and(|next| next.kind == TokenKind::Punct("=>"))
        {
            let parameter = Binding {
                pattern: Pattern::Name(self.name()?),
                default: None,
            };
            return Ok(arrow(vec![parameter], None, self.arrow_body()?));
        }
        let target = self.conditional()?;
        for operator in ["=", "+=", "-="] {
            if self.eat(operator) {
                if !matches!(target.kind, ExprKind::Ident(_) | ExprKind::Member(..)) {
                    bail!("line {line}: unsupported assignment target");
                }
                let value = self.expression()?;
                return Ok(Expr {
                    line,
                    kind: ExprKind::Assign(operator, Box::new(target), Box::new(value)),
                });
            }
        }
        Ok(target)
    }

    fn conditional(&mut self) -> Result<Expr> {
        let line = self.line();
        let condition = self.binary(0)?;
        if !self.eat("?") {
            return Ok(condition);
        }
        let consequence = self.expression()?;
        self.require(":")?;
        let alternative = self.expression()?;
        Ok(Expr {
            line,
            kind: ExprKind::Conditional(
                Box::new(condition),
                Box::new(consequence),
                Box::new(alternative),
            ),
        })
    }

    fn binary(&mut self, level: usize) -> Result<Expr> {
        let Some(operators) = BINARY.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        let mut links = 0usize;
        while let TokenKind::Punct(operator) = self.kind()
            && operators.contains(operator)
        {
            let line = self.line();
            // A chain nests to the left, so its length is also its depth.
            links += 1;
            if self.depth + links >= MAX_SYNTAX_DEPTH {
                bail!("line {line}: an operator chain is longer than {links} terms");
            }
            self.position += 1;
            let right = self.binary(level + 1)?;
            left = Expr {
                line,
                kind: ExprKind::Binary(operator, Box::new(left), Box::new(right)),
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr> {
        let line = self.line();
        for operator in ["!", "-", "+", "typeof"] {
            if self.eat(operator) || (operator == "typeof" && self.eat_word(operator)) {
                let operand = self.descend(Self::unary)?;
                return Ok(Expr {
                    line,
                    kind: ExprKind::Unary(operator, Box::new(operand)),
                });
            }
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr> {
        let line = self.line();
        // `new RegExp(...)` and `RegExp(...)` build the same value.
        if self.eat_word("new") && !self.is_word("RegExp") && !self.is_word("Error") {
            bail!("line {line}: only `new RegExp(...)` and `new Error(...)` are supported");
        }
        let mut value = self.primary()?;
        // The lexer reads the literal after these words without its escapes.
        if matches!(&value.kind, ExprKind::Ident(name) if &**name == "String")
            && self.is(".")
            && let [_, tag, literal, ..] = self.tokens.get(self.position..).unwrap_or_default()
            && matches!(&tag.kind, TokenKind::Ident(name) if &**name == "raw")
            && matches!(literal.kind, TokenKind::Template { .. })
        {
            self.position += 2;
            value = self.primary()?;
        }
        self.chain(value, 0)
    }

    /// Parse the members, indexes and calls that follow `value`, which is
    /// itself the end of a chain with this many links.
    fn chain(&mut self, mut value: Expr, mut links: usize) -> Result<Expr> {
        loop {
            let line = self.line();
            let (tested, value_or_held) = if self.eat("?.") {
                let kind = ExprKind::Held;
                (Some(value), Expr { line, kind })
            } else {
                (None, value)
            };
            let named = match tested {
                Some(_) => !self.is("[") && !self.is("("),
                None => self.eat("."),
            };
            let object = Box::new(value_or_held);
            let kind = if named {
                let TokenKind::Ident(name) = self.kind() else {
                    bail!(
                        "line {line}: expected a property name, found {}",
                        self.describe()
                    );
                };
                self.position += 1;
                ExprKind::Member(object, name.clone())
            } else if self.eat("[") {
                let index = self.expression()?;
                self.require("]")?;
                ExprKind::Index(object, Box::new(index))
            } else if self.eat("(") {
                ExprKind::Call(object, self.items(")")?)
            } else {
                return Ok(*object);
            };
            links += 1;
            if self.depth + links >= MAX_SYNTAX_DEPTH {
                bail!("line {line}: a member or call chain is too long");
            }
            value = Expr { line, kind };
            if let Some(tested) = tested {
                let rest = self.chain(value, links)?;
                let kind = ExprKind::Optional(Box::new(tested), Box::new(rest));
                return Ok(Expr { line, kind });
            }
        }
    }

    fn items(&mut self, close: &str) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        while !self.eat(close) {
            if self.is(",") {
                bail!("line {}: missing value before `,`", self.line());
            }
            let spread = self.eat("...");
            let value = self.expression()?;
            items.push(Item { spread, value });
            if !self.eat(",") {
                self.require(close)?;
                break;
            }
        }
        Ok(items)
    }

    fn primary(&mut self) -> Result<Expr> {
        let line = self.line();
        let kind = match self.kind() {
            TokenKind::Number(value) => ExprKind::Number(*value),
            TokenKind::Str(value) => ExprKind::Str(value.clone()),
            TokenKind::Regex { source, flags } => ExprKind::Regex {
                source: source.clone(),
                flags: flags.clone(),
            },
            TokenKind::Template {
                chunks,
                substitutions,
            } => {
                let mut values = Vec::new();
                for tokens in substitutions {
                    let mut parser = Parser {
                        tokens,
                        position: 0,
                        depth: self.depth,
                        top: self.top,
                    };
                    values.push(parser.expression()?);
                    if !matches!(parser.kind(), TokenKind::End) {
                        bail!(
                            "line {}: unexpected {} in a template literal",
                            parser.line(),
                            parser.describe()
                        );
                    }
                }
                ExprKind::Template {
                    chunks: chunks.clone(),
                    substitutions: values,
                }
            }
            TokenKind::Ident(word) => match &**word {
                "undefined" => ExprKind::Undefined,
                "null" => ExprKind::Null,
                "true" => ExprKind::Bool(true),
                "false" => ExprKind::Bool(false),
                "function" => {
                    self.position += 1;
                    if !self.is("(") {
                        self.name()?;
                    }
                    return Ok(Expr {
                        line,
                        kind: ExprKind::Function(self.function()?),
                    });
                }
                word if UNSUPPORTED_WORDS.contains(&word) || KEYWORDS.contains(&word) => {
                    bail!("line {line}: `{word}` is not supported in grammar.js")
                }
                _ => ExprKind::Ident(word.clone()),
            },
            TokenKind::Punct("(") => {
                self.position += 1;
                let value = self.expression()?;
                self.require(")")?;
                return Ok(value);
            }
            TokenKind::Punct("[") => {
                self.position += 1;
                return Ok(Expr {
                    line,
                    kind: ExprKind::Array(self.items("]")?),
                });
            }
            TokenKind::Punct("{") => {
                self.position += 1;
                return Ok(Expr {
                    line,
                    kind: ExprKind::Object(self.properties()?),
                });
            }
            _ => bail!("line {line}: unexpected {}", self.describe()),
        };
        self.position += 1;
        Ok(Expr { line, kind })
    }

    fn properties(&mut self) -> Result<Vec<Property>> {
        let mut properties = Vec::new();
        while !self.eat("}") {
            let line = self.line();
            if self.eat("...") {
                properties.push(Property::Spread(self.expression()?));
            } else if self.eat("[") {
                let key = self.expression()?;
                self.require("]")?;
                self.require(":")?;
                properties.push(Property::Computed(key, self.expression()?));
            } else {
                let (key, shorthand): (Rc<str>, bool) = match self.kind() {
                    TokenKind::Ident(name) => (name.clone(), true),
                    TokenKind::Str(name) => (name.clone(), false),
                    TokenKind::Number(value) => (value.to_string().into(), false),
                    _ => bail!(
                        "line {line}: expected a property name, found {}",
                        self.describe()
                    ),
                };
                self.position += 1;
                let value = if self.eat(":") {
                    self.expression()?
                } else if self.is("(") {
                    Expr {
                        line,
                        kind: ExprKind::Function(self.function()?),
                    }
                } else if shorthand {
                    Expr {
                        line,
                        kind: ExprKind::Ident(key.clone()),
                    }
                } else {
                    bail!("line {line}: expected `:` after a property name");
                };
                properties.push(Property::Named(key, value));
            }
            if !self.eat(",") {
                self.require("}")?;
                break;
            }
        }
        Ok(properties)
    }
}
