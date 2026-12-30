# Troubleshooting

## Check the right project first

If you can run the Adze CLI, start with `adze doctor`. Give it the directory
of your grammar package or its `Cargo.toml`. For example, from the parent of
a starter named `calc`, these two commands examine the same project.

```bash
adze doctor --path ./calc
adze doctor --path ./calc/Cargo.toml --format json
```

If you work from the Adze source checkout, run the following command from
its root for a starter beside the checkout. Cargo may build the CLI first.
The doctor command itself only reads the target and probes the toolchain
and its linker.

```bash
cargo run --locked -p adze-cli -- doctor --path ../calc
```

Check the **project** row before acting. It normally shows the package name.
If you see the caller's package, check the relative path. If your workspace
root has no `[package]`, select a member directory. A member can use the
workspace's `Cargo.lock` even when there is no lockfile beside its manifest.

| Result | Exit | Next step |
| --- | --- | --- |
| `checks_passed` | 0 | Try the grammar and parser checks below. |
| `blocked` | 1 | Fix the first known blocker, such as invalid TOML, an old compiler or a missing linker. Rerun the same command. |
| `incomplete` | 2 | Read the action for each `unknown` or `not_run` row. Doctor could not verify that part of setup. |
| `error` | 2 | Check the reported error and include it in a minimal reproduction if it persists. |

These codes apply to doctor reports. A usage error can also exit nonzero
without producing a report. When scripting, check the `adze.doctor.v1`
schema and look up rows by `id`. Their order can change with the findings.

## A new starter has no Cargo.lock

This is expected before Cargo first resolves its dependencies. If the project
tracks a lockfile, restore that file. For a new starter you trust, run this
from the parent of `calc` with the CLI available on your PATH.

```bash
cd ./calc
cargo generate-lockfile
adze doctor --path .
```

Here `.` selects the package you just entered. If you used the checkout
command above, run `cargo generate-lockfile` in the starter, then return to
the **original checkout directory** before repeating the original command.
A relative path such as `./calc` would select a different directory after
the `cd`.

The separate Cargo step writes the lockfile and may access the registry.
Use `cargo generate-lockfile --offline` if the required packages and index
are already cached. If you are ready to build, the starter's first
`cargo test` also creates the lockfile.

If a lockfile already exists, check the selected workspace, direct dependency
versions and the pair of `adze` and `adze-tool` requirements. Keep a working
lockfile while investigating. Doctor can verify a subset of direct entries
in lockfile formats 3 and 4. It cannot establish transitive resolution or
whether all packages are available.

## No linker

Rust needs a native linker for every project, also for `cargo check`, which
builds and runs `build.rs`. If the toolchain row says that `rustc` found no
linker, or that it could not link an empty program, install the C tools.

- On Debian and Ubuntu, run `sudo apt install build-essential`. Other Linux
  distributions have similar packages for a C compiler and the C library's
  development files.
- On Windows, install the Visual Studio Build Tools with the "Desktop
  development with C++" workload, which includes the Windows SDK.

If Cargo configuration chooses a linker, such as `clang` or `mold`, doctor
does not run it. The row says that it was not checked, also when it passes.
It is `unknown` if the default linker does not work, as on a machine that has
`clang` but no `cc`.
A successful `cargo build` shows that the linker works.

## Toolchain or features are unknown

- Run `rustc --version` and `cargo --version` in the **selected package**.
  Check its `rust-toolchain.toml` and `rust-version`. The checkout uses Rust
  1.95.0. A compiler override, an included Cargo configuration, an unrecognized
  version banner or a probe timeout can prevent verification. Check your
  project settings before changing shared Cargo configuration.
- Running doctor through `cargo run` in the checkout sets `RUSTUP_TOOLCHAIN`
  to the checkout's toolchain. Doctor reports the selected package's own
  toolchain and checks the override separately. When the project selects
  an old version, update its toolchain first. If only the override is too
  old, unset the variable or run the built `adze` binary directly.
  An unknown version means the probe could not confirm the version.
  Check `rustc --version` and `cargo --version` in the selected directory.
- The starter forwards `default` to `pure-rust` and `pure-rust` to
  `adze/pure-rust`. A different profile, inherited workspace values or
  membership inferred from globs can be outside the check. Use the tests for
  your intended profile. Changing features just to make doctor pass can hide
  the original problem.

## Setup passes but building or parsing fails

From the generated starter directory, check each layer separately.

```bash
adze check src/grammar.rs
adze stats src/grammar.rs
cargo test --locked
cargo run --locked --example parse -- "1 + 2 * 3"
```

- **Grammar missing or changes ignored.** Check that `src/lib.rs` includes
  the grammar module. The starter's `build.rs` calls
  `adze_tool::try_build_parsers` on `src/lib.rs` and asks Cargo to watch
  both source files. When moving the grammar, update the module path and the
  `cargo:rerun-if-changed` lines. Look at the first build error before
  clearing any build artifacts.
- **Unexpected grouping or conflicts.** In the starter, the outer expression
  for `1 + 2 * 3` is addition. Multiplication binds more tightly. Reduce the
  failure to two operators and assert the expected typed tree. Check
  [precedence and associativity](glr-precedence-resolution.md) before changing
  the grammar.
- **Input rejected or recovered.** Compare the reported byte range with
  the input, including whitespace. Check the token pattern and the grammar's
  extra rules. A document can contain diagnostics even if a command
  completed successfully. See [Error Recovery](error-recovery.md).
- **Tests fail after a grammar edit.** Add the smallest failing input and a
  neighboring valid case. Review any snapshot changes before accepting them.
  Projects with golden tests can follow [Golden Tests Maintenance](golden-tests-maintenance.md).
- **Only deep inputs fail.** Record the smallest failing depth and whether
  failure occurs during parsing, extraction, rendering or drop. A passing
  setup check gives no guarantee about input depth or resource use.

For a slow edit cycle, `cargo check` can skip final linking, though build
scripts still run. For a WebAssembly problem, compare the failing target
with the repository's `wasm-demo/README.md` compile checks. Desktop doctor
results do not verify browser execution.

## Report a setup problem

Include the CLI version or checkout revision, operating system, the smallest
reproduction and the failing row's `id`, `status`, `message` and
`next_action`. Review the report before sharing it. Redact private package
names and paths and omit credentials, environment dumps and Cargo configuration
files. If the CLI cannot start, include the first error instead.

See the [CLI reference](../reference/cli-reference.md#doctor) for the
command's scope and output formats.
