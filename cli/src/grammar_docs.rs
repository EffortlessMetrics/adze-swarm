//! Markdown for the same annotated modules that parser generation visits.

use crate::{grammar_analysis, grammar_source};
use anyhow::{Context, Result, ensure};
use std::io::Write;
use std::path::{Path, PathBuf};
use syn::ext::IdentExt;

/// The text of the doc comments on one declaration.
fn comments(attrs: &[syn::Attribute]) -> String {
    let mut text = String::new();
    for attr in attrs {
        if attr.path().is_ident("doc")
            && let syn::Meta::NameValue(value) = &attr.meta
            && let syn::Expr::Lit(value) = &value.value
            && let syn::Lit::Str(comment) = &value.lit
        {
            // syn turns Rust doc comments into literal doc attributes.
            // Only remove the conventional space after ///. Additional
            // spaces and empty lines carry meaning in Markdown.
            let line = comment.value();
            let is_comment = attr
                .pound_token
                .span
                .source_text()
                .is_some_and(|source| source.starts_with("//"));
            text.push_str(if is_comment {
                line.strip_prefix(' ').unwrap_or(&line)
            } else {
                &line
            });
            text.push('\n');
        }
    }
    text
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

/// List each documented field. Its later lines stay inside the list item.
fn fields(prefix: &str, fields: &syn::Fields, out: &mut String) {
    for (index, field) in fields.iter().enumerate() {
        let name = field
            .ident
            .as_ref()
            .map_or_else(|| index.to_string(), |name| name.unraw().to_string());
        entry(&format!("{prefix}{name}"), &comments(&field.attrs), out);
    }
}

fn entry(name: &str, text: &str, out: &mut String) {
    if is_blank(text) {
        return;
    }
    let text = text.trim_matches('\n');
    // Code fences, headings and other blocks have to start their own line.
    let inline = text.starts_with(|c: char| c.is_alphanumeric() || "`*_\"'([".contains(c))
        && !text.starts_with("```")
        && !text.starts_with("* ");
    out.push_str(&format!("- `{name}`:{}", if inline { " " } else { "\n" }));
    for (index, line) in text.lines().enumerate() {
        if index != 0 || !inline {
            out.push('\n');
            if !line.is_empty() {
                out.push_str("  ");
            }
        }
        out.push_str(line);
    }
    out.push('\n');
}

/// Markdown for one grammar module. Child modules have their own sections.
fn document(module: &syn::ItemMod) -> String {
    let mut docs = comments(&module.attrs);
    for item in module.content.iter().flat_map(|(_, items)| items) {
        let mut members = String::new();
        let (name, attrs) = match item {
            syn::Item::Struct(item) => {
                fields("", &item.fields, &mut members);
                (&item.ident, &item.attrs)
            }
            syn::Item::Enum(item) => {
                for variant in &item.variants {
                    let name = variant.ident.unraw().to_string();
                    entry(&name, &comments(&variant.attrs), &mut members);
                    fields(&format!("{name}."), &variant.fields, &mut members);
                }
                (&item.ident, &item.attrs)
            }
            // Helpers inside the module can explain what a leaf converts to.
            syn::Item::Fn(item) => (&item.sig.ident, &item.attrs),
            syn::Item::Const(item) => (&item.ident, &item.attrs),
            syn::Item::Static(item) => (&item.ident, &item.attrs),
            syn::Item::Type(item) => (&item.ident, &item.attrs),
            _ => continue,
        };
        let about = comments(attrs);
        if is_blank(&about) && members.is_empty() {
            continue;
        }
        if !docs.is_empty() {
            docs.push('\n');
        }
        docs.push_str(&format!("### `{}`\n", name.unraw()));
        for part in [about, members] {
            if !is_blank(&part) {
                docs.push('\n');
                docs.push_str(&part);
            }
        }
    }
    docs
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
            sections.push((name, document(module)));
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
