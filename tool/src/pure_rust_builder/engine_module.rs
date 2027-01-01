//! The part of a generated parser that `adze-engine` runs.

use adze_tablegen::tree_sitter_tables::{RustOptions, generate};
use anyhow::Result;
use proc_macro2::TokenStream;

/// The name of the module inside the generated one.
const MODULE: &str = "tree_engine";

/// The engine's language for a `grammar.json` text, as a module to put behind
/// the generated code. It is text because the tables are long and need no
/// formatting.
pub(super) fn write(document: &str) -> Result<String> {
    let generated = generate(document, None)?;
    let mut options = RustOptions::default();
    options.engine = "::adze::__private::engine".to_string();
    let tables = generated.tables.to_rust(&options);
    Ok(format!(
        "\n/// The tables of the parser, as Tree-sitter would generate them.\n\
         #[allow(warnings, clippy::all)]\n\
         #[rustfmt::skip]\n\
         mod {MODULE} {{\n{tables}}}\n"
    ))
}

/// A pointer to the language in that module.
pub(super) fn pointer() -> TokenStream {
    let module = quote::format_ident!("{MODULE}");
    quote::quote!(#module::language())
}

/// Tell the author that the parser runs on Adze's own tables.
pub(super) fn warn(grammar: &str, error: &anyhow::Error) {
    if std::env::var_os("OUT_DIR").is_none() {
        return;
    }
    println!(
        "cargo:warning=grammar '{grammar}': `tree-sitter generate` would refuse it, \
         so parsing uses Adze's own engine and is slower"
    );
    for line in format!("{error:#}").lines() {
        println!("cargo:warning=  {line}");
    }
}
