//! Build-script parser generation orchestration.

#[cfg(feature = "build_parsers")]
mod artifacts;
#[cfg(feature = "build_parsers")]
mod c_backend;
#[cfg(not(feature = "build_parsers"))]
#[path = "no_c_backend.rs"]
mod c_backend;
mod glr_feature;
mod pure_rust;
#[cfg(feature = "build_parsers")]
mod scanner;
#[cfg(feature = "build_parsers")]
mod sysroot;

use std::path::Path;

use anyhow::{Context, Result};

#[cfg(feature = "build_parsers")]
use crate::pure_rust_builder::ScannerBuild;
#[cfg(not(feature = "build_parsers"))]
use c_backend::prepare_c;
#[cfg(feature = "build_parsers")]
use pure_rust::run_pure_rust_builder;
pub(crate) use pure_rust::uses_glr;
#[cfg(feature = "build_parsers")]
pub(crate) use sysroot::write_wasm_sysroot_if_needed;

/// Compatibility wrapper for build scripts that return `()`.
///
/// # Panics
///
/// Panics when parser generation fails. Use [`try_build_parsers`] to
/// propagate build errors to Cargo or inspect the underlying cause.
pub fn build_parsers(root_file: &Path) {
    let options = BuildParserOptions::for_root(root_file).unwrap();
    if options.use_pure_rust {
        return pure_rust::build_required_or_panic(root_file);
    }
    // Keep the reviewed legacy C expansion boundary separate from
    // required Rust generation and compiler or artifact failures.
    prepare_c(root_file)
        .map(|build| c_backend::compile_or_panic(root_file, build, &options))
        .unwrap_or_else(|error| panic!("{error:#}"));
}

/// Generate parsers for the annotated grammars in a crate from `build.rs`.
///
/// With the local `pure-rust` feature or `ADZE_USE_PURE_RUST` set, Rust
/// generation is required and C is never attempted. Otherwise the C parser
/// is required. If the optional Rust pass fails, Cargo gets a warning with
/// the cause. After successful C generation, stale Rust modules for the
/// same grammars are replaced with a compile error. A consumer enabling
/// Rust through a dependency cannot silently use an earlier parser.
///
/// # Errors
///
/// Returns a contextual error for missing Cargo output configuration,
/// expansion, required generation, artifact writes or C compilation. A
/// failure can leave outputs from earlier stages or grammars in `OUT_DIR`.
///
/// With only the `pure_rust_parsers` feature the C backend is not compiled in.
/// A build that would need it returns an error naming the missing feature.
///
/// ```no_run
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     adze_tool::try_build_parsers(std::path::Path::new("src/lib.rs"))?;
///     Ok(())
/// }
/// ```
pub fn try_build_parsers(root_file: &Path) -> Result<()> {
    let options = BuildParserOptions::for_root(root_file)?;
    if options.use_pure_rust {
        return pure_rust::build_required(root_file);
    }
    prepare_c(root_file).and_then(|build| c_backend::compile_all(root_file, build, &options))
}

#[cfg(feature = "build_parsers")]
struct CBuild {
    grammars: Vec<serde_json::Value>,
    rust_failure: Option<String>,
}

#[cfg(feature = "build_parsers")]
fn prepare_c(root_file: &Path) -> Result<CBuild> {
    // Build pure-Rust parser modules opportunistically even on the C-codegen path.
    //
    // Why: downstream crates can enable `adze/pure-rust` without having a
    // corresponding local Cargo feature. In that case `CARGO_FEATURE_PURE_RUST`
    // is not set for the build script, but the proc-macro still expands to an
    // `include!(.../parser_<grammar>.rs)` path. Generating the Rust parser here
    // avoids that mismatch and keeps C codegen behavior unchanged.
    // Cargo directives occupy one line even for multiline source errors.
    let mut excerpt = None;
    let rust_failure = run_pure_rust_builder(root_file, ScannerBuild::LogOnly)
        .err()
        .map(|error| {
            excerpt = crate::source_excerpt::build_error_excerpt(&error, root_file);
            format!("{error:#}").replace(['\r', '\n'], " ")
        });
    if let Some(error) = &rust_failure {
        println!("cargo:warning=Failed to build optional pure-Rust parser modules: {error}");
    }

    c_backend::ensure_tree_sitter_cli_if_required();

    let grammars = c_backend::grammars(root_file).with_context(|| {
        format!(
            "adze: failed to generate grammars from {}",
            root_file.display()
        )
    })?;
    // Expansion failures already printed their line. This one only reached the
    // warning above, so Cargo shows its line there too.
    for line in excerpt.iter().flat_map(|excerpt| excerpt.lines()) {
        println!("cargo:warning={line}");
    }
    Ok(CBuild {
        grammars,
        rust_failure,
    })
}

pub(crate) struct BuildParserOptions {
    out_dir: String,
    #[cfg(feature = "build_parsers")]
    emit_artifacts: bool,
    use_pure_rust: bool,
}

impl BuildParserOptions {
    fn for_root(root_file: &Path) -> Result<Self> {
        let options = Self::from_env().with_context(|| {
            format!("adze: configuring parser build for {}", root_file.display())
        })?;
        options.write_debug_file(root_file);
        Ok(options)
    }

    fn from_env() -> Result<Self> {
        Ok(Self {
            out_dir: std::env::var("OUT_DIR").context("Cargo must provide a UTF-8 OUT_DIR")?,
            #[cfg(feature = "build_parsers")]
            emit_artifacts: std::env::var("ADZE_EMIT_ARTIFACTS")
                .map(|s| s.parse().unwrap_or(false))
                .unwrap_or(false),
            use_pure_rust: std::env::var("CARGO_FEATURE_PURE_RUST").is_ok()
                || std::env::var("ADZE_USE_PURE_RUST").is_ok(),
        })
    }

    fn write_debug_file(&self, root_file: &Path) {
        use std::io::Write;
        if let Some(mut f) = crate::pure_rust_builder::open_builder_debug_file(&self.out_dir) {
            writeln!(f, "build_parsers called for: {}", root_file.display()).ok();
            writeln!(
                f,
                "CARGO_FEATURE_PURE_RUST={:?}",
                std::env::var("CARGO_FEATURE_PURE_RUST")
            )
            .ok();
            writeln!(
                f,
                "ADZE_USE_PURE_RUST={:?}",
                std::env::var("ADZE_USE_PURE_RUST")
            )
            .ok();
            writeln!(f, "use_pure_rust={}", self.use_pure_rust).ok();
        }
    }
}
