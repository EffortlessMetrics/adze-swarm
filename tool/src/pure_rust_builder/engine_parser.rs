//! Languages for the `adze-engine` crate.

use adze_tablegen::tree_sitter_tables::{LanguageTables, RustOptions, generate};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

use super::{
    c_scanner::{CScanner, ScannerBuild},
    scanner_directories,
};

/// A language that [`build_engine_language`] wrote.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct EngineLanguage {
    /// The Rust module with the language. Include it in the crate that depends
    /// on `adze-engine`, and call its function `language`.
    pub path: PathBuf,
    /// The tables that the module holds.
    pub tables: LanguageTables,
    /// The files of the grammar. A build script should print
    /// `cargo::rerun-if-changed` for each of them.
    pub files: Vec<PathBuf>,
    /// Remarks about parts of the grammar that have no effect.
    pub warnings: Vec<String>,
}

/// Write the language of a `grammar.js` or `grammar.json` file as Rust source.
///
/// The tables are the ones that `tree-sitter generate` writes as C, so the
/// engine builds the same trees with them as Tree-sitter. `directory` receives
/// the file `engine_<name>.rs`. In a build script, a C scanner that lies beside
/// the grammar or in its `src` directory is compiled and linked. A file named
/// `tree-sitter.json` in a directory above the grammar gives its version.
///
/// # Errors
///
/// Returns an error if a file cannot be read or written, if the grammar is not
/// valid or has a conflict that it does not declare, or if the C scanner does
/// not compile.
pub fn build_engine_language(
    grammar: &Path,
    directory: &Path,
    options: &RustOptions,
) -> Result<EngineLanguage> {
    build(grammar, directory, options)
        .with_context(|| format!("building the engine language from {}", grammar.display()))
}

fn build(grammar: &Path, directory: &Path, options: &RustOptions) -> Result<EngineLanguage> {
    let (document, mut files) = if grammar.extension().is_some_and(|name| name == "json") {
        let text = std::fs::read_to_string(grammar).context("reading the grammar")?;
        (text, vec![grammar.to_path_buf()])
    } else {
        let evaluated = crate::grammar_js::evaluate_grammar_js_file(grammar)?;
        (evaluated.document.to_string(), evaluated.files)
    };
    let version = grammar_version(grammar)?;
    let generated = generate(&document, version.as_ref().map(|(_, version)| *version))?;
    files.extend(version.map(|(file, _)| file));
    let tables = generated.tables;

    std::fs::create_dir_all(directory)
        .with_context(|| format!("creating {}", directory.display()))?;
    let path = directory.join(format!("engine_{}.rs", tables.name));
    std::fs::write(&path, tables.to_rust(options))
        .with_context(|| format!("writing {}", path.display()))?;
    if tables.external_token_count > 0
        && options.scanner_module.is_none()
        && let Some(scanner) = CScanner::find(
            &scanner_directories(grammar),
            &tables.name,
            ScannerBuild::Scanner,
        )?
    {
        scanner.compile(directory)?;
    }
    Ok(EngineLanguage {
        path,
        tables,
        files,
        warnings: generated.warnings.iter().map(ToString::to_string).collect(),
    })
}

/// Major, minor and patch.
type Version = (u8, u8, u8);

/// The version in the nearest `tree-sitter.json`, with the path of that file.
fn grammar_version(grammar: &Path) -> Result<Option<(PathBuf, Version)>> {
    let grammar = std::path::absolute(grammar)?;
    let Some(file) = grammar
        .ancestors()
        .skip(1)
        .map(|directory| directory.join("tree-sitter.json"))
        .find(|file| file.is_file())
    else {
        return Ok(None);
    };
    let text =
        std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    let version = serde_json::from_str(&text)
        .ok()
        .and_then(|config: serde_json::Value| {
            parse_version(config.pointer("/metadata/version")?.as_str()?)
        })
        .with_context(|| format!("{} has no valid metadata.version", file.display()))?;
    Ok(Some((file, version)))
}

/// Read `major.minor.patch`. Tree-sitter's metadata has no place for the rest.
fn parse_version(text: &str) -> Option<Version> {
    let mut numbers = text
        .split(['-', '+'])
        .next()?
        .split('.')
        .map(|number| number.parse().ok());
    let version = (numbers.next()??, numbers.next()??, numbers.next()??);
    numbers.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAMMAR: &str = "module.exports = grammar({
  name: 'sums',
  extras: $ => [/\\s/],
  word: $ => $.name,
  rules: {
    source: $ => repeat($.sum),
    sum: $ => prec.left(seq(field('left', $._value), '+', field('right', $._value))),
    _value: $ => choice($.sum, $.name, 'let'),
    name: $ => /[a-z]+/,
  },
});
";

    #[test]
    fn grammar_js_and_its_json_give_the_same_language() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let script = directory.path().join("grammar.js");
        std::fs::write(&script, GRAMMAR)?;
        std::fs::write(
            directory.path().join("tree-sitter.json"),
            r#"{"metadata": {"version": "1.2.3-beta.1"}}"#,
        )?;
        let json = directory.path().join("grammar.json");
        let evaluated = crate::grammar_js::evaluate_grammar_js_file(&script)?;
        std::fs::write(&json, evaluated.document.to_string())?;

        let options = RustOptions::default();
        let first = build_engine_language(&script, &directory.path().join("a"), &options)?;
        let second = build_engine_language(&json, &directory.path().join("b"), &options)?;
        assert_eq!(first.path, directory.path().join("a/engine_sums.rs"));
        assert_eq!(
            std::fs::read_to_string(&first.path)?,
            std::fs::read_to_string(&second.path)?
        );
        // Cargo must also rebuild when only the version changes.
        assert!(
            first
                .files
                .contains(&directory.path().join("tree-sitter.json"))
        );
        assert!(first.tables.keyword_lexer.is_some());
        Ok(())
    }

    #[test]
    fn an_undeclared_conflict_is_an_error() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let script = directory.path().join("grammar.js");
        std::fs::write(&script, GRAMMAR.replace("prec.left", ""))?;
        let error = build_engine_language(&script, directory.path(), &RustOptions::default())
            .expect_err("`a + b + c` has two readings");
        let text = format!("{error:#}");
        assert!(text.contains("Unresolved conflict"), "{text}");
        assert!(!directory.path().join("engine_sums.rs").exists());
        Ok(())
    }

    #[test]
    fn versions_have_three_numbers() {
        assert_eq!(parse_version("0.25.1"), Some((0, 25, 1)));
        assert_eq!(parse_version("1.2.3-rc.1+build"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("1.300.0"), None);
    }
}
