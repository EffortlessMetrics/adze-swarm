# Check when Cargo rebuilds a grammar

Run these manual checks on Linux to distinguish a real parser rebuild from
a stale executable. They use Rust 1.95.0, a C toolchain and locally cached
dependencies. From the checkout root, fetch the fixture's dependencies once.

```sh
cargo fetch --locked --manifest-path tool/tests/fixtures/build_invalidation/Cargo.toml
```

Each successful script prints a receipt path. Keep the receipt and adjacent logs
together. A passing run describes the tested project and machine. It does
not establish Windows behavior, parser throughput or direct runner reuse.
Run Python with assertions enabled. The input and fallback checks refuse
`-O` and `PYTHONOPTIMIZE` when assertions are disabled.

By default each check owns a fresh directory. It sets both
`CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR` there so a shared cache
cannot redirect intermediate files. For the two exercises that accept
`--target-dir`, choose a directory dedicated to that exercise and checkout.
They change generated files in the selected directory. The input check
can run a package-scoped `cargo clean` there.

To check interruption and timeout handling without compiling a project, run
`python3 -B tool/tests/fixtures/build_invalidation/test_controls.py`.
The first two drivers stop and reap their Cargo child on Ctrl-C and
mark incomplete runs as `not_qualified`.

## Check an unchanged build

```sh
python3 tool/tests/fixtures/build_invalidation/check.py
```

This runs `cargo run --offline --locked` twice. The only change between runs
is the state left by Cargo. Both binaries must parse `hello` as
`Word { value: () }` using the grammar in `src/authored.rs`. A counter
outside the project records each call to the fixture's build script.
The driver gives each run 180 seconds and saves its logs on failure.

Expect both runs to print `tiny-fixture-ok` in their saved stdout and the
build script invocation count to remain at one. A second invocation on
unchanged inputs can mean the generator is watching its own output.

## Exercise edits and recovery

```sh
python3 tool/tests/fixtures/build_invalidation/exercise_inputs.py
```

This copies the fixture into an owned temporary project and keeps its target
and invocation counter external. It checks initial/no-change builds, root and
child edits, missing and added modules, alternative candidate ambiguity and
recovery, module relocation, an external `#[path]` child edit, debug artifacts,
backend selection and source/output overlap. Each case records input hashes
and the actual build counter. The total budget is 600 seconds, with at most
180 seconds per Cargo command. A timeout fails the check.

Changing [file logging](../../../README.md#inspect-a-build) should rerun the
build script. Enabling it must add a summary under the active `OUT_DIR`.
Rebuilding with the same setting must reuse the parser. Disabling logging
must leave the previously saved logs untouched.

The removal case accepts regeneration or an explicit compiler error about the
missing parser. After a compiler error the check cleans its fixture package
and rebuilds. Running a stale binary is a failure.

A project can use a pure Rust runtime without declaring a local
`pure-rust` feature. With `ADZE_USE_PURE_RUST` unset and
`ADZE_EMIT_ARTIFACTS=true`, that project exercises both generators. The
check moves aside earlier generated parser files. Both the Rust parser and
`parser.c` must be recreated. It checks Cargo's reported link libraries
before and after each backend switch and verifies the parsed value.

For a separate check of the tool library without the build-script feature,
run `cargo check --locked --offline -p adze-tool --lib --no-default-features`
after caching the workspace dependencies.

## Optional generation failure and C fallback

Run `python3 tool/tests/fixtures/build_invalidation/exercise_optional_failure.py`
in the same offline Rust environment. Its unique proof directory contains the
standalone project, Cargo logs, build-script directives, grammar JSON, actual
compiled C archive snapshots and a JSON receipt.

The empty Rust consumer loads grammar-only root/child files outside rustc's
module graph. Its build script makes the owned Rust parser output path a
directory. Rust generation then warns about a write failure after loading
the source. C compilation must still succeed. An unchanged build must reuse
the previous results. Editing only the child token must rerun the build script and
refresh both grammar JSON and the C archive despite that optional failure.
Removing the blocker and legitimately editing build.rs proves recovery.
Expect invocation counts of 1, 1, 2 and 3. Reserve `--expect-stale` for
reproducing the historical 1, 1, 1, 2 failure against an older tool. It
requires the C archive to stay stale after the source-only edit.

## What Cargo watches

The build script tracks the root, loaded modules, their parent directories
and potential locations of missing modules. A change to a sibling file can
therefore trigger regeneration. It also tracks `ADZE_USE_PURE_RUST`,
`ADZE_EMIT_ARTIFACTS`, `ADZE_DEBUG_FILE`, `RUST_LOG` and `ADZE_REQUIRE_TS_CLI`.
Cargo owns its package, feature, target and output settings.

When the input list may be incomplete or a watched source directory would
include `OUT_DIR`, the build script asks Cargo to rebuild conservatively.
This avoids recursively watching generated files. These checks do not cover
every possible Rust include or environment dependency.
