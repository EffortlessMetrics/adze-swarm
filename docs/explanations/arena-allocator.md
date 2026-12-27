# Arena Allocator Quick Reference

> **Status:** Internal optimization surface. Use the support-tier ledger and
> benchmark receipts for product claims.

Historical arena-vs-Box microbenchmarks existed for this allocator path. Treat
this page as design context, not as a current parser throughput guarantee or
product benchmark receipt.

## Quick Example

```rust
use adze::arena_allocator::{TreeArena, TreeNode};

let mut arena = TreeArena::new();

// Allocate nodes
let child1 = arena.alloc(TreeNode::leaf(1));
let child2 = arena.alloc(TreeNode::leaf(2));
let parent = arena.alloc(TreeNode::branch(vec![child1, child2]));

// Access nodes
assert_eq!(arena.get(child1).value(), 1);

// Reuse for next parse
arena.reset();
```

## Measurement Boundary

Use `cargo bench -p adze-benchmarks --bench arena_vs_box_allocation` when evaluating allocator
changes. Record the command, commit, hardware, and benchmark output before
citing concrete allocation speedup or allocation-reduction numbers.

The public product performance story remains in
[`docs/perf/baselines.md`](../perf/baselines.md) and
[`docs/status/SUPPORT_TIERS.md`](../status/SUPPORT_TIERS.md).

## When to Use

✅ **Use arena allocation when:**
- Building ASTs or parse trees in code that already owns the arena lifecycle
- You want chunked allocation and handle-based references
- You want to evaluate reuse across repeated parse-like workloads

❌ **Consider alternatives when:**
- Nodes need individual lifetimes
- Tree must outlive parser
- Need to incrementally drop subtrees

## Key API

```rust
// Create arena
let mut arena = TreeArena::new();

// Allocate node → returns NodeHandle
let handle = arena.alloc(node);

// Access node → returns TreeNodeRef<'_>
let node = arena.get(handle);

// Reset for reuse
arena.reset();

// Metrics
arena.len()           // Node count
arena.capacity()      // Total capacity
arena.num_chunks()    // Chunk count
arena.memory_usage()  // Chunk bytes, without child lists stored elsewhere
```

## Node data

Each arena slot holds a `TreeNode`. Its child handles are in a
[`TreeNodeData`](../../runtime/src/tree_node_data.rs), a record with a symbol,
a byte range, flags and up to three child handles inline. A test limits
`TreeNodeData` to 64 bytes.

## Handles and safety

References borrow the arena, so the compiler rejects a `reset()` while one is
in use. Handles don't. A handle used after `reset()` panics if its position is
empty, and returns the new node if the position was filled again. Discard
every handle when you reset. The
[full guide](../guides/ARENA_ALLOCATOR_GUIDE.md#keep-handles-valid) has the
details.

## Documentation

- **Full Guide**: [docs/guides/ARENA_ALLOCATOR_GUIDE.md](../guides/ARENA_ALLOCATOR_GUIDE.md)
- **Design Rationale**: [docs/adr/0001-arena-allocator-for-parse-trees.md](../adr/0001-arena-allocator-for-parse-trees.md)
- **Benchmark Policy**: [docs/perf/baselines.md](../perf/baselines.md)

## Testing

```bash
# Run tests
cargo test -p adze arena_allocator

# Memory safety
cargo +nightly miri test -p adze --test arena_allocator_test

# Benchmarks
cargo bench -p adze-benchmarks --bench arena_vs_box_allocation
```

## Status

`parser_v4` builds its trees in this arena. No product speed or memory claim
is made for it. That needs a recorded benchmark and a support-tier entry.
