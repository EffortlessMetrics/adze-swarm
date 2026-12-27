//! Checked classification of the `adze` public facade (#871, #1072).
//!
//! The profile snapshots record which items are public. This module checks
//! that every one of them has a reviewed class, a desired 0.10.0 disposition
//! and an owning issue in `policy/api-facade.toml`. It reads the checked-in
//! baselines, so it needs no nightly compiler.

use crate::api_snapshot::{Profile, Snapshot, baseline_path, parse_snapshot};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

/// Manifest schema understood by this checker.
pub const SCHEMA_VERSION: u32 = 1;

/// How an item is exposed today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Class {
    /// A published entry point that users are expected to name.
    Intended,
    /// Deliberately reachable experimentation with no compatibility promise.
    Experimental,
    /// Kept so existing source and C-shaped layouts keep working.
    Compat,
    /// Public only because generated code names it across the crate boundary.
    MacroOnly,
    /// Reachable with no user contract and no expected external caller.
    Accidental,
}

impl Class {
    /// Every class, in report order.
    pub const ALL: &'static [Class] = &[
        Class::Intended,
        Class::Experimental,
        Class::Compat,
        Class::MacroOnly,
        Class::Accidental,
    ];

    /// Spelling used in the manifest.
    pub fn name(self) -> &'static str {
        match self {
            Class::Intended => "intended",
            Class::Experimental => "experimental",
            Class::Compat => "compat",
            Class::MacroOnly => "macro-only",
            Class::Accidental => "accidental",
        }
    }
}

/// Where an item should stand at the 0.10.0 facade freeze.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Desired {
    /// Part of the documented facade.
    Intended,
    /// Reachable behind an explicit experimental feature or namespace.
    Experimental,
    /// A documented compatibility boundary.
    Compat,
    /// Hidden from documentation and named by generated code alone.
    MacroOnly,
    /// Private, or removed from the published crate.
    NotPublic,
}

impl Desired {
    /// Spelling used in the manifest.
    pub fn name(self) -> &'static str {
        match self {
            Desired::Intended => "intended",
            Desired::Experimental => "experimental",
            Desired::Compat => "compat",
            Desired::MacroOnly => "macro-only",
            Desired::NotPublic => "not-public",
        }
    }
}

/// One reviewed decision. It covers `path` and every item below it, unless
/// a longer rule covers that item.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    /// Canonical path as the snapshots spell it, such as `adze::document`.
    pub path: String,
    /// Restrict this rule to the listed profiles. Other profiles inherit
    /// the nearest applicable parent, if any.
    pub profiles: Option<Vec<Profile>>,
    /// Exact source spelling required for a re-export in each covered profile.
    pub reexport_target: Option<String>,
    /// Current exposure.
    pub class: Class,
    /// Disposition at the 0.10.0 freeze.
    pub desired: Desired,
    /// Owning GitHub issue, written `#123`.
    pub owner: String,
    /// Why the item has this class.
    #[serde(default)]
    pub note: String,
}

/// A reviewed case of an intended item that names a type outside the
/// intended facade in its signature.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureException {
    /// The intended item, or a path above it.
    pub item: String,
    /// The named definition path, or a path above it.
    pub names: String,
    /// Owning GitHub issue, written `#123`.
    pub owner: String,
    /// What has to change before the exception can go.
    pub note: String,
}

/// The parsed `policy/api-facade.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Must equal [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Crate whose snapshots the rules classify.
    pub krate: String,
    /// The rules, in any order.
    #[serde(default)]
    pub surface: Vec<Surface>,
    /// Intended signatures that still name a type outside the facade.
    #[serde(default)]
    pub signature_exception: Vec<SignatureException>,
}

/// Default manifest location.
pub fn manifest_path(root: &Path) -> PathBuf {
    root.join("policy/api-facade.toml")
}

/// Parse a manifest and reject entries that cannot be reviewed.
pub fn parse_manifest(text: &str) -> Result<Manifest> {
    let manifest: Manifest = toml::from_str(text).context("parsing API facade manifest")?;
    validate_manifest(manifest)
}

