//! Unambiguous precedence levels keep long inputs linear in tree size.
//! Use only the IR and GLR crates that also ship with the runtime.
use adze_ir::{Grammar, builder::GrammarBuilder};

pub fn grammar() -> Grammar {
    GrammarBuilder::new("arithmetic")
        .token("NUMBER", r"/[0-9]+/")
        .token("+", "+")
        .token("*", "*")
        .token("(", "(")
        .token(")", ")")
        .rule("expression", vec!["expression", "+", "product"])
        .rule("expression", vec!["product"])
        .rule("product", vec!["product", "*", "atom"])
        .rule("product", vec!["atom"])
        .rule("atom", vec!["NUMBER"])
        .rule("atom", vec!["(", "expression", ")"])
        .start("expression")
        .build()
}
