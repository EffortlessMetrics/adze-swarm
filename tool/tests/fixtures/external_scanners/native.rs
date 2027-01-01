//! Rust scanners for the pure-Rust backend.
use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

const NEWLINE: usize = 0;
const INDENT: usize = 1;
const DEDENT: usize = 2;

/// The same rules as `scanner.c`.
#[derive(Default)]
pub struct Indentation {
    columns: Vec<u8>,
    pending: u8,
}

impl ExternalScanner for Indentation {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid: &[bool]) -> Option<ScanResult> {
        let token = |slot: usize, length| {
            Some(ScanResult {
                symbol: slot as u16,
                length,
            })
        };
        if valid[DEDENT] && self.pending > 0 {
            self.pending -= 1;
            return token(DEDENT, 0);
        }
        let mut ahead = 0;
        if valid[NEWLINE] {
            while lexer.lookahead_n(ahead) == Some(b' ') {
                ahead += 1;
            }
            let width = match lexer.lookahead_n(ahead) {
                Some(b'\n') => 1,
                None => 0,
                Some(_) => return None,
            };
            lexer.skip_bytes(ahead);
            return token(NEWLINE, ahead + width);
        }
        while let Some(b' ' | b'\n') = lexer.lookahead() {
            lexer.advance(1);
        }
        let column = if lexer.is_eof() {
            0
        } else {
            lexer.column() as u8
        };
        let current = self.columns.last().copied().unwrap_or(0);
        if valid[INDENT] && column > current {
            self.columns.push(column);
            return token(INDENT, 0);
        }
        if valid[DEDENT] && column < current {
            while self.columns.last().is_some_and(|&open| open > column) {
                self.columns.pop();
                self.pending += 1;
            }
            self.pending -= 1;
            return token(DEDENT, 0);
        }
        None
    }

    fn serialize(&self, buffer: &mut Vec<u8>) {
        buffer.push(self.pending);
        buffer.extend(&self.columns);
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.pending = buffer.first().copied().unwrap_or(0);
        self.columns = buffer.get(1..).unwrap_or_default().to_vec();
    }
}

/// The ambiguous operator selects the GLR engine.
#[adze::grammar("forked")]
pub mod forked {
    #[adze::external_scanner]
    type Scanner = super::Indentation;

    #[adze::language]
    #[derive(Debug)]
    pub struct Program {
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
    }

    #[derive(Debug)]
    pub enum Statement {
        Line(Line),
        Block(Block),
    }

    #[derive(Debug)]
    pub struct Line {
        pub value: Sum,
        _end: Newline,
    }

