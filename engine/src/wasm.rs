//! The WebAssembly part of the C interface, as in a build of Tree-sitter
//! without that feature: there is no store, and no language comes from one.

use crate::abi::TSLanguage;
use crate::parser::TSParser;
use std::ffi::{c_char, c_void};
use std::ptr::{null, null_mut};

/// `TSWasmError`.
#[repr(C)]
pub struct TSWasmError {
    /// `TSWasmErrorKind`.
    pub kind: u32,
    /// A text that the caller frees.
    pub message: *mut c_char,
}

const KIND_INSTANTIATE: u32 = 3;

unsafe fn refuse(error: *mut TSWasmError) {
    if error.is_null() {
        return;
    }
    let message = crate::alloc_c::c_string(b"this build has no WebAssembly support");
    // SAFETY: the caller has a place for the error.
    unsafe {
        error.write(TSWasmError {
            kind: KIND_INSTANTIATE,
            message,
        });
    }
}

/// `ts_wasm_store_new`. Always null, with an error.
///
/// # Safety
///
/// `error` is null or can be written to.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_wasm_store_new(
    _engine: *mut c_void,
    error: *mut TSWasmError,
) -> *mut c_void {
    // SAFETY: see above.
    unsafe { refuse(error) };
    null_mut()
}

/// `ts_wasm_store_delete`. Does nothing.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub extern "C" fn ts_wasm_store_delete(_store: *mut c_void) {}

/// `ts_wasm_store_load_language`. Always null, with an error.
///
/// # Safety
///
/// `error` is null or can be written to.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_wasm_store_load_language(
    _store: *mut c_void,
    _name: *const c_char,
    _wasm: *const c_char,
    _wasm_len: u32,
    error: *mut TSWasmError,
) -> *const TSLanguage {
    // SAFETY: see above.
    unsafe { refuse(error) };
    null()
}

/// `ts_wasm_store_language_count`. Always zero.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub extern "C" fn ts_wasm_store_language_count(_store: *const c_void) -> usize {
    0
}

/// `ts_language_is_wasm`. Always false.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub extern "C" fn ts_language_is_wasm(_language: *const TSLanguage) -> bool {
    false
}

/// `ts_parser_set_wasm_store`. Does nothing.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub extern "C" fn ts_parser_set_wasm_store(_parser: *mut TSParser, _store: *mut c_void) {}

/// `ts_parser_take_wasm_store`. Always null.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub extern "C" fn ts_parser_take_wasm_store(_parser: *mut TSParser) -> *mut c_void {
    null_mut()
}
