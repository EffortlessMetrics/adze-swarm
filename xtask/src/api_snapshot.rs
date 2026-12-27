//! Machine-readable public-API snapshot/diff for `adze` (#1072).
//!
//! Extraction uses a pinned nightly and `cargo rustdoc --output-format json`
//! (rustdoc JSON), never a regex scan for `pub`. Reachable items are walked
//! from the crate root, following named and glob re-exports, so cfg-gated
//! modules appear in the profile that enables them.
//!
//! The six documented snapshots still reject hidden items. The separate
//! release inventory uses `--document-hidden-items` and records additional
//! contract details without widening the documented baselines.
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
use std::collections::{BTreeSet, HashSet};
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
    pub(crate) fn resolved_features(self) -> &'static [&'static str] {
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
            Self::TsCompat => &["default", "pure-rust", "serde_json", "ts-compat"],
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
    /// Check raw snapshots before set comparison or class counting. Several
    /// different signatures can legitimately share a path.
    pub(crate) fn check_unique_items(&self) -> Result<()> {
        let mut seen = BTreeSet::new();
        for line in &self.items {
            if !seen.insert(line) {
                let item = line.split(' ').nth(1).unwrap_or(line);
                bail!(
                    "duplicate API item line for `{item}` in profile {}",
                    self.profile.name()
                );
            }
        }
        Ok(())
    }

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
    s.check_unique_items()?;
    Ok(s)
}

/// Default committed baseline path for a profile.
pub fn baseline_path(root: &Path, profile: Profile) -> PathBuf {
    root.join("docs/status/api-snapshot")
        .join(format!("adze-{}.json", profile.name()))
}

fn kind_of(inner: &Value) -> Result<&str> {
    inner
        .as_object()
        .and_then(|o| o.keys().next().map(String::as_str))
        .context("missing rustdoc item kind")
}

type Index = serde_json::Map<String, Value>;

fn item_id(id: &Value) -> Result<String> {
    match id {
        Value::Number(n) => Ok(n.to_string()),
        Value::String(s) => Ok(s.clone()),
        _ => bail!("invalid rustdoc item id {id}"),
    }
}

// ID arrays inside a declaration carry only the child names. We emit
// their actual signatures separately. Tuple holes preserve the positions
// of stripped fields. A tuple *type* contains type objects, not item IDs.
fn canonicalize(value: &Value, index: &Index, paths: Option<&Index>) -> Result<Value> {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, v) in map {
                if matches!(key.as_str(), "id" | "impls" | "implementations") {
                    continue;
                }
                // Rustdoc can spell a type through a private import. The
                // same spelling may resolve to another type, and the same
                // type may have several local spellings. Resolve the ID to
                // its definition path before discarding compiler-local IDs.
                let normalized = if key == "path"
                    && let Some(id) = map.get("id").filter(|v| !v.is_null())
                    && let Some(paths) = paths
                    && let Some(info) = paths.get(&item_id(id)?)
                {
                    let segments: Vec<&str> = Deserialize::deserialize(&info["path"])
                        .context("invalid resolved rustdoc definition path")?;
                    if segments.is_empty() {
                        bail!("empty resolved rustdoc definition path");
                    }
                    Value::String(segments.join("::"))
                } else if let Some(ids) = v.as_array()
                    && (matches!(
                        key.as_str(),
                        "items" | "variants" | "fields" | "associated_items"
                    ) || (key == "tuple" && ids.iter().all(|id| !id.is_object())))
                {
                    let mut names = Vec::new();
                    for id in ids {
                        if id.is_null() && key == "tuple" {
                            names.push(Value::Null);
                        } else {
                            let name = index
                                .get(&item_id(id)?)
                                .and_then(|v| v["name"].as_str())
                                .with_context(|| format!("missing rustdoc {key} member {id}"))?;
                            names.push(Value::String(name.to_owned()));
                        }
                    }
                    // Field and variant order can be observable, e.g. for
                    // repr(C) fields or implicit enum discriminants.
                    if key == "items" || key == "associated_items" {
                        names.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                    }
                    Value::Array(names)
                } else {
                    canonicalize(v, index, paths)?
                };
                out.insert(key.clone(), normalized);
            }
            Ok(Value::Object(out))
        }
        Value::Array(a) => a
            .iter()
            .map(|v| canonicalize(v, index, paths))
            .collect::<Result<_>>()
            .map(Value::Array),
        other => Ok(other.clone()),
    }
}

