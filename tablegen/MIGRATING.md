# Migrate to the three-argument table compressor

If your code calls `compress(&table)`, pass two more arguments to
`TableCompressor::compress`. The compressor needs the token columns and a
flag that tells it whether the start rule can match empty input.

## Compress and validate a table

This example uses `adze-ir`, `adze-glr-core` and `adze-tablegen` from the
same revision. It builds a grammar for a name, compresses its parse table
and checks the compressed data against the original table.

```rust
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::builder::GrammarBuilder;
use adze_tablegen::{TableCompressor, collect_token_indices, eof_accepts_or_reduces};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let grammar = GrammarBuilder::new("demo")
        .token("name", "[a-z]+")
        .rule("module", vec!["name"])
        .start("module")
        .build();
    let sets = FirstFollowSets::compute(&grammar)?;
    let table = build_lr1_automaton(&grammar, &sets)?;
    let columns = collect_token_indices(&grammar, &table);
    let nullable = eof_accepts_or_reduces(&table);
    let compressed = TableCompressor::new().compress(&table, &columns, nullable)?;
    compressed.validate(&table)?;
    Ok(())
}
```

- `collect_token_indices` returns sorted, distinct column indices. It uses
  `table.eof_symbol` to find the end-of-input column and skips symbols with
  no mapping. Neither the symbol ID nor its column has to be zero.
- `eof_accepts_or_reduces` looks for a direct accept or reduce action on
  end of input in state zero. It returns `false` if that row or column is
  missing. If you already know whether the start rule is nullable, pass
  that value as the third argument.

If you use `StaticLanguageGenerator::new(grammar, table)`, call
`compress_tables()` on the mutable generator. It collects the columns
and checks the end-of-input action when `start_can_be_empty` is `false`.
On success, `generator.compressed_tables` contains the result.

From a source checkout, run the corresponding Rustdoc example and look
for a passing test for `TableCompressor::compress`.

```sh
cargo test --locked -p adze-tablegen --doc --features strict_docs compress::TableCompressor::compress
```
