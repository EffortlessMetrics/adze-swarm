//! Machine-readable public-API snapshot/diff for `adze` (#1072).
//!
//! Extraction uses a pinned nightly and `cargo rustdoc --output-format json`
//! (rustdoc JSON), never a regex scan for `pub`. Reachable items are walked
//! from the crate root, following named and glob re-exports, so cfg-gated
//! modules appear in the profile that enables them.
//!
//! Scope limit: rustdoc omits `#[doc(hidden)]` items unless
//! `--document-hidden-items` is passed, and this extractor does not pass it.
//! The snapshot therefore covers the documented reachable surface, not
//! reachable-but-hidden macro glue. Widening it changes every committed
//! baseline at once and is tracked in `docs/status/API_SURFACE_0.10.0.md`.
//!
//! Docs/spans/item-ids are excluded from item lines, so private
//! implementation-only edits do not create snapshot churn; ordering is
//! sorted, therefore deterministic.
//!
//! Profiles are the separately advertised feature profiles, not the
//! feature powerset and not an all-features substitute.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

// Match the compiler recorded in all six baselines. Update together.
const SNAPSHOT_TOOLCHAIN: &str = "nightly-2026-11-12";

/// Minimum items for a non-empty, apparently-valid snapshot.
pub const MIN_ITEMS: usize = 20;

/// One separately advertised `adze` feature profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    /// Default deterministic pure-Rust use.
    Default,
    /// Default plus native GLR.
    NativeGlr,
    /// Default plus serialization.
    Serialization,
    /// Tree-sitter compatibility (pulls in pure-rust; see runtime manifest).
    TsCompat,
    /// Standard C tree-sitter backend without pure-rust.
    TreeSitterStandard,
    /// c2rust tree-sitter backend without pure-rust.
    TreeSitterC2rust,
}

impl Profile {
    /// All selected profiles.
    pub const ALL: &'static [Profile] = &[
        Profile::Default,
        Profile::NativeGlr,
        Profile::Serialization,
        Profile::TsCompat,
        Profile::TreeSitterStandard,
        Profile::TreeSitterC2rust,
    ];

    /// Stable profile name used in snapshot files and CLI.
    pub fn name(self) -> &'static str {
        match self {
            Profile::Default => "default",
            Profile::NativeGlr => "native-glr",
            Profile::Serialization => "serialization",
            Profile::TsCompat => "ts-compat",
            Profile::TreeSitterStandard => "tree-sitter-standard",
            Profile::TreeSitterC2rust => "tree-sitter-c2rust",
        }
    }

    /// Parse a profile name.
    pub fn parse(s: &str) -> Result<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|p| p.name() == s)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown api-snapshot profile {s:?} (expected one of: {})",
                    Self::ALL
                        .iter()
                        .map(|p| p.name())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }

    /// Cargo feature arguments selecting exactly this profile.
    pub fn cargo_args(self) -> Vec<String> {
        let v: &[&str] = match self {
            Profile::Default => &[],
            Profile::NativeGlr => &["--features", "glr"],
            Profile::Serialization => &["--features", "serialization"],
            Profile::TsCompat => &["--features", "ts-compat"],
            Profile::TreeSitterStandard => &[
                "--no-default-features",
                "--features",
                "tree-sitter-standard",
            ],
            Profile::TreeSitterC2rust => {
                &["--no-default-features", "--features", "tree-sitter-c2rust"]
            }
        };
        v.iter().map(|s| s.to_string()).collect()
    }

    // Pin the effective runtime features too. Added defaults or implicit
    // dependencies change the meaning of a profile even if its CLI and
    // visible item lines remain identical.
    fn resolved_features(self) -> &'static [&'static str] {
        match self {
            Self::Default => &["default", "pure-rust"],
            Self::NativeGlr => &["default", "glr", "pure-rust"],
            Self::Serialization => &[
                "default",
                "pure-rust",
                "serde",
                "serde_json",
                "serialization",
            ],
            Self::TsCompat => &["default", "pure-rust", "ts-compat"],
            Self::TreeSitterStandard => &["tree-sitter-standard"],
            Self::TreeSitterC2rust => &["tree-sitter-c2rust", "tree-sitter-runtime-c2rust"],
        }
    }

    /// Feature list recorded in the snapshot (empty means manifest default).
    pub fn features(self) -> Vec<String> {
        self.cargo_args()
            .iter()
            .filter(|a| !a.starts_with('-'))
            .cloned()
            .collect()
    }
}

