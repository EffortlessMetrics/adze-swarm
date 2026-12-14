//! Admitted-side boundary witnesses for typed construction capacity (#985).
//!
//! The failing side of each builder domain is covered in
//! `compiler_integrity_1059_981.rs`. #985 also requires that the exact
//! highest supported count is admitted and stays deterministic, which the
//! failure-only witnesses do not pin.

use adze_ir::SymbolId;
use adze_ir::builder::GrammarBuilder;

/// `SymbolId(0)` is reserved for EOF, so the largest admitted symbol count is
/// 65_535 (ids `1..=u16::MAX`). Building that grammar twice must admit it and
/// allocate the same identities both times.
#[test]
fn test_builder_admits_exact_max_symbols_deterministically() {
    let build = || {
        let mut builder = GrammarBuilder::new("exact_max_symbols");
        for i in 1..=u32::from(u16::MAX) {
            builder = builder.token(&format!("TOKEN_{i}"), "a");
        }
        builder
            .try_build()
            .expect("65_535 distinct names fit the SymbolId domain with EOF reserved")
    };

    let first = build();
    let second = build();

    assert_eq!(first.tokens.len(), usize::from(u16::MAX));
    assert_eq!(second.tokens.len(), first.tokens.len());
    assert!(
        first.tokens.keys().all(|id| *id != SymbolId(0)),
        "allocation must never hand out the reserved EOF identity"
    );
    assert_eq!(first.tokens.keys().map(|id| id.0).min(), Some(1));
    assert_eq!(first.tokens.keys().map(|id| id.0).max(), Some(u16::MAX));
    assert_eq!(
        first.tokens.keys().map(|id| id.0).collect::<Vec<_>>(),
        second.tokens.keys().map(|id| id.0).collect::<Vec<_>>(),
        "identical valid input must allocate identical identities"
    );
}
