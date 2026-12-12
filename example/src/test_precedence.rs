//! Multiplication binds more tightly than subtraction. Both associate left.
use crate::arithmetic::grammar;

pub fn test_precedence() {
    println!("Operator precedence and associativity");
    for input in ["1 - 2 * 3", "1 * 2 - 3", "1 - 2 - 3", "1 * 2 * 3"] {
        match grammar::parse(input) {
            Ok(tree) => println!("  {input} = {tree:?}"),
            Err(errors) => eprintln!("  {input}: {errors:?}"),
        }
    }
}
