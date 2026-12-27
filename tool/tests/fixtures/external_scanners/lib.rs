//! One indentation grammar for every backend, plus Rust scanners.
#![cfg(test)]

#[adze::grammar("indents")]
pub mod indents {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Program {
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    #[derive(Debug, PartialEq)]
    pub enum Statement {
        Line(Line),
        Block(Block),
    }

    #[derive(Debug, PartialEq)]
    pub struct Line {
        #[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_string())]
        pub name: String,
        _end: Newline,
    }

    #[derive(Debug, PartialEq)]
    pub struct Block {
        #[adze::leaf(text = "@")]
        _at: (),
        #[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_string())]
        pub name: String,
        _line: Newline,
        _open: Indent,
        #[adze::repeat(non_empty = true)]
        pub body: Vec<Statement>,
        _close: Dedent,
    }

    #[adze::external]
    #[derive(Debug, PartialEq)]
    pub struct Newline;
    #[adze::external]
    #[derive(Debug, PartialEq)]
    pub struct Indent;
    #[adze::external]
    #[derive(Debug, PartialEq)]
    pub struct Dedent;

    #[adze::extra]
    struct Comment {
        #[adze::leaf(pattern = r"#[^\n]*")]
        _text: (),
    }

    #[adze::extra]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _space: (),
    }
}

use indents::{Block, Line, Program, Statement};

fn outline(statements: &[Statement]) -> String {
    let parts = statements.iter().map(|statement| match statement {
        Statement::Line(Line { name, .. }) => name.clone(),
        Statement::Block(Block { name, body, .. }) => format!("{name}({})", outline(body)),
    });
    parts.collect::<Vec<_>>().join(" ")
}

fn parsed(source: &str) -> String {
    let Program { statements } =
        indents::parse(source).unwrap_or_else(|errors| panic!("{source:?}: {errors:?}"));
    outline(&statements)
}

#[test]
fn c_scanner_keeps_its_state() {
    assert_eq!(parsed("a\nb\n"), "a b");
    assert_eq!(parsed("@a\n  b\n  c\nd\n"), "a(b c) d");
    assert_eq!(parsed("@a\n  @b\n    c\n  d\n"), "a(b(c) d)");
    assert_eq!(parsed("@a\n  @b\n    @c\n      d\ne\n"), "a(b(c(d))) e");
    assert_eq!(parsed("@a\n\n   b  \n\n@c\n d\n"), "a(b) c(d)");
}

#[test]
fn c_scanner_runs_at_the_end_of_input() {
    assert_eq!(parsed("a"), "a");
    assert_eq!(parsed("@a\n  @b\n    c"), "a(b(c))");
    assert_eq!(parsed("@a\n  b\n  "), "a(b)");
}

#[test]
fn c_scanner_reads_characters() {
    assert_eq!(parsed("a→b  →c"), "a b c");
}

#[test]
fn c_scanner_continues_after_a_comment() {
    assert_eq!(parsed("a # one\nb# two"), "a b");
    assert_eq!(parsed("@a # one\n  b # two\n  c\n"), "a(b c)");
    assert_eq!(parsed("# one\n@a\n  b\n"), "a(b)");
}

#[test]
fn c_scanner_declines_other_input() {
    for source in ["", "a b", "@a\nb\n", "@a", "a\n?"] {
        assert!(indents::parse(source).is_err(), "{source:?}");
    }
    // State from a failed parse must not reach the next one.
    assert!(indents::parse("@a\n  @b\n    ?").is_err());
    assert_eq!(parsed("a\nb"), "a b");
}
