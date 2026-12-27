use anyhow::Result;
use clap::{Parser, Subcommand};
use xshell::Shell;
use xtask::proof;

mod api_facade;
mod api_snapshot;
mod badges;
mod baseline;
mod bench;
/// Shared `cargo test` flag table (#1058); the library target exposes it as
/// `xtask::cargo_flags`. `dead_code` is allowed because the binary only
/// reaches the subset consumed through `mod executed_proof`.
#[allow(dead_code)]
mod cargo_flags;
mod ci_plan;
mod corpus;
mod dashboard;
mod debug_blocks;
mod doctor;
/// Local release receipts use the result parser. The proof CLI shares
/// the library implementation with its integration tests.
#[allow(dead_code)]
mod executed_proof;
mod fixtures;
mod golden;
mod goto_indexing;
mod grammar_json;
mod lint;
mod local_registry;
mod local_release_capture;
mod local_release_command;
mod local_release_install;
mod local_release_predicates;
mod local_release_receipt;
mod no_mangle;
mod perf_receipt;
mod policy;
mod profile;
mod promotion_packet;
mod publish_install;
mod queue_admission;
mod release_api;
mod release_graph;
mod ripr;
// Use the exact CLI backends. xtask is private and never enters the release graph.
#[cfg(target_os = "linux")]
#[path = "../../cli/src/runner_process.rs"]
mod runner_process;
#[cfg(windows)]
#[path = "../../cli/src/runner_windows.rs"]
mod runner_windows;
#[cfg(windows)]
#[path = "../../cli/src/runner_windows_handles.rs"]
mod runner_windows_handles;
#[cfg(windows)]
#[path = "../../cli/src/runner_windows_request.rs"]
mod runner_windows_request;
mod test_grammars;
mod test_local_grammars;

