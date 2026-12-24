# Testing Guide

Start with [one parser and two tests](../testing.md). Then choose the smallest
check that can tell the difference between the intended result and a likely
mistake. Run these commands from the repository root with its pinned toolchain.

## Choose a test by the question it answers

| Question | Test or example | What to inspect |
| --- | --- | --- |
| Did the grammar build the right value? | [Generated grammar matrix](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/generated_grammar_matrix.rs) | Every variant, operand, list item and optional field in the expected value |
| Did a change discard a conflict? | [Conflict matrix](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/glr_conflict_matrix.rs) | Table actions, the selected tree and the error case |
| Do readers agree on a syntax error? | [Recovery matrix](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/recovery_matrix.rs) | Source bytes, expected symbols and what the document, JSON and compatibility view report |
| Can an application consume the generated API? | [Downstream demo](https://github.com/EffortlessMetrics/adze-swarm/tree/main/samples/downstream-demo) | Build script, generated module, typed extraction and public diagnostics |
| Has a fixture's visible syntax changed? | [Golden tests](golden-tests.md) | Projected syntax and separately asserted native facts |

### Check the exact value

Run a single right-associativity example.

```sh
cargo test --locked -p adze --features pure-rust --test generated_grammar_matrix test_prec_right_power_exact_shape -- --exact
```

Expect one pass. For `2^3^4` the exponent on `2` is the whole expression
`3^4`. Swapping the nesting produces a different value even though the same
characters and operators appear.

### Check the GLR path

```sh
cargo test --locked -p adze --features pure-rust,glr --test glr_conflict_matrix
```

Look for the tests of table cells, deterministic selection and bad input.
The file needs both features. Cargo can otherwise finish the target with
zero tests. For background, see [how conflicts are handled](../advanced/glr-parsing.md).

### Check a bad input

```sh
cargo test --locked -p adze --features pure-rust,glr,serialization,ts-compat --test recovery_matrix generated_bad_input_matrix_preserves_document_diagnostics_and_json -- --exact
```

Expect one pass. For `1 + @` the invalid token occupies bytes `4..5`.
For `1 +` a missing token at end of input has the empty range `3..3`.
Preserve both cases when changing range handling. The
[recovery guide](../guide/error-recovery.md) explains what the user can
still inspect after an error.

## If the command ran zero tests

1. Check the package (`-p`), target (`--lib` or `--test NAME`) and features.
   Read the target's `cfg` conditions and its manifest entry.
2. Use the same selection with `-- --list` to find the full test name.
   A module prefix such as `tests::` is part of an exact name.
3. Re-run with the full name before `--` and `--exact` after it. Check that
   the intended test ran and passed. A listing or an ignored test gives no
   behavioral result.

```sh
cargo test --locked -p adze --features pure-rust,glr --test glr_conflict_matrix -- --list
cargo test --locked -p adze --features pure-rust,glr --test glr_conflict_matrix generated_conflict_matrix_preserves_table_cells -- --exact
```

For a failure, keep the input, toolchain, feature flags and first failing
command. If a property test shrinks a case, save the minimized input and
replay seed together. Check whether the generator promised valid Rust names
or intentionally generated invalid grammar input before changing the test.

## Broaden the check after the fix

- For user-facing examples, run `just cookbook`. For the quickstart
  pages and API examples, run `just pre-docs`.
- For a change in the supported pipeline, use `just ci-supported`.
  Its seven core packages exclude the [golden fixtures](golden-tests.md).
- For a change to a grammar's cost, measure the same input, features
  and build profile before and after. See [performance](../guide/performance.md).

The [verification guide](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/verification.md)
covers recording commands and distinguishing an executed check from a
selection plan.
