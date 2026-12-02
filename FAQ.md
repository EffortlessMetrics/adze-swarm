# Frequently Asked Questions

> **Doc status:** for the development checkout, not a published release.
> If something here disagrees with the repo, treat the repo as truth
> and log it in [`docs/status/FRICTION_LOG.md`](./docs/status/FRICTION_LOG.md).

Common questions about adze, answered concisely.

**Can't find your question?** Ask in [GitHub Discussions](https://github.com/EffortlessMetrics/adze/discussions) or [open an issue](https://github.com/EffortlessMetrics/adze/issues).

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

For an application next to an `adze-swarm/` checkout, add these paths to the
application's `Cargo.toml`. Adjust them if your folders have different names.

```toml
[dependencies]
adze = { path = "../adze-swarm/runtime" }

[build-dependencies]
adze-tool = { path = "../adze-swarm/tool" }
```

Follow [QUICK_START.md](./QUICK_START.md) to define a grammar and build the parser.

### Where are the examples?

- **Quick Start**: [QUICK_START.md](./QUICK_START.md) - 5-minute calculator
- **Full Examples**: [example/src/](./example/src/) - arithmetic, JSON, more
- **Tutorial**: [docs/tutorials/getting-started.md](./docs/tutorials/getting-started.md)

### What's the smallest example?

```rust
#[adze::grammar("tiny")]
mod grammar {
    #[adze::language]
    pub struct Number {
        #[adze::leaf(pattern = r"\d+")]
        value: String,
    }
}

fn main() {
    let result = grammar::parse("42");
    println!("{:?}", result);
}
```

Don't forget `build.rs`:
```rust
fn main() {
    adze_tool::build_parsers(&std::path::PathBuf::from("src/main.rs"));
}
```

---

## Grammar Definition

### How do I handle whitespace?

Mark it as `#[adze::extra]`:

```rust
#[adze::extra]
struct Whitespace {
    #[adze::leaf(pattern = r"\s")]
    _ws: (),
}
```

This tells the parser to skip whitespace anywhere.

### How do I set operator precedence?

Use `#[adze::prec_left(N)]` where higher N = tighter binding:

```rust
#[adze::prec_left(1)]  // Lowest precedence
Add(Box<Expr>, #[leaf(text = "+")] (), Box<Expr>),

#[adze::prec_left(2)]  // Higher precedence
Mul(Box<Expr>, #[leaf(text = "*")] (), Box<Expr>),
```

This makes `2 + 3 * 4` parse as `2 + (3 * 4)`.

### How do I handle optional elements?

Use `Option<T>`:

```rust
pub struct FunctionCall {
    name: String,
    args: Option<Arguments>,  // Optional arguments
}
```

### How do I handle repetition (lists)?

Use `Vec<T>`:

```rust
pub struct ArgumentList {
    #[adze::repeat]
    #[adze::delimited(#[leaf(text = ",")] ())]
    args: Vec<Expression>,
}
```

### Can I transform matched text?

Yes! Use the `transform` parameter:

```rust
Number(
    #[adze::leaf(
        pattern = r"\d+",
        transform = |s| s.parse::<i32>().unwrap()
    )]
    i32
)
```

### How do I handle comments?

Mark them as `#[adze::extra]`:

```rust
#[adze::extra]
struct Comment {
    #[adze::leaf(pattern = r"//[^\n]*")]
    _comment: (),
}
```

---

## Build and Compilation

### Why does my build take so long?

The first build includes parser generation.

**Tips**:
- Use `cargo build --release` only when needed
- The parser generation happens in `build.rs`, not at runtime

### Where are the generated files?

Set `ADZE_EMIT_ARTIFACTS=true` to see generated files:

```bash
ADZE_EMIT_ARTIFACTS=true cargo build
ls target/debug/build/*/out/
```

You'll see:
- `grammar.json` - Tree-sitter grammar
- `parser.c` - Generated parser (if using C backend)
- Parse tables (if using pure-Rust backend)

### How do I debug grammar issues?

1. **Enable artifact emission**:
   ```bash
   ADZE_EMIT_ARTIFACTS=true cargo build
   ```

2. **Check generated grammar**:
   ```bash
   cat target/debug/build/*/out/grammar.json
   ```

3. **Look for conflicts**: Build output shows shift/reduce conflicts

4. **Use tests**: Write tests for grammar rules individually

### Build fails with "conflict detected"

The parser generator found a conflict. Start here:

1. **Add precedence**: Use `#[prec_left]` or `#[prec_right]`
2. **Restructure grammar**: Make it unambiguous
3. **Check GLR coverage**: If the conflict is intentional, consult the [support tiers](./docs/status/SUPPORT_TIERS.md) before enabling `glr`

### How do I see what the parser is doing?

Enable logging:

```bash
RUST_LOG=debug cargo run
```

Or use the parse tree visitor.

---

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

Not currently. Parsing is single-threaded. You can parse multiple files in parallel though:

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

- **Check**: [GitHub Issues](https://github.com/EffortlessMetrics/adze/issues)
- **Ask**: [GitHub Discussions](https://github.com/EffortlessMetrics/adze/discussions)
- **Report Bugs**: [GitHub Issues](https://github.com/EffortlessMetrics/adze/issues)
- **Tutorial**: [docs/tutorials/getting-started.md](./docs/tutorials/getting-started.md)
- **Examples**: [example/src/](./example/src/)

**Can't find an answer?** Open a discussion - we'll add it to this FAQ!
