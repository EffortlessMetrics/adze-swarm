// External scanner registry for adze
// This module provides a registry for external scanners that can be used by parsers

use crate::external_scanner::{ExternalScanner, ScanResult};
use crate::external_scanner_ffi::{CExternalScanner, TSExternalScannerData};
use adze_ir::SymbolId;
use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Type-erased external scanner
pub trait DynExternalScanner: Send + Sync {
    /// Scan for external tokens
    fn scan(
        &mut self,
        _lexer: &mut dyn crate::external_scanner::Lexer,
        valid_symbols: &[bool],
    ) -> Option<ScanResult>;

    /// Serialize scanner state
    fn serialize(&self, buffer: &mut Vec<u8>);

    /// Deserialize scanner state
    fn deserialize(&mut self, buffer: &[u8]);
}

/// Wrapper for Rust external scanners
pub(crate) struct RustScannerWrapper<S: ExternalScanner> {
    pub(crate) scanner: S,
}

struct NoopScanner;

impl DynExternalScanner for NoopScanner {
    fn scan(
        &mut self,
        _lexer: &mut dyn crate::external_scanner::Lexer,
        _valid_symbols: &[bool],
    ) -> Option<ScanResult> {
        None
    }

    fn serialize(&self, _buffer: &mut Vec<u8>) {}

    fn deserialize(&mut self, _buffer: &[u8]) {}
}

impl<S: ExternalScanner> DynExternalScanner for RustScannerWrapper<S> {
    fn scan(
        &mut self,
        lexer: &mut dyn crate::external_scanner::Lexer,
        valid_symbols: &[bool],
    ) -> Option<ScanResult> {
        self.scanner.scan(lexer, valid_symbols)
    }

    fn serialize(&self, buffer: &mut Vec<u8>) {
        self.scanner.serialize(buffer)
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.scanner.deserialize(buffer)
    }
}

/// Wrapper for C external scanners
struct CScannerWrapper {
    scanner: CExternalScanner,
    external_tokens: Vec<SymbolId>,
}

impl DynExternalScanner for CScannerWrapper {
    fn scan(
        &mut self,
        lexer: &mut dyn crate::external_scanner::Lexer,
        valid_symbols: &[bool],
    ) -> Option<ScanResult> {
        let valid = valid_symbols.get(..self.external_tokens.len())?;
        let (index, length) = self.scanner.scan_input(lexer, valid)?;
        Some(ScanResult {
            symbol: self.external_tokens.get(index)?.0,
            length,
        })
    }

    fn serialize(&self, buffer: &mut Vec<u8>) {
        // SAFETY: The registered callback uses the fixed-size output buffer
        // described by CExternalScanner::serialize and cannot retain it.
        unsafe {
            self.scanner.serialize(buffer);
        }
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        // SAFETY: The registered callback reads only the supplied slice
        // for this call, and never retains it.
        unsafe { self.scanner.deserialize(buffer) }
    }
}

/// Scanner factory function
pub type ScannerFactory = Box<dyn Fn() -> Box<dyn DynExternalScanner> + Send + Sync>;

/// Global scanner registry
static SCANNER_REGISTRY: Lazy<Arc<Mutex<ScannerRegistry>>> =
    Lazy::new(|| Arc::new(Mutex::new(ScannerRegistry::new())));

/// Registry for external scanners
pub struct ScannerRegistry {
    scanners: HashMap<String, Arc<ScannerFactory>>,
}

impl Default for ScannerRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ScannerRegistry {
    /// Create a new scanner registry
    pub fn new() -> Self {
        ScannerRegistry {
            scanners: HashMap::new(),
        }
    }

    /// Register a Rust external scanner
    pub fn register_rust_scanner<S>(&mut self, language: &str)
    where
        S: ExternalScanner + Default + Send + Sync + 'static,
    {
        // eprintln!("Registering scanner for language: {}", language);
        let factory: ScannerFactory = Box::new(|| {
            Box::new(RustScannerWrapper {
                scanner: S::default(),
            })
        });
        self.scanners
            .insert(language.to_string(), Arc::new(factory));
        // eprintln!(
        //     "Scanner registered. Total scanners: {}",
        //     self.scanners.len()
        // );
    }

    /// Register a C external scanner
    pub fn register_c_scanner(
        &mut self,
        language: &str,
        data: TSExternalScannerData,
        external_tokens: Vec<SymbolId>,
    ) {
        let factory: ScannerFactory = Box::new(move || {
            let scanner = unsafe { CExternalScanner::new(&data) };
            if let Some(scanner) = scanner {
                Box::new(CScannerWrapper {
                    scanner,
                    external_tokens: external_tokens.clone(),
                })
            } else {
                Box::new(NoopScanner)
            }
        });
        self.scanners
            .insert(language.to_string(), Arc::new(factory));
    }

