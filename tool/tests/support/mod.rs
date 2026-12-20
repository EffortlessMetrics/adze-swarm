//! Strategies for identifiers inserted directly into Rust grammar fixtures.

use proptest::prelude::*;

/// Keep the caller's spelling and length constraints. Let the Rust parser
/// reject keywords such as `Self`. Also exclude `gen`, reserved in Rust 2024.
pub fn rust_ident(pattern: &'static str) -> impl Strategy<Value = String> {
    pattern.prop_filter("valid Rust 2024 identifier", |name| {
        name.as_str() != "gen" && syn::parse_str::<syn::Ident>(name).is_ok()
    })
}
