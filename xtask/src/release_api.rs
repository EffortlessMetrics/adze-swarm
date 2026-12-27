//! Inventory public Rust API for the packages selected by the release graph.
//! This complements the six *documented* runtime snapshots. Compiler output
//! from a hidden-inclusive build is never substituted for those snapshots.
mod compiler;
#[cfg(test)]
mod tests;

use crate::api_facade::{self, Manifest, Surface};
use crate::api_snapshot::{checked_stdout, pinned};
use crate::release_graph;
use anyhow::{Context, Result, ensure};
use compiler::{Metadata, Package, Selection, Target};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const BASELINE: &str = "docs/status/api-snapshot/release-index.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Additional {
    schema_version: u32,
    surface: Vec<Surface>,
}

/// Keep the documented facade authoritative. Additional rules may classify
/// previously unseen hidden paths and the other packages' APIs.
struct Policy {
    facade: Manifest,
    rules: BTreeMap<String, Manifest>,
    unused: BTreeSet<String>,
}

// Rustdoc attaches doc(hidden) to the module only. Resolve descendants
// within the current compiler selection, keeping visible re-exports and
// similarly named sibling modules separate.
fn hidden_modules(lines: &[String]) -> Result<BTreeSet<&str>> {
    lines
        .iter()
        .filter(|line| line.starts_with("hidden-module "))
        .map(|line| api_facade::item_path(line))
        .collect()
}

impl Policy {
    fn load(root: &Path) -> Result<Self> {
        let facade =
            api_facade::parse_manifest(&fs::read_to_string(api_facade::manifest_path(root))?)?;
        ensure!(facade.krate == "adze", "expected the runtime facade");
        let extra: Additional =
            toml::from_str(&fs::read_to_string(root.join("policy/release-api.toml"))?)?;
        ensure!(
            extra.schema_version == api_facade::SCHEMA_VERSION && !extra.surface.is_empty(),
            "invalid or empty release API policy"
        );
        let mut groups = BTreeMap::<String, Vec<Surface>>::new();
        let mut unused = BTreeSet::new();
        for entry in extra.surface {
            ensure!(
                entry.profiles.is_none()
                    && entry.reexport_target.is_none()
                    && !entry.note.trim().is_empty(),
                "release API rule {} needs a reason and must be profile independent",
                entry.path
            );
            let krate = entry
                .path
                .split("::")
                .next()
                .context("missing crate path")?;
            ensure!(
                entry.path != "adze",
                "the runtime root uses the facade policy"
            );
            unused.insert(entry.path.clone());
            groups.entry(krate.into()).or_default().push(entry);
        }
        let mut rules = BTreeMap::new();
        for (krate, surface) in groups {
            let group = api_facade::validate_manifest(Manifest {
                schema_version: extra.schema_version,
                krate: krate.clone(),
                surface,
                signature_exception: Vec::new(),
            })?;
            rules.insert(krate, group);
        }
        Ok(Self {
            facade,
            rules,
            unused,
        })
    }