/// Reuse the facade's class transitions, ownership and path invariants for
/// the other release packages.
pub(crate) fn validate_manifest(manifest: Manifest) -> Result<Manifest> {
    if manifest.schema_version != SCHEMA_VERSION {
        bail!(
            "API facade manifest schema {} is not supported; expected {SCHEMA_VERSION}",
            manifest.schema_version
        );
    }
    if manifest.surface.is_empty() {
        bail!("API facade manifest has no surface entries");
    }
    let root_prefix = format!("{}::", manifest.krate);
    let mut seen = BTreeSet::new();
    for entry in &manifest.surface {
        let path = entry.path.as_str();
        if path != manifest.krate && !path.starts_with(&root_prefix) {
            bail!(
                "surface `{path}` is outside crate `{}`; write the canonical snapshot path",
                manifest.krate
            );
        }
        if path
            .split("::")
            .any(|segment| segment.is_empty() || segment.contains(char::is_whitespace))
        {
            bail!("surface `{path}` is not a `::`-separated path");
        }
        if !seen.insert(path) {
            bail!("surface `{path}` is classified more than once");
        }
        if let Some(target) = &entry.reexport_target
            && target
                .split("::")
                .any(|p| p.is_empty() || p.contains(char::is_whitespace))
        {
            bail!("surface `{path}` has an invalid re-export target");
        }
        if let Some(profiles) = &entry.profiles {
            if profiles.is_empty() {
                bail!("surface `{path}` has an empty profile list");
            }
            for (i, profile) in profiles.iter().enumerate() {
                if profiles[..i].contains(profile) {
                    bail!("surface `{path}` has duplicate profile {}", profile.name());
                }
            }
        }
        check_owner("surface", path, &entry.owner)?;
        let allowed: &[Desired] = match entry.class {
            Class::Intended => &[Desired::Intended],
            Class::Experimental => &[Desired::Intended, Desired::Experimental, Desired::NotPublic],
            Class::Compat => &[Desired::Compat, Desired::NotPublic],
            Class::MacroOnly => &[Desired::MacroOnly],
            // An accidental exposure has to go somewhere deliberate.
            Class::Accidental => &[
                Desired::Intended,
                Desired::Experimental,
                Desired::MacroOnly,
                Desired::NotPublic,
            ],
        };
        if !allowed.contains(&entry.desired) {
            bail!(
                "surface `{path}` is `{}` today but `{}` at the freeze; allowed: {}",
                entry.class.name(),
                entry.desired.name(),
                allowed
                    .iter()
                    .map(|d| d.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if entry.class != Class::Intended && entry.note.trim().is_empty() {
            bail!("surface `{path}` needs a note that explains its class");
        }
    }
    let mut seen = BTreeSet::new();
    for exception in &manifest.signature_exception {
        let label = format!("{} -> {}", exception.item, exception.names);
        for path in [&exception.item, &exception.names] {
            if !path.starts_with(&root_prefix) {
                bail!("signature exception `{label}` needs two paths below the crate root");
            }
        }
        if !seen.insert((exception.item.as_str(), exception.names.as_str())) {
            bail!("signature exception `{label}` is listed more than once");
        }
        check_owner("signature exception", &label, &exception.owner)?;
        if exception.note.trim().is_empty() {
            bail!("signature exception `{label}` needs a note");
        }
    }
    Ok(manifest)
}

fn check_owner(kind: &str, label: &str, owner: &str) -> Result<()> {
    let issue = owner.strip_prefix('#').unwrap_or("");
    if issue.is_empty() || !issue.bytes().all(|b| b.is_ascii_digit()) {
        bail!("{kind} `{label}` has owner `{owner}`; name the owning issue as `#123`");
    }
    Ok(())
}

/// True when `path` is `prefix` or lies below it.
fn covers(prefix: &str, path: &str) -> bool {
    path == prefix
        || (path.len() > prefix.len()
            && path.starts_with(prefix)
            && path[prefix.len()..].starts_with("::"))
}

/// Crate-local definition paths that a snapshot line names in its signature.
/// Re-export lines name a target and carry no signature.
///
/// Rustdoc has no canonical path for a hidden definition, so a snapshot keeps
/// the source spelling. `crate::` is resolved here. A bare name such as
/// `Arena` cannot be resolved and is returned as written.
pub fn signature_paths(krate: &str, line: &str) -> Vec<String> {
    let mut words = line.splitn(3, ' ');
    if words.next() == Some("reexport") {
        return Vec::new();
    }
    let Some(signature) = words.nth(1) else {
        return Vec::new();
    };
    let mut found = BTreeSet::new();
    for tail in signature.split("\"path\":\"").skip(1) {
        let named = tail.split('"').next().unwrap_or_default();
        if let Some(rest) = named.strip_prefix("crate::") {
            found.insert(format!("{krate}::{rest}"));
        } else if !named.contains("::") || covers(krate, named) {
            found.insert(named.to_owned());
        }
    }
    found.into_iter().collect()
}

/// Canonical path of a snapshot item line.
pub fn item_path(line: &str) -> Result<&str> {
    let mut words = line.split(' ');
    let _kind = words.next();
    match words.next() {
        Some(path) if !path.is_empty() => Ok(path),
        _ => bail!("snapshot line has no item path: {line:?}"),
    }
}

impl Manifest {
    /// The rule for `path`. The crate root rule covers only root lines, such
    /// as the root module and its glob re-exports. A new root item therefore
    /// needs its own entry.
    pub fn classify(&self, profile: Profile, path: &str) -> Option<&Surface> {
        self.surface
            .iter()
            .filter(|entry| {
                entry
                    .profiles
                    .as_ref()
                    .is_none_or(|set| set.contains(&profile))
            })
            .filter(|entry| {
                let rule = entry.path.as_str();
                path == rule || (rule != self.krate && covers(rule, path))
            })
            .max_by_key(|entry| entry.path.len())
    }
}

/// Result of classifying a set of snapshots.
#[derive(Debug, Default)]
pub struct Report {
    /// Item-line counts for each profile and class.
    pub counts: BTreeMap<String, BTreeMap<Class, usize>>,
    /// Shortest unclassified paths, with the profiles that expose them.
    pub unclassified: BTreeMap<String, BTreeSet<String>>,
    /// Rules that decide no item in any profile.
    pub unused: Vec<String>,
    /// Intended items that name a type outside the intended facade with no
    /// exception, as `item -> named path (class)`, with the profiles.
    pub leaks: BTreeMap<String, BTreeSet<String>>,
    /// Signature exceptions that excuse nothing in any profile.
    pub unused_exceptions: Vec<String>,
    /// Signature exceptions in use.
    pub exceptions_used: usize,
}

impl Report {
    /// True when every item has a rule and every rule decides an item.
    pub fn is_clean(&self) -> bool {
        self.unclassified.is_empty()
            && self.unused.is_empty()
            && self.leaks.is_empty()
            && self.unused_exceptions.is_empty()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (profile, counts) in &self.counts {
            let total: usize = counts.values().sum();
            write!(f, "api-facade: profile {profile}: {total} items")?;
            for class in Class::ALL {
                let n = counts.get(class).copied().unwrap_or(0);
                write!(f, ", {} {n}", class.name())?;
            }
            writeln!(f)?;
        }
        for (path, profiles) in &self.unclassified {
            writeln!(
                f,
                "api-facade: unclassified `{path}` (profiles: {})",
                profiles.iter().cloned().collect::<Vec<_>>().join(", ")
            )?;
        }
        for path in &self.unused {
            writeln!(f, "api-facade: rule `{path}` decides no public item")?;
        }
        for (leak, profiles) in &self.leaks {
            writeln!(
                f,
                "api-facade: intended `{leak}` (profiles: {})",
                profiles.iter().cloned().collect::<Vec<_>>().join(", ")
            )?;
        }
        for exception in &self.unused_exceptions {
            writeln!(
                f,
                "api-facade: signature exception `{exception}` excuses nothing"
            )?;
        }
        Ok(())
    }
}

/// A live rule in another profile cannot witness this profile's export.
/// Check the exact item rather than any method or field below its path.
fn check_profile_bindings(manifest: &Manifest, snapshot: &Snapshot) -> Result<()> {
    let profile = snapshot.profile;
    for entry in &manifest.surface {
        if entry
            .profiles
            .as_ref()
            .is_some_and(|profiles| !profiles.contains(&profile))
            || (entry.profiles.is_none() && entry.reexport_target.is_none())
        {
            continue;
        }
        let path = &entry.path;
        let mut exact = snapshot
            .items
            .iter()
            .filter(|line| line.split(' ').nth(1) == Some(path.as_str()));
        if let Some(target) = &entry.reexport_target {
            let expected = format!("reexport {path} -> {target}");
            if exact.next() != Some(&expected) || exact.next().is_some() {
                bail!(
                    "profile {} must expose exactly `{expected}` at this path",
                    profile.name()
                );
            }
        } else if exact.next().is_none() {
            bail!(
                "profile {} is missing the declared surface `{path}`",
                profile.name()
            );
        }
    }
    Ok(())
}

/// Classify every item line of `snapshots`.
pub fn classify_snapshots(manifest: &Manifest, snapshots: &[Snapshot]) -> Result<Report> {
    let mut report = Report::default();
    let mut used = BTreeSet::new();
    let mut used_exceptions = BTreeSet::new();
    for snapshot in snapshots {
        if snapshot.krate != manifest.krate {
            bail!(
                "snapshot for crate `{}` cannot be classified by the `{}` manifest",
                snapshot.krate,
                manifest.krate
            );
        }
        let profile = snapshot.profile;
        let std::collections::btree_map::Entry::Vacant(slot) =
            report.counts.entry(profile.name().to_owned())
        else {
            bail!("duplicate API profile {}", profile.name());
        };
        let counts = slot.insert(BTreeMap::new());
        snapshot.check_unique_items()?;
        check_profile_bindings(manifest, snapshot)?;
        // A hidden definition with an intended re-export can be named there.
        let exported: BTreeSet<String> = snapshot
            .items
            .iter()
            .filter_map(|line| line.strip_prefix("reexport ")?.split_once(" -> crate::"))
            .filter(|(path, _)| {
                manifest
                    .classify(profile, path)
                    .is_some_and(|rule| rule.class == Class::Intended)
            })
            .map(|(_, target)| format!("{}::{target}", manifest.krate))
            .collect();
        for line in &snapshot.items {
            let path = item_path(line)?;
            match manifest.classify(profile, path) {
                Some(entry) => {
                    *counts.entry(entry.class).or_default() += 1;
                    used.insert(entry.path.as_str());
                    if entry.class != Class::Intended {
                        continue;
                    }
                    // A user who names this item must also be able to name
                    // every type in its signature.
                    for named in signature_paths(&manifest.krate, line) {
                        let class = manifest
                            .classify(profile, &named)
                            .map(|target| target.class);
                        if class == Some(Class::Intended) || exported.contains(&named) {
                            continue;
                        }
                        let excused = manifest
                            .signature_exception
                            .iter()
                            .position(|e| covers(&e.item, path) && covers(&e.names, &named));
                        match excused {
                            Some(index) => {
                                used_exceptions.insert(index);
                            }
                            None => {
                                let class = class.map_or("unclassified", Class::name);
                                report
                                    .leaks
                                    .entry(format!("{path} -> {named} ({class})"))
                                    .or_default()
                                    .insert(snapshot.profile.name().to_owned());
                            }
                        }
                    }
                }
                None => {
                    // Report the root-level owner of the path once, so a new
                    // module shows up as one finding and not one per member.
                    let top: Vec<&str> = path.split("::").take(2).collect();
                    report
                        .unclassified
                        .entry(top.join("::"))
                        .or_default()
                        .insert(snapshot.profile.name().to_owned());
                }
            }
        }
    }
    report.unused = manifest
        .surface
        .iter()
        .map(|entry| entry.path.as_str())
        .filter(|path| !used.contains(path))
        .map(str::to_owned)
        .collect();
    report.exceptions_used = used_exceptions.len();
    report.unused_exceptions = manifest
        .signature_exception
        .iter()
        .enumerate()
        .filter(|(index, _)| !used_exceptions.contains(index))
        .map(|(_, e)| format!("{} -> {}", e.item, e.names))
        .collect();
    Ok(report)
}

/// Check the checked-in baselines of every profile against the manifest.
pub fn check(root: &Path) -> Result<()> {
    let path = manifest_path(root);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("reading API facade manifest {}", path.display()))?;
    let manifest = parse_manifest(&text)?;
    let mut snapshots = Vec::new();
    for &profile in Profile::ALL {
        let baseline = baseline_path(root, profile);
        let text = std::fs::read_to_string(&baseline)
            .with_context(|| format!("reading baseline {}", baseline.display()))?;
        let snapshot = parse_snapshot(&text)
            .with_context(|| format!("checking baseline {}", baseline.display()))?;
        if snapshot.profile != profile {
            bail!(
                "baseline {} declares profile {} instead of {}",
                baseline.display(),
                snapshot.profile.name(),
                profile.name()
            );
        }
        snapshots.push(snapshot);
    }
    let report = classify_snapshots(&manifest, &snapshots)?;
    print!("{report}");
    if !report.is_clean() {
        bail!(
            "API facade classification failed: {} unclassified path(s), {} unused rule(s), \
             {} intended signature(s) naming a type outside the facade, \
             {} unused signature exception(s); edit {}",
            report.unclassified.len(),
            report.unused.len(),
            report.leaks.len(),
            report.unused_exceptions.len(),
            path.display()
        );
    }
    println!(
        "api-facade: {} rules classify all {} profiles; {} reviewed signature exception(s)",
        manifest.surface.len(),
        snapshots.len(),
        report.exceptions_used
    );
    Ok(())
}
