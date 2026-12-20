//! Markdown for the same annotated modules that parser generation visits.

use crate::{grammar_analysis, grammar_source};
use anyhow::{Context, Result, ensure};
use std::io::Write;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};

#[derive(Default)]
struct Comments(String);

impl<'ast> Visit<'ast> for Comments {
    // Child modules are visited separately below. Neither their docs nor
    // docs in surrounding application code belong to this grammar.
    fn visit_item_mod(&mut self, _: &'ast syn::ItemMod) {}

    fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
        if attr.path().is_ident("doc")
            && let syn::Meta::NameValue(value) = &attr.meta
            && let syn::Expr::Lit(value) = &value.value
            && let syn::Lit::Str(text) = &value.lit
        {
            // syn turns Rust doc comments into literal doc attributes.
            // Only remove the conventional space after ///. Additional
            // spaces and empty lines carry meaning in Markdown.
            let line = text.value();
            let is_comment = attr
                .pound_token
                .span
                .source_text()
                .is_some_and(|source| source.starts_with("//"));
            self.0.push_str(if is_comment {
                line.strip_prefix(' ').unwrap_or(&line)
            } else {
                &line
            });
            self.0.push('\n');
        }
    }
}

fn collect(items: &[syn::Item], sections: &mut Vec<(String, String)>) -> Result<()> {
    for item in items {
        let syn::Item::Mod(module) = item else {
            continue;
        };
        // Match adze_tool::generate_grammars' child-before-parent order.
        if let Some((_, children)) = &module.content {
            collect(children, sections)?;
        }
        if let Some(attr) = module
            .attrs
            .iter()
            .find(|a| a.path() == &syn::parse_quote!(adze::grammar))
        {
            let name = attr.parse_args::<syn::LitStr>()?.value();
            let mut comments = Comments::default();
            visit::visit_item_mod(&mut comments, module);
            sections.push((name, comments.0));
        }
    }
    Ok(())
}

pub(super) fn generate(grammar: &Path, output: Option<PathBuf>) -> Result<()> {
    let source = grammar_source::Source::for_docs(grammar)?;
    let results = grammar_analysis::analyze_checked_file(&source, false)?;
    let mut sections = Vec::new();
    collect(&source.file.items, &mut sections)?;
    ensure!(
        sections
            .iter()
            .map(|(name, _)| name)
            .eq(results.iter().map(|r| &r.grammar_name)),
        "Grammar modules changed during analysis. Retry with unchanged source files."
    );

    let mut docs = String::from("# Grammar Documentation\n\n");
    for (index, (name, comments)) in sections.into_iter().enumerate() {
        if index != 0 {
            docs.push('\n');
        }
        if results.len() > 1 || comments.trim().is_empty() {
            docs.push_str(&format!("## `{name}`\n\n"));
        }
        if comments.trim().is_empty() {
            docs.push_str("Add `///` comments to the grammar module, types or fields to document them here.\n");
        } else {
            docs.push_str(&comments);
        }
    }
    if let Some(path) = output {
        crate::grammar_output::write(&path, std::slice::from_ref(&source), docs.as_bytes())
            .with_context(|| format!("Could not write documentation to {}", path.display()))?;
        println!("Documentation written to {}", path.display());
    } else {
        std::io::stdout().lock().write_all(docs.as_bytes())?;
    }
    Ok(())
}
