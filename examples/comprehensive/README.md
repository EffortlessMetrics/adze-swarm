# A small language

Parse a language with structs, functions, statements and operators into
Rust types. Start here once the [arithmetic starter](../../docs/tutorials/quickstart-10-minutes.md)
makes sense and you want to see a larger grammar.

Run the example from the repository root.

```sh
cargo run --quiet --locked --manifest-path examples/comprehensive/Cargo.toml --example outline
```

It parses [`sample.mini`](examples/sample.mini) and prints the declarations.

```text
struct Point { x: f64, y: f64 }
struct Rectangle { top_left: Point, width: f64, height: f64 }
fn distance(p1: Point, p2: Point) -> f64, 3 statements
fn area(rect: Rectangle) -> f64, 1 statements
fn main(), 7 statements
```

Append `-- path/to/file.mini` to parse your own program. A syntax error
prints the source line with a caret and exits with code 1.

The [grammar](src/lib.rs) shows how to write

- comma-separated lists that can be empty, such as parameters and arguments
- optional clauses, such as a return type or an `else` block
- binary, prefix and postfix operators with precedence
- keywords that can also start a name, using `#[adze::word]`
- comments and whitespace that can appear between any two tokens

Conditions need parentheses. Without them `if ready { }` could start a
struct literal named `ready`.

The [tests](tests/language.rs) check how operators group, what is optional
and where a missing semicolon is reported.

```sh
cargo test --locked --manifest-path examples/comprehensive/Cargo.toml
```
