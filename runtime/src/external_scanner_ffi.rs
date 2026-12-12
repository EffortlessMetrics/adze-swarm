//! Byte-oriented C callback bridge for Adze external scanners.
//!
//! This interface uses Adze's callback table. A scanner compiled for a
//! different lexer layout needs its own adapter.
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

mod cursor;
pub use cursor::RustLexerAdapter;
use std::ffi::c_void;
use std::os::raw::{c_char, c_uint};

/// Create a new scanner instance
pub type CreateFn = extern "C" fn() -> *mut c_void;

/// Destroy a scanner instance
pub type DestroyFn = extern "C" fn(payload: *mut c_void);

/// Scan for external tokens
pub type ScanFn =
    extern "C" fn(payload: *mut c_void, lexer: *mut TSLexer, valid_symbols: *const bool) -> bool;

/// Serialize scanner state
pub type SerializeFn = extern "C" fn(payload: *mut c_void, buffer: *mut c_char) -> c_uint;

/// Deserialize scanner state
pub type DeserializeFn = extern "C" fn(payload: *mut c_void, buffer: *const c_char, length: c_uint);

/// Adze's byte-oriented lexer callbacks.
///
/// # Safety
/// Each callback requires a pointer to its original live table, paired with
/// the context installed by its creator. The adapter must be stationary,
/// exclusively borrowed for these serial calls, and alive until the final
/// callback returns. Never retain either pointer past the scan.
#[repr(C)]
pub struct TSLexer {
    /// Current lookahead character (0 if at end)
    pub lookahead: unsafe extern "C" fn(*mut TSLexer) -> u32,
    /// Advance to next character
    pub advance: unsafe extern "C" fn(*mut TSLexer, skip: bool),
    /// Mark the end of the current token
    pub mark_end: unsafe extern "C" fn(*mut TSLexer),
    /// Get the current column
    pub get_column: unsafe extern "C" fn(*mut TSLexer) -> u32,
    /// Check if the current byte starts an included range
    pub is_at_included_range_start: unsafe extern "C" fn(*const TSLexer) -> bool,
    /// EOF flag
    pub eof: unsafe extern "C" fn(*const TSLexer) -> bool,
    /// Context pointer for storing adapter
    pub context: *mut c_void,
    /// Result symbol to set
    pub result_symbol: u16,
}

/// Friendly name for [`TSLexer`]; both names denote the same type.
pub type Lexer = TSLexer;

// Compile-time assertions for FFI struct layout
// These ensure our struct matches the expected C ABI
const _: () = {
    use core::mem::{align_of, size_of};

    // Expected sizes for 64-bit systems (adjust for 32-bit if needed)
    // Minimum portable size: alignment + 6 pointers + 2 u32s (for eof and current columns)
    const MIN_POINTERS: usize = 6;
    const MIN_U32S: usize = 2;
    const MIN_LEXER_SIZE: usize =
        MIN_POINTERS * size_of::<*mut c_void>() + MIN_U32S * size_of::<u32>();

    assert!(
        size_of::<TSLexer>() >= MIN_LEXER_SIZE,
        "TSLexer size too small for required fields"
    );
    assert!(
        align_of::<TSLexer>() >= align_of::<*mut c_void>(),
        "TSLexer alignment mismatch"
    );
};

/// External scanner data structure for FFI
#[repr(C)]
#[derive(Copy, Clone)]
pub struct TSExternalScannerData {
    pub states: *const bool,
    pub symbol_map: *const u16,
    pub create: Option<CreateFn>,
    pub destroy: Option<DestroyFn>,
    pub scan: Option<ScanFn>,
    pub serialize: Option<SerializeFn>,
    pub deserialize: Option<DeserializeFn>,
}

/// Friendly name for [`TSExternalScannerData`]; both names denote the same type.
pub type ExternalScannerData = TSExternalScannerData;

// Compile-time assertions for TSExternalScannerData
const _: () = {
    use core::mem::{align_of, size_of};

    // TSExternalScannerData should contain 2 pointers + 5 Option<fn> pointers
    #[cfg(target_pointer_width = "64")]
    const MIN_SCANNER_DATA_SIZE: usize = 8 * 7; // 7 pointers

    #[cfg(target_pointer_width = "32")]
    const MIN_SCANNER_DATA_SIZE: usize = 4 * 7; // 7 pointers

    assert!(
        size_of::<TSExternalScannerData>() >= MIN_SCANNER_DATA_SIZE,
        "TSExternalScannerData size mismatch"
    );
    assert!(
        align_of::<TSExternalScannerData>() >= align_of::<*const u8>(),
        "TSExternalScannerData alignment mismatch"
    );
};

