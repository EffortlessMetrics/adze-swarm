# Cache stack plan on consolidated warden (decisions #1125 / #325)

Status note, 2026-11-29. Landing order only; no cache code is landed by
this note. Cache stays DISABLED until the whole stack below is landed
and re-qualified: the consolidated warden branch keeps cache admission
off (no `runner_cache` integration, no `build_key` minting on that
branch).

## Base

`swarm/warden-cache-consolidated` on `origin/main` `e1868d4a`:

1. `3d9bffd4` scanner snapshot slice (#1323, via consolidated `5b5dd0e9`
   plus repair `299e3cd0` on current-main lexer)
2. `8ffd8ed6` + `b7045171` + `e79fecdf` Linux descendant warden (#1323 /
   PR #1323 head `e79fecdf`)
3. `c7e3a1c6` + `9fe08892` pidfd PID-reuse hardening
4. `d85e3888` production wiring behind `ADZE_RUNNER_CUSTODY=warden`
5. `a1f42d32` hang repair: validate terminal frame before joining
   output readers, 2s EOF bound, detach readers on custody failure

The warden receipt type landed there is
`runner_warden::OwnedCleanupReceipt`
(`OwnedCleanupReceipt::from_custody` + `WardenOutput::owned_cleanup_receipt`):
minted only on Natural terminal + frame EOF + clean warden/leader exit
+ verified descendant exhaustion. Later cache steps must consume this
type; they must not mint a parallel receipt.

## Exact cache serial stack (in order, on top of the base above)

| Step | Commit | Subject |
| --- | --- | --- |
| 1 | PR #1160 head (`swarm/1067-runner-cache`, tip `11d5c0da`) | runner cache candidate + corrupt-entry gaps |
| 2 | `1f1c15c9` | compiled-input envelope as cache admission precondition (#1067) |
| 3 | `b6b9a3b5` | envelope identity-gap repairs (#1067) |
| 4 | `e2759b73` | owned pre-build lock and grammar custody for dormant cache (#1067) |
| 5 | `ad0557fa` re-applied | mint cache cleanup receipt from Linux warden custody for leased runners |

Do not reorder 3/4: both branch from `1f1c15c9`, not from each other.
Do not take `ad0557fa` from its original branch tip wholesale; re-apply
its diff onto step 4 so it consumes the consolidated
`OwnedCleanupReceipt` instead of the pre-pidfd warden copy it was
written against (`05ec4cf0` line).

## File conflicts per step (observed by simulation, 2026-11-29)

Simulation: cherry-pick / `git merge-tree` probes from
`swarm/warden-cache-consolidated` (`299e3cd0`) in a scratch worktree;
scratch branch deleted after probing.

- Step 1 (#1160 head): introduces `cli/src/runner_cache.rs`,
  `cli/src/runner_cache_store.rs`, `cli/src/runner_invocation.rs` and
  cache tests; footprint vs consolidated base also touches
  `cli/src/main.rs` (cache wiring in the runner path). Expect content
  conflicts in `cli/src/main.rs` where #1160 wiring meets the
  `ADZE_RUNNER_CUSTODY=warden` block from `d85e3888`. No warden file
  conflicts: #1160 head predates the warden.
- Step 2 (`1f1c15c9`): only `cli/src/runner_cache.rs` (+538). Clean
  only after step 1; picking it directly onto the consolidated base
  gives `DU cli/src/runner_cache.rs` (file absent on base) — proof it
  must not precede step 1.
- Step 3 (`b6b9a3b5`): only `cli/src/runner_cache.rs` (+179/-27).
  Applies on step 2; no cross-file conflicts.
- Step 4 (`e2759b73`): only `cli/src/runner_cache.rs` (+316/-24), but
  branched from `1f1c15c9` in parallel with step 3.
  `git merge-tree b6b9a3b5 e2759b73` reports a content conflict in
  `cli/src/runner_cache.rs` (envelope identity vs pre-build lock
  regions). Resolve by keeping both: envelope hashing/identity from
  step 3 and owned lock/grammar custody from step 4; warm reuse must
  remain disabled (`build_key` stays `None`) after resolution.
- Step 5 (`ad0557fa` re-applied): `cli/src/main.rs` (+56) and
  `cli/src/runner_invocation.rs` (+51/-13). Picking it directly onto
  the consolidated base gives `UU cli/src/main.rs` and
  `DU cli/src/runner_invocation.rs` (file exists only after step 1).
  After steps 1-4, expect the `main.rs` custody block to conflict
  with the consolidated warden wiring: keep the consolidated
  `custody_path(ADZE_RUNNER_CUSTODY)` gate and feed its
  `OwnedCleanupReceipt` into the leased-runner receipt minting; do
  not resurrect the pre-pidfd warden copy from `05ec4cf0`.

## Qualification after landing the stack

- WSL: `runner_warden_contract` full, warden receipt unit tests
  (`runner_warden::receipt_tests`, 3), runner cache tests.
- `cargo fmt` / `cargo clippy -p adze-cli --all-targets -D warnings`.
- Cache remains disabled (`build_key=None`) until a separate
  admission decision; this stack only makes the receipt consumable.
