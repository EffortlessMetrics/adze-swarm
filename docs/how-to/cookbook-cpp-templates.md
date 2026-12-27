# Parse nested template arguments

In C++ the text `>>` can be a right shift or the end of two nested template
argument lists. This recipe parses both in one grammar.

```cpp
vector<vector<int>> matrix;
value >> amount;
```

The parser asks for a token that the current state can use. After
`vector<vector<int` the grammar can close a list with `>` but has no use
for a shift operator, so the two characters become two closing tokens.
After `value` the shift operator is the only one of the two that fits.
You don't need precedence, GLR or a scanner for this grammar.

## The grammar

Create a project with the [quickstart](../tutorials/quickstart-10-minutes.md).
Append this module to `src/lib.rs` in that project.

```rust
#[adze::grammar("cpp_templates")]
pub mod cpp_templates {
    /// One statement, ending in a semicolon.
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Statement {
        Declaration(Type, Name, #[adze::leaf(text = ";")] ()),
        Shift(
            Name,
            #[adze::leaf(text = ">>")] (),
            Name,
            #[adze::leaf(text = ";")] (),
        ),
    }

    #[derive(Debug, PartialEq)]
    pub enum Type {
        Template(
            Name,
            #[adze::leaf(text = "<")] (),
            Arguments,
            #[adze::leaf(text = ">")] (),
        ),
        Simple(Name),
    }

    #[derive(Debug, PartialEq)]
    pub struct Arguments {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub types: Vec<Type>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Name {
        #[adze::leaf(pattern = r"[a-zA-Z_][a-zA-Z0-9_]*", transform = |s| s.to_owned())]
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

## Check both readings

Add these tests after the module and run `cargo test --lib`.

```rust
#[cfg(test)]
mod cpp_template_tests {
    use super::cpp_templates::{self, Statement, Type};

    fn template(ty: &Type) -> (&str, &[Type]) {
        match ty {
            Type::Template(name, (), arguments, ()) => (&name.text, &arguments.types),
            Type::Simple(name) => panic!("{} has no arguments", name.text),
        }
    }

    #[test]
    fn two_closing_brackets_end_two_lists() {
        for source in ["vector<vector<int>> m;", "vector<vector<int> > m;"] {
            let Statement::Declaration(ty, name, ()) = cpp_templates::parse(source).unwrap()
            else {
                panic!("expected a declaration");
            };
            assert_eq!(name.text, "m");
            let (outer, arguments) = template(&ty);
            assert_eq!((outer, arguments.len()), ("vector", 1));
            let (inner, arguments) = template(&arguments[0]);
            assert_eq!((inner, arguments.len()), ("vector", 1));
            assert!(matches!(&arguments[0], Type::Simple(name) if name.text == "int"));
        }
    }

    #[test]
    fn three_lists_can_close_together() {
        let source = "map<string, vector<pair<int, int>>> lookup;";
        assert!(cpp_templates::parse(source).is_ok());
    }

    #[test]
    fn shift_stays_one_operator() {
        let Statement::Shift(left, (), right, ()) = cpp_templates::parse("x >> y;").unwrap()
        else {
            panic!("expected a shift");
        };
        assert_eq!((left.text.as_str(), right.text.as_str()), ("x", "y"));
        assert!(cpp_templates::parse("x > > y;").is_err());
    }

    #[test]
    fn an_open_list_is_an_error() {
        assert!(cpp_templates::parse("vector<vector<int> m;").is_err());
    }
}
```

The last two tests matter as much as the first. They show that the grammar
still treats `>>` as a single token in a shift and that it counts the
closing brackets.

## Where this stops

This grammar covers types and one operator. In full C++, `a < b >> c` needs
to know whether `a` names a template, which depends on earlier declarations.
Adze has no attribute that supplies that context to the parser.

First find out where the two readings separate.

**They split the text into different tokens.** `>>` can be one token or two.
Where the parser can accept either, the lexer can choose the longer `>>`, and
the parser never sees two `>` tokens. Neither precedence nor `glr` brings back
a token that the lexer didn't produce. Write the rules so that only one of the
two is valid at each point. This grammar does that: `>` can follow a type
argument and `>>` can't.

**They use the same tokens in different rules.** This is a parse conflict,
and you have two choices.

- Pick one reading with [precedence](handle-precedence.md).
- Keep the conflict and enable `glr`. The parser returns one selected tree
  and reports the others in `document.ambiguities()`. Start with the
  [ambiguity walkthrough](../tutorials/glr-quickstart.md#ambiguity-walkthrough),
  then use your symbol table to decide whether to accept the selection.

To see which rules conflict, follow [Visualizing GLR conflicts](visualize-glr.md).
