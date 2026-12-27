# Rules that can match nothing

An empty file is a valid program in many languages. So is an empty argument
list. In Adze, `Vec<T>` and `Option<T>` fields can match no input, and the
parser generator accepts them wherever the rest of the grammar makes the
empty case clear.

## What works

The pure-Rust generator accepts all four shapes below. A rule may be empty
even when it is the root of the grammar.

| Shape | Input | Result |
| --- | --- | --- |
| A struct whose only field is a `Vec<T>` | the empty string | `[]` |
| A struct whose only field is an `Option<T>` | the empty string | `None` |
| A delimited `Vec<T>` between brackets | `[]` or `[ ]` | `[]` |
| A required field followed by a `Vec<T>` | `foo` | one name and `[]` |

The following grammars cover the root and bracket cases. You don't need an
extra token to make the rule consume something.

```rust
#[adze::grammar("module_file")]
pub mod module_file {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Module {
        pub names: Vec<Name>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub text: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _whitespace: (),
    }
}
```

```rust
#[adze::grammar("name_list")]
pub mod name_list {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct List {
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub names: Vec<Name>,
        #[adze::leaf(text = "]")]
        _close: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-z]+", transform = |s| s.to_owned())]
        pub text: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _whitespace: (),
    }
}
```

`module_file::parse("")` returns an empty module. `name_list::parse("[a,]")`
fails because a comma must be followed by another name.

## Require at least one item

Add `non_empty = true` when an empty list is a mistake in your language.
The parser then reports the missing item.

```rust
#[adze::repeat(non_empty = true)]
pub names: Vec<Name>,
```

## What fails

**A token that can match nothing.** A lexer that returned an empty token
could return it forever. The generator refuses patterns such as `\s*` and
names the token.

```text
unsupported lexical pattern for '_/\s*/': zero-width token: use a pattern that consumes input (pattern: "\\s*")
```

Use `\s+` in an [`extra`](../reference/api.md#grammar-attributes) to allow
optional whitespace. Make the field a `Vec<T>` or `Option<T>` to allow an
optional value.

**An empty rule inside a repetition.** `Vec<T>` repeats `T`. If `T` can also
be empty, the input does not say how many empty items it holds. Put the
optional part inside a rule that always consumes a token.

**`#[adze::skip]` used to hide a token.** `skip` gives a field a value
without reading input. It takes the value as an argument, for example
`#[adze::skip(false)]`. To read a token and drop its text, give the field
type `()` with a `leaf` attribute, as `_open` does above.

## The other backends

The `tree-sitter-standard` and `tree-sitter-c2rust` features hand the
grammar to Tree-sitter's generator. Tree-sitter rejects a syntax rule that
matches the empty string, and the build fails with "The rule `Module` matches
the empty string". That includes a root such as `Module` above, because the
generated grammar wraps it in another start rule. The brackets in `List` keep
that rule non-empty.

## Inspect the generated grammar

```sh
ADZE_EMIT_ARTIFACTS=true cargo build -vv
```

Look for `grammar.ir.json` in the crate's `OUT_DIR`, as described in
[debugging and artifacts](architecture.md#debugging-and-artifacts). An
optional or repeated field appears as a helper rule with an empty
alternative. [Symbol normalization](symbol-normalization.md) explains how
those helpers are made.