// Safety: TSExternalScannerData contains pointers to static data and function pointers.
// The static data is expected to be immutable and the functions are expected to be thread-safe.
unsafe impl Send for TSExternalScannerData {}
unsafe impl Sync for TSExternalScannerData {}

/// Rust wrapper for C external scanners
pub struct CExternalScanner {
    /// Scanner instance payload
    payload: *mut c_void,
    /// Function pointers
    destroy: Option<DestroyFn>,
    scan: Option<ScanFn>,
    serialize: Option<SerializeFn>,
    deserialize: Option<DeserializeFn>,
}

// Safety: CExternalScanner manages a C scanner instance via FFI.
// The C scanner is expected to be thread-safe or used with proper synchronization.
unsafe impl Send for CExternalScanner {}
unsafe impl Sync for CExternalScanner {}

impl CExternalScanner {
    /// Create a new C external scanner wrapper.
    ///
    /// # Safety
    /// All callbacks must use this ABI and the same payload type, remain
    /// callable until destruction and tolerate moving the wrapper between
    /// threads. Shared access must be safe for the registered callbacks.
    pub unsafe fn new(data: &TSExternalScannerData) -> Option<Self> {
        let create = data.create?;
        let payload = create();

        if payload.is_null() {
            return None;
        }

        Some(CExternalScanner {
            payload,
            destroy: data.destroy,
            scan: data.scan,
            serialize: data.serialize,
            deserialize: data.deserialize,
        })
    }

    /// Scan for external tokens.
    ///
    /// # Safety
    /// The lexer must satisfy the callback contract on [`TSLexer`].
    /// The mask must contain at least the registered scanner's number of
    /// external symbols. The scanner must not retain either argument.
    pub unsafe fn scan(&mut self, lexer: &mut TSLexer, valid_symbols: &[bool]) -> bool {
        if let Some(scan_fn) = self.scan {
            scan_fn(self.payload, lexer as *mut TSLexer, valid_symbols.as_ptr())
        } else {
            false
        }
    }

    /// Serialize scanner state.
    ///
    /// # Safety
    /// The scanner must write at most 1024 bytes to the supplied buffer
    /// and must not retain the pointer.
    pub unsafe fn serialize(&self, buffer: &mut Vec<u8>) -> usize {
        if let Some(serialize_fn) = self.serialize {
            // Tree-sitter uses a fixed buffer size of 1024
            const BUFFER_SIZE: usize = 1024;
            let mut temp_buffer = vec![0u8; BUFFER_SIZE];

            let bytes_written = serialize_fn(self.payload, temp_buffer.as_mut_ptr() as *mut c_char);

            let bytes_written = bytes_written as usize;
            if bytes_written > 0 && bytes_written <= BUFFER_SIZE {
                buffer.extend_from_slice(&temp_buffer[..bytes_written]);
                bytes_written
            } else {
                0
            }
        } else {
            0
        }
    }

    /// Deserialize scanner state.
    ///
    /// # Safety
    /// The buffer must be a snapshot for this scanner, or an empty reset.
    /// The scanner must read at most the supplied length and not retain it.
    pub unsafe fn deserialize(&mut self, buffer: &[u8]) {
        if let Some(deserialize_fn) = self.deserialize {
            deserialize_fn(
                self.payload,
                buffer.as_ptr() as *const c_char,
                buffer.len() as c_uint,
            )
        }
    }
}

impl Drop for CExternalScanner {
    fn drop(&mut self) {
        if let Some(destroy_fn) = self.destroy {
            destroy_fn(self.payload);
        }
    }
}

/// Destroy a boxed lexer table. Its adapter is owned separately.
///
/// # Safety
/// The caller must ensure that:
/// - lexer was created via Box::into_raw
/// - lexer is not null
/// - lexer is not used after this call
pub unsafe fn destroy_lexer(lexer: *mut TSLexer) {
    if !lexer.is_null() {
        // SAFETY: The caller transferred ownership of this Box::into_raw
        // pointer and will not use or free the table again.
        drop(unsafe { Box::from_raw(lexer) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rust_lexer_adapter() {
        let input = b"hello world";
        let mut adapter = RustLexerAdapter::new(input, 0);

        let mut lexer = adapter.as_ts_lexer();
        // SAFETY: The local adapter remains stationary and exclusively used through this table.
        unsafe {
            assert_eq!((lexer.lookahead)(&mut lexer), u32::from(b'h'));
            (lexer.advance)(&mut lexer, false);
            assert_eq!((lexer.lookahead)(&mut lexer), u32::from(b'e'));
            assert!(!(lexer.eof)(&lexer));
        }
        assert_eq!(adapter.token_length(), 1);
    }
}
