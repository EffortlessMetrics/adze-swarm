# adze-tool

Build-time code generation tool for Adze grammars.

Extracts grammar definitions from Rust source files annotated with Adze macros
and generates Tree-sitter JSON grammars and parser code. Typically invoked via
`adze_tool::try_build_parsers()` in a crate's `build.rs`.

This crate is part of the [Adze](https://github.com/effortlessmetrics/adze)
workspace -- an AST-first grammar toolchain for Rust.

`adze-gen init` is retired and creates or modifies no files. Use the
canonical `adze init` command from the `adze` CLI to create a grammar project.

## Return a build failure to Cargo

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    adze_tool::try_build_parsers(std::path::Path::new("src/lib.rs"))?;
    Ok(())
}
```

The checked helper returns the grammar path and cause on failure. The
legacy `build_parsers` helper still panics on the same error. A failed
build can leave files from earlier stages or grammars in `OUT_DIR`.

Enable a local `pure-rust` feature or set `ADZE_USE_PURE_RUST=1` to require
Rust generation and skip C. Otherwise C compilation is required. The
optional Rust pass on that route emits a Cargo warning if it fails.
If Cargo reuses `OUT_DIR`, a successful C build also replaces stale
generated Rust modules for these grammars with a compile error that
includes the cause. This matters when a dependency enables
`adze/pure-rust` without a matching local feature. Fix the grammar
and rebuild to regenerate the modules. C-only consumers can continue
using the compiled C parser.

## Build only Rust parsers

A build script that always generates Rust parsers can leave out the C
generator, the C compiler driver and the command-line parser:

```toml
[build-dependencies]
adze-tool = { version = "0.10.0", default-features = false, features = ["pure_rust_parsers"] }
```

Select Rust generation as described above. A build that asks for a C parser
fails and names the missing `build_parsers` feature. C and C++ scanners need
that feature too. The `adze-gen` command needs the `cli` feature.

## Inspect a build

Run `ADZE_DEBUG_FILE=1 cargo build -vv` in a project that calls
`adze_tool::try_build_parsers`. Find its `OUT_DIR` in Cargo's verbose output.
Look there for `adze-debug-*.log`. Each invocation tries to write a separate
summary. With debug assertions enabled the pure Rust builder also records a
trace per grammar with rules and parse table details. If a log cannot be
written, parser generation continues. Inspect logs before sharing them.

Only `1` and `true` opt in. Unset the variable to stop recording. Earlier
builds could write `adze_debug.txt` in the project or a grammar log in the
system temp directory. `RUST_LOG=debug` still enables console diagnostics.
`ADZE_EMIT_ARTIFACTS=true` controls generated artifacts separately.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.
