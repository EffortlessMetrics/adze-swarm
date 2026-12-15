//! Check the direct edges of the selected package. Cargo is never asked
//! to resolve, populate a cache or repair an outdated lockfile.

use super::{Finding, MANIFEST_LIMIT, Status, passed, problem, read_text};
use semver::{Version, VersionReq};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use toml::{Table, Value};

#[derive(Deserialize)]
struct Lock {
    version: u32,
    package: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    replace: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

fn manifest_at(dir: &Path) -> Option<Table> {
    toml::from_str(&read_text(&dir.join("Cargo.toml"), MANIFEST_LIMIT)?).ok()
}

// Accept only an unambiguous package or explicit workspace membership.
// A stray member Cargo.lock must not override the workspace lock.
fn lock_dir(dir: &Path, manifest: &Table) -> Option<PathBuf> {
    let package = manifest.get("package")?.as_table()?;
    if package.contains_key("workspace") {
        return None;
    }
    if let Some(workspace) = manifest.get("workspace") {
        workspace.as_table()?;
        return Some(dir.to_owned());
    }
    for parent in dir.ancestors().skip(1) {
        if !parent.join("Cargo.toml").try_exists().ok()? {
            continue;
        }
        let candidate = manifest_at(parent)?;
        if let Some(workspace) = candidate.get("workspace") {
            let workspace = workspace.as_table()?;
            // No glob or exclusion inference. Unsupported layouts are unknown.
            if workspace.contains_key("exclude") {
                return None;
            }
            let members = workspace.get("members")?.as_array()?;
            let relative = dir.strip_prefix(parent).ok()?;
            return members
                .iter()
                .filter_map(Value::as_str)
                .map(Path::new)
                .any(|member| member.strip_prefix(".").unwrap_or(member) == relative)
                .then(|| parent.to_owned());
        }
    }
    Some(dir.to_owned())
}

impl Lock {
    fn validate(&self) -> Option<()> {
        if !matches!(self.version, 3 | 4) {
            return None;
        }
        let mut seen = BTreeSet::new();
        for p in &self.package {
            Version::parse(&p.version).ok()?;
            if p.name.is_empty()
                || p.name.contains(char::is_whitespace)
                || p.replace.is_some()
                || !seen.insert((&p.name, &p.version, &p.source))
            {
                return None;
            }
            match p.source.as_deref() {
                Some(source)
                    if source.starts_with("registry+") || source.starts_with("sparse+") =>
                {
                    // Require an absolute index location. A registry prefix and
                    // plausible checksum alone don't identify a lock source.
                    let (scheme, location) = source.split_once('+')?.1.split_once("://")?;
                    if scheme.is_empty()
                        || location.is_empty()
                        || (scheme != "file" && location.starts_with('/'))
                        || source.contains(char::is_whitespace)
                    {
                        return None;
                    }
                    let digest = p.checksum.as_deref()?;
                    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return None;
                    }
                }
                Some(source) if source.starts_with("git+") && source.contains('#') => {}
                None if p.checksum.is_none() => {}
                _ => return None,
            }
        }
        Some(())
    }

    fn resolve_direct(&self, edge: &str) -> Option<&Package> {
        // Cargo disambiguates a name with an optional version and source.
        // Cargo's serialized package IDs use one literal space. Folding
        // whitespace can turn a stale or malformed edge into a match.
        let mut parts = edge.split(' ');
        let name = parts.next()?;
        let version = parts.next();
        let source = parts.next();
        if parts.next().is_some() {
            return None;
        }
        let mut candidates = self.package.iter().filter(|p| {
            p.name == name
                && version.is_none_or(|v| v == p.version)
                && source.is_none_or(|s| p.source.as_ref().is_some_and(|v| s == format!("({v})")))
        });
        let package = candidates.next()?;
        candidates.next().is_none().then_some(package)
    }
}

