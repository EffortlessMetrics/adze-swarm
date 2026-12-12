#![no_main]

use adze::ParserBackend;
use adze::parser_selection::ParserBackendSelection::{Backend, ConflictsRequireGlr};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some(first) = data.first() else { return };
    let has_conflicts = first & 1 == 0;
    let expected = match (
        cfg!(feature = "glr"),
        cfg!(feature = "pure-rust"),
        has_conflicts,
    ) {
        (true, _, _) => Backend(ParserBackend::GLR),
        (false, true, true) => ConflictsRequireGlr,
        (false, true, false) => Backend(ParserBackend::PureRust),
        (false, false, _) => Backend(ParserBackend::TreeSitter),
    };
    // libFuzzer treats panics as crashes, even when the caller tries to
    // catch them. Check the typed refusal and exercise select on successes.
    assert_eq!(ParserBackend::select_contract(has_conflicts), expected);
    if let Backend(backend) = expected {
        assert_eq!(ParserBackend::select(has_conflicts), backend);
    }
});
