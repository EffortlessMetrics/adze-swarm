//! Tree-sitter C scanners for generated Rust parsers.

use anyhow::{Context, Result};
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
    grammar: String,
    build: ScannerBuild,
}

impl CScanner {
    /// Find the scanner source for `grammar` in the first directory that has
    /// one, with the file names that the Tree-sitter backends accept.
    ///
    /// Crates can hold several grammars. A file belongs to this grammar only
    /// if it names the grammar's scanner functions.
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
                    let source = std::fs::read(&path)
                        .with_context(|| format!("reading {}", path.display()))?;
                    if String::from_utf8_lossy(&source).contains(&prefix) {
                        let grammar = grammar.to_owned();
                        return Ok(Some(Self {
                            path,
                            grammar,
                            build,
                        }));
                    }
                    if in_build_script() {
                        println!(
                            "cargo:warning={} does not define {prefix}scan, so grammar {grammar} does not use it",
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
        println!("cargo:rerun-if-changed={}", self.path.display());
        self.link(directory)
            .with_context(|| format!("compiling the external scanner {}", self.path.display()))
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

/// Cargo sets `TARGET` for build scripts but not for tests or tools.
fn in_build_script() -> bool {
    std::env::var_os("OUT_DIR").is_some() && std::env::var_os("TARGET").is_some()
}
