# Explore a generated parser in the playground

Use the experimental playground to see how Adze groups operations, locates a
syntax error and converts a token into a Rust value. It runs the
[bundled arithmetic grammar](../../samples/downstream-demo/src/lib.rs)
in a local process. For your own grammar, use the
[Adze CLI](../../cli/README.md) or the [quick start](../../QUICK_START.md).

## Start a local session

From the root of an Adze checkout, run

```sh
cargo run --locked -p adze-playground -- web
```

Open the printed URL, normally `http://127.0.0.1:8080`. If that port is busy,
append `--port 0` to let the system choose a free port. The server listens on
loopback only. Press **Ctrl+C** in the terminal to stop it.

## Read the tree

1. Enter `1 + 2 * 3`. **Live** updates the result as you type. With Live off,
   use **Parse**, **Ctrl+Enter** or **⌘+Enter**.
2. Select **Multiply** under **Add** in **Tree**. The editor highlights
   `2 * 3` at bytes `4..9`. Multiplication binds first. Switch to **All nodes**
   to inspect the grammar wrappers, punctuation and whitespace.
3. Open **Rust value**. You should see
   `Add(Number(1), (), Mul(Number(2), (), Number(3)))`. This is the
   extracted syntax tree. The playground does no arithmetic evaluation.
4. Open **JSON** to see the syntax outcome, selected S-expression, node
   ranges, diagnostics and total elapsed time for parsing and inspection.
   **View grammar** shows the Rust rules used to generate the parser.

## Compare two errors

| Input | What to look for |
| --- | --- |
| `1 +` | Syntax error at the end of the input. The missing number occupies the empty range `3..3`. |
| `2 + 2147483648` | Syntax is complete. The digits at `4..14` exceed the maximum signed 32-bit integer, so extracting a Rust value fails. |

Select a diagnostic to locate it in the editor. Ranges count UTF-8 bytes
from zero and exclude the end. Line numbers and byte positions within each
line start at one. The editor accepts up to 4,096 bytes and 64 operators.
The grammar supports nonnegative integers, whitespace, `+` and `*`. Try
**Left associativity** to see how equal-precedence operations group.

## Keep and replay examples

Choose **Save test** for a valid expression and for a failing one. Give each
a name, then use **Saved tests → Run all**. A saved failure passes when the
parser still rejects it and the selected tree matches. All tabs connected
to this server share the same in-memory suite. **Import** replaces the
suite. **Export** downloads `adze-arithmetic.json` so you can keep it after
the server stops.

From the repository root, substitute the path to the downloaded file.

```sh
cargo run --locked -p adze-playground -- test --tests adze-arithmetic.json --format json
```

For a terminal-only session, run `cargo run --locked -p adze-playground -- cli`
and enter `parse 1 + 2 * 3`. Use `help` for commands and `quit` to exit.
See the [test format and exit codes](../../playground/README.md#replay-tests)
to write a suite by hand.