/// Machine-readable API snapshot for one crate/profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Schema version of this snapshot format.
    pub schema_version: u32,
    /// Crate name (`adze`).
    pub krate: String,
    /// Selected feature profile.
    pub profile: Profile,
    /// Cargo feature arguments for the profile.
    pub features: Vec<String>,
    /// Extractor identity: tool, rustdoc-JSON format version, rustc version.
    pub extractor: String,
    /// Rustdoc JSON `format_version`.
    pub format_version: u64,
    /// Sorted, deduplicated public item lines.
    pub items: Vec<String>,
}

impl Snapshot {
    /// Build a snapshot, rejecting empty/implausibly small extractions so a
    /// failed extraction cannot yield an empty apparently-valid snapshot.
    pub fn new(
        profile: Profile,
        extractor: &str,
        format_version: u64,
        items: Vec<String>,
    ) -> Result<Self> {
        let mut items: Vec<String> = items
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        items.sort();
        if items.len() < MIN_ITEMS {
            bail!(
                "api snapshot produced only {} item(s); \
                 refusing to emit an empty apparently-valid snapshot",
                items.len()
            );
        }
        Ok(Self {
            schema_version: 1,
            krate: "adze".into(),
            profile,
            features: profile.features(),
            extractor: extractor.to_string(),
            format_version,
            items,
        })
    }
}

/// Added/removed item lines between two snapshots.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SnapshotDiff {
    /// Lines present only in the new snapshot.
    pub added: Vec<String>,
    /// Lines present only in the baseline.
    pub removed: Vec<String>,
    /// Human-readable header notes (e.g. profile mismatch).
    pub notes: Vec<String>,
}

impl SnapshotDiff {
    /// Whether the diff is empty.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.notes.is_empty()
    }
}

impl fmt::Display for SnapshotDiff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for n in &self.notes {
            writeln!(f, "! {n}")?;
        }
        for a in &self.added {
            writeln!(f, "+ {a}")?;
        }
        for r in &self.removed {
            writeln!(f, "- {r}")?;
        }
        Ok(())
    }
}

/// Diff two snapshots; a signature change surfaces as remove+add at one path.
pub fn diff_snapshots(baseline: &Snapshot, new: &Snapshot) -> SnapshotDiff {
    let mut diff = SnapshotDiff::default();
    if baseline.profile != new.profile {
        diff.notes.push(format!(
            "profile mismatch: baseline={} new={}",
            baseline.profile.name(),
            new.profile.name()
        ));
    }
    if baseline.krate != new.krate {
        diff.notes.push(format!(
            "crate mismatch: baseline={} new={}",
            baseline.krate, new.krate
        ));
    }
    if baseline.features != new.features {
        diff.notes.push(format!(
            "features mismatch: baseline={:?} new={:?}",
            baseline.features, new.features
        ));
    }
    if baseline.extractor != new.extractor {
        diff.notes.push(format!(
            "extractor mismatch: baseline={} new={}",
            baseline.extractor, new.extractor
        ));
    }
    if baseline.format_version != new.format_version {
        diff.notes.push(format!(
            "rustdoc format_version mismatch: baseline={} new={}",
            baseline.format_version, new.format_version
        ));
    }
    let base: BTreeSet<&str> = baseline.items.iter().map(String::as_str).collect();
    let newset: BTreeSet<&str> = new.items.iter().map(String::as_str).collect();
    diff.added = newset.difference(&base).map(|s| s.to_string()).collect();
    diff.removed = base.difference(&newset).map(|s| s.to_string()).collect();
    diff
}

