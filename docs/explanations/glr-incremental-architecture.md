# GLR incremental parsing architecture

**Status:** Experimental. The [support tiers](../status/SUPPORT_TIERS.md)
have the current claim and its tests.

`IncrementalGLRParser` parses a list of tokens. After an edit it returns the
previous result when no token moved, and otherwise continues from a parser
state it saved before the edit. When it can do neither, it takes a full parse
and reports that it did.

It is separate from generated parsers. `grammar::parse()` and
`grammar::parse_document()` don't use it. The
[document lifecycle](../how-to/incremental-parsing.md) covers those.

## What it reuses

The parser keeps the last forest, the symbol and byte range of each token,
and up to 64 saved parser states. An edit can reuse the whole forest when all of these are true:

- This parser produced the previous forest.
- The new input has the same number of tokens.
- Every token has the same symbol, start byte and end byte as before.
- Every token's text is valid UTF-8.

Changing `1` to `2` passes. Changing `1` to `10` doesn't, because the later
tokens move. Inserting or deleting a token doesn't either.

When the check passes, the parser returns the same `Arc<ForestNode>`. The
forest covers the whole input and holds every alternative, so an ambiguous
result stays ambiguous. No part of the input is parsed.

After any other edit to a result that this parser produced, it finds the
first token whose symbol or range changed. It restores the nearest state
saved before that token and parses every token from there, so an edit near the
end saves the most. The states are evenly spaced and hold every active stack,
so no alternative is lost. On a long input the gaps between them are wide.
An edit before the first saved state takes a full parse.

A forest node holds the token's position, not its text. Read text from the
new source.

## How it reports a full parse

`last_parse_status()` describes the most recent call, including one that
returned an error.

| Field | Meaning |
| --- | --- |
| `full_reparse_fallback` | An edit was supplied and nothing was kept, so parsing started from the first token. |
| `fallback_reason` | A fixed string from the table below, or `None` after reuse. |
| `reused_node_count` | The number of tokens that weren't parsed again. Zero after a full parse. |
| `invalidated_ranges` | The old byte range of each edit you supplied. |

| `fallback_reason` | Cause |
| --- | --- |
| `fresh_parse_no_edits` | The call had no edits, so reuse wasn't requested. This isn't a fallback. |
| `missing_old_forest` | The parser has no previous result. |
| `unverified_old_forest` | The old forest came from somewhere else, so its tokens can't be checked. |
| `token_layout_changed` | A token was added, removed or moved, or changed its symbol, before the first saved state. |
| `invalid_token_text` | A token isn't valid UTF-8. |

A failed parse also clears the stored forest and states, although its status
still counts the tokens it kept. The next edit then starts from a full parse, not from a result that no longer matches the source.

## Why it reuses nothing after the edit

An ambiguous grammar makes it hard to reuse single subtrees. An edit outside a subtree can
still change which trees are valid around it, and a parser that keeps only
the selected tree loses the others. Reusing the whole forest, or the exact
parser state before the edit, avoids both problems and can be checked token by
token.

Reusing subtrees after the edit needs answers to these questions first:

- which parser states surrounded the subtree, and are they the same now?
- did the edit add or remove an alternative outside its own range?
- if an external scanner has state, what was that state at each boundary?

[Direct forest splicing](direct-forest-splicing.md) is a design for that
step. It isn't implemented. This adapter takes tokens that are already
split, so it holds no external scanner state.

## Check it

```bash
cargo test --locked -p adze --features incremental_glr --test glr_incremental_comprehensive
```

These tests compare edited results with fresh parses. For timing, see
[incremental parsing performance](../status/PERFORMANCE.md#incremental-parsing-experimental).
A speed claim needs a recorded benchmark and an entry in the support tiers.
