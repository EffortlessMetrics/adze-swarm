//! Pure-Rust parser builder integration for build scripts.

use std::path::Path;

use crate::pure_rust_builder::ScannerBuild;
use anyhow::Context;

pub(super) fn build_required_or_panic(root_file: &Path) {
    if let Err(error) = build_required(root_file) {
        // build_required already printed the cause. Name only the stage here.
        panic!("{error}. The cause is printed above.");
    }
}

pub(super) fn build_required(root_file: &Path) -> anyhow::Result<()> {
    // The installed starter and the configuration DSL use this first
    // diagnostic to identify the offending field in the authored source.
    run_pure_rust_builder(root_file, ScannerBuild::Scanner)
        .inspect_err(|error| {
            eprintln!("Failed to build pure-Rust parser: {error}");
            // The CLI uses these lines to select the deepest grammar
            // diagnostic instead of Cargo's build-script summary.
            for cause in error.chain().skip(1) {
                eprintln!("  Caused by: {cause}");
            }
            if let Some(excerpt) = crate::source_excerpt::build_error_excerpt(error, root_file) {
                eprintln!("{excerpt}");
            }
        })
        .with_context(|| {
            format!(
                "adze: failed to generate pure-Rust parsers from {}",
                root_file.display()
            )
        })
}

/// Cargo keeps OUT_DIR across builds. A C-only caller may proceed, but a
/// dependency can enable Rust expansion even when the local feature is off.
/// In that case include! must fail instead of reading the previous parser.
/// Leave other grammars, authored scanners and unrelated output alone.
#[cfg(any(feature = "build_parsers", test))]
pub(super) fn invalidate_stale_module(
    out_dir: &str,
    grammar: &str,
    reason: &str,
) -> anyhow::Result<()> {
    use crate::pure_rust_builder::{parser_file_name, parser_header};
    use std::io::{Read, Write};

    let out_dir = Path::new(out_dir);
    let dir = out_dir.join(format!("grammar_{grammar}"));
    let path = dir.join(parser_file_name(grammar));
    anyhow::ensure!(
        dir.parent() == Some(out_dir) && path.parent() == Some(dir.as_path()),
        "invalid Rust parser output name for {grammar}"
    );
    // A fresh C-only build has no module to invalidate. Never follow a
    // redirected output path or overwrite a file from a different writer.
    for candidate in [&dir, &path] {
        match std::fs::symlink_metadata(candidate) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
            Ok(metadata) => anyhow::ensure!(
                if candidate == &dir {
                    metadata.is_dir()
                } else {
                    metadata.is_file()
                },
                "unexpected output type at {}",
                candidate.display()
            ),
        }
    }
    let header = parser_header(grammar);
    let mut prefix = vec![0; header.len()];
    std::fs::File::open(&path)?.read_exact(&mut prefix)?;
    anyhow::ensure!(
        prefix == header.as_bytes(),
        "unrecognized file at {}",
        path.display()
    );
    let message = format!("adze: Rust parser for {grammar} is unavailable: {reason}");
    let mut replacement = tempfile::NamedTempFile::new_in(&dir)?;
    writeln!(replacement, "{header}compile_error!({message:?});")?;
    replacement
        .persist(&path)
        .map_err(|error| error.error)
        .with_context(|| format!("replacing stale parser {}", path.display()))?;
    Ok(())
}

