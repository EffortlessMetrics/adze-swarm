//! Preserve source files and replace one complete CLI output at a time.
use crate::grammar_source::Source;
use anyhow::{Context, Result, ensure};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

// Resolve directory aliases before replacing any parser. Follow the parent
// only: a link at the file itself must always be rejected by the writer.
pub(super) fn destination_key(path: &Path) -> Result<PathBuf> {
    let parent = path.parent().context("Missing parser directory")?;
    // A missing directory can be created. An unresolved directory link
    // might start pointing at an earlier grammar during this very build.
    let key = match parent.symlink_metadata() {
        Ok(_) => parent
            .canonicalize()
            .with_context(|| {
                format!(
                    "Cannot resolve parser directory {}. Check its link target.",
                    parent.display()
                )
            })?
            .join(path.file_name().context("Missing parser filename")?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => path.to_owned(),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Cannot inspect parser directory {}", parent.display()));
        }
    };
    // Grammar names differing only in case also collide on Windows when
    // a first build hasn't created either output directory yet.
    #[cfg(windows)]
    let key = PathBuf::from(key.to_string_lossy().to_lowercase());
    Ok(key)
}

pub(super) fn write(path: &Path, sources: &[Source], mut content: impl io::Read) -> Result<()> {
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
            for input in sources.iter().flat_map(Source::paths) {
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
    builder.prefix(".adze-output-");
    #[cfg(unix)]
    if previous.is_none() {
        use std::os::unix::fs::PermissionsExt;
        // Match regular file creation, subject to the caller's umask.
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut staged = builder.tempfile_in(parent)?;
    io::copy(&mut content, &mut staged)?;
    if let Some(permissions) = previous {
        staged.as_file().set_permissions(permissions)?;
        staged.persist(path)?;
    } else {
        staged.persist_noclobber(path)?;
    }
    Ok(())
}
