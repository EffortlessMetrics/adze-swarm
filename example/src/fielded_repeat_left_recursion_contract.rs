//! Generated optimized-grammar fixture for repeat field projection (#1472).
//!
//! `build.rs` optimizes `source_file -> "[" items:letter* note:(bang mark)? "]"`
//! through `GrammarOptimizer` *before* generating, so this module is the
//! generated transport of an already-optimized grammar: the owner slot names
//! the left-recursion entry helper while the retained carrier ordinals index
//! the loop helper.
#[cfg(feature = "pure-rust")]
pub mod grammar {
    const GRAMMAR_NAME: &str = "fielded_repeat_left_recursion";
    include!(concat!(
        env!("OUT_DIR"),
        "/fielded_repeat_left_recursion.rs"
    ));
}
