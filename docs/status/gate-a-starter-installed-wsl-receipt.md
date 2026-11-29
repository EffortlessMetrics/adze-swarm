# Gate A5 — Starter-Installed WSL Receipt (bounded)

> Bounded WSL2 execution only. This does **not** prove Gate A5 at gate
> scope: the frozen candidate, `ubuntu-latest`/fixed-runner platform, and
> `package_first_qualified` claim are not established here. #1125 = Full
> #853; #325 Option B = audit-only (no public mutation/publish).
> Stacking: branch `swarm/gateA-starter-installed` is directly on
> `origin/main`; PR queue #1299–#1310 is not landed and is not included.

## Receipt header

| Field | Value |
|---|---|
| Candidate `C` | `29dd540faf50b5fab3be25fcfd1ad930777d338f` (`origin/main`) |
| Tree `T` | `80fefded30ffde86cec06c4234240b561f234cf9` |
| OS/arch | Linux 6.6.87.2-microsoft-standard-WSL2 x86_64 (WSL2 Ubuntu) |
| Target | `x86_64-unknown-linux-gnu` |
| rustc / cargo | 1.95.0 (59807616e 2026-04-14) / 1.95.0 (f2d3ce0bd 2026-03-21) |
| `Cargo.lock` SHA-256 | `c317afb7ce090516cbb2e72d478d9711a48ef78b60a7b3e0b34a3517465b0a97` |
| Log (ignored, retained locally) | `target/wsl-journey.log`; receipt `target/local-release-receipt.json` |
| Evidence root | `/home/steven/adze-gateA-evidence-29dd540f` (WSL) |

## WSL environment findings (terminal blockers, now resolved for this run)

1. A Windows-created worktree (`.git` file containing
   `H:/Code/Muse/adze-swarm/.git/worktrees/...`) is not a git repo to WSL
   git. The run set `GIT_DIR`/`GIT_WORK_TREE` to the `/mnt/h/...`
   equivalents; without this `git rev-parse` fails in WSL.
2. A non-login `wsl -- bash script.sh` resolves system cargo 1.75.0, which
   cannot parse `edition2024`. The run prepended `$HOME/.cargo/bin` to
   `PATH`, yielding rustc/cargo 1.95.0. A `bash -lc` invocation also works.
3. An untracked runner script inside the checkout correctly trips the
   journey's clean-source guard (`release qualification requires clean
   tracked, submodule and untracked source state`, exit 1). The runner was
   kept outside the checkout; `target/` is git-ignored and does not trip it.

## Executed commands (WSL, in order)

Runner script (outside checkout, `/mnt/h/Code/Muse/wsl-gateA-run.sh`):
sets `PATH`, `GIT_DIR`, `GIT_WORK_TREE`,
`CARGO_TARGET_DIR=$HOME/adze-gateA-target`, `CARGO_INCREMENTAL=0`,
`TMPDIR=$HOME/adze-gateA-tmp`, then:

| # | Command | Exit | Selected/executed |
|---|---|---|---|
| 1 | `cargo test --locked -p xtask --bin xtask test_starter -- --nocapture` | `STARTER_TEST_EXIT=0` | **9 passed / 0 failed / 0 ignored**, 213 filtered |
| 2 | `cargo run -q -p xtask -- verify-local-release-install --version 0.10.0 --dry-run` | `DRYRUN_EXIT=0` | plan only: 12 crates, `adze-cli`/`adze` (not an install claim) |
| 3 | `cargo run -q -p xtask -- verify-local-release-install --version 0.10.0 --receipt-out target/local-release-receipt.json --artifacts-out $HOME/adze-gateA-evidence-29dd540f` | `JOURNEY_EXIT=0` | 12 crates published; see starter commands below |

Terminal line of the WSL run, previously pending:

```text
JOURNEY_EXIT=0
WSL_EXIT=0
```

Corroborated by the host tool exit (0) and by the parsed receipt JSON
(`source_commit` = candidate above, re-read from WSL with exit 0).

## Starter journey (from receipt JSON, schema v2)

Published 12 crates into isolated registry `adze-local` (publish order
1–12: `adze-bdd-governance-core` … `adze-cli`, all `0.10.0`; checksums in
`target/local-release-receipt.json`), installed `adze-cli`, ran
`adze init calc` outside the workspace, then:

| Command | Exit | Success | Evidence |
|---|---|---|---|
| `starter-cargo-test` (`cargo test`) | 0 | true | starter tests: 3 passed in generated parser suite (precedence/recovered-document excerpts in receipt) |
| `starter-parse-valid` (`cargo run --example parse -- "1 + 2 * 3"`) | 0 | true | `Add(Number(1), (), Mul(Number(2), (), Number(3)))` |
| `starter-parse-invalid` (`cargo run --example parse -- "1 + @"`) | 1 | false (expected) | `unexpected token "@", expected one of: number at 1:5` — invalid input rejected, no prefix parse |

## Claim boundary

Receipt `claim_boundary`: "local archive preparation and observed starter
commands; install resolution/binary provenance and cross-platform
qualification remain incomplete; not crates.io proof", and
`package_first_qualified: false`. Therefore Gate A5 (and C2, which consumes
the same journey) remain **unproved at gate scope**; this receipt closes
only the pending WSL terminal-exit item for the starter-installed lane at
candidate `29dd540f`. No behaviour change was required: the journey passed
on current `origin/main` once the WSL environment above was set.
