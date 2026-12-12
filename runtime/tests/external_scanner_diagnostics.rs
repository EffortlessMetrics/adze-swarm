//! Exercise the public scanner with a bounded driver. A scanner can decline a
//! byte or emit pending dedents without consuming another source byte.
use adze::external_scanner::{ExternalScanner, Lexer};
use adze::scanners::IndentationScanner;

struct Input<'a> {
    bytes: &'a [u8],
    pos: usize,
    mark: usize,
}

impl Lexer for Input<'_> {
    fn lookahead(&self) -> Option<u8> {
        self.lookahead_n(0)
    }

    fn lookahead_n(&self, n: usize) -> Option<u8> {
        self.bytes.get(self.pos.checked_add(n)?).copied()
    }

    fn advance(&mut self, n: usize) {
        self.pos = self.pos.saturating_add(n).min(self.bytes.len());
    }

    fn mark_end(&mut self) {
        self.mark = self.pos;
    }

    fn column(&self) -> usize {
        self.bytes[..self.pos]
            .iter()
            .rev()
            .take_while(|&&byte| byte != b'\n')
            .count()
    }

    fn is_eof(&self) -> bool {
        self.pos == self.bytes.len()
    }
}

fn trace(source: &str) -> Vec<u16> {
    let mut lexer = Input {
        bytes: source.as_bytes(),
        pos: 0,
        mark: 0,
    };
    let mut scanner = IndentationScanner::new();
    let mut tokens = Vec::new();
    // Every pending dedent corresponds to an earlier indent in the input.
    for _ in 0..=2 * source.len() {
        if lexer.is_eof() {
            return tokens;
        }
        let before = lexer.pos;
        if let Some(result) = scanner.scan(&mut lexer, &[true; 3]) {
            assert_eq!(lexer.mark, lexer.pos);
            tokens.push(result.symbol);
        } else if lexer.pos == before {
            lexer.advance(1);
        }
    }
    panic!("scanner did not finish {source:?} at byte {}", lexer.pos);
}

#[test]
fn test_indentation_scanner_balances_nested_levels_and_pending_dedents() {
    const NL: u16 = 0;
    const IN: u16 = 1;
    const OUT: u16 = 2;
    assert_eq!(
        trace("def foo():\n    print('hello')\n    return 42\nbar()"),
        [NL, IN, NL, NL, OUT]
    );
    assert_eq!(trace("if x:\n\tprint(1)\n        print(2)"), [NL, IN, NL]);
    assert_eq!(
        trace("if a:\n    if b:\n        pass\nend"),
        [NL, IN, NL, IN, NL, OUT, OUT]
    );
}

#[test]
fn test_indentation_scanner_truncated_snapshot_keeps_the_prior_stack() {
    let mut input = Input {
        bytes: b"    x",
        pos: 0,
        mark: 0,
    };
    let mut scanner = IndentationScanner::new();
    assert_eq!(scanner.scan(&mut input, &[true; 3]).unwrap().symbol, 1);
    let mut snapshot = Vec::new();
    scanner.serialize(&mut snapshot);
    for end in 0..snapshot.len() {
        let mut copy = scanner.clone();
        copy.deserialize(&snapshot[..end]);
        let mut after = Vec::new();
        copy.serialize(&mut after);
        assert_eq!(snapshot, after, "truncated at {end}");
    }
}

#[test]
fn test_indentation_scanner_roundtrip_preserves_wide_columns() {
    for width in [4, usize::from(u16::MAX), usize::from(u16::MAX) + 1] {
        let source = format!("{}x", " ".repeat(width));
        let mut input = Input {
            bytes: source.as_bytes(),
            pos: 0,
            mark: 0,
        };
        let mut scanner = IndentationScanner::new();
        assert_eq!(scanner.scan(&mut input, &[true; 3]).unwrap().symbol, 1);
        let mut snapshot = Vec::new();
        scanner.serialize(&mut snapshot);
        if width == 4 {
            assert_eq!(snapshot, [2, 0, 0, 0, 4, 0, 0, 0, 0]);
        }
        let mut copy = IndentationScanner::new();
        copy.deserialize(&snapshot);
        let mut next = Input {
            bytes: b"\nx",
            pos: 0,
            mark: 0,
        };
        assert_eq!(copy.scan(&mut next, &[true; 3]).unwrap().symbol, 0);
        assert_eq!(
            copy.scan(&mut next, &[true; 3]).map(|r| r.symbol),
            Some(2),
            "at column {width}"
        );
    }
}
