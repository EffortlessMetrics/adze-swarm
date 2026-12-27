# Golden tests

A golden test compares a result against an expectation saved in the
repository. Adze has two kinds. The smallest one compares the contents of a
generated JSON file. The language tests compare a projection of native syntax
against a stored digest. Neither requires a Tree-sitter CLI installation.

## Start with the JSON example

From the repository root, make sure `UPDATE_GOLDEN` is **unset**. In Bash
use `unset UPDATE_GOLDEN`. In PowerShell use
`Remove-Item Env:UPDATE_GOLDEN -ErrorAction SilentlyContinue`.

```sh
cargo test --locked -p adze-golden-tests --lib tests::minimal_json_grammar_node_types_golden -- --exact
```

Look for one passing test. It builds the
[minimal grammar](https://github.com/EffortlessMetrics/adze-swarm/blob/main/golden-tests/fixtures/minimal_json_grammar.json)
in a temporary directory and compares the generated node types to the
[expected JSON](https://github.com/EffortlessMetrics/adze-swarm/blob/main/golden-tests/expected/minimal_json_grammar.node_types.json).
Both sides are parsed as JSON values. Changing indentation alone won't
change the result.

## Follow a semicolon through the parser

The smallest [JavaScript fixture](https://github.com/EffortlessMetrics/adze-swarm/blob/main/golden-tests/javascript/fixtures/canary_expression.js)
has two bytes, a semicolon and a newline. Run the two checks separately.

```sh
cargo test --locked -p adze-golden-tests --lib --features javascript-grammar tests::javascript_canary_expression_golden -- --exact --nocapture
cargo test --locked -p adze-golden-tests --lib --features javascript-grammar tests::javascript_canary_shape_and_ranges_witness -- --exact
```

Expect **one pass per command**.

1. The first test requires an error-free parse of the literal input, checks
   the two token spans, then parses the fixture in strict mode. It compares
   the hash of the resulting [S-expression](../reference/s-expression-format.md)
   with the checked-in hash.
2. The second checks the seven native nodes for that literal input, including
   their names, flags, byte offsets and row and column positions. This catches
   a shifted range even if the serialized text stayed the same.

The visible syntax omits the whitespace extra. The native tree still records
it at `1..2`. To compare with another parser, feed both parsers the same bytes,
record both grammar versions and independently build each tree. Specify
which facts should agree before comparing the results.

## Read the result

- A **strict** check fails on a parse error returned by the fixture parser,
  a missing expected hash or a different hash. The JavaScript and Go examples
  and the Python empty, simple, Unicode and deeply nested fixtures use this
  mode.
- The Python long expression can print `GOLDEN SKIP [parse-failed]` and
  return success. Run with `--nocapture` and read that line before counting a
  comparison. A successfully parsed input still needs its expected hash.
- The Python syntax error must fail to parse. Its test checks the reported
  bytes and the expected tokens.
- `golden_disposition_summary` reports which fixtures parse and have a
  hash file. Its `compared` count does not check the digest contents.

For a mismatch, [inspect the difference](../guide/golden-tests-maintenance.md)
before updating anything. The [fixture README](https://github.com/EffortlessMetrics/adze-swarm/blob/main/golden-tests/README.md)
lists the commands and their limits. These bundled language checks are advisory.
