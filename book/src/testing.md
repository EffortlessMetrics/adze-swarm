# Testing

From the checkout root, start with a test that would fail if the behavior you
care about changed. For example, changing precedence can leave a parser that
accepts every input and builds the wrong tree.

```sh
cargo test --locked -p downstream-demo --lib tests::downstream_demo_parses_typed_ast_with_precedence -- --exact
```

Look for one test named `tests::downstream_demo_parses_typed_ast_with_precedence`
and one pass. In [the sample](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/lib.rs)
the input `1 + 2 * 3` must produce the whole value below. A root `Mul` or a
different order of operands would fail this test.

```text
Add(Number(1), (), Mul(Number(2), (), Number(3)))
```

## Running the test suite

Before running workspace tests or aliases, start a shell for comparisons.
The workspace includes golden files and Insta snapshots. A previous
update setting can replace an accepted file or make a mismatch pass.

In Bash, run these lines once in that shell.

```sh
unset UPDATE_GOLDEN INSTA_FORCE_UPDATE INSTA_FORCE_UPDATE_SNAPSHOTS
export INSTA_UPDATE=no INSTA_FORCE_PASS=0
```

In PowerShell, use the same comparison settings.

```powershell
$env:UPDATE_GOLDEN = $null
$env:INSTA_FORCE_UPDATE = $null
$env:INSTA_FORCE_UPDATE_SNAPSHOTS = $null
$env:INSTA_UPDATE = 'no'
$env:INSTA_FORCE_PASS = '0'
```

Choose a command to match the change. You can stop after the focused test
while editing. Use the broader checks when you need their coverage.

| Command | What runs |
| --- | --- |
| `just test` | Library tests for the runtime, IR, GLR core and table generator |
| `just cookbook` | Executable examples, including feature-specific recipes |
| `just ci-supported` | Formatting, strict Clippy, tests for the seven core crates and contributor tool checks |
| `cargo test --locked -p adze-tool` | The build tool's default test targets |
| `cargo test --locked --workspace` | The wider workspace, including development crates |

The [support tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md)
give the exact feature sets and limits of individual product claims.
[Choosing a test](development/testing.md) covers grammar changes, performance
and narrowing a failure.

### Concurrency tips

`cargo t2` and `cargo test-safe` limit a test binary to two test threads.
`cargo test-ultra-safe` selects one. Cargo build jobs are a separate setting.
For a constrained machine, limit both in one invocation.

```sh
cargo test --locked -j 2 -p adze-ir --lib -- --test-threads=1
```

## Writing a grammar test

Check a nearby boundary as well as a successful example. The
[downstream tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/lib.rs)
accept `2147483647` and reject an integer above that limit when converting
the syntax into a typed value.

```sh
cargo test --locked -p downstream-demo --lib tests::test_downstream_demo_overflow_preserves_the_token_range -- --exact
```

Expect one pass. In `1 + 2147483648` the digits are valid syntax. The document
has no syntax diagnostics. Both typed parse and later extraction must report
`ConversionFailed` on bytes `4..14`. A test for "some error" would miss a
change that accidentally rejected the syntax earlier.

## Golden tests

First **unset `UPDATE_GOLDEN`**. Older revisions treated any value as a
request to update the saved files. See the
[setup](development/golden-tests.md#start-with-the-json-example) for Bash
and PowerShell. Run a [checked-in example](development/golden-tests.md) before generating
anything. The JavaScript test checks Adze's syntax projection and inspects
the original punctuation and whitespace ranges.

```sh
cargo test --locked -p adze-golden-tests --lib --features javascript-grammar tests::javascript_canary_expression_golden -- --exact --nocapture
```

Set `UPDATE_GOLDEN` only for an intentional,
narrowly scoped [reference update](guide/golden-tests-maintenance.md).
Upstream Tree-sitter output uses a different representation.

## Snapshot tests (insta)

The [document JSON tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/adze_document_json.rs)
use snapshots alongside direct assertions. With the comparison settings
above, run the following command. A mismatch should fail and leave the
accepted file alone.

```sh
cargo test --locked -p adze --features pure-rust,serialization --test adze_document_json
```

To propose a change in Bash, run the same command with
`INSTA_UPDATE=new` before `cargo` for that invocation only. A mismatch
should still fail, this time leaving a `.snap.new` file for review.
Use [cargo-insta](https://insta.rs/) to inspect the pending diff.

```sh
cargo insta review
```

Compare field names, spans and diagnostics against the input. Accept a
change only if you can explain its effect on a consumer. Repeat the
comparison without the override.

## Governance BDD Matrix

The [governance grid](https://github.com/EffortlessMetrics/adze-swarm/blob/main/crates/bdd-governance-core/src/grid/mod.rs)
records scenario status. Its progress test checks the counts reported by
`bdd_progress` for the core phase. It doesn't exercise a generated parser.

```sh
cargo test --locked -p adze-bdd-governance-core --lib grid::tests::progress_summary_reports_counts -- --exact
```

## Test connectivity safeguards

Run `bash scripts/check-test-connectivity.sh` to find files ending in
`.rs.disabled` in the Git index and the working tree. If a renamed file
still appears under `Git index`, check `git diff --cached --name-status`
and stage the rename.

This scan never runs Cargo. For example, a file named `tests/cases.rs`
can still contain a disabled or ignored case. Run the intended target
with its required features and check the named result and pass count.

## Further reading

- [Development testing guide](development/testing.md)
- [Golden test maintenance](guide/golden-tests-maintenance.md)
- [Performance measurements](guide/performance.md)
