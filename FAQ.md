# Frequently Asked Questions

> **Doc status:** for the development checkout, not a published release.
> If something here disagrees with the repo, treat the repo as truth
> and log it in [`docs/status/FRICTION_LOG.md`](./docs/status/FRICTION_LOG.md).

Common questions about adze, answered concisely.

**Can't find your question?** Search [public Adze issues](https://github.com/EffortlessMetrics/adze/issues) or follow the [support guide](./SUPPORT.md).

---

## General Questions

### What is adze?

If you need parsed input as Rust values, describe the grammar with Rust types
and attributes. Adze generates a parser for that grammar at build time.

### What is stable today?

The stable front door is generated pure-Rust parsing into typed Rust values for
the shapes covered in `docs/status/SUPPORT_TIERS.md`.

**Stable or release-readable slices**:
- Core generated parser path: use the default generated `grammar::parse()`.
- Type-safe AST extraction: stable for the documented generated-parser contract.
- Pure-Rust parser table serialization: stable for the support-tier row.

**Developing slices**:
- GLR conflict routing: stabilizing for covered conflict classes.
- Diagnostics, `AdzeDocument`, Tree-sitter-shaped output, query compatibility,
  CLI projections, WASM, and broader editor integrations: follow their support
  tiers and known gaps.

**Recommendation**: Use Adze for Rust-native generated parsers and tooling
experiments that match the support-tier proof. See [ROADMAP.md](./ROADMAP.md)
and `docs/status/SUPPORT_TIERS.md` for current status.

### What does GLR mean? Do I need it?

GLR (Generalized LR) can follow multiple parse paths when the parser encounters
a conflict. Start with the default generated parser. If it reports a conflict,
check whether the grammar needs clearer rules or precedence before enabling
the `glr` feature. See the [support tiers](./docs/status/SUPPORT_TIERS.md)
for the covered conflict shapes.

---

## Getting Started

### How do I use Adze from a checkout?

Use Rust 1.95.0 or newer. In a library next to an `adze-swarm` checkout,
keep the `[package]` section and add these tables to `Cargo.toml`. Merge
them with existing tables if necessary.

```toml
[dependencies]
adze = { path = "../adze-swarm/runtime", default-features = false }

[build-dependencies]
adze-tool = { path = "../adze-swarm/tool" }

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
```

