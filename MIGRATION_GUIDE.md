# Rewrite a Tree-sitter grammar in Rust

This guide translates a small `grammar.js` rule by rule. The result returns
typed Rust values. If a syntax tree is enough, keep your `grammar.js` and
[import it](docs/how-to/import-a-tree-sitter-grammar.md). To move code that
walks a tree, see [Migrating from Tree-sitter](docs/reference/migrating-from-tree-sitter.md).

## Start with the JavaScript grammar

This language has functions, blocks and arithmetic.

```javascript
module.exports = grammar({
  name: 'tiny',

  extras: $ => [/\s/, $.comment],
  word: $ => $.identifier,

  rules: {
    source_file: $ => repeat($._statement),

    _statement: $ => choice($.function, $.expression_statement),

    function: $ => seq(
      'fn',
      field('name', $.identifier),
      field('parameters', $.parameter_list),
      field('return_type', optional($.return_type)),
      field('body', $.block)
    ),

    parameter_list: $ => seq(
      '(',
      optional(seq($.identifier, repeat(seq(',', $.identifier)))),
      ')'
    ),

    return_type: $ => seq('->', $.identifier),
    block: $ => seq('{', repeat1($._statement), '}'),
    expression_statement: $ => seq($._expression, ';'),

    _expression: $ => choice(
      prec.left(1, seq($._expression, '+', $._expression)),
      prec.left(2, seq($._expression, '*', $._expression)),
      prec(3, seq('-', $._expression)),
      $.identifier,
      $.number
    ),

    identifier: $ => /[a-zA-Z_]\w*/,
    number: $ => /\d+/,
    comment: $ => /\/\/[^\n]*/
  }
});
```

## Write the rules as types

