//! Pass a fixed list of tokens to the parser instead of a tokenizer.

use adze_runtime::{ParseError, Parser, Token, test_helpers::linear_token_language};

fn main() -> Result<(), ParseError> {
    let token = |kind, start, end| Token { kind, start, end };
    // The text has a space, which these tokens leave out.
    let language = linear_token_language("ab", &["a", "b"]).with_static_tokens(vec![
        token(1, 0, 1), // a
        token(2, 2, 3), // b
        token(0, 3, 3), // end of input
    ]);

    let mut parser = Parser::new();
    parser.set_language(language)?;
    let tree = parser.parse("a b", None)?;
    let root = tree.root_node();
    println!("{root:?}");
    for child in (0..root.child_count()).filter_map(|index| root.child(index)) {
        println!("  {child:?}");
    }
    Ok(())
}
