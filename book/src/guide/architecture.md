# Architecture

What happens between writing an enum and getting a value back from
`parse`? Follow one expression through the
[arithmetic sample](https://github.com/EffortlessMetrics/adze-swarm/tree/main/samples/downstream-demo). The
[crate map](../architecture.md) lists the packages involved.

## From text to a Rust value

From the checkout root, run the application with its document view.

```sh
cargo run --locked -p downstream-demo --quiet -- --document "4 + 5 * 6"
```

```text
input: 4 + 5 * 6
syntax: complete
root: source_file (bytes 0..9)
diagnostics: 0
typed AST: Add(Number(4), (), Mul(Number(5), (), Number(6)))
```

The syntax root covers the entire input. The right operand of `Add` is
a `Mul`. If you expected an outer `Mul`, check how the two operators
are defined.

## The build pipeline

### 1. Describe a number and two operators

Open the [grammar](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/lib.rs).
`Expr` is the type marked `#[adze::language]`. Each variant describes
one way to build that expression.

- `Number` matches digits. A fallible conversion produces an `i32`.
- `Add` and `Mul` each take a boxed expression on either side of an
  operator. The operator matches a literal and contributes `()` to the
  Rust value.
- The extra whitespace rule allows spaces between tokens.

Multiplication has level 2 and addition has level 1. The higher level
binds more tightly, which explains the shape of the value above. See
[precedence and associativity](glr-precedence-resolution.md)
for cases where the operators have the same level.

### 2. Generate the parser

Cargo runs the application's [build script](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/build.rs).
The call to `adze_tool::build_parsers` starts from `src/lib.rs`. The
tool follows the grammar source, records inputs for Cargo and converts
the rules into an intermediate representation.

The generator computes which tokens can begin or follow a rule. It
constructs an LR(1) table, which tells the parser what to do for a state
and the next token. A shift consumes a token. A reduction recognizes a
rule from the symbols on the stack. If a cell retains multiple actions,
[GLR](../advanced/glr-parsing.md) can explore alternatives for supported
grammars.

The generator writes a Rust file in Cargo's `OUT_DIR`. See
[generated artifacts](parser-generation.md#generated-artifacts) to find it.

### 3. Compile the grammar module

When Rust compiles `#[adze::grammar("downstream_arithmetic")]`, the
macro includes the generated file and supplies the typed parser and
extraction code. Callers import the resulting Rust module. They don't
need to load a table from disk.

## Runtime data flow

The [program](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/main.rs) calls
`grammar::parse_document` for `--document`. It inspects the returned
syntax, then calls `document.ast::<Expr>()` on a complete document.
Without that flag the program calls `grammar::parse` directly.

Change only the quoted input to see what the two stages protect.

| Input | Syntax | Typed result |
| --- | --- | --- |
| `4 + 5 * 6` | Complete | Addition with a multiplication on the right |
| `1 + 2 3` | Recovered | The application reports the extra number at bytes `6..7` and stops. |
| `2 * 2147483648` | Complete | Conversion to `i32` fails at bytes `4..14`. |

The last two commands exit with code 1. For an editor, keep the source
and diagnostics from the returned document. Also handle the case where
parsing fails to produce any document. See [Error Recovery](error-recovery.md).

## Extension points

- To recognize a token that needs state, try the
  [external scanner example](../advanced/external-scanners.md).
- To extract matching spans, run a [document query](query-patterns.md).
- To inspect a structural change, compare
  [document snapshots](incremental-parsing.md).
- To investigate a slow build or application, measure the
  [operations separately](performance.md).

For implementation details, use the
[contributor's map](../development/architecture.md).