#[derive(Parser)]
#[command(author, version, about = "Adze development tasks")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Generate golden test files from tree-sitter
    GenerateGolden {
        /// Grammar to generate golden files for
        #[arg(value_enum)]
        grammar: Grammar,
        /// Force regeneration even if files exist
        #[arg(short, long)]
        force: bool,
    },
    /// Compare generated output against golden files
    DiffGolden {
        /// Grammar to compare
        #[arg(value_enum)]
        grammar: Grammar,
        /// Show detailed diff output
        #[arg(short, long)]
        verbose: bool,
    },
    /// Update golden files with current output
    UpdateGolden {
        /// Grammar to update
        #[arg(value_enum)]
        grammar: Grammar,
    },
    /// Run all golden tests
    TestGolden {
        /// Show detailed output for failures
        #[arg(short, long)]
        verbose: bool,
    },
    /// Download Tree-sitter grammar corpus
    DownloadCorpus {
        /// Target directory for corpus
        #[arg(short, long, default_value = "./corpus")]
        target: String,
    },
    /// Test grammars against Tree-sitter corpus
    TestCorpus {
        /// Path to corpus directory
        #[arg(short, long, default_value = "./corpus")]
        corpus: String,
        /// Output directory for results
        #[arg(short, long, default_value = "./target/corpus-results")]
        output: String,
    },
    /// Test a specific grammar from the corpus
    TestGrammar {
        /// Grammar name (e.g., javascript, rust, python)
        grammar: String,
        /// Path to corpus directory
        #[arg(short, long, default_value = "./corpus")]
        corpus: String,
    },
    /// Generate dashboard data from test results
    DashboardData {
        /// Input directory with test results
        #[arg(short, long, default_value = "./target/corpus-results")]
        input: String,
        /// Output file for dashboard data
        #[arg(short, long, default_value = "./dashboard/data.json")]
        output: String,
    },
    /// Initialize dashboard project
    InitDashboard {
        /// Dashboard directory
        #[arg(short, long, default_value = "./dashboard")]
        dir: String,
    },
    /// Test top 20 grammars for compatibility
    TestGrammars {
        /// Output format
        #[arg(short, long, value_enum, default_value = "markdown")]
        format: OutputFormat,
    },
    /// Test local grammar examples
    TestLocal,
    /// Test fixture grammars with pure-Rust backend
    TestPureRust {
        /// Grammar to test (python, rust, c)
        #[arg(value_enum)]
        grammar: Grammar,
        /// Show detailed output
        #[arg(short, long)]
        verbose: bool,
    },
    /// Run benchmarks with optional baseline saving
    Bench {
        /// Save results as a new baseline
        #[arg(long)]
        save_baseline: bool,
        /// Baseline name (defaults to version from Cargo.toml)
        #[arg(long)]
        baseline_name: Option<String>,
    },
    /// Profile CPU or memory usage
    Profile {
        /// Profile type: cpu or memory
        #[arg(value_enum)]
        profile_type: ProfileType,
        /// Grammar to profile
        #[arg(value_enum)]
        grammar: ProfileGrammar,
        /// Fixture size
        #[arg(value_enum)]
        size: FixtureSize,
        /// Output JSON metrics
        #[arg(long)]
        json: bool,
    },
    /// Save current benchmark results as a baseline (without running benchmarks)
    SaveBaseline {
        /// Baseline version name (e.g., "v0.8.0")
        version: String,
    },
    /// Compare current benchmarks against baseline
    CompareBaseline {
        /// Baseline version to compare against (e.g., "v0.8.0")
        baseline_version: String,
        /// Regression threshold percentage (default: 5.0)
        #[arg(long, default_value = "5.0")]
        threshold: f64,
    },
    /// Plan or run advisory product performance receipts.
    PerfReceipt {
        /// Receipt profile to print.
        #[arg(long, value_enum, default_value = "product-smoke")]
        profile: PerfReceiptProfile,
        /// Actually run correctness oracle + timed product paths and emit a JSON receipt.
        #[arg(long)]
        run: bool,
        /// Write the JSON receipt to this path (only with --run).
        #[arg(long)]
        output: Option<std::path::PathBuf>,
        /// Runner class recorded in the receipt (e.g. developer-workstation, cx53).
        #[arg(long, default_value = "developer-workstation")]
        runner_class: String,
        /// Timed iterations per case (only with --run).
        #[arg(long, default_value = "30")]
        iterations: u32,
        /// Warmup iterations per case (only with --run).
        #[arg(long, default_value = "3")]
        warmup: u32,
        /// Baseline receipt JSON to compare against (advisory, only with --run).
        #[arg(long)]
        compare: Option<std::path::PathBuf>,
    },
    /// Run local environment doctor checks (toolchain, targets, workspace)
    Doctor,
    /// Generate or check public Shields endpoint JSON under badges/.
    Badges {
        /// Check committed endpoints for drift without updating badges/.
        #[arg(long)]
        check: bool,
    },
    /// Produce or check PR-scoped RIPR repository exposure evidence.
    RiprPr {
        /// Check target/ripr/pr output contract without running ripr.
        #[arg(long)]
        check: bool,
    },
    /// Produce or check PR-scoped RIPR review guidance.
    RiprReviewComments {
        /// Check target/ripr/review output contract without running ripr.
        #[arg(long)]
        check: bool,
    },
    /// Check formatting, no-mangle attributes, debug blocks and Clippy
    ///
    /// By default Clippy checks the workspace with all features. Use
    /// `cargo xtask lint --fast` for one Clippy run on the seven core crates.
    /// Either mode returns an error if Clippy fails or cannot start.
    Lint {
        /// Apply cargo fmt and repair missing debug-block closers
        #[arg(long)]
        fix: bool,
        /// Limit the debug-block scan to staged Rust files
        #[arg(long, conflicts_with = "since")]
        changed_only: bool,
        /// Limit the debug-block scan to Rust files changed from REV's merge base with HEAD
        #[arg(long, value_name = "REV")]
        since: Option<String>,
        /// Run Clippy on the seven core crates with default features
        #[arg(long)]
        fast: bool,
        /// Extra args passed to `cargo clippy` after `--`
        #[arg(last = true)]
        clippy_args: Vec<String>,
    },
    /// Generate arithmetic expression fixtures for benchmarking
    GenerateFixtures {
        /// Output directory for fixtures
        #[arg(short, long, default_value = "benchmarks/fixtures/arithmetic")]
        output: String,
        /// Force regeneration even if files exist
        #[arg(short, long)]
        force: bool,
    },
    /// Validate existing arithmetic fixtures
    ValidateFixtures {
        /// Fixtures directory to validate
        #[arg(short = 'd', long, default_value = "benchmarks/fixtures/arithmetic")]
        dir: String,
    },
    /// Show information about generated fixtures
    FixturesInfo {
        /// Fixtures directory
        #[arg(short = 'd', long, default_value = "benchmarks/fixtures/arithmetic")]
        dir: String,
    },
    /// Check commented debug blocks in Rust files.
    CheckDebugBlocks {
        /// Auto-insert missing `// );` after commented debug blocks.
        #[arg(long)]
        fix: bool,
        /// Only check staged .rs files in the index.
        #[arg(long, conflicts_with = "since")]
        changed_only: bool,
        /// Only check files changed since REV.
        #[arg(long, value_name = "REV")]
        since: Option<String>,
        /// Files to check (defaults to Git-tracked .rs files).
        #[arg(conflicts_with = "since")]
        files: Vec<String>,
    },
    /// Check Rust source for bare #[no_mangle] attributes.
    CheckNoMangle {
        /// Files to check (defaults to Git-tracked .rs files).
        files: Vec<String>,
    },
    /// Check GOTO indexing remapping invariants.
    CheckGotoIndexing {
        /// Files to check (defaults to Git-tracked .rs files).
        files: Vec<String>,
    },
    /// Check the workspace for unreceipted panic-family debt.
    ///
    /// See docs/NO_PANIC_POLICY.md.
    CheckNoPanicFamily {
        /// Operating mode: advisory | blocking-allowlist | blocking-strict | blocking-ceiling
        #[arg(long, default_value = "advisory")]
        mode: String,
    },
    /// Propose new no-panic allowlist entries for current findings.
    NoPanicPropose {
        /// Treat every finding as a new entry, ignoring existing matches.
        #[arg(long)]
        baseline: bool,
    },
    /// Regenerate policy/no-panic-production-ceiling.toml from the current scan.
    GenerateNoPanicCeiling,
    /// Link panic locations in a replay or test log to the no-panic ledgers.
    ///
    /// Fails for production panics, unresolved locations or malformed headers.
    /// An empty report does not verify the outcome of the original run.
    NoPanicClassifyLog {
        /// Log file containing Rust panic reports
        log: std::path::PathBuf,
    },
    /// Verify non-Rust files against policy/non-rust-allowlist.toml.
    CheckFilePolicy {
        /// Operating mode: advisory | blocking-allowlist | blocking-strict
        #[arg(long, default_value = "advisory")]
        mode: String,
    },
    /// Verify Cargo / clippy.toml configuration matches policy/clippy-lints.toml.
    CheckLintPolicy {
        /// Operating mode: advisory | blocking-allowlist | blocking-strict
        #[arg(long, default_value = "advisory")]
        mode: String,
    },
    /// Run every policy check and emit a combined Markdown report.
    PolicyReport,
    /// Require an explicit package.publish value in every workspace manifest.
    CheckPublishStance,
    /// Check package metadata and run cargo package --locked --list with VCS checks.
    CheckPublishable {
        /// Limit the check to this release crate.
        crate_name: Option<String>,
    },
    /// Verify workspace packages against policy/package-boundary.toml.
    CheckPackageBoundary {
        /// Operating mode: advisory | blocking-allowlist | blocking-strict
        #[arg(long, default_value = "blocking-allowlist")]
        mode: String,
        /// Fail while any owner-module migration target remains.
        ///
        /// This is intended for release-candidate validation. Routine package
        /// collapse PRs should use the default transition check so the ledger
        /// can track remaining work without making main permanently red.
        #[arg(long)]
        release_gate: bool,
    },
    /// Generate policy/release-graph.toml from the ledger-published crate set.
    GenerateReleaseGraph,
    /// Verify the committed release graph matches the ledger-selected order.
    CheckReleaseGraph,
    /// Print committed release-graph ordered crate names (one per line).
    PrintReleaseGraph {
        /// Calculate the order from Cargo's publishable workspace members for comparison.
        #[arg(long)]
        from_workspace: bool,
        /// Validate the order against Cargo and include versions and dependencies.
        #[arg(long, conflicts_with = "from_workspace")]
        describe: bool,
    },
    /// Prove the package-first starter flow from an isolated local registry.
    ///
    /// Pre-release evidence only (#856). Use `--dry-run` to inspect the plan
    /// without creating registries or publishing packages.
    VerifyLocalReleaseInstall {
        /// Exact workspace version to publish into the local registry.
        #[arg(long)]
        version: String,
        /// CLI package to install from the local registry.
        #[arg(long, default_value = local_release_install::DEFAULT_CLI_CRATE)]
        cli_crate: String,
        /// Binary expected after install.
        #[arg(long, default_value = local_release_install::DEFAULT_CLI_BIN)]
        bin: String,
        /// Print the command plan without touching registries.
        #[arg(long)]
        dry_run: bool,
        /// Export the receipt JSON to a new file outside the retained evidence directory.
        #[arg(long)]
        receipt_out: Option<std::path::PathBuf>,
        /// Retain source, original/served archives and partial evidence in a new directory outside the checkout.
        #[arg(long)]
        artifacts_out: Option<std::path::PathBuf>,
    },
    /// Verify a published crates.io CLI install in an isolated temp root.
    ///
    /// This is intended as a post-publish receipt, not a pre-publish package
    /// check. Use `--dry-run` before publishing to inspect the command plan.
    VerifyCratesIoInstall {
        /// Crate package to install from crates.io.
        #[arg(default_value = "adze-cli")]
        crate_name: String,
        /// Binary expected after install.
        #[arg(long, default_value = "adze")]
        bin: String,
        /// Exact version to install. Omit only when intentionally checking the latest registry version.
        #[arg(long)]
        version: Option<String>,
        /// Pass `--locked` to `cargo install`.
        #[arg(long)]
        locked: bool,
        /// Print the command plan without touching crates.io.
        #[arg(long)]
        dry_run: bool,
    },
    /// Lint workflows against policy/ci-lane-whitelist.toml.
    ///
    /// Reports undeclared workflow jobs, missing exceptions for expensive
    /// default-PR lanes, missing fields, unknown runners, and dangling
    /// duplicate-of references. Advisory by default.
    CheckCiLaneWhitelist {
        /// Operating mode: advisory | blocking-allowlist | blocking-strict
        #[arg(long, default_value = "advisory")]
        mode: String,
    },
    /// Validate policy/doc-artifacts.toml: paths exist, IDs unique, links resolve.
    CheckDocArtifacts {
        /// Operating mode: advisory (warnings only) | blocking (fail on errors).
        #[arg(long, default_value = "blocking")]
        mode: String,
    },
    /// Validate .allow current-v2 bootstrap parity with legacy doc-artifacts (#916).
    CheckSpecSystem {
        /// Operating mode: advisory (warnings only) | blocking (fail on errors).
        #[arg(long, default_value = "blocking")]
        mode: String,
    },
    /// Cheap merge-queue admission (#1026): emit/validate/revoke admission records.
    QueueAdmission {
        #[command(subcommand)]
        action: Box<QueueAdmissionAction>,
    },
    /// Durable executed-proof receipts (#1058): run the stable canary and
    /// retain the receipt, or re-validate a retained receipt.
    Proof {
        #[command(subcommand)]
        action: Box<ProofAction>,
    },
    /// Generate or check the promotion packet from one typed schema (#1123).
    PromotionPacket {
        /// Selected candidate swarm SHA.
        #[arg(long)]
        source: String,
        /// Public target SHA (EffortlessMetrics/adze).
        #[arg(long)]
        public_target: String,
        /// Release version.
        #[arg(long, default_value = "0.10.0")]
        version: String,
        /// Output directory for promotion-packet-<version>.{md,json}.
        #[arg(long)]
        output: Option<std::path::PathBuf>,
        /// Regenerate into a temp dir and diff against docs/release/.
        #[arg(long)]
        check: bool,
        /// Receipt JSON file(s) to attach (repeatable).
        #[arg(long = "receipt")]
        receipts: Vec<std::path::PathBuf>,
    },
    /// Generate or compare the release-graph API inventory, including hidden public items.
    ApiInventory {
        /// Compare without rewriting the baseline.
        #[arg(long)]
        check: bool,
        /// Path for a separate review copy or its baseline.
        #[arg(long)]
        output: Option<std::path::PathBuf>,
    },
    /// Generate or check a machine-readable `adze` public-API snapshot (#1072).
    ///
    /// Without `--check`, writes the selected profile. Use `--all-profiles --check`
    /// for a read-only comparison against every checked-in runtime profile.
    ApiSnapshot {
        /// Feature profile: default|native-glr|serialization|ts-compat|tree-sitter-standard|tree-sitter-c2rust.
        #[arg(long, default_value = "default")]
        profile: String,
        /// Check every profile separately. Requires --check. Uses the workspace baseline files.
        #[arg(long, requires = "check", conflicts_with_all = ["profile", "output"])]
        all_profiles: bool,
        /// Snapshot/baseline path (default: docs/status/api-snapshot/adze-<profile>.json).
        #[arg(long)]
        output: Option<std::path::PathBuf>,
        /// Diff mode: fail on unintentional public-API change.
        #[arg(long)]
        check: bool,
        /// Check that policy/api-facade.toml classifies every item in the
        /// checked-in baselines. Needs no nightly compiler.
        #[arg(long, conflicts_with_all = ["profile", "output", "all_profiles", "check"])]
        classification: bool,
    },
    /// Compute the CI plan for the current PR (LEM + lane selection).
    ///
    /// Reads policy/ci-lane-whitelist.toml and policy/ci-risk-packs.toml,
    /// classifies the changed file set, picks lanes, and emits
    /// target/ci/ci-plan.json plus an optional GitHub step summary.
    CiPlan {
        /// Base SHA (defaults to merge-base with origin/main).
        #[arg(long)]
        base: Option<String>,
        /// Head SHA (defaults to HEAD).
        #[arg(long)]
        head: Option<String>,
        /// Comma-separated label names.
        #[arg(long, default_value = "")]
        labels: String,
        /// Output JSON path.
        #[arg(long, default_value = "target/ci/ci-plan.json")]
        json_out: String,
        /// Path to append a Markdown step summary (typically $GITHUB_STEP_SUMMARY).
        #[arg(long)]
        github_summary: Option<String>,
        /// Path to whitelist TOML.
        #[arg(long, default_value = "policy/ci-lane-whitelist.toml")]
        whitelist: String,
        /// Path to risk-packs TOML.
        #[arg(long, default_value = "policy/ci-risk-packs.toml")]
        risk_packs: String,
        /// Fail when the plan exceeds the hard ceiling without an override label.
        #[arg(long)]
        enforce_hard_ceiling: bool,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum OutputFormat {
    Markdown,
    Json,
    Console,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum Grammar {
    Arithmetic,
    Javascript,
    Rust,
    Python,
    C,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum ProfileType {
    Cpu,
    Memory,
}

impl From<ProfileType> for profile::ProfileType {
    fn from(pt: ProfileType) -> Self {
        match pt {
            ProfileType::Cpu => profile::ProfileType::Cpu,
            ProfileType::Memory => profile::ProfileType::Memory,
        }
    }
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum ProfileGrammar {
    Python,
    Javascript,
    Arithmetic,
}

impl From<ProfileGrammar> for profile::ProfileGrammar {
    fn from(pg: ProfileGrammar) -> Self {
        match pg {
            ProfileGrammar::Python => profile::ProfileGrammar::Python,
            ProfileGrammar::Javascript => profile::ProfileGrammar::Javascript,
            ProfileGrammar::Arithmetic => profile::ProfileGrammar::Arithmetic,
        }
    }
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum FixtureSize {
    Small,
    Medium,
    Large,
}

impl From<FixtureSize> for profile::FixtureSize {
    fn from(fs: FixtureSize) -> Self {
        match fs {
            FixtureSize::Small => profile::FixtureSize::Small,
            FixtureSize::Medium => profile::FixtureSize::Medium,
            FixtureSize::Large => profile::FixtureSize::Large,
        }
    }
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum PerfReceiptProfile {
    /// Arithmetic and CLI startup (schema 1).
    ProductSmoke,
    /// Add generated GLR, recovery, projections, query and table generation (schema 2).
    ProductPaths,
}

impl From<PerfReceiptProfile> for perf_receipt::Profile {
    fn from(profile: PerfReceiptProfile) -> Self {
        match profile {
            PerfReceiptProfile::ProductSmoke => perf_receipt::Profile::ProductSmoke,
            PerfReceiptProfile::ProductPaths => perf_receipt::Profile::ProductPaths,
        }
    }
}

impl Grammar {
    fn name(&self) -> &'static str {
        match self {
            Grammar::Arithmetic => "arithmetic",
            Grammar::Javascript => "javascript",
            Grammar::Rust => "rust",
            Grammar::Python => "python",
            Grammar::C => "c",
        }
    }

    fn repo_url(&self) -> Option<&'static str> {
        match self {
            Grammar::Arithmetic => None, // Local example
            Grammar::Javascript => Some("https://github.com/tree-sitter/tree-sitter-javascript"),
            Grammar::Rust => Some("https://github.com/tree-sitter/tree-sitter-rust"),
            Grammar::Python => Some("https://github.com/tree-sitter/tree-sitter-python"),
            Grammar::C => Some("https://github.com/tree-sitter/tree-sitter-c"),
        }
    }
}

#[derive(Subcommand)]
enum ProofAction {
    /// Run the stable canary (or --command) and write ProofReceipt JSON +
    /// raw log. Mirrors `--receipt-out` idiom: --ledger selects the receipt
    /// JSON path, defaulting to <out>/proof-receipt.json.
    Run {
        /// Fresh attempt directory for proof-receipt.json and raw-output.log.
        #[arg(long)]
        out: std::path::PathBuf,
        /// Unused receipt JSON path (defaults to <out>/proof-receipt.json).
        #[arg(long)]
        ledger: Option<std::path::PathBuf>,
        /// Override the exercised `cargo test ...` command. Uncaptured runs retain diagnostics and use libtest --logfile for named outcomes.
        /// Captured runs require complete libtest stdout outcomes.
        #[arg(long)]
        command: Option<String>,
    },
    /// Execute a group of package-wide support commands or recheck its saved outputs.
    PackageWide {
        /// Group to select. "all" runs every group in sequence and can take a long time.
        #[arg(long, value_parser = proof::package_wide::group_names())]
        group: String,
        /// New results directory outside the checkout, or the existing directory for --check.
        #[arg(long)]
        out: std::path::PathBuf,
        /// Check the saved rows against this clean revision and rustc without running tests.
        #[arg(long)]
        check: bool,
    },
    /// Re-check a saved attempt, not the outcome of a newer run.
    Validate {
        /// Require a pre-run inventory of selected ignored IDs for each executable.
        #[arg(long)]
        require_ignore_intent: bool,
        /// Receipt JSON path.
        #[arg(long)]
        receipt: Option<std::path::PathBuf>,
        /// Alias of --receipt.
        #[arg(long)]
        ledger: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum QueueAdmissionAction {
    /// Emit a deterministic admission record binding H to proof/review evidence.
    Emit {
        #[arg(long)]
        repository: String,
        #[arg(long)]
        pr: u64,
        #[arg(long)]
        head: String,
        #[arg(long = "scope-issue")]
        scope_issues: Vec<u64>,
        #[arg(long)]
        acceptance_ref: Option<String>,
        #[arg(long)]
        proof_command: String,
        #[arg(long)]
        proof_summary: String,
        #[arg(long)]
        proof_ref: String,
        #[arg(long)]
        proof_digest: Option<String>,
        #[arg(long)]
        proof_file: Option<std::path::PathBuf>,
        #[arg(long)]
        reviewer: String,
        #[arg(long, value_enum, default_value = "approved")]
        verdict: ReviewVerdictArg,
        #[arg(long)]
        findings_ref: String,
        #[arg(long)]
        requester: String,
        #[arg(long)]
        integration_sha: Option<String>,
        #[arg(long = "group-pr")]
        group_prs: Vec<u64>,
        #[arg(long)]
        decided_at: Option<String>,
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Validate a record against live PR state from a fixture JSON (offline seam).
    Validate {
        #[arg(long)]
        record: std::path::PathBuf,
        #[arg(long)]
        live: std::path::PathBuf,
    },
    /// Revoke/withdraw a record; validation then fails closed.
    Revoke {
        #[arg(long)]
        record: std::path::PathBuf,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        at: Option<String>,
        #[arg(long)]
        withdraw: bool,
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum ReviewVerdictArg {
    Approved,
    ChangesRequested,
    Commented,
}
impl From<ReviewVerdictArg> for queue_admission::ReviewVerdict {
    fn from(v: ReviewVerdictArg) -> Self {
        match v {
            ReviewVerdictArg::Approved => queue_admission::ReviewVerdict::Approved,
            ReviewVerdictArg::ChangesRequested => queue_admission::ReviewVerdict::ChangesRequested,
            ReviewVerdictArg::Commented => queue_admission::ReviewVerdict::Commented,
        }
    }
}

/// Stack for the worker thread that runs the CLI (#1098).
///
/// Windows reserves only 1 MiB for the main thread. The clap-derived
/// `Commands` dispatch uses a large fraction of that in debug builds, so
/// `verify-local-release-install --dry-run` could overflow the main stack
/// before printing its plan. Running the real entry point on a spawned
/// thread with an explicit large stack removes that ceiling regardless of
/// the PE stack reserve.
const CLI_WORKER_STACK_SIZE: usize = 8 * 1024 * 1024;

fn main() -> Result<()> {
    // The native job's bootstrap must run in this executable, before clap
    // or the CLI worker gets to see its private handle arguments.
    #[cfg(windows)]
    if let Some(result) = runner_windows::bootstrap_if_requested() {
        std::process::exit(result? as i32);
    }
    let result = run_worker();
    #[cfg(any(target_os = "linux", windows))]
    if let Err(error) = &result {
        local_release_capture::relay_cancellation(error);
    }
    result
}

fn run_worker() -> Result<()> {
    match std::thread::Builder::new()
        .name("xtask-cli".to_string())
        .stack_size(CLI_WORKER_STACK_SIZE)
        .spawn(run_cli)
    {
        Ok(handle) => match handle.join() {
            Ok(result) => result,
            Err(payload) => std::panic::resume_unwind(payload),
        },
        // Fall back to running inline if the worker cannot be spawned.
        Err(_) => run_cli(),
    }
}

fn run_cli() -> Result<()> {
    let cli = Cli::parse();
    let sh = Shell::new()?;

    match cli.command {
        Commands::Doctor => {
            doctor::run()?;
        }
        Commands::Badges { check } => {
            badges::run(check)?;
        }
        Commands::RiprPr { check } => {
            ripr::run_pr(check)?;
        }
        Commands::RiprReviewComments { check } => {
            ripr::run_review_comments(check)?;
        }
        Commands::GenerateGolden { grammar, force } => {
            golden::generate_golden(&sh, grammar, force)?;
        }
        Commands::DiffGolden { grammar, verbose } => {
            golden::diff_golden(&sh, grammar, verbose)?;
        }
        Commands::UpdateGolden { grammar } => {
            golden::update_golden(&sh, grammar)?;
        }
        Commands::TestGolden { verbose } => {
            golden::test_all_golden(&sh, verbose)?;
        }
        Commands::DownloadCorpus { target } => {
            corpus::download_corpus(std::path::Path::new(&target))?;
        }
        Commands::TestCorpus { corpus, output } => {
            let runner = corpus::CorpusRunner::new(corpus.into(), output.into());
            let results = runner.run_all()?;
            println!(
                "\nCorpus test complete: {:.1}% pass rate",
                results.pass_rate
            );
        }
        Commands::TestGrammar { grammar, corpus } => {
            let runner = corpus::CorpusRunner::new(corpus.into(), "./target/corpus-results".into());
            let result = runner.test_grammar(&grammar)?;
            println!("Grammar {} status: {:?}", grammar, result.status);
        }
        Commands::DashboardData { input, output } => {
            dashboard::generate_dashboard_data(
                std::path::Path::new(&input),
                std::path::Path::new(&output),
            )?;
        }
        Commands::InitDashboard { dir } => {
            dashboard::init_dashboard(std::path::Path::new(&dir))?;
        }
        Commands::TestGrammars { format: _ } => {
            test_grammars::run_corpus_tests()?;
        }
        Commands::TestLocal => {
            test_local_grammars::test_local_grammars()?;
        }
        Commands::TestPureRust { grammar, verbose } => {
            test_grammars::test_pure_rust(&sh, grammar, verbose)?;
        }
        Commands::Bench {
            save_baseline,
            baseline_name,
        } => {
            bench::run_benchmarks(&sh, save_baseline, baseline_name)?;
        }
        Commands::Profile {
            profile_type,
            grammar,
            size,
            json,
        } => {
            profile::profile(&sh, profile_type.into(), grammar.into(), size.into(), json)?;
        }
        Commands::SaveBaseline { version } => {
            baseline::save_baseline(&proof::workspace_root()?, &version)?;
        }
        Commands::CompareBaseline {
            baseline_version,
            threshold,
        } => {
            baseline::compare_baseline(&proof::workspace_root()?, &baseline_version, threshold)?;
        }
        Commands::PerfReceipt {
            profile,
            run,
            output,
            runner_class,
            iterations,
            warmup,
            compare,
        } => {
            perf_receipt::run(
                profile.into(),
                &perf_receipt::RunOptions {
                    run,
                    output,
                    runner_class,
                    iterations,
                    warmup,
                    compare,
                },
            )?;
        }
        Commands::Lint {
            fix,
            changed_only,
            since,
            fast,
            clippy_args,
        } => {
            lint::lint(&sh, fix, changed_only, since, fast, clippy_args)?;
        }
        Commands::GenerateFixtures { output, force } => {
            fixtures::generate_fixtures(&sh, &output, force)?;
        }
        Commands::CheckDebugBlocks {
            fix,
            changed_only,
            since,
            files,
        } => {
            debug_blocks::run(debug_blocks::DebugBlockOptions {
                fix,
                changed_only,
                since,
                files: files.into_iter().map(Into::into).collect(),
            })?;
        }
        Commands::CheckNoMangle { files } => {
            no_mangle::run(files.into_iter().map(Into::into).collect())?;
        }
        Commands::CheckGotoIndexing { files } => {
            goto_indexing::run(files.into_iter().map(Into::into).collect())?;
        }
        Commands::ValidateFixtures { dir } => {
            fixtures::validate_only(&sh, &dir)?;
        }
        Commands::FixturesInfo { dir } => {
            fixtures::info_fixtures(&dir)?;
        }
        Commands::CheckNoPanicFamily { mode } => {
            let mode = policy::no_panic::CheckMode::parse(&mode)?;
            policy::no_panic::run_check(mode)?;
        }
        Commands::NoPanicPropose { baseline } => {
            policy::no_panic::run_propose(baseline)?;
        }
        Commands::GenerateNoPanicCeiling => {
            policy::no_panic::run_generate_ceiling()?;
        }
        Commands::NoPanicClassifyLog { log } => {
            policy::no_panic::run_classify_log(&log)?;
        }
        Commands::CheckFilePolicy { mode } => {
            let mode = policy::Mode::parse(&mode)?;
            policy::file_policy::run_check(mode)?;
        }
        Commands::CheckLintPolicy { mode } => {
            let mode = policy::Mode::parse(&mode)?;
            policy::lint_policy::run_check(mode)?;
        }
        Commands::PolicyReport => {
            policy::report::run()?;
        }
        Commands::CheckPublishStance => policy::package_boundary::check_publish_stance()?,
        Commands::CheckPackageBoundary { mode, release_gate } => {
            let mode = policy::Mode::parse(&mode)?;
            policy::package_boundary::run_check(mode, release_gate)?;
        }
        Commands::GenerateReleaseGraph => {
            release_graph::run_generate()?;
        }
        Commands::CheckReleaseGraph => {
            release_graph::run_check()?;
        }
        Commands::CheckPublishable { crate_name } => {
            release_graph::check_publishable(crate_name.as_deref())?
        }
        Commands::PrintReleaseGraph {
            from_workspace,
            describe,
        } => {
            release_graph::run_print(from_workspace, describe)?;
        }
        Commands::VerifyLocalReleaseInstall {
            version,
            cli_crate,
            bin,
            dry_run,
            receipt_out,
            artifacts_out,
        } => {
            local_release_install::run(
                &version,
                &cli_crate,
                &bin,
                dry_run,
                receipt_out.as_deref(),
                artifacts_out.as_deref(),
            )?;
        }
        Commands::VerifyCratesIoInstall {
            crate_name,
            bin,
            version,
            locked,
            dry_run,
        } => {
            publish_install::run(&crate_name, &bin, version.as_deref(), locked, dry_run)?;
        }
        Commands::CheckCiLaneWhitelist { mode } => {
            let mode = policy::Mode::parse(&mode)?;
            policy::ci_lane_whitelist::run_check(mode)?;
        }
        Commands::CheckDocArtifacts { mode } => {
            policy::doc_artifacts::run(&mode)?;
        }
        Commands::CheckSpecSystem { mode } => {
            policy::spec_system::run(&mode)?;
        }
        Commands::QueueAdmission { action } => match *action {
            QueueAdmissionAction::Emit {
                repository,
                pr,
                head,
                scope_issues,
                acceptance_ref,
                proof_command,
                proof_summary,
                proof_ref,
                proof_digest,
                proof_file,
                reviewer,
                verdict,
                findings_ref,
                requester,
                integration_sha,
                group_prs,
                decided_at,
                out,
            } => {
                queue_admission::run_emit(queue_admission::EmitArgs {
                    repository,
                    pr,
                    head,
                    scope_issues,
                    acceptance_ref,
                    proof_command,
                    proof_summary,
                    proof_ref,
                    proof_digest,
                    proof_file,
                    reviewer,
                    verdict: verdict.into(),
                    findings_ref,
                    requester,
                    integration_sha,
                    group_prs,
                    decided_at,
                    out,
                })?;
            }
            QueueAdmissionAction::Validate { record, live } => {
                queue_admission::run_validate(&record, &live)?
            }
            QueueAdmissionAction::Revoke {
                record,
                reason,
                at,
                withdraw,
                out,
            } => queue_admission::run_revoke(&record, &reason, at, withdraw, out.as_deref())?,
        },
        Commands::Proof { action } => match *action {
            ProofAction::Run {
                out,
                ledger,
                command,
            } => {
                let written =
                    proof::run_stable_canary(&out, ledger.as_deref(), command.as_deref())?;
                println!("proof receipt: {}", written.display());
            }
            ProofAction::PackageWide { group, out, check } => {
                proof::package_wide::run(&group, &out, check)?;
            }
            ProofAction::Validate {
                receipt,
                ledger,
                require_ignore_intent,
            } => {
                let path = receipt
                    .or(ledger)
                    .ok_or_else(|| anyhow::anyhow!("--receipt (or --ledger) is required"))?;
                if require_ignore_intent {
                    proof::validate_receipt_with_mode(&path, true)?;
                    println!(
                        "proof receipt valid with listed ignore intent: {}",
                        path.display()
                    );
                } else {
                    proof::validate_receipt_file(&path)?;
                    println!("proof receipt valid: {}", path.display());
                }
            }
        },
        Commands::PromotionPacket {
            source,
            public_target,
            version,
            output,
            check,
            receipts,
        } => {
            promotion_packet::run(promotion_packet::PacketArgs {
                source,
                public_target,
                version,
                output,
                check,
                receipts,
            })?;
        }
        Commands::ApiInventory { check, output } => {
            release_api::run(&policy::workspace_root()?, output, check)?;
        }
        Commands::ApiSnapshot {
            profile,
            all_profiles,
            output,
            check,
            classification,
        } => {
            let root = policy::workspace_root()?;
            if classification {
                api_facade::check(&root)?;
            } else if all_profiles {
                api_snapshot::check_all(&root)?;
            } else {
                api_snapshot::run(
                    &root,
                    api_snapshot::Profile::parse(&profile)?,
                    output,
                    check,
                )?;
            }
        }
        Commands::CiPlan {
            base,
            head,
            labels,
            json_out,
            github_summary,
            whitelist,
            risk_packs,
            enforce_hard_ceiling,
        } => {
            let workspace_root = policy::workspace_root()?;
            let labels_vec: Vec<String> = labels
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let github_summary = github_summary
                .map(std::path::PathBuf::from)
                .or_else(|| std::env::var("GITHUB_STEP_SUMMARY").ok().map(Into::into));
            let args = ci_plan::PlanArgs {
                workspace_root: workspace_root.clone(),
                base,
                head,
                labels: labels_vec,
                whitelist_path: workspace_root.join(whitelist),
                risk_packs_path: workspace_root.join(risk_packs),
                json_out: workspace_root.join(json_out),
                github_summary,
                enforce_hard_ceiling,
            };
            ci_plan::run(args)?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::CLI_WORKER_STACK_SIZE;

    #[test]
    fn cli_worker_stack_is_well_above_windows_main_thread_default() {
        // Windows reserves 1 MiB for the main thread (#1098). The worker
        // stack must stay a large multiple of that so clap dispatch and
        // the release-install dry-run cannot overflow it.
        const { assert!(CLI_WORKER_STACK_SIZE >= 8 * 1024 * 1024) }
    }

    #[test]
    fn cli_worker_thread_runs_with_configured_stack() {
        let handle = std::thread::Builder::new()
            .name("xtask-cli-test".to_string())
            .stack_size(CLI_WORKER_STACK_SIZE)
            .spawn(|| 42)
            .expect("spawn cli worker");
        assert_eq!(handle.join().expect("join cli worker"), 42);
    }
}
