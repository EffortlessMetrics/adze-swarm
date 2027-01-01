//! Compile-time API contract tests using trybuild
//!
//! These tests ensure that ParseTable and other core types enforce their required fields
//! at compile time, preventing regression of critical ABI contracts.

// One test for both files. trybuild uses the same build folder for every test
// here, and its lock on the folder expires when a busy machine delays the
// holder. nextest would run two tests at once, in processes of their own.
#[test]
fn parse_table_requires_its_fields() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/fixtures/missing_index_to_symbol.rs");
    t.compile_fail("tests/fixtures/missing_parse_table_fields.rs");
}
