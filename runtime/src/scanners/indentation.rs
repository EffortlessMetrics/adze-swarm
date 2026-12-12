// Indentation-based scanning for languages like Python
use crate::external_scanner::{ExternalScanner, Lexer, ScanResult};

mod snapshot;

/// Scanner for tracking indentation levels
#[derive(Debug, Clone)]
pub struct IndentationScanner {
    indent_stack: Vec<usize>,
    at_line_start: bool,
    pending_dedents: usize,
}

impl IndentationScanner {
    pub fn new() -> Self {
        IndentationScanner {
            indent_stack: vec![0], // Start with column 0
            at_line_start: true,
            pending_dedents: 0,
        }
    }
}

impl Default for IndentationScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl ExternalScanner for IndentationScanner {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid_symbols: &[bool]) -> Option<ScanResult> {
        const NEWLINE: usize = 0;
        const INDENT: usize = 1;
        const DEDENT: usize = 2;

        // If we have pending dedents, emit them
        if self.pending_dedents > 0 && valid_symbols.get(DEDENT) == Some(&true) {
            self.pending_dedents -= 1;
            return Some(ScanResult {
                symbol: DEDENT as u16,
                length: 0,
            });
        }

        if lexer.is_eof() {
            return None;
        }

        // Check for newline
        if valid_symbols.get(NEWLINE) == Some(&true) && lexer.lookahead() == Some(b'\n') {
            self.at_line_start = true;
            lexer.advance(1);
            lexer.mark_end();
            return Some(ScanResult {
                symbol: NEWLINE as u16,
                length: 1,
            });
        }

        // Handle indentation at start of line
        if self.at_line_start {
            let mut indent_count = 0;

            // Count leading whitespace
            while !lexer.is_eof() {
                match lexer.lookahead() {
                    Some(b' ') => {
                        indent_count += 1;
                        lexer.advance(1);
                    }
                    Some(b'\t') => {
                        indent_count += 8; // Tabs count as 8 spaces
                        lexer.advance(1);
                    }
                    _ => break,
                }
            }

            // Skip blank lines and comment lines
            if !lexer.is_eof() {
                let next = lexer.lookahead();
                if next != Some(b'\n') && next != Some(b'#') {
                    self.at_line_start = false;
                    let &current_indent = self.indent_stack.last()?;

                    if indent_count > current_indent {
                        // Indent
                        if valid_symbols.get(INDENT) == Some(&true) {
                            self.indent_stack.push(indent_count);
                            lexer.mark_end();
                            return Some(ScanResult {
                                symbol: INDENT as u16,
                                length: 0,
                            });
                        }
                    } else if indent_count < current_indent {
                        // Dedent(s)
                        if valid_symbols.get(DEDENT) == Some(&true) {
                            let keep = self
                                .indent_stack
                                .partition_point(|&column| column <= indent_count);
                            let dedent_count = self.indent_stack.len() - keep;
                            if dedent_count > 0 {
                                self.indent_stack.truncate(keep);
                                self.pending_dedents = dedent_count - 1;
                                lexer.mark_end();
                                return Some(ScanResult {
                                    symbol: DEDENT as u16,
                                    length: 0,
                                });
                            }
                        }
                    }
                }
            }
        }

        None
    }

    fn serialize(&self, buffer: &mut Vec<u8>) {
        self.write_snapshot(buffer);
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        if let Some(snapshot) = Self::read_snapshot(buffer) {
            *self = snapshot;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockLexer {
        input: Vec<u8>,
        pos: usize,
        end_mark: usize,
    }

    impl MockLexer {
        fn new(input: &[u8]) -> Self {
            Self {
                input: input.to_vec(),
                pos: 0,
                end_mark: 0,
            }
        }
    }

    impl Lexer for MockLexer {
        fn lookahead(&self) -> Option<u8> {
            self.input.get(self.pos).copied()
        }

        fn lookahead_n(&self, n: usize) -> Option<u8> {
            self.input.get(self.pos + n).copied()
        }

        fn advance(&mut self, n: usize) {
            self.pos = (self.pos + n).min(self.input.len());
        }

        fn mark_end(&mut self) {
            self.end_mark = self.pos;
        }

        fn column(&self) -> usize {
            let preceding = &self.input[..self.pos];
            preceding
                .iter()
                .rev()
                .position(|&byte| byte == b'\n')
                .unwrap_or(preceding.len())
        }

        fn is_eof(&self) -> bool {
            self.pos >= self.input.len()
        }
    }

    fn all_valid_symbols() -> [bool; 3] {
        [true, true, true]
    }

    #[test]
    fn default_matches_new_baseline_state() {
        let default_scanner = IndentationScanner::default();
        let new_scanner = IndentationScanner::new();

        assert_eq!(default_scanner.indent_stack, new_scanner.indent_stack);
        assert_eq!(default_scanner.at_line_start, new_scanner.at_line_start);
        assert_eq!(default_scanner.pending_dedents, new_scanner.pending_dedents);
        assert_eq!(default_scanner.indent_stack, vec![0]);
    }

    #[test]
    fn default_scanner_can_emit_first_indent() {
        let mut scanner = IndentationScanner::default();
        let mut lexer = MockLexer::new(b"    value");

        let result = scanner
            .scan(&mut lexer, &all_valid_symbols())
            .expect("expected first indentation token");

        assert_eq!(result.symbol, 1);
        assert_eq!(scanner.indent_stack, vec![0, 4]);
        assert!(!scanner.at_line_start);
    }

    #[test]
    fn deserialize_short_buffer_preserves_existing_baseline() {
        let mut scanner = IndentationScanner::default();

        scanner.deserialize(&[]);

        assert_eq!(scanner.indent_stack, vec![0]);
        assert!(scanner.at_line_start);
        assert_eq!(scanner.pending_dedents, 0);
    }
}
