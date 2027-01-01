//! Identify the grammar and namespace the package created by `adze parse`.

use anyhow::Result;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

pub(super) struct StaticGrammar {
    pub module: String,
    pub package: String,
    /// The file is a crate root whose grammar another crate can use.
    pub library: bool,
}

impl StaticGrammar {
    pub fn read(grammar: &Path) -> Result<Self> {
        crate::grammar_source::refuse_tree_sitter_grammar(grammar)?;
        let content = fs::read_to_string(grammar).map_err(|e| {
            anyhow::anyhow!("Could not read grammar file {}: {}", grammar.display(), e)
        })?;
        crate::grammar_source::refuse_tree_sitter_grammar(grammar)?;
        let (module, public) = single_top_level_grammar_module(grammar, &content)?;

        // A shared CARGO_TARGET_DIR also shares root-package fingerprints,
        // build script output and the final executable. A fixed package name
        // can therefore run another grammar, even when this one fails to
        // compile. Distinguish different source locations and edits while
        // allowing Cargo to share dependencies. This is not a cache key:
        // we still invoke Cargo on every request to resolve the full build.
        let hash = Sha256::new()
            .chain_update(grammar.as_os_str().as_encoded_bytes())
            .chain_update([0])
            .chain_update(content.as_bytes())
            .finalize();
        let package = format!("adze-cli-parse-runner-{hash:x}");
        Ok(Self {
            module,
            package,
            // Any other file may be a module that needs its parent.
            library: public && grammar.file_name().is_some_and(|name| name == "lib.rs"),
        })
    }
}

fn single_top_level_grammar_module(grammar: &Path, content: &str) -> Result<(String, bool)> {
    let file = crate::nesting::check(content, 0)
        .and_then(|_| syn::parse_file(content))
        .map_err(|e| crate::grammar_source::syntax_error(grammar, content, &e))?;

    let modules = file
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Mod(module) if has_adze_grammar_attr(&module.attrs) => Some((
                module.ident.to_string(),
                matches!(module.vis, syn::Visibility::Public(_)),
            )),
            _ => None,
        })
        .collect::<Vec<_>>();

    match modules.as_slice() {
        [selected] => Ok(selected.clone()),
        [] => anyhow::bail!(
            "No top-level adze grammar module found in {}. Pass the file that declares #[adze::grammar(...)], such as src/grammar.rs in a starter.",
            grammar.display()
        ),
        _ => anyhow::bail!(
            "Static CLI parse supports exactly one top-level grammar module; found {} in {}",
            modules.len(),
            grammar.display()
        ),
    }
}

fn has_adze_grammar_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "grammar")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shared_target_separates_grammar_paths_and_source_revisions() {
        let fixture = tempfile::tempdir().unwrap();
        let a = fixture.path().join("first grammar π.rs");
        let b = fixture.path().join("second grammar π.rs");
        let content = r#"#[adze::grammar("same")] mod grammar {}"#;
        fs::write(&a, content).unwrap();
        fs::write(&b, content).unwrap();
        let original = StaticGrammar::read(&a).unwrap();
        assert_eq!(original.module, "grammar");
        assert_eq!(StaticGrammar::read(&a).unwrap().package, original.package);
        assert_ne!(StaticGrammar::read(&b).unwrap().package, original.package);
        fs::write(&a, format!("{content} fn broken() -> Undefined {{}}")).unwrap();
        assert_ne!(StaticGrammar::read(&a).unwrap().package, original.package);
    }
}