    #[derive(Debug)]
    pub enum Sum {
        Name(#[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_string())] String),
        Add(Box<Sum>, #[adze::leaf(text = "+")] (), Box<Sum>),
    }

    #[derive(Debug)]
    pub struct Block {
        #[adze::leaf(text = "@")]
        _at: (),
        pub value: Sum,
        _line: Newline,
        _open: Indent,
        #[adze::repeat(non_empty = true)]
        pub body: Vec<Statement>,
        _close: Dedent,
    }

    #[adze::external]
    #[derive(Debug)]
    pub struct Newline;
    #[adze::external]
    #[derive(Debug)]
    pub struct Indent;
    #[adze::external]
    #[derive(Debug)]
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

/// No `external_scanner` item, so the application registers a scanner.
#[adze::grammar("registered")]
pub mod registered {
    #[adze::language]
    #[derive(Debug)]
    pub struct Lines {
        #[adze::repeat(non_empty = true)]
        pub lines: Vec<Line>,
    }

    #[derive(Debug)]
    pub struct Line {
        #[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_string())]
        pub name: String,
        pub end: End,
    }

    #[derive(Debug)]
    pub enum End {
        Semicolon(Semicolon),
        Newline(Newline),
    }

    #[derive(Debug)]
    pub struct Semicolon {
        #[adze::leaf(text = ";")]
        _text: (),
    }

    #[adze::external]
    #[derive(Debug)]
    pub struct Newline;
    #[adze::external]
    #[derive(Debug)]
    pub struct Indent;
    #[adze::external]
    #[derive(Debug)]
    pub struct Dedent;
}

fn sum(value: &forked::Sum) -> String {
    match value {
        forked::Sum::Name(name) => name.clone(),
        forked::Sum::Add(left, (), right) => format!("{}+{}", sum(left), sum(right)),
    }
}

fn outline(statements: &[forked::Statement]) -> String {
    let parts = statements.iter().map(|statement| match statement {
        forked::Statement::Line(line) => sum(&line.value),
        forked::Statement::Block(block) => {
            format!("{}({})", sum(&block.value), outline(&block.body))
        }
    });
    parts.collect::<Vec<_>>().join(" ")
}

#[test]
#[cfg(feature = "glr")]
fn each_glr_branch_keeps_its_scanner_state() {
    for (source, expected) in [
        ("a", "a"),
        (
            "@a+b+c\n  d+e+f\n  @g\n    h\ni+j+k\n",
            "a+b+c(d+e+f g(h)) i+j+k",
        ),
        ("@a+b # one\n  c+d+e# two\nf # end", "a+b(c+d+e) f"),
        ("@a\n  @b+c+d\n    e+f+g", "a(b+c+d(e+f+g))"),
    ] {
        let program = forked::parse(source).unwrap_or_else(|errors| panic!("{errors:?}"));
        assert_eq!(outline(&program.statements), expected, "{source:?}");
    }
    assert!(forked::parse("@a+b\nc").is_err());
}

#[test]
fn external_tokens_have_exact_ranges() {
    let source = "a  \n";
    let document = super::indents::parse_document(source).unwrap();
    assert!(document.diagnostics().is_empty());
    let mut found = Vec::new();
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        if node.kind_name() == Some("Newline") {
            found.push(node.byte_range());
        }
        pending.extend((0..node.child_count()).filter_map(|index| node.child(index)));
    }
    assert_eq!(found, [3..4]);
}

#[test]
fn an_unreadable_word_keeps_the_scanner_in_step() {
    let source = "@a\n  b ???\n  @c\n    d\ne\n";
    let document = super::indents::parse_document(source).unwrap();
    let errors: Vec<_> = document
        .diagnostics()
        .iter()
        .map(|e| e.byte_span())
        .collect();
    assert_eq!(errors, [7..10]);
    let mut blocks = Vec::new();
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        if node.kind_name() == Some("Block") {
            blocks.push(node.byte_range());
        }
        pending.extend((0..node.child_count()).filter_map(|index| node.child(index)));
    }
    assert_eq!(blocks, [0..22, 13..22]);
}

#[test]
fn unfinished_blocks_are_completed_with_the_scanner() {
    // The inner block lacks its body, which the end of the input shows.
    let document = super::indents::parse_document("a\n@b\n  c\n  @d").unwrap();
    assert_eq!(document.outcome(), adze::document::ParseOutcome::Recovered);
    let errors: Vec<_> = document
        .diagnostics()
        .iter()
        .map(|error| error.byte_span())
        .collect();
    assert_eq!(errors, [13..13]);
}

#[test]
#[cfg(feature = "glr")]
fn a_mistake_on_a_glr_branch_keeps_the_blocks_around_it() {
    // After the `+`, a line break is only space, so the next `@` is wrong
    // and starts no block.
    for (source, error, kept) in [
        ("@a+b+c\n  d ???\n  @g\n    h\ni+j+k\n", 11..14, 2),
        ("@a+b+c\n  d + \n  @g\n    h\ni+j+k\n", 16..17, 1),
        ("@a+b+c\n  d\n  @g h\n    h\ni+j+k\n", 16..17, 2),
    ] {
        let document = forked::parse_document(source).unwrap();
        let errors: Vec<_> = document
            .diagnostics()
            .iter()
            .map(|error| error.byte_span())
            .collect();
        assert_eq!(errors, [error], "{source:?}");
        let mut blocks = 0;
        let mut pending = vec![document.tree().root()];
        while let Some(node) = pending.pop() {
            blocks += usize::from(node.kind_name() == Some("Block"));
            pending.extend((0..node.child_count()).filter_map(|index| node.child(index)));
        }
        assert_eq!(blocks, kept, "{source:?}");
    }
    // The end of the input still closes every open block.
    assert_eq!(
        forked::parse_document("@a\n  @b+c+").unwrap().outcome(),
        adze::document::ParseOutcome::Recovered
    );
}

#[test]
fn registered_scanner_is_found_by_grammar_name() {
    assert!(registered::parse("a\nb\n").is_err());
    adze::scanner_registry::register_rust_scanner::<Indentation>("registered");
    let lines = registered::parse("a\nb;c").unwrap().lines;
    let ends: Vec<_> = lines.iter().map(|line| &line.end).collect();
    use registered::End::{Newline, Semicolon};
    assert!(matches!(ends[..], [Newline(_), Semicolon(_), Newline(_)]));
}

std::thread_local! {
    static OVERSIZED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Scans one line break and can report more state than the limit.
#[derive(Default)]
pub struct Breaks;

impl ExternalScanner for Breaks {
    fn scan(&mut self, lexer: &mut dyn Lexer, _: &[bool]) -> Option<ScanResult> {
        (lexer.lookahead() == Some(b'\n')).then_some(ScanResult {
            symbol: 0,
            length: 1,
        })
    }

    fn serialize(&self, buffer: &mut Vec<u8>) {
        if OVERSIZED.get() {
            buffer.resize(1025, 0);
        }
    }

    fn deserialize(&mut self, _: &[u8]) {}
}

#[adze::grammar("breaks")]
pub mod breaks {
    #[adze::external_scanner]
    type Scanner = super::Breaks;

    #[adze::language]
    #[derive(Debug)]
    pub struct Line {
        #[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_string())]
        pub name: String,
        _end: Break,
    }

    #[adze::external]
    #[derive(Debug)]
    pub struct Break;
}

#[test]
fn oversized_starting_state_is_an_error() {
    assert_eq!(breaks::parse("a\n").unwrap().name, "a");
    OVERSIZED.set(true);
    assert!(breaks::parse("a\n").is_err());
}

/// Scans the letter whose place in the alphabet is the token's slot.
#[derive(Default)]
pub struct Letters;

impl ExternalScanner for Letters {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid: &[bool]) -> Option<ScanResult> {
        assert_eq!(valid.len(), 20);
        let slot = usize::from(lexer.lookahead()?.checked_sub(b'a')?);
        valid.get(slot)?.then_some(ScanResult {
            symbol: slot as u16,
            length: 1,
        })
    }

    fn serialize(&self, _: &mut Vec<u8>) {}

    fn deserialize(&mut self, _: &[u8]) {}
}

/// More tokens than the 16 bits of a lex mode mask. Tokens that no rule uses
/// can appear anywhere. The ambiguous operator selects the GLR engine.
#[adze::grammar("letters")]
pub mod letters {
    #[adze::external_scanner]
    type Scanner = super::Letters;

