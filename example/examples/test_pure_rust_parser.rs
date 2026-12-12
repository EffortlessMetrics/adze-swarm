//! Smoke-test language initialization and reuse after a syntax error.
#[cfg(feature = "pure-rust")]
fn main() {
    use adze::pure_parser::Parser;
    use adze_example::arithmetic::LANGUAGE;

    let mut parser = Parser::new();
    parser
        .set_language(&LANGUAGE)
        .expect("valid arithmetic language");
    for input in ["42", "1 -", "3 * 4"] {
        let result = parser.parse_string(input);
        if input == "1 -" {
            assert!(
                !result.errors.is_empty(),
                "missing operand was silently accepted"
            );
            println!("{input:?} produced {} diagnostic(s)", result.errors.len());
        } else {
            assert!(result.errors.is_empty(), "{:?}", result.errors);
            let root = result.root.expect("valid input should produce a tree");
            assert_eq!((root.start_byte, root.end_byte), (0, input.len()));
            println!(
                "{input:?} produced {} at {}..{}",
                root.kind(),
                root.start_byte,
                root.end_byte
            );
        }
    }
}

#[cfg(not(feature = "pure-rust"))]
fn main() {
    eprintln!("Enable the pure-rust feature to test parser reuse.");
}