    fn classify(
        &mut self,
        krate: &str,
        selection: &Selection,
        line: &str,
        hidden_modules: &BTreeSet<&str>,
    ) -> Result<Option<String>> {
        let path = api_facade::item_path(line)?;
        ensure!(
            path == krate
                || path
                    .strip_prefix(krate)
                    .is_some_and(|p| p.starts_with("::")),
            "compiler path {path} outside {krate}"
        );
        let facade = selection.facade.and_then(|p| self.facade.classify(p, path));
        // A documented runtime path always uses the reviewed facade. A
        // hidden member can have a narrower disposition than its visible
        // parent, e.g. a generated hook on an otherwise open trait.
        let additional = self.rules.get(krate);
        let lookup = |path: &str| {
            additional.and_then(|manifest| {
                manifest
                    .surface
                    .iter()
                    .filter(|entry| {
                        path == entry.path
                            || path
                                .strip_prefix(&entry.path)
                                .is_some_and(|p| p.starts_with("::"))
                    })
                    .max_by_key(|entry| entry.path.len())
            })
        };
        // Internal aliases exported from hidden modules follow their
        // compiler-resolved local definition, never a similar source name.
        let inherited = line
            .strip_prefix("hidden-reexport ")
            .and_then(|s| s.split_once(" = "))
            .and_then(|(_, target)| target.split_ascii_whitespace().next())
            .and_then(lookup);
        // A glob re-export inside a module is listed at the module's own path.
        let in_hidden_module = hidden_modules.contains(path)
            || path
                .match_indices("::")
                .any(|(at, _)| hidden_modules.contains(&path[..at]));
        let extra = if krate == "adze" && !line.starts_with("hidden-") && !in_hidden_module {
            None
        } else {
            let named = lookup(path);
            named
                .filter(|entry| entry.path != krate)
                .or(inherited)
                .or(named)
        };
        let rule = if let Some(entry) = extra {
            self.unused.remove(&entry.path);
            entry
        } else if let Some(entry) = facade {
            entry
        } else {
            return Ok(None);
        };
        Ok(Some(format!(
            "{} -> {} {} ({})",
            rule.class.name(),
            rule.desired.name(),
            rule.owner,
            rule.path
        )))
    }
}

#[derive(Serialize)]
struct Inventory {
    schema_version: u32,
    compiler: String,
    host: String,
    rustdoc_format: u64,
    packages: BTreeMap<String, Record>,
}

#[derive(Serialize)]
struct Record {
    version: String,
    manifest: String,
    binaries: BTreeSet<String>,
    library: Option<String>,
    kind: Vec<String>,
    crate_types: Vec<String>,
    declared_features: Vec<String>,
    selections: BTreeMap<String, Proof>,
    // The same signature can occur in many runtime profiles. Store it
    // once for each distinct set of profiles that expose it.
    items: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize)]
struct Proof {
    args: Vec<String>,
    effective_features: Vec<String>,
    item_count: usize,
}

fn library(package: &Package) -> Result<Option<&Target>> {
    let mut libs = package.targets.iter().filter(|t| t.is_library());
    let first = libs.next();
    ensure!(
        libs.next().is_none(),
        "multiple library targets in {}",
        package.name
    );
    ensure!(
        first.is_some() || package.targets.iter().any(|t| t.kind == ["bin"]),
        "{} has no library or binary target",
        package.name
    );
    Ok(first)
}