Set up a library with [these instructions](docs/tutorials/getting-started.md#installation),
then put the grammar in `src/lib.rs`. A sequence becomes a struct with its
fields in the same order. A choice becomes an enum. The comments name the
Tree-sitter form.

```rust
#[adze::grammar("tiny")]
pub mod tiny {
    // The first rule is the root.
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct SourceFile {
        // repeat($.statement)
        pub statements: Vec<Statement>,
    }

    // choice(...)
    #[derive(Debug, PartialEq)]
    pub enum Statement {
        Function(Function),
        Expression(ExpressionStatement),
    }

    // seq('fn', field('name', $.identifier), ...)
    #[derive(Debug, PartialEq)]
    pub struct Function {
        #[adze::leaf(text = "fn")]
        _fn: (),
        pub name: Identifier,
        pub parameters: ParameterList,
        // optional($.return_type)
        pub return_type: Option<ReturnType>,
        pub body: Block,
    }

    #[derive(Debug, PartialEq)]
    pub struct ParameterList {
        #[adze::leaf(text = "(")]
        _open: (),
        // optional(seq($.identifier, repeat(seq(',', $.identifier))))
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub names: Vec<Identifier>,
        #[adze::leaf(text = ")")]
        _close: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct ReturnType {
        #[adze::leaf(text = "->")]
        _arrow: (),
        pub name: Identifier,
    }

    #[derive(Debug, PartialEq)]
    pub struct Block {
        #[adze::leaf(text = "{")]
        _open: (),
        // repeat1($.statement)
        #[adze::repeat(non_empty = true)]
        pub statements: Vec<Statement>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct ExpressionStatement {
        pub expression: Expression,
        #[adze::leaf(text = ";")]
        _semicolon: (),
    }

    #[derive(Debug, PartialEq)]
    pub enum Expression {
        // prec.left(1, seq($.expression, '+', $.expression))
        #[adze::prec_left(1)]
        Add(Box<Expression>, #[adze::leaf(text = "+")] (), Box<Expression>),
        #[adze::prec_left(2)]
        Multiply(Box<Expression>, #[adze::leaf(text = "*")] (), Box<Expression>),
        // prec(3, seq('-', $.expression))
        #[adze::prec(3)]
        Negate(#[adze::leaf(text = "-")] (), Box<Expression>),
        Identifier(Identifier),
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u32>())] u32),
    }

    // word: $ => $.identifier
    #[adze::word]
    #[derive(Debug, PartialEq)]
    pub struct Identifier {
        #[adze::leaf(pattern = r"[a-zA-Z_]\w*")]
        pub text: String,
    }

    // extras: $ => [/\s/, $.comment]
    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _space: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Comment {
        #[adze::leaf(pattern = r"//[^\n]*")]
        _comment: (),
    }
}
```

## Check the result

Add these tests below the grammar and run `cargo test --lib`.

```rust
#[cfg(test)]
mod tiny_tests {
    use super::tiny::{self, Expression, Statement};

    #[test]
    fn reads_a_function() {
        let source = "fn area(w, h) -> int { w * -h + 1; } // size";
        let file = tiny::parse(source).expect("valid source");
        let [Statement::Function(area)] = &file.statements[..] else {
            panic!("expected one function");
        };
        assert_eq!(area.name.text, "area");
        assert_eq!(area.parameters.names.len(), 2);
        assert!(area.return_type.is_some());
        let [Statement::Expression(body)] = &area.body.statements[..] else {
            panic!("expected one expression");
        };
        // `*` binds more tightly than `+`.
        assert!(matches!(body.expression, Expression::Add(..)));
    }

    #[test]
    fn refuses_other_input() {
        // The block needs a statement.
        assert!(tiny::parse("fn empty() {}").is_err());
        // `fna` is one word.
        assert!(tiny::parse("fna() { 1; }").is_err());
        // The number does not fit in a `u32`.
        assert!(tiny::parse("4294967296;").is_err());
    }
}
```

Then try files that your Tree-sitter parser accepts, and some that it refuses.

## Translate the other parts

| Tree-sitter | Adze |
| --- | --- |
| `prec.right(n, ...)` | `#[adze::prec_right(n)]`. A level must be a whole number from 0 to 32767, so shift negative levels up. |
| `prec.dynamic(n, ...)` | `#[adze::prec_dynamic(n)]` with the `glr` feature. See [an example](docs/how-to/handle-precedence.md#prefer-one-reading-of-ambiguous-input). |
| `conflicts` | There is no list. Run `adze stats src/lib.rs` to see the conflicts. Then [settle them with a level, or enable `glr`](docs/how-to/handle-precedence.md#find-conflicts). |
| `externals` | A [scanner in Rust](docs/how-to/external-scanners.md). |
| `token(...)` | One `#[adze::leaf(pattern = "...")]` for the whole token. |
| `inline`, `supertypes` | Leave them out. The Rust types describe the values. |
| `alias`, `token.immediate`, `precedences` | There is no attribute for these. If the grammar depends on them, [import it](docs/how-to/import-a-tree-sitter-grammar.md) instead. |

A field's name is the name of the struct field. For a tuple variant, add
`#[adze::field("name")]` to the field.

Without `glr`, the parser follows one rule at each conflict and can refuse
valid input. The build prints a warning for this.

## Update your queries

The nodes take the names of the Rust types, so change each pattern. For the
grammar above, `(function name: (identifier) @name)` becomes:

```scheme
(Function name: (Identifier) @name)
```

Print the tree of an input to see its names:

```bash
adze parse src/lib.rs input.txt --format sexp
```

[Query compatibility](docs/reference/query-compatibility.md) lists the
supported patterns.

## Upgrade an Adze parser

This page used to describe the changes in Adze 0.6.0. To move an existing
parser to the current version, follow
[Upgrade an existing Adze parser](docs/how-to/upgrade-a-parser.md). The old
notes remain in the
[previous revision](https://github.com/EffortlessMetrics/adze-swarm/blob/39f3eeedf6afc71993fe2f58a7abb050d62fa38c/MIGRATION_GUIDE.md).