    #[adze::language]
    #[derive(Debug)]
    pub struct Program {
        _start: T0,
        pub value: Joined,
    }

    #[derive(Debug)]
    pub enum Joined {
        One(T16),
        Two(Box<Joined>, T19, Box<Joined>),
    }

    #[adze::external]
    #[derive(Debug)]
    pub struct T0;
    #[adze::external]
    #[derive(Debug)]
    pub struct T1;
    #[adze::external]
    #[derive(Debug)]
    pub struct T2;
    #[adze::external]
    #[derive(Debug)]
    pub struct T3;
    #[adze::external]
    #[derive(Debug)]
    pub struct T4;
    #[adze::external]
    #[derive(Debug)]
    pub struct T5;
    #[adze::external]
    #[derive(Debug)]
    pub struct T6;
    #[adze::external]
    #[derive(Debug)]
    pub struct T7;
    #[adze::external]
    #[derive(Debug)]
    pub struct T8;
    #[adze::external]
    #[derive(Debug)]
    pub struct T9;
    #[adze::external]
    #[derive(Debug)]
    pub struct T10;
    #[adze::external]
    #[derive(Debug)]
    pub struct T11;
    #[adze::external]
    #[derive(Debug)]
    pub struct T12;
    #[adze::external]
    #[derive(Debug)]
    pub struct T13;
    #[adze::external]
    #[derive(Debug)]
    pub struct T14;
    #[adze::external]
    #[derive(Debug)]
    pub struct T15;
    #[adze::external]
    #[derive(Debug)]
    pub struct T16;
    #[adze::external]
    #[derive(Debug)]
    pub struct T17;
    #[adze::external]
    #[derive(Debug)]
    pub struct T18;
    #[adze::external]
    #[derive(Debug)]
    pub struct T19;
}

#[test]
fn a_scanner_can_have_more_than_16_tokens() {
    fn count(value: &letters::Joined) -> usize {
        match value {
            letters::Joined::One(_) => 1,
            letters::Joined::Two(left, _, right) => count(left) + count(right),
        }
    }
    for (source, expected) in [("aq", 1), ("aqtqtq", 3), ("babqctdqb", 2)] {
        let program = letters::parse(source).unwrap_or_else(|errors| panic!("{errors:?}"));
        assert_eq!(count(&program.value), expected, "{source}");
    }
    // Slot 16 must not stand for slot 0, nor slot 19 for slot 3.
    for source in ["qq", "aa", "aqd", "aqaq", "aqt"] {
        let parsed = letters::parse(source);
        assert_eq!(parsed.is_ok(), source == "aqd", "{source}");
    }
}

/// Finds an omitted mark at the end of the input, however often it is asked.
#[derive(Default)]
pub struct Omitted;

impl ExternalScanner for Omitted {
    fn scan(&mut self, lexer: &mut dyn Lexer, _: &[bool]) -> Option<ScanResult> {
        lexer.is_eof().then_some(ScanResult {
            symbol: 0,
            length: 0,
        })
    }

