//! Expand the public trace macro in a caller with its own macros of the same names.

use std::cell::Cell;

#[test]
fn trace_uses_its_own_helpers_and_evaluates_arguments_only_when_enabled() {
    // The caller's macros accept no arguments. Resolving any helper here
    // instead of in the defining crate must cause a compile error.
    macro_rules! debug_trace {
        () => {
            1
        };
    }
    macro_rules! eprintln {
        () => {
            2
        };
    }
    macro_rules! format {
        () => {
            3
        };
    }
    assert_eq!((debug_trace!(), eprintln!(), format!()), (1, 2, 3));

    let calls = Cell::new(0_usize);
    adze_glr_core::glr_trace!("decision {}", {
        calls.set(calls.get() + 1);
        calls.get()
    });
    let enabled = cfg!(any(feature = "glr_trace", feature = "debug_glr"));
    assert_eq!(calls.get(), usize::from(enabled));
}
