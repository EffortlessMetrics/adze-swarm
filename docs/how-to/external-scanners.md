# Write an external scanner

An external scanner is Rust or C code that recognizes a token a regular
expression can't. Nested comments need one because the scanner must count
how many are open. Indentation needs one because a block ends at a column
the scanner has to remember.

> **Status:** Experimental. See the
> [support tiers](../status/SUPPORT_TIERS.md) for the tested scope. The
> scanner API can change.

## What is connected today

Check this table before you design a grammar around a scanner.

| Path | External scanners |
| --- | --- |
| Generated `grammar::parse()` and `grammar::parse_document()` | **Not connected.** `#[adze::external]` declares the token and its place in the parse table. The generated language contains no scanner callbacks, and the generated functions never read the scanner registry. |
| `adze::parser_v4::Parser`, built from an IR grammar and a parse table | Uses the scanner registered under the parser's language name. |
| `ExternalScannerRuntime`, for testing one scanner | Runs the scanner you pass to it. |

The registry path also refuses a token of length zero. A scanner that emits
`INDENT` or `DEDENT` without consuming any text gets no token, so an
indentation scanner written that way does not work through it yet.
Branch-local scanner state is tracked in
[#931](https://github.com/EffortlessMetrics/adze-swarm/issues/931).

If a token depends only on the text at the current position, use an ordinary
[`leaf`](../reference/api.md#grammar-attributes). It works on every path.

## Write the scanner

This scanner reads OCaml-style comments, which can contain other comments.
Enable the `external_scanners` feature on `adze` to compile it.

```rust
use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

/// Position of the comment token in the grammar's list of external tokens.
const COMMENT: usize = 0;

#[derive(Default)]
pub struct NestedComments;

impl ExternalScanner for NestedComments {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid_symbols: &[bool]) -> Option<ScanResult> {
        if valid_symbols.get(COMMENT) != Some(&true) {
            return None;
        }
        let mut length = 0;
        let mut depth = 0;
        loop {
            // Peek before advancing, so a failed match consumes nothing.
            let step = match (lexer.lookahead(), lexer.lookahead_n(1)) {
                (Some(b'('), Some(b'*')) => {
                    depth += 1;
                    2
                }
                (Some(b'*'), Some(b')')) if depth > 0 => {
                    depth -= 1;
                    2
                }
                (Some(_), _) if depth > 0 => 1,
                _ => return None,
            };
            lexer.advance(step);
            length += step;
            if depth == 0 {
                lexer.mark_end();
                return Some(ScanResult {
                    symbol: COMMENT as u16,
                    length,
                });
            }
        }
    }

    // This scanner remembers nothing between tokens.
    fn serialize(&self, _buffer: &mut Vec<u8>) {}
    fn deserialize(&mut self, _buffer: &[u8]) {}
}
```

Four rules apply to every scanner.

- **Check `valid_symbols` first.** It has one entry for each external token,
  starting at index 0 in declaration order. An entry is `true` when the
  parser can use that token now. The runtime discards any other token.
- **Return the index as `symbol`.** `length` is the number of bytes in the
  token and must be greater than zero.
- **Return `None` when the text doesn't match.** Use `lookahead_n` to look
  further ahead without consuming input.
- **Save everything you remember.** The runtime calls `deserialize` before
  each scan and `serialize` after each accepted token. State that you leave
  out of the buffer can leak from one attempt into the next. `deserialize`
  must also reset the scanner when the buffer is empty, which is how a new
  parse starts.

## Test it alone

Implement `Lexer` over a byte slice and run the scanner through
`ExternalScannerRuntime`. It applies the same checks for valid tokens and
length as the registry path. Here the token has symbol ID 40.

```rust
#[cfg(test)]
mod nested_comment_tests {
    use super::NestedComments;
    use adze::external_scanner::{ExternalScannerRuntime, Lexer};
    use std::collections::HashSet;

    struct Bytes<'a> {
        input: &'a [u8],
        position: usize,
    }

    impl Lexer for Bytes<'_> {
        fn lookahead(&self) -> Option<u8> {
            self.lookahead_n(0)
        }
        fn lookahead_n(&self, n: usize) -> Option<u8> {
            self.input.get(self.position + n).copied()
        }
        fn advance(&mut self, n: usize) {
            self.position = (self.position + n).min(self.input.len());
        }
        fn mark_end(&mut self) {}
        fn column(&self) -> usize {
            self.position
        }
        fn is_eof(&self) -> bool {
            self.position >= self.input.len()
        }
    }

    fn scan(input: &str, valid: &[u16]) -> Option<(u16, usize)> {
        let mut runtime = ExternalScannerRuntime::new(vec![40]);
        let mut lexer = Bytes { input: input.as_bytes(), position: 0 };
        let valid: HashSet<u16> = valid.iter().copied().collect();
        runtime.scan(&mut NestedComments, &mut lexer, &valid)
    }

    #[test]
    fn nested_comment_is_one_token() {
        assert_eq!(scan("(* a (* b *) c *) d", &[40]), Some((0, 17)));
    }

    #[test]
    fn unfinished_or_missing_comment_is_refused() {
        assert_eq!(scan("(* a (* b *)", &[40]), None);
        assert_eq!(scan("a (* b *)", &[40]), None);
    }

    #[test]
    fn comment_is_refused_where_the_parser_cannot_use_it() {
        assert_eq!(scan("(* a *)", &[]), None);
    }
}
```

## Register it

Registration makes a scanner available to `parser_v4::Parser`. Use the
language name that you pass to the parser. The scanner type needs `Default`
because the registry creates a new one for each parser.

```rust
pub fn register_nested_comments() {
    adze::scanner_registry::register_rust_scanner::<NestedComments>("ocaml_like");
}
```

The [parser tests](../../runtime/src/parser_v4.rs) build a grammar with an
external token, register a scanner and parse with it. See
`test_parser_with_external_scanner`.

## Declare an external token in a grammar

Put `#[adze::external]` on a unit struct inside the grammar module. The
attribute takes no arguments.

```rust,ignore
#[adze::external]
pub struct Indent;
```

The [external word example](../../example/src/external_word_example.rs)
declares three such tokens. Because generated parsers have no scanner
callbacks yet, no input can produce them. The example tests how the parser
reports bad input around them.

## Use a C scanner

`adze::scanner_registry::register_c_scanner` accepts the five callbacks of a
Tree-sitter scanner in a `TSExternalScannerData`. It has the same reach as
the Rust registry. The callbacks run as unsafe foreign code, so check the
function signatures in [`external_scanner_ffi`](../../runtime/src/external_scanner_ffi.rs)
against the scanner you link. The [black-box tests](../../runtime/tests/external_scanner_blackbox.rs)
show complete callbacks and the lexer they receive.

## Troubleshoot a scanner

| Observation | What to check |
| --- | --- |
| The scanner never runs | The generated `parse()` doesn't call scanners. With `parser_v4::Parser`, compare the registered name to the parser's language name. |
| The scanner runs and the parser ignores the token | Compare `symbol` to the index in `valid_symbols`. Check that `length` is greater than zero. |
| A token is recognized once and then missed | Check that `deserialize` restores every field that `serialize` wrote. |
| The next token starts in the wrong place | `length` counts bytes from where the scan began, including bytes passed to `skip_bytes`. |

## Run the checks

```bash
cargo test --locked -p adze --test external_scanner_valid_symbols_dispatch_test
cargo test --locked -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_parser_with_external_scanner -- --exact
cargo test --locked -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_external_scanner_rejects_token_not_in_valid_symbols -- --exact
cargo test --locked -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_external_scanner_parse_document_bad_input_returns_diagnostic_document -- --exact
```
