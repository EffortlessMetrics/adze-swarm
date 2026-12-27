# adze-python

This advisory fixture parses Python 3 source, including indentation and
f-strings. Its support tier is described in [the grammar catalog](../README.md)
and [the support matrix](../../docs/status/SUPPORT_TIERS.md).

## Try it

```sh
cargo run --locked -p adze-python --example ast -- grammars/python/tests/fixtures/inventory.py
```

This prints one line for each statement, in the layout of CPython's `ast`
module. From Rust, call `adze_python::grammar::parse` for typed values or
`parse_document` for a syntax document.

## Tested syntax

The grammar follows the statements and expressions of Python 3.13, plus
template strings (`t"..."`):

- Blocks, single-line bodies, `;`, decorators, `async` and type parameters.
- `match` with every pattern. `match`, `case`, `type` and `_` remain names
  elsewhere.
- `with` items in parentheses, `except*`, `global`, `nonlocal`, `del`,
  `assert`, annotated and augmented assignment, `:=`.
- Comprehensions, slices, stars in calls and displays, `lambda`, `yield`.
- Every operator. `1 + 2 + 3` groups from the left, `2 ** 3 ** 2` from the
  right, and `a < b < c` is one comparison.
- f-strings with nested quotes, `{x!r:>{width}}` and `{x=}`. Strings with every
  prefix and numbers in every base.
- Line joining, comments, CRLF line ends, tabs, form feeds and a byte order
  mark.

`cargo test --locked -p adze-python` compares the typed tree of the
[source files](tests/fixtures) and [short programs](tests/trees.rs) with trees
from CPython. It also checks where malformed programs are refused.

To compare your own files, build the example and use Python 3.13:

```sh
cargo build --locked -p adze-python --example ast
python3 grammars/python/tests/cpython_ast.py --compare target/debug/examples/ast FILE...
```

On 2026-12-27 this gave the same tree for 7,134 of 7,134 files from Python's
standard library and installed packages. The comparison covers structure and
the source text of literals. It does not compare source positions.

## Limits

- Some invalid programs are accepted, because CPython finds these errors after
  or beside its grammar. The parser does not check assignment targets
  (`a + 1 = 2`), the order of arguments (`f(a=1, b)`), the order of parameter
  defaults, or the place of `return` and `yield`. It also takes a reserved word
  for a name where no keyword fits, as in `x = if`.
- A backslash at the very end of the file is accepted.
- Mixed tabs and spaces that CPython reports as a `TabError` are not detected.
- Names keep their spelling. CPython normalizes them, so that `ª` becomes `a`.
- The input is UTF-8. An encoding declaration has no effect. A carriage return
  without a line feed does not end a line.
- Escape sequences and the values of literals are not decoded.
- Typed extraction stops at 1,024 nested values. Each operator nests two, so a
  sum reaches the limit at about 500 terms. A program that reads longer sums can
  [raise the limit](../../docs/reference/api.md#depth-of-typed-values).
- A build with an unoptimized build script takes about 90 seconds on four
  cores. To shorten it, set `opt-level = 2` in `[profile.dev.build-override]`.

## How it works

[`scanner.rs`](src/scanner.rs) is an [external
scanner](../../docs/how-to/external-scanners.md). It returns the line ends, the
changes of indentation and the text of f-strings, and it decides whether `match`,
`type` and `with (` start their statement. The generated lexer reads all other
tokens. The parse table has no conflicts, so each input has one reading.

[`adze-python-subset`](../python-subset) holds the smaller grammar that this
crate had before. Its table has conflicts, which the engine tests need.
