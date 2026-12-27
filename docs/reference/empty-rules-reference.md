# Empty rules quick reference

These results are for the default pure-Rust generator. See
[Rules that can match nothing](../explanations/empty-rules.md) for complete
grammars and the other backends.

| You write | Empty input for that field |
| --- | --- |
| `Vec<T>` | Accepted. Returns `[]`, also in a struct with no other fields. |
| `Vec<T>` with `#[adze::delimited(...)]` | Accepted. Returns `[]`. |
| `Vec<T>` with `#[adze::repeat(non_empty = true)]` | Rejected when parsing, with a diagnostic. |
| `Option<T>` | Accepted. Returns `None`. |
| `leaf(pattern = r"\s*")` or any pattern that can match nothing | Refused when generating the parser. |

## Common fixes

- **`zero-width token: use a pattern that consumes input`.** Change `*` to
  `+` in the pattern. Make the field optional if the token can be absent.
- **`expected attribute arguments in parentheses: #[adze::skip(...)]`.**
  `skip` sets a field without reading input and needs a value, such as
  `#[adze::skip(false)]`. To read punctuation and discard it, use a `()`
  field with a `leaf` attribute.
- **"The rule matches the empty string" from Tree-sitter.** The `tree-sitter-standard` and
  `tree-sitter-c2rust` backends use Tree-sitter's own rule check. Add a
  token that is always present, or require one item with `non_empty = true`.