/// Render a snapshot as deterministic pretty JSON.
pub fn render_snapshot(s: &Snapshot) -> Result<String> {
    Ok(serde_json::to_string_pretty(s)? + "\n")
}

/// Parse a rendered snapshot.
pub fn parse_snapshot(text: &str) -> Result<Snapshot> {
    let s: Snapshot = serde_json::from_str(text).context("parsing api snapshot JSON")?;
    if s.schema_version != 1 {
        bail!(
            "unsupported api snapshot schema_version {}",
            s.schema_version
        );
    }
    if s.items.len() < MIN_ITEMS {
        bail!(
            "api snapshot has only {} item(s); refusing empty snapshot",
            s.items.len()
        );
    }
    if s.krate != "adze" {
        bail!("api snapshot krate {:?} != \"adze\"", s.krate);
    }
    if s.features != s.profile.features() {
        bail!(
            "api snapshot features {:?} do not match profile {} ({:?})",
            s.features,
            s.profile.name(),
            s.profile.features()
        );
    }
    Ok(s)
}

/// Default committed baseline path for a profile.
pub fn baseline_path(root: &Path, profile: Profile) -> PathBuf {
    root.join("docs/status/api-snapshot")
        .join(format!("adze-{}.json", profile.name()))
}

fn kind_of(inner: &Value) -> &str {
    inner
        .as_object()
        .and_then(|o| o.keys().next().map(String::as_str))
        .unwrap_or("unknown")
}

/// Replace id-arrays (`items`/`variants`/`fields`) with child names and drop
/// raw `id` keys, so unrelated private edits cannot churn item lines.
fn canonicalize(value: &Value, index: &HashMap<String, Value>) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if k == "id" || k == "impls" {
                    continue;
                }
                if matches!(
                    k.as_str(),
                    "items" | "variants" | "fields" | "associated_items"
                ) && v
                    .as_array()
                    .is_some_and(|a| a.iter().all(|x| x.is_i64() || x.is_u64() || x.is_string()))
                {
                    let mut names: Vec<String> = v
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|id| {
                            let key = match id {
                                Value::Number(n) => n.to_string(),
                                Value::String(s) => s.clone(),
                                _ => String::new(),
                            };
                            index
                                .get(&key)
                                .and_then(|it| it.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or("?")
                                .to_string()
                        })
                        .collect();
                    names.sort();
                    out.insert(
                        k.clone(),
                        Value::Array(names.into_iter().map(Value::String).collect()),
                    );
                } else {
                    out.insert(k.clone(), canonicalize(v, index));
                }
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| canonicalize(v, index)).collect()),
        other => other.clone(),
    }
}

