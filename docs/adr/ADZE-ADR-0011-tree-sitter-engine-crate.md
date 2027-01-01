# ADZE-ADR-0011: An Engine Crate With Tree-sitter's C Interface

Status: proposed
Date: 2027-01-01
Owner: core-pipeline/engine
Linked specs: ../specs/ADZE-SPEC-0001-package-surface-boundary.md,
../specs/ADZE-SPEC-0006-tree-sitter-compatibility-adapter.md
Linked issues: #876

## Decision

`adze-engine` in `engine/` is a published crate of its own, with an
experimental support tier. It runs the tables of Tree-sitter grammars, is meant
to give the trees that Tree-sitter 0.27.3 gives, and can export Tree-sitter's C
functions with `--cfg adze_engine_capi`.

It is a public crate in `policy/package-boundary.toml`. It is not one of the
support crates of [ADZE-ADR-0005](ADZE-ADR-0005-durable-published-support-crates.md).

## Context

Generated parsers run on `adze::pure_parser` or on the GLR driver of
`adze-glr-core`. Imported grammars need the steps of Tree-sitter, including
those for broken text and after edits. An engine that only does this is easier
to compare with Tree-sitter than a mode of another engine.

[ADZE-ADR-0002](ADZE-ADR-0002-no-durable-unpublished-production-crates.md)
allows no production crate that stays unpublished, so the package needs an
owner, a place in the release graph and a tier from the start.

## Consequences

- The release graph has 13 crates. All rules for published production code
  apply: no new panics, documented `unsafe`, API inventory, supported lane.
- The C interface is that of Tree-sitter 0.27.3. A later version of Tree-sitter
  changes the crate, not Adze's own interfaces.
- `cargo` allows only one package with `links = "tree-sitter"` in a build, and
  the workspace has an older one. The comparison with the C library is
  therefore in `engine/parity`, outside the workspace.
- `AdzeDocument` stays the one parse result of Adze
  ([ADZE-ADR-0001](ADZE-ADR-0001-adze-document-one-parse-truth.md)). It
  keeps the tree of this engine for imported grammars, and the slice
  `adze.slice.876.imported-grammars-on-the-engine.v1` owns that step. Grammars
  from Rust types stay on the other engines.
- If the parsers of imported grammars leave this engine, remove the package.

## Rejected alternatives

- A module of `adze`: users of the C library would need the whole runtime, and
  the exported symbols would clash with the Tree-sitter backends of `adze`.
- An unpublished crate: ADZE-ADR-0002 rules it out.
- A Rust wrapper around the C library: it has the speed and the memory layout of
  that library, and needs a C compiler.
