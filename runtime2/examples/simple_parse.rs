//! Parse two inputs with the Tree-sitter-shaped API.
//!
//! The language accepts exactly `ab`. The second input shows how a repaired
//! tree differs from a clean one.

use adze_runtime::{ParseError, Parser, test_helpers::linear_token_language};

fn main() -> Result<(), ParseError> {
    // A real language would come from a generated crate.
    let mut parser = Parser::new();
    parser.set_language(linear_token_language("ab", &["a", "b"]))?;

    for input in ["ab", "a"] {
        let tree = parser.parse_utf8(input, None)?;
        let root = tree.root_node();
        println!("{input:?}: {root:?}, repaired: {}", root.has_error());
        for child in (0..root.child_count()).filter_map(|index| root.child(index)) {
            println!("  {child:?}, missing: {}", child.is_missing());
        }
    }
    Ok(())
}