struct Surface<'a> {
    index: &'a Index,
    paths: Option<&'a Index>,
    release: bool,
    recorded: HashSet<(String, String)>,
    lines: BTreeSet<String>,
}

impl Surface<'_> {
    // rustdoc paths only list *some* members. Walk the actual ownership
    // edges, including trait declarations and inherent (non-trait) impls.
    fn definition(&mut self, id: &str, path: &str, scope: Option<&Value>) -> Result<()> {
        if !self.recorded.insert((id.to_owned(), path.to_owned())) {
            return Ok(());
        }
        let inner = &self.index[id]["inner"];
        let kind = kind_of(inner)?;
        let data = &inner[kind];
        let mut signature = canonicalize(inner, self.index, self.paths)?;
        if let Some(scope) = scope {
            // Distinguish methods on specialized receivers and changes to
            // the bounds required by their enclosing impl.
            let body = &scope["inner"]["impl"];
            signature["impl"] = canonicalize(
                &serde_json::json!({
                    "for":body["for"], "generics":body["generics"]
                }),
                self.index,
                self.paths,
            )?;
            if !visibility_tag(self.release, scope).is_empty() {
                signature["impl"]["doc_hidden"] = Value::Bool(true);
            }
        }
        let hidden = visibility_tag(self.release, &self.index[id]);
        let attrs = contract_attributes(self.release, &self.index[id]);
        self.lines
            .insert(format!("{hidden}{kind} {path} {signature}{attrs}"));

        let children = match kind {
            "struct" => data
                .pointer("/kind/plain/fields")
                .or_else(|| data.pointer("/kind/tuple")),
            "union" => data.get("fields"),
            "enum" => data.get("variants"),
            "variant" => data
                .pointer("/kind/struct/fields")
                .or_else(|| data.pointer("/kind/tuple")),
            "trait" => data.get("items"),
            _ => return Ok(()),
        };
        if let Some(ids) = children {
            self.members(path, ids, kind, None)?;
        }
        if let Some(impls) = data.get("impls") {
            for id in impls.as_array().context("invalid rustdoc impl list")? {
                let implementation = self
                    .index
                    .get(&item_id(id)?)
                    .with_context(|| format!("missing rustdoc impl {id} for {path}"))?;
                let body = implementation
                    .pointer("/inner/impl")
                    .with_context(|| format!("invalid rustdoc impl {id} for {path}"))?;
                if body["trait"].is_null() && body["is_synthetic"] != true {
                    self.members(path, &body["items"], "impl", Some(implementation))?;
                } else if self.release {
                    self.trait_impl(path, id)?;
                }
            }
        }
        // A local trait can also be implemented on a foreign type, e.g.
        // Extract for Vec. Its associated bindings are part of the contract.
        if self.release
            && kind == "trait"
            && let Some(ids) = data.get("implementations")
        {
            for id in ids
                .as_array()
                .context("invalid trait implementation list")?
            {
                self.trait_impl(path, id)?;
            }
        }
        Ok(())
    }

    fn trait_impl(&mut self, path: &str, id: &Value) -> Result<()> {
        let item = self
            .index
            .get(&item_id(id)?)
            .with_context(|| format!("missing implementation {id} for {path}"))?;
        let body = item
            .pointer("/inner/impl")
            .context("expected a rustdoc implementation")?;
        if item["crate_id"] != 0
            || body["is_synthetic"] == true
            || !body["blanket_impl"].is_null()
            || body["trait"].is_null()
        {
            return Ok(());
        }
        // Ignore inherited method lists, expansion IDs and method bodies.
        // The public trait already contributes the method declarations.
        let mut bindings = std::collections::BTreeMap::new();
        for id in body["items"]
            .as_array()
            .context("invalid trait implementation items")?
        {
            let member = self
                .index
                .get(&item_id(id)?)
                .with_context(|| format!("missing impl member {id} for {path}"))?;
            if matches!(kind_of(&member["inner"])?, "assoc_type" | "assoc_const") {
                let name = member["name"]
                    .as_str()
                    .context("unnamed associated binding")?;
                // These are user-defined Rust names, including valid names
                // such as "id" that are metadata keys in the rustdoc schema.
                // Normalize only the compiler's value, never the name map.
                bindings.insert(
                    name,
                    canonicalize(&member["inner"], self.index, self.paths)?,
                );
            }
        }
        let mut signature = canonicalize(
            &serde_json::json!({
                "trait":body["trait"],"for":body["for"],"generics":body["generics"],
                "negative":body["is_negative"],"unsafe":body["is_unsafe"]
            }),
            self.index,
            self.paths,
        )?;
        signature["bindings"] = serde_json::to_value(bindings)?;
        let hidden = visibility_tag(self.release, item);
        let attrs = contract_attributes(self.release, item);
        self.lines
            .insert(format!("{hidden}impl {path} {signature}{attrs}"));
        Ok(())
    }

    fn members(
        &mut self,
        path: &str,
        ids: &Value,
        owner: &str,
        scope: Option<&Value>,
    ) -> Result<()> {
        for id in ids.as_array().context("invalid rustdoc member list")? {
            if id.is_null() && matches!(owner, "struct" | "variant") {
                continue; // stripped tuple slot
            }
            let key = item_id(id)?;
            let item = self
                .index
                .get(&key)
                .with_context(|| format!("missing rustdoc member {key} for {path}"))?;
            // Only enum variants own another level of fields. Enforce
            // that shape even for incomplete or cyclic input.
            let kind = kind_of(&item["inner"])?;
            if !matches!(
                (owner, kind),
                ("enum", "variant")
                    | ("struct" | "union" | "variant", "struct_field")
                    | ("trait" | "impl", "function" | "assoc_type" | "assoc_const")
            ) {
                bail!("unexpected {kind} member of {owner} {path}");
            }
            let inherited = matches!(owner, "trait" | "enum" | "variant");
            if item["visibility"] == "public" || (inherited && item["visibility"] == "default") {
                let name = item["name"]
                    .as_str()
                    .context("missing rustdoc member name")?;
                self.definition(&key, &format!("{path}::{name}"), scope)?;
            }
        }
        Ok(())
    }
}

