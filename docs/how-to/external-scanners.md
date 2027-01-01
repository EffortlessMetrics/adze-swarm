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
| Generated functions with `pure-rust`, with or without `glr` | Run a Rust scanner named in the grammar, a Tree-sitter C scanner from your crate, or a registered Rust scanner. See [Declare an external token](#declare-an-external-token-in-a-grammar). |
| Generated `parse()` with a Tree-sitter backend | Links a native scanner from your crate. See [Tree-sitter C scanners](#use-a-tree-sitter-c-scanner). |
| `adze::parser_v4::Parser`, built from an IR grammar and a parse table | Uses the scanner registered under the parser's language name. |
| `ExternalScannerRuntime`, for testing one scanner | Runs the scanner you pass to it. |

The scanner sample below is for `parser_v4`. A scanner for generated functions
follows slightly different rules, which the
[book](../../book/src/advanced/external-scanners.md#connect-a-rust-scanner)
lists.

`parser_v4` can't use a token of length zero. It drops the token and skips
one byte of input. A scanner that emits `INDENT` or `DEDENT` without
consuming any text therefore doesn't work there yet.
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
const COMMENT_SLOT: usize = 0;

/// Symbol ID of the same token in the grammar.
const COMMENT_ID: u16 = 2;

#[derive(Default)]
pub struct NestedComments;

impl ExternalScanner for NestedComments {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid_symbols: &[bool]) -> Option<ScanResult> {
        if valid_symbols.get(COMMENT_SLOT) != Some(&true) {
            return None;
        }
        let mut length = 0;
        let mut depth = 0;
        loop {
            // Peek first, so text that doesn't start a comment isn't consumed.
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
                    symbol: COMMENT_ID,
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

Four rules apply to a scanner for `parser_v4`.

- **Check `valid_symbols` first.** It has one entry for each external token,
  starting at index 0 in declaration order. An entry is `true` when the
  parser can use that token now. The runtime discards any other token.
- **Return the symbol ID as `symbol`.** The slot and the ID are different
  numbers. The parser compares `symbol` to the grammar's IDs and ignores the
  token if it doesn't match. `length` is the number of bytes in the token and
  must be greater than zero.
- **Return `None` when the text doesn't match.** Use `lookahead_n` to look
  further ahead without consuming input. A scan can also fail after it has
  advanced: this sample reaches the end of an unfinished comment first.
  `parser_v4` then continues from where the scan began.
  `ExternalScannerRuntime` doesn't move the lexer back, so discard that lexer
  or restore its position yourself.
- **Save everything you remember.** `ExternalScannerRuntime` calls
  `deserialize` before each scan and `serialize` after an accepted token. `parser_v4` calls neither. It keeps one scanner for the life of the
  parser, so state from a failed scan or an earlier input stays in it. A
  scanner that remembers something needs a new parser for each input.

## Test it alone

Implement `Lexer` over a byte slice and run the scanner through
`ExternalScannerRuntime`. This checks the scanner's own logic. It can't show
that the scanner fits your grammar: this runtime also accepts a slot number
in `symbol`, and `parser_v4` doesn't. Test the registered scanner too.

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
        let mut runtime = ExternalScannerRuntime::new(vec![2]);
        let mut lexer = Bytes { input: input.as_bytes(), position: 0 };
        let valid: HashSet<u16> = valid.iter().copied().collect();
        runtime.scan(&mut NestedComments, &mut lexer, &valid)
    }

    #[test]
    fn nested_comment_is_one_token() {
        assert_eq!(scan("(* a (* b *) c *) d", &[2]), Some((2, 17)));
    }

    #[test]
    fn unfinished_or_missing_comment_is_refused() {
        assert_eq!(scan("(* a (* b *)", &[2]), None);
        assert_eq!(scan("a (* b *)", &[2]), None);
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

Then parse with it. This grammar accepts a word followed by one comment. It
needs `adze-ir` and `adze-glr-core` as dependencies, at the same version as
`adze`.

```rust
#[cfg(test)]
mod registered_comment_tests {
    use super::{COMMENT_ID, register_nested_comments};
    use adze::parser_v4::Parser;
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::builder::GrammarBuilder;

    #[test]
    fn registered_scanner_supplies_the_comment() {
        register_nested_comments();
        let mut grammar = GrammarBuilder::new("ocaml_like")
            .token("word", "word")
            .external("comment")
            .rule("source", vec!["word", "comment"])
            .start("source")
            .build();
        // The scanner's constant must be this grammar's ID for the token.
        assert_eq!(grammar.externals[0].symbol_id.0, COMMENT_ID);

        grammar.normalize();
        let sets = FirstFollowSets::compute_normalized(&mut grammar).unwrap();
        let table = build_lr1_automaton(&grammar, &sets).unwrap();
        let mut parser = Parser::new(grammar, table, "ocaml_like".to_owned());

        let source = "word(* a (* b *) c *)";
        let (root, errors) = parser.parse_tree_with_error_count(source).unwrap();
        assert_eq!(errors, 0);
        let comment = &root.children[1];
        assert_eq!(comment.symbol.0, COMMENT_ID);
        assert_eq!(&source[comment.start_byte..comment.end_byte], "(* a (* b *) c *)");

        let (_, errors) = parser.parse_tree_with_error_count("word(* a").unwrap();
        assert!(errors > 0);
    }
}
```

The ID depends on the order in which the grammar creates its symbols. Keep the
assertion, so that a grammar change fails there and not as a parse error.

## Declare an external token in a grammar

Put `#[adze::external]` on a unit struct inside the grammar module. The
attribute takes no arguments.

```rust,ignore
#[adze::external]
pub struct Indent;
```

Use the type as a field in your rules, then name a Rust scanner in the same
module:

```rust,ignore
#[adze::external_scanner]
type Scanner = crate::scanner::Indentation;
```

In generated functions the scanner sets `ScanResult::symbol` to the token's
slot in declaration order, not to a symbol ID. A length of zero is allowed.
The parser saves the scanner's state after each token and restores it before
each scan. The
[native fixture](../../tool/tests/fixtures/external_scanners/native.rs) has a
complete indentation scanner and grammar.

Without an `external_scanner` item, the build looks for a
[C scanner](#use-a-tree-sitter-c-scanner). If there is none, the parser uses
the Rust scanner registered under the grammar's name.

A token that a rule uses can't also be `#[adze::extra]`. The build reports an
error.

The [external word example](../../example/src/external_word_example.rs)
declares three such tokens and has no scanner, so no input can produce them.
It tests how the `pure-rust` parser reports bad input around them.

## Use a Tree-sitter C scanner

Every backend compiles and links the scanner it finds at one of these paths
in your crate:

- `src/scanner.c`, `src/scanner.cc` or `src/scanner.cpp`
- the same file names in `src/scanner/`

Write it as an ordinary Tree-sitter scanner. Its five functions start with
`tree_sitter_<grammar name>_external_scanner_`, and tokens use the slot
numbers from the grammar's declaration order. No registration is needed.

One crate has one such file. The `pure-rust` backend uses it only for the
grammar whose function names it contains, directly or in a file it includes.
A Tree-sitter backend gives it to every grammar in the crate, so give each
grammar with a scanner its own crate there.

## Scanners and threads

A generated parser creates a scanner for each parse and drops it at the end, so
many threads can parse at once. The scanner's code can therefore run on several
threads at the same time, each with its own instance:

- Keep all state in the instance. In C, that is the payload that `create` returns.
  A `static` variable that the scanner changes is shared by all parses. That is a
  data race, and it also leaks state from one file into the next.
- Free in `destroy` everything that the instance owns.
- `adze::scanner_registry` is shared by the whole program. It keeps one scanner type
  or set of callbacks for each grammar name, and each parse creates its own instance
  from it. Register scanners before the first parse, and give two
  grammars with registered scanners different names.

## Register a C scanner

`adze::scanner_registry::register_c_scanner` takes five callbacks in a
`TSExternalScannerData`, and the symbol ID of each external token. It has the
same reach as the Rust registry. The callback returns the slot number, and the
registry changes it to the ID.

**An ordinary Tree-sitter scanner doesn't work here.** Adze passes its own
`TSLexer`, which reads bytes and has a different memory layout. For example,
`lookahead` is a function in Adze and a field in Tree-sitter. The function
signatures can look the same while the scanner reads the wrong memory. Write
the callbacks for the layout in
[`external_scanner_ffi`](../../runtime/src/external_scanner_ffi.rs), or put an
adapter between the two. The callbacks run as unsafe foreign code. The
[black-box tests](../../runtime/tests/external_scanner_blackbox.rs) show
complete callbacks and the lexer they receive.

To use a Tree-sitter scanner unchanged, let the build
[compile it](#use-a-tree-sitter-c-scanner).

## Troubleshoot a scanner

| Observation | What to check |
| --- | --- |
| The scanner never runs | For a C scanner, check the file's path and function names. For generated functions with a registered scanner, compare the registered name to the grammar's name. With `parser_v4::Parser`, compare the registered name to the parser's language name. |
| The scanner runs and the parser ignores the token | With `parser_v4`, a Rust scanner must return the symbol ID from the grammar, and a `length` greater than zero. Generated functions expect the slot in `valid_symbols`. |
| The standalone test passes and the registered parse fails | The scanner may return the slot. `ExternalScannerRuntime` accepts it and `parser_v4` doesn't. |
| A token is recognized once and then missed | With `parser_v4`, look for state left from an earlier scan. With `ExternalScannerRuntime`, check that `deserialize` restores every field that `serialize` wrote. |
| The next token starts in the wrong place | `length` counts bytes from where the scan began, including bytes passed to `skip_bytes`. |

## Run the checks

```bash
cargo test --locked -p adze-tool --test external_scanners
cargo test --locked -p adze --test external_scanner_valid_symbols_dispatch_test
cargo test --locked -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_parser_with_external_scanner -- --exact
cargo test --locked -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_external_scanner_rejects_token_not_in_valid_symbols -- --exact
cargo test --locked -p adze --features "pure-rust,external_scanners" parser_v4::tests::test_external_scanner_parse_document_bad_input_returns_diagnostic_document -- --exact
```
