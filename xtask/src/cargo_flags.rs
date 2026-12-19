//! Shared `cargo test` flag classifier for static proof screening (#1058).
//!
//! Both the executed runner and the static screen use the discrete flag
//! table and occurrence limits below. They still parse commands separately.
//! Recognizing a flag does not establish compiled selection.
//!
//! The executed runner additionally accepts `--flag=value` forms of the
//! supported value flags below. The static validator conservatively rejects
//! unknown Cargo tokens. After `--`, the static validator screens only
//! `--exact` and display-only `--nocapture`; all other harness arguments are
//! quarantined rather than ignored. Neither classification nor historical
//! enumeration is a current-candidate execution receipt.

/// Human-readable summary of the supported selectors, kept identical to the
/// executed runner's `UnsupportedFlag` message.
pub const SUPPORTED_SUMMARY: &str =
    "-p/--package, --manifest-path, --features, --test, --lib, --profile";

/// Value flags selecting a supported compiled set: `-p`/`--package`,
/// `--manifest-path`, `--features`, `--test`, `--profile`.
pub const SUPPORTED_VALUE_FLAGS: &[&str] = &[
    "-p",
    "--package",
    "--manifest-path",
    "--features",
    "--test",
    "--profile",
];

/// Boolean flag selecting a supported compiled set: `--lib`.
pub const SUPPORTED_BOOL_FLAGS: &[&str] = &["--lib"];

/// Harness-only selector with no libtest executable: doctests need an
/// explicit adapter, so this is reported as `UNSUPPORTED[harness]`, never
/// silently accepted.
pub const HARNESS_ONLY_FLAG: &str = "--doc";

/// Target selectors the executed runner rejects: they would change what
/// Cargo builds/selects while a receipt still claimed the narrower supported
/// selection above.
pub const REJECTED_TARGET_SELECTORS: &[&str] = &[
    "--bin",
    "--bins",
    "--tests",
    "--examples",
    "--example",
    "--benches",
    "--bench",
    "--all-targets",
];

/// Profile/feature shortcuts the executed runner rejects, for the same
/// selection-narrowness reason.
pub const REJECTED_PROFILE_SHORTCUTS: &[&str] =
    &["--release", "--all-features", "--no-default-features"];

/// Whether a discrete flag token selects a supported compiled set.
pub fn is_supported_flag(flag: &str) -> bool {
    SUPPORTED_VALUE_FLAGS.contains(&flag) || SUPPORTED_BOOL_FLAGS.contains(&flag)
}

/// Whether a discrete flag token is rejected by name by the executed runner.
pub fn is_rejected_flag(flag: &str) -> bool {
    REJECTED_TARGET_SELECTORS.contains(&flag) || REJECTED_PROFILE_SHORTCUTS.contains(&flag)
}

/// Both proof parsers store one package, manifest, profile and explicit
/// target. Refuse a second selector before it can erase the first. Features
/// accumulate and are intentionally exempt. Only pass flags, never values.
#[derive(Default)]
pub struct SelectorUse {
    package: bool,
    manifest: bool,
    profile: bool,
    target: bool,
    exact: bool,
    nocapture: bool,
}

impl SelectorUse {
    /// Record one occurrence. The caller handles unsupported spellings and
    /// the distinction between Cargo flags and post-`--` harness arguments.
    pub fn record(&mut self, token: &str) -> Result<(), &'static str> {
        let flag = token.split_once('=').map_or(token, |(flag, _)| flag);
        let (seen, reason) = match flag {
            "-p" | "--package" => (&mut self.package, "only one -p/--package per proof"),
            "--manifest-path" => (&mut self.manifest, "only one --manifest-path per proof"),
            "--profile" => (&mut self.profile, "only one --profile per proof"),
            "--lib" | "--test" => (
                &mut self.target,
                "only one target per proof (--lib or --test)",
            ),
            "--exact" => (&mut self.exact, "only one --exact per proof"),
            "--nocapture" => (&mut self.nocapture, "only one --nocapture per proof"),
            _ => return Ok(()),
        };
        if *seen {
            return Err(reason);
        }
        *seen = true;
        Ok(())
    }
}