/// Extract sorted public item lines from rustdoc JSON text.
pub fn items_from_rustdoc_json(text: &str) -> Result<(u64, Vec<String>)> {
    extract_items(text, "adze", None)
}

// Keep externally observable layout, matching and diagnostic attributes.
// Compiler traces, lint configuration and inlining are private build details.
fn contract_attributes(release: bool, item: &Value) -> String {
    if !release {
        return String::new();
    }
    let mut attrs = BTreeSet::new();
    if let Some(items) = item["attrs"].as_array() {
        for attr in items {
            if attr == "non_exhaustive"
                || attr.get("repr").is_some()
                || attr.get("must_use").is_some()
            {
                attrs.insert(attr.to_string());
            }
        }
    }
    if !item["deprecation"].is_null() {
        attrs.insert(serde_json::json!({"deprecation": &item["deprecation"]}).to_string());
    }
    if attrs.is_empty() {
        String::new()
    } else {
        format!(
            " attrs=[{}]",
            attrs.into_iter().collect::<Vec<_>>().join(",")
        )
    }
}

fn visibility_tag(release: bool, item: &Value) -> &'static str {
    if release
        && item["attrs"]
            .as_array()
            .is_some_and(|attrs| attrs.iter().any(|a| a["other"] == "#[doc(hidden)]"))
    {
        "hidden-"
    } else {
        ""
    }
}

