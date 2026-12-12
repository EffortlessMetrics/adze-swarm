//! Inspect the generated arithmetic tables and concrete syntax trees.
#[cfg(feature = "pure-rust")]
fn main() {
    use adze::pure_parser::Parser;
    use adze_example::arithmetic::{LANGUAGE, SMALL_PARSE_TABLE, SMALL_PARSE_TABLE_MAP};

    println!(
        "Arithmetic has {} symbols, {} states and {} tokens",
        LANGUAGE.symbol_count, LANGUAGE.state_count, LANGUAGE.token_count
    );
    // The generated slices carry their own lengths. The counts in LANGUAGE
    // cannot be used to infer the lengths of compressed table buffers.
    println!(
        "First state offsets: {:?}",
        SMALL_PARSE_TABLE_MAP.iter().take(5).collect::<Vec<_>>()
    );
    println!("Compressed parse table: {} words", SMALL_PARSE_TABLE.len());

    let mut parser = Parser::new();
    parser
        .set_language(&LANGUAGE)
        .expect("valid arithmetic language");
    for source in ["42", "1 - 2", "3 * 4", "5 - 6", "1 - 2 * 3", "1 * 2 - 3"] {
        let result = parser.parse_string(source);
        assert!(result.errors.is_empty(), "{source:?}: {:?}", result.errors);
        let root = result.root.expect("arithmetic tree");
        assert_eq!((root.start_byte, root.end_byte), (0, source.len()));
        println!("\n{source}");
        print_node(&root, source, 0);
    }
}

#[cfg(feature = "pure-rust")]
fn print_node(node: &adze::pure_parser::ParsedNode, source: &str, indent: usize) {
    let text = &source[node.start_byte..node.end_byte];
    println!(
        "{:indent$}{} {}..{} {text:?}",
        "",
        node.kind(),
        node.start_byte,
        node.end_byte
    );
    for child in &node.children {
        print_node(child, source, indent + 2);
    }
}

#[cfg(not(feature = "pure-rust"))]
fn main() {
    eprintln!("Enable the pure-rust feature to inspect the parser.");
}