    /// Get a scanner factory for a language
    pub fn get_factory(&self, language: &str) -> Option<&ScannerFactory> {
        self.scanners.get(language).map(Arc::as_ref)
    }

    /// Create a scanner instance for a language
    pub fn create_scanner(&self, language: &str) -> Option<Box<dyn DynExternalScanner>> {
        // eprintln!(
        //     "Looking for scanner for language: '{}'. Available: {:?}",
        //     language,
        //     self.scanners.keys().collect::<Vec<_>>()
        // );
        self.scanners.get(language).map(|factory| factory())
    }
}

/// Get the global scanner registry  
pub fn get_global_registry() -> Arc<Mutex<ScannerRegistry>> {
    SCANNER_REGISTRY.clone()
}

/// Create a scanner that the global registry knows. The registry is unlocked
/// first, because the scanner's own code may use it.
#[cfg(feature = "pure-rust")]
pub(crate) fn create_global(language: &str) -> Option<Box<dyn DynExternalScanner>> {
    let registry = get_global_registry();
    let factory = registry
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .scanners
        .get(language)
        .cloned();
    factory.map(|factory| (*factory)())
}

/// Register a Rust scanner with the global registry
pub fn register_rust_scanner<S>(language: &str)
where
    S: ExternalScanner + Default + Send + Sync + 'static,
{
    let registry = get_global_registry();
    let mut registry = registry.lock().unwrap_or_else(|err| err.into_inner());
    registry.register_rust_scanner::<S>(language);
}

/// Register a C scanner with the global registry
pub fn register_c_scanner(
    language: &str,
    data: TSExternalScannerData,
    external_tokens: Vec<SymbolId>,
) {
    let registry = get_global_registry();
    let mut registry = registry.lock().unwrap_or_else(|err| err.into_inner());
    registry.register_c_scanner(language, data, external_tokens);
}

/// Builder for configuring external scanners
pub struct ExternalScannerBuilder {
    language: String,
    external_tokens: Vec<SymbolId>,
}

impl ExternalScannerBuilder {
    /// Create a new builder for a language
    pub fn new(language: impl Into<String>) -> Self {
        ExternalScannerBuilder {
            language: language.into(),
            external_tokens: Vec::new(),
        }
    }

    /// Set the external tokens for this scanner
    pub fn with_external_tokens(mut self, tokens: Vec<SymbolId>) -> Self {
        self.external_tokens = tokens;
        self
    }

    /// Register a Rust scanner
    pub fn register_rust<S>(self) -> Self
    where
        S: ExternalScanner + Default + Send + Sync + 'static,
    {
        register_rust_scanner::<S>(&self.language);
        self
    }

    /// Register a C scanner
    pub fn register_c(self, data: TSExternalScannerData) -> Self {
        register_c_scanner(&self.language, data, self.external_tokens.clone());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "pure-rust")]
    use crate::external_scanner::Lexer;
    use crate::external_scanner::StringScanner;

    #[test]
    fn test_scanner_registry() {
        let mut registry = ScannerRegistry::new();

        // Register a Rust scanner
        registry.register_rust_scanner::<StringScanner>("test_lang");

        // Create scanner instance
        let scanner = registry.create_scanner("test_lang");
        assert!(scanner.is_some());

        // Test non-existent language
        let scanner = registry.create_scanner("unknown_lang");
        assert!(scanner.is_none());
    }

    /// A scanner whose constructor uses the registry.
    #[cfg(feature = "pure-rust")]
    struct LooksUpAnother;
    #[cfg(feature = "pure-rust")]
    impl Default for LooksUpAnother {
        fn default() -> Self {
            register_rust_scanner::<StringScanner>("looked_up_while_creating");
            Self
        }
    }
    #[cfg(feature = "pure-rust")]
    impl ExternalScanner for LooksUpAnother {
        fn scan(&mut self, _: &mut dyn Lexer, _: &[bool]) -> Option<ScanResult> {
            None
        }
        fn serialize(&self, _: &mut Vec<u8>) {}
        fn deserialize(&mut self, _: &[u8]) {}
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn a_scanner_can_use_the_registry_while_it_is_created() {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            register_rust_scanner::<LooksUpAnother>("looks_up_another");
            let _ = send.send(create_global("looks_up_another").is_some());
        });
        let created = receive.recv_timeout(std::time::Duration::from_secs(60));
        assert_eq!(created, Ok(true));
        assert!(create_global("looked_up_while_creating").is_some());
    }

    #[test]
    fn test_scanner_builder() {
        // Test the builder pattern
        let builder = ExternalScannerBuilder::new("python")
            .with_external_tokens(vec![SymbolId(100), SymbolId(101)]);

        // Verify builder fields are set correctly
        assert_eq!(builder.language, "python");
        assert_eq!(builder.external_tokens.len(), 2);

        // The actual registration would happen through the builder methods
        // but we can't test global state reliably in unit tests
    }
}
