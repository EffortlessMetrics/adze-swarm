# Adze grammar examples

Parse a list such as `api:80, worker:8080` into Rust values. This example
checks the order of the entries, rejects missing punctuation and points to
a port that does not fit in a `u16`.

## Basic grammar structure

[Copy the complete grammar and tests](../tutorials/getting-started.md#parse-a-list-of-services)
after following the [library setup](../tutorials/getting-started.md#installation).
The same `build.rs` can generate both grammars. In your library directory,
run the following command to exercise just the service parser.

```bash
cargo test --lib service_tests
```

One grammar module has **one** `#[adze::language]` type. It determines what a
successful call to `services::parse` returns. Here `Services` is the root.
Each `Service` is an ordinary struct reached through `Services::entries`.

| Test | Input | What to check |
| --- | --- | --- |
| `parses_services` | `api:80, worker:8080` | Two entries in order, with numeric ports |
| `rejects_missing_separators` | `api:80 worker:8080` and `api 80` | Both calls return an error |
| `reports_port_overflow` | `api:65536` | The diagnostic selects the digits only |

## Leaf patterns

Read `Service` from top to bottom, in the same order as the input.

| Input | Declaration | Result |
| --- | --- | --- |
| `api` | `pattern` matches an ASCII identifier and `transform` copies its text | `name` owns the string `"api"` |
| `:` | `text` requires exactly this punctuation | The private `_colon: ()` keeps the syntax out of the application data |
| `80` | `pattern` matches decimal digits and `try_transform` calls `str::parse` | `port` holds the number `80` |

Use `transform` when every match has a value. Use `try_transform` when
conversion can fail. For `api:65536` the digits match, but the conversion
returns `ConversionFailed` over bytes `4..9`. To show the location to a user,
format `first.display_with_source(input)` using the same input you parsed.

The generated lexer compiles regular expressions that consume input and
use no anchors or word boundaries. If generation reports an unsupported
pattern, [check the reported token and its pattern](diagnostics-and-recovery.md#lexer-errors-during-generation).
For a keyword that can also start an identifier, see
[fixed tokens and identifiers](parser-cookbook.md#fixed-tokens-and-identifiers).

## Repetition and optionals

The `Vec<Service>` collects entries in source order. `repeat(non_empty = true)`
requires at least one. `delimited` places a comma between entries. The
`Whitespace` extra lets the user add spaces around the comma.

For an optional clause, see the [retry policy grammar](../../samples/config-dsl/src/lib.rs).
Its final field is `timeout: Option<Timeout>`. Omitting the clause yields
`None`. Writing `timeout=0;` yields a present timeout with zero seconds.
The grammar also shows how to skip `#` comments. Run the
[contract tests](../../samples/config-dsl/tests/contract.rs) from the Adze checkout.

```bash
cargo test --locked --manifest-path samples/config-dsl/Cargo.toml --test contract
```

## Enums and variants

Use a struct for a sequence such as `name:port`. Use an enum for alternatives.
In the [arithmetic grammar](../../examples/cookbook/src/lib.rs), `Expr` is the
root and its variants represent numbers, sums and products. `Box<Expr>`
keeps recursive operands a fixed size. `#[adze::prec_left(2)]` on multiplication
binds more tightly than `#[adze::prec_left(1)]` on addition. The tests check
the resulting tree for `1 + 2 * 3`.

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib arithmetic
```

## Complex grammars

- For a language with functions, statements and a full set of operators, run
  the [mini-language example](../../examples/comprehensive/README.md).
- For lists nested in a record, follow the [configuration recipe](parser-cookbook.md#object-like-records).
- For an editable application, start with the [configuration sample](../../samples/config-dsl/README.md).
- For syntax and source ranges even when typed conversion fails, use
  [`parse_document` and the diagnostics guide](diagnostics-and-recovery.md).
