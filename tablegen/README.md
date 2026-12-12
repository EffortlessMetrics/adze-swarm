# adze-tablegen

`adze-tablegen` provides table generation and compression utilities used by the
`adze` pipeline. It converts parser IR and GLR artifacts into runtime-ready
parse tables and related generated outputs.

## Generated ASCII character classes

The pure Rust lexer supports a single ASCII bracket class such as `[a-cX-Z]`
and a greedy nonempty run such as `[0-9a-f]+`. A word annotation retains
the declared set. For example, `[A-Z_]+` matches `Q_Z` and stops before
the digit in `Q2`. The generator resolves ranges, escapes and set operations
with `regex-syntax` and emits a fixed membership mask for new classes.
Existing specialized matchers still handle common spellings.

This class matcher excludes nullable expressions, non-ASCII ranges and
compound patterns. Call `lexer_gen::unsupported_pattern_reason` to check
whether the generator has a matcher for a particular token pattern.
