# GOTO Indexing Invariants

This document describes the critical invariants maintained for GOTO table indexing in the adze GLR parser.

## Key Invariants

### 1. EOF and public grammar IDs

**Column zero is reserved for EOF in generated native tables.** The
automaton initially allocates a distinct public ID for EOF above the
grammar's highest ID. The pure-Rust builder can normalize EOF to public
ID zero when that ID is free. A hand-built grammar may already use ID
zero for a token or its start rule. In that case the builder keeps the
original EOF ID. Calling `normalize_eof_to_zero()` on that table would
discard the existing mapping.

Generated documents preserve each public grammar ID. Use
`node.is_error()` to recognize a recovery node. A valid grammar node
with `grammar_id() == SymbolId(0)` can be an ordinary terminal or root.

### 2. GOTO Indexing Modes

The parser supports two GOTO table indexing modes:

- **NonterminalMap**: Compact mode using `nonterminal_to_index` mapping
- **DirectSymbolId**: Direct indexing where column = symbol ID

`with_detected_goto_indexing()` checks the start edge in the initial
state. It selects a layout when exactly one of the two candidate columns
has a target. Otherwise it keeps the declared layout.

### 3. Table Building Pattern

The generated builder uses the following pattern.

```rust
let table = build_lr1_automaton(&grammar, &first_follow)?;
let table = if table.symbol_to_index.contains_key(&SymbolId(0)) {
    table
} else {
    table.normalize_eof_to_zero()
};
let table = table.with_detected_goto_indexing();
debug_assert_eq!(table.symbol_to_index.get(&table.eof_symbol), Some(&0));
```

### 4. GOTO Table Remapping

**NEVER** directly set `goto_indexing` field. Always use remapping methods:

```rust
// ✅ CORRECT - remaps table data
table.remap_goto_to_direct_symbol_id()
table.remap_goto_to_nonterminal_map()

// ❌ WRONG - corrupts table
table.goto_indexing = GotoIndexing::DirectSymbolId;
```

## Test Helpers

Use these helpers instead of direct column math. Outside `adze-glr-core`,
enable its `test-api` feature to import them:

```rust
use adze_glr_core::test_helpers::test::*;

// Get actions for state/symbol
let actions = actions_for(&table, state, symbol);

// Get GOTO destination
let next_state = goto_for(&table, state, nonterminal);

// Check for Accept on EOF
if has_accept_on_eof(&table, state) { ... }
```

## Symbol Allocation in Tests

In GLR core unit tests the test allocator starts at one. This leaves
zero available for fixtures that use the conventional public EOF ID. The
module exists only in the crate's own unit tests.

```rust
use crate::test_symbol_alloc::test::SymbolAllocator;

let mut alloc = SymbolAllocator::new();
let token_a = alloc.next_id();  // SymbolId(1)
let token_b = alloc.next_id();  // SymbolId(2)
// Never produces SymbolId(0)
```

## CI Checks

Run the check script to verify invariants:

```bash
cargo xtask check-goto-indexing
```

The command flags direct `goto_indexing` assignments and reports
possible uses of public zero for review. Exercise the compiler and both
native readers with `cargo test --locked -p adze-tool --test native_dense_actions -- --nocapture`.

## Debugging Tips

If you encounter GOTO indexing issues:

1. Check that `table.symbol_to_index.get(&table.eof_symbol) == Some(&0)`
2. Verify GOTO indexing mode matches table layout
3. Use test helpers instead of direct indexing
4. Run the check script to catch violations

## Historical Context

The GOTO indexing system was refactored in January 2025 to:
- Support both compact and direct indexing modes
- Maintain explicit indexing mode tracking via `goto_indexing` field
- Prevent silent table corruption from mode mismatches
- Enable proper GLR ambiguity handling with multiple parse paths
