# adze-tool

Build-time code generation tool for Adze grammars.

Extracts grammar definitions from Rust source files annotated with Adze macros
and generates Tree-sitter JSON grammars and parser code. Typically invoked via
`adze_tool::build_parsers()` in a crate's `build.rs`.

This crate is part of the [Adze](https://github.com/effortlessmetrics/adze)
workspace -- an AST-first grammar toolchain for Rust.

`adze-gen init` is retired and creates or modifies no files. Use the
canonical `adze init` command from the `adze` CLI to create a grammar project.

## Inspect a build

Run `ADZE_DEBUG_FILE=1 cargo build -vv` in a project that calls
`adze_tool::build_parsers`. Find its `OUT_DIR` in Cargo's verbose output.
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