fn check_direct(dir: &Path, dependency: &Value, package: &Package) -> Option<()> {
    let version = Version::parse(&package.version).ok()?;
    let table = dependency.as_table();
    if let Some(table) = table
        && ["workspace", "git", "package"]
            .iter()
            .any(|key| table.contains_key(*key))
    {
        return None;
    }
    let requirement = if let Some(table) = table {
        table.get("version")
    } else {
        Some(dependency)
    };
    if let Some(req) = requirement
        && !VersionReq::parse(req.as_str()?).ok()?.matches(&version)
    {
        return None;
    }
    if let Some(path) = table.and_then(|t| t.get("path")) {
        if package.source.is_some() {
            return None;
        }
        let declared = manifest_at(&dir.join(path.as_str()?))?;
        let target = declared.get("package")?.as_table()?;
        if target.get("name")?.as_str()? != package.name
            || target.get("version")?.as_str()? != package.version
        {
            return None;
        }
    } else {
        let source = package.source.as_deref()?;
        if requirement.is_none()
            || !(source.starts_with("registry+") || source.starts_with("sparse+"))
        {
            return None;
        }
    }
    if matches!(package.name.as_str(), "adze" | "adze-tool")
        && package.version != env!("CARGO_PKG_VERSION")
    {
        return None;
    }
    Some(())
}

fn locked(dir: &Path, manifest: &Table, lockfile: &Path) -> Option<usize> {
    let text = read_text(lockfile, 8 * 1024 * 1024)?;
    let lock: Lock = toml::from_str(&text).ok()?;
    lock.validate()?;
    let package = manifest.get("package")?.as_table()?;
    let name = package.get("name")?.as_str()?;
    let version = package.get("version")?.as_str()?;
    let selected = lock
        .package
        .iter()
        .find(|p| p.name == name && p.version == version && p.source.is_none())?;
    if manifest.contains_key("target")
        || !manifest
            .get("dependencies")?
            .as_table()?
            .contains_key("adze")
        || !manifest
            .get("build-dependencies")?
            .as_table()?
            .contains_key("adze-tool")
    {
        return None;
    }
    let mut direct = std::collections::BTreeMap::new();
    for edge in &selected.dependencies {
        let dep = lock.resolve_direct(edge)?;
        if direct.insert(dep.name.as_str(), dep).is_some() {
            return None;
        }
    }
    let mut required = BTreeSet::new();
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(dependencies) = manifest.get(section) {
            for (name, dependency) in dependencies.as_table()? {
                check_direct(dir, dependency, direct.get(name.as_str())?)?;
                required.insert(name.as_str());
            }
        }
    }
    (direct.len() == required.len()).then_some(direct.len())
}

pub(super) fn dependencies(dir: &Path, manifest: &Table) -> Finding {
    if !manifest.contains_key("package") && manifest.get("workspace").is_some_and(Value::is_table) {
        return problem(
            Status::Unknown,
            "Selected a workspace manifest with no package",
            "Pass a member directory or its Cargo.toml to 'adze doctor --path'.",
        );
    }
    let Some(root) = lock_dir(dir, manifest) else {
        return problem(
            Status::Unknown,
            "Could not determine which Cargo.lock belongs to the selected package",
            "Check the package and workspace membership. Doctor recognizes standalone packages and simple, literal workspace member paths.",
        );
    };
    let lockfile = root.join("Cargo.lock");
    // A dangling link, unreadable file or unsupported layout is not evidence
    // that the user should create a new lockfile.
    if lockfile
        .symlink_metadata()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return problem(
            Status::Unknown,
            if root == dir {
                "Cargo.lock is missing from the selected project"
            } else {
                "Cargo.lock is missing at the workspace root"
            },
            "Restore Cargo.lock if tracked. For a new project, run 'cargo generate-lockfile' in the selected package. Rerun the same doctor command from the original directory.",
        );
    }
    if let Some(count) = locked(dir, manifest, &lockfile) {
        passed(format!(
            "Selected package and {count} direct dependency versions match Cargo.lock, including adze and adze-tool {}. Resolution and availability were not tested.",
            env!("CARGO_PKG_VERSION")
        ))
    } else {
        problem(
            Status::Unknown,
            "Could not confirm the selected package, direct dependency versions and matching Adze runtime and build tool in Cargo.lock",
            "Check the workspace, adze and adze-tool requirements. Review the lockfile with Cargo, then rerun the same doctor command from the original directory.",
        )
    }
}

