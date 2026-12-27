# runtime2 examples

These programs try out the experimental GLR runtime in `runtime2`. They
aren't a starting point for a parser of your own. For that, use the main
`adze` crate and the [quick start](../../QUICK_START.md).

`runtime2` is a development-only package. See
[ADR-0009](../../docs/adr/ADZE-ADR-0009-runtime2-development-boundary.md) for
its status.

| Example | What it does | Features |
| --- | --- | --- |
| [`arithmetic`](arithmetic.rs) | Builds a grammar with precedence and parses inputs such as `1-2*3` and `1-2-3`. It prints the root node and source. Its tests check the root, not how the operators group. | `pure-rust,test-utils` |
| [`precedence_debug`](precedence_debug.rs) | Parses `1-2*3` five times and prints each tree, so that you can see whether they differ. | `pure-rust` |
| [`glr_demo`](glr_demo.rs) | Shows the shape of the API. | default |
| [`simple_parse`](simple_parse.rs) | Calls the API with a stub language. **Panics today**, see below. | `test-utils,glr` |
| [`manual_tokens`](manual_tokens.rs) | Passes tokens to the parser with a stub language. **Panics today**, see below. | `test-utils,glr` |

Run one from the workspace root. Cargo asks for the features if you leave
them out.

```bash
cargo run --locked -p adze-runtime --features pure-rust,test-utils --example arithmetic
```

`arithmetic` also contains tests:

```bash
cargo test --locked -p adze-runtime --features pure-rust,test-utils --example arithmetic
```

## Known failures

These were seen on 27 December 2026 with Rust 1.95.0.

- `simple_parse` and `manual_tokens` stop with "EOF symbol 0 must be present
  in symbol_to_index/action table". Their stub language has an empty parse
  table, which the GLR driver rejects.
- Two of the ten `arithmetic` tests fail. `test_whitespace_handling` expects
  `1- 2` to parse, and the tokenizer rejects the space.
  `test_performance_simple` requires an average below 1 ms, which a debug
  build may miss.

## Examples that don't exist yet

An early plan also listed two ambiguous grammars. They haven't been written.

- **`ambiguous_expr`**: `E → E + E` without precedence. `1 + 2 + 3` has two
  trees. The example would show both and the one selected.
- **`dangling_else`**: `if a if b c else d`, where the `else` can belong to
  either `if`.

The [runtime2 tests](../tests) and the main runtime cover ambiguous grammars
in the meantime. The original plan is
[archived](../../docs/archive/specs/PHASE_3.3_INTEGRATION_TESTING.md).
