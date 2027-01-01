# adze-cli

Command-line tools for Adze grammar development and validation.

The `adze` binary can initialize clean grammar projects, build parser artifacts,
validate grammar files, print grammar statistics, and report the current Adze
CLI version. It is a user-facing companion to the `adze` runtime and
`adze-tool` build-time code generation crate.

This crate is part of the [Adze](https://github.com/effortlessmetrics/adze)
workspace, an AST-first grammar toolchain for Rust. To write a grammar, see the
[`adze`](https://crates.io/crates/adze) crate.

For usage and options, run `adze --help` or `adze <command> --help`.
The binary shares its name with the runtime library. To build its Rustdoc
pages from the checkout without overwriting the library pages, run
`cargo doc --locked -p adze-cli --bin adze --no-deps --target-dir target/cli-docs`.

## Common Commands

Install version 0.11.0 with `cargo install adze-cli --version 0.11.0 --locked`.
The [crates.io install receipt for 0.10.0](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/published.txt)
covers Linux x86_64. Windows and macOS were not tested. This page describes the
version in this checkout, so some details can differ. The commands also work with an `adze` binary built from this checkout.

```bash
adze init calc
cd ./calc
cargo test
cargo run --example parse -- "1 + 2 * 3"
```

The `init` command creates a directory named after the Cargo package.
Use `--output "My projects"` to choose its parent. Follow the printed
directory command in a POSIX shell on Unix or PowerShell on Windows.
Existing nonempty directories are left alone.

Use a name that starts with a letter and contains only ASCII letters,
digits, hyphens and underscores. Rust keywords such as `type` and `Self`
are rejected. In imports, `Json-Lang` becomes `json_lang`. If lowercasing
creates a keyword, the library gets a `_parser` suffix, so `Type` exposes
`type_parser`. The same suffix avoids conflicts with `adze`, `std`, `core`,
`test` and `grammar`.
The generated README shows the exact imports and how to extend the
grammar with a subtraction rule and a test.

Other useful commands:

```bash
adze doctor --path .
adze doctor --path . --format json
adze check src/grammar.rs
adze stats src/grammar.rs
adze build .
adze build src/grammar.rs
adze build . --output path/to/artifacts
```

## Command reference

Use `adze --help` to list commands and `adze help parse` for a specific
command. Use `adze -V`, `adze --version` or `adze version` to check which
version you have. Angle brackets mark required values. Square brackets
mark optional arguments.

This table covers the CLI built from this checkout. See the separate
[crates.io install check](https://github.com/EffortlessMetrics/adze-swarm/issues/325).

| Invocation | Options |
| --- | --- |
| `adze [OPTIONS] <COMMAND>` | `-v, --verbose`, `-h, --help`, `-V, --version` |
| `adze init [OPTIONS] <NAME>` | `-o, --output <OUTPUT>` |
| `adze build [OPTIONS] [PATH]` | `-o, --output <OUTPUT>`, `-w, --watch` |
| `adze parse [OPTIONS] <GRAMMAR> <INPUT>` | `-f, --format <FORMAT>` (alias `--output`), `--dynamic`, `--symbol <SYMBOL>` |
| `adze test [OPTIONS] [PATH]` | `-u, --update` |
| `adze doc [OPTIONS] <GRAMMAR>` | `-o, --output <OUTPUT>` |
| `adze check [OPTIONS] <GRAMMAR>` | — |
| `adze stats [OPTIONS] <GRAMMAR>` | — |
| `adze version [OPTIONS]` | — |
| `adze doctor [OPTIONS]` | `--path <PATH>`, `--format <FORMAT>` |
| `adze help [COMMAND]` | — |

For the nine application commands (`init` through `doctor`), use `-v`
or `--verbose` before or after the command to send debug logs to standard
error. An explicit `RUST_LOG` filter takes precedence. The `help` command
and the help and version flags return before logging starts.

`build`, `test` and `doctor` default to the current directory. `test --update`
sets `INSTA_UPDATE=always` and can rewrite snapshots. Review the diff.
`parse --output` selects a [format](#parsing-input) and writes to standard
output. It defaults to `tree`. Dynamic loading is unavailable. The CLI refuses
`--dynamic` before loading a library and ignores `--symbol` in static mode.

### Exit status

| Result | Status |
| --- | --- |
| Successful command, help or version request | 0 |
| Invalid command or arguments rejected by Clap | 2 |
| Ordinary command failure, such as a missing grammar or a dynamic parse request | 1 |
| [Doctor report](#inspecting-a-project) | 0 for pass, 1 for a blocker, 2 for an incomplete check or internal error |

These are the ordinary outcomes for this version. A process interrupted
by a signal can have a different status. For `parse`, a zero exit means
the requested output was produced. Check `metadata.outcome` and
`diagnostics` in `document-json` before accepting the input.

### Inspecting a project

Run `adze doctor --path <directory-or-Cargo.toml>` to check local setup.
The project row shows the selected package name when it contains up to 64
ASCII letters, digits, hyphens or underscores. Other names and full paths
are omitted. Select a member package when the workspace root has no package.

A fresh starter has no `Cargo.lock` until Cargo resolves its dependencies.
In a new starter, run `cargo generate-lockfile` or the first `cargo test`.
Then run `adze doctor --path .` there, or repeat your original command
from the original directory. These separate Cargo commands can access the
network. Restore a tracked lockfile if one is missing.

On Linux and Windows, the CLI runs the Rust and Cargo version probes in
the selected project with toolchain auto-install disabled. Each probe
has a five-second limit and bounded output. Doctor checks compiler
overrides in the environment, ancestor Cargo configuration and Cargo
home. It reports an incomplete check for overrides or included config
files whose effect a PATH-only probe cannot establish. An inherited
`RUSTUP_TOOLCHAIN`, which `cargo run` and `cargo +toolchain` set for the
commands they start, is probed separately. The row reports the project's
own selection and names the override when the two differ. An old version
in either selection blocks setup. A failed version probe leaves that
selection unknown. If the CLI cannot confirm process cleanup, it stops
probing and reports an error. Only recognized
stable releases can pass. Nightly builds and unrecognized version banners
produce an incomplete check.

When both versions pass, doctor also asks the project's `rustc` to link an
empty program in the system's temporary directory, with a limit of 30
seconds. The toolchain row is blocked if `rustc` finds no linker, or finds
one that cannot link, for example because the C library's development files
or the Windows SDK are missing. If the environment or Cargo configuration
chooses a linker for this machine, with `linker` or in `rustflags`, doctor
does not run it. The row says that this linker was not checked. It passes if
`rustc` can link with its default linker, and is incomplete otherwise, since
the configured linker may still work. A linker for another target is not
checked.

Doctor reads the manifest and an existing Cargo.lock (format 3 or 4).
It checks the selected package and direct dependency versions, including
the matching Adze runtime and build tool. If the project uses another Adze
version than the CLI, the row names both and the check is incomplete. It
recognizes standalone
projects and simple literal workspace members like `calc` and `./calc`.
If the workspace manifest has an `exclude` list, or names the member with a
pattern such as `crates/*`, the check is incomplete and the exit code is 2.
It checks the starter's
`default` → `pure-rust` → `adze/pure-rust` forwarding. For local path
dependencies it also reads the `adze` and `adze-tool` manifests to check
that they declare the requested features. More complex layouts, inherited
values and other profiles can produce an incomplete report. No dependency
resolution, building or lockfile repair takes place.
The checks do not establish registry availability, transitive resolution,
effective compiler flags or parser correctness.

If the features row is incomplete, check aliases in `[features]` and any
features forwarded to a local `adze` or `adze-tool`. For example, using
`dep:helper` anywhere in a manifest removes Cargo's automatic `helper`
feature for that optional dependency. To keep `helper` available to other
features, define `helper = ["dep:helper"]` in the same `[features]` table.
Doctor checks local names and references. A feature name can start with
`_`, an ASCII digit or a character allowed at the start of a Unicode
identifier. Later characters can include `.`, `+` and `-`. Cargo resolves
the full feature graph.

Both output formats use exit code 0 for passed checks, 1 for a known
setup blocker and 2 for incomplete checks or an internal error. Follow the
next action on each unsuccessful row. Use `--format json` for the
`adze.doctor.v1` report.

On Linux, each probe runs under the same process supervisor as
`adze parse`. The supervisor needs access to `/proc` and Linux process
file descriptors. If it has to collect children left by a probe, doctor
reports an incomplete check. Run `rustc --version` and `cargo --version`
in the project directory and check any wrappers on your PATH.

### Generating parsers

Run `adze build` in a starter or select a Rust file with
`adze build src/grammar.rs`. A project directory uses `src/lib.rs`,
then `src/main.rs` or `src/grammar.rs` if the earlier entry points are
absent. You can run this outside Cargo without setting `OUT_DIR`.

The default output is `<project>/target/adze-build/grammar_<name>/parser_<name>.rs`.
Use `--output` to select another directory. Give each grammar a unique name.
If two outputs resolve to the same path, or a parser directory is a broken
symbolic link, fix the names or links and rerun the build.

The CLI finishes generating all parsers before replacing any of them. A
grammar error leaves existing parsers intact. Each output is installed
separately, so a filesystem error can leave earlier files updated. The writer
refuses to replace a loaded source file, a hard link to one, a symbolic link
or a read-only file.

`adze build --watch` watches Rust files under the selected directory or
the parent of a selected file. It detects edits to sibling modules and
atomic saves. After a successful initial build it keeps watching through
later errors. Writing generated parsers does not trigger a rebuild, even
when the system temporary directory is inside the watched tree.

### Documenting a grammar

Put `///` comments on the grammar module, types and fields. In a starter
project, use either command to read them as Markdown.

```bash
adze doc src/grammar.rs
adze doc src/lib.rs --output docs/grammar.md
```

Each documented item gets a heading with its name, followed by a
list of its documented variants and fields. The first command prints
Markdown to stdout. The second follows the
modules in `src/lib.rs` and creates the `docs` directory if needed. Use a
separate file for the output. Invalid or missing modules stop generation
before the command replaces existing documentation.

### Fixing a grammar error

In a generated starter, run `adze check src/lib.rs` to check the grammar
and its imports. If the message points into `src/grammar.rs`, edit that file.
Line and column numbers start at one. For example, if `pub enum { ... }`
produces `expected identifier`, restore the name in `pub enum Expr { ... }`
and run the same check again. Use `adze stats src/lib.rs` for the resulting
parser counts.

If changing the starter's number pattern to `r"[0-9]+$"`
produces `unsupported lexical pattern`, follow the location for
`Expr::Number` to the leaf in `src/grammar.rs`. A token cannot use an
anchor such as `$`. Restore `r"\d+"` to match one number, and let the
grammar decide what may follow it. Run `adze check src/lib.rs` and
`adze build .` again. A rejected pattern leaves the previous parser in
place, so a file already on disk cannot confirm the edit succeeded.

For a missing `mod rules;` in `src/lib.rs`, restore either `src/rules.rs` or
`src/rules/mod.rs`. If the declaration uses `#[path = "custom.rs"]`, check
`src/custom.rs` or correct the attribute.

A missing required module, two matching module files or a circular
import stops `check`, `stats`, `build` and `doc`. Fix the declaration or
the file at the reported location. If a missing file depends on a
`#[cfg]` condition, the first three commands warn and inspect the
available grammars. Documentation requires every input to protect source
files. A syntax error in a file that was found still stops all four commands.

The CLI does not evaluate Cargo features or expand macros. When a
`cfg_attr` condition could change the module path, pass the grammar file
directly and run `cargo test` with the features you intend to ship.

### Parsing input

Pass the file that declares a single top-level `#[adze::grammar(...)]` module.
For the starter this is `src/grammar.rs`. The crate entry point `src/lib.rs`
imports that module and works for `check`, `stats`, `doc` and `build`.

`adze parse` compiles that file as a crate of its own. If it is `src/lib.rs`
with a `pub` grammar module, the crate's other modules can use `crate::` paths
as usual. The temporary crate depends only on `adze`, so a file that uses
another package does not compile there. Call the grammar's `parse()` from a
test or an example in your project instead.

Static `adze parse` output is still advisory. The default `tree`, `json`,
`sexp`, `dot`, and document projection modes compile a temporary
single-grammar runner, call the generated `parse_document()` helper, and
project document-backed output. Use generated Rust parsers and the
`parse()` / `parse_document()` APIs for stable product parsing contracts until
the CLI parse surface is promoted with proof.

The parse command exposes the ADZE-SPEC-0008 projection names:

```bash
adze parse src/grammar.rs input.txt
adze parse src/grammar.rs input.txt --output json
adze parse src/grammar.rs input.txt --output sexp
adze parse src/grammar.rs input.txt --output dot
adze parse src/grammar.rs input.txt --output document-json
adze parse src/grammar.rs input.txt --output tree-json
adze parse src/grammar.rs input.txt --output diagnostics-json
adze parse src/grammar.rs input.txt --output ambiguity-json
```

A zero exit means the command produced the requested output. In
`document-json`, inspect `metadata.outcome` and `diagnostics` for syntax
problems. The CLI does not extract typed values. A decimal token such as
`65536` can parse cleanly and still exceed a `u16` field. In your application,
use `grammar::parse(source)` or `document.ast::<Root>()` with your root type
to check conversions.

If the command reports `static runner protocol rejected` or
`static runner output rejected`, it could not read a trustworthy result.
Check stderr for the grammar path and the specific error before editing
the input. The private header requires a JSON object with named fields.
The CLI also rejects repeated member names in the projection objects it
reads, including two spellings of the same name using JSON escapes. It
never chooses between conflicting outcomes or prints a partial tree.

These modes are intended for single-file grammar smoke checks and tooling
receipts. They are not a stable CLI/WASM schema contract.

Format map: `tree` renders the document tree; `json` prints the full
`document-json` envelope (not a minimal tree); `sexp`/`dot` project the
selected tree; `document-json`/`tree-json`/`diagnostics-json`/`ambiguity-json`
emit the named projection verbatim. `--format` and `--output` are aliases.

With the default `tree` format, the tree goes to stdout. When the document
reports a problem, stderr includes its outcome, error and diagnostic counts,
and the retained diagnostics in order. Closing stderr does not suppress
the tree or change the command status. The displayed line and byte column
start at one. Byte ranges are zero-based and exclude the end. A successful
command can report recovered or failed syntax. Use `document-json` for
structured checks.

Deeply nested trees can produce large amounts of indentation in pretty JSON.
On Linux and Windows the generated runner checks the response size before
allocating the formatted output. If a full tree exceeds the limit, use
`--output diagnostics-json` or `--output ambiguity-json` to request only
those details, or try a smaller input.

## Static runner process limits on Linux

One temporary Cargo-build-and-run invocation may capture up to **64 MiB of
stdout** and **1 MiB of stderr** (one MiB is 1,048,576 bytes). Capture stops with
an error if either stream exceeds its limit; incomplete output is never printed
as a successful projection. The stdout budget includes the private response
header (at most 4096 bytes including its LF) and the unchanged public payload.
The invocation has one **600-second deadline** covering execution and pipe
reads. Progress does not restart it. When the leader exits, the helper allows
up to **2 seconds** to drain its output and **2 seconds** to confirm descendant
cleanup. These phases may overlap. Handling an error and collecting the final
helper report can take additional time.

On Linux the CLI starts a private helper called the warden for each static
runner. It acts as a child subreaper, so it can also collect descendants that
leave the runner's process group. Before returning a successful result the CLI
requires a clean leader exit, a complete helper report followed by EOF, a clean
helper exit and confirmation that no children remain. Unverified cleanup
fails the command. A natural nonzero exit keeps its status and diagnostics.

This path needs Linux subreaper support, access to `/proc` and process file
descriptors (`pidfd_open` and `pidfd_send_signal`) for safe cleanup. The helper
checks these facilities on itself before launching Cargo. A host policy can
still prevent cleanup of a particular descendant, which fails the command.
The private launch request is limited to **1 MiB**. Leave
`ADZE_RUNNER_CUSTODY` unset or use `ADZE_RUNNER_CUSTODY=warden`. Other values
are rejected before Cargo runs. The CLI never retries with process-group
cleanup alone.

On SIGINT or SIGTERM the CLI requests cleanup, restores its signal handlers
and unwinds the temporary runner directory before relaying the signal.
Inherited ignored signals stay ignored. Custom cancellation handlers and a
child auto-reap policy are refused before starting the runner.

Linux capture also refuses execution when the CLI is PID 1, including namespace
init processes; their special default-signal behavior is outside this boundary.
A failed signal-disposition restoration prevents later captures in that CLI
process. Cancellation already dispatched on another thread is either returned
to the capture owner or relayed after restoration, including during a later
capture; it cannot silently disappear when one capture finishes.

Run only trusted local grammars. The helper provides no sandbox, and forcibly
killing the CLI or its helper can prevent cleanup.
The existing argv, input path, environment and inherited Cargo working directory
are preserved. Platforms other than Linux and Windows retain the existing runner
path and are not qualified for these capture, deadline or cleanup bounds.
Public projection schemas and parser outcome semantics are unchanged.

## Static runner process limits on Windows

The Windows path targets Windows 10 / Windows Server 2016 and newer. It uses the
same stdout, stderr, execution and drain limits above, with **2 additional
seconds** to confirm that its owned job is empty. The helper belongs to that job
from process creation, before it starts Cargo. Ordinary inherited descendants
remain owned even if Cargo or the helper exits first. Before reporting success,
the CLI waits for any remaining job members to exit and checks that the job is
empty. If a process exits between the accounting and process list queries,
the CLI accepts a shorter complete list only when fresh accounting confirms
its size and the lifetime assignment count is unchanged. While processes are
still exiting, Windows can count one that it no longer lists. The CLI then
reads both again. These checks share the original cleanup deadline. A list
that stays incomplete, an unverified member or a new assignment during
cleanup fails the command. Closing the CLI also
closes the job's non-inherited handle.

The private launch request has a **1 MiB encoded-byte limit**, including its
header, counts and UTF-16 fields. Oversized or malformed requests fail before
external execution. Arguments preserve their Windows code units, input paths
keep their spelling, and environment changes retain their order. Cargo still
uses Rust's standard command handling and the CLI's inherited working directory,
including its Cargo configuration discovery. Cache reuse remains disabled.

Ctrl-C and Ctrl-Break cancel capture, clean up the job and unwind the temporary
runner directory before this CLI exits with Windows status `0xC000013A`.
Inherited ignored Ctrl-C remains ignored. The CLI does not broadcast a console
event to its caller. Forced termination or console closure can prevent Rust
unwinding; the job still provides descendant custody, while temporary-directory
removal is not guaranteed in those cases. This remains trusted local grammar
execution, with the same public schemas and parser outcomes.

Native qualification is specific to the tested Windows image, architecture and
toolchain. A Linux receipt or a Windows cross-compilation is not Windows process,
console or installed-package proof.

## Static runner builds and cache admission

Static parsing builds a temporary runner through Cargo on every invocation.
The parser is always generated and compiled from the current grammar files,
so an edited grammar never runs with an earlier parser. Changing the input
always parses fresh. Progress messages go to stderr; document output owns
stdout.

The first parse also compiles Adze and its dependencies, which takes most of
the time. The CLI keeps those compiled dependencies for later parses, and
Cargo checks that each one is current before using it.

- **Location:** `$XDG_CACHE_HOME/adze`, or `~/.cache/adze` on Linux and
  `~/Library/Caches/adze` on macOS, and `%LOCALAPPDATA%\adze` on Windows.
  Set `ADZE_RUNNER_CACHE_DIR` to move it.
  The directory must be private to you, and other users must not be able to
  write to its parents. On Linux it must also allow programs to run.
  On Windows it must be on a local drive with access lists, such as NTFS,
  and only you, SYSTEM and Administrators may have access to it and to what it
  holds. Its path must be shorter than about 70 characters, because the
  Microsoft linker cannot open paths over 259.
  Otherwise the CLI compiles everything on each parse. Run with
  `RUST_LOG=adze=debug` to see the reason.
- **Size:** about 400 MB for one toolchain. The CLI empties the directory
  before a parse if it holds more than 2 GiB and no other parse is using it.
  You can delete it whenever no parse is running.
- **Turning it off:** set `ADZE_RUNNER_CACHE=off`.
- **Your own target directory:** if you set `CARGO_TARGET_DIR`,
  `CARGO_BUILD_TARGET_DIR` or `build.target-dir` in a Cargo configuration
  file, the CLI builds there instead. A configuration file that uses `include`
  also turns the kept dependencies off.

If the temporary parser fails to build, check the reported grammar file
with `adze check src/grammar.rs`. For example, an undefined operand in
the starter's addition rule should name both the missing symbol and
`Expr_Add`. Correct the type in `src/grammar.rs` and repeat the parse.

A missing package in offline mode needs a different fix. Cargo resolves
the temporary parser separately from the starter. Include `adze` with the
`serialization` and `glr` features, `adze-tool` as a build dependency and
`serde_json` with `raw_value` when preparing your cache or vendor directory.
A successful `cargo test` in the starter only covers its own dependencies.

Direct cached-executable reuse is disabled while issue #1067 is open. Every
parse builds its own runner, whatever the cache directory already holds. A
stored runner may only be used if its key names everything the build read, and
turning reuse on is a separate decision.

```bash
adze parse src/grammar.rs input.txt
ADZE_RUNNER_CACHE=off adze parse src/grammar.rs input.txt
```

The disabled cache is covered by isolated fixtures for future admission work. It
does not yet provide a supported zero-Cargo warm-hit path. Its builds are pinned
in four ways:

- **Grammar files** are compiled from a private copy of the bytes in the key, so
  an edit during the build cannot matter. Ordinary and inline modules and
  literal raw-data includes below the grammar's directory are copied. Explicit
  or conditional module paths, modules declared inside a block, Rust `include!`
  fragments, opaque macro invocations, attribute arguments that name an include
  macro, syntax the scanner cannot parse, and a C scanner beside the grammar
  refuse the cache.
- **Dependencies** come from a lockfile that the first build records and later
  builds use with `--locked`. Path and git dependencies refuse the cache, so a
  CLI built from a checkout never uses it.
- **Cargo configuration** files that Cargo would find are part of the key. One
  that includes other files, sets `[env]`, replaces a dependency with local sources, or
  selects a compiler, a wrapper, a target or a target runner refuses the cache.
- **Environment:** Cargo and rustc inherit only a fixed list of variables, all part
  of the key, such as `PATH`, `HOME`, `RUSTFLAGS`, `RUSTUP_TOOLCHAIN` and
  `CARGO_PROFILE_*`. `RUSTC`, `RUSTC_WRAPPER` and similar variables refuse the
  cache. The key also covers the full `rustc -vV` output. The cache adds variables
  that place the target and temporary directories; those are not in the key.

Like Cargo, this trusts the registry sources Cargo has extracted and the
installed toolchain and linker. Production admission stays off.

A cached build keeps its compiled dependencies in a second directory,
`runner-deps-<version>-pinned`. The next cached build removes them if the
compiler, a listed variable or the Cargo configuration has changed, or above
2 GiB. One build at a time can use them; another one compiles its own. After an
interrupted build they stay unused until you delete the directory. The build's scratch project is
removed afterwards, unless a process of the build may still be running.

This disabled executable cache and the kept dependencies use the same root
directory, so the checks above cover both on Unix and Windows. Platforms
without such a check use neither.
The dormant owned-store layout has at most 32 permanent slots, 128 durable run
tokens, and 1 GiB of reserved or published artifact bytes. A complete artifact
allowance is recorded before writing; each namespace record and its one
replacement are limited to 64 KiB. Nonblocking namespace/slot locks and tokens
bound to the physical store, generation and owner replace pathname/age-based
cleanup. Retirement requires an exclusive slot, no durable owners, and matching
file identities and digests. An invalid manifest can only trigger retirement
of the exact generation checked before a rebuild. Old cache layouts, unrelated
files and permanent coordination files are preserved.
Executable hashing has no measured performance guarantee; #869 owns reporting.

Dormant cache IO now refuses over-budget files while reading: manifests are
limited to 1 MiB, executables to 256 MiB, retained lockfiles to 4 MiB, and the
grammar closure to 64 MiB across at most 256 files. Executable hashing and
exclusive publication copies stream through an 8 KiB buffer. A length reported
by the filesystem is only an early check; the read loop enforces the limit if
a file grows. These are refusal thresholds, with no claim that every generated
runner fits them. The artifact reservation bounds only internally copied
artifacts; Cargo never receives the store's staging path. Compiler scratch
and filesystem latency remain separate unqualified requirements.

A stored executable is exposed through a durable execution lease. Destruction,
PID, age, timeout, output status and successful decoding never release its
reservation. Only a cleanup receipt does: the Linux warden or the Windows job
proves that no process of that run is left, and the receipt names the lease it
was started for. A runner that fails is released in the same way. A run that is
interrupted or times out has no receipt and stays reserved, and other platforms
never use a stored runner. A
semantic result followed by store-finalization failure cannot trigger another
parse. Orphan reservations require explicit administrative recovery after old
owners and descendants are proved absent. None of this enables production
reuse or qualifies Windows ACLs, network filesystems or power-loss durability.

The dormant direct-runner and Cargo-build paths, fresh Cargo execution and
rustc fingerprint acquisition share the same process boundary. On Linux and
Windows the 64 MiB stdout / 1 MiB stderr capture limits, 600-second absolute
deadline and 2-second drain and cleanup budgets also apply to these sites.
Process setup, cancellation, capture and coordination refusals propagate as
errors; they never trigger a fresh fallback. A concurrent first fingerprint
probe refuses immediately, and only a successful fingerprint is memoized.
Completed nonzero rustc output leaves the partial candidate unavailable.

Both runner execution paths request private protocol version 2 and preserve
actual failed-child status before decoding. Cargo and rustc bytes are raw
process output. The fresh Cargo run and a stored runner inherit the CLI cwd and
environment. The dormant cache build and its rustc probe start in the cache
directory with only the listed variables. This does not extend cache admission
or platform support claims.

## Windows notes

First `adze parse` compiles a temporary runner and may look hung on Windows;
wait for the `compiling temporary parse runner` line. Color/emoji output may
render as boxes in older consoles. Grammar discovery matches `*grammar*.rs`.

Dynamic parse mode is unavailable in 0.11.0. `adze parse --dynamic` fails
immediately without loading any shared library; parse statically with
`adze parse <grammar.rs> <input>` instead. See the dynamic-loading guide for
the current non-claim boundary.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.
