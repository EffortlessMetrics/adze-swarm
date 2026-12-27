//! Core implementation of governance matrix snapshots and profile-aware matrix composition.
//!
//! Profile-aware rendering lives in the [`reporting`] owner module and
//! machine-readable status output lives in the [`status`] owner module.

#![forbid(unsafe_op_in_unsafe_fn)]
#![cfg_attr(feature = "strict_api", deny(unreachable_pub))]
#![cfg_attr(not(feature = "strict_api"), warn(unreachable_pub))]
#![cfg_attr(feature = "strict_docs", deny(missing_docs))]
#![cfg_attr(not(feature = "strict_docs"), allow(missing_docs))]

pub use feature_policy::{
    CONFLICTS_REQUIRE_GLR_MESSAGE, ParserBackend, ParserBackendSelection, ParserFeatureProfile,
};
pub use grid::{
    BddPhase, BddScenario, BddScenarioStatus, GLR_CONFLICT_PRESERVATION_GRID, bdd_progress,
    bdd_progress_report,
};
pub use reporting::{
    bdd_progress_report_with_profile, bdd_progress_status_line, describe_backend_for_conflicts,
};
pub use runtime::{
    bdd_governance_matrix_for_profile, bdd_governance_matrix_for_runtime,
    bdd_governance_matrix_for_runtime2, bdd_progress_report_for_profile,
    bdd_progress_report_with_profile_runtime, bdd_progress_status_line_for_profile,
    parser_feature_profile_for_runtime, parser_feature_profile_for_runtime2,
    resolve_backend_for_profile,
};
pub use status::GLR_CONFLICT_FALLBACK;

/// Parser backend feature-profile contracts owned by BDD governance.
pub mod feature_policy;

/// BDD scenario grid and progress-reporting contracts.
pub mod grid;

/// Profile-aware report/status rendering for BDD governance tracking.
pub mod reporting;

/// Runtime-oriented profile composition and BDD governance report helpers.
pub mod runtime;

/// Machine-readable status output and backend descriptions.
pub mod status;

/// Snapshot of governance progress for one phase and feature profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BddGovernanceSnapshot {
    /// The phase being evaluated.
    pub phase: BddPhase,
    /// Number of implemented scenarios.
    pub implemented: usize,
    /// Total number of scenarios in the slice.
    pub total: usize,
    /// The active parser feature profile used to interpret behavior.
    pub profile: ParserFeatureProfile,
}

impl BddGovernanceSnapshot {
    /// Returns true when all scenarios for this phase are implemented.
    pub const fn is_fully_implemented(self) -> bool {
        self.implemented == self.total
    }

    /// Convenience helper to expose the active non-conflict backend.
    pub const fn non_conflict_backend(self) -> ParserBackend {
        self.profile.resolve_backend(false)
    }
}

/// Typed composition of a BDD scenario grid and a parser feature profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BddGovernanceMatrix {
    /// BDD phase being evaluated.
    pub phase: BddPhase,
    /// Active parser feature profile for this build.
    pub profile: ParserFeatureProfile,
    /// Scenario source used for reporting.
    pub scenarios: &'static [BddScenario],
}

impl BddGovernanceMatrix {
    /// Construct a matrix view from an explicit scenario slice.
    pub const fn new(
        phase: BddPhase,
        profile: ParserFeatureProfile,
        scenarios: &'static [BddScenario],
    ) -> Self {
        Self {
            phase,
            profile,
            scenarios,
        }
    }

    /// Construct the canonical matrix for conflict-preservation development.
    pub const fn standard(profile: ParserFeatureProfile) -> Self {
        Self {
            phase: BddPhase::Core,
            profile,
            scenarios: GLR_CONFLICT_PRESERVATION_GRID,
        }
    }

    /// Build a full snapshot for the configured matrix.
    pub fn snapshot(self) -> BddGovernanceSnapshot {
        bdd_governance_snapshot(self.phase, self.scenarios, self.profile)
    }

    /// Render a profile-aware progress report for the configured matrix.
    pub fn report(self, phase_title: &str) -> String {
        bdd_progress_report_with_profile(self.phase, self.scenarios, phase_title, self.profile)
    }

    /// Render a compact status line for the configured matrix.
    pub fn status_line(self) -> String {
        bdd_progress_status_line(self.phase, self.scenarios, self.profile)
    }

    /// Returns true when all scenarios in the matrix are implemented.
    pub fn is_fully_implemented(self) -> bool {
        self.snapshot().is_fully_implemented()
    }
}

/// Build a compact governance snapshot for a phase.
pub fn bdd_governance_snapshot(
    phase: BddPhase,
    scenarios: &[BddScenario],
    profile: ParserFeatureProfile,
) -> BddGovernanceSnapshot {
    let (implemented, total) = bdd_progress(phase, scenarios);
    BddGovernanceSnapshot {
        phase,
        implemented,
        total,
        profile,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_reports_expected_counts() {
        let snapshot = bdd_governance_snapshot(
            BddPhase::Core,
            GLR_CONFLICT_PRESERVATION_GRID,
            ParserFeatureProfile::current(),
        );
        assert_eq!(snapshot.implemented, 6);
        assert_eq!(snapshot.total, GLR_CONFLICT_PRESERVATION_GRID.len());
        assert_eq!(snapshot.phase, BddPhase::Core);
    }

    #[test]
    fn status_line_stable_shape() {
        let profile = ParserFeatureProfile {
            pure_rust: false,
            tree_sitter_standard: true,
            tree_sitter_c2rust: false,
            glr: false,
        };

        let status =
            bdd_progress_status_line(BddPhase::Runtime, GLR_CONFLICT_PRESERVATION_GRID, profile);
        assert!(status.starts_with("runtime:"));
        assert!(status.contains("tree-sitter C runtime"));
        assert!(status.contains("tree-sitter-standard"));
    }

    #[test]
    fn report_with_profile_is_annotated() {
        let profile = ParserFeatureProfile::current();
        let report = bdd_progress_report_with_profile(
            BddPhase::Runtime,
            GLR_CONFLICT_PRESERVATION_GRID,
            "Runtime",
            profile,
        );

        assert!(report.contains("Feature profile:"));
        assert!(report.contains("Non-conflict backend:"));
        assert!(report.contains("Conflict grammars:"));
        assert!(report.contains("Governance progress:"));
    }

    #[test]
    fn matrix_adapter_stable_api() {
        let matrix = BddGovernanceMatrix::standard(ParserFeatureProfile::current());
        assert_eq!(matrix.phase, BddPhase::Core);
        assert!(
            matrix
                .report("Core")
                .contains("=== BDD Scenario Progress Summary ===")
        );
        assert!(matrix.status_line().starts_with("core:"));
    }
}
