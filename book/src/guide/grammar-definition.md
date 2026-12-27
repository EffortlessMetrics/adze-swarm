# Grammar definition

This chapter builds a parser for service names and port numbers. The input
`api:80, worker:8080` should yield two records. The parser should reject
`api:80 worker:8080` because the comma is missing and identify the exact
digits that overflow in `api:65536`.

## Grammar module

Create a library crate with `cargo new --lib service-list`. Follow the
[installation instructions](../getting-started/installation.md) for its
`Cargo.toml` and `build.rs`. Use the default `pure-rust` feature. Replace
`src/lib.rs` with this complete example, including the tests.

{{#include ../../../docs/tutorials/getting-started.md:services}}

From the library directory, run the tests.

```bash
cargo test --lib
```

All three should pass. In `parses_services`, change `worker:8080` to
`worker:443` in `input`. Run `cargo test --lib` to see the difference
between the new value and the expected one. Update the expected worker
port to `443` and run the tests again.

## Language root

Each `#[adze::grammar]` module defines a parser. Mark **one** type in the
module with `#[adze::language]`. Here `services::parse` returns a `Services`
value on success. It reaches `Service` through the `entries` field.

If generation reports a duplicate language root, remove the attribute from
the nested type. For two independent parsers, give each its own module,
grammar name and root. The [Getting Started tutorial](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/tutorials/getting-started.md)
shows a crate with two grammars.

## Node types

Read a struct's fields in input order. Each `Service` expects a name, a
colon and a port. A field of type `()` requires the token without storing
its text. The underscore in `_colon` follows the Rust convention for a
field the application does not read.

Use an enum when the parser should choose among alternatives. For example,
an expression can be a number, a sum or a product. See [operator precedence
and recursion](grammar_patterns.md#operator-precedence) for that grammar.

## Leaf nodes

A leaf matches one token. `text = ":"` matches the literal colon.
`pattern = r"[0-9]+"` accepts one or more ASCII digits. Raw Rust strings
keep regex escapes readable. A pattern must consume at least one byte, and
it can't use an anchor or a word boundary such as `$` or `\b`. If the
generator rejects a pattern, read the token name and original pattern in
the build output, then [change the token or split it into fields](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/diagnostics-and-recovery.md#lexer-errors-during-generation).

### Transformations

The port illustrates why matching a token and converting it are separate
steps. Both `80` and `65536` match the same digit pattern.

| Operation | When to use it | Example |
| --- | --- | --- |
| Extract a `String` | You want the matched text | A decimal number kept as text |
| `transform` | Every match can be converted | `s.to_owned()` for the name |
| `try_transform` | Conversion can return an error | `s.parse::<u16>()` for the port |

For `api:65536` the conversion error spans bytes `4..9`. This range is
half-open. The test uses it to slice exactly `"65536"`. To show the error
to a reader, use `first.display_with_source(input)` on the same source text.
An application that only needs typed values can use `parse`. A tool that
needs the syntax even if conversion fails can use `parse_document` and
then request the typed value separately.

## Repetitions

`Vec<Service>` holds the entries in source order. The `repeat` attribute
sets the minimum length and `delimited` describes the separator. Here
`non_empty = true` requires at least one entry. A comma separates two
records, so whitespace alone cannot separate them.

## Extra tokens

`Whitespace` is an extra. It can occur between tokens without becoming
another application field. In `parses_services`, `input.replace` adds spaces
around each colon and checks that the entries stay the same. Try adding
spaces around the comma in `input` too. Keep both ports unchanged. If you
edited the worker port above, the input is now `"api:80 , worker:443"`.
Run `cargo test --lib` again.
For line comments and an optional clause, continue to
[grammar design patterns](grammar_patterns.md#optional-and-vec-fields).

## Optional fields

Use `Option<T>` for a part that can be absent. Make `T` describe the entire
optional clause, including its punctuation, so the caller can distinguish
a missing clause from a present one with a zero or empty value. See the
[optional timeout example](grammar_patterns.md#optional-fields).

## Field names

A Rust field gives your application a name for a value. If a tool also
needs to locate a child by name in the syntax tree, see
[named syntax edges](grammar_patterns.md#field-names).

## Next steps

- [Grammar examples](../reference/grammar-examples.md) lists commands to
  run the checked-in grammars.
- [The cookbook](../cookbook.md) covers typed extraction, source ranges and
  diagnostics for real input.