    fn serialize(&self, _: &mut Vec<u8>) {}

    fn deserialize(&mut self, _: &[u8]) {}
}

/// A mark needs a `!` after it. The ambiguous operator selects the GLR engine.
#[adze::grammar("omitted")]
pub mod omitted {
    #[adze::external_scanner]
    type Scanner = super::Omitted;

    #[adze::language]
    #[derive(Debug)]
    pub struct Program {
        #[adze::repeat(non_empty = true)]
        pub items: Vec<Item>,
    }

    #[derive(Debug)]
    pub enum Item {
        Value(Sum),
        Marked(Mark, #[adze::leaf(text = "!")] ()),
    }

    #[derive(Debug)]
    pub enum Sum {
        Name(#[adze::leaf(pattern = r"[a-z]", transform = |text| text.to_string())] String),
        Add(Box<Sum>, #[adze::leaf(text = "+")] (), Box<Sum>),
    }

    #[adze::external]
    #[derive(Debug)]
    pub struct Mark;
}

#[test]
#[cfg(feature = "glr")]
fn a_scanner_that_keeps_finding_empty_tokens_cannot_undo_a_repair() {
    // The repair adds the `!`. The scanner would then find another mark.
    for source in ["a", "a+b+c", "a+"] {
        let document = omitted::parse_document(source).unwrap();
        let errors: Vec<_> = document
            .diagnostics()
            .iter()
            .map(|error| error.byte_span())
            .collect();
        let end = source.len();
        assert_eq!(errors, [end..end], "{source:?}");
        assert_eq!(document.outcome(), adze::document::ParseOutcome::Recovered);
    }
}
