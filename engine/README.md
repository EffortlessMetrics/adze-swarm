# adze-engine

An incremental parsing engine in Rust for the parsers that
[Tree-sitter](https://tree-sitter.github.io) generates. It reads the same parse
tables, takes the same steps and has the same C functions as Tree-sitter
0.27.3, but keeps its data in another way to be faster.

The crate is **experimental**. It is part of the
[adze](https://github.com/EffortlessMetrics/adze) workspace, where the parsers
that `adze-tool` builds from a `grammar.js` or `grammar.json` run on it. Use it
directly only if you can check the results for your grammar.

## Use it in place of the C library

Build the shared and the static library with the switch `adze_engine_capi`, which
exports the functions of `tree_sitter/api.h` under their C names:

```sh
cargo rustc --release -p adze-engine --lib -- --cfg adze_engine_capi
```

This writes `libadze_engine.so` and `libadze_engine.a` to `target/release` (on
macOS `libadze_engine.dylib`, on Windows `adze_engine.dll`; only Linux was
tried). The crate has no header files. Use those of Tree-sitter 0.27.3, and link this library where you
link `libtree-sitter` now:

```sh
cc app.c parser.c -I tree-sitter/include -L target/release -ladze_engine -o app
LD_LIBRARY_PATH=target/release ./app
```

With the static library, name the file instead of `-ladze_engine`:

```sh
cc app.c parser.c -I tree-sitter/include target/release/libadze_engine.a -o app
```

Never link a library with this switch and `libtree-sitter` into one program,
because they have the same symbols. That is also why it is no Cargo feature:
`--all-features` would export the names beside the `tree-sitter` crate. Nodes, trees, queries and cursors of one library have no meaning
for the other.

## Use it from Rust

The functions are also there as `unsafe` Rust functions, by module: `parser`,
`tree`, `node`, `cursor`, `query` and `language_api`. The types are in `abi`.
Without `adze_engine_capi` the crate can live next to the `tree-sitter` crate.

```rust
use adze_engine::{node::*, parser::*, tree::*};

// SAFETY: a parser without a language gives no tree, and that is all we ask.
unsafe {
    let parser = ts_parser_new();
    let tree = ts_parser_parse_string(parser, std::ptr::null(), c"1".as_ptr(), 1);
    assert!(tree.is_null());
    ts_parser_delete(parser);
}
```

There is no safe interface yet.

## What is different from C

- There is no support for Wasm. `ts_language_is_wasm` is always false, and the
  functions for Wasm stores do nothing.
- `ts_parser_print_dot_graphs` closes the file and writes no graphs.
- The functions of `ts_set_allocator` are used for the nodes of a tree and for
  memory that the caller or a scanner frees. All other memory comes from Rust's
  allocator.
- A query can have 1,000 patterns inside each other. A deeper one gives a syntax
  error, where C can run out of stack.
- `ts_tree_cursor_goto_previous_sibling` over a comment can give the node a wrong
  field or alias, as in C. If a cursor goes there and back again and again, C
  reads behind the tables of the grammar, and this crate does not.
- After an edit you get the tree that C gives for the new text alone, parse
  states included. C's own tree after an edit can differ from that, for instance
  behind a mistake. To get that one, call `ts_parser_set_exact_reuse(parser,
  true)` before the first parse; in Rust it is also the method
  `TSParser::set_exact_reuse`. It takes longer in long lists.
- A tree shares its memory with the trees that come from it by edits. The memory
  is freed when the last of them is deleted.
- Trees that share memory also share a lock. To copy, edit or delete one while
  another thread parses after an edit of it takes up to a few milliseconds, as the
  parser lets others in only now and then. Reading a tree never waits.
- After an edit, the tree is the one that a parse of the new text from the start
  gives, in all properties. C can give another one. After
  `ts_parser_set_exact_reuse(parser, true)` it is the one of C.

Texts with mistakes can take longer after an edit than in C, because a parse
from the start would read more again:

- In a mistake, some external scanners read far ahead. That of Julia looks for
  the end of a string up to the end of the text, about 11,000 characters for each
  token. What it finds depends on the edited text, so nothing can be taken over.
- Some external scanners do not save all that they know, for example that of
  Bash. When the parser notices that, it parses the whole text again.

## How it is checked

`engine/parity` in the repository runs the same calls with this crate and with
Tree-sitter's C library 0.27.3, and compares every node, changed range and
match. It covers the JSON grammar: whole and broken texts, chains of edits in
both ways of reuse, UTF-16, input in pieces, included ranges, and valid and broken queries.

```sh
cargo test --locked --manifest-path engine/parity/Cargo.toml
```

JSON has no scanner of its own, no keywords and no ambiguity, so this says
little about grammars that do. For a few of those, the import tests of
`adze-tool` compare the trees of generated parsers with Tree-sitter 0.25.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT License](LICENSE-MIT) at your option. The algorithms are those of
Tree-sitter by Max Brunsfeld and contributors, which has the
[MIT License](LICENSE-TREE-SITTER).
