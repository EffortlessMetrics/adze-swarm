//! Keep the timed Cargo image and comparison input distinct from new output.

use std::{fs, io::Write, path::Path, time::SystemTime};

use anyhow::{Context, Result, ensure};
use same_file::Handle;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{RunOptions, verify};

/// Hold an open handle without pre-reading the executable into the OS cache.
pub(super) struct Image<'a> {
    path: &'a Path,
    file: Handle,
    size: u64,
    modified: SystemTime,
}

impl<'a> Image<'a> {
    pub(super) fn open(path: &'a Path) -> Result<Self> {
        let file = Handle::from_file(fs::File::open(path)?)?;
        let metadata = file.as_file().metadata()?;
        Ok(Self {
            path,
            file,
            size: metadata.len(),
            modified: metadata.modified()?,
        })
    }

    pub(super) fn check(&self) -> Result<()> {
        let current = Handle::from_path(self.path).context("CLI image changed")?;
        let metadata = current.as_file().metadata()?;
        ensure!(
            self.file == current
                && metadata.len() == self.size
                && metadata.modified()? == self.modified,
            "CLI image changed during measurement"
        );
        Ok(())
    }

    pub(super) fn digest(mut self) -> Result<String> {
        let mut hash = Sha256::new();
        std::io::copy(self.file.as_file_mut(), &mut hash)?;
        self.check()?;
        Ok(format!("{:x}", hash.finalize()))
    }
}

fn distinct(reference: &Path, output: Option<&Path>) -> Result<()> {
    if let Some(path) = output
        && path.try_exists()?
    {
        ensure!(
            !same_file::is_same_file(reference, path)?,
            "--output and --compare refer to the same file"
        );
    }
    Ok(())
}

pub(super) struct Baseline<'a> {
    path: &'a Path,
    bytes: Vec<u8>,
    receipt: Value,
}

impl<'a> Baseline<'a> {
    pub(super) fn load(
        profile: super::Profile,
        opts: &'a RunOptions,
        fixtures: &verify::Fixtures,
    ) -> Result<Option<Self>> {
        let Some(path) = opts.compare.as_deref() else {
            return Ok(None);
        };
        distinct(path, opts.output.as_deref())?;
        let bytes =
            fs::read(path).with_context(|| format!("reading baseline {}", path.display()))?;
        let receipt = serde_json::from_slice(&bytes).context("baseline is not JSON")?;
        verify::receipt(profile, &receipt, fixtures).context("invalid comparison baseline")?;
        Ok(Some(Self {
            path,
            bytes,
            receipt,
        }))
    }

    pub(super) fn compare(&self, current: &Value, output: Option<&Path>) -> Result<()> {
        distinct(self.path, output)?;
        ensure!(
            fs::read(self.path)? == self.bytes,
            "baseline changed during measurement"
        );
        super::compare_receipts(self.path, &self.receipt, current);
        Ok(())
    }
}

/// Replace the destination entry in one operation. Never truncate through
/// a link that appeared after the last comparison identity check.
pub(super) fn write_receipt(path: &Path, text: &str) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(staged, "{text}")?;
    staged.persist(path)?;
    Ok(())
}
