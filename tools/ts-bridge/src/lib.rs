pub mod extract;
pub mod ffi;
pub mod schema;

pub use extract::{extract, extract_language};
pub use schema::*;

/// Borrow the JSON grammar linked into this binary.
#[cfg(feature = "with-grammars")]
pub fn json_language() -> anyhow::Result<ffi::SafeLang<'static>> {
    // SAFETY: The linked grammar owns its immutable language for the
    // lifetime of the process. Only the opaque result pointer is cast.
    unsafe { ffi::SafeLang::from_raw(tree_sitter_json::LANGUAGE.into_raw()().cast()) }
}

/// Return the ABI version of the Adze Tree-sitter bridge.
// SAFETY: This is the bridge's sole definition of its version entry point.
// Its C ABI takes no arguments and returns a fixed-width unsigned integer.
#[unsafe(no_mangle)]
pub extern "C" fn rs_ts_bridge_version() -> u32 {
    1
}