// Only check names declared at the selected manifest. Do not expand
// dependency features or read any registry packages.
fn declared_feature_target(manifest: &Table, features: &Table, target: &str) -> bool {
    if features.contains_key(target) {
        return true;
    }
    let (dependency, optional) = match target.split_once('/') {
        Some((name, feature)) if !feature.is_empty() && !feature.contains('/') => {
            (name.strip_suffix('?').unwrap_or(name), name.ends_with('?'))
        }
        Some(_) => return false,
        None => (target.strip_prefix("dep:").unwrap_or(target), true),
    };
    ["dependencies", "build-dependencies", "dev-dependencies"]
        .iter()
        .filter_map(|section| manifest.get(*section)?.get(dependency))
        .any(|dep| !optional || dep.get("optional").and_then(Value::as_bool) == Some(true))
}

// For path dependencies the directly requested features are observable.
// Other sources remain declaration-only checks, without Cargo resolution.
fn starter_features(dir: &Path, dependency: &Value, forwarded: Option<&str>) -> Option<()> {
    if dependency.is_str() {
        return Some(());
    }
    let table = dependency.as_table()?;
    if table.contains_key("package")
        || table.contains_key("workspace")
        || table
            .get("optional")
            .is_some_and(|v| v.as_bool() != Some(false))
        || table.get("default-features").is_some_and(|v| !v.is_bool())
    {
        return None;
    }
    let mut requested = match table.get("features") {
        Some(value) => value
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()?,
        None => Vec::new(),
    };
    if let Some(forwarded) = forwarded {
        if requested.iter().any(|name| *name != forwarded) {
            return None;
        }
        requested.push(forwarded);
    }
    if let Some(path) = table.get("path") {
        let declared = manifest_at(&dir.join(path.as_str()?))?;
        for name in requested {
            let features = declared.get("features")?.as_table()?;
            check_feature(&declared, features, features.get(name)?)?;
        }
    }
    Some(())
}

fn check_feature(manifest: &Table, features: &Table, definition: &Value) -> Option<()> {
    for entry in definition.as_array()? {
        if !declared_feature_target(manifest, features, entry.as_str()?) {
            return None;
        }
    }
    Some(())
}

fn forwards_default(dir: &Path, manifest: &Table) -> Option<()> {
    let features = manifest.get("features")?.as_table()?;
    for definition in features.values() {
        check_feature(manifest, features, definition)?;
    }
    let forwards = |key: &str, value: &str| {
        let targets = features.get(key)?.as_array()?;
        (targets.len() == 1 && targets[0].as_str()? == value).then_some(())
    };
    forwards("default", "pure-rust")?;
    forwards("pure-rust", "adze/pure-rust")?;
    starter_features(
        dir,
        manifest.get("dependencies")?.get("adze")?,
        Some("pure-rust"),
    )?;
    starter_features(
        dir,
        manifest.get("build-dependencies")?.get("adze-tool")?,
        None,
    )
}

pub(super) fn features(dir: &Path, manifest: &Table) -> Finding {
    if forwards_default(dir, manifest).is_some() {
        passed(
            "Manifest declares default → pure-rust → adze/pure-rust. Effective Cargo features were not resolved.",
        )
    } else {
        problem(
            Status::Unknown,
            "The selected manifest does not establish the default pure-Rust starter profile",
            "Check default → pure-rust → adze/pure-rust and the requested features in local adze and adze-tool manifests. Verify other profiles with Cargo.",
        )
    }
}
