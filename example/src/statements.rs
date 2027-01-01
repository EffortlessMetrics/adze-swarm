//! Statements that end with `;`. Tests of syntax errors use this grammar to
//! check that one mistake leaves the statements around it intact.

/// A small language of `let` and `print` statements.
#[adze::grammar("statements")]
pub mod grammar {
    /// One or more statements.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Program {
        /// The statements in source order.
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    /// One statement.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Statement {
        /// `let name = value;`
        Let(
            #[adze::leaf(text = "let")] (),
            #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())] String,
            #[adze::leaf(text = "=")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
        /// `print value;`
        Print(
            #[adze::leaf(text = "print")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
    }

    /// A number or a sum.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Value {
        /// Decimal digits.
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<u32>())] u32),
        /// `left + right`
        #[adze::prec_left(1)]
        Add(Box<Value>, #[adze::leaf(text = "+")] (), Box<Value>),
    }

    /// Whitespace between tokens.
    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

/// One token after `x` that can read far ahead: `aaa…` is a token only once a
/// `b` follows. Tests use it to bound the work that a broken input causes.
#[adze::grammar("far_reading")]
pub mod far_reading {
    /// `x aab`
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Tail {
        /// The literal `x`.
        #[adze::leaf(text = "x")]
        pub start: (),
        /// The token after `x`.
        #[adze::leaf(pattern = r"a+b", transform = |v| v.to_string())]
        pub tail: String,
    }

    /// Whitespace between tokens.
    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

/// Statements with quoted text. The token for the text inside the quotes reads
/// anything up to the next quote, so a mistake outside quotes must not be
/// named by it.
#[adze::grammar("quoted_text")]
pub mod quoted_text {
    /// One or more statements.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Program {
        /// The statements in source order.
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    /// `let name = value;`
    #[derive(Debug, PartialEq, Eq)]
    pub struct Statement {
        #[adze::leaf(text = "let")]
        _let: (),
        /// The name before `=`.
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub name: String,
        #[adze::leaf(text = "=")]
        _equals: (),
        /// The value after `=`.
        pub value: Value,
        #[adze::leaf(text = ";")]
        _end: (),
    }

    /// A number or quoted text.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Value {
        /// Decimal digits.
        Number(#[adze::leaf(pattern = r"\d+", transform = |v| v.to_string())] String),
        /// `'text'`
        Quoted(
            #[adze::leaf(text = "'")] (),
            #[adze::leaf(pattern = r"[^']+", transform = |v| v.to_string())] String,
            #[adze::leaf(text = "'")] (),
        ),
    }

    /// Whitespace between tokens.
    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

/// The same statements with an ambiguous sum. `1 + 2 + 3` has two trees, so
/// with the `glr` feature this grammar uses the streaming parser. Tests check
/// that it reports the same mistakes as [`grammar`].
#[adze::grammar("ambiguous_statements")]
pub mod ambiguous {
    /// One or more statements.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Program {
        /// The statements in source order.
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    /// One statement.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Statement {
        /// `let name = value;`
        Let(
            #[adze::leaf(text = "let")] (),
            #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())] String,
            #[adze::leaf(text = "=")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
        /// `print value;`
        Print(
            #[adze::leaf(text = "print")] (),
            Value,
            #[adze::leaf(text = ";")] (),
        ),
    }

    /// A number or a sum.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Value {
        /// Decimal digits.
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<u32>())] u32),
        /// `left + right`, grouped either way.
        Add(Box<Value>, #[adze::leaf(text = "+")] (), Box<Value>),
    }

    /// Whitespace between tokens.
    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

/// Calls without an end token. After a missing `)`, the next line reads as more
/// arguments, so tests check that the call is closed instead. The sum is
/// ambiguous, so with the `glr` feature this uses the streaming parser.
#[adze::grammar("calls")]
pub mod calls {
    /// One or more calls.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Program {
        /// The calls in source order.
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    /// `name(value, value)`
    #[derive(Debug, PartialEq, Eq)]
    pub struct Statement {
        /// What is called.
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub name: String,
        #[adze::leaf(text = "(")]
        _open: (),
        /// The arguments.
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(
            #[adze::leaf(text = ",")]
            ()
        )]
        pub arguments: Vec<Value>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    /// A number, a nested call, quoted text or a sum.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Value {
        /// Decimal digits.
        Number(#[adze::leaf(pattern = r"\d+", transform = |v| v.to_string())] String),
        /// `name(value)`
        Call(Box<Statement>),
        /// `'text'`
        Quoted(
            #[adze::leaf(text = "'")] (),
            #[adze::leaf(pattern = r"[^']+", transform = |v| v.to_string())] String,
            #[adze::leaf(text = "'")] (),
        ),
        /// `left + right`, grouped either way.
        Add(Box<Value>, #[adze::leaf(text = "+")] (), Box<Value>),
    }

    /// Whitespace between tokens.
    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

/// Choices and records, as in Rust. Without its `match`, `x {` starts a record,
/// and the first arm no longer fits. The sum is ambiguous, so with the `glr`
/// feature this uses the streaming parser.
#[adze::grammar("matches")]
pub mod matches {
    /// One or more statements.
    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Program {
        /// The statements in source order.
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    /// `let name = value;`
    #[derive(Debug, PartialEq, Eq)]
    pub struct Statement {
        #[adze::leaf(text = "let")]
        _let: (),
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub name: String,
        #[adze::leaf(text = "=")]
        _equals: (),
        /// The value after `=`.
        pub value: Value,
        #[adze::leaf(text = ";")]
        _end: (),
    }

    /// Any value.
    #[derive(Debug, PartialEq, Eq)]
    pub enum Value {
        /// `match name { 1 => 2, 3 => 4 }`
        Match(Match),
        /// `name { part: 1, other: 2 }`
        Record(Record),
        /// Decimal digits.
        Number(#[adze::leaf(pattern = r"\d+", transform = |v| v.to_string())] String),
        /// `left + right`, grouped either way.
        Add(Box<Value>, #[adze::leaf(text = "+")] (), Box<Value>),
    }

    /// `match name { 1 => 2, 3 => 4 }`
    #[derive(Debug, PartialEq, Eq)]
    pub struct Match {
        #[adze::leaf(text = "match")]
        _match: (),
        /// What is compared.
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub name: String,
        #[adze::leaf(text = "{")]
        _open: (),
        /// The arms in source order.
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(
            #[adze::leaf(text = ",")]
            ()
        )]
        pub arms: Vec<Arm>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// `1 => 2`
    #[derive(Debug, PartialEq, Eq)]
    pub struct Arm {
        /// The pattern.
        #[adze::leaf(pattern = r"\d+", transform = |v| v.to_string())]
        pub pattern: String,
        /// The literal `=>`.
        #[adze::leaf(text = "=>")]
        pub arrow: (),
        /// The result.
        pub value: Value,
    }

    /// `name { part: 1, other: 2 }`
    #[derive(Debug, PartialEq, Eq)]
    pub struct Record {
        /// The type.
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub name: String,
        #[adze::leaf(text = "{")]
        _open: (),
        /// The parts in source order.
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(
            #[adze::leaf(text = ",")]
            ()
        )]
        pub parts: Vec<Part>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    /// `part: 1`
    #[derive(Debug, PartialEq, Eq)]
    pub struct Part {
        /// The name before `:`.
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub name: String,
        /// The literal `:`.
        #[adze::leaf(text = ":")]
        pub colon: (),
        /// The value.
        pub value: Value,
    }

    /// Whitespace between tokens.
    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}