/// The release inventory also records hidden public API. Bind it to the
/// selected Cargo package, including the root's compiler-reported version.
pub(crate) fn extract_items(
    text: &str,
    name: &str,
    package_version: Option<&str>,
) -> Result<(u64, Vec<String>)> {
    let doc: Value = serde_json::from_str(text).context("parsing rustdoc JSON")?;
    let format_version = doc
        .get("format_version")
        .and_then(Value::as_u64)
        .filter(|v| *v != 0)
        .context("rustdoc JSON missing a valid format_version")?;
    let index = doc["index"]
        .as_object()
        .context("rustdoc JSON missing index")?;
    if package_version.is_none()
        && (doc["includes_private"] == true
            || index
                .values()
                .any(|item| item["crate_id"] == 0 && !visibility_tag(true, item).is_empty()))
    {
        bail!("API snapshots require documented public items only. Check RUSTDOCFLAGS");
    }
    let root_key = item_id(&doc["root"])?;
    let root = index.get(&root_key).context("rustdoc root not in index")?;
    if let Some(version) = package_version
        && (doc["crate_version"] != version
            || doc["includes_private"] != false
            || root["crate_id"] != 0
            || !doc["paths"].is_object())
    {
        bail!("expected public rustdoc JSON for {name} version {version}");
    }
    if root["name"] != name
        || root
            .pointer("/inner/module/items")
            .and_then(Value::as_array)
            .is_none()
    {
        bail!("expected rustdoc JSON for the {name} root module");
    }

    let mut items = BTreeSet::new();
    let mut definitions = BTreeSet::new();
    let mut visited = HashSet::new();
    let mut stack = vec![(root_key, name.to_owned(), Vec::<String>::new())];
    items.insert(format!("module {name}"));

    while let Some((mod_key, prefix, mut ancestors)) = stack.pop() {
        // Recursive named re-exports can keep growing the path while
        // referring to the very same module. Preserve the re-export edge
        // without expanding an ancestor again.
        if ancestors.contains(&mod_key) || !visited.insert((mod_key.clone(), prefix.clone())) {
            continue;
        }
        ancestors.push(mod_key.clone());
        let children = index[&mod_key]
            .pointer("/inner/module/items")
            .and_then(Value::as_array)
            .context("missing rustdoc module items")?;
        for child in children {
            let key = item_id(child)?;
            let item = index
                .get(&key)
                .with_context(|| format!("missing rustdoc item {key} in {prefix}"))?;
            if item["visibility"] != "public" {
                continue;
            }
            let inner = &item["inner"];
            let hidden = visibility_tag(package_version.is_some(), item);
            let attrs = contract_attributes(package_version.is_some(), item);
            if let Some(u) = inner.get("use").or_else(|| inner.get("import")) {
                let name = u["name"].as_str().context("missing re-export name")?;
                let source = u["source"].as_str().context("missing re-export source")?;
                let glob = u["is_glob"] == true || u["glob"] == true;
                let path = if glob {
                    prefix.clone()
                } else {
                    format!("{prefix}::{name}")
                };
                let mut edge = format!(
                    "{hidden}reexport {path} -> {source}{}",
                    if glob { "::*" } else { "" }
                );
                if !u["id"].is_null() {
                    let target = item_id(&u["id"])?;
                    if package_version.is_some()
                        && let Some(info) = doc["paths"].get(&target)
                    {
                        let resolved: Vec<&str> = Deserialize::deserialize(&info["path"])?;
                        if resolved.is_empty() {
                            bail!("empty resolved re-export path for {path}")
                        }
                        edge.push_str(" = ");
                        edge.push_str(&resolved.join("::"));
                    }
                    if let Some(titem) = index.get(&target)
                        && titem.pointer("/inner/module/is_stripped") == Some(&Value::Bool(false))
                        && titem["crate_id"] == 0
                    {
                        stack.push((target, path, ancestors.clone()));
                    }
                }
                edge.push_str(&attrs);
                items.insert(edge);
                continue;
            }
            let name = item["name"].as_str().context("missing public item name")?;
            let path = format!("{prefix}::{name}");
            if inner.get("module").is_some() {
                if inner.pointer("/module/is_stripped") != Some(&Value::Bool(true)) {
                    items.insert(format!("{hidden}module {path}{attrs}"));
                    stack.push((key, path, ancestors.clone()));
                }
            } else {
                definitions.insert((path, key));
            }
        }
    }
    // Include canonical definition sites for local re-exports, even when
    // their enclosing module is stripped. Skip external and private items.
    if let Some(paths) = doc["paths"].as_object() {
        for (id, info) in paths {
            if info["crate_id"] != 0 || info["kind"] == "module" {
                continue;
            }
            let item = index
                .get(id)
                .with_context(|| format!("missing local rustdoc item {id}"))?;
            if item["visibility"] == "public" {
                let path: Vec<&str> = Deserialize::deserialize(&info["path"])?;
                definitions.insert((path.join("::"), id.clone()));
            }
        }
    }
    // Parents sort before their children, so a member's richer impl
    // signature wins if rustdoc also supplies a paths entry for it.
    let mut surface = Surface {
        index,
        release: package_version.is_some(),
        paths: doc["paths"].as_object(),
        recorded: HashSet::new(),
        lines: items,
    };
    for (path, id) in definitions {
        surface.definition(&id, &path, None)?;
    }
    let items = surface.lines;
    let min_items = if name == "adze" { MIN_ITEMS } else { 2 };
    if items.len() < min_items {
        bail!(
            "rustdoc extraction yielded only {} public item(s)",
            items.len()
        );
    }
    Ok((format_version, items.into_iter().collect()))
}

