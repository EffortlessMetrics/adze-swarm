# Arena allocator guide

`TreeArena` stores the nodes of a parse tree together and gives out small
handles to them. `parser_v4` uses it. This guide is for people who change
that parser or measure the allocator.

> **Status:** Internal. The API can change, and no speed or memory claim is
> made for it. See the [support tiers](../status/SUPPORT_TIERS.md) and
> [performance baselines](../perf/baselines.md).

You don't need it to use a generated parser. For the reasons behind the
design, read [ADR-0001](../adr/0001-arena-allocator-for-parse-trees.md).

## Build and read a tree

Allocate the children first. A branch refers to them by handle.

```rust
use adze::arena_allocator::{TreeArena, TreeNode};

let mut arena = TreeArena::new();
let one = arena.alloc(TreeNode::leaf(1));
let two = arena.alloc(TreeNode::leaf(2));
let root = arena.alloc(TreeNode::branch_with_symbol(10, vec![one, two]));

assert_eq!(arena.len(), 3);
assert_eq!(arena.get(root).children(), &[one, two]);
assert_eq!(arena.get(two).value(), 2);
```

A node has one integer. `value()` and `symbol()` both return it, for a leaf
or a branch. `TreeNode::branch(children)` sets it to 0, so check `is_leaf()`
if 0 has a meaning for you.

To change a leaf, get a mutable reference:

```rust
use adze::arena_allocator::{TreeArena, TreeNode};

let mut arena = TreeArena::new();
let leaf = arena.alloc(TreeNode::leaf(1));
arena.get_mut(leaf).set_value(7);
assert_eq!(arena.get(leaf).value(), 7);
```

`set_value` does nothing on a branch.

## Use the arena again

```rust
use adze::arena_allocator::{TreeArena, TreeNode};

let mut arena = TreeArena::with_capacity(4);
for value in 0..20 {
    arena.alloc(TreeNode::leaf(value));
}
let grown = arena.capacity();

arena.reset();
assert!(arena.is_empty());
assert_eq!(arena.capacity(), grown);

arena.clear();
assert_eq!(arena.num_chunks(), 1);
```

| Call | Nodes | Memory |
| --- | --- | --- |
| `reset()` | Removed | Keeps every chunk for the next tree. |
| `clear()` | Removed | Keeps the first chunk and frees the others. |

Use `reset()` between inputs of similar size. Use `clear()` after an
unusually large input in a program that keeps running. Branches with more
than three children hold their child list outside the chunk, so a reused
arena can still allocate.

## Keep handles valid

A `NodeHandle` is a pair of numbers. The compiler doesn't tie it to an arena,
so these mistakes compile:

- using a handle after `reset()` or `clear()`
- using a handle from a different arena

Both are errors in the program, but neither is undefined behavior.

| Situation | Result |
| --- | --- |
| Nothing is stored at that position, debug build | Panics with `Invalid node handle` |
| Nothing is stored at that position, release build | Panics on an index out of bounds |
| Another node is stored there now | Returns the other node, with no warning |

The last case is the dangerous one. Discard all handles when you reset.

References are safer than handles. `TreeNodeRef` borrows the arena, so the
compiler rejects a `reset()` while one is in use:

```rust,compile_fail
use adze::arena_allocator::{TreeArena, TreeNode};

let mut arena = TreeArena::new();
let leaf = arena.alloc(TreeNode::leaf(1));
let node = arena.get(leaf);
arena.reset(); // error: `arena` is borrowed by `node`
assert_eq!(node.value(), 1);
```

To return a tree from a function, return the arena and the root handle
together, or give the tree a borrow of the arena.

## What a node holds

Each slot is a `TreeNode`. Its children and flags are in a `TreeNodeData`,
the compact record in [`tree_node_data.rs`](../../runtime/src/tree_node_data.rs).
You can also create a `TreeNodeData` yourself, but `alloc` takes only a
`TreeNode`.

```rust
use adze::arena_allocator::NodeHandle;
use adze::tree_node_data::TreeNodeData;

let leaf = TreeNodeData::leaf(5, 0, 10);
assert_eq!(leaf.symbol(), 5);
assert_eq!(leaf.byte_range(), (0, 10));

let children = vec![NodeHandle::new(0, 0), NodeHandle::new(0, 1)];
let branch = TreeNodeData::branch(10, 0, 50, children);
assert_eq!(branch.child_count(), 2);

assert!(std::mem::size_of::<TreeNodeData>() <= 64);
assert_eq!(std::mem::size_of::<NodeHandle>(), 8);
```

It stores up to three child handles inline. The 64-byte limit is tested. The
exact size depends on the target.

## Growth and cost

- `new()` makes one chunk for 1,024 nodes. `with_capacity(n)` makes one for
  `n` nodes and panics if `n` is 0.
- A full arena adds a chunk. Chunks grow up to 65,536 nodes each. Existing
  nodes don't move.
- `get`, `get_mut` and `alloc` take constant time, except when `alloc` adds a
  chunk.
- `reset()` and `clear()` drop the stored nodes, so their cost grows with the
  number of nodes.

`len()`, `capacity()`, `num_chunks()` and `memory_usage()` describe the
current state. `memory_usage()` counts chunk memory and doesn't include child
lists stored elsewhere.

## Test and measure

```bash
cargo test --locked -p adze arena_allocator
cargo test --locked -p adze --test arena_allocator_test

# Needs the nightly Miri component
cargo +nightly miri test -p adze --test arena_allocator_test

cargo bench --locked -p adze-benchmarks --bench arena_vs_box_allocation
```

The Miri job in CI runs the `adze` library tests. It is advisory, so a
failure there doesn't block a change.

Record the command, commit, hardware and output before you quote a number.
See [how to benchmark performance](PERFORMANCE_BENCHMARKING.md).