impl Inventory {
    fn collect(root: &Path) -> Result<Self> {
        let graph = release_graph::compute_release_graph(root)?;
        ensure!(
            graph == release_graph::load_committed(root)?,
            "release graph has drifted. Review cargo xtask check-release-graph"
        );
        let mut policy = Policy::load(root)?;
        let metadata = Metadata::read(root)?;
        let version = checked_stdout(pinned(root, "rustc").arg("-vV"), "inventory rustc -vV")?;
        let compiler = version
            .lines()
            .next()
            .filter(|l| l.starts_with("rustc "))
            .context("missing compiler")?
            .to_owned();
        let host = version
            .lines()
            .find_map(|l| l.strip_prefix("host: "))
            .context("missing host")?
            .to_owned();
        let mut rustdoc_format = None;
        let mut packages = BTreeMap::new();
        let mut unclassified = BTreeSet::new();
        for name in graph.ordered_crates {
            let package = metadata
                .packages
                .iter()
                .find(|p| p.name == name)
                .with_context(|| format!("missing published package {name}"))?;
            let target = library(package)?;
            let mut record = Record {
                version: package.version.clone(),
                manifest: package
                    .manifest_path
                    .strip_prefix(&metadata.workspace_root)?
                    .to_string_lossy()
                    .replace('\\', "/"),
                binaries: package
                    .targets
                    .iter()
                    .filter(|t| t.kind == ["bin"])
                    .map(|t| t.name.clone())
                    .collect(),
                library: target.map(|t| t.name.clone()),
                kind: target.map(|t| t.kind.clone()).unwrap_or_default(),
                crate_types: target.map(|t| t.crate_types.clone()).unwrap_or_default(),
                declared_features: package.features.keys().cloned().collect(),
                selections: BTreeMap::new(),
                items: BTreeMap::new(),
            };
            let mut by_line = BTreeMap::<String, Vec<&str>>::new();
            if let Some(target) = target {
                for selection in compiler::selections(&name) {
                    let result = metadata
                        .extract(&host, package, target, &selection)
                        .with_context(|| format!("extracting {name} {}", selection.name))?;
                    ensure!(
                        *rustdoc_format.get_or_insert(result.format) == result.format,
                        "mixed rustdoc formats"
                    );
                    let count = result.lines.len();
                    eprintln!(
                        "{name} {} {:?}: {count} public items including hidden",
                        selection.name, result.features
                    );
                    let hidden = hidden_modules(&result.lines)?;
                    for line in &result.lines {
                        if let Some(rule) =
                            policy.classify(&target.name, &selection, line, &hidden)?
                        {
                            by_line
                                .entry(format!("{rule} | {line}"))
                                .or_default()
                                .push(selection.name);
                        } else {
                            unclassified.insert(
                                api_facade::item_path(line)?
                                    .split("::")
                                    .take(2)
                                    .collect::<Vec<_>>()
                                    .join("::"),
                            );
                        }
                    }
                    let proof = Proof {
                        args: selection.args,
                        effective_features: result.features,
                        item_count: count,
                    };
                    ensure!(
                        record
                            .selections
                            .insert(selection.name.into(), proof)
                            .is_none(),
                        "duplicate profile in {name}"
                    );
                }
                for (line, profiles) in by_line {
                    record
                        .items
                        .entry(profiles.join(","))
                        .or_default()
                        .push(line);
                }
            } else {
                eprintln!(
                    "{name}: binary only, {:?} excluded from Rust item counts",
                    record.binaries
                );
            }
            ensure!(
                packages.insert(name, record).is_none(),
                "duplicate graph package"
            );
        }
        ensure!(
            unclassified.is_empty(),
            "unclassified public paths: {unclassified:?}"
        );
        ensure!(
            policy.unused.is_empty(),
            "unused release API rules: {:?}",
            policy.unused
        );
        Ok(Self {
            schema_version: 1,
            compiler,
            host,
            rustdoc_format: rustdoc_format.context("no release libraries")?,
            packages,
        })
    }
}

fn compare(old: &str, new: &str) -> Result<()> {
    if old == new {
        return Ok(());
    }
    let first = old
        .lines()
        .zip(new.lines())
        .take_while(|(a, b)| a == b)
        .count();
    let excerpt = |text: &str| {
        text.lines()
            .nth(first)
            .unwrap_or("<end>")
            .chars()
            .take(360)
            .collect::<String>()
    };
    anyhow::bail!(
        "release API inventory differs at line {}\n- {}\n+ {}\nGenerate a separate --output file to review the full diff.",
        first + 1,
        excerpt(old),
        excerpt(new)
    )
}

pub fn run(root: &Path, output: Option<PathBuf>, check: bool) -> Result<()> {
    let path = output.unwrap_or_else(|| root.join(BASELINE));
    let inventory = Inventory::collect(root)?;
    let text = serde_json::to_string_pretty(&inventory)? + "\n";
    if check {
        compare(
            &fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?,
            &text,
        )?;
    } else {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    println!(
        "{} {} packages, {} library profiles in {}",
        if check { "Verified" } else { "Recorded" },
        inventory.packages.len(),
        inventory
            .packages
            .values()
            .map(|r| r.selections.len())
            .sum::<usize>(),
        path.display()
    );
    Ok(())
}
