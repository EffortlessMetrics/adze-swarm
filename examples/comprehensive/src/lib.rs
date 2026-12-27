//! A small language with structs, functions, statements and expressions.
//!
//! Run the sample program with
//! `cargo run --locked --manifest-path examples/comprehensive/Cargo.toml --example outline`.

#![allow(
    clippy::manual_non_exhaustive,
    reason = "a private `()` field here is punctuation, not a reserved field"
)]

/// Remove the quotes around a string token.
///
/// A document can be asked for a `StringLiteral` at any node. Accept only
/// text that the token pattern matches as a whole, so that an expression
/// such as `"a" + "b"` is not read as one string.
fn unquote(text: &str) -> Result<String, String> {
    text.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|inner| is_string_content(inner))
        .map(str::to_owned)
        .ok_or_else(|| format!("expected a quoted string, found {text:?}"))
}

/// Every quote is escaped, and every backslash escapes a character on its line.
fn is_string_content(inner: &str) -> bool {
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        let valid = match c {
            '"' => false,
            '\\' => chars.next().is_some_and(|escaped| escaped != '\n'),
            _ => true,
        };
        if !valid {
            return false;
        }
    }
    true
}

/// The grammar for the mini language in `examples/sample.mini`.
#[adze::grammar("mini_lang")]
pub mod grammar {
    /// A source file is a list of top-level items. An empty file is valid.
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Program {
        #[adze::repeat(non_empty = false)]
        pub items: Vec<Item>,
    }

    #[derive(Debug, PartialEq)]
    pub enum Item {
        Struct(StructDef),
        Function(Function),
    }

    /// `struct Point { x: f64, y: f64 }`
    #[derive(Debug, PartialEq)]
    pub struct StructDef {
        #[adze::leaf(text = "struct")]
        _struct: (),
        pub name: Identifier,
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub fields: Vec<TypedName>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// A struct field or a function parameter, such as `x: f64`.
    #[derive(Debug, PartialEq)]
    pub struct TypedName {
        pub name: Identifier,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub ty: Type,
    }

    #[derive(Debug, PartialEq)]
    pub enum Type {
        Named(Identifier),
        Array(
            #[adze::leaf(text = "[")] (),
            Box<Type>,
            #[adze::leaf(text = "]")] (),
        ),
    }

    /// `fn area(rect: Rectangle) -> f64 { ... }`
    #[derive(Debug, PartialEq)]
    pub struct Function {
        #[adze::leaf(text = "fn")]
        _fn: (),
        pub name: Identifier,
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub params: Vec<TypedName>,
        #[adze::leaf(text = ")")]
        _close: (),
        pub return_type: Option<ReturnType>,
        pub body: Block,
    }

    #[derive(Debug, PartialEq)]
    pub struct ReturnType {
        #[adze::leaf(text = "->")]
        _arrow: (),
        pub ty: Type,
    }

    #[derive(Debug, PartialEq)]
    pub struct Block {
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat(non_empty = false)]
        pub statements: Vec<Statement>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    #[derive(Debug, PartialEq)]
    pub enum Statement {
        Let(Let),
        Return(Return),
        If(If),
        While(While),
        Expr(ExprStatement),
    }

