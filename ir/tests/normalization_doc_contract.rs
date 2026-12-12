//! #983: the symbol-normalization explanation must describe the code as
//! it is. This contract fails when the page drifts back into claiming
//! behavior the implementation does not have.

use std::path::Path;

fn normalization_doc() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("docs")
        .join("explanations")
        .join("symbol-normalization.md");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn doc_does_not_claim_fallible_normalize_or_mutating_compute() {
    let doc = normalization_doc();
    assert!(
        !doc.replace("try_normalize()?", "").contains("normalize()?"),
        "normalize() returns Vec<Rule>, not a Result"
    );
    assert!(
        !doc.contains("compute(&mut grammar)"),
        "FirstFollowSets::compute takes &Grammar and clones internally"
    );
}

#[test]
fn doc_explains_helper_allocation_and_production_identity() {
    let doc = normalization_doc();
    for claim in [
        "reserves `SymbolId(0)` for EOF",
        "lowest free nonzero ID",
        "Helper symbols do not receive entries in `Grammar::rule_names`",
        "Each helper alternative gets a fresh `ProductionId`",
        "Rules with compatible field and alias metadata may share a production slot",
        "builder calls `refresh_production_ids()`",
        "Normalization rebuilds the same map after expansion",
        "`Sequence` flattens inline without allocating a helper",
    ] {
        assert!(
            doc.contains(claim),
            "missing normalization contract: {claim}"
        );
    }
    for stale in [
        "max_rule_lhs + 1000",
        "every helper rule is created with `ProductionId(0)`",
        "with equivalent accepted language",
        "Generated parser behavior is identical",
        "get generated rule names",
    ] {
        assert!(
            !doc.contains(stale),
            "superseded normalization claim: {stale}"
        );
    }
}

#[test]
fn doc_states_exact_signatures_and_error_behavior() {
    let doc = normalization_doc();
    for claim in [
        "`try_normalize(&mut self) -> Result<Vec<Rule>, GrammarError>`",
        "`Grammar::normalize(&mut self) -> Vec<Rule>`",
        "panics if it returns an error",
        "`AliasOnExpandedSequence`",
        "compute(&Grammar)",
        "compute_normalized(&mut Grammar)",
        "Equivalence of generated parsers requires separate evidence",
    ] {
        assert!(
            doc.contains(claim),
            "missing API or evidence boundary: {claim}"
        );
    }
}

#[test]
fn doc_links_tracked_defects_and_repairs() {
    let doc = normalization_doc();
    for issue in ["978", "980", "981", "982", "1059", "1060"] {
        assert!(
            doc.contains(&format!("issues/{issue}")),
            "doc must link issue #{issue}"
        );
    }
}
