# Golden tests for Adze

Run the checks below from the repository root. They compare generated data
with checked-in expectations. You need Rust and the checkout. The Tree-sitter
CLI is unnecessary for these comparisons.

**Keep `UPDATE_GOLDEN` unset.** Only `UPDATE_GOLDEN=1` requests a
rewrite. Older checkouts also rewrote files with `UPDATE_GOLDEN=0`. In Bash use
`unset UPDATE_GOLDEN`. In PowerShell use
`Remove-Item Env:UPDATE_GOLDEN -ErrorAction SilentlyContinue`.

## Running tests

### Check generated node types

```sh
cargo test --locked -p adze-golden-tests --lib tests::minimal_json_grammar_node_types_golden -- --exact
```

Expect one pass. The harness builds [a tiny grammar](fixtures/minimal_json_grammar.json)
and compares the resulting JSON value with the
[expected node types](expected/minimal_json_grammar.node_types.json). On a
difference, inspect the `.actual.json` file named in the error.

### Check JavaScript syntax and ranges

```sh
cargo test --locked -p adze-golden-tests --lib --features javascript-grammar tests::javascript_canary_expression_golden -- --exact --nocapture
cargo test --locked -p adze-golden-tests --lib --features javascript-grammar tests::javascript_canary_shape_and_ranges_witness -- --exact
```

Expect one pass from each command. The [input](javascript/fixtures/canary_expression.js)
contains `;\n`. In the [saved projection](javascript/expected/canary_expression.sexp)
the semicolon is visible. The anonymous whitespace extra is omitted. In the
native tree the root covers bytes `0..2`, the punctuation `0..1` and the
newline `1..2`. The second test checks names, flags, parentage and byte
and point ranges. The statements and the newline are siblings under
`StatementList`.

### Check Go syntax

```sh
cargo test --locked -p adze-golden-tests --lib --features go-grammar tests::go_canary_declaration_golden -- --exact --nocapture
```

Expect one pass. This test checks a complete `SourceFile` containing a
package clause and a variable declaration. It also compares the projection
of [the fixture](go/fixtures/canary_declaration.go) with its
[expected digest](go/expected/canary_declaration.sha256).

### Inspect Python fixture coverage

```sh
cargo test --locked -p adze-golden-tests --lib --features python-grammar tests::golden_disposition_summary -- --exact --nocapture
```

The `GOLDEN DISPOSITION` lines show which inputs parsed. Here `compared`
means a hash file exists for a successful parse. This inventory does
**not** compare hashes. Run the named tests to check the actual output.

```sh
cargo test --locked -p adze-golden-tests --lib --features python-grammar tests::python_unicode_golden -- --exact --nocapture
cargo test --locked -p adze-golden-tests --lib --features python-grammar tests::python_unicode_native_ranges -- --exact
```

Expect one pass from each command. The first checks the
[Unicode projection](python/expected/unicode_identifiers.sexp) for
[five assignments](python/fixtures/unicode_identifiers.py). The second
checks native byte ranges and text. For example, `日本語` occupies bytes
`30..39` and `True` is a `TrueLiteral` at `25..29`.

### Check nested Python lists

```sh
cargo test --locked -p adze-golden-tests --lib --features python-grammar tests::python_deeply_nested_golden -- --exact --nocapture
cargo test --locked -p adze-golden-tests --lib --features python-grammar tests::python_nested_list_native_ranges -- --exact
cargo test --locked -p adze-python --test syntax_route delimited:: -- --nocapture
```

The first command compares [the saved tree](python/expected/deeply_nested.sexp).
It quotes the anonymous contents of the outer list. The second checks all
five list ranges and the `+` at bytes `343..344` in the native tree. Expect
one test from each. The last command runs four checks on the Python subset,
including the typed values of `i + j` and `return x` in the original
[fixture](python/fixtures/deeply_nested.py). This example does not establish
general Python indentation support.

The [harness](src/lib.rs) requires successful comparisons for empty, simple,
Unicode and deeply nested Python. A missing or different hash after a
successful parse fails the comparison. The fixture inventory still counts
two parse failures, with different meanings.

- [syntax_error.py](python/fixtures/syntax_error.py) is a required negative
  case. `python_syntax_error_golden` must report the unexpected `=` at bytes
  `17..18` and the alternatives `")", ","`. Accepting the input, reporting a
  different failure or returning only the first assignment fails the test.
