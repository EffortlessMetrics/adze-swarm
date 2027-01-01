//! Tree-sitter C scanners for generated Rust parsers.

use anyhow::{Context, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// What a build still has to compile for a grammar's C scanner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScannerBuild {
    /// The scanner and the function behind `TSLexer::log`.
    Scanner,
    /// Only the log function. The C parser's library has the scanner.
    #[cfg_attr(not(feature = "build_parsers"), allow(dead_code))]
    LogOnly,
}

#[derive(Debug)]
pub(super) struct CScanner {
    path: PathBuf,
    /// The scanner and the files beside it that it includes.
    sources: Vec<PathBuf>,
    /// A sentence about an included file that is not there, or nothing.
    missing: String,
    grammar: String,
    build: ScannerBuild,
}

impl CScanner {
    /// Find the scanner source for `grammar` in the first directory that has
    /// one, with the file names that the Tree-sitter backends accept.
    ///
    /// Crates can hold several grammars. A file belongs to this grammar only
    /// if it, or a file it includes, names the grammar's scanner functions.
    pub(super) fn find(
        directories: &[PathBuf],
        grammar: &str,
        build: ScannerBuild,
    ) -> Result<Option<Self>> {
        let prefix = format!("tree_sitter_{grammar}_external_scanner_");
        for directory in directories {
            for directory in [directory.clone(), directory.join("scanner")] {
                for name in ["scanner.c", "scanner.cc", "scanner.cpp"] {
                    let path = directory.join(name);
                    if !path.is_file() {
                        continue;
                    }
                    let Sources {
                        files: sources,
                        missing,
                        named,
                    } = Sources::read(&path, &prefix)?;
                    let watched = missing
                        .as_ref()
                        .map(|(included, file)| file.with_file_name(included));
                    let missing = missing.as_ref().map(missing_note).unwrap_or_default();
                    if named {
                        let grammar = grammar.to_owned();
                        return Ok(Some(Self {
                            path,
                            sources,
                            missing,
                            grammar,
                            build,
                        }));
                    }
                    if in_build_script() {
                        // The scanner can be in the file that is not there yet.
                        for path in sources.iter().chain(&watched) {
                            println!("cargo:rerun-if-changed={}", path.display());
                        }
                        println!(
                            "cargo:warning={} does not define {prefix}scan, so grammar {grammar} does not use it{missing}",
                            path.display()
                        );
                    }
                }
            }
        }
        Ok(None)
    }

    /// Compile and link the scanner into the crate being built. Outside a
    /// build script the caller only wants the source.
    pub(super) fn compile(&self, directory: &Path) -> Result<()> {
        if !in_build_script() {
            return Ok(());
        }
        for source in &self.sources {
            println!("cargo:rerun-if-changed={}", source.display());
        }
        self.link(directory).with_context(|| {
            format!(
                "compiling the external scanner {}{}",
                self.path.display(),
                self.missing
            )
        })
    }

    #[cfg(not(feature = "build_parsers"))]
    fn link(&self, _directory: &Path) -> Result<()> {
        let _ = (&self.grammar, self.build);
        anyhow::bail!("C scanners need the adze-tool `build_parsers` feature")
    }

    #[cfg(feature = "build_parsers")]
    fn link(&self, directory: &Path) -> Result<()> {
        let support = directory.join("scanner_support");
        let headers = support.join("tree_sitter");
        std::fs::create_dir_all(&headers)?;
        // Upstream grammars ship these beside the scanner, whose own
        // directory comes first for a quoted include.
        for (name, text) in [
            ("parser.h", tree_sitter::PARSER_HEADER),
            ("alloc.h", tree_sitter_generate::ALLOC_HEADER),
            ("array.h", tree_sitter_generate::ARRAY_HEADER),
        ] {
            std::fs::write(headers.join(name), text)?;
        }
        let log = support.join("log.c");
        std::fs::write(
            &log,
            format!(
                "#ifdef __cplusplus\nextern \"C\"\n#endif\nvoid {}(const void *lexer, const char *message, ...) {{\n  (void)lexer;\n  (void)message;\n}}\n",
                adze_tablegen::c_scanner_log_symbol(&self.grammar)
            ),
        )?;
        let sysroot = crate::build_parsers::write_wasm_sysroot_if_needed(&support)?;
        let mut build = cc::Build::new();
        build
            .warnings(false)
            .include(&support)
            .include(sysroot)
            .file(log);
        if self
            .path
            .extension()
            .is_some_and(|extension| extension == "c")
        {
            build.std("c11");
        } else {
            build.cpp(true);
        }
        if self.build == ScannerBuild::Scanner {
            build.file(&self.path);
        }
        build.try_compile(&format!("adze_{}_scanner", self.grammar))?;
        Ok(())
    }
}

