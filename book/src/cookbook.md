# Cookbook

Run these recipes from the root of an Adze checkout. If you are starting
a new project, begin with the [quick start](getting-started/quickstart.md).

| Task | Start here |
| --- | --- |
| Parse expressions with precedence | [Arithmetic and typed values](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md#arithmetic-with-precedence) |
| Return a list of identifiers | [CSV-like lists](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md#list-shape) |
| Read settings with optional fields, comments and lists | [Parse a settings record](#parse-a-settings-record) |
| Keep numeric overflow distinct from syntax errors | [Fallible conversion](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md#fallible-numeric-conversion) |
| Find whole cells and their byte ranges | [Document queries](guide/query-patterns.md) |
| Inspect diagnostics, ambiguity or a selected tree | [Document recipes](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md#document-tooling-path) |
| Recognize nested comments with a Rust scanner (Experimental) | [External scanners](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md#external-scanners) |
| Record timings on your own machine | [Performance receipt](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md#performance-receipt) |

## Parse a settings record

The `config` example accepts one record with its keys in order. The
`debug` clause is optional. The `tags` field is required and its list can
be empty. A `#` comment runs to the end of the line.

```text
{ host: api, port: 8080, # local server
  tags: [] }
```

Run the example with this built-in input.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config
```

```text
host=api port=8080 debug=unset tags=[]
```

Now give it an explicit value for `debug` and two tags.

```bash
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config -- "{ host: web, port: 80, debug: false, tags: [a, b] }"
```

```text
host=web port=80 debug=false tags=[a, b]
```

### Keep omission distinct from false

In the [grammar](https://github.com/EffortlessMetrics/adze-swarm/blob/main/examples/cookbook/src/lib.rs),
`debug: Option<DebugFlag>` includes the comma after the flag. When the
clause is absent, parsing continues directly at `tags`. The typed value
lets the application decide what an omitted flag means.

```rust
{{#include ../../examples/cookbook/examples/config.rs:config_summary}}
```

### Allow an empty list

The brackets belong to the clause. Only the identifiers repeat.
`non_empty = false` permits zero items. After a comma the parser still
expects another identifier.

```rust
{{#include ../../examples/cookbook/src/lib.rs:config_tags}}
```

Try `"{ host: web, port: 80, tags: [x,] }"` as the last argument. The
example exits with status 1 and points to `]` at bytes `32..33`.
Remove the trailing comma to get `tags=[x]`.

## Run the tests

From the repository root, run `just cookbook` with Bash, Python 3.10
or newer and the pinned Rust toolchain. It runs the examples, checks the
expected error and repair above, and tests the cookbook, generated grammar
matrix and retry policy. A successful run ends with
`[cookbook] All named suites and runnable examples passed.`

To run only the standalone tests, use the commands below. The first two
exercise the grammar library without and with JSON projection. The other
three run the settings, query and external scanner example tests.

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib --features serialization
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --example config
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features query --example query
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --features external-scanner --example external_scanner
```

For a hands-on grammar change, [add a retry setting and repair a build
error](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/config-dsl/README.md#extend-break-and-repair-the-grammar).
The [reference](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-cookbook.md)
lists the exact tests and limits for each recipe. Check
[support tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md)
before relying on a feature in production.
