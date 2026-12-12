//! Whitespace is accepted before, between and after tokens.
use crate::arithmetic::grammar;

pub fn test_whitespace_parsing() {
    println!("Whitespace");
    for input in ["42", "  42", "42  ", "1 - 2", "  10  -  5  *  2  "] {
        match grammar::parse(input) {
            Ok(tree) => println!("  {input:?} = {tree:?}"),
            Err(errors) => eprintln!("  {input:?}: {errors:?}"),
        }
    }
}