- [long_expression.py](python/fixtures/long_expression.py) remains a
  `GOLDEN SKIP [parse-failed]`. Streaming GLR reaches its active-stack limit
  at byte 34. Deterministic LR reaches the unsupported comprehension at
  byte 264. The saved input has no successful tree comparison.

Run the three [generated checks](../grammars/python/tests/support/refusal.rs)
in each mode to verify these failures, the UTF-8 and NUL edits, and the
function and both assignments after repairing the header.

```sh
cargo test --locked -p adze-golden-tests --features python-grammar --lib python_syntax_error_golden
cargo test --locked -p adze-python --test syntax_route refusal::
cargo test --locked -p adze-python --no-default-features --features pure-rust --test syntax_route refusal::
```

## Check saved trees without building a parser

From the checkout root, use Python 3.10 or newer.

```sh
python3 -B golden-tests/references.py --check javascript
python3 -B golden-tests/references.py --check go
python3 -B golden-tests/references.py --check python
```

The checker requires the reviewed pairs, includes additional pairs it finds,
and ignores `.actual.sexp` debug output. Each pair needs a corresponding input,
the expected Adze root (`Program`, `SourceFile` or `Module`) and a matching
SHA-256 digest of the saved `.sexp`. File bytes matter, including line
endings. For a new required pair, add its stem to `LANGUAGES`
in [the checker](references.py) so removing both files will also be detected.
This checks file consistency. Run the Rust tests to compare parser output.

### Run both languages on GitHub

With Actions write access, open [Golden-Master Tests](https://github.com/EffortlessMetrics/adze-swarm/actions/workflows/golden-tests.yml),
choose **Run workflow** and select the branch to check. Verify the commit on
the run page. The [workflow](../.github/workflows/golden-tests.yml) checks
the saved pairs for Python and JavaScript on separate Ubuntu runners, then
runs each language with update mode unset. A failure on one host leaves
the other job running. On a mismatch, download the failing job’s
`golden-test-failures-*` artifact to compare the actual tree or node-type
JSON with its expectation. Repair missing expectations in a checkout.

Read the fixture inventory for each successful job. **Parsed with a saved
digest** means that the parser accepted the input and a digest file exists.
The individual golden tests check the output. A passing job can still list
parse failures. Search for `GOLDEN DISPOSITION` in the log for the affected
filenames. These checks do not establish equivalence with an upstream parser.

### Inspect upstream output separately

With a configured Tree-sitter CLI, run this command to print one upstream
result on standard output. You can set `TREE_SITTER_GRAMMAR_DIR` to choose
the working directory for that CLI.

```sh
python3 -B golden-tests/references.py --upstream javascript canary_expression.js
```

The old `generate_references.sh` command accepts the same explicit options.
A bare invocation or a language name alone now exits with usage guidance.
The helper leaves the checked-in files alone. See the
[reason for keeping the two formats separate](../docs/specs/ADZE-SPEC-0018-golden-test-reference-contract.md).

## Review a change

1. Reproduce with update mode unset. Check the test name, how many tests
   ran and any skip messages. A filter that runs zero tests proves nothing.
2. Compare the source with the expected tree. If the digest differs and
   the expected tree exists, inspect the `.actual.sexp` path from the error.
   Rust also requires the saved tree to match the projection byte for byte,
   even if the digest matches. Check for changed line endings or a missing
   file before accepting a new result.
3. For an intentional change, follow the
   [one-fixture update](../book/src/guide/golden-tests-maintenance.md#update-one-fixture).
   Review the proposed syntax and digest together, then repeat the original
   comparison with the variable unset.

Never populate these expectations from `generate_references.sh`. The
[reference contract](../docs/specs/ADZE-SPEC-0018-golden-test-reference-contract.md)
uses the [Adze syntax projection](../book/src/reference/s-expression-format.md).
Keep upstream output and provenance separate.

## What a pass means

These [advisory fixtures](../docs/status/SUPPORT_TIERS.md) check a narrow set
of outputs. The serialized syntax excludes field labels and source positions.
A matching digest cannot establish field, range or language parity with
Tree-sitter. See the [November 2026 observation](https://github.com/EffortlessMetrics/adze-swarm/blob/60defc5434ff92785443c7b0203f06b29083f70c/golden-tests/README.md#parity-scope-and-non-claims-2026-11-readback)
for the earlier fixture inventory. Re-run on the source you are evaluating.
