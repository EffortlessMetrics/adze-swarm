# Grammar examples

Choose the smallest grammar that has the shape you need. The first two
links include setup instructions for your own crate. The remaining
examples run from the Adze checkout with Rust 1.95.0.

| Input | What to learn | Example |
| --- | --- | --- |
| `42` | Return a struct with the matched text | [First number parser](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/tutorials/getting-started.md#quick-start) |
| `api:80, worker:8080` | Parse a list of records and report a port overflow | [Grammar definition](../guide/grammar-definition.md) |
| `1 + 2 * 3` | Combine recursive alternatives with left associativity | [Arithmetic](../guide/grammar_patterns.md#operator-precedence) |
| `2^3^4` | Control the grouping of a chain | [Right associativity](../guide/grammar_patterns.md#associativity) |
| `if iffy` | Keep a keyword distinct from a longer identifier | [Word boundaries](https://github.com/EffortlessMetrics/adze-swarm/blob/main/example/src/words.rs) |
| `retries=3; targets=[api];` | Keep an absent field distinct from zero and ignore comments | [Retry policy](../guide/grammar_patterns.md#optional-and-vec-fields) |

## Run the examples

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib
cargo test --locked -p adze --features pure-rust --test generated_grammar_matrix
cargo test --locked --manifest-path samples/config-dsl/Cargo.toml --test contract
```

The cookbook checks values, errors and syntax trees. The grammar matrix
checks individual features such as operator grouping and word boundaries.
The retry policy tests cover both the generated parser and a small command-line
application. For the input files and commands, see the
[sample README](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/config-dsl/README.md).

For more tasks, see the [cookbook](../cookbook.md). For the combinations
that still need coverage, see the
[grammar feature matrix](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/product/GENERATED_GRAMMAR_FEATURE_MATRIX.md).
