//! Durable executed-proof receipt writer/reader (#1058 fix item 5).
//!
//! `run_executed_proof` + `ProofReceipt` previously had no durable caller:
//! evidence lived in console logs only. This module wires one stable canary
//! (a `projection_equivalence` suite row) to a stable on-disk location and
//! provides a reader that re-checks `validate_against_output`.
//!
//! Older private xtask receipts without `raw_output_sha256` are unbound and
//! fail validation. Regenerate them from the intended checkout with
//! `cargo xtask proof run --out <fresh-dir>`; hashing an old log cannot
//! recreate its original execution binding.

pub mod package_wide;

use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::executed_proof::{ProofReceipt, ProofSpec, run_executed_proof};

/// Stable canary. The file-level cfg on `projection_equivalence` requires
/// `pure-rust + ts-compat + serialization`; omitting `ts-compat` compiles to
/// zero tests (the #1058 historical witness), so all three plus `glr` stay.
/// No `--nocapture` needed here: the runner accepts `--exact` and the
/// display-only `--nocapture` after `--`, and rejects all other harness flags.
pub const STABLE_CANARY_COMMAND: &str = r#"cargo test -p adze --features "pure-rust,glr,ts-compat,serialization" --test projection_equivalence glr_ambiguous_expr_parse_document_ast_and_json_agree -- --exact"#;
/// Default receipt JSON file name inside the out dir.
pub const RECEIPT_FILE_NAME: &str = "proof-receipt.json";
/// Raw child-output file name inside the out dir.
pub const RAW_FILE_NAME: &str = "raw-output.log";
// Reserve an unused directory even when the attempt fails before a child starts.
const ATTEMPT_FILE_NAME: &str = ".proof-attempt";

// Only the writer knows whether a ledger was deliberately saved elsewhere.
// Neither the current file name nor the existence of an old log can tell us.
#[derive(serde::Deserialize, serde::Serialize, Default)]
#[serde(rename_all = "snake_case")]
enum RawOutputLayout {
    #[default]
    #[serde(skip)]
    Legacy,
    Adjacent,
    Separate,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct SavedProof {
    #[serde(default)]
    raw_output_layout: RawOutputLayout,
    #[serde(flatten)]
    receipt: ProofReceipt,
}

/// Use the workspace from which the proof is invoked, even when a
/// shared build directory supplied an xtask built in another checkout.
pub fn workspace_root() -> Result<PathBuf> {
    #[derive(serde::Deserialize)]
    struct Project {
        root: PathBuf,
    }

    let output = crate::executed_proof::proof_process("cargo")
        .args(["locate-project", "--workspace"])
        .output()
        .context("running cargo locate-project --workspace")?;
    if !output.status.success() {
        bail!(
            "cannot locate the invoking Cargo workspace: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let project: Project = serde_json::from_slice(&output.stdout)
        .context("reading the workspace manifest from cargo locate-project")?;
    Ok(project
        .root
        .parent()
        .context("workspace manifest has no parent directory")?
        .to_path_buf())
}

fn occupied_destination(path: &Path, option: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "proof destination already exists: {}; use a fresh {option}",
        path.display()
    )
}

fn require_absent(path: &Path, option: &str) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(occupied_destination(path, option)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => {
            Err(err).with_context(|| format!("checking proof destination {}", path.display()))
        }
    }
}

/// Execute `command` in `root` and retain this attempt's raw log and receipt.
/// `out_dir` may already exist, but it must not have been used for a proof
/// attempt or contain proof artifacts. `receipt_path` (`--ledger`) overrides
/// `<out_dir>/proof-receipt.json` and must also be unused.
/// A failed attempt leaves no new receipt; a child failure retains its raw
/// log. Use fresh destinations for retries, and check this run's exit status.
pub fn run_command(
    root: &Path,
    command: &str,
    out_dir: &Path,
    receipt_path: Option<&Path>,
) -> Result<PathBuf> {
    let default_receipt = out_dir.join(RECEIPT_FILE_NAME);
    let raw_output = out_dir.join(RAW_FILE_NAME);
    let attempt = out_dir.join(ATTEMPT_FILE_NAME);
    let receipt_out = receipt_path.map_or_else(|| default_receipt.clone(), Path::to_path_buf);
    let receipt_option = if receipt_path.is_some() {
        "--ledger"
    } else {
        "--out"
    };
    let receipt_parent = receipt_out
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    // The marker covers attempts on this version; the artifact checks also
    // protect directories created by older writers. Inspect dangling links as
    // occupied locations, not free paths.
    require_absent(&attempt, "--out")?;
    require_absent(&raw_output, "--out")?;
    require_absent(&default_receipt, "--out")?;
    if receipt_path.is_some() {
        require_absent(&receipt_out, receipt_option)?;
    }

    fs::create_dir_all(out_dir)
        .with_context(|| format!("creating proof out dir {}", out_dir.display()))?;
    fs::create_dir_all(receipt_parent)
        .with_context(|| format!("creating ledger dir {}", receipt_parent.display()))?;
    let mut layout = RawOutputLayout::Adjacent;
    if receipt_path.is_some() {
        let receipt_name = receipt_out
            .file_name()
            .context("--ledger must name a file")?;
        let out_dir = out_dir
            .canonicalize()
            .context("resolving --out directory")?;
        let receipt_parent = receipt_parent
            .canonicalize()
            .context("resolving --ledger directory")?;
        if receipt_parent == out_dir
            && (receipt_name == RAW_FILE_NAME || receipt_name == ATTEMPT_FILE_NAME)
        {
            bail!("--ledger must not name the raw log or proof attempt marker");
        }
        if receipt_parent != out_dir {
            layout = RawOutputLayout::Separate;
        }
    }
    let raw_output_path = std::path::absolute(raw_output).context("resolving raw output path")?;
    if matches!(layout, RawOutputLayout::Separate) && raw_output_path.to_str().is_none() {
        bail!("a separate --ledger requires a UTF-8 log path; put the ledger in --out instead");
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&attempt)
        .map_err(|err| {
            if err.kind() == ErrorKind::AlreadyExists {
                occupied_destination(&attempt, "--out")
            } else {
                anyhow::Error::new(err)
                    .context(format!("reserving proof output {}", out_dir.display()))
            }
        })?;

    let spec = ProofSpec {
        root: root.to_path_buf(),
        command: command.to_string(),
        raw_output_path,
        include_ignored: false,
    };
    let receipt = run_executed_proof(&spec).map_err(|e| anyhow::anyhow!("{e}"))?;
    // Validate staged bytes and publish without overwriting a separately
    // chosen ledger path a concurrent attempt may have claimed.
    let mut staged = tempfile::NamedTempFile::new_in(receipt_parent)
        .with_context(|| format!("staging receipt in {}", receipt_parent.display()))?;
    let saved = SavedProof {
        raw_output_layout: layout,
        receipt,
    };
    serde_json::to_writer_pretty(staged.as_file_mut(), &saved)
        .context("serializing proof receipt")?;
    validate_receipt_with_mode(staged.path(), true)?;
    staged.persist_noclobber(&receipt_out).map_err(|err| {
        if err.error.kind() == ErrorKind::AlreadyExists {
            occupied_destination(&receipt_out, receipt_option)
        } else {
            anyhow::Error::new(err.error)
                .context(format!("publishing receipt {}", receipt_out.display()))
        }
    })?;
    Ok(receipt_out)
}

/// Run the stable canary (`--command` overrides it) against the workspace.
pub fn run_stable_canary(
    out_dir: &Path,
    ledger: Option<&Path>,
    command: Option<&str>,
) -> Result<PathBuf> {
    run_command(
        &workspace_root()?,
        command.unwrap_or(STABLE_CANARY_COMMAND),
        out_dir,
        ledger,
    )
}

/// Read a retained receipt without executing anything.
pub fn read_receipt(path: &Path) -> Result<ProofReceipt> {
    Ok(read_saved_proof(path)?.receipt)
}

fn read_saved_proof(path: &Path) -> Result<SavedProof> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing receipt {}", path.display()))
}

