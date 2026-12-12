use std::os::raw::c_char;

#[repr(C)]
pub struct TSLanguage {
    _priv: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TsbEntryHeader {
    pub action_index: u32,
    pub count: u8,
    pub reusable: bool,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TsbActionKind {
    Shift = 0,
    Reduce = 1,
    Accept = 2,
    Recover = 3,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TsbAction {
    pub kind: TsbActionKind,
    pub state: u16,
    pub lhs: u16,
    pub rhs_len: u16,
    pub dynamic_precedence: i16,
    pub production_id: u16,
    pub extra: bool,
    pub repetition: bool,
}

impl Default for TsbAction {
    fn default() -> Self {
        TsbAction {
            kind: TsbActionKind::Shift,
            state: 0,
            lhs: 0,
            rhs_len: 0,
            dynamic_precedence: 0,
            production_id: 0,
            extra: false,
            repetition: false,
        }
    }
}

/// Symbol metadata from Tree-sitter
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TsbSymbolMetadata {
    pub visible: bool,
    pub named: bool,
}

unsafe extern "C" {
    fn ts_language_version(lang: *const TSLanguage) -> u32;
    pub fn tsb_language_version() -> u32;
    pub fn tsb_min_compatible_version() -> u32;

    pub fn tsb_counts(
        lang: *const TSLanguage,
        symc: *mut u32,
        stc: *mut u32,
        tokc: *mut u32,
        extc: *mut u32,
        lstc: *mut u32,
    );

    pub fn tsb_symbol_name(lang: *const TSLanguage, sym: u32) -> *const c_char;

    pub fn tsb_symbol_metadata(lang: *const TSLanguage, sym: u32) -> TsbSymbolMetadata;

    pub fn tsb_table_entry(
        lang: *const TSLanguage,
        state: u32,
        symbol: u32,
        hdr: *mut TsbEntryHeader,
    ) -> u32;

    pub fn tsb_unpack_actions(
        lang: *const TSLanguage,
        action_index: u32,
        count: u8,
        out: *mut TsbAction,
        cap: u32,
    ) -> u32;

    pub fn tsb_next_state(lang: *const TSLanguage, state: u32, nonterm: u32) -> u32;

    pub fn tsb_detect_start_symbol(lang: *const TSLanguage) -> u32;
}

/// A borrowed, immutable Tree-sitter language with a supported ABI.
pub struct SafeLang<'a> {
    language: &'a TSLanguage,
    version: u32,
}

/// A cell borrowed from a particular language. Its action index is valid
/// only in the table that supplied it.
pub struct TableEntry<'a> {
    language: &'a TSLanguage,
    header: TsbEntryHeader,
}

impl TableEntry<'_> {
    pub fn header(&self) -> TsbEntryHeader {
        self.header
    }

    /// Copy at most `out.len()` actions, returning the number written.
    pub fn unpack(&self, out: &mut [TsbAction]) -> usize {
        let count = self.header.count;
        let capacity = out.len().min(usize::from(count)) as u32;
        // SAFETY: The index and count came from this same immutable language.
        // The shim writes no more than capacity elements to the output slice.
        unsafe {
            tsb_unpack_actions(
                self.language,
                self.header.action_index,
                count,
                out.as_mut_ptr(),
                capacity,
            ) as usize
        }
    }
}

impl<'a> SafeLang<'a> {
    /// Borrow a loaded language until its library is unloaded.
    ///
    /// # Safety
    /// A non-null pointer must refer to an immutable Tree-sitter language
    /// with initialized tables and names, valid for all of `'a`.
    pub unsafe fn from_raw(raw: *const TSLanguage) -> anyhow::Result<Self> {
        // SAFETY: Required by the caller. Read only the common version prefix
        // until we have checked compatibility with the linked runtime.
        let language =
            unsafe { raw.as_ref() }.ok_or_else(|| anyhow::anyhow!("null Tree-sitter language"))?;
        // SAFETY: The version prefix is available for every language ABI.
        let version = unsafe { ts_language_version(language) };
        let (min, max) = abi_range();
        anyhow::ensure!(
            max == 15 && (min..=max).contains(&version),
            "unsupported Tree-sitter ABI {version} (bridge range {min}..={max})"
        );
        Ok(Self { language, version })
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn assert_abi() {
        assert_abi_compatible();
    }

    pub fn counts(&self) -> (u32, u32, u32, u32, u32) {
        let mut a = 0;
        let mut b = 0;
        let mut c = 0;
        let mut d = 0;
        let mut e = 0;
        // SAFETY: All five outputs are distinct live local values.
        unsafe { tsb_counts(self.language, &mut a, &mut b, &mut c, &mut d, &mut e) };
        (a, b, c, d, e)
    }

    pub fn symbol_name(&self, sym: u32) -> String {
        // SAFETY: The shim checks the symbol and returns either null or a
        // NUL-terminated string owned by the borrowed language.
        unsafe {
            let p = tsb_symbol_name(self.language, sym);
            if p.is_null() {
                return String::new();
            }
            std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }

    pub fn symbol_metadata(&self, sym: u32) -> TsbSymbolMetadata {
        // SAFETY: The shim bounds-checks the symbol before reading metadata.
        unsafe { tsb_symbol_metadata(self.language, sym) }
    }

    pub fn entry(&self, state: u32, symbol: u32) -> Option<TableEntry<'_>> {
        let mut header = TsbEntryHeader {
            action_index: 0,
            count: 0,
            reusable: false,
        };
        // SAFETY: The shim checks both coordinates and fills a local header.
        unsafe { tsb_table_entry(self.language, state, symbol, &mut header) };
        (header.count > 0).then_some(TableEntry {
            language: self.language,
            header,
        })
    }

    pub fn next_state(&self, state: u32, nonterm: u32) -> u32 {
        // SAFETY: The shim checks state and symbol against the table bounds.
        unsafe { tsb_next_state(self.language, state, nonterm) }
    }

    /// Return the accepting nonterminal, or zero if there is none.
    pub fn detect_start_symbol(&self) -> u32 {
        // SAFETY: The shim enumerates the borrowed language's own tables.
        unsafe { tsb_detect_start_symbol(self.language) }
    }
}

fn abi_range() -> (u32, u32) {
    // SAFETY: Both functions return constants and take no arguments.
    unsafe { (tsb_min_compatible_version(), tsb_language_version()) }
}

/// Assert that the Tree-sitter ABI is compatible.
pub fn assert_abi_compatible() {
    let (min, max) = abi_range();
    assert!(
        max == 15 && max >= min,
        "Tree-sitter ABI drift: v={max} min={min}"
    );
}
