# CLI Reference

Use the [command table](https://github.com/EffortlessMetrics/adze-swarm/blob/main/cli/README.md#command-reference)
for a quick lookup of arguments, flags and aliases. The sections below
show how to run each command and interpret its output.

> **Current support note:** `adze init`, `adze check`, `adze stats`, `adze build`,
> `adze test`, `adze doctor`, `adze version` and `adze doc` are implemented. Static `adze parse` emits
> document-backed tree, S-expression, DOT, and JSON representations from a Rust
> grammar file. The CLI remains **Stabilizing**, and public JSON projections
> remain **Experimental**; see [Support Tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md).
> Dynamic (`--dynamic`) parsing is unavailable and rejects the request before
> loading a library.

## Run From a Checkout

From the repository root, use the checkout's pinned Rust toolchain to
build the CLI and list the available commands.

```bash
cargo run --locked -p adze-cli -- --help
```

The examples below use `adze` as shorthand. From the checkout root,
replace the leading `adze` with `cargo run --locked -p adze-cli --`
and supply paths relative to that directory. `build`, `test` and `doctor`
default to the current directory. To test a grammar project in a sibling
directory, pass the path explicitly.

```bash
cargo run --locked -p adze-cli -- test ../my-grammar
```

This page describes the checkout, which may be newer than the release. To use the
release, run `cargo install adze-cli --version 0.11.0 --locked`. The
[crates.io install receipt for 0.10.0](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/published.txt)
covers Linux x86_64. Windows and macOS were not tested.

## Global Options

### `--verbose, -v`

Send debug logs to standard error when running an application command.
Help requests and the `--version` flag return before logging starts.
The first record shows the CLI version, architecture and operating system. Static
parsing reports the requested format. For a temporary runner, the Cargo
duration includes building and running it. An explicit
[`RUST_LOG` filter](#rust_log) takes precedence. Standard output stays
available for the requested result.

```bash
adze --verbose parse grammar.rs input.txt
```

### `--help, -h`

Use `-h` for a summary and `--help` for the full description. For example,
the long help for `parse` explains the output formats and JSON schemas.

```bash
adze --help
adze parse --help
adze help parse
```

### `--version, -V`

Use `adze --version` or `adze -V` at the top level. The
[`version` command](#version) prints the same version.

## Commands

### `init`

Create a new adze grammar project.

**Usage:**
```bash
adze init <NAME> [OPTIONS]
```

**Arguments:**
- `<NAME>` - A single project-directory name; existing non-empty destinations are refused

**Options:**
- `--output, -o <DIR>` - Output directory (default: current directory)

**Example:**
```bash
# Create an arithmetic starter project named json-parser
adze init json-parser

# Create in specific directory
adze init json-parser --output ~/projects/
```

**Generated Structure:**
```
json-parser/
├── Cargo.toml
├── build.rs
├── src/
│   ├── lib.rs
│   └── grammar.rs
├── tests/
│   └── parse.rs
├── examples/
│   └── parse.rs
└── README.md
```

### `doctor`

Check setup without building the selected project, resolving dependencies
or creating a lockfile. The default target is the current directory.
To check a different project, pass its directory or manifest.

```bash
adze doctor --path ./calc
adze doctor --path ./calc/Cargo.toml --format json
```

Both formats report the same four checks. On Linux and Windows, doctor
probes Rust and Cargo versions in the selected directory, then links an
empty program in the temporary directory to find a missing linker. It reads the
manifest, looks for matching direct dependencies in the project or workspace
lockfile and checks the starter's feature declarations. It cannot verify
parser behavior, registry availability or effective Cargo resolution.

The `adze.doctor.v1` JSON report contains a `summary`, `exit_code` and
`checks`. Each check has an `id`, `status`, `message` and `next_action`.
A completed report returns 0 when all four checks pass, 1 for a known
blocker and 2 for incomplete checks or an internal error.
See [Troubleshooting](../guide/troubleshooting.md) for missing lockfiles,
workspace selection and what to share in a bug report.

### `build`

Build grammar parsers from adze grammar definitions.

**Usage:**
```bash
adze build [PATH] [OPTIONS]
```

**Arguments:**
- `[PATH]` - Path to grammar file or directory (default: current directory)

**Options:**
- `--output, -o <DIR>` - Parser artifact directory (default: `<project>/target/adze-build`)
- `--watch, -w` - Watch for changes and rebuild automatically

**Examples:**
```bash
# Build grammar in current directory
adze build

# Build specific grammar file
adze build src/grammar.rs

# Watch for changes
adze build --watch
```

Use a unique name for each grammar. A failed grammar check or generation
step leaves existing parsers in place. Each completed parser replaces its own
output file, so an operating system error during replacement can leave some
outputs updated. The CLI refuses to replace loaded source files, their hard
links, symbolic links and read-only files.

After the initial build succeeds, `--watch` watches for Rust file changes
and retries when you save a repair. It ignores its own temporary parser
files even if your temporary directory is inside the project.

### `parse`

Choose the file with a single top-level `#[adze::grammar(...)]` module.
For an initialized starter, run `adze parse src/grammar.rs input.txt`. The
crate entry point imports the module and works for `check` and `build`.

**Status:** `adze parse <grammar.rs> <input>` implements the following static
representations through the generated grammar's document path:

| Format | Output |
| --- | --- |
| `tree` (default) | Indented selected tree on stdout. Parse problems appear on stderr with byte ranges, one-based lines and one-based byte columns. |
| `sexp` | Selected-tree S-expression. |
| `dot` | Selected-tree Graphviz graph. |
| `json`, `document-json` | Full document JSON (`adze.document.v1`). |
| `tree-json` | Tree projection (`adze.tree.v1`). |
| `diagnostics-json` | Diagnostic projection (`adze.diagnostics.v1`). |
| `ambiguity-json` | Ambiguity projection (`adze.ambiguity.v1`). |

Static parsing compiles a temporary runner. Build progress goes to stderr;
stdout contains the selected representation. The CLI is Stabilizing and these
public JSON projections are Experimental. Their implementation does not change
those [support tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md).

Dynamic mode is unavailable: `--dynamic` returns an error before loading any
library.

**Usage:**
```bash
adze parse <GRAMMAR> <INPUT> [OPTIONS]
```

**Arguments:**
- `<GRAMMAR>` - Rust grammar file path; shared-library parsing is unavailable
- `<INPUT>` - Input file to parse

**Options:**
- `--format, -f <FORMAT>` - Output format (alias `--output`): `tree` (default), `json`, `sexp`, `dot`, `document-json`, `tree-json`, `diagnostics-json`, `ambiguity-json`
- `--dynamic` - Request dynamic parsing (currently rejected before library loading)
- `--symbol <SYMBOL>` reserves a dynamic symbol name (default `language`). Static parsing ignores it.

**Static Parsing Examples:**

```bash
# Print the selected tree
adze parse grammar.rs input.txt

# Choose another static representation
adze parse grammar.rs input.txt --format sexp
adze parse grammar.rs input.txt --output dot
adze parse grammar.rs input.txt --output document-json
```

When `adze parse` exits zero, it has written the requested representation to
stdout. Check `metadata.outcome` and `diagnostics` in `document-json` to
distinguish complete syntax from recovered or failed syntax.

**Typed conversion is a separate step.** For example, `65536` matches
`[0-9]+`. A document can report `complete` with no diagnostics even though
converting the digits to `u16` fails. To check typed values, call
`grammar::parse(source)` or extract the root with `document.ast::<Root>()`
using your grammar's root type. Handle the returned errors in either case.

Use `adze check` to validate a grammar or `adze build` to generate parsers for a
Rust application.

**Dynamic Mode Boundary:**

```bash
adze parse --dynamic libtree-sitter-json.so input.json
```

This command returns a nonzero exit with an unavailable-mode error. It does not
load the library or emit a parse result.

### `test`

Run tests for adze grammars.

**Usage:**
```bash
adze test [PATH] [OPTIONS]
```

**Arguments:**
- `[PATH]` - Grammar project directory or its `Cargo.toml` (default: current directory)

**Options:**
- `--update, -u` - Update test snapshots

**Examples:**
```bash
# Run tests
adze test

# Update snapshots
adze test --update
```

This runs `cargo test` in the selected project. If the project uses `insta`,
`--update` sets `INSTA_UPDATE=always` for that test run.

### `doc`

Use `adze doc <GRAMMAR> [-o <FILE>]` to render Markdown from Rust doc
comments on an Adze grammar and its items. From a generated project you can pass either the grammar file or the crate
entry point. These two commands document the same starter grammar.

```bash
adze doc src/grammar.rs
adze doc src/lib.rs --output docs/grammar.md
```

Without `--output` the command writes Markdown alone to standard output.
For a project with several grammars, each gets a heading. Use `///` above
the grammar module, types, variants and fields. Each documented type gets a
heading with its name and a list of its documented members. Blank lines and Markdown
indentation are preserved. Literal `#[doc = "..."]` attributes also work.
Module lookup follows the parser generator. It handles the starter's
`#[path = "grammar.rs"]` in `src/lib.rs`. Some nested `#[path]` declarations
resolve differently from rustc. If the reported location is wrong, pass the
grammar file directly. Macros such as `include_str!` in doc attributes
are not evaluated.

`--output` (or `-o`) creates missing parent directories. Choose a separate
Markdown file. The command refuses to replace any source file it read,
a hard link to a source, a symbolic link or a read-only file. If a module
is missing or invalid, fix the reported file and run the command again.
The previous documentation stays in place.

### `check`

Run `adze check <GRAMMAR>` to parse the Rust source and construct the
grammar's parser tables in a temporary directory. In a starter, use the
entry point to follow module imports or select the grammar directly.

```bash
adze check src/lib.rs
adze check src/grammar.rs
```

The command finds the grammar mistakes that stop a Cargo build. It doesn't
check Rust types and names, such as the type that a `transform` returns. Run
`cargo build` for those.

A valid grammar can still print a warning such as `true` can never match. The
command succeeds, but the parser reads that text as something else. See
[literals that can never match](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/diagnostics-and-recovery.md#literals-that-can-never-match).

For a Rust syntax error, follow the first file, line and column to the source
that needs fixing. The numbers start at one. When an imported file fails,
the next line points to the module declaration. For instance, a missing
enum name produces `expected identifier`. Restore the name in
`pub enum Expr` and repeat the check.

All commands that read a grammar refuse source nested more than 4,096 levels
deep, counting module files inside the files that import them. The error gives
the position. A long run of tokens without a comma, semicolon or closing brace
counts as nested, so split a very long expression into several.

If `src/lib.rs` declares `mod rules;` and neither candidate exists,
the error lists `src/rules.rs` and `src/rules/mod.rs`. Restore the intended file
or correct the declaration. With `#[path = "custom.rs"]`, check the named
file instead.

For a nested declaration in `src/rules.rs`, `mod child;` normally uses
`src/rules/child.rs` or `src/rules/child/mod.rs`. An explicit
`#[path = "custom.rs"] mod child;` in the same file uses `src/custom.rs`.
Inside a function or other block, a file module needs an explicit path.
For example, `fn f() { #[path = "helper.rs"] mod helper; }` in
`src/rules.rs` reads `src/helper.rs`. Keep only one candidate for a
declaration and remove any circular imports.

The CLI checks the same Rust module bodies it passes to the generator.
It does not expand macros or determine your Cargo features. A missing
required import stops `check`, `stats`, `build` and `doc`. If a missing file
depends on `#[cfg]`, the first three commands warn and inspect the available
grammars. Documentation requires every input. Syntax errors in files that are
present stop all four commands.

As in Rust, `mod r#type;` looks for `type.rs` or `type/mod.rs`. Module
identifiers use Unicode NFC normalization. An explicit `#[path = "..."]`
uses the filename as written.

The CLI recognizes constant conditions such as `true`, `any()` and
`not(any())`. For example, `#[cfg(all())] mod rules;` requires the file.
If a `cfg_attr` path depends on your target or features, select the
grammar file directly and run your project's tests with the intended
Cargo configuration.

### `stats`

Use `adze stats <GRAMMAR>` to see the state, symbol and conflict counts
for each grammar that the parser builder constructs.

```bash
adze stats src/lib.rs
```

Under the conflict count, each line names the rules that compete and the
tokens where they do. See [Find conflicts](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/how-to/handle-precedence.md#find-conflicts).

The counts depend on your grammar and the generator version. A conflict
alone does not tell you how an ambiguous input will parse. Test the
expected tree for a specific expression.

### `version`

Run this when reporting an issue or checking which binary is on your
`PATH`.

```bash
adze version
```

For the 0.11.0 CLI the output is `adze 0.11.0`. Read the `schema` field
of a JSON document separately to identify its format version.

## Dynamic Loading

Dynamic parsing is unavailable. `--dynamic` rejects the request before loading
any shared library or resolving a symbol. Changing `--symbol`, choosing a
platform-specific library suffix, or rebuilding with the `dynamic` feature does
not provide a working CLI dynamic parser. Use a trusted Rust grammar with the
static path instead.

The remaining dynamic-mode contract is tracked in
[#872](https://github.com/EffortlessMetrics/adze-swarm/issues/872). No supported
plugin ABI, library validation or platform coverage is implied by the flag.

## Execution Trust and Resource Limits

Static parsing compiles and executes a temporary Rust runner that includes the
supplied grammar. Treat the grammar, its dependencies and the Cargo build
configuration as executable code under your normal local trust boundary. This
is **not a sandbox**; do not run an untrusted grammar on the assumption that Adze
restricts its filesystem access or prevents code execution.

The current CLI has no enforced input-size cap, process deadline, bounded
stdout/stderr capture or process-tree teardown guarantee. It collects the child
process output before validating it. Output validation is not a memory, CPU,
stack-depth or arbitrary-code safety guarantee. These process-boundary gaps
remain tracked in
[#1066](https://github.com/EffortlessMetrics/adze-swarm/issues/1066).

Completed successful runner output must be valid UTF-8 and one JSON payload
with the requested existing schema and required serializer fields. A nonzero
child exit remains an error even if stdout looks valid. These checks validate
the response format. Check the document's diagnostics for syntax problems
and run typed extraction to validate the values.

## Environment Variables

### `RUST_LOG`

Control logging output:

```bash
# Show all debug information
RUST_LOG=debug adze parse grammar.rs input.txt

# Show only warnings and errors
RUST_LOG=warn adze build
```

### `ADZE_RUNNER_CACHE` and `ADZE_RUNNER_CACHE_DIR`

These control the compiled dependencies that `adze parse` keeps on Linux and
macOS. Set `ADZE_RUNNER_CACHE=off` to compile everything on each parse. Set
`ADZE_RUNNER_CACHE_DIR` to a private directory to move them. The
[CLI README](https://github.com/EffortlessMetrics/adze-swarm/blob/main/cli/README.md#static-runner-builds-and-cache-admission)
has the default location, the size limit and what turns this off.

### `ADZE_EMIT_ARTIFACTS`

Set `ADZE_EMIT_ARTIFACTS=true` when building a pure-Rust grammar with
Cargo to inspect the grammar IR and node kinds. See
[generated artifacts](../guide/parser-generation.md#generated-artifacts)
for the command and file names.

For CLI diagnostic logging, use [`RUST_LOG`](#rust_log) or `--verbose`.
`ADZE_LOG_PERFORMANCE` belongs to the
[experimental builder](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime2/src/builder.rs) in the
[unpublished runtime](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime2/Cargo.toml). For timing a command or
a parse, follow [Performance Optimization](../guide/performance.md).

### `INSTA_UPDATE`

A normal `adze test` removes the inherited `INSTA_UPDATE` value before
running Cargo in the selected project. Use `adze test --update` only when
you intend to accept all snapshot changes from the run. It sets
`INSTA_UPDATE=always` for that child process and can overwrite existing
snapshots without a review prompt.

For individual review, run Cargo directly in the project directory.
These POSIX shell commands assume the project uses `insta` and the
`cargo-insta` tool is installed. Changed tests fail and leave proposed
snapshots for review.

```bash
INSTA_UPDATE=new cargo test
cargo insta review
```

See [Test a generated grammar](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/how-to/test-grammars.md)
for an example with the arithmetic starter.

## Exit Status

The CLI has these ordinary exit statuses in 0.11.0.

| Status | Meaning |
| --- | --- |
| 0 | The command completed, including a request for help or the version. |
| 1 | The command failed, for example because a grammar is missing or dynamic parsing is unavailable. |
| 2 | Argument parsing failed, for example because a required input is missing or a format name is invalid. |

[`doctor`](#doctor) also uses 1 for a setup blocker and 2 for an
incomplete check or internal error. Look for its report before interpreting
the number. An interruption by a signal can have a different status.
The CLI can report a child process's status in a diagnostic and return
its own failure code.

A successful `parse` can still carry a recovered document or diagnostics.
Check `metadata.outcome` and `diagnostics` in `document-json` to decide
whether the syntax was clean.

## Configuration Files

### `rust-toolchain.toml`

The repository tests the following Rust toolchain pin. The workspace and current
`adze`, `adze-tool`, and `adze-cli` manifests declare `rust-version = "1.95.0"`.
Use the tested pin for checkout-based development:

```toml
[toolchain]
channel = "1.95.0"
components = ["rustfmt", "clippy"]
```

The package edition belongs in `Cargo.toml` (`edition = "2024"`), rather than
inside the `[toolchain]` table.

### `.gitignore` Additions

In a new Cargo project, exclude the build output directory. Check the
existing rules before adding an entry.

```gitignore
/target/
```

Cargo puts the generated Rust parser in `OUT_DIR`. Keep your grammar
source, `build.rs` and any hand-written scanner files under version
control. Check [where Cargo writes the generated files](../guide/parser-generation.md#generated-artifacts)
if you use custom build directories.

## Troubleshooting

### Dynamic Requests

`adze parse --dynamic ...` is intentionally unavailable. It does not become a
supported parser by changing a library path, exported symbol or Cargo feature.
Use the static Rust grammar path; see [Dynamic Loading](#dynamic-loading).

### Static Runner Failures

Read stderr for the build or runner error. Check the grammar and input paths,
the available Rust toolchain, and the referenced dependencies. Successful
output goes to stdout; do not combine stderr with stdout when consuming JSON.

Tree, S-expression and DOT rendering retain the existing recursive JSON decoder
limit. JSON forwarding has separate deep-output controls, but those controls do
not establish an arbitrary-depth or bounded-resource guarantee. Changing to GLR
is not a general cure for a renderer-depth or process-resource failure.

### Debugging and Repeated Parsing

```bash
adze --verbose parse grammar.rs input.txt
```

Each static parse creates a temporary runner and invokes Cargo. The first
one also compiles Adze and its dependencies. The CLI
[keeps those](https://github.com/EffortlessMetrics/adze-swarm/blob/main/cli/README.md#static-runner-builds-and-cache-admission)
for later parses. It always generates and compiles the parser from the
current grammar. Reusing the finished runner is still open under
[#1067](https://github.com/EffortlessMetrics/adze-swarm/issues/1067). Applications that repeatedly
parse with an already compiled grammar can call `grammar::parse` or
`grammar::parse_document` directly. No relative speed or GLR performance claim
follows from this advice.

## Integration Examples

### Shell Scripting

This example records document output from a trusted static grammar. It reports
command completion only; downstream tooling must inspect the document's
canonical outcome and diagnostics to decide whether parsing was clean.

```bash
#!/usr/bin/env bash
set -eu

output=$(mktemp)
trap 'rm -f -- "$output"' EXIT

if adze parse grammar.rs input.txt --output document-json >"$output"; then
    cat "$output"
    printf '%s\n' 'Document emitted; inspect its outcome and diagnostics.' >&2
else
    printf '%s\n' 'Adze command failed; see stderr.' >&2
    exit 1
fi
```

### CI/CD Pipeline

For a project with a committed `Cargo.lock`, run these steps from the
project root with the CLI on `PATH`. Pass the snapshot policy directly
to Cargo.

```yaml
# GitHub Actions example
- name: Validate Grammar
  run: adze check src/grammar.rs

- name: Test Grammar
  env:
    INSTA_UPDATE: "no"
  run: cargo test --locked
```

### Editor Integration

In a starter project with `adze` on `PATH`, add this task to
`.vscode/tasks.json`. If the file already has a `tasks` array, append
just the task object.

```json
{
    "version": "2.0.0",
    "tasks": [
        {
            "label": "Check Adze grammar",
            "type": "process",
            "command": "adze",
            "args": ["check", "src/grammar.rs"],
            "problemMatcher": []
        }
    ]
}
```
