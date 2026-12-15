# Adze arithmetic playground

Inspect the [generated arithmetic parser](../samples/downstream-demo/src/lib.rs)
from a browser or a terminal. This experimental, dev-only tool runs from an
Adze checkout. It has no published install or Stable support commitment.

From the repository root, run one of these commands.

```sh
cargo run --locked -p adze-playground -- web --port 0
cargo run --locked -p adze-playground -- cli
```

For the browser, open the loopback URL printed by the server. Try
`1 + 2 * 3`, select **Multiply** and check that the highlighted source is
`2 * 3`. Change the input to `1 +` to inspect a missing operand at bytes
`3..3`. For the terminal, enter `parse 1 + 2 * 3`, then `help` or `quit`.
The [walkthrough](../docs/how-to/use-playground.md) covers the views,
diagnostics and session lifetime.

## Replay tests

Use **Saved tests → Export** or save this example as `cases.json`.

```json
[
  {"name": "precedence", "input": "1 + 2 * 3", "should_pass": true},
  {"name": "missing operand", "input": "1 +", "should_pass": false},
  {"name": "outside i32", "input": "2147483648", "should_pass": false}
]
```

```sh
cargo run --locked -p adze-playground -- test --tests cases.json
cargo run --locked -p adze-playground -- test --tests cases.json --format json
cargo run --locked -p adze-playground -- web --tests cases.json --port 0
```

- Each case needs a unique, single-line `name` (1–120 UTF-8 bytes), `input`
  and a Boolean `should_pass`. Optional fields are `tags` (strings) and
  `expected_tree` (the exact selected S-expression). Browser saves include
  the tree. This assertion checks the shape and omits token values.
- `should_pass` means complete syntax and successful extraction. A negative
  case accepts a syntax or conversion failure. A refusal to run always fails.
- The JSON command writes an array to stdout. Each row has `test`, `result`,
  `passed` and, on failure, `mismatch`. A mismatch returns a nonzero exit
  status even in JSON mode. An unreadable, invalid or empty suite fails
  before producing a report. Error summaries go to stderr.
- The local inspector accepts up to 100 cases, 4,096 UTF-8 bytes per
  expression and 64 operators per expression. Import replaces the current
  suite only after validation. Exported sessions must use the same grammar.
  Loading a test preserves its original line endings and byte offsets.
  Editing the expression in the browser converts line endings to LF.

## Development

```sh
cargo test --locked -p adze-playground
cargo clippy --locked -p adze-playground --all-targets -- -D warnings
```

The HTML, JavaScript, CSS and Rust grammar source are embedded at build time.
Restart the Cargo command after editing them. The browser sends input to the
local Rust process. It needs no JavaScript build or external assets.

`PlaygroundSession::arithmetic()` connects the bundled parser.
`PlaygroundSession::new(grammar)` holds grammar IR only and reports an
unavailable parser. This tool cannot compile a custom grammar or analyze
the bundled parser's IR. See the [Adze CLI](../cli/README.md) for
`adze check` and `adze parse`.
