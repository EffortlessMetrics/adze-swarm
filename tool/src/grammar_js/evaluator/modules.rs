//! Find and read the files that a grammar requires.

use anyhow::{Context, Result, bail};
use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Bytes in one file. Published grammars stay below 200 KiB.
const MAX_FILE_BYTES: usize = 4 << 20;

/// Files that mark the root directory of a grammar package.
const MANIFESTS: &[&str] = &["package.json", "tree-sitter.json", "Cargo.toml"];

pub(super) fn canonical(path: &Path) -> Result<PathBuf> {
    std::fs::canonicalize(path).with_context(|| format!("cannot find {}", path.display()))
}

pub(super) fn read(path: &Path) -> Result<String> {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let limit = MAX_FILE_BYTES as u64 + 1;
        File::open(path)?.take(limit).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = read().with_context(|| format!("cannot read {}", path.display()))?;
    if bytes.len() > MAX_FILE_BYTES {
        bail!("{} is larger than {MAX_FILE_BYTES} bytes", path.display());
    }
    String::from_utf8(bytes).with_context(|| format!("{} is not UTF-8 text", path.display()))
}

/// Find the file that `require(specifier)` or `import` in the file `from` names.
///
/// Relative names may leave the package, as published dialects share a
/// `../common` directory. An absolute path or a URL would tie the grammar to
/// one computer, so those are refused.
pub(super) fn resolve(specifier: &str, from: &Path) -> Result<PathBuf> {
    let relative = matches!(specifier, "." | "..")
        || specifier.starts_with("./")
        || specifier.starts_with("../");
    let plain = |component| matches!(component, Component::Normal(_));
    // `components` skips an inner `.`, which a bare name must not have either.
    let bare = Path::new(specifier).components().all(plain)
        && !specifier.split('/').any(|part| part == ".");
    if specifier.is_empty() || specifier.contains(['\\', ':', '\0']) || !(relative || bare) {
        bail!(
            "unsupported module specifier `{}`",
            specifier.escape_debug()
        );
    }

    let directory = from.parent().context("a module needs a directory")?;
    let mut places = Vec::new();
    if relative {
        places.push(directory.join(specifier).components().collect());
    } else {
        for ancestor in directory.ancestors() {
            if ancestor.file_name() != Some(OsStr::new("node_modules")) {
                places.push(ancestor.join("node_modules").join(specifier));
            }
        }
        // Without npm, a base grammar is commonly unpacked beside its dialect.
        let manifest = |root: &&Path| MANIFESTS.iter().any(|name| root.join(name).is_file());
        let root = directory.ancestors().find(manifest).unwrap_or(directory);
        places.extend(root.parent().map(|parent| parent.join(specifier)));
    }

    for place in &places {
        let mut with_extension = place.clone().into_os_string();
        with_extension.push(".js");
        for candidate in [place.clone(), with_extension.into(), place.join("index.js")] {
            if !candidate.is_file() {
                continue;
            }
            // A symbolic link counts as the file it leads to.
            let file = canonical(&candidate)?;
            if !file
                .extension()
                .is_some_and(|name| name == "js" || name == "mjs")
            {
                bail!(
                    "module `{specifier}` is {}, but only `.js` and `.mjs` files are supported",
                    file.display()
                );
            }
            return Ok(file);
        }
    }
    let places: Vec<_> = places.iter().map(|p| p.display().to_string()).collect();
    bail!(
        "cannot find module `{specifier}`. Tried each of these paths, also with `.js` and `/index.js`: {}",
        places.join(", ")
    )
}