pub(super) fn run_pure_rust_builder(root_file: &Path, scanner: ScannerBuild) -> anyhow::Result<()> {
    use crate::pure_rust_builder::{
        BuildOptions, BuildWarning, build_parser_for_crate_with_inputs,
    };
    let options = BuildOptions::default();
    // These are read by BuildParserOptions, BuildOptions, logging, or the
    // legacy backend. Cargo itself owns OUT_DIR, target, package and feature
    // identity; cc emits its own compiler-environment dependencies.
    for variable in [
        "ADZE_USE_PURE_RUST",
        "ADZE_EMIT_ARTIFACTS",
        "ADZE_DEBUG_FILE",
        "RUST_LOG",
        "ADZE_REQUIRE_TS_CLI",
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    let watch = |inputs: &crate::GrammarInputs| {
        if let Err(error) = emit_input_watches(inputs, Path::new(&options.out_dir)) {
            // Optional generation may still fall through to C. Never admit an
            // untracked success if a discovered path cannot be represented.
            emit_revalidation_watch(Path::new(&options.out_dir))?;
            return Err(error);
        }
        Ok(())
    };
    let results = build_parser_for_crate_with_inputs(
        root_file,
        options.clone(),
        scanner,
        watch,
        |warning| {
            let text = match warning {
                BuildWarning::Grouping(text) => text,
                // GLR follows every reading, so these conflicts reject nothing.
                BuildWarning::Conflict(_) if uses_glr() => return,
                BuildWarning::Conflict(text) | BuildWarning::Shadowed(text) => text,
            };
            println!("cargo:warning={}", text.replace(['\r', '\n'], " "));
        },
    )?;
    if std::env::var("RUST_LOG").is_ok_and(|log| log.contains("debug")) {
        for result in results {
            println!("Built pure-Rust parser for {}", result.grammar_name);
        }
    }
    Ok(())
}

/// Whether the crate being built asks for the GLR engine itself.
pub(crate) fn uses_glr() -> bool {
    let Some(directory) = std::env::var_os("CARGO_MANIFEST_DIR") else {
        return false;
    };
    // Cargo reruns the build script by itself when a feature changes.
    super::glr_feature::enabled(Path::new(&directory), |name| std::env::var(name).ok())
}

/// Source-directory watches observe the existing resolver's candidate topology
/// without implementing a second Rust module resolver. Output-overlapping source
/// layouts retain conservative regeneration instead of a false freshness claim.
fn emit_input_watches(inputs: &crate::GrammarInputs, out_dir: &Path) -> anyhow::Result<()> {
    let output = std::fs::canonicalize(out_dir)?;
    let mut overlap = inputs.incomplete;
    for directory in &inputs.directories {
        let directory = std::fs::canonicalize(directory)?;
        if output.starts_with(&directory) {
            overlap = true;
        } else {
            emit_file_watch(&directory)?;
        }
    }
    for file in &inputs.files {
        emit_file_watch(file)?;
    }
    if overlap {
        emit_revalidation_watch(&output)?;
        println!(
            "cargo:warning=adze source tracking is incomplete or overlaps output; retaining conservative regeneration for this layout"
        );
    }
    Ok(())
}

fn emit_revalidation_watch(output: &Path) -> anyhow::Result<()> {
    // Do not recursively watch Cargo's target tree. An owned removed path
    // forces fresh validation when tracking cannot support a no-change claim.
    let trigger = tempfile::Builder::new()
        .prefix("adze-revalidate-")
        .tempfile_in(output)?;
    let trigger_path = trigger.path().to_path_buf();
    drop(trigger);
    emit_file_watch(&trigger_path)
}

fn emit_file_watch(path: &Path) -> anyhow::Result<()> {
    let path = path.to_str().ok_or_else(|| {
        anyhow::anyhow!(
            "cannot represent grammar input path in Cargo's UTF-8 build-script protocol: {path:?}"
        )
    })?;
    anyhow::ensure!(
        !path.contains(['\n', '\r']),
        "grammar input path contains a line break and cannot be tracked by Cargo: {path:?}"
    );
    println!("cargo:rerun-if-changed={path}");
    Ok(())
}

#[cfg(test)]
mod stale_output_tests {
    use super::invalidate_stale_module;
    use crate::pure_rust_builder::{parser_file_name, parser_header};
    use std::fs;

    #[test]
    fn only_previous_generated_modules_are_invalidated() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let out = root.path().to_str().expect("UTF-8 OUT_DIR");
        let grammar = "Mixed-case";
        let dir = root.path().join("grammar_Mixed-case");
        let path = dir.join(parser_file_name(grammar));
        let invalidate = |reason| invalidate_stale_module(out, grammar, reason);
        invalidate("fresh C build")?;
        assert!(!dir.exists());
        fs::create_dir(&dir)?;
        invalidate("no Rust output")?;
        assert!(!path.exists());

        let unrelated = parser_header("unrelated");
        fs::write(&path, &unrelated)?;
        assert!(invalidate("wrong owner").is_err());
        assert_eq!(fs::read_to_string(&path)?, unrelated);
        fs::write(&path, parser_header(grammar))?;
        invalidate("first failure")?;
        invalidate("new \"reason\"")?;
        assert_eq!(
            fs::read_to_string(path)?,
            format!(
                "{}compile_error!(\"adze: Rust parser for Mixed-case is unavailable: new \\\"reason\\\"\");\n",
                parser_header(grammar)
            )
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn redirected_outputs_are_left_untouched() -> anyhow::Result<()> {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir()?;
        let out = root.path().to_str().expect("UTF-8 OUT_DIR");
        let target = root.path().join("other");
        fs::create_dir(&target)?;
        let path = target.join("parser_g.rs");
        let header = parser_header("g");
        fs::write(&path, &header)?;
        symlink(&target, root.path().join("grammar_g"))?;
        assert!(invalidate_stale_module(out, "g", "redirect").is_err());
        assert_eq!(fs::read_to_string(path)?, header);
        Ok(())
    }
}
