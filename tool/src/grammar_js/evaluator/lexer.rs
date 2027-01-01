//! Tokens of the JavaScript subset accepted by the grammar evaluator.

use anyhow::{Context, Result, bail};
use std::rc::Rc;

/// Nested template literals recurse through the lexer.
const MAX_TEMPLATE_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum TokenKind {
    Ident(Rc<str>),
    Number(f64),
    Str(Rc<str>),
    Regex {
        source: Rc<str>,
        flags: Rc<str>,
    },
    /// Literal chunks surround the substitutions, so there is always one
    /// more chunk than there are substitutions.
    Template {
        chunks: Vec<Rc<str>>,
        substitutions: Vec<Vec<Token>>,
    },
    Punct(&'static str),
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Token {
    pub(super) kind: TokenKind,
    pub(super) line: usize,
    /// A line terminator before this token permits an omitted semicolon.
    pub(super) after_newline: bool,
}

// Longest spelling first, so a prefix never wins over the full operator.
const PUNCTUATION: &[&str] = &[
    "...", "===", "!==", "**=", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--",
    "+=", "-=", "*=", "/=", "%=", "**", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-",
    "*", "/", "%", "!", "?", ":", "=", ".", "&", "|", "^", "~",
];

pub(super) fn is_line_terminator(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_identifier_start(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphabetic()
}

fn is_identifier_part(ch: char) -> bool {
    is_identifier_start(ch)
        || ch.is_numeric()
        || matches!(ch, '\u{200C}' | '\u{200D}')
        || (!ch.is_ascii() && unicode_normalization::char::is_combining_mark(ch))
}

/// Whether the next token is the literal of a `String.raw` template.
fn follows_string_raw(tokens: &[Token]) -> bool {
    let word = |token: &Token, word: &str| matches!(&token.kind, TokenKind::Ident(name) if &**name == word);
    matches!(
        tokens,
        [.., object, dot, tag]
            if word(object, "String") && dot.kind == TokenKind::Punct(".") && word(tag, "raw")
    )
}

pub(super) fn tokenize(source: &str) -> Result<Vec<Token>> {
    let mut lexer = Lexer {
        rest: source,
        line: 1,
        depth: 0,
    };
    lexer.tokens(false)
}

struct Lexer<'a> {
    rest: &'a str,
    line: usize,
    depth: usize,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let mut chars = self.rest.chars();
        let ch = chars.next()?;
        self.rest = chars.as_str();
        // CRLF is one line. The LF half advances the counter.
        if is_line_terminator(ch) && !(ch == '\r' && self.rest.starts_with('\n')) {
            self.line += 1;
        }
        Some(ch)
    }

    /// Read up to the end of the source, or up to the `}` that closes a
    /// template substitution.
    fn tokens(&mut self, substitution: bool) -> Result<Vec<Token>> {
        let mut tokens: Vec<Token> = Vec::new();
        let mut braces = 0usize;
        loop {
            let after_newline = self.skip_trivia()?;
            let line = self.line;
            let mut push = |kind| {
                tokens.push(Token {
                    kind,
                    line,
                    after_newline,
                })
            };
            let Some(ch) = self.peek() else {
                if substitution {
                    bail!("line {line}: unterminated template substitution");
                }
                push(TokenKind::End);
                return Ok(tokens);
            };
            if substitution && ch == '}' && braces == 0 {
                self.bump();
                push(TokenKind::End);
                return Ok(tokens);
            }
            let kind = if is_identifier_start(ch) {
                self.identifier()
            } else if ch.is_ascii_digit()
                || (ch == '.' && self.rest.chars().nth(1).is_some_and(|c| c.is_ascii_digit()))
            {
                self.number()?
            } else if ch == '"' || ch == '\'' {
                self.string(ch)?
            } else if ch == '`' {
                self.template(follows_string_raw(&tokens))?
            } else if ch == '/' && regex_allowed(tokens.last()) {
                self.regex()?
            } else {
                // `a?.5:1` is a condition and a number.
                let next = self.rest.chars().nth(2);
                let number = next.is_some_and(|next| next.is_ascii_digit());
                let Some(punct) = PUNCTUATION
                    .iter()
                    .find(|p| self.rest.starts_with(**p) && (**p != "?." || !number))
                else {
                    bail!("line {line}: unexpected character {ch:?}");
                };
                match *punct {
                    "{" => braces += 1,
                    "}" => braces = braces.saturating_sub(1),
                    _ => {}
                }
                for _ in punct.chars() {
                    self.bump();
                }
                TokenKind::Punct(punct)
            };
            tokens.push(Token {
                kind,
                line,
                after_newline,
            });
        }
    }

    fn skip_trivia(&mut self) -> Result<bool> {
        let start = self.line;
        loop {
            if self.rest.starts_with("//") || self.rest.starts_with("#!") {
                while self.peek().is_some_and(|ch| !is_line_terminator(ch)) {
                    self.bump();
                }
            } else if self.rest.starts_with("/*") {
                let line = self.line;
                self.bump();
                self.bump();
                while !self.rest.starts_with("*/") {
                    if self.bump().is_none() {
                        bail!("line {line}: unterminated comment");
                    }
                }
                self.bump();
                self.bump();
            } else if self
                .peek()
                .is_some_and(|ch| ch.is_whitespace() || ch == '\u{FEFF}')
            {
                self.bump();
            } else {
                return Ok(self.line > start);
            }
        }
    }

    fn identifier(&mut self) -> TokenKind {
        let mut name = String::new();
        while let Some(ch) = self.peek().filter(|&ch| is_identifier_part(ch)) {
            name.push(ch);
            self.bump();
        }
        TokenKind::Ident(name.into())
    }

    fn number(&mut self) -> Result<TokenKind> {
        let line = self.line;
        let mut text = String::new();
        while let Some(ch) = self.peek() {
            let exponent_sign = matches!(ch, '+' | '-')
                && text.ends_with(['e', 'E'])
                && !text.starts_with("0x")
                && !text.starts_with("0X");
            if !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_') || exponent_sign) {
                break;
            }
            text.push(ch);
            self.bump();
        }
        let digits = text.replace('_', "").to_ascii_lowercase();
        if digits.starts_with('0') && digits.chars().nth(1).is_some_and(|c| c.is_ascii_digit()) {
            bail!("line {line}: octal numbers are not supported");
        }
        let radix = |prefix: &str, radix| {
            digits
                .strip_prefix(prefix)
                .map(|value| u32::from_str_radix(value, radix).map(f64::from).ok())
        };
        radix("0x", 16)
            .or_else(|| radix("0o", 8))
            .or_else(|| radix("0b", 2))
            .unwrap_or_else(|| {
                let numeric = digits
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '+' | '-'));
                numeric.then(|| digits.parse().ok()).flatten()
            })
            .filter(|value: &f64| value.is_finite())
            .map(TokenKind::Number)
            .with_context(|| format!("line {line}: unsupported number literal {text:.96}"))
    }

    fn string(&mut self, quote: char) -> Result<TokenKind> {
        let line = self.line;
        self.bump();
        let mut value = String::new();
        loop {
            match self.bump() {
                Some(ch) if ch == quote => return Ok(TokenKind::Str(value.into())),
                Some('\\') => self.escape(&mut value)?,
                Some(ch) if !matches!(ch, '\n' | '\r') => value.push(ch),
                _ => bail!("line {line}: unterminated string"),
            }
        }
    }

    fn escape(&mut self, value: &mut String) -> Result<()> {
        let line = self.line;
        let ch = self
            .bump()
            .with_context(|| format!("line {line}: unterminated escape"))?;
        let decoded = match ch {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'b' => '\u{8}',
            'f' => '\u{C}',
            'v' => '\u{B}',
            '0' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => '\0',
            '0'..='9' => bail!("line {line}: octal escapes are not supported"),
            'x' => self.code_point(2, line)?,
            'u' if self.peek() == Some('{') => {
                self.bump();
                let (digits, rest) = self
                    .rest
                    .split_once('}')
                    .with_context(|| format!("line {line}: unterminated unicode escape"))?;
                self.rest = rest;
                decode(digits, line)?
            }
            'u' => {
                let high = self.hex(4, line)?;
                if (0xD800..0xDC00).contains(&high) && self.rest.starts_with("\\u") {
                    self.bump();
                    self.bump();
                    let low = self.hex(4, line)?;
                    char::decode_utf16([high, low].map(|unit| unit as u16))
                        .next()
                        .and_then(Result::ok)
                } else {
                    char::from_u32(high)
                }
                .with_context(|| format!("line {line}: invalid unicode escape"))?
            }
            // A line continuation contributes no text.
            '\r' if self.peek() == Some('\n') => {
                self.bump();
                return Ok(());
            }
            ch if is_line_terminator(ch) => return Ok(()),
            ch => ch,
        };
        value.push(decoded);
        Ok(())
    }

    fn code_point(&mut self, length: usize, line: usize) -> Result<char> {
        char::from_u32(self.hex(length, line)?)
            .with_context(|| format!("line {line}: invalid character escape"))
    }

    fn hex(&mut self, length: usize, line: usize) -> Result<u32> {
        let (digits, rest) = self
            .rest
            .split_at_checked(length)
            .with_context(|| format!("line {line}: incomplete character escape"))?;
        self.rest = rest;
        parse_hex(digits, line)
    }

    /// Read a template literal, with its escapes kept as written if it is `raw`.
    fn template(&mut self, raw: bool) -> Result<TokenKind> {
        let line = self.line;
        if self.depth >= MAX_TEMPLATE_DEPTH {
            bail!("line {line}: template literals nest more than {MAX_TEMPLATE_DEPTH} levels");
        }
        self.depth += 1;
        self.bump();
        let mut chunks = Vec::new();
        let mut substitutions = Vec::new();
        let mut chunk = String::new();
        loop {
            if self.rest.starts_with("${") {
                self.bump();
                self.bump();
                chunks.push(std::mem::take(&mut chunk).into());
                substitutions.push(self.tokens(true)?);
                continue;
            }
            match self.bump() {
                Some('`') => break,
                Some('\\') if raw => {
                    chunk.push('\\');
                    chunk.extend(self.bump());
                }
                Some('\\') => self.escape(&mut chunk)?,
                Some(ch) => chunk.push(ch),
                None => bail!("line {line}: unterminated template literal"),
            }
        }
        self.depth -= 1;
        chunks.push(chunk.into());
        Ok(TokenKind::Template {
            chunks,
            substitutions,
        })
    }

    fn regex(&mut self) -> Result<TokenKind> {
        let line = self.line;
        self.bump();
        let mut source = String::new();
        let mut class = false;
        loop {
            let ch = self
                .bump()
                .filter(|&ch| !is_line_terminator(ch))
                .with_context(|| format!("line {line}: unterminated regular expression"))?;
            match ch {
                '/' if !class => break,
                '[' => class = true,
                ']' => class = false,
                '\\' => {
                    source.push(ch);
                    let escaped = self
                        .bump()
                        .filter(|&ch| !is_line_terminator(ch))
                        .with_context(|| format!("line {line}: unterminated regular expression"))?;
                    source.push(escaped);
                    continue;
                }
                _ => {}
            }
            source.push(ch);
        }
        let TokenKind::Ident(flags) = self.identifier() else {
            bail!("line {line}: invalid regular expression flags");
        };
        Ok(TokenKind::Regex {
            source: source.into(),
            flags,
        })
    }
}

fn parse_hex(digits: &str, line: usize) -> Result<u32> {
    // `from_str_radix` also accepts a sign, which is not a JavaScript escape.
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("line {line}: invalid character escape");
    }
    u32::from_str_radix(digits, 16).with_context(|| format!("line {line}: invalid escape"))
}

fn decode(digits: &str, line: usize) -> Result<char> {
    char::from_u32(parse_hex(digits, line)?)
        .with_context(|| format!("line {line}: invalid unicode escape"))
}

/// A slash after a complete operand divides. Anywhere else it opens a regex.
/// `of` is an ordinary name here, because no loop can iterate over a regex.
/// A regex statement directly after a control header or a block is the one
/// form this misreads. It then fails to parse instead of changing meaning.
fn regex_allowed(previous: Option<&Token>) -> bool {
    match previous.map(|token| &token.kind) {
        None => true,
        Some(TokenKind::Ident(name)) => matches!(
            &**name,
            "return" | "typeof" | "case" | "in" | "throw" | "new" | "void" | "else"
        ),
        Some(TokenKind::Punct(punct)) => !matches!(*punct, ")" | "]" | "}" | "++" | "--"),
        Some(_) => false,
    }
}
