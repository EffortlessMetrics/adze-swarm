//! The part of a generated parser that `adze-engine` runs.

use crate::grammar_js::Origin;
use adze_tablegen::tree_sitter_tables::{
    Diagnostic, LanguageTables, RustOptions, SymbolMetadata, generate,
};
use anyhow::{Result, bail};
use proc_macro2::TokenStream;

/// The name of the module inside the generated one.
const MODULE: &str = "tree_engine";
/// Where generated code finds the engine and its link.
const SUPPORT: &str = "::adze::__private";

/// The engine's language for an imported grammar, as a module to put behind the
/// generated code. It is text because the tables are long and need no
/// formatting.
pub(super) fn write(origin: &Origin) -> Result<String> {
    let generated = generate(&origin.document, None)?;
    if let Some(endless) = (generated.warnings.iter())
        .find(|warning| matches!(warning, Diagnostic::EndlessRule { .. }))
    {
        bail!("{endless}");
    }
    let mut options = RustOptions::default();
    options.engine = format!("{SUPPORT}::engine");
    let tables = generated.tables.to_rust(&options);
    let names: String = (names(origin, &generated.tables).iter())
        .map(|(number, name, named)| format!("({number}, {name:?}, {named}), "))
        .collect();
    Ok(format!(
        "\n/// The tables of the parser, as Tree-sitter would generate them.\n\
         #[allow(warnings, clippy::all)]\n\
         #[rustfmt::skip]\n\
         mod {MODULE} {{\n{tables}\n\
         pub static LINK: {SUPPORT}::EngineLink = {SUPPORT}::EngineLink {{\n    \
         // SAFETY: the generator wrote this language.\n    \
         language: unsafe {{ {SUPPORT}::engine::generated::Generated::new(&LANGUAGE) }},\n    \
         names: &[{names}],\n}};\n}}\n"
    ))
}

/// The symbols with another name in Adze's tables: their number, that name and
/// whether its nodes are named.
fn names(origin: &Origin, tables: &LanguageTables) -> Vec<(usize, String, bool)> {
    let pattern = |name: &String, metadata: &SymbolMetadata| {
        // Patterns have no name to show.
        let hidden = !metadata.visible && !metadata.named;
        (origin.patterns.get(name).filter(|_| hidden)).map(|name| (name.clone(), false))
    };
    let mut renamed = tables.renamed.iter().peekable();
    (tables.symbol_names.iter().zip(&tables.symbol_metadata))
        .enumerate()
        .take(tables.symbol_count as usize)
        .filter_map(|(number, (shown, metadata))| {
            let (name, named) = match renamed.next_if(|symbol| usize::from(symbol.number) == number)
            {
                Some(symbol) => pattern(&symbol.name, &symbol.metadata)
                    .unwrap_or_else(|| (symbol.name.clone(), symbol.metadata.named)),
                None => pattern(shown, metadata)?,
            };
            Some((number, name, named))
        })
        .collect()
}

/// A pointer to what the runtime needs to know of that module.
pub(super) fn pointer() -> TokenStream {
    let module = quote::format_ident!("{MODULE}");
    quote::quote!((&raw const #module::LINK))
}

/// Tell the author that the parser runs on Adze's own tables.
pub(super) fn warn(grammar: &str, error: &anyhow::Error) {
    if std::env::var_os("OUT_DIR").is_none() {
        return;
    }
    println!(
        "cargo:warning=grammar '{grammar}': Tree-sitter could not use it, \
         so parsing takes Adze's own engine and is slower"
    );
    for line in format!("{error:#}").lines() {
        println!("cargo:warning=  {line}");
    }
}
