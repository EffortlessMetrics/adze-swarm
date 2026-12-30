# Grammar design patterns

Start with a short input and the Rust value you want for it. Choose a
struct for a sequence, an enum for a choice, `Option<T>` for an optional
part and `Vec<T>` for a list. This chapter uses complete grammars from the
repository. Run the commands from the checkout root. To experiment in
your own library, use the [setup instructions](../getting-started/installation.md)
and put one example at a time in `src/lib.rs`.

## Operator precedence

An expression like `1 + 2 * 3` needs a rule for which operator groups
first. Give multiplication the higher precedence. The [cookbook](../cookbook.md)
tests both the resulting tree and the evaluated value, `7`.

```rust
{{#include ../../../examples/cookbook/src/lib.rs:arithmetic}}
```

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib arithmetic
```

Reading the expected tree from the outside in, the outer variant is
`Add`. Its right operand is `Mul` with operands `2` and `3`. Checking this
structure catches mistakes that an evaluation alone can miss.

## Associativity

Precedence resolves different operator levels. Associativity determines
how to group operators at the same level.

| Input | Attribute on the variant | Grouping |
| --- | --- | --- |
| `1 + 2 + 3` | `#[adze::prec_left(1)]` | `(1 + 2) + 3` |
| `2^3^4` | `#[adze::prec_right(1)]` | `2^(3^4)` |

Here is the second grammar. It accepts digits and `^` without spaces.
Each operand is itself an expression.

```rust
{{#include ../../../example/src/right_associative_power.rs}}
```

```bash
cargo test --locked -p adze --features pure-rust --test generated_grammar_matrix test_prec_right_power_exact_shape -- --exact
```

Choose a single precedence attribute with an integer level on each
operator variant. Use `#[adze::prec(N)]` to set a level without specifying
associativity. To debug a surprising grouping, test a three-operand chain
first. Check the [precedence guide](glr-precedence-resolution.md) for
conflicts that involve multiple alternatives.

## Field names

If tooling needs to find the right operand, give it a field name.
`#[adze::field("right")]` labels the edge from a parent to that operand.
The same grammar can use `#[adze::field("operator")]` on the punctuation
field. The typed value is still `()` while the syntax tree retains the
source range of the operator.

The [named-field grammar](https://github.com/EffortlessMetrics/adze-swarm/blob/main/example/src/fielded_precedence_typed_cst_contract.rs)
uses struct variants for `Add` and `Mul`. For `1 + 2 * 3`, the outer
`right` field contains the whole product. Check that shape in the
[generated grammar matrix](../reference/grammar-examples.md#run-the-examples).

## Recursive grammars

An expression can contain another expression. Rust needs to know the size
of `Expr` at compile time, so the recursive operands sit behind `Box`.
`Number` supplies a base case. The operator field of type `()` consumes
punctuation while keeping each operand's value.

For a flat sequence of peers, a `Vec<T>` gives callers the list directly.
A list of services, for instance, needs no binary tree to represent its
commas.

## Optional and Vec fields

The retry policy example combines repetition, an optional clause and two
kinds of extras. Read this input before the grammar.

```text
# API and background jobs
retries=3;
targets=[api,worker];
timeout=30;
```

The application receives retry count `3`, the targets `["api", "worker"]`
and a timeout of `30` seconds. This language has a fixed field order.

```rust
{{#include ../../../samples/config-dsl/src/lib.rs}}
```

```bash
cargo test --locked --manifest-path samples/config-dsl/Cargo.toml --test contract
```

### Optional fields

Put the entire optional clause in a type of its own. The field
`timeout: Option<Timeout>` keeps the keyword, equals sign, number and
semicolon together. Omitting the clause gives `None`. Writing `timeout=0;`
gives a present timeout with a zero value. A missing value after `timeout=`
is an error.

### Delimited lists

The `targets` field accepts one or more identifiers separated by commas.
The bracket fields belong to the surrounding policy. The list owns the
separator. Check a single item, multiple items, the empty input and a
missing separator separately. To also accept one separator after the last
item, write `#[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]`. This grammar requires at least one target.
For lists of records, see [the services grammar](grammar-definition.md).

### Whitespace and comments

`Whitespace` consumes spaces, tabs and line endings between tokens.
`Comment` starts at `#` and stops before either form of line break. The
sample checks that UTF-8 comments with LF and CRLF endings leave the policy
unchanged.

## Enums for choice rules

When alternatives have distinct meanings, give each its own variant. In
the arithmetic example, `Number` contains a value while `Add` and `Mul`
contain two operands. In the [configuration recipe](https://github.com/EffortlessMetrics/adze-swarm/blob/main/examples/cookbook/src/lib.rs),
two variants represent the fixed keywords `true` and `false`.

Variants can contain lists and optional parts. `Array((), Vec<Value>, ())`
and `Object((), Vec<Pair>, ())` can share an enum because their brackets
differ. Variants don't need a token of their own: `Table(Name, Table)` and
`Text(Name, Text)` can share an enum too. Two variants that accept exactly
the same input stop the build with an error that names both.

For an identifier that shares a prefix with a keyword, use a
[designated word token](https://github.com/EffortlessMetrics/adze-swarm/blob/main/example/src/words.rs).
The words example accepts `if iffy` and rejects `ifhello` as a single
word where the grammar expects a keyword followed by an identifier.

A keyword and an identifier can both be allowed, as in a value that is `true`
or a variable. The longest match wins, so `truest` is a variable. When both
match the same text with equal lexical priority, the token that comes first in
the grammar wins. Give the keyword a type of its own at the top of the module,
above every type that uses the identifier. Otherwise `true` can be read as a
variable. The
[cookbook](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md#fixed-tokens-and-identifiers)
has an example. Add a test for each keyword value.

## Error recovery patterns

Test the first failure a user is likely to see.

| Symptom | Check | Example repair |
| --- | --- | --- |
| Generation identifies two roots | The `language` attributes in the module | Keep it on the returned type only |
| The generated lexer rejects a pattern | The named leaf and pattern in the build error | Remove anchors and word boundaries, and make sure the pattern can't match empty text |
| Input fails at a space | The grammar's extras | Add whitespace handling and test both spaced and compact input |
| Valid digits overflow the destination type | The `try_transform` result and diagnostic span | Choose the right numeric type or show the conversion error |
| A list loses its first or last item | The exact typed output for one and several items | Check which rule owns each delimiter and separator |

Use `parse` when the caller needs a typed value. When a tool needs ranges
or partial syntax, inspect the outcome and diagnostics of `parse_document`.
A complete syntax tree can still contain a number that fails typed
conversion. The [fallible conversion recipe](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md#fallible-numeric-conversion)
tests both stages.

## Common pitfalls and how to avoid them

When a grammar grows, keep one example for each ambiguity or boundary
you resolve. Add a nearby input that must still fail. A positive test for
`if iffy` alone would miss a parser that also splits `ifhello` into two
tokens. For a numeric leaf, test the largest accepted value and the next
larger one.

If you need to see how a declaration was lowered, run
`ADZE_EMIT_ARTIFACTS=true cargo build` in the grammar crate. In its Cargo
build output, look under `out/grammar_<name>/` for `grammar.ir.json` and
`NODE_TYPES.json`. Keep the grammar source and tests as the place to make
changes. The next generation can replace the emitted files.

## Next steps

Run the [grammar examples](../reference/grammar-examples.md) or check the
[generated grammar feature matrix](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/product/GENERATED_GRAMMAR_FEATURE_MATRIX.md)
for the exact combinations covered by tests.
