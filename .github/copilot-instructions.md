# Copilot Instructions — Adze

Adze is an AST-first grammar toolchain for Rust. Read [AGENTS.md](../AGENTS.md)
for the execution contract and [Cargo.toml](../Cargo.toml) for workspace scope.
Use [directed review](../.agents/skills/adze-directed-review/SKILL.md) for
successive review questions in one thread.

## Code Conventions

### Edition and Language
- Target Rust 2024 and MSRV 1.95.0. The edition reserves `gen` as a keyword.
- Check the member manifest for explicit values and inherited workspace settings.
- Use shared workspace dependencies in member manifests.

  ```toml
  [dependencies]
  serde = { workspace = true }
  thiserror = { workspace = true }
  ```

### Error Handling
- **Library crates**: Use `thiserror` for typed errors
  ```rust
  use thiserror::Error;

  #[derive(Debug, Error)]
  pub enum ParseError {
      #[error("unexpected token at position {position}")]
      UnexpectedToken { position: usize },
      #[error("grammar validation failed: {0}")]
      Validation(String),
  }
  ```
- **Application/CLI crates**: Use `anyhow` for ad-hoc errors
- Never use `.unwrap()` in library code — use `?` or explicit error handling

### Collections
- Use `rustc_hash::FxHashMap` / `FxHashSet` in hot paths (parser tables, symbol lookups)
- Use `smallvec::SmallVec` for small, stack-allocated collections
- Use `indexmap::IndexMap` when insertion order matters (grammar rules)
- Standard `HashMap`/`HashSet` only in non-performance-critical code

### Common Derives
```rust
#[derive(Debug, Clone, PartialEq, Eq)]      // Value types
#[derive(Debug, Clone, Hash, PartialEq, Eq)] // Types used as map keys
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)] // Serializable types
```

## Naming Conventions

- **Crate names**: `kebab-case` (e.g., `adze-glr-core`, `adze-common-type-ops-core`)
- **Modules**: `snake_case`
- **Types**: `PascalCase` with purpose suffix — `SymbolId`, `ParseTable`, `ActionCell`
- Use the feature spelling in each package manifest. The [runtime](../runtime/Cargo.toml)
  declares `glr`, `external_scanners` and `ts-compat`. The [GLR core](../glr-core/Cargo.toml)
  declares `test-api`.
- **Test functions**: `test_<what>_<condition>_<expected>` (e.g., `test_parse_empty_input_returns_error`)
- **Newtype IDs**: `pub struct SymbolId(pub u16)` — numeric newtypes for type safety

## Testing Patterns

### Snapshot Testing (insta)
```rust
#[test]
fn test_grammar_output() {
    let result = process_grammar(input);
    insta::assert_snapshot!(result);
}
```
Review snapshots with `cargo insta review` or `just snap`.

### Property Testing (proptest)
```rust
use proptest::prelude::*;

proptest! {
    #[test]
    fn roundtrip_serialization(input in ".*") {
        let encoded = serialize(&input);
        let decoded = deserialize(&encoded)?;
        prop_assert_eq!(input, decoded);
    }
}
```

### Feature-Gated Test Helpers
```rust
#[cfg(feature = "test-api")]
pub fn debug_parse_table(table: &ParseTable) -> String { /* ... */ }
```

### Concurrency
Default test thread count is 2 (`RUST_TEST_THREADS=2`). Do not spawn unbounded threads in tests.

### Test Organization
- Unit tests: `#[cfg(test)] mod tests` in the same file
- Integration tests: `tests/` directory in each crate
- Snapshot files: `snapshots/` directory, committed to git

## Workspace Lints

See [workspace lints](../AGENTS.md#workspace-lints) for the declared levels.
Check the member's `[lints]` opt-in, crate attributes and flags before
claiming a lint is enforced.

## Common Imports

```rust
// Grammar IR
use adze_ir::{Grammar, Rule, Symbol, SymbolId};

// GLR core
use adze_glr_core::{ParseTable, ActionCell, Action, FirstFollowSets};

// Serialization
use serde::{Serialize, Deserialize};
use serde_json;

// Collections
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use indexmap::IndexMap;
```

## Key Architecture

```
User Rust types → #[adze::grammar] macros → adze-common expansion
    → adze-ir Grammar → adze-glr-core tables → adze-tablegen compression
    → FFI Language struct → runtime parsing
```

Core pipeline crates: `adze`, `adze-macro`, `adze-tool`, `adze-common`, `adze-ir`, `adze-glr-core`, `adze-tablegen`, `adze-engine`

## Key Commands

```bash
just ci-supported          # Local supported/product proof
cargo t2                   # Test with 2 threads
just clippy                # Lint core crates
cargo fmt --all --check    # Check formatting
cargo insta review         # Review snapshots
```

## GitHub PR Gate

For `EffortlessMetrics/adze-swarm` check both `Rust Small Result` and
`Product Proof Result`. Distinguish PR admission from selected integration
qualification in the protected queue. Follow [the operating model](../docs/reference/adze-swarm-operating-model.md)
for evidence and landing. `just ci-supported` is the local supported-core proof.

## Do NOT

- Add `unsafe` blocks without `// SAFETY:` comment and compliance with `unsafe_op_in_unsafe_fn`
- Add workspace members without updating root `Cargo.toml` members list
- Use `std::collections::HashMap` in parser hot paths — use `FxHashMap`
- Hardcode symbol IDs — use `SymbolId` newtype
- Use `.unwrap()` in library code
- Skip `workspace = true` for shared dependencies
- Introduce `tokio` or async without explicit approval
- Add `#[allow(unused)]` to suppress warnings — fix the root cause
