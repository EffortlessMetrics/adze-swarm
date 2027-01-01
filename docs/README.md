# Adze Documentation

Adze generates parsers from annotated Rust types. Start with the arithmetic
starter to build a parser and see the Rust value it returns. If you have an
existing Adze grammar, read the [0.11.0 upgrade notes](./how-to/upgrade-a-parser.md#upgrading-from-0100)
before changing dependencies.

---

## 🎓 Tutorials
*Learning-oriented: guided lessons to help you get started.*

- [**Build your first parser**](./tutorials/quickstart-10-minutes.md): Generate, test, and run the arithmetic starter.
- [**Getting Started**](./tutorials/getting-started.md): Add Adze to a crate and write a grammar.
- [**GLR Quickstart**](./tutorials/glr-quickstart.md) - Understanding and building your first ambiguous grammar.

---

## 🛠️ How-to Guides
*Task-oriented: step-by-step guides to solve specific problems.*

- [**Import a Tree-sitter grammar**](./how-to/import-a-tree-sitter-grammar.md) - Build a parser from a `grammar.js`, query it and parse again after an edit.
- [**Upgrade an existing parser**](./how-to/upgrade-a-parser.md) - Change both dependencies, check the same application and roll back if needed.
- [**Edit the configuration grammar**](../samples/config-dsl/README.md) to add a setting, diagnose a build error and check the repair.
- [**Migrate table compression**](../tablegen/MIGRATING.md) to pass token columns and handle empty input.
- [**Handling Precedence**](./how-to/handle-precedence.md) - How to resolve operator ambiguity and associativity.
- [**External Scanners**](./how-to/external-scanners.md) - Integrating custom Rust/C logic for indentation and complex tokens.
- [**Testing Grammars**](./how-to/test-grammars.md) - Using unit tests, snapshots, and golden tests.
- [**Troubleshoot a project**](../book/src/guide/troubleshooting.md) with `adze doctor`, then narrow down build and parser errors.
- [**Incremental Parsing**](./how-to/incremental-parsing.md): Experimental API and full-reparse fallback.
- [**Measure parser performance**](./how-to/optimize-performance.md) to separate build time, parsing, projections and CLI startup.
- [**LSP generator prototype**](./how-to/generate-lsp.md) - Inspect the files produced from a serialized Adze grammar.
- [**Using the Playground**](./how-to/use-playground.md) - Inspect a generated arithmetic parser in your browser or terminal.
- [**Visualizing GLR**](./how-to/visualize-glr.md) - Inspecting conflict reports and DOT automaton graphs.
- [**Query a parsed document**](./how-to/query-with-metadata.md) - Find the locations of matching syntax.
- [**Parse nested template arguments**](./how-to/cookbook-cpp-templates.md) - Accept `>>` as a shift or as two closing brackets.

---

## 📚 Reference
*Information-oriented: technical descriptions and specifications.*

- Check [**CLI commands and options**](../cli/README.md#command-reference) for flags, exit codes and output formats.
- [**API Reference**](./reference/api.md) - Detailed docs for the `adze` crate and macro attributes.
- [**Which API Should I Use?**](./reference/which-api-should-i-use.md) - Decision guide for `parse`, `parse_document`, document projections, Tree-sitter compatibility, queries, JSON, and CLI surfaces.
- [**Grammar Examples**](./reference/grammar-examples.md) - Patterns for common constructs (Choices, Repeats, Optionals).
- [**Parser Cookbook**](./reference/parser-cookbook.md) - Tested recipes for typed parsers, documents, diagnostics, GLR ambiguity, Tree-sitter-compatible output, and query captures.
- [**Usage examples**](./reference/usage-examples.md) show how to read settings, display errors and match text in a document.
- [**Language Support**](./reference/language-support.md) - Status of built-in grammars (Python, JS, Go).
- Read [**Known limitations**](./reference/known-limitations.md) to see when typed conversion can fail and which editor APIs are Stabilizing.
- [**Diagnostics And Recovery**](./reference/diagnostics-and-recovery.md) - Typed parser errors, `parse_document()` diagnostics, GLR bad input, JSON projection boundaries, and proof commands.
- [**Tree-sitter Compatibility**](./reference/tree-sitter-compatibility.md) - Supported selected-tree adapter subset and table-format invariants.
- [**Migrating From Tree-sitter**](./reference/migrating-from-tree-sitter.md) - Mapping from Tree-sitter trees, nodes, fields, node-types, queries, errors, and ambiguity to Adze's document-centered model.
- [**Query Compatibility**](./reference/query-compatibility.md) - Supported Tree-sitter query subset, source-aware behavior, and known gaps.
- [**Tree-sitter Alias Semantics**](./reference/ts-compat-alias-semantics.md) - What alias-aware node identity covers and what remains.
- [**Empty Rules Reference**](./reference/empty-rules-reference.md) - Quick reference for handling ε-productions.
- [**Adze-swarm Operating Model**](./reference/adze-swarm-operating-model.md) - Development/proof forge boundary, self-hosted CI expectations, promotion rules, and release-surface stop conditions.
- [**Release Candidate Bundle**](./reference/RELEASE_CANDIDATE_BUNDLE.md) - Pre-promotion checklist for selected swarm commits, proof receipts, public drift, claim boundaries, and blocked release actions.

---

## 💡 Explanations
*Understanding-oriented: conceptual background and architectural theory.*

- [**Choose what to keep from a parse**](./explanations/mental-model.md) when a tool needs syntax even if the application cannot extract a value.
- [**How Adze builds and runs a parser**](./explanations/architecture.md) follows one grammar from `build.rs` to a typed value.
- [**AdzeDocument Design Contract**](./design/adze-document.md) - Draft native parse-product contract for future CST, typed AST, diagnostics, and compatibility projections.
- [**Typed CST Design Contract**](./design/typed-cst.md) - Draft generated typed syntax view over the native parse document.
- [**GLR Internals**](./explanations/glr-internals.md) - Deep dive into the Generalized LR engine.
- [**Incremental Theory**](./explanations/incremental-parsing-theory.md) - Document snapshots, fallback metadata, and the current boundary around incremental reuse claims.
- [**Test Strategy**](./explanations/test-strategy.md) - Why and how we test Adze.
- [**Arena Allocation**](./explanations/arena-allocator.md) - Efficient memory management for parse trees.
- [**Symbol Normalization**](./explanations/symbol-normalization.md) - How Adze simplifies complex grammar rules.
- [**Query Predicates**](./explanations/query-predicates.md) - How #eq?, #match?, etc. are evaluated.
- [**Empty Rules Theory**](./explanations/empty-rules.md) - The challenges of nullable productions in LR(1).
- [**GOTO Indexing**](./explanations/goto-indexing.md) - Mathematical invariants of our table compression.

---

## Project Status

Version 0.11.0 is [on crates.io](https://crates.io/crates/adze). The
[roadmap](../ROADMAP.md) describes what works and what comes next, and the
[changelog](../CHANGELOG.md#unreleased) lists changes that are not released yet.

- Check the [support tiers](./status/SUPPORT_TIERS.md) for each feature and the [product proof map](./status/PRODUCT_PROOF_MAP.md) for the tests behind a claim.
- Review the [product acceptance matrix](./product/ACCEPTANCE_MATRIX.md), [known exclusions](./status/KNOWN_RED.md) and [performance baselines](./perf/baselines.md).
- Use the [candidate receipt plan](./release/candidate-receipt-plan-0.10.0.md) to test the same source on Linux and Windows. The [publish checklist](./reference/PUBLISH_CHECKLIST.md) covers package contents and release authorization.

### Contributing

- Start with [developer setup](./DEVELOPER_GUIDE.md), the [command reference](../QUICK_REFERENCE.md) and the [FAQ](../FAQ.md).
- Follow [Contributing](../CONTRIBUTING.md) and the [pull request template](../.github/PULL_REQUEST_TEMPLATE.md). The [verification guide](./reference/verification.md) explains how to reproduce and report a result.
- See the [specification system](./reference/SPEC_SYSTEM.md), [repository style](./REPO_STYLE.md) and [document registry](../policy/doc-artifacts.toml).
- Browse [proposals](./proposals/README.md), [specifications](./specs/README.md) and [architecture decisions](./adr/README.md).
- Review [badge and PR evidence](./VERIFICATION.md) and the [GLR test fixtures](./testing/glr-fixture-taxonomy.md).

### Earlier plans and reports

These reports describe their own revisions. Check the linked issues and
current tests before relying on them for a release decision.

- [0.9.0 plans](../plans/0.9.0/README.md), [crate consolidation](../plans/0.9.0/microcrate-collapse.md) and the [API foundation](../plans/0.9.0/api-foundation.md)
- [Release promotion](../plans/release-promotion/closeout.md), [adoption](../plans/adze-adoption-hardening/closeout.md), [user experience](../plans/user-experience-hardening/closeout.md) and [external scanner recovery](../plans/external-scanner-recovery/closeout.md)
- [Previous goal format](../.adze/goals/README.md), [correctness plan](./status/CORRECTNESS_PUSH.md) and [development repository audit](./status/ADZE_SWARM_FORGE_AUDIT.md)
- [GLR review notes](./PR_TEMPLATE.md), [friction log](./status/FRICTION_LOG.md) and [planning snapshot](./status/NOW_NEXT_LATER.md)