/// The headers that the build writes for every scanner.
const SUPPLIED: &[&str] = &[
    "tree_sitter/parser.h",
    "tree_sitter/alloc.h",
    "tree_sitter/array.h",
];

/// What the text of a scanner tells before a compiler reads it.
struct Sources {
    /// The scanner and the files that its quoted includes reach.
    files: Vec<PathBuf>,
    /// The first quoted include without a file, and the file it is in.
    missing: Option<(String, PathBuf)>,
    /// Whether any of the files contains the name that was asked for.
    named: bool,
}

impl Sources {
    /// Conditional includes count too: watching a file that the compiler skips
    /// costs one rebuild, and missing one leaves a stale scanner.
    fn read(scanner: &Path, name: &str) -> Result<Self> {
        let mut found = Self {
            files: vec![scanner.to_path_buf()],
            missing: None,
            named: false,
        };
        let mut seen = HashSet::from([std::fs::canonicalize(scanner)?]);
        let mut next = 0;
        while let Some(file) = found.files.get(next).cloned() {
            next += 1;
            let source =
                std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
            let source = String::from_utf8_lossy(&source);
            found.named |= source.contains(name);
            for included in source.lines().filter_map(quoted_include) {
                let path = file.with_file_name(included);
                if path.is_file() {
                    if seen.insert(std::fs::canonicalize(&path)?) {
                        found.files.push(path);
                    }
                } else if !SUPPLIED.contains(&included) && found.missing.is_none() {
                    // The support headers are not beside the scanner in every
                    // crate, so the build supplies them.
                    found.missing = Some((included.to_owned(), file.clone()));
                }
            }
        }
        Ok(found)
    }
}

fn missing_note((included, file): &(String, PathBuf)) -> String {
    format!(
        ". {} includes \"{included}\", but that file is missing. Keep the grammar's files in the same folders as in its repository",
        file.display()
    )
}

fn quoted_include(line: &str) -> Option<&str> {
    let directive = line.trim_start().strip_prefix('#')?.trim_start();
    let path = directive.strip_prefix("include")?.trim_start();
    Some(path.strip_prefix('"')?.split_once('"')?.0)
}

/// Cargo sets `TARGET` for build scripts but not for tests or tools.
pub(super) fn in_build_script() -> bool {
    std::env::var_os("OUT_DIR").is_some() && std::env::var_os("TARGET").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_functions_can_be_in_an_included_file() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("src");
        let common = directory.path().join("common");
        std::fs::create_dir_all(&source)?;
        std::fs::create_dir_all(&common)?;
        std::fs::write(
            source.join("scanner.c"),
            "#include \"tree_sitter/parser.h\"\n# include \"../common/scanner.h\"\n",
        )?;
        // The second header includes the first one again.
        std::fs::write(
            common.join("scanner.h"),
            "#include \"config.h\"\nbool tree_sitter_demo_external_scanner_scan(void);\n",
        )?;
        std::fs::write(common.join("config.h"), "#include \"scanner.h\"\n")?;

        let directories = [source.clone()];
        let found = CScanner::find(&directories, "demo", ScannerBuild::Scanner)?
            .context("the scanner is in an included file")?;
        // Cargo must watch every file that can change the scanner.
        assert_eq!(
            found.sources,
            [
                source.join("scanner.c"),
                source.join("../common/scanner.h"),
                source.join("../common/config.h"),
            ]
        );
        assert!(CScanner::find(&directories, "other", ScannerBuild::Scanner)?.is_none());
        assert_eq!(found.missing, "");
        Ok(())
    }

    #[test]
    fn a_missing_include_is_named() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let scanner = directory.path().join("scanner.c");
        std::fs::write(
            &scanner,
            "#include \"tree_sitter/parser.h\"\n#include \"../../common/scanner.h\"\nbool tree_sitter_demo_external_scanner_scan(void);\n",
        )?;
        let directories = [directory.path().to_path_buf()];
        let found = CScanner::find(&directories, "demo", ScannerBuild::Scanner)?
            .context("the scanner is there")?;
        let expected = format!(
            "{} includes \"../../common/scanner.h\", but that file is missing",
            scanner.display()
        );
        assert!(found.missing.contains(&expected), "{}", found.missing);
        Ok(())
    }
}
