//! The tokens that depend on Python's line structure.
//!
//! The generated lexer reads every other token. This scanner runs first at
//! each position and declines when none of its tokens starts there.

use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

/// Scanner slots, in the declaration order of the grammar's external tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum TokenType {
    Newline,
    Indent,
    Dedent,
    MatchKeyword,
    WithParenthesesKeyword,
    TypeKeyword,
    FStringStart,
    FStringText,
    FStringSpecText,
    FStringEnd,
    UnexpectedIndentation,
    /// Only named in diagnostics.
    ConsistentIndentation,
}

/// Number of scanner slots.
pub const TOKEN_COUNT: usize = 12;

/// Words that cannot name a type alias, so `type` before them is a name.
const OPERATOR_WORDS: [&[u8]; 8] = [b"and", b"as", b"else", b"for", b"if", b"in", b"is", b"or"];

/// The open f-string whose text the parser is reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Quote {
    byte: u8,
    triple: bool,
    raw: bool,
}

impl Quote {
    fn width(self) -> usize {
        if self.triple { 3 } else { 1 }
    }

    fn closes_at(self, lexer: &dyn Lexer, at: usize) -> bool {
        (0..self.width()).all(|n| lexer.lookahead_n(at + n) == Some(self.byte))
    }

    fn encode(self) -> u8 {
        u8::from(self.byte == b'"') | u8::from(self.triple) << 1 | u8::from(self.raw) << 2
    }

    fn decode(bits: u8) -> Self {
        Self {
            byte: if bits & 1 == 0 { b'\'' } else { b'"' },
            triple: bits & 2 != 0,
            raw: bits & 4 != 0,
        }
    }
}

/// Reads line ends, indentation, soft keywords and f-string text.
#[derive(Debug, Clone, Default)]
pub struct PythonScanner {
    /// Indentation of each open block, in bytes. Python 3 refuses files where
    /// the width of a tab would change the block structure, so counting a tab
    /// as one byte gives the same blocks.
    indents: Vec<u16>,
    quotes: Vec<Quote>,
    /// Indentation of the next code if a backslash joins lines in front of it.
    /// Behind the backslash, the text no longer shows it.
    joined_indent: Option<u16>,
}

impl PythonScanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// The token for a change of indentation at the start of a line. It is empty
    /// and stands in front of any blank lines and comments.
    fn scan_indentation(
        &mut self,
        lexer: &dyn Lexer,
        valid: impl Fn(TokenType) -> bool,
    ) -> Option<ScanResult> {
        if lexer.column() != 0 && lexer.lookahead().is_some() {
            return None;
        }
        let Line {
            at: line, indent, ..
        } = next_line(lexer, 0);
        let indent = self.joined_indent.unwrap_or(indent);
        let current = self.indents.last().copied().unwrap_or(0);
        let at_end = lexer.lookahead_n(line).is_none();
        if indent > current && !at_end {
            if valid(TokenType::Indent) {
                self.indents.push(indent);
                return token(TokenType::Indent, 0);
            }
        } else if indent == current || !valid(TokenType::Dedent) {
            return None;
        } else {
            self.indents.pop();
            if indent <= self.indents.last().copied().unwrap_or(0) {
                return token(TokenType::Dedent, 0);
            }
        }
        // The line fits no open block.
        valid(TokenType::UnexpectedIndentation)
            .then(|| token(TokenType::UnexpectedIndentation, 0))
            .flatten()
    }

    /// The end of a logical line, `at` bytes ahead.
    fn scan_newline(&mut self, lexer: &mut dyn Lexer, at: usize, end: usize) -> Option<ScanResult> {
        let line = next_line(lexer, end);
        self.joined_indent = line.joined.then_some(line.indent);
        lexer.skip_bytes(at);
        token(TokenType::Newline, end)
    }

    fn scan_text(&self, lexer: &dyn Lexer, spec: bool) -> usize {
        let Some(&quote) = self.quotes.last() else {
            return 0;
        };
        let mut at = 0;
        while let Some(byte) = lexer.lookahead_n(at) {
            if quote.closes_at(lexer, at) {
                break;
            }
            let next = lexer.lookahead_n(at + 1);
            at += match byte {
                b'{' | b'}' if spec => break,
                b'{' | b'}' if next == Some(byte) => 2,
                b'{' | b'}' => break,
                b'\n' if !quote.triple => break,
                b'\\' => match next {
                    Some(b'{' | b'}') | None => 1,
                    Some(b'N') if !quote.raw && lexer.lookahead_n(at + 2) == Some(b'{') => {
                        named_character(lexer, at)
                    }
                    // A joined line may end in CR LF.
                    Some(b'\r') if lexer.lookahead_n(at + 2) == Some(b'\n') => 3,
                    Some(_) => 2,
                },
                _ => 1,
            };
        }
        at
    }
}

