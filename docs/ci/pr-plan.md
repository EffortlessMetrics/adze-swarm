# PR Plan

PR Plan forecasts CI lanes and their cost in Linux-equivalent minutes (LEM).
The estimate is advisory. A successful plan says which work the planner
expects and provides no evidence that a test ran.

## Run it locally

From the repository root, run the canonical planner and inspect its JSON.

```bash
cargo xtask ci-plan
cat target/ci/ci-plan.json
```

The default comparison starts at the common ancestor of `origin/main` and
`HEAD`. To inspect a specific change or preview labels, pass commit IDs or
local Git refs. For example, this previews the last commit with `full-ci`.

```bash
cargo xtask ci-plan --base HEAD~1 --head HEAD --labels full-ci
```

`--labels` takes a comma-separated list. Use `--json-out PATH` to keep a
separate report and `--github-summary PATH` to append Markdown. The latter
defaults to `GITHUB_STEP_SUMMARY` when set.

## Check the comparison

- The planner compares committed trees using `base...head` semantics. It
  ignores staged and uncommitted work. If you supply only `--head`, that
  commit determines the merge base with `origin/main`.
- `base` and `head` in the JSON are resolved commit IDs. With no explicit
  base, `base` is the merge base. `changed.files` preserves UTF-8 filenames
  including whitespace and newlines. A rename contributes both old and new
  paths so moving code to `docs/` still records the deletion. Changes to
  pinned submodule commits count even when local Git preferences hide them.
- A successful comparison can have zero changed files. An unknown revision,
  missing history, failed Git diff or non-UTF-8 path makes planning fail
  before writing a report. Check the exit status before reading a previous
  report. Fetch the missing refs or deepen a shallow clone, then retry.
  To inspect the same paths directly, run
  `git diff --name-only --no-renames --ignore-submodules=none BASE...HEAD --`
  with your revisions.

## Read the forecast

The Rust planner matches paths and labels against
[`ci-risk-packs.toml`](../../policy/ci-risk-packs.toml) and selects lanes from
[`ci-lane-whitelist.toml`](../../policy/ci-lane-whitelist.toml). It sums each
lane's rounded, runner-adjusted estimate. See `selection.risk_packs`,
`selection.lanes`, `budget` and `warnings` in the JSON. The local
`--enforce-hard-ceiling` option can fail an over-ceiling plan without an
override. The workflow leaves this option off.

If xtask fails, the workflow tries a Python fallback. To reproduce it locally,
run the following command with the same inputs.

```bash
python3 scripts/ci/pr-plan.py --base HEAD~1 --head HEAD --labels-json '["full-ci"]'
```

The fallback also accepts `BASE_SHA`, `HEAD_SHA`, `PR_LABELS_JSON` and
`GITHUB_STEP_SUMMARY`. It uses built-in approximations of areas, risk packs
and lane costs, so estimates can differ. Both planners use Git paths and
labels, without computing transitive Cargo dependencies.

## Workflow outputs

[`pr-plan.yml`](../../.github/workflows/pr-plan.yml) supports manual dispatch
and reusable workflow calls. For a merge group it uses the event's base and
head SHAs, even if `origin/main` has moved. The checkout must match the group
head and include the base in its history. A pull request event supplies its
own base and head SHAs. Manual dispatch compares `origin/main` (falling back
to `HEAD~1`) with `HEAD`.

[`pr-gate.yml`](../../.github/workflows/pr-gate.yml) calls the planner on
merge groups and manual runs. Its optional planning result checks the plan
and selects a formatting check when `docs_only` is true.

| Output | Meaning |
| --- | --- |
| `docs_only` | True for a nonempty change when every path belongs exclusively to the `docs` area. |
| `estimated_lem` | Total predicted Linux-equivalent minutes |
| `band` | `ordinary`, `elevated`, `high` or `over-ceiling` |
| Artifact `ci-plan` | The generated `target/ci/ci-plan.json` |

The `docs` area includes Markdown (`.md`), root `README` and `CHANGELOG`
files (also `.txt` or `.rst`), `.txt`, `.rst` and `.html` files under
`docs/` or `book/`, and TOML goal manifests under `.adze/goals/`.
Other area matches still count. Unrecognized paths contribute `other`.
For example, editing `README.md` alongside `samples/config-dsl/src/lib.rs`
or moving Rust code into a Markdown file gives `docs_only=false`.

Paths containing `PERFORMANCE` also contribute the `performance` area.
Both planners therefore report `docs_only=false` for
`docs/status/PERFORMANCE.md`. The Python fallback uses the area to select
the performance risk pack and includes `criterion-smoke` in its estimate.
The Rust planner matches [pack rules](./risk-packs.md) independently, so
the same path alone currently leaves that lane out of its estimate.

## Verify changes to the planner

Run `cargo test -p xtask --test ci_plan_git` for real Git comparisons.
On Linux it also exercises the Python fallback. Run
`python3 scripts/test_pr_plan.py` to test the workflow's Bash steps locally.
