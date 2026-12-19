//! Markdown for the same annotated modules that parser generation visits.

use crate::analyze_grammar_file;
use anyhow::{Context, Result, bail, ensure};
use std::fs;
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
    let mut inputs = Vec::new();
    let expanded = syn_inline_mod::InlinerBuilder::default()
        .inline_with_callback(grammar, |path, _| inputs.push(path.to_owned()))
        .map_err(|error| {
            let message = match error {
                syn_inline_mod::Error::Parse(_) => "Grammar syntax is invalid",
                syn_inline_mod::Error::Io(_) => "Could not read grammar file",
            };
            anyhow::anyhow!("{message}: {}: {error}", grammar.display())
        })?;
    if let Some(error) = expanded.errors().first() {
        bail!("Cannot generate documentation for an incomplete module tree: {error}");
    }

    // The parser builder deliberately accepts best-effort module resolution.
    // Check the expansion above first so a missing import names the actual
    // file instead of producing a misleading "no grammar definitions" error.
    let results = analyze_grammar_file(grammar, false)?;
    let mut sections = Vec::new();
    collect(&expanded.output().items, &mut sections)?;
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
        write_document(&path, &inputs, docs.as_bytes())
            .with_context(|| format!("Could not write documentation to {}", path.display()))?;
        println!("Documentation written to {}", path.display());
    } else {
        std::io::stdout().lock().write_all(docs.as_bytes())?;
    }
    Ok(())
}

fn write_document(path: &Path, inputs: &[PathBuf], docs: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let previous = match path.symlink_metadata() {
        Ok(metadata) => {
            ensure!(
                metadata.is_file(),
                "Expected a regular file. The destination was preserved."
            );
            ensure!(
                !metadata.permissions().readonly(),
                "The read-only destination was preserved."
            );
            // Replacing a file requires directory access, which does not
            // imply permission to update the file. Open without truncating.
            // Use this handle to compare identities even for write-only files.
            let file = fs::OpenOptions::new()
                .write(true)
                .open(path)
                .context("Cannot open the existing file for writing. It was preserved.")?;
            let destination = same_file::Handle::from_file(file)?;
            for input in inputs {
                ensure!(
                    same_file::Handle::from_path(input)? != destination,
                    "This is a grammar source file ({}), which was preserved.",
                    input.display()
                );
            }
            Some(metadata.permissions())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };

    // A partial write must never truncate an existing file. Keep staging
    // on the destination filesystem and avoid following output links.
    let mut builder = tempfile::Builder::new();
    builder.prefix(".adze-doc-");
    #[cfg(unix)]
    if previous.is_none() {
        use std::os::unix::fs::PermissionsExt;
        // Match regular file creation, subject to the caller's umask.
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut staged = builder.tempfile_in(parent)?;
    staged.write_all(docs)?;
    if let Some(permissions) = previous {
        staged.as_file().set_permissions(permissions)?;
        staged.persist(path)?;
    } else {
        staged.persist_noclobber(path)?;
    }
    Ok(())
}