    #[derive(Debug, PartialEq)]
    pub struct Let {
        #[adze::leaf(text = "let")]
        _let: (),
        pub name: Identifier,
        #[adze::leaf(text = "=")]
        _equals: (),
        pub value: Expr,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Return {
        #[adze::leaf(text = "return")]
        _return: (),
        pub value: Option<Expr>,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    /// The parentheses keep `if (ready) { ... }` distinct from a struct
    /// literal such as `ready { ... }`.
    #[derive(Debug, PartialEq)]
    pub struct If {
        #[adze::leaf(text = "if")]
        _if: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub condition: Expr,
        #[adze::leaf(text = ")")]
        _close: (),
        pub then_block: Block,
        pub else_clause: Option<ElseClause>,
    }

    #[derive(Debug, PartialEq)]
    pub struct ElseClause {
        #[adze::leaf(text = "else")]
        _else: (),
        pub block: Block,
    }

    #[derive(Debug, PartialEq)]
    pub struct While {
        #[adze::leaf(text = "while")]
        _while: (),
        #[adze::leaf(text = "(")]
        _open: (),
        pub condition: Expr,
        #[adze::leaf(text = ")")]
        _close: (),
        pub body: Block,
    }

    #[derive(Debug, PartialEq)]
    pub struct ExprStatement {
        pub value: Expr,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    /// Higher levels bind more tightly. `=` groups from the right and the
    /// other binary operators group from the left.
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        #[adze::prec_right(1)]
        Assign(Box<Expr>, #[adze::leaf(text = "=")] (), Box<Expr>),
        #[adze::prec_left(2)]
        Or(Box<Expr>, #[adze::leaf(text = "||")] (), Box<Expr>),
        #[adze::prec_left(3)]
        And(Box<Expr>, #[adze::leaf(text = "&&")] (), Box<Expr>),
        #[adze::prec_left(4)]
        Equal(Box<Expr>, #[adze::leaf(text = "==")] (), Box<Expr>),
        #[adze::prec_left(4)]
        NotEqual(Box<Expr>, #[adze::leaf(text = "!=")] (), Box<Expr>),
        #[adze::prec_left(5)]
        Less(Box<Expr>, #[adze::leaf(text = "<")] (), Box<Expr>),
        #[adze::prec_left(5)]
        Greater(Box<Expr>, #[adze::leaf(text = ">")] (), Box<Expr>),
        #[adze::prec_left(6)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
        #[adze::prec_left(6)]
        Sub(Box<Expr>, #[adze::leaf(text = "-")] (), Box<Expr>),
        #[adze::prec_left(7)]
        Mul(Box<Expr>, #[adze::leaf(text = "*")] (), Box<Expr>),
        #[adze::prec_left(7)]
        Div(Box<Expr>, #[adze::leaf(text = "/")] (), Box<Expr>),
        #[adze::prec_right(8)]
        Negate(#[adze::leaf(text = "-")] (), Box<Expr>),
        #[adze::prec_right(8)]
        Not(#[adze::leaf(text = "!")] (), Box<Expr>),
        #[adze::prec_left(9)]
        Call(Box<Expr>, Arguments),
        #[adze::prec_left(9)]
        Field(Box<Expr>, #[adze::leaf(text = ".")] (), Identifier),
        #[adze::prec_left(9)]
        Index(
            Box<Expr>,
            #[adze::leaf(text = "[")] (),
            Box<Expr>,
            #[adze::leaf(text = "]")] (),
        ),
        Group(
            #[adze::leaf(text = "(")] (),
            Box<Expr>,
            #[adze::leaf(text = ")")] (),
        ),
        Struct(StructLiteral),
        Array(ArrayLiteral),
        True(#[adze::leaf(text = "true")] ()),
        False(#[adze::leaf(text = "false")] ()),
        Number(Number),
        String(StringLiteral),
        Name(Identifier),
    }

    #[derive(Debug, PartialEq)]
    pub struct Arguments {
        #[adze::leaf(text = "(")]
        _open: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub values: Vec<Expr>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    /// `Point { x: 0.0, y: 0.0 }`
    #[derive(Debug, PartialEq)]
    pub struct StructLiteral {
        pub name: Identifier,
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub fields: Vec<FieldValue>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct FieldValue {
        pub name: Identifier,
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: Expr,
    }

    #[derive(Debug, PartialEq)]
    pub struct ArrayLiteral {
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub elements: Vec<Expr>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    /// `word` keeps keywords such as `let` out of names like `letter`.
    #[derive(Debug, PartialEq)]
    pub struct Identifier {
        #[adze::word]
        #[adze::leaf(pattern = r"[a-zA-Z_][a-zA-Z0-9_]*", transform = |s| s.to_owned())]
        pub name: String,
    }

    #[derive(Debug, PartialEq)]
    pub struct Number {
        #[adze::leaf(pattern = r"\d+(?:\.\d+)?", try_transform = |s| s.parse::<f64>())]
        pub value: f64,
    }

    /// Holds the text between the quotes with its escapes unchanged.
    #[derive(Debug, PartialEq)]
    pub struct StringLiteral {
        #[adze::leaf(pattern = r#""([^"\\]|\\.)*""#, try_transform = |s| super::unquote(s))]
        pub value: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Comment {
        #[adze::leaf(pattern = r"//[^\r\n]*")]
        _text: (),
    }
}
