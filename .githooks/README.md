# Git hooks for Adze

Both hooks check the checkout in which Git invokes them. They leave
formatting fixes and staging to you. The build checks can write Cargo
artifacts.

## Installation

Start in the [repository root](../CONTRIBUTING.md#git-hooks). Check
`git config --show-origin --get core.hooksPath` and any existing hooks
before changing the configuration. A missing setting normally means Git
uses the hooks directory in its Git metadata.

```sh
git config --local core.hooksPath .githooks
```

This relative path works in a linked worktree. The local configuration
normally applies to all worktrees of this repository. If your team uses a
hook manager, coordinate with its owner before replacing the setting.
For a standard clone with a `.git` directory, `.githooks/install.sh` can
instead install symlinks in `.git/hooks`. Those links point to one checkout.
Changing their target's permissions also changes a tracked file.

Use Bash, Git, `diff` with `--strip-trailing-cr`, `jq` and the checkout’s
Rust toolchain with rustfmt and Clippy. The offline Cargo checks need dependencies already available. On a
fresh checkout, run `cargo fetch --locked` while connected if needed.

## Available hooks

### Pre-commit

1. Check the selected Git index and working tree for disabled Rust files.
2. Check for conflict markers when ripgrep is available. Collect the
   staged Rust paths, excluding deletions. Stop on missing files,
   symbolic links, unreadable changes or partially staged Rust files.
3. Run rustfmt in check mode on those paths. A staged `mod child;`
   declaration does not opt an unstaged `child.rs` into the check.
   A staged child is checked in its own right.
4. Run the affected-package Clippy checks when packages were identified,
   then check GOTO indexing for the staged Rust files. Inspect the output
   to see which checks ran.

### Pre-push

The disabled-file scan also runs on a first push. The hook requires
`jq` and uses the checkout's upstream to decide whether to run the
remaining checks. With no upstream or no new commits relative to it,
the hook exits early. This is not a check of all refspecs in a push.

For the full path, expect a check for disabled files in the outgoing
history, `cargo fmt --all -- --check`, per-package Clippy checks, GOTO
indexing checks and library tests for GLR, IR and tablegen. The formatting
check reads the **working tree**, including uncommitted edits. A formatter
error stops the push and leaves those edits alone.

## Troubleshooting

### Partial staging errors

Inspect the staged and unstaged changes separately.

```sh
git status --short
git diff --cached
git diff
```

If both diffs include the same Rust path, separate any changes you want to
keep out of the commit before retrying. A staged deletion does not select
a new, untracked file at the same path.

If Git shows no unstaged change, check `git ls-files -v` for a lowercase
marker (assume-unchanged) or `S` (skip-worktree). The hook compares
the staged blob with the file on disk, allowing LF and CRLF endings.
An attribute filter that transforms source can also make the two differ.
Check your sparse checkout or the relevant attributes before changing
an index flag.

### Targeted formatting

Read the diagnostics first. If there is a style difference, use the
command printed by the hook. For example, to format the runtime crate
root on its own and inspect the result, run

```sh
rustfmt --config skip_children=true -- ./runtime/src/lib.rs
git diff -- ./runtime/src/lib.rs
```

Stage the intended changes after review. For a broader formatting pass,
`just fmt` checks workspace members and standalone fixtures. `just fmt-fix`
**writes files**. Inspect the diff before committing.

### Disabled test files

Run `bash scripts/check-test-connectivity.sh`. Check both the index and
the path on disk, including ignored files. Restore the `.rs` filename, or
stage the intended removal. For a temporary exclusion, use a documented
`#[ignore = "reason"]` on the test. This scan only checks filenames.

### Reproduce the hook checks

Run `python3 -B scripts/test_disabled_tests.py -v` from the repository
root. The tests use temporary Git repositories and exercise rustfmt
directly. They replace later build steps with test commands.
Run [the relevant project checks](../CONTRIBUTING.md#local-checks) to
test your changes.

## Environment variables

- `RUN_EXTENDED=1` requests the extra pre-commit Clippy feature checks.
- `RUN_QUICK_TESTS=1` requests advisory pre-commit tests.
- `RUN_FULL_TESTS=1` adds `cargo test --workspace` on the full pre-push path.
