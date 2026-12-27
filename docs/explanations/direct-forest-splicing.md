# Direct forest splicing

> **Status:** Design only. No current GLR parser joins parts of an old forest
> to a new one. [`glr_incremental.rs`](../../runtime/src/glr_incremental.rs)
> reuses a whole forest when no token moved. After other edits it continues
> from a saved state and parses everything after the edit again. See the
> [incremental architecture](glr-incremental-architecture.md).

Direct forest splicing is a proposal for reusing the unchanged parts of a GLR
parse. PR #62 included an experiment with it. The timings from that
experiment aren't evidence for current code.

## The idea

An edit usually changes a few tokens. The tokens before and after it are the
same. The design parses only the middle and joins it to the old forest:

```text
old forest:  [ prefix ] [ edited tokens ] [ suffix ]
new forest:  [ reused ] [ parsed again  ] [ reused, positions moved ]
```

1. **Compare tokens.** Find the longest common prefix and suffix. Stop at
   token boundaries so that no token is reused in part.
2. **Parse the middle.** Produce every valid interpretation of the edited
   tokens.
3. **Collect old subtrees.** Keep those that lie outside the edit, with all
   their alternatives.
4. **Join.** Move the suffix positions by the change in length and combine
   the three parts.

`ChunkIdentifier` in `glr_incremental.rs` can do the comparison in step 1.
`ForestNode::find_reusable_subtrees` collects old subtrees that don't overlap
a byte range. Only tests call them. Steps 2 and 4 don't exist.

## What has to be solved

**The middle depends on its surroundings.** An LR parser reads tokens in a
state set by everything before them. Parsed alone, `+ 2` isn't a valid
expression. The middle has to start from the real parser states at the end of
the prefix, or cover a larger region that is complete on its own.

**The suffix depends on the middle.** An unchanged suffix can still group
differently. Changing the first operator in `1 + 2 * 3` changes the parent of
`3`, although the text `* 3` didn't change. A subtree can be reused only if
the parser would enter it in the same state.

**Ambiguity must survive.** An edit can add or remove alternatives outside
its own bytes. The new forest needs all the trees that a fresh parse would
find, and no extra ones.

**Moving positions costs work.** If nodes store absolute byte positions,
moving a suffix visits every node in it. Storing lengths relative to the
parent would avoid that.

**Scanner state matters.** A grammar with a stateful external scanner needs
the saved state at each boundary to match.

## What it could save

If the first two problems are solved, the parsing work depends on the size of
the edited region instead of the file. Comparing tokens and moving positions
still depend on the file size unless their data structures change too. No
measurement of the current code shows these savings.

## What an implementation must prove

- After each edit, its forest equals the forest from a fresh parse, including
  alternatives, errors and byte ranges.
- When it can't be sure, it parses everything and reports a reason.
- It reports how much it reused, from what it did and not from an estimate.
- A repeatable benchmark covers small and large files and edits at the
  start, middle and end.
