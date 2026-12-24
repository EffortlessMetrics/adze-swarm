# File Policy

Adze is a Rust-first project. Rust source and `xtask` automation are the
default implementation surfaces. Every other file type — YAML, JSON, shell,
Markdown, HTML, language fixtures, generated grammars — must be **registered**
in [`policy/non-rust-allowlist.toml`](../policy/non-rust-allowlist.toml).

## Why register

A registry forces three things:

1. **Surface awareness.** Every non-Rust artifact has an explicit owner.
2. **Replacement candor.** The `reason` field describes why a non-Rust
   artifact is required (platform constraint, fixture corpus, generated
   asset, etc.).
3. **Coverage.** The `covered_by` field names the commands or workflows
   that actually exercise the artifact.

Without this, non-Rust files accumulate as "tribal knowledge" with no
ownership and no test coverage.

## Schema

Each `[[allow]]` entry must include:

| Field            | Required | Notes                                               |
| ---------------- | -------- | --------------------------------------------------- |
| `glob`           | yes      | repo-relative globset pattern (alternatively `path`) |
| `kind`           | yes      | category, e.g. `ci_declarative`, `language_fixture` |
| `owner`          | yes      | team or code area                                   |
| `surface`        | yes      | ci/docs/fixtures/editor/grammar/build/…             |
| `classification` | yes      | config/docs/fixtures/test/tooling/generated/production |
| `reason`         | yes      | one-liner: why is this not Rust?                    |
| `covered_by`     | yes      | list of commands/workflows that exercise it         |
| `expires`        | optional | ISO date for revisit                                |
| `retired`        | optional | `true` if the entry only exists for audit history   |
| `generated_by`   | optional | for `classification = "generated"` entries          |

## Workflow

Run the check from the repository root. In a Git checkout it reads the
tracked paths from `git ls-files`, so stage a new file before checking
its registration. The ledger itself is read from the working tree.
In an unpacked source archive, the checker walks the files on disk.
The report requires UTF-8 file names. File contents can contain arbitrary
bytes. On Unix, a literal backslash belongs to the file name.

| Command | When a finding makes the command fail |
|---|---|
| `cargo xtask check-file-policy` | Advisory by default. Read the report even after a successful exit. |
| `cargo xtask check-file-policy --mode blocking-allowlist` | A tracked non-Rust file has no matching entry. |
| `cargo xtask check-file-policy --mode blocking-strict` | A file is unregistered or an active entry matches no file. |

A complete scan writes `target/policy/file-policy.md` and
`target/policy/file-policy.json`, including when a blocking mode reports
findings. A missing ledger counts as an empty allowlist. If the checker
cannot read or parse an existing ledger, or cannot enumerate files, it
exits before updating these reports. Resolve the terminal error and rerun
the check before using any earlier report. For a missing match, check the
path against the ledger. For an unused entry, check whether its files moved.

The same report includes a **Rust migration candidates** section. These are
non-Rust files that are executable repository logic, production grammar
definitions, or durable tooling surfaces that should move toward `xtask`, a
Rust grammar crate, or an owner module when touched. Fixtures, generated files,
docs, and platform-required configuration remain registered without becoming
migration targets.

## Adding a new non-Rust file

1. Try Rust first. Many YAML configs and shell scripts can be replaced with
   an `xtask` subcommand. Prefer that.
2. If a non-Rust file is genuinely required (platform constraint, fixture
   input, generated artifact), add a `[[allow]]` entry to
   `policy/non-rust-allowlist.toml` with all required fields.
3. Run `cargo xtask check-file-policy --mode blocking-strict` and inspect
   the report. For byte-sensitive fixtures, also compare the bytes in a
   fresh checkout with the original inputs.

## Generated artifacts

Files matched by a `classification = "generated"` entry must also set
`generated_by` to the command that produces them. The check reports
generated files as part of its inventory; future iterations will verify
that the generating command exists in the xtask graph.