/// Extract sorted public item lines from rustdoc JSON text.
pub fn items_from_rustdoc_json(text: &str) -> Result<(u64, Vec<String>)> {
    let doc: Value = serde_json::from_str(text).context("parsing rustdoc JSON")?;
    let format_version = doc
        .get("format_version")
        .and_then(Value::as_u64)
        .filter(|v| *v != 0)
        .context("rustdoc JSON missing a valid format_version")?;
    let index_val = doc.get("index").context("rustdoc JSON missing index")?;
    let index: HashMap<String, Value> = serde_json::from_value(index_val.clone())?;
    let root_key = doc
        .get("root")
        .context("rustdoc JSON missing root")?
        .to_string()
        .trim_matches('"')
        .to_owned();
    let root = index.get(&root_key).context("rustdoc root not in index")?;
    if root["name"] != "adze"
        || root
            .pointer("/inner/module/items")
            .and_then(Value::as_array)
            .is_none()
    {
        bail!("expected rustdoc JSON for the adze root module");
    }

    let mut items = BTreeSet::new();
    let mut visited: HashSet<(String, String)> = HashSet::new();
    // Stack of (module item key, path prefix).
    let mut stack: Vec<(String, String)> = vec![(root_key, "adze".into())];
    items.insert("module adze".to_owned());

    while let Some((mod_key, prefix)) = stack.pop() {
        if !visited.insert((mod_key.clone(), prefix.clone())) {
            continue;
        }
        let Some(module) = index.get(&mod_key) else {
            continue;
        };
        let child_ids: Vec<Value> = module
            .pointer("/inner/module/items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for child in child_ids {
            let key = match &child {
                Value::Number(n) => n.to_string(),
                Value::String(s) => s.clone(),
                _ => continue,
            };
            let Some(item) = index.get(&key) else {
                continue;
            };
            if item.get("visibility").and_then(Value::as_str) != Some("public") {
                continue;
            }
            let inner = item.get("inner").cloned().unwrap_or(Value::Null);
            let kind = kind_of(&inner).to_string();
            if kind == "use" || kind == "import" {
                // rustdoc JSON v61 uses `use`; older formats used `import`.
                let u = inner
                    .get("use")
                    .or_else(|| inner.get("import"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let name = u.get("name").and_then(Value::as_str).unwrap_or("?");
                let source = u.get("source").and_then(Value::as_str).unwrap_or("?");
                let glob = u
                    .get("is_glob")
                    .or_else(|| u.get("glob"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let path = if glob {
                    prefix.clone()
                } else {
                    format!("{prefix}::{name}")
                };
                items.insert(format!(
                    "reexport {path} -> {source}{}",
                    if glob { "::*" } else { "" }
                ));
                // Follow local re-exports (incl. `parser` -> `parser_v4` alias modules).
                if let Some(target) = u.get("id") {
                    let tkey = match target {
                        Value::Number(n) => n.to_string(),
                        Value::String(s) => s.clone(),
                        _ => continue,
                    };
                    if let Some(titem) = index.get(&tkey)
                        && titem.pointer("/inner/module").is_some()
                        && titem.pointer("/inner/module/is_stripped") != Some(&Value::Bool(true))
                    {
                        stack.push((tkey, path));
                    }
                }
                continue;
            }
            let name = item.get("name").and_then(Value::as_str).unwrap_or("?");
            let path = format!("{prefix}::{name}");
            if kind == "module" {
                if inner.pointer("/module/is_stripped") == Some(&Value::Bool(true)) {
                    continue;
                }
                items.insert(format!("module {path}"));
                stack.push((key, path));
            } else {
                let canon = canonicalize(&inner, &index);
                items.insert(format!("{kind} {path} {}", serde_json::to_string(&canon)?));
            }
        }
    }
    // Supplement with rustdoc `paths` (canonical paths for associated
    // items/variants that module walking does not visit as children).
    if let Some(paths) = doc.get("paths").and_then(Value::as_object) {
        for (id, info) in paths {
            if info.get("crate_id").and_then(Value::as_u64) != Some(0) {
                continue;
            }
            let Some(path) = info.get("path").and_then(Value::as_array) else {
                continue;
            };
            let joined = path
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("::");
            let kind = info.get("kind").and_then(Value::as_str).unwrap_or("item");
            let line_prefix = format!("{kind} {joined} ");
            if items
                .iter()
                .any(|i| i.starts_with(&line_prefix) || i == &format!("{kind} {joined}"))
            {
                continue;
            }
            // Associated items (methods, assoc consts/types) are not module
            // children and their parent's `impls` are dropped by
            // canonicalize, so a bare name line would hide signature
            // changes. Emit the canonicalized inner JSON when available.
            match index.get(id).and_then(|it| it.get("inner")) {
                Some(inner) => {
                    let canon = canonicalize(inner, &index);
                    items.insert(format!(
                        "{kind} {joined} {}",
                        serde_json::to_string(&canon)?
                    ));
                }
                None => {
                    items.insert(format!("{kind} {joined}"));
                }
            }
        }
    }
    if items.len() < MIN_ITEMS {
        bail!(
            "rustdoc extraction yielded only {} public item(s)",
            items.len()
        );
    }
    Ok((format_version, items.into_iter().collect()))
}

fn pinned(root: &Path, tool: &str) -> Command {
    let mut command = Command::new("rustup");
    command
        .current_dir(root)
        .args(["run", SNAPSHOT_TOOLCHAIN, tool])
        // Resolve the tools through rustup's selected bin directory even
        // when a parent Cargo process supplied different tool overrides.
        .env("RUSTC", "rustc")
        .env("RUSTDOC", "rustdoc");
    command
}

fn checked_stdout(command: &mut Command, step: &str) -> Result<String> {
    let output = command
        .output()
        .with_context(|| format!("running {step}"))?;
    if !output.status.success() {
        bail!(
            "{step} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
    String::from_utf8(output.stdout).with_context(|| format!("reading {step} output"))
}

// Cargo may report many dependencies. Only the selected runtime's artifact
// in this invocation's private output directory is a candidate.
fn rustdoc_artifact(
    messages: &str,
    manifest: &Path,
    doc_dir: &Path,
    profile: Profile,
) -> Result<PathBuf> {
    let mut found = None;
    for line in messages.lines() {
        let message: Value = serde_json::from_str(line).context("reading Cargo JSON message")?;
        if message["reason"] != "compiler-artifact"
            || message["target"]["name"] != "adze"
            || message["manifest_path"].as_str().map(Path::new) != Some(manifest)
        {
            continue;
        }
        let mut features: Vec<&str> = serde::Deserialize::deserialize(&message["features"])
            .context("reading adze artifact features")?;
        features.sort_unstable();
        if features != profile.resolved_features() {
            bail!(
                "adze artifact features {features:?} do not match profile {} ({:?})",
                profile.name(),
                profile.resolved_features()
            );
        }
        let files: Vec<PathBuf> = serde::Deserialize::deserialize(&message["filenames"])
            .context("reading adze artifact filenames")?;
        for path in files {
            if path.ends_with("adze.json") {
                if path.parent() != Some(doc_dir) || found.is_some() {
                    bail!("expected one adze.json in the private Cargo target");
                }
                found = Some(path);
            }
        }
    }
    found.context("Cargo did not report adze.json for the selected runtime")
}

/// Run the same rustdoc used by the committed snapshots for one profile.
pub fn generate_snapshot(root: &Path, profile: Profile) -> Result<Snapshot> {
    let version = checked_stdout(pinned(root, "rustc").arg("-vV"), "rustc -vV")
        .with_context(|| format!(
            "API snapshots require `rustup toolchain install {SNAPSHOT_TOOLCHAIN} --profile minimal`"
        ))?;
    let rustc = version
        .lines()
        .next()
        .filter(|v| v.starts_with("rustc "))
        .context("missing rustc version")?;
    let host = version
        .lines()
        .find_map(|v| v.strip_prefix("host: "))
        .context("missing rustc host")?;

    // Reuse Cargo's build cache, including customized build directories,
    // but isolate the final doc/adze.json link. Two profiles can otherwise
    // race between Cargo releasing its build lock and us reading the file.
    #[derive(Deserialize)]
    struct Directories {
        workspace_root: PathBuf,
        target_directory: PathBuf,
        build_directory: PathBuf,
    }
    let dirs: Directories = serde_json::from_str(&checked_stdout(
        pinned(root, "cargo").args(["metadata", "--locked", "--no-deps", "--format-version=1"]),
        "cargo metadata",
    )?)?;
    std::fs::create_dir_all(&dirs.target_directory)?;
    let target = tempfile::Builder::new()
        .prefix("api-snapshot-")
        .tempdir_in(dirs.target_directory)?;
    // A fresh Cargo artifact is linked without first creating this directory.
    let doc_dir = target.path().join(host).join("doc");
    std::fs::create_dir_all(&doc_dir)?;
    let messages = checked_stdout(
        pinned(root, "cargo")
            .env("CARGO_BUILD_BUILD_DIR", dirs.build_directory)
            .args([
                "rustdoc",
                "--locked",
                "--manifest-path",
                "runtime/Cargo.toml",
                "-p",
                "adze",
                "--lib",
            ])
            .args(profile.cargo_args())
            .args(["--target", host, "--target-dir"])
            .arg(target.path())
            .args([
                "--message-format=json-render-diagnostics",
                "-Z",
                "unstable-options",
                "--output-format",
                "json",
            ]),
        &format!("cargo rustdoc for profile {}", profile.name()),
    )?;
    let json_path = rustdoc_artifact(
        &messages,
        &dirs.workspace_root.join("runtime/Cargo.toml"),
        &doc_dir,
        profile,
    )?;
    let text = std::fs::read_to_string(&json_path)
        .with_context(|| format!("reading {}", json_path.display()))?;
    let (format_version, items) = items_from_rustdoc_json(&text)?;
    Snapshot::new(
        profile,
        &format!("cargo xtask api-snapshot (rustdoc-json); {rustc}"),
        format_version,
        items,
    )
}

/// CLI entry: generate a snapshot file, or check against a baseline (fails on diff).
pub fn run(root: &Path, profile: Profile, output: Option<PathBuf>, check: bool) -> Result<()> {
    let snapshot = generate_snapshot(root, profile)?;
    let out_path = output.unwrap_or_else(|| baseline_path(root, profile));
    if check {
        let baseline_text = std::fs::read_to_string(&out_path)
            .with_context(|| format!("reading baseline {}", out_path.display()))?;
        let baseline = parse_snapshot(&baseline_text)?;
        let diff = diff_snapshots(&baseline, &snapshot);
        if !diff.is_empty() {
            bail!(
                "API snapshot differs for profile {} vs {}:\n{diff}\n\
                 Review the changes and toolchain. To regenerate this file, repeat the command without --check.",
                profile.name(),
                out_path.display(),
            );
        }
        println!(
            "api-snapshot: profile {} matches {} ({} items)",
            profile.name(),
            out_path.display(),
            snapshot.items.len()
        );
        return Ok(());
    }
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&out_path, render_snapshot(&snapshot)?)
        .with_context(|| format!("writing {}", out_path.display()))?;
    println!(
        "api-snapshot: wrote {} (profile {}, {} items)",
        out_path.display(),
        profile.name(),
        snapshot.items.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(features: &[&str], filename: &str) -> String {
        serde_json::json!({
            "reason": "compiler-artifact",
            "manifest_path": "runtime/Cargo.toml",
            "target": {"name": "adze"},
            "features": features,
            "filenames": [filename],
            "fresh": true,
        })
        .to_string()
    }

    fn select(messages: &str) -> Result<PathBuf> {
        rustdoc_artifact(
            messages,
            Path::new("runtime/Cargo.toml"),
            Path::new("private/doc"),
            Profile::Default,
        )
    }

    #[test]
    fn cargo_reports_exactly_one_selected_runtime_artifact() {
        let runtime = artifact(&["pure-rust", "default"], "private/doc/adze.json");
        let other = runtime.replace("runtime/Cargo.toml", "other/Cargo.toml");
        let messages = format!("{other}\n{runtime}");
        assert_eq!(
            select(&messages).unwrap(),
            Path::new("private/doc/adze.json")
        );
        assert!(select(&other).is_err());
        assert!(select(&format!("{messages}\n{runtime}")).is_err());
        assert!(select(&runtime.replace("private/doc", "target/doc")).is_err());
        assert!(select(&runtime.replace("adze.json", "libadze.rlib")).is_err());
    }

    #[test]
    fn cargo_feature_drift_cannot_masquerade_as_the_default_profile() {
        for p in Profile::ALL {
            let message = artifact(p.resolved_features(), "private/doc/adze.json");
            assert_eq!(select(&message).is_ok(), *p == Profile::Default);
        }
        assert!(select(&artifact(&["default"], "private/doc/adze.json")).is_err());
    }
}
