# Arithmetic parser examples

Run these commands from the repository root. The example package has its own
manifest and lockfile. Its default backend is pure Rust.

```sh
cargo run --locked --manifest-path example/Cargo.toml -- --demo
printf '10 - 2 * 3\n42\n' | cargo run --quiet --locked --manifest-path example/Cargo.toml
cargo run --locked --manifest-path example/Cargo.toml --example arithmetic_pure_parser -- '10 - 2 * 3'
```

The grammar accepts nonnegative integer literals that fit in an `i32`,
subtraction and multiplication. Both operators associate left. Multiplication
has higher precedence, so the first expression produces
`Sub(Number(10), (), Mul(Number(2), (), Number(3)))`.

Run without arguments for one expression per line. In a terminal, enter a blank
line to finish. Piped input skips blank lines and prints one tree per successful
parse. Errors go to standard error with byte offsets relative to the original
line. An invalid UTF-8 sequence reports its byte range and skips that line.
Remaining lines still run. The exit code is 1 if any line failed and 2 for
invalid options.

The four standalone programs cover syntax trees (`test_arithmetic_pure`),
reusing a parser after a syntax error (`test_pure_rust_parser`), the difference
between syntax and conversion errors (`pure_rust_demo`) and typed expressions
(`arithmetic_pure_parser`). The last accepts an expression on the command line.

Run the example suite with `cargo test --locked --manifest-path example/Cargo.toml`.
