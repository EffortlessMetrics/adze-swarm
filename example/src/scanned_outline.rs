//! An external scanner supplies a line break and two tokens without width.

use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

const NEWLINE: usize = 0;
const INDENT: usize = 1;
const DEDENT: usize = 2;

/// Remembers whether the indented part is open.
#[derive(Default)]
pub struct Outline {
    open: bool,
}

impl ExternalScanner for Outline {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid: &[bool]) -> Option<ScanResult> {
        let next = lexer.lookahead();
        let (slot, length) = if valid[NEWLINE] && next == Some(b'\n') {
            (NEWLINE, 1)
        } else if valid[INDENT] && !self.open && next == Some(b' ') {
            self.open = true;
            (INDENT, 0)
        } else if valid[DEDENT] && self.open && next != Some(b' ') {
            self.open = false;
            (DEDENT, 0)
        } else {
            return None;
        };
        Some(ScanResult {
            symbol: slot as u16,
            length,
        })
    }

    fn serialize(&self, buffer: &mut Vec<u8>) {
        buffer.push(u8::from(self.open));
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.open = buffer.first() == Some(&1);
    }
}

/// A title line and one indented item line.
#[adze::grammar("scanned_outline")]
pub mod grammar {
    #[adze::external_scanner]
    type Scanner = super::Outline;

    #[adze::language]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Section {
        #[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_string())]
        pub title: String,
        pub line: Newline,
        pub open: Indent,
        #[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_string())]
        pub item: String,
        pub end: Newline,
        pub close: Dedent,
    }

    #[adze::external]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Newline;
    #[adze::external]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Indent;
    #[adze::external]
    #[derive(Debug, PartialEq, Eq)]
    pub struct Dedent;

    #[adze::extra]
    pub struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }
}
