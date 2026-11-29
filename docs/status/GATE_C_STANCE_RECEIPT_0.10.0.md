# Gate C stance receipt — 0.10.0 (bounded, audit-only)

> Executed 2026-11-29 on Windows `x86_64-pc-windows-msvc`, Git Bash,
> rustc/cargo 1.95.0. This witnesses C1's publish-stance row on Windows;
> it is **not** a Gate C pass. #1125 Full #853; #325 Option B audit-only
> — no publish, tag, or public mutation.
> Stacking note: PRs #1299–#1310 are unlanded; this lane is based directly
> on `origin/main`, not on those branches.

## Freeze header

| Field | Value |
|---|---|
| Candidate C | `29dd540faf50b5fab3be25fcfd1ad930777d338f` |
| Tree T | `80fefded30ffde86cec06c4234240b561f234cf9` |
| Cargo.lock SHA256 | `c317afb7ce090516cbb2e72d478d9711a48ef78b60a7b3e0b34a3517465b0a97` |
| Branch | `swarm/gatec-stance-win` (worktree `adze-wt-gatec-stance`) |

## Defect fixed in this lane

`scripts/check-publish-stance.sh` false-failed 27/27 on Windows Git Bash:
`cargo metadata` emits `C:\...` manifest paths that Git Bash `grep`
cannot open, Windows Python adds CRLF endings, and `echo -e` mangled
backslash escapes (`\a`). The script now normalizes drive paths to MSYS
`/c/...` form and strips CR in Python, selects the first working
`python3`/`python` interpreter (the WindowsApps `python3` shim fails
under Git Bash), distinguishes a missing manifest file from a missing
`publish` key, and prints paths with `printf %s` instead of `echo -e`.
Linux/POSIX paths are unchanged.

## C1 rows executed at C

| Check | Command | Exit | Result |
|---|---|---|---|
| Publish stance (Windows) | `./scripts/check-publish-stance.sh` (Git Bash) | 0 | **27 OK / 0 FAIL** of 27 workspace packages |
| Publish stance (negative) | remove `publish` from `crates/linecol-core/Cargo.toml`, re-run, restore | 1 | `FAIL crates/linecol-core/Cargo.toml: missing explicit publish key`, 27 checked |
| Release graph | `cargo run -q -p xtask -- check-release-graph` | 0 | 12 crates match ledger order |
| Publish order | `./scripts/publish-order.sh` (Git Bash) | 0 | 12-crate order printed |

## Still unproved at gate scope (unchanged)

- C1 full provenance: no full local-registry install receipt on this
  candidate; `adze-ir`/`adze-glr-core` tarball verify remains blocked by
  their mutual dependency cycle and needs the local-registry receipt as
  its provenance proof (see the `swarm/gate-c-provenance` lane receipt).
- C2: no fixed-runner criterion perf run on this candidate; local/hosted
  numbers are smoke only per the candidate-receipt plan §5.
- Gate C overall stays `stale`/`missing` per
  `docs/status/GATE_853_MAP.md`; this receipt covers the stance row only.
