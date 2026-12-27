//! Stands in for the C backend when the `build_parsers` feature is off.
//! `prepare_c` always fails, so no later stage can run.

use super::BuildParserOptions;
use anyhow::{Result, bail};
use std::{convert::Infallible, path::Path};

pub(super) fn prepare_c(root_file: &Path) -> Result<Infallible> {
    bail!(
        "adze: the C parser for {} needs the adze-tool `build_parsers` feature. \
         Enable it, or set ADZE_USE_PURE_RUST=1 to generate a Rust parser",
        root_file.display()
    )
}

pub(super) fn compile_all(_: &Path, build: Infallible, _: &BuildParserOptions) -> Result<()> {
    match build {}
}

pub(super) fn compile_or_panic(_: &Path, build: Infallible, _: &BuildParserOptions) {
    match build {}
}
