//! Pure-Rust parser builder integration for build scripts.

use std::path::Path;

use anyhow::Context;

pub(super) fn build_required_or_panic(root_file: &Path) {
    if let Err(error) = build_required(root_file) {
        panic!("{error:#}");
    }
}

pub(super) fn build_required(root_file: &Path) -> anyhow::Result<()> {
    // The installed starter and the configuration DSL use this first
    // diagnostic to identify the offending field in the authored source.
    run_pure_rust_builder(root_file)
        .inspect_err(|error| {
            eprintln!("Failed to build pure-Rust parser: {error}");
            // The CLI uses these lines to select the deepest grammar
            // diagnostic instead of Cargo's build-script summary.
            for cause in error.chain().skip(1) {
                eprintln!("  Caused by: {cause}");
            }
        })
        .with_context(|| {
            format!(
                "adze: failed to generate pure-Rust parsers from {}",
                root_file.display()
            )
        })
}

pub(super) fn run_pure_rust_builder(root_file: &Path) -> anyhow::Result<()> {
    use crate::pure_rust_builder::{BuildOptions, build_parser_for_crate_with_inputs};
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
    let results = build_parser_for_crate_with_inputs(root_file, options.clone(), |inputs| {
        if let Err(error) = emit_input_watches(inputs, Path::new(&options.out_dir)) {
            // Optional generation may still fall through to C. Never admit an
            // untracked success if a discovered path cannot be represented.
            emit_revalidation_watch(Path::new(&options.out_dir))?;
            return Err(error);
        }
        Ok(())
    })?;
    if std::env::var("RUST_LOG").is_ok_and(|log| log.contains("debug")) {
        for result in results {
            println!("Built pure-Rust parser for {}", result.grammar_name);
        }
    }
    Ok(())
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
