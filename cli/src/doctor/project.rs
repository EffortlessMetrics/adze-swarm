//! Check the direct edges of the selected package. Cargo is never asked
//! to resolve, populate a cache or repair an outdated lockfile.

use super::{Finding, MANIFEST_LIMIT, Status, passed, problem, read_text};
use semver::{Version, VersionReq};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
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
    Some(())
}

struct Locked {
    direct: usize,
    adze: String,
    adze_tool: String,
}

fn locked(dir: &Path, manifest: &Table, lockfile: &Path) -> Option<Locked> {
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
    (direct.len() == required.len()).then_some(())?;
    Some(Locked {
        direct: direct.len(),
        adze: direct.get("adze")?.version.clone(),
        adze_tool: direct.get("adze-tool")?.version.clone(),
    })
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
    let own = env!("CARGO_PKG_VERSION");
    match locked(dir, manifest, &lockfile) {
        Some(found) if found.adze == own && found.adze_tool == own => passed(format!(
            "Selected package and {} direct dependency versions match Cargo.lock, including adze and adze-tool {own}. Resolution and availability were not tested.",
            found.direct
        )),
        // Both versions parsed as semver, so they are safe to print.
        Some(found) => problem(
            Status::Unknown,
            format!(
                "Direct dependency versions match Cargo.lock, but the project uses adze {} and adze-tool {}. This doctor can only confirm {own} projects",
                found.adze, found.adze_tool
            ),
            format!(
                "To upgrade, point both adze and adze-tool at {own}, then rerun the same doctor command from the original directory. To stay on another version, keep both packages on that version and run the project's tests."
            ),
        ),
        None => problem(
            Status::Unknown,
            "Could not confirm the selected package, direct dependency versions and matching Adze runtime and build tool in Cargo.lock",
            "Check the workspace, adze and adze-tool requirements. Review the lockfile with Cargo, then rerun the same doctor command from the original directory.",
        ),
    }
}

// Cargo allows a few characters in addition to Unicode identifiers.
fn feature_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c == '_' || c.is_ascii_digit() || unicode_ident::is_xid_start(c))
        && chars.all(|c| matches!(c, '+' | '-' | '.') || unicode_ident::is_xid_continue(c))
}

#[derive(Default)]
struct Declarations<'a> {
    names: BTreeSet<&'a str>,
    forwarded: BTreeMap<&'a str, BTreeSet<&'a str>>,
}

// Cargo validates every local feature declaration, including unused aliases.
// Collect edges first so declaration order, chains and cycles need no recursion.
fn declarations(manifest: &Table) -> Option<Declarations<'_>> {
    let mut dependencies = BTreeSet::new();
    let mut optional = BTreeSet::new();
    for section in ["dependencies", "build-dependencies", "dev-dependencies"] {
        if let Some(table) = manifest.get(section) {
            for (name, entry) in table.as_table()? {
                dependencies.insert(name.as_str());
                if let Some(value) = entry.get("optional")
                    && value.as_bool()?
                {
                    optional.insert(name.as_str());
                }
            }
        }
    }

    let mut declared = Declarations::default();
    let mut aliases = Vec::new();
    let mut hidden = BTreeSet::new();
    if let Some(features) = manifest.get("features") {
        for (key, entries) in features.as_table()? {
            if !feature_name(key) {
                return None;
            }
            declared.names.insert(key.as_str());
            for entry in entries.as_array()? {
                let target = entry.as_str()?;
                if let Some(dep) = target.strip_prefix("dep:") {
                    if !optional.contains(dep) {
                        return None;
                    }
                    hidden.insert(dep);
                } else if let Some((prefix, feature)) = target.split_once('/') {
                    let dep = prefix.strip_suffix('?').unwrap_or(prefix);
                    if !dependencies.contains(dep)
                        || (dep != prefix && !optional.contains(dep))
                        || !feature_name(feature)
                    {
                        return None;
                    }
                    declared.forwarded.entry(dep).or_default().insert(feature);
                } else {
                    aliases.push(target);
                }
            }
        }
    }

    // dep:name anywhere suppresses the implicit feature, even when used
    // after a bare reference to name. Explicit features remain available.
    for &dep in optional.difference(&hidden) {
        if !declared.names.insert(dep) && !declared.forwarded.contains_key(dep) {
            // A same-name feature would leave the optional dependency unused.
            return None;
        }
    }
    aliases
        .iter()
        .all(|name| declared.names.contains(name))
        .then_some(declared)
}

// For path dependencies the directly requested features are observable.
// Other sources remain declaration-only checks, without Cargo resolution.
fn starter_features(
    dir: &Path,
    dependency: &Value,
    name: &str,
    selected: &Declarations<'_>,
) -> Option<()> {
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
    let requested = match table.get("features") {
        Some(value) => value
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()?,
        None => Vec::new(),
    };
    if requested
        .iter()
        .any(|f| !feature_name(f) || (name == "adze" && *f != "pure-rust"))
    {
        return None;
    }
    if let Some(path) = table.get("path") {
        let local = manifest_at(&dir.join(path.as_str()?))?;
        let declared = declarations(&local)?;
        let forwarded = selected.forwarded.get(name).into_iter().flatten().copied();
        for feature in requested.into_iter().chain(forwarded) {
            if !declared.names.contains(feature) {
                return None;
            }
        }
    }
    Some(())
}

fn forwards_default(manifest: &Table) -> Option<()> {
    let features = manifest.get("features")?.as_table()?;
    let forwards = |key: &str, value: &str| {
        let [target] = features.get(key)?.as_array()?.as_slice() else {
            return None;
        };
        (target.as_str()? == value).then_some(())
    };
    forwards("default", "pure-rust")?;
    forwards("pure-rust", "adze/pure-rust")
}

pub(super) fn features(dir: &Path, manifest: &Table) -> Finding {
    if forwards_default(manifest).is_none() {
        return problem(
            Status::Unknown,
            "The selected manifest does not establish the default pure-Rust starter profile",
            "Check default → pure-rust → adze/pure-rust in [features]. Verify other profiles with Cargo.",
        );
    }
    let Some(selected) = declarations(manifest) else {
        return problem(
            Status::Unknown,
            "Could not confirm the selected manifest's feature names and references",
            "Check [features] in Cargo.toml. Using dep:NAME hides the implicit NAME feature. To expose it again, define NAME = [\"dep:NAME\"].",
        );
    };
    for (section, name) in [
        ("dependencies", "adze"),
        ("build-dependencies", "adze-tool"),
    ] {
        let dependency = manifest.get(section).and_then(|table| table.get(name));
        if dependency
            .and_then(|dep| starter_features(dir, dep, name, &selected))
            .is_none()
        {
            return problem(
                Status::Unknown,
                format!("Could not confirm the starter features requested from {name}"),
                format!(
                    "Check {name} in [{section}] and [features]. For a local path, check its Cargo.toml for missing feature names and broken aliases."
                ),
            );
        }
    }
    passed(
        "Manifest declares default → pure-rust → adze/pure-rust. Effective Cargo features were not resolved.",
    )
}
