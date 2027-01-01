# External Scanners

A scanner can remember information between tokens. An indentation scanner,
for example, needs to remember earlier indentation levels to decide where
a block ends. Start with an [ordinary leaf rule](../guide/grammar-definition.md#leaf-nodes)
if a token depends only on the text at the current position.

External scanners are experimental, and their API can change.

## Connect a Rust scanner

Declare each token as a unit struct, use it in your rules, and name the
scanner in the same grammar module:

```rust,ignore
#[adze::grammar("blocks")]
pub mod grammar {
    #[adze::external_scanner]
    type Scanner = crate::scanner::Indentation;

    #[adze::external]
    pub struct Newline;
    #[adze::external]
    pub struct Indent;
    #[adze::external]
    pub struct Dedent;

    // ... rules with fields of these types
}
```

`parse()` and `parse_document()` then run the scanner. The
[Rust scanner sample](https://github.com/EffortlessMetrics/adze-swarm/blob/main/tool/tests/fixtures/external_scanners/native.rs)
is a complete indentation scanner and grammar.

The type needs `Default` and
[`ExternalScanner`](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/external_scanner/types.rs).

- `scan` runs before the lexer, and before whitespace is skipped. It runs
  again after each comment or other extra, and at the end of the input. In an
  imported grammar it does not run again after whitespace, as in Tree-sitter.
- `valid_symbols` has one entry per external token, in declaration order.
  Set `ScanResult::symbol` to an index into it.
- `ScanResult::length` counts bytes from where the scan began. Zero is
  allowed, so a scanner can look ahead and then report an indent or an
  omitted semicolon without consuming anything.
- `skip_bytes` moves the start of the token. `advance` does not.
- `mark_end` has no effect here. `length` alone sets the end of the token.
- `column` counts bytes from the start of the line. `get_column` in a
  Tree-sitter C scanner counts characters, so a port of one gives other
  columns after a character such as `é`.
- Return `None` to let the lexer read the same position.
- `serialize` must write everything the scanner remembers, in at most 1024
  bytes. The parser restores that state before each scan. An ambiguous parse
  keeps one state for each alternative.
- A scanner must not panic. A panic stops the process.

An external token that no rule uses can appear between any other tokens. A
token that a rule uses can't also be `#[adze::extra]`: the build reports an
error.

If a grammar has no `external_scanner` item, the parser looks for a scanner
that the application registered under the grammar's name with
`adze::scanner_registry::register_rust_scanner`.

## Use a Tree-sitter C scanner

Put the scanner at `src/scanner.c`, `src/scanner.cc` or `src/scanner.cpp`, or
under one of those names in `src/scanner/`. Every backend compiles and links it.
Its functions start with `tree_sitter_<grammar name>_external_scanner_`, and
its token enum follows the declaration order of the external tokens. A Rust
scanner named in the grammar takes precedence in the pure-Rust backend.

## Check what the dispatcher rejects

`ExternalScannerRuntime` runs one scanner outside a parser. To see how it
checks a scanner's answer, run the
[dispatch tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/external_scanner_valid_symbols_dispatch_test.rs)
from the Adze checkout.

```sh
cargo test --locked -p adze --test external_scanner_valid_symbols_dispatch_test
```

## Read the two cases

The test grammar has two external symbols, `10` and `11`. The second
entry is at index `1`. The runtime passes a `valid_symbols` slice to the
scanner to tell it which entries the current parser state can accept.

| Allowed symbol | Scanner behavior | Runtime result |
| --- | --- | --- |
| `10` | The scanner ignores the mask and returns index `1`. | `None` |
| `11` | The scanner checks `valid_symbols[1]` and returns index `1` with length `2`. | `Some((1, 2))` |

If a scanner returns nothing for input you expect it to accept, inspect
the mask and the reported token length first. Unlike a generated parser,
this runtime also rejects a match of length zero.
