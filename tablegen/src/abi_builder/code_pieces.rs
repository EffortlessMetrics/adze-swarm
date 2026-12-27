#![cfg_attr(feature = "strict_docs", allow(missing_docs))]
//! Conditional `TokenStream` fragments emitted by
//! `AbiLanguageBuilder::generate`.
//!
//! The generation orchestrator threads several optional fragments through its
//! final `quote!` template: the external-scanner interface, the alias-table
//! statics, and the field-name pointer array. Each fragment has two shapes
//! depending on whether the grammar uses that feature; isolating the
//! branching here keeps `generate` close to pure assembly.

use proc_macro2::TokenStream;
use quote::quote;

use super::{AbiLanguageBuilder, LanguageCounts, ScannerSource};

/// The three `TokenStream` fragments needed for the alias-table portion of
/// the generated language module: the static-array definitions, and the two
/// pointer expressions placed into the `TSLanguage` struct.
pub(super) struct AliasTablePieces {
    pub(super) tables: TokenStream,
    pub(super) map_ptr: TokenStream,
    pub(super) sequences_ptr: TokenStream,
}

impl<'a> AbiLanguageBuilder<'a> {
    /// Build the external-scanner code block and the `ExternalScanner`
    /// struct literal placed into `TSLanguage`.
    ///
    /// When the grammar has no external tokens both fragments are empty/null.
    /// Otherwise the hooks reach the scanner that [`ScannerSource`] selects.
    pub(super) fn build_external_scanner_pieces(&self) -> (TokenStream, TokenStream) {
        if self.grammar.externals.is_empty() {
            return (
                quote! {},
                quote! {
                    ExternalScanner {
                        states: std::ptr::null(),
                        symbol_map: std::ptr::null(),
                        create: None,
                        destroy: None,
                        scan: None,
                        serialize: None,
                        deserialize: None,
                    }
                },
            );
        }

        use crate::external_scanner_v2::ExternalScannerGenerator;

        let scanner_gen = ExternalScannerGenerator::for_table(self.grammar, self.parse_table);
        let scanner_interface = scanner_gen.generate_scanner_interface();

        // A callback reports slots from one, so its map has a reserved entry.
        let mut result_symbols = vec![0];
        result_symbols.extend(scanner_gen.generate_symbol_map());
        let (hooks, functions) = match self.scanner {
            ScannerSource::C => self.c_scanner_hooks(),
            ScannerSource::Registered | ScannerSource::Rust(_) => self.rust_scanner_hooks(),
        };

        let scanner_struct = quote! {
            ExternalScanner {
                states: EXTERNAL_SCANNER_STATES.as_ptr() as *const u8,
                symbol_map: EXTERNAL_SCANNER_RESULT_SYMBOLS.as_ptr(),
                #hooks
            }
        };

        (
            quote! {
                #scanner_interface
                static EXTERNAL_SCANNER_RESULT_SYMBOLS: &[u16] = &[#(#result_symbols),*];
                #functions
            },
            scanner_struct,
        )
    }

    /// Hooks for a Rust scanner that the grammar names, or else for the one
    /// registered under the grammar's name at run time.
    fn rust_scanner_hooks(&self) -> (TokenStream, TokenStream) {
        let slots = self.grammar.externals.len();
        let create = if let ScannerSource::Rust(scanner) = &self.scanner {
            let scanner = quote::format_ident!("{scanner}");
            quote! { create::<#scanner>(#slots) }
        } else {
            let name = &self.grammar.name;
            quote! { create_registered(#name, #slots) }
        };
        (
            quote! {
                create: Some(__adze_scanner_create),
                destroy: Some(adze::__private::scanner_hooks::destroy_rust),
                scan: Some(adze::__private::scanner_hooks::scan_rust),
                serialize: Some(adze::__private::scanner_hooks::serialize_rust),
                deserialize: Some(adze::__private::scanner_hooks::deserialize_rust),
            },
            quote! {
                unsafe extern "C" fn __adze_scanner_create() -> *mut ::core::ffi::c_void {
                    adze::__private::scanner_hooks::#create
                }
            },
        )
    }

    /// Hooks for a C scanner that the build script compiles.
    fn c_scanner_hooks(&self) -> (TokenStream, TokenStream) {
        let symbol = |suffix: &str| {
            quote::format_ident!(
                "tree_sitter_{}_external_scanner_{suffix}",
                self.grammar.name
            )
        };
        let (create, destroy, scan) = (symbol("create"), symbol("destroy"), symbol("scan"));
        let (serialize, deserialize) = (symbol("serialize"), symbol("deserialize"));
        let log = quote::format_ident!("{}", crate::c_scanner_log_symbol(&self.grammar.name));
        (
            quote! {
                create: Some(__adze_scanner_create),
                destroy: Some(#destroy),
                scan: Some(__adze_scanner_scan),
                serialize: Some(#serialize),
                deserialize: Some(#deserialize),
            },
            quote! {
                unsafe extern "C" {
                    fn #create() -> *mut ::core::ffi::c_void;
                    fn #destroy(payload: *mut ::core::ffi::c_void);
                    fn #scan(
                        payload: *mut ::core::ffi::c_void,
                        lexer: *mut adze::__private::scanner_hooks::CLexer,
                        valid_symbols: *const bool,
                    ) -> bool;
                    fn #serialize(payload: *mut ::core::ffi::c_void, buffer: *mut u8) -> u32;
                    fn #deserialize(
                        payload: *mut ::core::ffi::c_void,
                        buffer: *const u8,
                        length: u32,
                    );
                    fn #log(
                        lexer: *const adze::__private::scanner_hooks::CLexer,
                        message: *const ::core::ffi::c_char,
                        ...
                    );
                }
                unsafe extern "C" fn __adze_scanner_create() -> *mut ::core::ffi::c_void {
                    // Tree-sitter resets a new scanner before its first scan,
                    // and some scanners only initialize their state there.
                    // SAFETY: these are the scanner's own hooks, and a reset
                    // passes no bytes.
                    unsafe {
                        let payload = #create();
                        #deserialize(payload, ::core::ptr::null(), 0);
                        payload
                    }
                }
                unsafe extern "C" fn __adze_scanner_scan(
                    payload: *mut ::core::ffi::c_void,
                    lexer: *mut ::core::ffi::c_void,
                    valid_symbols: *const bool,
                ) -> bool {
                    // SAFETY: the runtime passes this scanner's payload with
                    // its own lexer and mask, which go on unchanged.
                    unsafe {
                        adze::__private::scanner_hooks::scan_c(
                            #scan, #log, payload, lexer, valid_symbols,
                        )
                    }
                }
            },
        )
    }

    /// Build the alias-table statics plus the two raw-pointer expressions
    /// referenced by the `TSLanguage` struct.
    ///
    /// When the grammar carries no aliases (or the longest sequence is empty)
    /// the table definitions collapse to `quote!{}` and the pointers fall
    /// back to typed null pointers.
    pub(super) fn build_alias_table_pieces(
        &self,
        aliases: &crate::alias_abi::AliasTables,
    ) -> AliasTablePieces {
        if aliases.alias_count > 0 && aliases.stride > 0 {
            let alias_map = &aliases.map;
            let alias_sequences = &aliases.cells;
            AliasTablePieces {
                tables: quote! {
                    static ALIAS_MAP: &[u16] = &[#(#alias_map),*];
                    static ALIAS_SEQUENCES: &[u16] = &[#(#alias_sequences),*];
                },
                map_ptr: quote! { ALIAS_MAP.as_ptr() },
                sequences_ptr: quote! { ALIAS_SEQUENCES.as_ptr() },
            }
        } else {
            AliasTablePieces {
                tables: quote! {},
                map_ptr: quote! { std::ptr::null() },
                sequences_ptr: quote! { std::ptr::null::<u16>() },
            }
        }
    }

    /// Build the `FIELD_NAME_PTRS` static declaration.
    ///
    /// Grammars without fields emit a zero-length array (the typed array
    /// still lets the language struct take a non-null `as_ptr`); otherwise we
    /// emit a sized array whose length is bound to the field count constant.
    pub(super) fn build_field_names_array(
        &self,
        counts: &LanguageCounts,
        field_name_ptrs: &[TokenStream],
    ) -> TokenStream {
        let field_count = counts.field_count;
        if field_count == 0 {
            quote! {
                static FIELD_NAME_PTRS: [SyncPtr; 0] = [];
            }
        } else {
            quote! {
                const FIELD_NAME_PTRS_LEN: usize = #field_count as usize;
                static FIELD_NAME_PTRS: [SyncPtr; FIELD_NAME_PTRS_LEN] = [
                    #(#field_name_ptrs),*
                ];
            }
        }
    }
}