/// Check a saved attempt against its own log. A complete output directory
/// can be moved independently of the checkout and of any other copies.
/// A split ledger keeps its recorded log path. For pre-layout receipts,
/// use a sibling log when present and the recorded path otherwise.
pub fn validate_receipt_file(path: &Path) -> Result<()> {
    validate_receipt_with_mode(path, false)
}

pub fn validate_receipt_with_mode(path: &Path, require_ignore_intent: bool) -> Result<()> {
    checked_receipt(path, read_saved_proof(path)?, require_ignore_intent).map(drop)
}

// The package-wide caller also binds the exact JSON bytes it decoded.
fn checked_receipt(
    path: &Path,
    saved: SavedProof,
    require_ignore_intent: bool,
) -> Result<ProofReceipt> {
    let SavedProof {
        raw_output_layout,
        receipt,
    } = saved;
    let sibling = path.with_file_name(RAW_FILE_NAME);
    let raw_path = match raw_output_layout {
        RawOutputLayout::Adjacent => sibling,
        RawOutputLayout::Separate => {
            let recorded = PathBuf::from(&receipt.raw_output_ref);
            if !recorded.is_absolute() {
                bail!("a separate ledger requires an absolute raw_output_ref");
            }
            recorded
        }
        RawOutputLayout::Legacy if sibling == path => PathBuf::from(&receipt.raw_output_ref),
        RawOutputLayout::Legacy => match fs::symlink_metadata(&sibling) {
            Err(e) if e.kind() == ErrorKind::NotFound => PathBuf::from(&receipt.raw_output_ref),
            _ => sibling,
        },
    };
    let metadata = fs::symlink_metadata(&raw_path)
        .with_context(|| format!("locating raw output {}", raw_path.display()))?;
    if !metadata.is_file() {
        bail!(
            "expected a regular raw output file at {}",
            raw_path.display()
        );
    }
    let raw = fs::read_to_string(&raw_path)
        .with_context(|| format!("reading raw output {}", raw_path.display()))?;
    let result = if require_ignore_intent {
        receipt.validate_ignore_intent(&raw)
    } else {
        receipt.validate_against_output(&raw)
    };
    result.map_err(|e| anyhow::anyhow!("receipt {} invalid: {e}", path.display()))?;
    Ok(receipt)
}
