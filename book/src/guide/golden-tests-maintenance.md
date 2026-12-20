# Maintain a golden test

A mismatch is useful evidence. Start with the fixture, the expected tree
and the first difference. Replacing the reference before investigating
can turn a parser bug into a passing test.

## Reproduce a failure

Run the [JavaScript example](../development/golden-tests.md) from the
repository root. These commands use Bash.

```bash
unset UPDATE_GOLDEN
cargo test --locked -p adze-golden-tests --lib --features javascript-grammar tests::javascript_canary_expression_golden -- --exact --nocapture
```

Check that Cargo ran exactly one test. For this fixture the input is a
semicolon followed by a newline. If the expected hash differs and the saved
tree exists, the harness writes a sibling `.actual.sexp` file. Use the path
reported by **this run**. An old file can survive a later successful test.

```bash
diff -u golden-tests/javascript/expected/canary_expression.sexp \
        golden-tests/javascript/expected/canary_expression.actual.sexp
```

A `diff` exit status of 1 means the files differ. Look for a changed token,
a different wrapper or a lost child. Read the
[format reference](../reference/s-expression-format.md) before dismissing
a difference as whitespace. Check positions separately.

```bash
cargo test --locked -p adze-golden-tests --lib --features javascript-grammar tests::javascript_canary_shape_and_ranges_witness -- --exact
```

## Decide what to change

- If the fixture changed accidentally, recover the intended bytes and
  investigate how they changed. A missing final newline can change a range.
- If the expected syntax is still right, fix the parser. Keep the case that
  exposed the difference.
- If a reviewed grammar change deliberately changed the syntax, write down
  the intended tree and any affected ranges. Then prepare a candidate
  reference in a clean worktree.

## Update one fixture

**This command overwrites two files.** First check that there are no pending
changes to the selected fixture or its expectations. Use the same package,
feature and exact name as the failing command.

```bash
git status --short -- golden-tests/javascript/fixtures/canary_expression.js \
                     golden-tests/javascript/expected/canary_expression.sexp \
                     golden-tests/javascript/expected/canary_expression.sha256
```

If that output is empty and the change is intentional, run the update with
the variable scoped to one command.

```bash
UPDATE_GOLDEN=1 cargo test --locked -p adze-golden-tests --lib --features javascript-grammar tests::javascript_canary_expression_golden -- --exact --nocapture
git diff -- golden-tests/javascript/expected/canary_expression.sexp \
            golden-tests/javascript/expected/canary_expression.sha256
```

Review both files against the expectation you wrote down. Re-run the two
original tests with `UPDATE_GOLDEN` unset and verify a pass from each. Keep
debug files out of the change. A successful update only shows that the
harness could write its own output.

## Add a fixture

1. Put the input under the language's `fixtures/` directory. Record the
   expected syntax independently of the current output.
2. In [the harness](https://github.com/EffortlessMetrics/adze-swarm/blob/main/golden-tests/src/lib.rs)
   add a named test behind the matching feature. Use `run_golden_test_strict`
   when a parser failure must fail the test. Check native facts separately
   for details the projection omits.
3. Confirm the exact name is selected and the first run reports the missing
   expectation. Generate and review only that test's `.sexp` and `.sha256`.
   Re-run without update mode.

## Keep upstream comparisons separate

The [reference contract](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/specs/ADZE-SPEC-0018-golden-test-reference-contract.md)
requires Adze's projection. Do not use `generate_references.sh` or the raw
output of `tree-sitter parse` to populate `expected/`. For a comparison with
upstream, store that output separately and record the fixture bytes, grammar
revision, CLI version and command. A matching Adze snapshot alone says
nothing about another parser.