impl ExternalScanner for PythonScanner {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid_symbols: &[bool]) -> Option<ScanResult> {
        let valid = |token: TokenType| valid_symbols.get(token as usize) == Some(&true);

        // Text comes first because spaces and `#` belong to it.
        let spec = valid(TokenType::FStringSpecText);
        if spec || valid(TokenType::FStringText) || valid(TokenType::FStringEnd) {
            let length = self.scan_text(lexer, spec);
            if length > 0 && (spec || valid(TokenType::FStringText)) {
                let kind = if spec {
                    TokenType::FStringSpecText
                } else {
                    TokenType::FStringText
                };
                return token(kind, length);
            }
            let quote = *self.quotes.last()?;
            if !spec && quote.closes_at(lexer, 0) {
                self.quotes.pop();
                return token(TokenType::FStringEnd, quote.width());
            }
            return None;
        }

        if valid(TokenType::Newline) {
            let at = skip_blanks(lexer, 0);
            match lexer.lookahead_n(at) {
                Some(b'\n') => return self.scan_newline(lexer, at, at + 1),
                None => return self.scan_newline(lexer, at, at),
                _ => {}
            }
        }

        let indentation = [
            TokenType::Indent,
            TokenType::Dedent,
            TokenType::UnexpectedIndentation,
        ];
        if indentation.into_iter().any(valid)
            && let Some(found) = self.scan_indentation(lexer, valid)
        {
            return Some(found);
        }

        // A comment or a joined line is left to the generated lexer. The
        // scanner then runs again behind it.
        let mut start = skip_blanks(lexer, 0);
        while !valid(TokenType::Newline) && lexer.lookahead_n(start) == Some(b'\n') {
            start = skip_blanks(lexer, start + 1);
        }
        let mut lexed = None;
        if valid(TokenType::MatchKeyword) && starts_match(lexer, start) {
            lexed = Some((TokenType::MatchKeyword, 5));
        } else if valid(TokenType::WithParenthesesKeyword)
            && starts_parenthesized_with(lexer, start)
        {
            lexed = Some((TokenType::WithParenthesesKeyword, 4));
        } else if valid(TokenType::TypeKeyword) && starts_type_alias(lexer, start) {
            lexed = Some((TokenType::TypeKeyword, 4));
        } else if valid(TokenType::FStringStart)
            && let Some((quote, width)) = opening_quote(lexer, start)
        {
            self.quotes.push(quote);
            lexed = Some((TokenType::FStringStart, width));
        }
        let (kind, width) = lexed?;
        lexer.skip_bytes(start);
        token(kind, start + width)
    }

    fn serialize(&self, buffer: &mut Vec<u8>) {
        let joined = self
            .joined_indent
            .map_or(0, |indent| indent.saturating_add(1));
        buffer.extend_from_slice(&joined.to_le_bytes());
        buffer.push(u8::try_from(self.quotes.len()).unwrap_or(u8::MAX));
        buffer.extend(self.quotes.iter().map(|quote| quote.encode()));
        for indent in &self.indents {
            buffer.extend_from_slice(&indent.to_le_bytes());
        }
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        *self = Self::default();
        let &[low, high, quotes, ref rest @ ..] = buffer else {
            return;
        };
        self.joined_indent = u16::from_le_bytes([low, high]).checked_sub(1);
        let (quotes, indents) = rest.split_at(rest.len().min(usize::from(quotes)));
        self.quotes = quotes.iter().map(|&bits| Quote::decode(bits)).collect();
        self.indents = indents
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
    }
}

fn token(kind: TokenType, length: usize) -> Option<ScanResult> {
    Some(ScanResult {
        symbol: kind as u16,
        length,
    })
}

/// Skip spaces inside a line. A carriage return counts as one.
fn skip_blanks(lexer: &dyn Lexer, mut at: usize) -> usize {
    while matches!(
        lexer.lookahead_n(at),
        Some(b' ' | b'\t' | b'\r' | b'\x0b' | b'\x0c')
    ) {
        at += 1;
    }
    at
}

