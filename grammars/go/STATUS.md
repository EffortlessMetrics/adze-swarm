# adze-go

This advisory fixture parses everyday Go. Its support tier is described in
[the grammar catalog](../README.md) and
[the support matrix](../../docs/status/SUPPORT_TIERS.md).

## Tested syntax

- Packages, single and grouped imports, `const`, `var` and `type` declarations.
- Functions and methods with grouped, unnamed, variadic and named result
  parameters. Type parameters on types, functions and methods.
- Struct types with tags and embedded fields, interfaces with methods and type
  sets, and pointer, array, slice, map, channel and function types.
- Every statement except the empty one, including `if` and `switch` with an
  initializer, type switches, `select`, the three kinds of `for`, and labels.
- Every operator at its precedence level, calls, conversions, slices, type
  assertions, function literals and composite literals.
- Numbers in every base, imaginary numbers, runes, both kinds of string, and
  comments.

A line end separates statements only where a statement can end, so expressions
and argument lists can span lines.

`cargo test --locked -p adze-go` checks the typed tree. It parses the
[four source files](tests/fixtures) and compares each tree with the one that
Go's own parser builds, printed by
[`go_ast_outline.go`](tests/support/go_ast_outline.go). It also checks that
broken source is refused.

The same comparison was run once by hand, on 2026-12-27, over the 6,837 files of
the Go 1.27.5 standard library outside `testdata`. 6,827 parsed, and each of
those trees was identical to the tree from Go's parser. The two files that
declare a method with type parameters parse since then. The other eight are
refused for the first three limits below.

## Limits

- These forms are refused: an empty statement such as a lone `;`, and a label
  directly before a closing brace.
- Typed extraction stops at 256 nested values. A string built from hundreds of
  `+` terms reaches that limit.
- Some invalid programs are accepted. A list may end at a line break without its
  trailing comma. Keywords are recognized only where the grammar expects them,
  so `break break` and `const const x = 1` parse. There are no checks of names,
  types or assignment targets.
- A block comment that contains a line break does not end a statement.
- The grammar needs the `glr` feature, which is on by default. Where a list may
  end with an optional separator, one token does not tell the parser which rule
  applies.