pub(crate) fn pinned(root: &Path, tool: &str) -> Command {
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

pub(crate) fn checked_stdout(command: &mut Command, step: &str) -> Result<String> {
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
        &format!("cargo xtask api-snapshot (rustdoc-json v2); {rustc}"),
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
        let baseline = parse_snapshot(&baseline_text)
            .with_context(|| format!("validating baseline {}", out_path.display()))?;
        let diff = diff_snapshots(&baseline, &snapshot);
        if !diff.is_empty() {
            bail!(
                "API snapshot differs for profile {} vs {}:\n{diff}\n\
                 Review the changes and toolchain. To regenerate, select this profile alone without --check and keep any --output path.",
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

/// Compare each profile separately, including the mutually exclusive backends.
/// A difference in one profile should not hide a change in the next one.
pub fn check_all(root: &Path) -> Result<()> {
    let mut failures = Vec::new();
    // A missing nightly or a workspace error may affect every profile.
    // Print shared diagnostics once and keep every distinct diff.
    let mut seen = std::collections::HashSet::new();
    // The classification reads the checked-in baselines, so report it even
    // when the pinned compiler is unavailable.
    if let Err(error) = crate::api_facade::check(root) {
        eprintln!("api-snapshot: classification: {error:#}");
        failures.push("classification");
    }
    for &profile in Profile::ALL {
        if let Err(error) = run(root, profile, None, true) {
            let message = format!("{error:#}");
            if seen.insert(message.clone()) {
                eprintln!("api-snapshot: {}: {message}", profile.name());
            }
            failures.push(profile.name());
        }
    }
    if !failures.is_empty() {
        bail!(
            "API snapshot checks failed for {} of {} checks: {}",
            failures.len(),
            Profile::ALL.len() + 1,
            failures.join(", ")
        );
    }
    println!("api-snapshot: all {} profiles matched", Profile::ALL.len());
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