/// Width of a backslash that joins two lines, with the line end.
fn join_width(lexer: &dyn Lexer, at: usize) -> Option<usize> {
    if lexer.lookahead_n(at) != Some(b'\\') {
        return None;
    }
    match (lexer.lookahead_n(at + 1), lexer.lookahead_n(at + 2)) {
        (Some(b'\n'), _) => Some(2),
        (Some(b'\r'), Some(b'\n')) => Some(3),
        _ => None,
    }
}

/// Skip spaces inside a logical line, which can span joined lines.
fn skip_joined_blanks(lexer: &dyn Lexer, at: usize) -> usize {
    let mut at = skip_blanks(lexer, at);
    while let Some(width) = join_width(lexer, at) {
        at = skip_blanks(lexer, at + width);
    }
    at
}

fn skip_comment(lexer: &dyn Lexer, mut at: usize) -> usize {
    if lexer.lookahead_n(at) == Some(b'#') {
        while !matches!(lexer.lookahead_n(at), Some(b'\n') | None) {
            at += 1;
        }
    }
    at
}

/// A line with code.
struct Line {
    /// Offset of the first code byte, or of the end of the input.
    at: usize,
    /// Zero at the end of the input.
    indent: u16,
    /// A backslash joins lines in front of the code.
    joined: bool,
}

/// The first line with code. `at` must be the start of a line.
fn next_line(lexer: &dyn Lexer, mut at: usize) -> Line {
    loop {
        let mut indent = 0u16;
        // Like Python, count on across joined lines, but prefer the first
        // count in front of a backslash that is not zero.
        let mut before_join = 0;
        let mut joined = false;
        loop {
            match lexer.lookahead_n(at) {
                Some(b' ' | b'\t') => indent = indent.saturating_add(1),
                // Python restarts the count at a form feed.
                Some(b'\x0c') => indent = 0,
                Some(b'\r') => {}
                _ => {
                    let Some(width) = join_width(lexer, at) else {
                        break;
                    };
                    joined = true;
                    if before_join == 0 {
                        before_join = indent;
                    }
                    at += width;
                    continue;
                }
            }
            at += 1;
        }
        if before_join != 0 {
            indent = before_join;
        }
        at = skip_comment(lexer, at);
        match lexer.lookahead_n(at) {
            Some(b'\n') => at += 1,
            None => {
                return Line {
                    at,
                    indent: 0,
                    joined: false,
                };
            }
            Some(_) => return Line { at, indent, joined },
        }
    }
}

fn is_word(byte: Option<u8>) -> bool {
    byte.is_some_and(|byte| byte == b'_' || byte.is_ascii_alphanumeric() || !byte.is_ascii())
}

/// End of the word that starts at `at`, if its text is `word`.
fn word_end(lexer: &dyn Lexer, at: usize, word: &[u8]) -> Option<usize> {
    let end = at + word.len();
    (word
        .iter()
        .enumerate()
        .all(|(n, &byte)| lexer.lookahead_n(at + n) == Some(byte))
        && !is_word(lexer.lookahead_n(end)))
    .then_some(end)
}

/// `type` starts an alias only in front of a name.
fn starts_type_alias(lexer: &dyn Lexer, at: usize) -> bool {
    let Some(end) = word_end(lexer, at, b"type") else {
        return false;
    };
    let name = skip_joined_blanks(lexer, end);
    let first = lexer.lookahead_n(name);
    is_word(first)
        && !first.is_some_and(|byte| byte.is_ascii_digit())
        && word_end(lexer, name, b"not").is_none()
        && OPERATOR_WORDS
            .iter()
            .all(|word| word_end(lexer, name, word).is_none())
}

/// `match` starts a statement if its logical line ends in a colon and the
/// next line with code starts with `case`.
fn starts_match(lexer: &dyn Lexer, at: usize) -> bool {
    let Some(at) = word_end(lexer, at, b"match") else {
        return false;
    };
    let mut last = 0;
    let end = walk(lexer, at, |_, depth, byte| {
        if byte == b'\n' && depth == 0 {
            return false;
        }
        last = byte;
        true
    });
    end.is_some_and(|end| {
        let line = next_line(lexer, end + 1);
        last == b':' && word_end(lexer, line.at, b"case").is_some()
    })
}