The local `pure-rust` feature tells the build script which parser to
generate. It also enables the corresponding runtime feature. Adjust the
paths if the checkout is elsewhere. Add the
[build script](./docs/tutorials/getting-started.md#installation) to generate
a parser from `src/lib.rs`.

### Where are the examples?

- [Build a calculator with the CLI](./docs/tutorials/quickstart-10-minutes.md)
- [Add a grammar to a Rust crate](./docs/tutorials/getting-started.md)
- [Browse runnable recipes](./docs/reference/parser-cookbook.md)

### What's the smallest example?

The [number parser](./docs/tutorials/getting-started.md#create-a-simple-grammar)
has one module, one `Program` struct marked `#[adze::language]` and one
`String` field. Run `cargo test --lib` in the library. Its test checks that
`grammar::parse("42")` returns a program whose `number` field is `"42"`.

## Grammar Definition

### How many types need `#[adze::language]`?

Exactly one per grammar module. Choose the value that represents the whole
input. Other types in the module describe its parts. In the
[service list](./docs/tutorials/getting-started.md#parse-a-list-of-services),
`Services` is the root and `Service` describes one item.

### How do I handle whitespace?

Mark a whitespace type with `#[adze::extra]` inside the grammar module.
The [service list](./docs/tutorials/getting-started.md#parse-a-list-of-services)
uses `r"\s+"` so `api:80` and `api : 80` have the same typed value.

### How do I set operator precedence?

The [arithmetic recipe](./docs/reference/parser-cookbook.md#arithmetic-with-precedence)
uses `#[adze::prec_left(1)]` on addition and `#[adze::prec_left(2)]` on
multiplication. A higher value binds more tightly. The parser groups
`2 + 3 * 4` as `2 + (3 * 4)`. For a right-associative operator, see the
[power grammar](./example/src/right_associative_power.rs).

### How do I handle optional elements?

Use `Option<T>`. In the [retry policy](./samples/config-dsl/src/lib.rs),
`Option<Timeout>` groups an entire optional clause. The parser distinguishes
no timeout from a timeout of zero seconds.

### How do I handle repetition (lists)?

For a non-empty, comma-separated list, put `#[adze::repeat(non_empty = true)]`
and `#[adze::delimited(#[adze::leaf(text = ",")] ())]` on a `Vec<T>` field.
See [repetition and optionals](./docs/reference/grammar-examples.md#repetition-and-optionals).

### Can I transform matched text?

Use `transform` to copy or map a value that cannot fail. When parsing a
number, use `try_transform = |s| s.parse::<u16>()` in `#[adze::leaf(...)]`.
An oversized value produces a [conversion diagnostic](./docs/reference/parser-cookbook.md#fallible-numeric-conversion)
with a byte span.

### How do I handle comments?

In the [retry policy grammar](./samples/config-dsl/src/lib.rs), the `Comment`
extra uses `r"#[^\r\n]*"`. It consumes the `#` and the rest of the line.
The whitespace extra handles the line break.

## Build and Compilation

### Why does my build take so long?

The first build compiles the dependencies and runs parser generation in
`build.rs`. Use `cargo test --lib` for the edit cycle. Measure runtime
performance separately with a release build.

### Where are the generated files?

To inspect the pure Rust parser and its metadata in a debug build, run
these commands in the example library on a Unix shell.

```bash
ADZE_EMIT_ARTIFACTS=true cargo build
find "target/debug/build" -path '*/out/grammar_*/*'
```

Each grammar has a directory under the crate's build output. For the service
list, look for `grammar_services/parser_services.rs`, `grammar.ir.json` and
`NODE_TYPES.json`. If you configured a different Cargo target directory, use
its debug build directory.

### How do I debug grammar issues?

Read the first generation error. A duplicate language root points to two
types in the same module. A rejected lexer pattern identifies the failing
token. Fix that declaration and run `cargo test --lib` again. See
[lexer generation errors](./docs/reference/diagnostics-and-recovery.md#lexer-errors-during-generation)
for supported alternatives.

### The build warns about a conflict

The build continues, but without the `glr` feature the parser follows one rule
there and can reject valid input. Run `adze stats src/lib.rs` to list every
conflict. Then [rewrite the rules or add a level](./docs/how-to/handle-precedence.md#find-conflicts)
and check the exact tree. For intentional ambiguity, consult the
[support tiers](./docs/status/SUPPORT_TIERS.md) before enabling `glr`.

### Why is my keyword read as a name?

When a keyword and an identifier match the same text with equal lexical
priority, the token that comes first in the grammar wins. A longer match always
wins. Give the keyword a type of its own at the top of the module,
above every type that uses the identifier. See [fixed tokens and identifiers](./docs/reference/parser-cookbook.md#fixed-tokens-and-identifiers).

### How do I see what the parser is doing?

Start with `parse_document`. Inspect the outcome and diagnostics, then the
tree and byte ranges. The [document tooling recipe](./docs/reference/parser-cookbook.md#document-tooling-path)
shows how to get several views of one parse.

## Features and Capabilities

### How do I handle malformed input?

Use `grammar::parse(input)` when you need a typed Rust value. It returns an
error for malformed input, including input for which recovery succeeds.

Use `grammar::parse_document(input)` when tooling needs diagnostics or a
recovered document. See the [support tiers](./docs/status/SUPPORT_TIERS.md)
for the covered recovery cases.

### Can I build for WebAssembly?

The checkout has an advisory compile check for the WASM demo. From the
repository root, install the target once for the checkout's toolchain, then run:

```sh
rustup target add wasm32-unknown-unknown
cargo check --manifest-path wasm-demo/Cargo.toml --target wasm32-unknown-unknown
```

This checks compilation, not browser behavior. See the [support tiers](./docs/status/SUPPORT_TIERS.md).

### Does adze support external scanners?

External scanners are experimental. See the [support tiers](./docs/status/SUPPORT_TIERS.md)
for the tested cases and limits.

### What about incremental parsing?

Incremental parsing infrastructure exists but is experimental. See [ROADMAP.md](./ROADMAP.md).

### Can I query the parse tree?

The `query` feature covers a documented subset, including named node patterns
and captures. See [query support](./docs/reference/query-compatibility.md) for
the supported patterns and limits.

---

## Performance

### How do I measure my parser?

Measure parsing on representative inputs with a release build. Time parser
generation separately from parsing so a slow build is not mistaken for slow
parsing.

### Does adze support parallel parsing?

One parse uses one thread. You can parse many files at once, with the same grammar
or with several. Documents can move between threads or be shared. See
[Parsing from several threads](docs/reference/api.md#parsing-from-several-threads).

```rust
use rayon::prelude::*;

files.par_iter().map(|file| {
    grammar::parse(file)
}).collect()
```

---

## Contributing

### How can I contribute?

See [CONTRIBUTING.md](./CONTRIBUTING.md) and browse [GitHub Issues](https://github.com/EffortlessMetrics/adze/issues).

**Quick picks**:
- Re-enable ignored tests (1-4 hours each)
- Add documentation examples
- Write grammar cookbooks
- Performance benchmarking

### I found a bug, what should I do?

1. **Search existing issues**: Check if it's already reported
2. **Create minimal reproduction**: Simplest grammar that shows the bug
3. **Open issue**: [GitHub Issues](https://github.com/EffortlessMetrics/adze/issues)
4. **Include**: adze version, Rust version, minimal example

### Can I add a new grammar to the examples?

Yes! PRs welcome:

1. Add grammar to `example/src/your_grammar.rs`
2. Add tests with expected parse trees
3. Update `example/tests/integration.rs`
4. Submit PR

See [CONTRIBUTING.md](./CONTRIBUTING.md) for guidelines.

---

## Roadmap and Future

### What's on the roadmap?

See [ROADMAP.md](./ROADMAP.md) for current status.

---

## Still Have Questions?

- [Search public Adze issues](https://github.com/EffortlessMetrics/adze/issues) before reporting a bug.
- **Tutorial**: [docs/tutorials/getting-started.md](./docs/tutorials/getting-started.md)
- **Examples**: [example/src/](./example/src/)

Before opening a new issue, check the [support guide](./SUPPORT.md).
