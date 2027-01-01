# adze-tablegen

This crate is an internal part of [Adze](https://crates.io/crates/adze). To write
a parser, start with the `adze` crate.

`adze-tablegen` provides table generation and compression utilities used by the
`adze` pipeline. It converts parser IR and GLR artifacts into runtime-ready
parse tables and related generated outputs.

If you used `compress(&table)`, follow the [compression migration guide](MIGRATING.md)
to supply token columns and check the result against the original table.

## Native alias table limits

An alias row has one cell per position, including positions without an
alias. The row width (stride) is the larger of the longest sequence and
`Grammar::max_alias_sequence_length`. Both the stride and each row start
(`production_id * stride`) must fit in `u16` (0 through 65,535). For example,
two rows of width 65,535 fit because the second starts at 65,535. A third
row would start at 131,070.

`AbiLanguageBuilder::try_generate` and `LanguageBuilder::generate_language`
return `TableGenError::InvalidTable` for either overflow. Check the reported
production, remove unnecessary padding or reduce gaps in production IDs.
The separate 255-symbol limit on generated rule bodies still applies.

## Generated ASCII character classes

The pure Rust lexer supports a single ASCII bracket class such as `[a-cX-Z]`
and a greedy nonempty run such as `[0-9a-f]+`. A word annotation retains
the declared set. For example, `[A-Z_]+` matches `Q_Z` and stops before
the digit in `Q2`. The generator resolves ranges, escapes and set operations
with `regex-syntax` and emits a fixed membership mask for new classes.
Existing specialized matchers still handle common spellings.

This class matcher excludes nullable expressions, non-ASCII ranges and
compound patterns. Any other pattern that consumes input and uses no
anchor or word boundary, such as `-?\d+` or `\p{L}+`, is compiled to a
byte automaton of at most 4,096 states and emitted as static tables. It
matches what the `regex` crate matches for the same pattern at the cursor,
except that `\d`, `\w` and `\s` are ASCII classes in every token pattern.
Call `lexer_gen::unsupported_pattern_reason` to check whether the generator
has a matcher for a particular token pattern.