/// `with (` starts a list of items if the closing parenthesis stands before
/// the colon and the content is not a single expression. Like Python, a list
/// without an alias counts too, unless it can only be a tuple or a generator.
fn starts_parenthesized_with(lexer: &dyn Lexer, at: usize) -> bool {
    let Some(at) = word_end(lexer, at, b"with") else {
        return false;
    };
    let open = skip_joined_blanks(lexer, at);
    if lexer.lookahead_n(open) != Some(b'(') {
        return false;
    }
    let (mut alias, mut comma, mut only_expression) = (false, false, false);
    // Each `lambda` owns the commas and stars up to its colon.
    let mut open_lambdas = 0usize;
    let mut element_start = true;
    let mut in_word = false;
    let close = walk(lexer, open, |at, depth, byte| {
        if depth == 0 && at != open {
            return false;
        }
        if depth == 1 && at != open {
            let word_start = !in_word && is_word(Some(byte));
            alias |= word_start && word_end(lexer, at, b"as").is_some();
            comma |= byte == b',' && open_lambdas == 0;
            only_expression |= element_start && byte == b'*'
                || word_start
                    && [b"for".as_slice(), b"yield"]
                        .iter()
                        .any(|word| word_end(lexer, at, word).is_some());
            if word_start && word_end(lexer, at, b"lambda").is_some() {
                open_lambdas += 1;
            } else if byte == b':' {
                if open_lambdas > 0 {
                    open_lambdas -= 1;
                } else {
                    only_expression |= lexer.lookahead_n(at + 1) == Some(b'=');
                }
            }
        }
        element_start = byte == b',' && open_lambdas == 0 || at == open;
        in_word = is_word(Some(byte)) && is_word(lexer.lookahead_n(at + 1));
        true
    });
    close.is_some_and(|close| {
        lexer.lookahead_n(skip_joined_blanks(lexer, close + 1)) == Some(b':')
            && (alias || comma && !only_expression)
    })
}

/// Visit the code bytes from `at` with their bracket depth, passing over
/// spaces, comments, joined lines, and the content of strings. A bracket has
/// the depth outside of it. Returns where `visit` stops the walk.
fn walk(
    lexer: &dyn Lexer,
    mut at: usize,
    mut visit: impl FnMut(usize, usize, u8) -> bool,
) -> Option<usize> {
    let mut depth = 0usize;
    loop {
        at = skip_comment(lexer, skip_blanks(lexer, at));
        let byte = lexer.lookahead_n(at)?;
        if matches!(byte, b')' | b']' | b'}') {
            depth = depth.checked_sub(1)?;
        }
        if (byte != b'\n' || depth == 0) && byte != b'\\' && !visit(at, depth, byte) {
            return Some(at);
        }
        if matches!(byte, b'(' | b'[' | b'{') {
            depth += 1;
        }
        at += match byte {
            b'\\' if lexer.lookahead_n(at + 1) == Some(b'\r') => 3,
            b'\\' => 2,
            b'\'' | b'"' => string_width(lexer, at, byte),
            _ => 1,
        };
    }
}

/// Bytes in the string whose opening quote is at `at`.
fn string_width(lexer: &dyn Lexer, at: usize, byte: u8) -> usize {
    let mut quote = Quote {
        byte,
        triple: true,
        raw: false,
    };
    quote.triple = quote.closes_at(lexer, at);
    let mut width = quote.width();
    while !quote.closes_at(lexer, at + width) {
        match lexer.lookahead_n(at + width) {
            None => return width,
            Some(b'\n') if !quote.triple => return width,
            Some(b'\\') => width += 2,
            Some(_) => width += 1,
        }
    }
    width + quote.width()
}

/// Bytes in `\N{NAME}`, or in the escape alone if the name does not end.
fn named_character(lexer: &dyn Lexer, at: usize) -> usize {
    let mut width = 3;
    loop {
        match lexer.lookahead_n(at + width) {
            Some(b'}') => return width + 1,
            Some(byte) if byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'-') => {
                width += 1;
            }
            _ => return 2,
        }
    }
}

/// The prefix and quote of an f-string or t-string, and their width.
fn opening_quote(lexer: &dyn Lexer, start: usize) -> Option<(Quote, usize)> {
    let (mut raw, mut formatted) = (false, false);
    let mut at = start;
    let byte = loop {
        let flag = match lexer.lookahead_n(at)? {
            b'r' | b'R' => &mut raw,
            b'f' | b'F' | b't' | b'T' => &mut formatted,
            byte @ (b'\'' | b'"') if formatted => break byte,
            _ => return None,
        };
        if std::mem::replace(flag, true) {
            return None;
        }
        at += 1;
    };
    let mut quote = Quote {
        byte,
        triple: true,
        raw,
    };
    quote.triple = quote.closes_at(lexer, at);
    Some((quote, at - start + quote.width()))
}
