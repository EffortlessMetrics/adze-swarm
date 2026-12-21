# Check the README badge

The [project README](../README.md) displays the [public endpoint](https://github.com/EffortlessMetrics/adze/blob/main/badges/ripr-plus.json)
on `EffortlessMetrics/adze`. The commands below check this checkout's
[endpoint file](ripr-plus.json). Changing it in the swarm repository
does not publish a badge. [ripr](https://github.com/EffortlessMetrics/ripr)
reports a repository-level result, separate from release qualification.

## Check for drift

Run from the Adze checkout root. The [refresh workflow](../.github/workflows/badge-endpoints.yml)
installs `ripr` with Cargo. To install the version used for this example
and check the endpoint, run

```bash
cargo install ripr --locked --version '=0.10.0'
ripr --version
cargo xtask badges --check
```

If you have a local build, point `RIPR_BIN` at the executable. For example,
from a checkout next to a `ripr` repository with a release build, use

```bash
RIPR_BIN="../ripr/target/release/ripr" cargo xtask badges --check
```

If the command reports `No such file or directory` while running ripr,
check `command -v ripr` or the value of `RIPR_BIN`. A missing tool and a
changed badge both produce a nonzero exit. Read the error before updating
the endpoint.

A successful check prints `badges: committed endpoints are current`.
The check compares `target/xtask/badges/ripr-plus.json` against
the **working copy** of `badges/ripr-plus.json` and leaves the latter
untouched. It compares the text exactly, including line endings. If a clean
checkout reports drift, inspect `git ls-files --eol -- badges/ripr-plus.json`.
The working copy should show `w/lf`. Use `git diff` and `git diff --cached`
to check for local changes before deciding whether to update it.

## Update an intentional change

The following commands **write the tracked JSON** and show the diff.

```bash
cargo xtask badges
git diff -- badges/ripr-plus.json
cargo xtask badges --check
```

Keep detailed reports in CI artifacts or `target/`. Only the committed
endpoint JSON belongs in the public badge directory.
