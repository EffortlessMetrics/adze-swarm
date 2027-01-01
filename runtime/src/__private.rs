//! # DO NOT USE THIS MODULE!
//!
//! This module contains functions for use in the expanded macros produced by adze.
//! They need to be public so they can be accessed at all (\*cough\* macro hygiene), but
//! they are not intended to actually be called in any other circumstance.

#[cfg(feature = "pure-rust")]
mod decoded_language;
#[cfg(all(feature = "runtime-e2e", feature = "pure-rust"))]
#[doc(hidden)]
pub mod engine_observation;
#[cfg(feature = "pure-rust")]
pub use crate::document::engine_tree::EngineLink;
/// The engine that parsers of imported grammars run on.
#[cfg(feature = "pure-rust")]
#[doc(hidden)]
pub use adze_engine as engine;
#[doc(hidden)]
pub mod extraction;
#[cfg(feature = "pure-rust")]
mod tree_engine;
use crate::Extract;
#[cfg(feature = "pure-rust")]
use crate::document::IndexedSource;
#[cfg(feature = "pure-rust")]
#[doc(hidden)]
pub use crate::document::typed_conversion::selected_vector;
#[cfg(feature = "pure-rust")]
#[doc(hidden)]
pub use crate::external_scanner::generated::hooks as scanner_hooks;
#[cfg(feature = "pure-rust")]
#[doc(hidden)]
pub use crate::pure_parser::dense::dense_action_header_v1;
#[cfg(feature = "pure-rust")]
use core::ffi::{CStr, c_char};

#[cfg(feature = "pure-rust")]
use crate::pure_parser::ParsedNode;
#[cfg(not(feature = "pure-rust"))]
use crate::tree_sitter;

/// The one table-derived engine decision consumed by both generated
/// `parse()` and `parse_document()` (#895 inventory, #896 dispatch).
///
/// The decision is derived from the *actual decoded parse table*, never
/// from the generated `HAS_CONFLICTS` hint alone: a hint/table mismatch
/// therefore cannot silently select a different engine. See
/// `docs/reference/parser-engine-ownership.md` for the full entry-point
/// inventory and the status of every non-canonical parser module.
#[cfg(feature = "pure-rust")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineDispatch {
    /// Conflict-free (or precedence-resolved) table: the deterministic
    /// LR engine (`pure_parser::Parser::parse_string`) owns semantics.
    DeterministicLr,
    /// Genuinely conflicted table with a streaming-capable generated
    /// lexer: the streaming GLR engine (`adze_glr_core::Driver`) owns
    /// semantics, including its native failure facts.
    StreamingGlr,
    /// Genuinely conflicted table for a language with no generated
    /// `lex_fn`: feed the compatibility lexer's fixed tokens to
    /// `adze_glr_core::Driver`. This is exclusively for synthetic
    /// languages. A failed generated lexer cannot select this route.
    LegacyGlrWithoutLexFn,
    /// Conflicted table that cannot run on the compiled GLR engine
    /// (a generated lexer that is not streaming-routable). Callers must
    /// fail explicitly; no other engine may be substituted.
    UnsupportedConflictedTable,
    /// A grammar imported from Tree-sitter for which the build also wrote
    /// Tree-sitter's own tables: `adze-engine` owns semantics, and the tree is
    /// Tree-sitter's, also for text with mistakes. Adze's tables of the same
    /// grammar only serve `ambiguities()` and ambiguity limits.
    TreeEngine,
}

/// Decide the engine for `language` from its decoded `parse_table`.
///
/// This is the single dispatch policy (#896): both public generated
/// entry points call it and execute exactly the returned decision. A
/// selected engine's failure is returned as-is; this policy never
/// retries another engine after a failure (#897/#1030).
/// Feature-independent dispatch policy (#896). `glr_enabled` is the
/// compiled capability, passed explicitly so this decision can be unit
/// tested in either feature profile. A conflicted table without the
/// `glr` feature keeps the pre-existing pure-rust diagnostics contract
/// (deterministic LR diagnostics, feature-stable per the
/// `generated_parse_errors` suite); making it explicitly unsupported
/// is a contract change still owned by #896/#1072.
#[cfg(feature = "pure-rust")]
fn engine_dispatch_policy(
    has_conflicts: bool,
    glr_enabled: bool,
    has_lex_fn: bool,
    streaming_routable: bool,
) -> EngineDispatch {
    if !has_conflicts {
        return EngineDispatch::DeterministicLr;
    }
    if !glr_enabled {
        return EngineDispatch::DeterministicLr;
    }
    if has_lex_fn && streaming_routable {
        return EngineDispatch::StreamingGlr;
    }
    if has_lex_fn {
        return EngineDispatch::UnsupportedConflictedTable;
    }
    EngineDispatch::LegacyGlrWithoutLexFn
}

/// Choose the parser route from an already-decoded table and its language.
///
/// This macro support helper considers table conflicts, compiled GLR support,
/// and the language's lexer configuration. It chooses a route without parsing.
/// Applications should call the generated `parse()` or `parse_document()` functions.
#[cfg(feature = "pure-rust")]
pub fn engine_dispatch_for_table(
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: &adze_glr_core::ParseTable,
) -> EngineDispatch {
    let has_conflicts = parse_table_has_conflicts(parse_table);
    selected(choose_engine(
        language,
        parse_table.state_count,
        has_conflicts,
    ))
}

/// Report the decision that one parse is about to execute.
#[cfg(feature = "pure-rust")]
fn selected(dispatch: EngineDispatch) -> EngineDispatch {
    #[cfg(feature = "runtime-e2e")]
    engine_observation::record(engine_observation::Event::Selected(dispatch));
    dispatch
}

#[cfg(feature = "pure-rust")]
fn choose_engine(
    language: &'static crate::pure_parser::TSLanguage,
    state_count: usize,
    has_conflicts: bool,
) -> EngineDispatch {
    if language.engine().is_some() {
        return EngineDispatch::TreeEngine;
    }
    choose_table_engine(language, state_count, has_conflicts)
}

/// The engine that reads Adze's own tables.
#[cfg(feature = "pure-rust")]
fn choose_table_engine(
    language: &'static crate::pure_parser::TSLanguage,
    state_count: usize,
    has_conflicts: bool,
) -> EngineDispatch {
    #[cfg(feature = "glr")]
    // A generated lexer uses the producer's mode numbers. The raw
    // preparation helper can reconstruct external masks, but that does
    // not authorize guessed internal modes for checked execution.
    let streaming_routable =
        crate::glr_streaming_runtime::language_lex_modes_match_state_count(language, state_count);
    #[cfg(not(feature = "glr"))]
    let streaming_routable = {
        let _ = state_count;
        false
    };
    engine_dispatch_policy(
        has_conflicts,
        cfg!(feature = "glr"),
        language.lex_fn.is_some(),
        streaming_routable,
    )
}

/// Convenience wrapper over [`engine_dispatch_for_table`] that decodes
/// the table for `language` first. Prefer the table-taking form when a
/// decoded table already exists, to avoid decoding twice.
#[cfg(feature = "pure-rust")]
pub fn engine_dispatch_for_language(
    language: &'static crate::pure_parser::TSLanguage,
) -> EngineDispatch {
    let parse_table = crate::decoder::decode_parse_table(language);
    engine_dispatch_for_table(language, &parse_table)
}

#[cfg(feature = "pure-rust")]
/// A cursor for navigating parsed nodes in pure-rust mode
pub struct TreeCursor<'a> {
    node: &'a ParsedNode,
    descriptor: Option<&'a crate::generated_schema::GeneratedLanguageDescriptorV2>,
    children: &'a [ParsedNode],
    current_index: usize,
    // Tuple indices count semantic siblings. Keep the physical index for
    // field-edge and source lookup without rescanning each prefix.
    semantic_index: usize,
}

#[cfg(feature = "pure-rust")]
impl<'a> TreeCursor<'a> {
    /// Creates a new tree cursor for the given node.
    pub fn new(node: &'a ParsedNode) -> Self {
        Self {
            node,
            descriptor: None,
            children: &node.children,
            current_index: 0,
            semantic_index: 0,
        }
    }

    /// Moves the cursor to the first child node.
    pub fn goto_first_child(&mut self) -> bool {
        if !self.children.is_empty() {
            self.current_index = 0;
            self.semantic_index = 0;
            true
        } else {
            false
        }
    }

    /// Moves the cursor to the next sibling node.
    pub fn goto_next_sibling(&mut self) -> bool {
        if self.current_index + 1 < self.children.len() {
            self.semantic_index += usize::from(!self.children[self.current_index].is_extra);
            self.current_index += 1;
            true
        } else {
            false
        }
    }

    /// Returns the current node.
    pub fn node(&self) -> &'a ParsedNode {
        if self.current_index < self.children.len() {
            &self.children[self.current_index]
        } else {
            self.node
        }
    }

    /// Returns the field name for the current child node if available
    pub fn field_name(&self) -> Option<&'static str> {
        if self.current_index >= self.children.len() {
            return None;
        }
        let child = &self.children[self.current_index];
        let field_id = child.field_id?;
        let lang_ptr = self.node.language?;
        // SAFETY: `lang_ptr` is obtained from a valid `ParsedNode` whose lifetime
        // outlives this iterator. The field_id is bounds-checked below.
        unsafe {
            let lang = &*lang_ptr;
            if field_id >= lang.field_count as u16 {
                return None;
            }
            if lang.field_names.is_null() {
                return None;
            }
            let field_names =
                core::slice::from_raw_parts(lang.field_names, lang.field_count as usize);
            let name_ptr = field_names[field_id as usize];
            if name_ptr.is_null() {
                return None;
            }
            CStr::from_ptr(name_ptr as *const c_char).to_str().ok()
        }
    }
}

/// Start a generated constructor with the first child cursor and the starting byte of the node.
#[cfg(not(feature = "pure-rust"))]
pub fn extract_struct_or_variant<T>(
    node: tree_sitter::Node,
    construct_expr: impl Fn(&mut Option<tree_sitter::TreeCursor>, &mut usize) -> T,
) -> T {
    let (mut cursor, mut at) = extraction::fields(node);
    construct_expr(&mut cursor, &mut at)
}

/// Run a generated constructor and propagate its first extraction error.
#[cfg(not(feature = "pure-rust"))]
pub fn extract_struct_or_variant_try<T>(
    node: tree_sitter::Node,
    construct_expr: impl Fn(
        &mut Option<tree_sitter::TreeCursor>,
        &mut usize,
    ) -> core::result::Result<T, crate::errors::ParseError>,
) -> core::result::Result<T, crate::errors::ParseError> {
    extract_struct_or_variant(node, construct_expr)
}

#[cfg(feature = "pure-rust")]
mod fields;
#[cfg(feature = "pure-rust")]
pub use fields::{
    extract_field, extract_field_try, extract_struct_or_variant, extract_struct_or_variant_try,
};

#[cfg(not(feature = "pure-rust"))]
fn extract_field_with<'tree, T, E>(
    cursor_opt: &mut Option<tree_sitter::TreeCursor<'tree>>,
    last_idx: &mut usize,
    field_name: &str,
    generated_c: bool,
    convert: impl FnOnce(Option<tree_sitter::Node<'tree>>, usize) -> Result<T, E>,
) -> Result<T, E> {
    if let Some(cursor) = cursor_opt.as_mut() {
        loop {
            let n = cursor.node();
            let name = cursor.field_name();
            // Extras have no slot in a generated constructor, even if their
            // type name happens to equal an explicit field label.
            if generated_c && n.is_extra() {
                *last_idx = n.end_byte();
            } else if name == Some(field_name) || (name.is_none() && n.kind() == field_name) {
                let out = convert(Some(n), *last_idx)?;
                if !cursor.goto_next_sibling() {
                    *cursor_opt = None;
                };
                *last_idx = n.end_byte();
                return Ok(out);
            } else if name.is_some() {
                return convert(None, *last_idx);
            } else {
                *last_idx = n.end_byte();
            }
            if !cursor.goto_next_sibling() {
                return convert(None, *last_idx);
            }
        }
    } else {
        convert(None, *last_idx)
    }
}

/// Try to extract the requested field, passing a missing node to the extractor when absent.
#[cfg(not(feature = "pure-rust"))]
pub fn extract_field_try<LT: Extract<T>, T>(
    cursor_opt: &mut Option<tree_sitter::TreeCursor>,
    source: &[u8],
    last_idx: &mut usize,
    field_name: &str,
    closure_ref: Option<&LT::LeafFn>,
) -> core::result::Result<T, crate::errors::ParseError> {
    extract_field_c_try::<LT, T>(cursor_opt, source, last_idx, field_name, closure_ref, false)
}

/// Apply the C grammar provider's field and extra policy to a direct leaf.
#[cfg(not(feature = "pure-rust"))]
pub fn extract_field_c_try<LT: Extract<T>, T>(
    cursor_opt: &mut Option<tree_sitter::TreeCursor>,
    source: &[u8],
    last_idx: &mut usize,
    field_name: &str,
    closure_ref: Option<&LT::LeafFn>,
    generated_c: bool,
) -> core::result::Result<T, crate::errors::ParseError> {
    extract_field_with(cursor_opt, last_idx, field_name, generated_c, |node, at| {
        LT::try_extract(node, source, at, closure_ref)
    })
}

/// Extract the requested field using the infallible conversion path.
#[cfg(not(feature = "pure-rust"))]
pub fn extract_field<LT: Extract<T>, T>(
    cursor_opt: &mut Option<tree_sitter::TreeCursor>,
    source: &[u8],
    last_idx: &mut usize,
    field_name: &str,
    closure_ref: Option<&LT::LeafFn>,
) -> T {
    let Ok(value): Result<_, core::convert::Infallible> =
        extract_field_with(cursor_opt, last_idx, field_name, false, |node, at| {
            Ok(LT::extract(node, source, at, closure_ref))
        });
    value
}

/// Parse with the supplied language and extract the typed value from a clean tree.
#[cfg(not(feature = "pure-rust"))]
pub fn parse<T: Extract<T>>(
    input: &str,
    language: impl Fn() -> tree_sitter::Language,
) -> core::result::Result<T, Vec<crate::errors::ParseError>> {
    parse_tree_sitter(input, language, None)
}

/// Parse a generated C grammar with the declared Rust entry rule.
#[cfg(not(feature = "pure-rust"))]
pub fn parse_generated<T: Extract<T>>(
    input: &str,
    language: impl Fn() -> tree_sitter::Language,
    root_name: &'static str,
) -> core::result::Result<T, Vec<crate::errors::ParseError>> {
    parse_tree_sitter(input, language, Some(root_name))
}

#[cfg(not(feature = "pure-rust"))]
fn parse_tree_sitter<T: Extract<T>>(
    input: &str,
    language: impl Fn() -> tree_sitter::Language,
    root_name: Option<&str>,
) -> core::result::Result<T, Vec<crate::errors::ParseError>> {
    let mut parser = crate::tree_sitter::Parser::new();
    let language = language();
    #[cfg(any(feature = "tree-sitter-standard", feature = "tree-sitter-c2rust"))]
    let language = &language;
    parser.set_language(language).map_err(|_| {
        vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(
                "Failed to initialize TreeSitter language".to_string(),
            ),
            start: 0,
            end: 0,
            expected: vec![],
        }]
    })?;

    let tree = parser.parse(input, None).ok_or_else(|| {
        vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(
                "TreeSitter parser returned no tree".to_string(),
            ),
            start: 0,
            end: 0,
            expected: vec![],
        }]
    })?;

    let root_node = tree.root_node();

    if root_node.has_error() {
        let mut errors = vec![];
        crate::errors::collect_parsing_errors(&root_node, input.as_bytes(), &mut errors);

        Err(errors)
    } else {
        let entry = match root_name {
            Some(name) => generated_entry(root_node, name)?,
            None => root_node,
        };
        <T as crate::Extract<_>>::try_extract(Some(entry), input.as_bytes(), 0, None)
            .map_err(|error| vec![error])
    }
}

/// Adze wraps the declared type in a single source_file rule. Named
/// extras may surround its semantic child. The generated macro selects
/// this path only for a grammar marked by the Adze C builder. Independent
/// providers use `parse` directly, including native source_file roots.
#[cfg(not(feature = "pure-rust"))]
fn generated_entry<'tree>(
    root: tree_sitter::Node<'tree>,
    expected: &str,
) -> Result<tree_sitter::Node<'tree>, Vec<crate::errors::ParseError>> {
    if root.kind() == expected {
        return Ok(root);
    }
    if root.kind() != "source_file" {
        return Err(vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(format!(
                "generated Tree-sitter grammar expected a source_file wrapper for `{expected}`"
            )),
            start: root.start_byte(),
            end: root.end_byte(),
            expected: vec!["source_file".to_string()],
        }]);
    }
    // Tree-sitter inlines hidden rules into their parent. Keep the
    // parent's fields if all consumed bytes are still visible. A
    // hidden lexical rule can instead disappear completely. Treating
    // its bytes as epsilon would invoke a converter on empty text.
    if expected.starts_with('_') {
        let mut cursor = root.walk();
        let mut at = root.start_byte();
        for child in root.children(&mut cursor) {
            if child.start_byte() > at {
                return Err(hidden_entry_gap(expected, at, child.start_byte()));
            }
            at = child.end_byte();
        }
        if at < root.end_byte() {
            return Err(hidden_entry_gap(expected, at, root.end_byte()));
        }
        return Ok(root);
    }
    let mut cursor = root.walk();
    let mut children = root.children(&mut cursor).filter(|node| !node.is_extra());
    if let Some(child) = children.next()
        && child.kind() == expected
        && children.next().is_none()
    {
        return Ok(child);
    }
    Err(vec![crate::errors::ParseError {
        reason: crate::errors::ParseErrorReason::UnexpectedToken(format!(
            "generated Tree-sitter grammar expected one `{expected}` root"
        )),
        start: root.start_byte(),
        end: root.end_byte(),
        expected: vec![expected.to_owned()],
    }])
}

#[cfg(not(feature = "pure-rust"))]
fn hidden_entry_gap(name: &str, start: usize, end: usize) -> Vec<crate::errors::ParseError> {
    vec![crate::errors::ParseError {
        reason: crate::errors::ParseErrorReason::UnexpectedToken(format!(
            "hidden Tree-sitter root `{name}` omits input needed for extraction. Use a visible root"
        )),
        start,
        end,
        expected: vec![],
    }]
}

/// Legacy raw-language compatibility helper.
///
/// This signature cannot guarantee canonical start identity without a sidecar.
/// Newly generated parsers call [`parse_with_identity`] instead.
#[cfg(feature = "pure-rust")]
pub fn parse<T: Extract<T>>(
    input: &str,
    language: impl Fn() -> &'static crate::pure_parser::TSLanguage,
) -> core::result::Result<T, Vec<crate::errors::ParseError>> {
    // One table-derived dispatch (#896), shared with `parse_document`.
    // The decoded table is authoritative; `T::HAS_CONFLICTS` is only a
    // generated hint and must not override it. The selected engine's
    // result is returned directly: no cross-engine retry (#897).
    let lang = language();
    parse_with_decoded_table(input, lang, decoded_language::for_language(lang), true)
}

#[cfg(feature = "pure-rust")]
fn identity_parse_error(
    error: crate::generated_identity::NativeIdentityError,
) -> Vec<crate::errors::ParseError> {
    vec![crate::errors::ParseError {
        reason: crate::errors::ParseErrorReason::InvalidLanguageIdentity(error),
        start: 0,
        end: 0,
        expected: vec![],
    }]
}

/// Checked generated typed entrypoint. Missing identity never invokes legacy inference.
#[cfg(feature = "pure-rust")]
pub fn parse_with_identity<T: Extract<T>>(
    input: &str,
    language: &'static crate::pure_parser::TSLanguage,
    identity: Option<&crate::generated_identity::NativeLanguageIdentityV1>,
) -> Result<T, Vec<crate::errors::ParseError>> {
    let identity = identity.ok_or_else(|| {
        identity_parse_error(crate::generated_identity::NativeIdentityError::Unavailable)
    })?;
    let decoded =
        decoded_language::for_identity(language, identity).map_err(identity_parse_error)?;
    parse_with_decoded_table(input, language, decoded, false)
}

#[cfg(feature = "pure-rust")]
fn parse_with_decoded_table<T: Extract<T>>(
    input: &str,
    lang: &'static crate::pure_parser::TSLanguage,
    decoded: &'static decoded_language::DecodedLanguage,
    legacy_wrapper: bool,
) -> Result<T, Vec<crate::errors::ParseError>> {
    crate::parse_stop::watched_parse(|| match selected(decoded.dispatch) {
        EngineDispatch::TreeEngine => tree_engine::parse(input, lang, decoded),
        EngineDispatch::DeterministicLr => {
            parse_with_pure_parser::<T>(input, || lang, legacy_wrapper)
        }
        #[cfg(feature = "glr")]
        dispatch @ (EngineDispatch::StreamingGlr
        | EngineDispatch::LegacyGlrWithoutLexFn
        | EngineDispatch::UnsupportedConflictedTable) => parse_with_true_glr_runtime::<T>(
            input,
            lang,
            decoded.execution(),
            dispatch,
            legacy_wrapper,
        ),
        #[cfg(not(feature = "glr"))]
        EngineDispatch::StreamingGlr
        | EngineDispatch::LegacyGlrWithoutLexFn
        | EngineDispatch::UnsupportedConflictedTable => Err(vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(
                "conflicted grammar requires the `glr` feature; no other engine was substituted"
                    .to_string(),
            ),
            start: 0,
            end: 0,
            expected: vec![],
        }]),
    })
}

/// Bind generated typed handles to their immutable native language object.
///
/// Numeric grammar identities are language-local. This private generated-code
/// boundary compares the existing document binding without exposing a pointer.
#[doc(hidden)]
#[cfg(feature = "pure-rust")]
pub fn document_matches_language(
    document: &crate::document::AdzeDocument,
    language: &'static crate::pure_parser::TSLanguage,
) -> bool {
    document.matches_native_language(language)
}

/// Legacy raw-language document compatibility helper.
///
/// Native ABI tables alone omit canonical field targets/cardinality. Documents
/// produced here explicitly report unavailable schema and retain historical root
/// inference without a canonical-start guarantee. Newly generated parsers call
/// [`parse_document_with_descriptor_v2_and_identity`] instead.
#[cfg(feature = "pure-rust")]
pub fn parse_document(
    input: &str,
    language: impl Fn() -> &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
) -> core::result::Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    parse_document_with_schema(
        input.into(),
        language(),
        grammar_name,
        crate::document::DocumentFieldSchema::Unavailable,
    )
}

/// Parse using canonical metadata co-generated with the native language.
#[cfg(feature = "pure-rust")]
pub fn parse_document_with_descriptor(
    input: &str,
    descriptor: &'static crate::generated_schema::GeneratedLanguageDescriptor,
    grammar_name: &str,
) -> core::result::Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    descriptor.validate().map_err(|error| {
        vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(error.to_string()),
            start: 0,
            end: 0,
            expected: vec![],
        }]
    })?;
    parse_document_with_schema(
        input.into(),
        descriptor.language,
        grammar_name,
        crate::document::DocumentFieldSchema::Generated(&descriptor.field_schema, None),
    )
}

/// Parse with the explicitly versioned producer-owned optional projection.
#[cfg(feature = "pure-rust")]
pub fn parse_document_with_descriptor_v2(
    input: &str,
    descriptor: &'static crate::generated_schema::GeneratedLanguageDescriptorV2,
    grammar_name: &str,
) -> core::result::Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    decoded_language::validate_descriptor(descriptor).map_err(|error| {
        vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(error.to_string()),
            start: 0,
            end: 0,
            expected: vec![],
        }]
    })?;
    let mut document = parse_document_with_schema(
        input.into(),
        descriptor.language,
        grammar_name,
        crate::document::DocumentFieldSchema::Generated(
            &descriptor.field_schema,
            descriptor.field_projection.as_ref(),
        ),
    )?;
    document.bind_field_projection(descriptor.field_projection.as_ref());
    Ok(document)
}

/// What a parser reads.
#[cfg(feature = "pure-rust")]
#[derive(Clone, Copy)]
pub(crate) struct Input<'a> {
    /// The text of the document.
    pub(crate) text: &'a str,
    /// The same, or else what the caller gave and is not valid UTF-8. Then the
    /// text has another character for each wrong byte.
    pub(crate) bytes: &'a [u8],
    /// An older text with the edits that lead to this one.
    #[cfg(feature = "ts-compat")]
    pub(crate) older: Option<crate::document::Older<'a>>,
}

#[cfg(feature = "pure-rust")]
impl<'a> From<&'a str> for Input<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            #[cfg(feature = "ts-compat")]
            older: None,
        }
    }
}

#[cfg(feature = "pure-rust")]
pub(crate) fn parse_document_with_schema(
    input: Input<'_>,
    lang: &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
    field_schema: crate::document::DocumentFieldSchema,
) -> Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    let decoded = decoded_language::for_language(lang);
    parse_document_with_decoded_table(input, lang, grammar_name, decoded, field_schema)
}

/// Checked native document setup without canonical field attachments.
#[cfg(feature = "pure-rust")]
pub fn parse_document_with_identity(
    input: &str,
    language: &'static crate::pure_parser::TSLanguage,
    identity: Option<&crate::generated_identity::NativeLanguageIdentityV1>,
    grammar_name: &str,
) -> Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    let identity = identity.ok_or_else(|| {
        identity_parse_error(crate::generated_identity::NativeIdentityError::Unavailable)
    })?;
    let decoded =
        decoded_language::for_identity(language, identity).map_err(identity_parse_error)?;
    parse_document_with_decoded_table(
        input.into(),
        language,
        grammar_name,
        decoded,
        crate::document::DocumentFieldSchema::Unavailable,
    )
}

/// Compose checked native identity with the existing versioned field attachment.
#[cfg(feature = "pure-rust")]
pub fn parse_document_with_descriptor_v2_and_identity(
    input: &str,
    descriptor: &'static crate::generated_schema::GeneratedLanguageDescriptorV2,
    identity: Option<&crate::generated_identity::NativeLanguageIdentityV1>,
    grammar_name: &str,
) -> Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    parse_input(input.into(), descriptor, identity, grammar_name)
}

#[cfg(feature = "pure-rust")]
pub(crate) fn parse_input(
    input: Input<'_>,
    descriptor: &'static crate::generated_schema::GeneratedLanguageDescriptorV2,
    identity: Option<&crate::generated_identity::NativeLanguageIdentityV1>,
    grammar_name: &str,
) -> Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    decoded_language::validate_descriptor(descriptor).map_err(|error| {
        vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(error.to_string()),
            start: 0,
            end: 0,
            expected: vec![],
        }]
    })?;
    let identity = identity.ok_or_else(|| {
        identity_parse_error(crate::generated_identity::NativeIdentityError::Unavailable)
    })?;
    let decoded = decoded_language::for_identity(descriptor.language, identity)
        .map_err(identity_parse_error)?;
    let mut document = parse_document_with_decoded_table(
        input,
        descriptor.language,
        grammar_name,
        decoded,
        crate::document::DocumentFieldSchema::Generated(
            &descriptor.field_schema,
            descriptor.field_projection.as_ref(),
        ),
    )?;
    document.bind_field_projection(descriptor.field_projection.as_ref());
    Ok(document)
}

/// Let a document parse its next version. Generated `parse_document` passes
/// itself.
#[cfg(feature = "pure-rust")]
pub fn with_document_parser(
    mut document: crate::document::AdzeDocument,
    parser: fn(&str) -> Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>>,
) -> crate::document::AdzeDocument {
    document.bind_parser(parser);
    document
}

#[cfg(feature = "pure-rust")]
struct DocumentStart {
    id: adze_ir::SymbolId,
    error_id: adze_ir::SymbolId,
}

// ParseNode.symbol is the document builder's private discriminator.
// Keep zero for errors. ParseNode.symbol_id carries the public identity,
// where a valid terminal or start rule can have ID zero. Tag that node
// with the public EOF ID. Recovery nodes keep tag zero and use the public
// EOF ID for metadata so they cannot impersonate the terminal or start.
#[cfg(feature = "pure-rust")]
fn document_tag(id: adze_ir::SymbolId, error_id: adze_ir::SymbolId) -> adze_ir::SymbolId {
    if id.0 == 0 { error_id } else { id }
}

#[cfg(feature = "pure-rust")]
fn document_node_ids(
    language: &crate::pure_parser::TSLanguage,
    column: u16,
    is_error: bool,
) -> (adze_ir::SymbolId, adze_ir::SymbolId) {
    if is_error {
        return (
            adze_ir::SymbolId(0),
            public_symbol_id_for_index(language, 0),
        );
    }
    let id = public_symbol_id_for_index(language, column);
    (
        document_tag(id, public_symbol_id_for_index(language, 0)),
        id,
    )
}

#[cfg(feature = "pure-rust")]
fn document_start_symbol(
    language: &'static crate::pure_parser::TSLanguage,
    table: &adze_glr_core::ParseTable,
) -> DocumentStart {
    // Checked producers supply both roles. Bare ABI documents historically
    // use source_file when present, even when the parser accepts its child.
    let root = table.grammar.document_start_symbol.unwrap_or_else(|| {
        table
            .symbol_metadata
            .iter()
            .find(|meta| {
                !meta.is_terminal
                    && meta.name == "source_file"
                    && table.rules.iter().any(|rule| rule.lhs == meta.symbol_id)
            })
            .map_or(table.start_symbol, |meta| meta.symbol_id)
    });
    DocumentStart {
        id: public_table_symbol_id(language, table, root),
        error_id: public_symbol_id_for_index(language, 0),
    }
}

/// Resolve an ID belonging to either a decoded or an execution-aligned table.
/// The column is the only stable link between these two namespaces.
#[cfg(feature = "pure-rust")]
pub(crate) fn public_table_symbol_id(
    language: &crate::pure_parser::TSLanguage,
    table: &adze_glr_core::ParseTable,
    symbol: adze_ir::SymbolId,
) -> adze_ir::SymbolId {
    if !language.public_symbol_map.is_null()
        && let Some(column) = table.symbol_to_index.get(&symbol)
        && let Ok(index) = u16::try_from(*column)
    {
        return public_symbol_id_for_index(language, index);
    }
    symbol
}

#[cfg(feature = "pure-rust")]
fn parse_document_with_decoded_table(
    input: Input<'_>,
    lang: &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
    decoded: &'static decoded_language::DecodedLanguage,
    field_schema: crate::document::DocumentFieldSchema,
) -> Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    crate::parse_stop::watched_parse(|| {
        parse_document_unwatched(input, lang, grammar_name, decoded, field_schema)
    })
}

#[cfg(feature = "pure-rust")]
fn parse_document_unwatched(
    input: Input<'_>,
    lang: &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
    decoded: &'static decoded_language::DecodedLanguage,
    field_schema: crate::document::DocumentFieldSchema,
) -> Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    // Same table-derived dispatch as `parse()` (#896): both entry points
    // execute the one decision made for this decoded table.
    let dispatch = selected(decoded.dispatch);
    let parse_table = &decoded.table;
    if dispatch == EngineDispatch::TreeEngine {
        return tree_engine::parse_document(input, lang, grammar_name, decoded, field_schema);
    }
    let input = input.text;
    #[cfg(not(feature = "glr"))]
    if dispatch == EngineDispatch::UnsupportedConflictedTable {
        return Err(vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(
                "conflicted grammar requires the `glr` feature; no other engine was substituted"
                    .to_string(),
            ),
            start: 0,
            end: 0,
            expected: vec![],
        }]);
    }
    #[cfg(feature = "glr")]
    if dispatch != EngineDispatch::DeterministicLr {
        return parse_document_with_true_glr_runtime(
            input,
            lang,
            grammar_name,
            field_schema,
            decoded,
            dispatch,
        );
    }

    let mut token_ends = Vec::new();
    let mut run = generated_lr_run(input, lang, &mut token_ends)?;
    let parser_errors = std::mem::take(&mut run.errors);

    let error_count = parser_errors.len();
    let indexed = IndexedSource::new(input);
    let diagnostics =
        document_diagnostics_for_parse_errors(&indexed, lang, &parser_errors, &token_ends);
    let start = document_start_symbol(lang, parse_table);
    let synthetic;
    let nodes = match run.into_parts(lang) {
        Some(parts) => {
            let mut nodes = document_nodes_from_parts(parts, lang);
            // See `wrap_root_in_start_symbol`, which does this for GLR trees.
            let top = nodes.node(nodes.root());
            if top.is_none_or(|top| top.is_error || top.symbol_id != start.id) {
                nodes.wrap_root(crate::document::SourceNode::new(
                    start.id,
                    0..input.len(),
                    document_tag(start.id, start.error_id).0 == 0,
                ));
            }
            nodes
        }
        None => {
            synthetic = synthetic_document_root_for_errors(input, start, &diagnostics);
            crate::document::SourceNodes::from_parse_node(&synthetic)
        }
    };

    Ok(
        crate::document::AdzeDocument::from_parse_result_with_diagnostics(
            &indexed,
            nodes,
            error_count,
            crate::document::DocumentRuntime {
                language_name: grammar_name,
                grammar: &parse_table.grammar,
                parse_table,
                field_schema,
                pure_language: Some(lang),
                shared_metadata: Some(&decoded.metadata),
            },
            diagnostics,
        ),
    )
}

#[cfg(feature = "pure-rust")]
fn parse_table_has_conflicts(parse_table: &adze_glr_core::ParseTable) -> bool {
    use adze_glr_core::conflict_inspection::state_has_conflicts;
    use adze_ir::StateId;

    (0..parse_table.state_count)
        .any(|state| state_has_conflicts(parse_table, StateId(state as u16)))
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn parse_document_with_true_glr_runtime(
    input: &str,
    language: &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
    field_schema: crate::document::DocumentFieldSchema,
    decoded: &'static decoded_language::DecodedLanguage,
    dispatch: EngineDispatch,
) -> core::result::Result<crate::document::AdzeDocument, Vec<crate::errors::ParseError>> {
    if dispatch == EngineDispatch::StreamingGlr
        && let Some(document) =
            parse_document_as_tree_sitter(input, language, grammar_name, field_schema, decoded)
    {
        return Ok(document);
    }
    let tables = GlrTables {
        grammar: &decoded.table.grammar,
        parse_table: &decoded.table,
        execution: decoded.execution(),
        shared_metadata: Some(&decoded.metadata),
    };
    let parsed = match crate::glr_streaming_runtime::parse_dispatched_glr(
        input,
        language,
        decoded.execution(),
        dispatch,
        crate::glr_streaming_runtime::Ambiguities::Summarize,
    ) {
        Ok(parsed) => parsed,
        Err(mut failures) => {
            use crate::document::StreamingRejection;
            use crate::errors::ParseErrorReason;
            // The last failure ended the parse. Earlier ones were repaired.
            let kind = match failures.last().map(|failure| &failure.error.reason) {
                Some(ParseErrorReason::GlrStackLimit { limit }) => {
                    StreamingRejection::StackLimit(*limit)
                }
                Some(ParseErrorReason::UnexpectedToken(_)) => StreamingRejection::Token,
                Some(ParseErrorReason::UnexpectedEof) => StreamingRejection::Eof,
                // Bad native data cannot establish even a failed syntax
                // document. Return the same driver refusal as typed parsing.
                _ => {
                    return Err(failures
                        .pop()
                        .map(|failure| failure.error)
                        .into_iter()
                        .collect());
                }
            };
            let indexed = IndexedSource::new(input);
            let diagnostics = failures
                .into_iter()
                .map(|failure| {
                    let message = failure.error.to_string();
                    streaming_diagnostic(&indexed, failure, message)
                })
                .collect();
            return Ok(glr_failure_document(
                &indexed,
                language,
                grammar_name,
                field_schema,
                tables,
                diagnostics,
            )
            .with_streaming_rejection(kind));
        }
    };

    Ok(adze_document_from_streaming_parse_with_schema(
        input,
        parsed,
        language,
        grammar_name,
        field_schema,
        tables,
    ))
}

/// The document of text without mistakes in an imported grammar, if the parse
/// can take Tree-sitter's own steps.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn parse_document_as_tree_sitter(
    input: &str,
    language: &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
    field_schema: crate::document::DocumentFieldSchema,
    decoded: &'static decoded_language::DecodedLanguage,
) -> Option<crate::document::AdzeDocument> {
    let table = &decoded.table;
    let count = (language.field_count as usize).max(table.field_names.len());
    let field_names: Vec<_> = (0..count)
        .map(|field| {
            let own = u16::try_from(field).ok();
            own.and_then(|field| field_name_by_id(language, field))
                .or_else(|| table.field_names.get(field).map(String::as_str))
        })
        .collect();
    let mut nodes = crate::glr_streaming_runtime::parse_followed_rows(
        input,
        language,
        decoded.execution(),
        &field_names,
    )?;
    let start = document_start_symbol(language, table);
    let top = nodes.node(nodes.root())?;
    // See `wrap_root_in_start_symbol`, which does this for other GLR trees.
    if top.symbol_id != start.id || top.is_error {
        let error = document_tag(start.id, start.error_id).0 == 0;
        let row = crate::document::SourceNode::new(start.id, 0..input.len(), error);
        nodes.wrap_root(row);
    }
    let document = crate::document::AdzeDocument::from_parse_result_with_diagnostics(
        &IndexedSource::new(input),
        nodes,
        0,
        crate::document::DocumentRuntime {
            language_name: grammar_name,
            grammar: &table.grammar,
            parse_table: table,
            field_schema,
            pure_language: Some(language),
            shared_metadata: Some(&decoded.metadata),
        },
        Vec::new(),
    );
    let document = document.with_hidden_rules();
    Some(document.with_later_ambiguities(LaterAmbiguities { language, decoded }))
}

/// How to find the other readings of a document whose parse followed only
/// Tree-sitter's steps.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
#[derive(Clone, Copy)]
pub(crate) struct LaterAmbiguities {
    language: &'static crate::pure_parser::TSLanguage,
    decoded: &'static decoded_language::DecodedLanguage,
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
impl std::fmt::Debug for LaterAmbiguities {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LaterAmbiguities")
    }
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
impl LaterAmbiguities {
    /// Parse `source` again with every reading. Text that has more of them than
    /// the driver can keep has no summary.
    pub(crate) fn find(
        &self,
        source: &str,
    ) -> Result<Vec<crate::document::AmbiguitySummary>, crate::parse_stop::StopCause> {
        crate::parse_stop::watched(|| self.find_all(source))
    }

    fn find_all(&self, source: &str) -> Vec<crate::document::AmbiguitySummary> {
        // A lower limit around this call is not for a parse that has ended.
        let parsed = crate::ambiguity_budget::without_ambiguity_limit(|| {
            let decoded = self.decoded.for_readings();
            if decoded.dispatch != EngineDispatch::StreamingGlr {
                return None;
            }
            let table = decoded.execution();
            let selected =
                crate::glr_streaming_runtime::followed_tree_mark(source, self.language, table);
            let parsed = crate::glr_streaming_runtime::parse_dispatched_glr(
                source,
                self.language,
                table,
                EngineDispatch::StreamingGlr,
                selected.map_or(
                    crate::glr_streaming_runtime::Ambiguities::Summarize,
                    crate::glr_streaming_runtime::Ambiguities::Around,
                ),
            )
            .ok()?;
            let mut found = parsed.result.ambiguities?;
            if selected.is_none() || !parsed.repaired.is_empty() {
                // This driver repairs a mistake in its own way, so none of its
                // trees has to be the one of the document.
                found.selected = None;
            }
            Some(found)
        });
        parsed.into_iter().collect()
    }
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn streaming_diagnostic(
    indexed: &IndexedSource<'_>,
    failure: crate::glr_streaming_runtime::StreamingFailure,
    message: String,
) -> crate::document::ParseDiagnostic {
    let error = failure.error;
    crate::document::ParseDiagnostic {
        start_byte: error.start,
        end_byte: error.end,
        point_range: indexed.positions().point_range(error.byte_span()),
        found: failure.found,
        message,
        expected: error.expected,
        related_nodes: Vec::new(),
    }
}

/// Diagnostics from outermost error (symbol-0) nodes in a converted
/// document tree. Ranges are clamped to the source; expected tokens are
/// native GLR missing-terminal names where the selected tree carries
/// them, and deliberately empty otherwise.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
/// Diagnostics as above, with native GLR missing-terminal expected names (#1030)
/// keyed by byte position, computed before tree conversion, plus the
/// decoded table's initial-state expected names for an error at byte 0.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn recovery_diagnostics_for_document_root_with_missing(
    root: &crate::parser_v4::ParseNode,
    indexed: &IndexedSource<'_>,
    missing: &[(usize, Vec<String>)],
    leaves: &[(u16, usize, usize)],
    initial_expected: &[String],
    failure_expected: &[(usize, Vec<String>)],
    separator: Option<(usize, char)>,
) -> Vec<crate::document::ParseDiagnostic> {
    let mut diagnostics = Vec::new();
    let source = indexed.text();
    // Iterative preorder: symbol-0 nodes are outermost errors, so
    // their descendants are not visited, exactly as recursion did.
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        if node.symbol.0 != 0 {
            pending.extend(node.children.iter().rev());
            continue;
        }
        let mut start_byte = node.start_byte.min(source.len());
        let mut end_byte = node.end_byte.min(source.len()).max(start_byte);
        // Missing terminal inserted before a real token: the
        // diagnostic points at that token, matching parse() (#1097).
        if start_byte == end_byte
            && start_byte < source.len()
            && missing.iter().any(|(byte, _)| *byte == start_byte)
        {
            end_byte = recovered_lookahead_end(source.as_bytes(), start_byte, leaves);
        }
        // Trailing-delimiter presentation (#1097), matching parse():
        // a delimiter at EOF after a complete construct is the
        // unexpected token; only end-of-input was expected after it.
        let mut expected_override: Option<Vec<String>> = None;
        if start_byte == end_byte
            && start_byte == source.len()
            && let Some((separator, _)) = separator
        {
            start_byte = separator;
            end_byte = separator + 1;
            expected_override = Some(vec![END_OF_INPUT.to_string()]);
        }
        let (found, message) = if start_byte == end_byte && start_byte == source.len() {
            (
                Some(END_OF_INPUT.to_string()),
                "unexpected end of input".to_string(),
            )
        } else if start_byte < end_byte {
            let text = source.get(start_byte..end_byte).unwrap_or("").to_string();
            (Some(text.clone()), format!("unexpected token {text:?}"))
        } else {
            (None, "missing token".to_string())
        };
        diagnostics.push(crate::document::ParseDiagnostic {
            start_byte,
            end_byte,
            point_range: indexed.positions().point_range(start_byte..end_byte),
            found,
            expected: expected_override.unwrap_or_else(|| {
                let from_missing = missing
                    .iter()
                    .find(|(byte, _)| *byte >= start_byte && *byte <= end_byte.max(start_byte))
                    .map(|(_, names)| names.clone());
                match from_missing {
                    Some(names) => names,
                    None => failure_expected
                        .iter()
                        .find(|(byte, _)| *byte == start_byte)
                        .map(|(_, names)| names.clone())
                        .unwrap_or_else(|| {
                            if start_byte == 0 {
                                initial_expected.to_vec()
                            } else {
                                Vec::new()
                            }
                        }),
                }
            }),
            related_nodes: Vec::new(),
            message,
        });
    }
    // Match the typed projection: recovery insertions at one byte are one
    // native failure frontier, not one diagnostic per inserted terminal
    // (#1030/#875).
    keep_first_failure_per_frontier(&mut diagnostics, |diagnostic| {
        (
            diagnostic.start_byte,
            diagnostic.end_byte,
            diagnostic.message.clone(),
            diagnostic.expected.clone(),
        )
    });
    diagnostics
}

/// Build an [`crate::document::AdzeDocument`] from a materialized streaming parse (#930).
///
/// This native-only entry reports canonical field schema as unavailable. The
/// supplied grammar is decoded parser metadata, not a complete schema authority.
/// Streaming reductions retain the selected alias on each child edge.
/// For hand-built subtrees without that information, this infallible
/// adapter omits display aliases when projections disagree.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
pub fn adze_document_from_streaming_parse(
    source: &str,
    parsed: crate::glr_streaming_runtime::StreamingGlrParseResult,
    language: &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
    grammar: &adze_ir::Grammar,
    parse_table: &adze_glr_core::ParseTable,
) -> crate::document::AdzeDocument {
    let mut execution = parse_table.clone();
    align_true_glr_parse_table_to_language_symbols(language, &mut execution);
    adze_document_from_streaming_parse_with_schema(
        source,
        crate::glr_streaming_runtime::DispatchedParse {
            result: parsed,
            repaired: Vec::new(),
        },
        language,
        grammar_name,
        crate::document::DocumentFieldSchema::Unavailable,
        GlrTables {
            grammar,
            parse_table,
            execution: (&execution).into(),
            shared_metadata: None,
        },
    )
}

/// What a document needs from the tables that a GLR parse ran with.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
#[derive(Clone, Copy)]
struct GlrTables<'a> {
    grammar: &'a adze_ir::Grammar,
    /// Public symbol IDs. Its parse cells are not read.
    parse_table: &'a adze_glr_core::ParseTable,
    /// Table-column symbols, as the driver runs it.
    execution: adze_glr_core::tables::Tables<'a>,
    shared_metadata: Option<&'a crate::document::SharedLanguageMetadata>,
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn adze_document_from_streaming_parse_with_schema(
    source: &str,
    parsed: crate::glr_streaming_runtime::DispatchedParse,
    language: &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
    field_schema: crate::document::DocumentFieldSchema,
    tables: GlrTables<'_>,
) -> crate::document::AdzeDocument {
    let crate::glr_streaming_runtime::DispatchedParse {
        result: parsed,
        repaired,
    } = parsed;
    let GlrTables {
        grammar,
        parse_table,
        execution,
        shared_metadata,
    } = tables;
    let root = wrap_root_in_start_symbol(
        convert_subtree_to_document_node(&parsed.root, language, parse_table, grammar),
        document_start_symbol(language, parse_table),
        source.len(),
    );
    let ambiguities = parsed.ambiguities.into_iter().collect::<Vec<_>>();
    let indexed = IndexedSource::new(source);
    let diagnostics = if repaired.is_empty() {
        let missing = missing_token_names_for_subtree(&parsed.root, language);
        let initial = initial_state_expected_names(language, execution);
        let mut doc_leaves: Vec<(u16, usize, usize)> = Vec::new();
        collect_leaf_terminals_for_subtree(&parsed.root, language, &mut doc_leaves);
        let failure_expected =
            failure_expected_for_document_root(&root, language, execution, &doc_leaves);
        recovery_diagnostics_for_document_root_with_missing(
            &root,
            &indexed,
            &missing,
            &doc_leaves,
            &initial,
            &failure_expected,
            trailing_separator(source.as_bytes(), &missing, &doc_leaves, execution),
        )
    } else {
        // The driver recorded each mistake where it met it, with everything
        // that was valid there. The tree shows only the chosen repairs.
        repaired
            .into_iter()
            .map(|failure| {
                // The end of input has no text to quote or place.
                let message = match failure.error.reason {
                    crate::errors::ParseErrorReason::UnexpectedEof => {
                        failure.error.reason.to_string()
                    }
                    // Other mistakes read as in the deterministic parser.
                    _ => {
                        let found = failure.found.clone().unwrap_or_default();
                        let expected = failure.error.expected.clone();
                        crate::diagnostic_format::unexpected_token_message(found, expected)
                    }
                };
                streaming_diagnostic(&indexed, failure, message)
            })
            .collect()
    };
    let error_count = diagnostics.len();
    let mut nodes = crate::document::SourceNodes::from_parse_node(&root);
    nodes.mark_extras(&skipped_nodes(&parsed.root), language.is_imported());

    crate::document::AdzeDocument::from_parse_result_with_diagnostics_and_ambiguities(
        &indexed,
        nodes,
        error_count,
        crate::document::DocumentRuntime {
            language_name: grammar_name,
            grammar,
            parse_table,
            field_schema,
            pure_language: Some(language),
            shared_metadata,
        },
        diagnostics,
        ambiguities,
    )
    .with_hidden_rules()
}

/// Keep one failure fact per frontier (#1030/#875).
///
/// The streaming GLR driver repairs a single failure frontier by inserting
/// every terminal the surviving stack tops accept there, so one byte can
/// arrive as several error nodes. Byte-keyed projection would then repeat the
/// same span/class/message/expected tuple once per insertion. Exact repeats
/// carry no extra fact; a different span, class, message or expected set is a
/// distinct native fact and stays reported.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn keep_first_failure_per_frontier<T>(
    items: &mut Vec<T>,
    key: impl Fn(&T) -> (usize, usize, String, Vec<String>),
) {
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(key(item)));
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn finish_typed_extract_from_parsed_node<T: Extract<T>>(
    parsed_node: crate::pure_parser::ParsedNode,
    source: &[u8],
    _language: &'static crate::pure_parser::TSLanguage,
    parse_table: adze_glr_core::tables::Tables<'_>,
    legacy_wrapper: bool,
) -> core::result::Result<T, Vec<crate::errors::ParseError>> {
    let non_extra_root_children: Vec<_> = parsed_node
        .children
        .iter()
        .filter(|child| !child.is_extra)
        .collect();
    let extract_node = if legacy_wrapper
        && parsed_node.kind() == "source_file"
        && non_extra_root_children.len() == 1
    {
        non_extra_root_children[0]
    } else {
        &parsed_node
    };

    if extract_node.has_error() {
        // Error syntax rejects before extraction (#898/#1030): no typed
        // extraction or converter runs on this path, and no other engine
        // is consulted for diagnostics (#1030 remainder). Native
        // expected-token metadata comes from the selected GLR tree
        // itself: a recovery-inserted missing terminal's symbol is a
        // token the GLR engine expected at that byte, so its generated
        // name populates `expected`. Hard streaming failures carry the
        // fuller native set via the streaming failure adapter.
        let mut missing: Vec<(usize, Vec<String>)> = Vec::new();
        collect_missing_token_names(extract_node, _language, &mut missing);
        let mut leaves = Vec::new();
        collect_leaf_terminals(extract_node, &mut leaves);
        let separator = trailing_separator(source, &missing, &leaves, parse_table);
        let mut errors = vec![];
        crate::errors::collect_parsing_errors(extract_node, source, &mut errors);
        for error in &mut errors {
            if error.expected.is_empty()
                && let Some((byte, names)) = missing
                    .iter()
                    .find(|(byte, _)| *byte >= error.start && *byte <= error.end.max(error.start))
                    .map(|(byte, names)| (*byte, names.clone()))
            {
                error.expected = names.clone();
                if matches!(
                    error.reason,
                    crate::errors::ParseErrorReason::FailedNode(ref inner) if inner.is_empty()
                ) {
                    // Trailing-delimiter presentation (#1097), applied to
                    // native GLR missing facts: a list delimiter at EOF
                    // after a complete construct is the unexpected token
                    // and only end-of-input was expected after it.
                    error.reason = if byte == source.len()
                        && let Some((separator, delimiter)) = separator
                    {
                        error.start = separator;
                        error.end = separator + 1;
                        error.expected =
                            vec![symbol_name_for_diagnostic(_language, _language.eof_symbol)];
                        let found = delimiter.to_string();
                        crate::errors::ParseErrorReason::UnexpectedToken(
                            crate::diagnostic_format::unexpected_token_message(
                                found,
                                error.expected.clone(),
                            ),
                        )
                    } else if byte >= source.len() {
                        crate::errors::ParseErrorReason::UnexpectedEof
                    } else if error.start == error.end {
                        // A missing terminal inserted before a real token:
                        // that token is the unexpected one (#1097 facts,
                        // derived natively from the GLR recovery tree).
                        error.start = byte;
                        error.end = recovered_lookahead_end(source, byte, &leaves);
                        let found =
                            String::from_utf8_lossy(&source[error.start..error.end]).into_owned();
                        crate::errors::ParseErrorReason::UnexpectedToken(
                            crate::diagnostic_format::unexpected_token_message(found, names),
                        )
                    } else {
                        crate::errors::ParseErrorReason::MissingToken(
                            names.first().cloned().unwrap_or_default(),
                        )
                    };
                }
            }
        }
        // An error chunk at the very start of input carries no missing
        // terminal; the parser was in the initial state there, so the
        // decoded table's initial ACTION row is the native expected set.
        if errors.iter().any(|e| e.expected.is_empty() && e.start == 0) {
            let initial = initial_state_expected_names(_language, parse_table);
            if !initial.is_empty() {
                for error in &mut errors {
                    if error.expected.is_empty() && error.start == 0 {
                        error.expected = initial.clone();
                    }
                }
            }
        }
        // Mid-input failures (#1030 critic): a recovered error token
        // away from byte 0 carries neither a missing terminal at its
        // span nor an initial-state row. Derive its expected set from
        // the reconstructed GLR stack tops at the failure byte (see
        // `glr_expected_names_at_failure`); leave it empty only when
        // that native replay cannot be performed.
        if errors.iter().any(|error| error.expected.is_empty()) {
            for error in &mut errors {
                if error.expected.is_empty() {
                    let names =
                        glr_expected_names_at_failure(_language, parse_table, &leaves, error.start);
                    if !names.is_empty() {
                        error.expected = names;
                    }
                }
            }
        }
        if errors.is_empty() {
            errors.push(crate::errors::ParseError {
                reason: crate::errors::ParseErrorReason::UnexpectedToken(
                    "selected tree contains error syntax".to_string(),
                ),
                start: extract_node.start_byte().min(source.len()),
                end: extract_node.end_byte().min(source.len()),
                expected: vec![],
            });
        }
        // Recovery insertions at one byte are one native failure frontier,
        // not one failure per inserted terminal (#1030/#875). The key is the
        // full reason, so only structurally identical facts collapse.
        keep_first_failure_per_frontier(&mut errors, |error| {
            (
                error.start,
                error.end,
                format!("{:?}", error.reason),
                error.expected.clone(),
            )
        });
        return Err(errors);
    }

    <T as crate::Extract<_>>::try_extract(Some(extract_node), source, 0, None)
        .map_err(|error| vec![error])
}

/// Generated names of recovery-inserted missing terminals in a
/// selected tree, keyed by their zero-width byte position. These are
/// native GLR expected-token facts (#1030): the engine inserted exactly
/// these terminals where the input ran out.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn collect_missing_token_names(
    node: &crate::pure_parser::ParsedNode,
    language: &'static crate::pure_parser::TSLanguage,
    out: &mut Vec<(usize, Vec<String>)>,
) {
    let mut pending = vec![node];
    while let Some(current) = pending.pop() {
        if current.is_missing {
            let names = expected_symbol_names_for_diagnostic(language, &[current.symbol]);
            if !names.is_empty() {
                out.push((current.start_byte, names));
            }
        }
        pending.extend(current.children.iter().rev());
    }
}

/// Expected terminal names in the table's initial state, from the
/// decoded table's own ACTION row. Native table metadata (#1030) used
/// for an error chunk at the very start of input, where the parser is
/// known to be in the initial state.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
pub(crate) fn initial_state_expected_names(
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: adze_glr_core::tables::Tables<'_>,
) -> Vec<String> {
    expected_names_for_tops(language, parse_table, &[parse_table.initial_state])
}

/// Expected terminal names from the ACTION rows of the given GLR stack
/// tops: every terminal with a shift, reduce, accept, or fork action on
/// at least one top. This is the driver's own failure-state metadata
/// (`Driver::expected_terminals_for_tops`), reproduced over tops
/// reconstructed in the finish path below.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn expected_names_for_tops(
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: adze_glr_core::tables::Tables<'_>,
    tops: &[adze_ir::StateId],
) -> Vec<String> {
    let mut symbols: Vec<u16> = Vec::new();
    for sym in parse_table.symbol_to_index.keys() {
        if parse_table.nonterminal_to_index.contains_key(sym) || parse_table.extras.contains(sym) {
            continue;
        }
        let actionable = tops.iter().any(|top| {
            parse_table.actions(*top, *sym).iter().any(|action| {
                matches!(
                    action,
                    adze_glr_core::Action::Shift(_)
                        | adze_glr_core::Action::Reduce(_)
                        | adze_glr_core::Action::Accept
                        | adze_glr_core::Action::Fork(_)
                )
            })
        });
        if actionable {
            symbols.push(sym.0);
        }
    }
    expected_symbol_names_for_diagnostic(language, &symbols)
}

/// Present a final separator only when the selected prefix can accept
/// EOF before it. Otherwise the native missing terminal remains the fact,
/// including after a mandatory semicolon or a longer token such as "aa;".
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn trailing_separator(
    source: &[u8],
    missing: &[(usize, Vec<String>)],
    leaves: &[(u16, usize, usize)],
    table: adze_glr_core::tables::Tables<'_>,
) -> Option<(usize, char)> {
    // One failed EOF frontier can insert several terminals. Earlier
    // insertions mean the prefix has already needed repair.
    if missing.is_empty() || missing.iter().any(|(at, _)| *at != source.len()) {
        return None;
    }
    // The grammar decides what is trivia. A newline can be a required
    // terminal and a non-whitespace token can be an extra. Both callers
    // already exclude extra and error leaves. Ignore nullable reductions.
    let &(_, byte, end) = leaves.iter().rev().find(|&&(symbol, start, end)| {
        start != end
            && !table
                .nonterminal_to_index
                .contains_key(&adze_ir::SymbolId(symbol))
    })?;
    let &[delimiter] = source.get(byte..end)? else {
        return None;
    };
    if !matches!(delimiter, b',' | b';')
        || missing
            .iter()
            .flat_map(|(_, names)| names)
            .any(|name| name == END_OF_INPUT || name.as_bytes() == std::slice::from_ref(&delimiter))
    {
        return None;
    }
    let stacks = diagnostic_prefix_stacks(table, leaves, byte);
    (!diagnostic_step(table, stacks, table.eof()).is_empty())
        .then_some((byte, char::from(delimiter)))
}

/// A zero-width insertion leaves the real lookahead pending. Use its
/// complete range when it subsequently shifted at the same byte. An
/// unlexable scalar or an untrusted range has no such token.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn recovered_lookahead_end(source: &[u8], byte: usize, leaves: &[(u16, usize, usize)]) -> usize {
    let first = leaves.partition_point(|&(_, start, _)| start < byte);
    leaves
        .iter()
        .skip(first)
        .take_while(|&&(_, start, _)| start == byte)
        .find_map(|&(_, _, end)| {
            let token = source.get(byte..end)?;
            (!token.is_empty() && std::str::from_utf8(token).is_ok()).then_some(end)
        })
        .unwrap_or_else(|| diagnostic_end_for_byte(source, byte))
}

/// Real (non-missing, non-error, non-extra) leaf terminals of a selected
/// pure tree, as `(symbol, start_byte, end_byte)` in tree order.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn collect_leaf_terminals(
    node: &crate::pure_parser::ParsedNode,
    out: &mut Vec<(u16, usize, usize)>,
) {
    let mut pending = vec![node];
    while let Some(current) = pending.pop() {
        if current.children.is_empty() {
            if !current.is_missing && !current.is_error && !current.is_extra {
                out.push((current.symbol, current.start_byte, current.end_byte));
            }
            continue;
        }
        pending.extend(current.children.iter().rev());
    }
}

/// Same leaf terminals for a streaming `Subtree` root, before document
/// conversion collapses error structure to symbol-0 nodes.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn collect_leaf_terminals_for_subtree(
    subtree: &crate::subtree::Subtree,
    language: &'static crate::pure_parser::TSLanguage,
    out: &mut Vec<(u16, usize, usize)>,
) {
    let mut pending = vec![subtree];
    while let Some(current) = pending.pop() {
        if current.children.is_empty() {
            if !current.node.is_error
                && !is_extra_symbol_for_diagnostic(language, current.node.symbol_id.0)
            {
                out.push((
                    current.node.symbol_id.0,
                    current.node.byte_range.start,
                    current.node.byte_range.end,
                ));
            }
            continue;
        }
        pending.extend(current.children.iter().rev().map(|child| &*child.subtree));
    }
}

/// Reconstruct the parser states from the selected tree's existing leaves.
/// No source is lexed and no missing token may be inserted during this
/// diagnostic query. Keep the incoming symbol to verify an accepting root.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
type DiagnosticStack = Vec<(adze_ir::StateId, Option<adze_ir::SymbolId>)>;

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn diagnostic_prefix_stacks(
    table: adze_glr_core::tables::Tables<'_>,
    leaves: &[(u16, usize, usize)],
    failure_byte: usize,
) -> Vec<DiagnosticStack> {
    let mut prefix: Vec<_> = leaves
        .iter()
        .copied()
        .filter(|(_, _, end)| *end <= failure_byte)
        .collect();
    prefix.sort_by_key(|(_, start, _)| *start);
    let mut stacks = vec![vec![(table.initial_state, None)]];
    for (symbol, _, _) in prefix {
        let lookahead = adze_ir::SymbolId(symbol);
        if table.nonterminal_to_index.contains_key(&lookahead) {
            continue;
        }
        if lookahead == table.eof() {
            return Vec::new();
        }
        stacks = diagnostic_step(table, stacks, lookahead);
        if stacks.is_empty() {
            break;
        }
    }
    stacks
}

/// Follow the reduce closure for one lookahead. A real token must shift.
/// At EOF only an actual accept on the complete start counts. A missing
/// rule, exhausted bound or dead frontier supplies no diagnostic evidence.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn diagnostic_step(
    table: adze_glr_core::tables::Tables<'_>,
    mut pending: Vec<DiagnosticStack>,
    lookahead: adze_ir::SymbolId,
) -> Vec<DiagnosticStack> {
    use adze_glr_core::{Action, Driver};

    // A long unambiguous prefix may have many consecutive shifts.
    // Advance in place instead of copying the entire stack at each token.
    if lookahead != table.eof()
        && let [stack] = pending.as_mut_slice()
        && let Some(&(top, _)) = stack.last()
        && let [Action::Shift(target)] = table.actions(top, lookahead)
    {
        stack.push((*target, Some(lookahead)));
        return pending;
    }

    let mut seen = Vec::new();
    let mut next = Vec::new();
    while let Some(stack) = pending.pop() {
        if seen.contains(&stack) {
            continue;
        }
        if seen.len() >= Driver::MAX_ACTIVE_STACKS {
            return Vec::new();
        }
        let Some(&(top, _)) = stack.last() else {
            continue;
        };
        let mut actions: Vec<_> = table.actions(top, lookahead).iter().rev().collect();
        while let Some(action) = actions.pop() {
            match action {
                Action::Fork(branches) => actions.extend(branches.iter().rev()),
                Action::Reduce(rule) => {
                    let Some((lhs, width)) = table.try_rule(*rule) else {
                        return Vec::new();
                    };
                    let Some(remaining) = stack.len().checked_sub(usize::from(width)) else {
                        continue;
                    };
                    let Some(prefix) = stack.get(..remaining) else {
                        continue;
                    };
                    let Some(&(from, _)) = prefix.last() else {
                        continue;
                    };
                    let Some(target) = table.goto(from, lhs) else {
                        continue;
                    };
                    let mut reduced = prefix.to_vec();
                    reduced.push((target, Some(lhs)));
                    if !seen.contains(&reduced) && !pending.contains(&reduced) {
                        if pending.len() >= Driver::MAX_ACTIVE_STACKS {
                            return Vec::new();
                        }
                        pending.push(reduced);
                    }
                }
                Action::Shift(target) if lookahead != table.eof() => {
                    let mut shifted = stack.clone();
                    shifted.push((*target, Some(lookahead)));
                    if !next.contains(&shifted) {
                        if next.len() >= Driver::MAX_ACTIVE_STACKS {
                            return Vec::new();
                        }
                        next.push(shifted);
                    }
                }
                Action::Accept
                    if lookahead == table.eof()
                        && matches!(stack.as_slice(), [_, (_, Some(root))] if *root == table.start_symbol()) =>
                {
                    return vec![stack];
                }
                _ => {}
            }
        }
        seen.push(stack);
    }
    next
}

/// Compute the native ACTION-row union over the reconstructed stack tops.
/// If the prefix cannot be replayed, no expected tokens are invented.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn glr_expected_names_at_failure(
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: adze_glr_core::tables::Tables<'_>,
    leaves: &[(u16, usize, usize)],
    failure_byte: usize,
) -> Vec<String> {
    let tops: Vec<_> = diagnostic_prefix_stacks(parse_table, leaves, failure_byte)
        .iter()
        .filter_map(|stack| stack.last().map(|&(top, _)| top))
        .collect();
    expected_names_for_tops(language, parse_table, &tops)
}

/// `(failure_byte, expected names)` for every outermost symbol-0 error
/// node in a converted document root, derived with
/// [`glr_expected_names_at_failure`] from subtree leaf terminals.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn failure_expected_for_document_root(
    root: &crate::parser_v4::ParseNode,
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: adze_glr_core::tables::Tables<'_>,
    leaves: &[(u16, usize, usize)],
) -> Vec<(usize, Vec<String>)> {
    fn collect_starts(node: &crate::parser_v4::ParseNode, out: &mut Vec<usize>) {
        let mut pending = vec![node];
        while let Some(current) = pending.pop() {
            if current.symbol.0 == 0 {
                out.push(current.start_byte);
                continue;
            }
            pending.extend(current.children.iter().rev());
        }
    }
    let mut starts = Vec::new();
    collect_starts(root, &mut starts);
    starts.sort_unstable();
    starts.dedup();
    starts
        .into_iter()
        .map(|byte| {
            (
                byte,
                glr_expected_names_at_failure(language, parse_table, leaves, byte),
            )
        })
        .filter(|(_, names)| !names.is_empty())
        .collect()
}

/// Same missing-terminal facts for a streaming `Subtree` root, used to
/// give document diagnostics native expected names before conversion
/// collapses error/missing nodes to symbol 0.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn missing_token_names_for_subtree(
    subtree: &crate::subtree::Subtree,
    language: &'static crate::pure_parser::TSLanguage,
) -> Vec<(usize, Vec<String>)> {
    fn collect(
        subtree: &crate::subtree::Subtree,
        language: &'static crate::pure_parser::TSLanguage,
        out: &mut Vec<(usize, Vec<String>)>,
    ) {
        let mut pending = vec![subtree];
        while let Some(current) = pending.pop() {
            if current.node.is_error
                && current.node.byte_range.is_empty()
                && current.children.is_empty()
            {
                let names =
                    expected_symbol_names_for_diagnostic(language, &[current.node.symbol_id.0]);
                if !names.is_empty() {
                    out.push((current.node.byte_range.start, names));
                }
            }
            pending.extend(current.children.iter().rev().map(|child| &*child.subtree));
        }
    }
    let mut out = Vec::new();
    collect(subtree, language, &mut out);
    out
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn glr_failure_document(
    indexed: &IndexedSource<'_>,
    language: &'static crate::pure_parser::TSLanguage,
    grammar_name: &str,
    field_schema: crate::document::DocumentFieldSchema,
    tables: GlrTables<'_>,
    diagnostics: Vec<crate::document::ParseDiagnostic>,
) -> crate::document::AdzeDocument {
    let error_count = diagnostics.len();
    let root = synthetic_document_root_for_errors(
        indexed.text(),
        document_start_symbol(language, tables.parse_table),
        &diagnostics,
    );

    crate::document::AdzeDocument::from_parse_result_with_diagnostics_and_ambiguities(
        indexed,
        crate::document::SourceNodes::from_parse_node(&root),
        error_count,
        crate::document::DocumentRuntime {
            language_name: grammar_name,
            grammar: tables.grammar,
            parse_table: tables.parse_table,
            field_schema,
            pure_language: Some(language),
            shared_metadata: tables.shared_metadata,
        },
        diagnostics,
        Vec::new(),
    )
}

/// One interpretation of a native LR failure, shared by typed errors and
/// document diagnostics. Rendering and document point lookup happen afterward.
#[cfg(feature = "pure-rust")]
struct LrDiagnosticFacts {
    start_byte: usize,
    end_byte: usize,
    found: String,
    expected: Vec<String>,
    unexpected_eof: bool,
}

/// Interpret one deterministic LR failure before projecting either public view.
///
/// The parser itself decides whether a final list delimiter is the mistake
/// (#1097), because only its stack knows if the input was complete before it.
#[cfg(feature = "pure-rust")]
fn lr_diagnostic_facts(
    input: &str,
    lang: &crate::pure_parser::TSLanguage,
    e: &crate::pure_parser::ParseError,
    token_end: Option<usize>,
) -> LrDiagnosticFacts {
    let expected = expected_symbol_names_for_diagnostic(lang, &e.expected);
    let start = e.position;
    let end = token_end
        .filter(|&end| end > start && input.is_char_boundary(end))
        .unwrap_or_else(|| diagnostic_end_for_byte(input.as_bytes(), start));
    let unexpected_eof = e.found == lang.eof_symbol && start >= input.len();
    let found_name = if unexpected_eof {
        END_OF_INPUT.to_string()
    } else {
        // Quote what the reader wrote. A token name such as `identifier`
        // does not say which one.
        input
            .get(start..end)
            .filter(|text| !text.is_empty())
            .map_or_else(
                || diagnostic_found_name_for_error(input, lang, e.found, start),
                str::to_string,
            )
    };

    LrDiagnosticFacts {
        start_byte: start,
        end_byte: end,
        found: found_name,
        expected,
        unexpected_eof,
    }
}

#[cfg(feature = "pure-rust")]
fn map_lr_parse_error(
    input: &str,
    lang: &crate::pure_parser::TSLanguage,
    error: crate::pure_parser::ParseError,
    token_end: Option<usize>,
) -> crate::errors::ParseError {
    if let Some(work_limit) = error.work_limit {
        let mut checkpoint = error.position.min(input.len());
        while !input.is_char_boundary(checkpoint) {
            checkpoint -= 1;
        }
        return crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::ParserWorkLimit(work_limit),
            start: checkpoint,
            end: checkpoint,
            expected: Vec::new(),
        };
    }
    let facts = lr_diagnostic_facts(input, lang, &error, token_end);
    let reason = if facts.unexpected_eof {
        crate::errors::ParseErrorReason::UnexpectedEof
    } else {
        crate::errors::ParseErrorReason::UnexpectedToken(
            crate::diagnostic_format::unexpected_token_message(facts.found, facts.expected.clone()),
        )
    };
    crate::errors::ParseError {
        reason,
        start: facts.start_byte,
        end: facts.end_byte,
        expected: facts.expected,
    }
}

#[cfg(feature = "pure-rust")]
fn map_lr_errors(
    input: &str,
    lang: &crate::pure_parser::TSLanguage,
    errors: Vec<crate::pure_parser::ParseError>,
    token_ends: &[usize],
) -> Vec<crate::errors::ParseError> {
    errors
        .into_iter()
        .enumerate()
        .map(|(i, error)| map_lr_parse_error(input, lang, error, token_ends.get(i).copied()))
        .collect()
}

/// Both generated views require a trustworthy syntax result. Preserve
/// earlier syntax errors in order before reporting the terminal refusal.
#[cfg(feature = "pure-rust")]
fn generated_lr_result(
    input: &str,
    lang: &'static crate::pure_parser::TSLanguage,
    token_ends: &mut Vec<usize>,
) -> Result<crate::pure_parser::ParseResult, Vec<crate::errors::ParseError>> {
    let run = generated_lr_run(input, lang, token_ends)?;
    Ok(run.into_result(lang, &mut []))
}

/// [`generated_lr_result`] before its tree is converted.
#[cfg(feature = "pure-rust")]
fn generated_lr_run(
    input: &str,
    lang: &'static crate::pure_parser::TSLanguage,
    token_ends: &mut Vec<usize>,
) -> Result<crate::pure_parser::Run, Vec<crate::errors::ParseError>> {
    let mut parser = crate::pure_parser::Parser::new();
    parser.set_language(lang).map_err(|e| {
        vec![crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::UnexpectedToken(e),
            start: 0,
            end: 0,
            expected: vec![],
        }]
    })?;

    let mut result = parser.run_bytes(
        lang,
        input.as_bytes(),
        crate::lex::native_callback::LexContext::GeneratedDriver,
        |end| token_ends.push(end),
        |_, _, _, _, _, _| {},
    );
    if let Some(invalid) = parser.invalid_lexer_result() {
        // The raw parser appends a final error at this callback. Never
        // interpret its returned symbol as an index into a language table.
        let position = result.errors.pop().map_or(0, |e| e.position);
        let mut checkpoint = position.min(input.len());
        while !input.is_char_boundary(checkpoint) {
            checkpoint -= 1;
        }
        let mut errors = map_lr_errors(input, lang, result.errors, token_ends);
        errors.push(crate::errors::ParseError {
            reason: crate::errors::ParseErrorReason::InvalidLexerResult(invalid.detail()),
            start: checkpoint,
            end: checkpoint,
            expected: Vec::new(),
        });
        return Err(errors);
    }
    if result.errors.iter().any(|error| error.work_limit.is_some()) {
        return Err(map_lr_errors(input, lang, result.errors, token_ends));
    }
    Ok(result)
}

/// Parse using the simple LR parser (pure_parser).
#[cfg(feature = "pure-rust")]
fn parse_with_pure_parser<T: Extract<T>>(
    input: &str,
    language: impl Fn() -> &'static crate::pure_parser::TSLanguage,
    legacy_wrapper: bool,
) -> core::result::Result<T, Vec<crate::errors::ParseError>> {
    let lang = language();
    let mut token_ends = Vec::new();
    let crate::pure_parser::ParseResult {
        root,
        errors: parser_errors,
    } = generated_lr_result(input, lang, &mut token_ends)?;

    if !parser_errors.is_empty() {
        return Err(map_lr_errors(input, lang, parser_errors, &token_ends));
    }

    if let Some(ref root_node) = root
        && root_node.has_error()
    {
        let mut errors = vec![];
        crate::errors::collect_parsing_errors(root_node, input.as_bytes(), &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }
    }

    let root_node = match root {
        Some(root_node) => root_node,
        None => {
            return Err(vec![crate::errors::ParseError {
                reason: crate::errors::ParseErrorReason::UnexpectedToken(
                    "Parsed result missing root node".to_string(),
                ),
                start: 0,
                end: 0,
                expected: vec![],
            }]);
        }
    };

    // Check if the root node is source_file wrapper
    // In the augmented grammar, we have S' -> source_file -> actual_language_root
    // source_file is typically a wrapper node with a single non-extra child
    let non_extra_root_children: Vec<_> =
        root_node.children.iter().filter(|c| !c.is_extra).collect();
    let extract_node = if legacy_wrapper
        && root_node.kind() == "source_file"
        && non_extra_root_children.len() == 1
    {
        // This is source_file, extract from its first non-extra child
        non_extra_root_children[0]
    } else {
        // Extract from root directly
        &root_node
    };

    <T as crate::Extract<_>>::try_extract(Some(extract_node), input.as_bytes(), 0, None)
        .map_err(|error| vec![error])
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn parse_with_true_glr_runtime<T: Extract<T>>(
    input: &str,
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: adze_glr_core::tables::Tables<'_>,
    dispatch: EngineDispatch,
    legacy_wrapper: bool,
) -> core::result::Result<T, Vec<crate::errors::ParseError>> {
    // Neither the typed consumer nor diagnostics may replay a failed parse.
    let parsed = crate::glr_streaming_runtime::parse_dispatched_glr(
        input,
        language,
        parse_table,
        dispatch,
        crate::glr_streaming_runtime::Ambiguities::Skip,
    )
    .map_err(|failures| {
        failures
            .into_iter()
            .map(|failure| failure.error)
            .collect::<Vec<_>>()
    })?;
    if !parsed.repaired.is_empty() {
        // Repaired syntax rejects before extraction (#898/#1030).
        return Err(parsed
            .repaired
            .into_iter()
            .map(|failure| failure.error)
            .collect());
    }
    let source = input.as_bytes();
    let parsed_node = convert_subtree_to_pure(&parsed.result.root, language, input);
    finish_typed_extract_from_parsed_node(
        parsed_node,
        source,
        language,
        parse_table,
        legacy_wrapper,
    )
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
/// Align a decoded parse table to the generated language's dense symbol IDs.
pub fn align_true_glr_parse_table_to_language_symbols(
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: &mut adze_glr_core::ParseTable,
) {
    use adze_ir::SymbolId;
    use std::collections::BTreeMap;

    if language.public_symbol_map.is_null() {
        return;
    }

    let symbol_count = language.symbol_count as usize;
    if symbol_count == 0
        || symbol_count > u16::MAX as usize + 1
        || parse_table.index_to_symbol.len() != symbol_count
    {
        return;
    }

    // The generated lexer emits table-column symbols. The public symbol map is
    // still useful for ABI decode callers, but the true-GLR runtime must execute
    // against the same dense symbols used by the generated language tables.
    let public_to_column = parse_table.symbol_to_index.clone();
    crate::decoder::remap_grammar_to_table_columns(&mut parse_table.grammar, &public_to_column);
    let raw_symbol = |symbol: SymbolId| {
        public_to_column
            .get(&symbol)
            .and_then(|&column| u16::try_from(column).ok())
            .map(SymbolId)
            .unwrap_or(symbol)
    };

    for rule in &mut parse_table.rules {
        rule.lhs = raw_symbol(rule.lhs);
    }

    parse_table.start_symbol = raw_symbol(parse_table.start_symbol);
    parse_table.eof_symbol = SymbolId(language.eof_symbol);
    parse_table.extras = parse_table.extras.iter().copied().map(raw_symbol).collect();
    for aliases in &mut parse_table.alias_sequences {
        for alias in aliases {
            *alias = alias.map(raw_symbol);
        }
    }

    parse_table.index_to_symbol = (0..symbol_count)
        .filter_map(|column| u16::try_from(column).ok())
        .map(SymbolId)
        .collect();
    parse_table.symbol_to_index = parse_table
        .index_to_symbol
        .iter()
        .copied()
        .enumerate()
        .map(|(column, symbol)| (symbol, column))
        .collect::<BTreeMap<_, _>>();

    let nonterminal_start = parse_table
        .token_count
        .saturating_add(parse_table.external_token_count);
    parse_table.nonterminal_to_index = (nonterminal_start..symbol_count)
        .filter_map(|column| {
            u16::try_from(column)
                .ok()
                .map(|raw| (SymbolId(raw), column))
        })
        .collect();
    *parse_table = std::mem::take(parse_table).remap_goto_to_nonterminal_map();

    for (column, metadata) in parse_table.symbol_metadata.iter_mut().enumerate() {
        if let Ok(raw) = u16::try_from(column) {
            metadata.symbol_id = SymbolId(raw);
        }
    }
}

#[cfg(all(feature = "glr", feature = "pure-rust", feature = "runtime-e2e"))]
/// Whole-input pretokenization over all distinct generated lexer modes for `runtime-e2e`.
///
/// Supported true-GLR production routes use the streaming driver or return an explicit
/// error; they never call this helper (#892).
pub fn lex_with_language_fn(
    language: &'static crate::pure_parser::TSLanguage,
    lex_fn: unsafe extern "C" fn(*mut core::ffi::c_void, crate::pure_parser::TSLexState) -> bool,
    source: &[u8],
) -> core::result::Result<Vec<crate::glr_lexer::TokenWithPosition>, Vec<crate::errors::ParseError>>
{
    // Generated lexers can restrict an operator to particular parser states.
    // This harness tries every distinct mode, regardless of active stacks,
    // and chooses the longest match with the lowest symbol ID on ties.
    let lex_modes = {
        let mut modes = Vec::new();
        if !language.lex_modes.is_null() {
            // SAFETY: generated languages provide one lex mode per parser
            // state (`state_count` entries).
            let count = language.state_count as usize;
            for index in 0..count {
                let mode = unsafe { *language.lex_modes.add(index) };
                if !modes.iter().any(|seen: &crate::pure_parser::TSLexState| {
                    seen.lex_state == mode.lex_state
                        && seen.external_lex_state == mode.external_lex_state
                }) {
                    modes.push(mode);
                }
            }
        }
        if modes.is_empty() {
            modes.push(crate::pure_parser::TSLexState {
                lex_state: 0,
                external_lex_state: 0,
            });
        }
        modes
    };

    pretokenize_with_modes(language, lex_fn, source, &lex_modes)
}

#[cfg(all(feature = "glr", feature = "pure-rust", feature = "runtime-e2e"))]
pub(crate) fn pretokenize_with_modes(
    language: &'static crate::pure_parser::TSLanguage,
    lex_fn: unsafe extern "C" fn(*mut core::ffi::c_void, crate::pure_parser::TSLexState) -> bool,
    source: &[u8],
    lex_modes: &[crate::pure_parser::TSLexState],
) -> core::result::Result<Vec<crate::glr_lexer::TokenWithPosition>, Vec<crate::errors::ParseError>>
{
    use crate::lex::TsLexer;
    use adze_ir::SymbolId;
    use core::ffi::c_void;

    #[repr(C)]
    struct Backing<'a> {
        input: &'a [u8],
        pos: usize,
        mark: usize,
    }

    unsafe extern "C" fn lookahead(lex: *mut TsLexer) -> u32 {
        unsafe {
            if lex.is_null() || (*lex).data.is_null() {
                return 0;
            }
            let backing = &*((*lex).data as *const Backing);
            if backing.pos < backing.input.len() {
                backing.input[backing.pos] as u32
            } else {
                0
            }
        }
    }

    unsafe extern "C" fn advance(lex: *mut TsLexer, _skip: bool) {
        unsafe {
            if lex.is_null() || (*lex).data.is_null() {
                return;
            }
            let backing = &mut *((*lex).data as *mut Backing);
            if backing.pos < backing.input.len() {
                backing.pos += 1;
            }
        }
    }

    unsafe extern "C" fn mark_end(lex: *mut TsLexer) {
        unsafe {
            if lex.is_null() || (*lex).data.is_null() {
                return;
            }
            let backing = &mut *((*lex).data as *mut Backing);
            backing.mark = backing.pos;
        }
    }

    fn is_extra_symbol(language: &crate::pure_parser::TSLanguage, symbol: u16) -> bool {
        if symbol >= language.symbol_count as u16 || language.symbol_metadata.is_null() {
            return false;
        }
        // SAFETY: `symbol < symbol_count` and generated languages expose a
        // `symbol_metadata` array with `symbol_count` entries.
        unsafe { (*language.symbol_metadata.add(symbol as usize) & 0x04) != 0 }
    }

    let mut tokens = Vec::new();
    let mut position = 0usize;

    while position < source.len() {
        while position < source.len() && matches!(source[position], b' ' | b'\t' | b'\n' | b'\r') {
            position += 1;
        }
        if position >= source.len() {
            break;
        }

        let start = position;
        let mut best: Option<(u16, usize)> = None;
        for lex_mode in lex_modes {
            let mut backing = Backing {
                input: source,
                pos: position,
                mark: position,
            };
            let mut ts_lexer = TsLexer {
                lookahead,
                advance,
                mark_end,
                result_symbol: u16::MAX,
                data: &mut backing as *mut _ as *mut c_void,
            };

            // SAFETY: `lex_fn` is the generated language lexer. `ts_lexer` uses the
            // same `TsLexer` ABI layout that generated lexers expect.
            let ok = unsafe { lex_fn(&mut ts_lexer as *mut _ as *mut c_void, *lex_mode) };
            let end = if backing.mark > start {
                backing.mark
            } else {
                backing.pos
            };

            if !ok || ts_lexer.result_symbol == u16::MAX || end <= start {
                continue;
            }
            let candidate = (ts_lexer.result_symbol, end);
            best = Some(match best {
                None => candidate,
                Some((old_symbol, old_end)) => {
                    if end > old_end || (end == old_end && candidate.0 < old_symbol) {
                        candidate
                    } else {
                        (old_symbol, old_end)
                    }
                }
            });
        }

        let Some((result_symbol, end)) = best else {
            let invalid_end = diagnostic_end_for_byte(source, start);
            return Err(vec![crate::errors::ParseError {
                reason: crate::errors::ParseErrorReason::UnexpectedToken(
                    "unexpected token while lexing".to_string(),
                ),
                start,
                end: invalid_end,
                expected: vec![],
            }]);
        };

        if !is_extra_symbol(language, result_symbol) {
            let text = String::from_utf8_lossy(&source[start..end]).into_owned();
            tokens.push(crate::glr_lexer::TokenWithPosition {
                symbol_id: SymbolId(result_symbol),
                text,
                byte_offset: start,
                byte_length: end - start,
            });
        }

        position = end;
    }

    Ok(tokens)
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn subtree_pure_flags(
    subtree: &crate::subtree::Subtree,
    language: &'static crate::pure_parser::TSLanguage,
) -> (bool, bool) {
    let in_bounds = (subtree.node.symbol_id.0 as usize) < language.symbol_count as usize
        && !language.symbol_metadata.is_null();
    if !in_bounds {
        return (true, false);
    }
    // SAFETY: `symbol_metadata` is a pointer to `symbol_count` entries and
    // the symbol index was bounds-checked above.
    let metadata = unsafe {
        *language
            .symbol_metadata
            .add(subtree.node.symbol_id.0 as usize)
    };
    ((metadata & 0x02) != 0, (metadata & 0x04) != 0)
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn convert_subtree_to_pure(
    subtree: &crate::subtree::Subtree,
    language: &'static crate::pure_parser::TSLanguage,
    source: &str,
) -> crate::pure_parser::ParsedNode {
    // Every node needs two points. Index the lines once instead of counting
    // from the start of the source for each of them.
    let positions = crate::document::SourceLineIndex::new(source);
    let point_at = |byte| {
        let point = positions.point(byte);
        crate::pure_parser::Point {
            row: point.row,
            column: point.column,
        }
    };
    // Bottom-up iterative conversion: a deep streaming tree must not
    // consume call-stack depth proportional to its depth.
    let mut frames: Vec<(
        &crate::subtree::Subtree,
        Vec<crate::pure_parser::ParsedNode>,
    )> = vec![(subtree, Vec::with_capacity(subtree.children.len()))];
    loop {
        let (node, child_index) = {
            let (node, children) = frames.last().expect("root frame exists");
            (*node, children.len())
        };
        let next = node.children.get(child_index);
        // Nobody gets to see the tree of a parse that has to stop.
        if let Some(edge) = next.filter(|_| !crate::parse_stop::requested()) {
            let child = &*edge.subtree;
            frames.push((child, Vec::with_capacity(child.children.len())));
            continue;
        }
        let (node, children) = frames.pop().expect("completed frame exists");
        let (is_named, is_extra) = subtree_pure_flags(node, language);
        let is_missing =
            node.node.is_error && node.node.byte_range.is_empty() && node.children.is_empty();
        let mut converted = crate::pure_parser::ParsedNode {
            symbol: node.node.symbol_id.0,
            children,
            start_byte: node.node.byte_range.start,
            end_byte: node.node.byte_range.end,
            start_point: point_at(node.node.byte_range.start),
            end_point: point_at(node.node.byte_range.end),
            is_extra,
            is_error: node.node.is_error,
            is_missing,
            is_named,
            field_id: None,
            display_alias: None,
            language: Some(language as *const _),
            reuse: None,
        };
        if let Some((parent, siblings)) = frames.last_mut() {
            let edge = &parent.children[siblings.len()];
            converted.field_id = if edge.field_id == crate::subtree::FIELD_NONE {
                None
            } else {
                Some(edge.field_id)
            };
            converted.is_extra |= edge.is_extra;
            siblings.push(converted);
        } else {
            return converted;
        }
    }
}

/// Whether the parser skipped each node of a tree, in preorder.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn skipped_nodes(root: &crate::subtree::Subtree) -> Vec<bool> {
    let mut extras = Vec::new();
    let mut pending = vec![(root, false)];
    while let Some((node, extra)) = pending.pop() {
        extras.push(extra);
        let children = node.children.iter().rev();
        pending.extend(children.map(|edge| (&*edge.subtree, edge.is_extra)));
    }
    extras
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn convert_subtree_to_document_node(
    subtree: &crate::subtree::Subtree,
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: &adze_glr_core::ParseTable,
    grammar: &adze_ir::Grammar,
) -> crate::parser_v4::ParseNode {
    // Bottom-up iterative conversion, matching the deterministic
    // owner's `document_nodes_from_parts` bound.
    let mut frames: Vec<(&crate::subtree::Subtree, Vec<crate::parser_v4::ParseNode>)> =
        vec![(subtree, Vec::with_capacity(subtree.children.len()))];
    loop {
        let (node, child_index) = {
            let (node, children) = frames.last().expect("root frame exists");
            (*node, children.len())
        };
        let next = node.children.get(child_index);
        // Nobody gets to see the tree of a parse that has to stop.
        if let Some(edge) = next.filter(|_| !crate::parse_stop::requested()) {
            let child = &*edge.subtree;
            frames.push((child, Vec::with_capacity(child.children.len())));
            continue;
        }
        let (node, mut children) = frames.pop().expect("completed frame exists");
        // A skipped input fragment has no grammar position. An inserted
        // terminal has an empty range and still occupies its parent's slot.
        let syntax_slot = |edge: &crate::subtree::ChildEdge| {
            let child = &edge.subtree.node;
            child.symbol_id != adze_glr_core::parse_forest::ERROR_SYMBOL
                && (!child.is_error || child.byte_range.is_empty())
        };
        if !parse_table.alias_sequences.is_empty()
            && node
                .children
                .iter()
                .any(|edge| matches!(edge.alias, crate::subtree::EdgeAlias::Unresolved))
            && let Ok(Some(rule_id)) = crate::glr_streaming_runtime::forest_rule_id(
                language,
                parse_table,
                grammar,
                node.node.symbol_id,
                node.children
                    .iter()
                    .filter(|edge| syntax_slot(edge))
                    .map(|child| child.subtree.node.symbol_id)
                    .collect::<Vec<_>>()
                    .into_iter(),
            )
            && let Some(alias_sequence) = parse_table.alias_sequences.get(rule_id)
        {
            for ((edge, child), alias) in node
                .children
                .iter()
                .zip(&mut children)
                .filter(|(edge, _)| syntax_slot(edge))
                .zip(alias_sequence)
            {
                if matches!(edge.alias, crate::subtree::EdgeAlias::Unresolved)
                    && !edge.subtree.node.is_error
                    && let Some(id) = alias
                {
                    child.alias_symbol_id =
                        Some(public_table_symbol_id(language, parse_table, *id));
                }
            }
        }
        let (symbol, symbol_id) =
            document_node_ids(language, node.node.symbol_id.0, node.node.is_error);
        let mut converted = crate::parser_v4::ParseNode {
            symbol,
            symbol_id,
            start_byte: node.node.byte_range.start,
            end_byte: node.node.byte_range.end,
            field_name: None,
            alias_symbol_id: None,
            children,
        };
        if let Some((parent, siblings)) = frames.last_mut() {
            let edge = &parent.children[siblings.len()];
            converted.alias_symbol_id = match edge.alias {
                crate::subtree::EdgeAlias::Column(column) => {
                    Some(public_symbol_id_for_index(language, column.0))
                }
                _ => edge.display_alias(),
            };
            converted.field_name = if edge.field_id == crate::subtree::FIELD_NONE {
                None
            } else {
                field_name_for_child_edge(language, parse_table, edge.field_id)
            };
            siblings.push(converted);
        } else {
            return converted;
        }
    }
}

#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn field_name_for_child_edge(
    language: &'static crate::pure_parser::TSLanguage,
    parse_table: &adze_glr_core::ParseTable,
    field_id: u16,
) -> Option<String> {
    field_name_by_id(language, field_id)
        .map(str::to_string)
        .or_else(|| parse_table.field_names.get(field_id as usize).cloned())
}

/// Convert parser_v4::ParseNode to pure_parser::ParsedNode
#[cfg(all(test, feature = "glr", feature = "pure-rust"))]
fn convert_parse_node_v4_to_pure(
    node: &crate::parser_v4::ParseNode,
    lang: &crate::pure_parser::TSLanguage,
    source: &[u8],
) -> crate::pure_parser::ParsedNode {
    let resolve_field_id = |field_name: &str| -> Option<u16> {
        if lang.field_count == 0 || lang.field_names.is_null() {
            return None;
        }
        // SAFETY: `field_names` points to a static array of `field_count` pointers.
        let field_names =
            unsafe { std::slice::from_raw_parts(lang.field_names, lang.field_count as usize) };
        field_names.iter().enumerate().find_map(|(idx, name_ptr)| {
            if name_ptr.is_null() {
                return None;
            }
            // SAFETY: name_ptr is validated non-null and points to NUL-terminated static bytes.
            let raw = unsafe { std::ffi::CStr::from_ptr(*name_ptr as *const i8) };
            let Ok(name) = raw.to_str() else {
                return None;
            };
            (name == field_name).then_some(idx as u16)
        })
    };
    let is_error_symbol = |symbol: u16| {
        if symbol as u32 >= lang.symbol_count || lang.symbol_names.is_null() {
            return false;
        }

        let symbol_names =
            // SAFETY: `symbol` is bounds-checked above and `symbol_names` is not null.
            // The pointer refers to a static array of `symbol_count` entries.
            unsafe { std::slice::from_raw_parts(lang.symbol_names, lang.symbol_count as usize) };
        let name_ptr = symbol_names[symbol as usize];
        if name_ptr.is_null() {
            return false;
        }

        // SAFETY: `name_ptr` was just null-checked. It points to a static NUL-
        // terminated C string from the language tables.
        let name = unsafe { std::ffi::CStr::from_ptr(name_ptr as *const c_char).to_str() }.ok();
        matches!(name, Some("ERROR"))
    };

    // Iteratively convert children, bottom-up.
    let build_one = |node: &crate::parser_v4::ParseNode,
                     children: Vec<crate::pure_parser::ParsedNode>| {
        // Read symbol metadata from TSLanguage
        // SAFETY: `symbol_metadata` is a static array of `symbol_count` entries.
        // `node.symbol.0` is bounds-checked before dereferencing.
        let (is_named, is_extra) = unsafe {
            if !lang.symbol_metadata.is_null() && (node.symbol.0 as u32) < lang.symbol_count {
                let metadata = *lang.symbol_metadata.add(node.symbol.0 as usize);
                let is_named = (metadata & 0x02) != 0;
                let is_extra = (metadata & 0x04) != 0;
                (is_named, is_extra)
            } else {
                (true, false)
            }
        };
        let is_empty_error_node =
            node.symbol.0 == 0 && node.children.is_empty() && node.start_byte == node.end_byte;
        crate::pure_parser::ParsedNode {
            symbol: node.symbol.0,
            children,
            start_byte: node.start_byte,
            end_byte: node.end_byte,
            start_point: byte_to_point(source, node.start_byte),
            end_point: byte_to_point(source, node.end_byte),
            is_extra,
            is_error: is_error_symbol(node.symbol.0) || is_empty_error_node,
            is_missing: false,
            is_named,
            field_id: node.field_name.as_deref().and_then(resolve_field_id),
            display_alias: None,
            language: Some(lang as *const _),
            reuse: None,
        }
    };
    let mut frames = vec![(node, Vec::with_capacity(node.children.len()))];
    loop {
        let (current, child_index) = {
            let (current, children) = frames.last().expect("root frame exists");
            (*current, children.len())
        };
        if let Some(child) = current.children.get(child_index) {
            frames.push((child, Vec::with_capacity(child.children.len())));
            continue;
        }
        let (current, children) = frames.pop().expect("completed frame exists");
        let converted = build_one(current, children);
        if let Some((_, siblings)) = frames.last_mut() {
            siblings.push(converted);
        } else {
            return converted;
        }
    }
}

#[cfg(feature = "pure-rust")]
fn document_nodes_from_parts<'a>(
    (root, before, after, nodes): crate::pure_parser::RunParts,
    lang: &'a crate::pure_parser::TSLanguage,
) -> crate::document::SourceNodes<'a> {
    use crate::document::{SourceNode, SourceNodes};
    // Keep the table's own numbering. A field without a readable name has
    // no field name on its nodes either.
    let names: Vec<_> = (0..lang.field_count as u16)
        .map(|id| field_name_by_id(lang, id))
        .collect();
    let field_names = names.iter().map(|name| name.unwrap_or_default()).collect();
    // A rule of an imported grammar can also require what others skip.
    let exact = lang.is_imported();
    let describe = |node: &crate::pure_parser::Subtree| {
        // Preserve error/missing facts (#875) instead of keeping only the
        // recognised grammar symbol and dropping the flag.
        let is_error = node.is_error || node.is_missing;
        let (tag, symbol_id) = document_node_ids(lang, node.symbol, is_error);
        let mut row = SourceNode::new(symbol_id, node.start_byte..node.end_byte, tag.0 == 0);
        row.is_extra = (exact || node.is_extra).then_some(node.is_extra);
        row.field = node
            .field_id
            .filter(|&id| names.get(usize::from(id)).is_some_and(Option::is_some))
            .map(u32::from);
        row.alias_symbol_id = node
            .display_alias
            .filter(|_| !is_error)
            .map(|alias| public_symbol_id_for_index(lang, alias.get()));
        row.with_children(node.children.places())
    };
    // The rows keep the order of the parser's table, so a child's row is its
    // place there. Skipped nodes around the root's own children come after.
    let below = nodes.all();
    let around = before.len() + after.len();
    let mut rows = Vec::with_capacity(below.len() + around + 2);
    rows.extend(below.iter().chain(&before).chain(&after).map(describe));
    let mut children = Vec::with_capacity(rows.len() + root.children.places().len() + 1);
    children.extend(0..rows.len());
    let mut top = describe(&root);
    if around > 0 {
        let first = below.len();
        let slots = children.len();
        children.extend(first..first + before.len());
        children.extend(root.children.places());
        children.extend(first + before.len()..rows.len());
        top = top.with_children(slots..children.len());
    }
    rows.push(top);
    SourceNodes::from_rows(rows.len() - 1, rows, children, field_names).without_spares()
}

#[cfg(feature = "pure-rust")]
fn document_diagnostics_for_parse_errors(
    indexed: &IndexedSource<'_>,
    lang: &crate::pure_parser::TSLanguage,
    parser_errors: &[crate::pure_parser::ParseError],
    token_ends: &[usize],
) -> Vec<crate::document::ParseDiagnostic> {
    let input = indexed.text();
    parser_errors
        .iter()
        .enumerate()
        .map(|(i, error)| {
            let facts = lr_diagnostic_facts(input, lang, error, token_ends.get(i).copied());
            let point_range = indexed
                .positions()
                .point_range(facts.start_byte..facts.end_byte);
            let message = crate::diagnostic_format::unexpected_token_message(
                facts.found.clone(),
                facts.expected.clone(),
            );
            crate::document::ParseDiagnostic {
                start_byte: facts.start_byte,
                end_byte: facts.end_byte,
                point_range,
                found: Some(facts.found),
                expected: facts.expected,
                related_nodes: Vec::new(),
                message,
            }
        })
        .collect()
}

/// Generated tables unit-inline the synthetic `source_file -> root`
/// production, so the selected tree root is the language root rather than
/// the canonical start symbol. Wrap it so generated documents expose the
/// start symbol (`source_file`) as their root, matching the document
/// contract typed extraction already expects to unwrap.
#[cfg(all(feature = "glr", feature = "pure-rust"))]
fn wrap_root_in_start_symbol(
    root: crate::parser_v4::ParseNode,
    start: DocumentStart,
    source_len: usize,
) -> crate::parser_v4::ParseNode {
    if root.symbol_id == start.id && root.symbol.0 != 0 {
        return root;
    }

    crate::parser_v4::ParseNode {
        symbol: document_tag(start.id, start.error_id),
        symbol_id: start.id,
        start_byte: 0,
        end_byte: source_len,
        field_name: None,
        alias_symbol_id: None,
        children: vec![root],
    }
}

#[cfg(feature = "pure-rust")]
fn synthetic_document_root_for_errors(
    input: &str,
    start: DocumentStart,
    diagnostics: &[crate::document::ParseDiagnostic],
) -> crate::parser_v4::ParseNode {
    let error_span = diagnostics
        .first()
        .map(|diagnostic| diagnostic.start_byte..diagnostic.end_byte)
        .unwrap_or(input.len()..input.len());
    let error_node = crate::parser_v4::ParseNode {
        symbol: adze_ir::SymbolId(0),
        symbol_id: start.error_id,
        start_byte: error_span.start,
        end_byte: error_span.end,
        field_name: None,
        alias_symbol_id: None,
        children: Vec::new(),
    };

    crate::parser_v4::ParseNode {
        symbol: document_tag(start.id, start.error_id),
        symbol_id: start.id,
        start_byte: 0,
        end_byte: input.len(),
        field_name: None,
        alias_symbol_id: None,
        children: vec![error_node],
    }
}

#[cfg(feature = "pure-rust")]
pub(crate) fn public_symbol_id_for_index(
    lang: &crate::pure_parser::TSLanguage,
    symbol: crate::pure_parser::TSSymbol,
) -> adze_ir::SymbolId {
    let public_symbol =
        if !lang.public_symbol_map.is_null() && usize::from(symbol) < lang.symbol_count as usize {
            // SAFETY: `symbol` is checked against `symbol_count`, and
            // `public_symbol_map` has one entry per generated table column.
            unsafe { *lang.public_symbol_map.add(usize::from(symbol)) }
        } else {
            symbol
        };

    adze_ir::SymbolId(public_symbol)
}

#[cfg(feature = "pure-rust")]
fn field_name_by_id(lang: &crate::pure_parser::TSLanguage, field_id: u16) -> Option<&str> {
    if field_id >= lang.field_count as u16 || lang.field_names.is_null() {
        return None;
    }

    // SAFETY: `field_names` points to a static array of `field_count` pointers,
    // and `field_id` was bounds-checked above.
    let field_names =
        unsafe { std::slice::from_raw_parts(lang.field_names, lang.field_count as usize) };
    let name_ptr = field_names[field_id as usize];
    if name_ptr.is_null() {
        return None;
    }

    // SAFETY: `name_ptr` is non-null and points to a NUL-terminated static
    // string emitted in the generated language tables.
    unsafe { CStr::from_ptr(name_ptr as *const c_char) }
        .to_str()
        .ok()
}

// One point costs a scan from the start of the source, so parsers must use
// `SourceLineIndex`. This is the independent reference for its results.
#[cfg(test)]
fn byte_to_point(source: &[u8], byte_pos: usize) -> crate::pure_parser::Point {
    let mut row = 0u32;
    let mut column = 0u32;
    let end = byte_pos.min(source.len());

    for &b in &source[..end] {
        if b == b'\n' {
            row = row.saturating_add(1);
            column = 0;
        } else {
            column = column.saturating_add(1);
        }
    }

    crate::pure_parser::Point { row, column }
}

#[cfg(feature = "pure-rust")]
fn diagnostic_end_for_byte(source: &[u8], start: usize) -> usize {
    source.get(start..).map_or(source.len(), |tail| {
        start + crate::lex::native_callback::recovery_width(tail)
    })
}

#[cfg(feature = "pure-rust")]
pub(crate) use crate::diagnostic_format::END_OF_INPUT;

#[cfg(feature = "pure-rust")]
fn symbol_name_for_diagnostic(
    lang: &crate::pure_parser::TSLanguage,
    symbol: crate::pure_parser::TSSymbol,
) -> String {
    if (symbol as u32) >= lang.symbol_count {
        return format!("symbol {symbol} (out of bounds)");
    }

    // SAFETY: `symbol` is bounds-checked above. Generated language metadata
    // points to static arrays that live for the whole parse.
    unsafe {
        let public_symbol = if !lang.public_symbol_map.is_null() {
            *lang.public_symbol_map.add(symbol as usize)
        } else {
            symbol
        };

        if lang.symbol_names.is_null() {
            return format!("symbol {symbol} (public {public_symbol})");
        }

        // `symbol` is the table-column symbol reported by the parser. Generated
        // symbol names are emitted in that same column order; the public symbol
        // map can contain sparse Adze `SymbolId`s and must not be used as an
        // index into the column-ordered name array.
        let symbol_ptr = *lang.symbol_names.add(symbol as usize);
        if symbol_ptr.is_null() {
            return format!("symbol {symbol} (public {public_symbol})");
        }

        // `end` is the table's own name, and a grammar can have a token
        // spelled the same way.
        if symbol == lang.eof_symbol {
            return END_OF_INPUT.to_string();
        }
        let raw_name = CStr::from_ptr(symbol_ptr as *const c_char)
            .to_string_lossy()
            .to_string();
        crate::diagnostic_format::diagnostic_symbol_name(raw_name)
    }
}

#[cfg(feature = "pure-rust")]
fn diagnostic_found_name_for_error(
    input: &str,
    lang: &crate::pure_parser::TSLanguage,
    found: crate::pure_parser::TSSymbol,
    position: usize,
) -> String {
    if found == lang.eof_symbol && position < input.len() {
        return source_slice_name_for_diagnostic(input, position)
            .unwrap_or_else(|| symbol_name_for_diagnostic(lang, found));
    }

    if found == lang.eof_symbol {
        return END_OF_INPUT.to_string();
    }

    symbol_name_for_diagnostic(lang, found)
}

#[cfg(feature = "pure-rust")]
fn source_slice_name_for_diagnostic(input: &str, position: usize) -> Option<String> {
    let source = input.as_bytes();
    let start = position.min(source.len());
    if start >= source.len() {
        return None;
    }

    let end = diagnostic_end_for_byte(source, start);
    if input.is_char_boundary(start) && input.is_char_boundary(end) {
        return Some(input[start..end].to_string());
    }

    Some(format!("byte 0x{:02X}", source[start]))
}

#[cfg(feature = "pure-rust")]
fn expected_symbol_names_for_diagnostic(
    lang: &crate::pure_parser::TSLanguage,
    expected: &[crate::pure_parser::TSSymbol],
) -> Vec<String> {
    let mut names = expected
        .iter()
        .copied()
        .filter(|symbol| !is_extra_symbol_for_diagnostic(lang, *symbol))
        .map(|symbol| symbol_name_for_diagnostic(lang, symbol))
        // A NUL token has no name to show.
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

#[cfg(feature = "pure-rust")]
fn is_extra_symbol_for_diagnostic(
    lang: &crate::pure_parser::TSLanguage,
    symbol: crate::pure_parser::TSSymbol,
) -> bool {
    if (symbol as u32) >= lang.symbol_count || lang.symbol_metadata.is_null() {
        return false;
    }

    // SAFETY: `symbol` is bounds-checked above and `symbol_metadata` points to
    // one metadata byte per generated language symbol.
    unsafe { (*lang.symbol_metadata.add(symbol as usize) & 0x04) != 0 }
}

#[cfg(all(test, feature = "pure-rust"))]
mod tests {
    use super::*;

    #[test]
    fn engine_dispatch_policy_conflicted_without_glr_is_deterministic() {
        // Feature-independent decision (#896): the same assertions run
        // in glr and glr-off profiles because `glr_enabled` is explicit.
        assert_eq!(
            engine_dispatch_policy(false, false, true, false),
            EngineDispatch::DeterministicLr
        );
        assert_eq!(
            engine_dispatch_policy(true, false, true, true),
            EngineDispatch::DeterministicLr,
            "conflicted table without glr keeps the pure-rust diagnostics contract"
        );
        assert_eq!(
            engine_dispatch_policy(true, false, false, false),
            EngineDispatch::DeterministicLr
        );
        assert_eq!(
            engine_dispatch_policy(true, true, true, true),
            EngineDispatch::StreamingGlr
        );
        assert_eq!(
            engine_dispatch_policy(true, true, true, false),
            EngineDispatch::UnsupportedConflictedTable
        );
        assert_eq!(
            engine_dispatch_policy(true, true, false, false),
            EngineDispatch::LegacyGlrWithoutLexFn
        );
    }

    /// Typed extraction converts the whole streaming tree. Each point must
    /// equal the independent scan while the source is indexed only once.
    #[test]
    #[cfg(feature = "glr")]
    fn test_streaming_tree_conversion_indexes_source_once_and_keeps_exact_points() {
        use crate::subtree::{Subtree, SubtreeNode};
        use std::sync::Arc;

        let source = "a\r\n\u{e9}\t\u{1f642}\n\nlast".repeat(20);
        let node = |start: usize, end: usize| SubtreeNode {
            symbol_id: adze_ir::SymbolId(1),
            is_error: false,
            byte_range: start..end,
        };
        // Include offsets inside multibyte text and past the end of input.
        let children = (0..source.len() + 3)
            .map(|start| Arc::new(Subtree::new(node(start, start + 2), Vec::new())))
            .collect();
        let root = Subtree::new(node(0, source.len()), children);

        let before = crate::document::index_build_stats();
        let language = crate::pure_parser::work_budget_tests::eof_unwind_language();
        let converted = super::convert_subtree_to_pure(&root, language, &source);
        let after = crate::document::index_build_stats();

        assert_eq!((after.0 - before.0, after.1 - before.1), (1, source.len()));
        assert_eq!(converted.children.len(), source.len() + 3);
        let at = |byte| super::byte_to_point(source.as_bytes(), byte);
        let spans = (0..source.len() + 3).map(|start| (start, start + 2));
        let nodes = converted.children.iter().zip(spans);
        for (node, (start, end)) in nodes.chain([(&converted, (0, source.len()))]) {
            assert_eq!((node.start_byte, node.end_byte), (start, end));
            assert_eq!(node.start_point, at(start), "{start}");
            assert_eq!(node.end_point, at(end), "{end}");
        }
    }

    /// Shared-production witness for alias-rule resolution (#1060).
    ///
    /// RuleId(1) `A -> a` and RuleId(2) `A -> b` share ProductionId(0);
    /// resolution must return the RuleId whose RHS matches, not the first
    /// rule carrying the shared slot.
    #[test]
    #[cfg(feature = "glr")]
    fn test_shared_production_alias_rules_resolve_by_rule_identity() {
        use crate::glr_streaming_runtime::match_rule_id as match_production_rule_id;
        use adze_glr_core::{ParseRule, ParseTable};
        use adze_ir::{Grammar, ProductionId, Rule, Symbol, SymbolId};

        let s = SymbolId(10);
        let a = SymbolId(11);
        let t_a = SymbolId(1);
        let t_b = SymbolId(2);
        let mut grammar = Grammar::new("shared_prod".to_string());
        grammar.add_rule(Rule {
            lhs: s,
            rhs: vec![Symbol::NonTerminal(a)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(5),
        });
        grammar.add_rule(Rule {
            lhs: a,
            rhs: vec![Symbol::Terminal(t_a)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: a,
            rhs: vec![Symbol::Terminal(t_b)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        let parse_table = ParseTable {
            rules: vec![
                ParseRule { lhs: s, rhs_len: 1 },
                ParseRule { lhs: a, rhs_len: 1 },
                ParseRule { lhs: a, rhs_len: 1 },
            ],
            ..Default::default()
        };

        assert_eq!(
            match_production_rule_id(&parse_table, &grammar, a, [t_a].into_iter()),
            Some(1)
        );
        assert_eq!(
            match_production_rule_id(&parse_table, &grammar, a, [t_b].into_iter()),
            Some(2),
            "shared ProductionId(0) must not collapse A -> b onto RuleId(1)"
        );
        assert_eq!(
            match_production_rule_id(&parse_table, &grammar, s, [a].into_iter()),
            Some(0)
        );
    }
    use crate::pure_parser::{
        ExternalScanner, ParsedNode, Point, TSLanguage, TSLexState, TSParseAction, TSRule,
    };
    use core::ptr;

    #[test]
    #[cfg(feature = "glr")]
    fn given_error_symbol_named_error_when_converting_parse_node_then_marked_as_error() {
        let symbol_error = b"ERROR\0";
        let symbol_root = b"root\0";
        let symbol_names = [symbol_error.as_ptr(), symbol_root.as_ptr()];
        let language = TSLanguage {
            symbol_count: 2,
            symbol_names: symbol_names.as_ptr(),
            symbol_metadata: ptr::null(),
            ..FIELD_LANGUAGE
        };
        let parse_node = crate::parser_v4::ParseNode {
            symbol: adze_ir::SymbolId(0),
            symbol_id: adze_ir::SymbolId(0),
            start_byte: 0,
            end_byte: 0,
            field_name: None,
            alias_symbol_id: None,
            children: vec![],
        };

        let converted = convert_parse_node_v4_to_pure(&parse_node, &language, b"");
        assert!(converted.is_error);
    }

    #[test]
    #[cfg(feature = "glr")]
    fn given_empty_symbol_zero_node_when_name_lookup_absent_then_marked_error_by_shape() {
        let names = [c"root".as_ptr() as *const u8];
        let language = TSLanguage {
            symbol_count: 1,
            symbol_names: names.as_ptr(),
            symbol_metadata: ptr::null(),
            ..FIELD_LANGUAGE
        };
        let parse_node = crate::parser_v4::ParseNode {
            symbol: adze_ir::SymbolId(0),
            symbol_id: adze_ir::SymbolId(0),
            start_byte: 0,
            end_byte: 0,
            field_name: None,
            alias_symbol_id: None,
            children: vec![],
        };

        let converted = convert_parse_node_v4_to_pure(&parse_node, &language, b"");
        assert!(converted.is_error);
    }

    static FIELD_NAME_VALUE: &[u8] = b"value\0";
    static FIELD_NAME_NAME: &[u8] = b"name\0";

    #[repr(transparent)]
    struct FieldNames([*const u8; 2]);
    // SAFETY: The pointers refer to static byte string literals (`b"value\0"` and
    // `b"name\0"`) that are immutable and valid for the lifetime of the program.
    unsafe impl Sync for FieldNames {}

    static FIELD_NAMES: FieldNames =
        FieldNames([FIELD_NAME_VALUE.as_ptr(), FIELD_NAME_NAME.as_ptr()]);
    static LEX_MODES: [TSLexState; 1] = [TSLexState {
        lex_state: 0,
        external_lex_state: 0,
    }];

    static FIELD_LANGUAGE: TSLanguage = TSLanguage {
        version: 15,
        symbol_count: 0,
        alias_count: 0,
        token_count: 0,
        external_token_count: 0,
        state_count: 0,
        large_state_count: 0,
        production_id_count: 0,
        field_count: 2,
        max_alias_sequence_length: 0,
        production_id_map: ptr::null(),
        parse_table: ptr::null(),
        small_parse_table: ptr::null(),
        small_parse_table_map: ptr::null(),
        parse_actions: ptr::null::<TSParseAction>(),
        symbol_names: ptr::null(),
        field_names: FIELD_NAMES.0.as_ptr(),
        field_map_slices: ptr::null(),
        field_map_entries: ptr::null(),
        symbol_metadata: ptr::null(),
        public_symbol_map: ptr::null(),
        alias_map: ptr::null(),
        alias_sequences: ptr::null(),
        lex_modes: LEX_MODES.as_ptr(),
        lex_fn: None,
        keyword_lex_fn: None,
        keyword_capture_token: 0,
        external_scanner: ExternalScanner::default(),
        primary_state_ids: ptr::null(),
        production_lhs_index: ptr::null(),
        production_count: 0,
        eof_symbol: 0,
        rules: ptr::null::<TSRule>(),
        rule_count: 0,
    };

    fn node(
        symbol: u16,
        start: usize,
        end: usize,
        field_id: Option<u16>,
        children: Vec<ParsedNode>,
    ) -> ParsedNode {
        ParsedNode {
            symbol,
            children,
            start_byte: start,
            end_byte: end,
            start_point: Point {
                row: 0,
                column: start as u32,
            },
            end_point: Point {
                row: 0,
                column: end as u32,
            },
            is_extra: false,
            is_error: false,
            is_missing: false,
            is_named: true,
            field_id,
            display_alias: None,
            language: None,
            reuse: None,
        }
    }

    #[test]
    fn test_tuple_blank_consumes_its_slot_and_preserves_the_insertion_point() {
        let mut blank = node(2, 3, 3, None, vec![]);
        blank.is_named = false;
        let mut extra = node(1, 0, 2, None, vec![]);
        extra.is_extra = true;
        let value = node(3, 3, 4, None, vec![]);
        let root = node(9, 0, 4, None, vec![extra, blank, value]);
        let mut cursor = Some(TreeCursor::new(&root));
        let mut at = 0;
        type Field = crate::Spanned<Box<Option<String>>>;
        let field =
            extract_field_try::<Field, Field>(&mut cursor, b"   x", &mut at, "0", None).unwrap();
        assert_eq!((field.span, *field.value), ((3, 3), None));
        assert_eq!(at, 3);
        assert_eq!(
            extract_field::<String, String>(&mut cursor, b"   x", &mut at, "1", None),
            "x"
        );
        assert_eq!(at, 4);
        assert!(cursor.is_none());
    }

    #[test]
    fn test_tuple_optional_preserves_other_empty_occurrences() {
        for kind in ["named", "field", "missing", "error", "parent"] {
            let mut child = node(2, 1, 1, None, vec![]);
            child.is_named = kind == "named";
            child.is_error = kind == "error";
            child.is_missing = kind == "missing";
            if kind == "field" {
                child.field_id = Some(1);
            }
            if kind == "parent" {
                child.children.push(node(3, 1, 1, None, vec![]));
            }
            let root = node(9, 0, 1, None, vec![child]);
            let mut cursor = Some(TreeCursor::new(&root));
            let mut at = 0;
            assert_eq!(
                extract_field::<Option<()>, Option<()>>(&mut cursor, b"a", &mut at, "0", None),
                Some(()),
                "{kind}"
            );
            assert_eq!(at, 1);
            assert!(cursor.is_none());
        }
    }

    #[test]
    fn test_tuple_cursor_counts_non_extras_once_and_resets_both_indices() {
        let children = (0..64)
            .map(|i| {
                let mut child = node(1, i, i + 1, None, vec![]);
                child.is_extra = i % 3 == 0;
                child
            })
            .collect();
        let root = node(9, 0, 64, None, children);
        let mut cursor = TreeCursor::new(&root);
        for _ in 0..2 {
            assert!(cursor.goto_first_child());
            let mut count = 0;
            for i in 0..64 {
                assert_eq!(cursor.node().start_byte, i);
                assert_eq!(cursor.semantic_index, count);
                count += usize::from(i % 3 != 0);
                assert_eq!(cursor.goto_next_sibling(), i < 63);
            }
        }
    }

    #[test]
    fn given_parent_with_children_when_extracting_struct_then_cursor_starts_at_first_child() {
        // Given
        let first = node(11, 0, 1, None, vec![]);
        let second = node(22, 1, 2, None, vec![]);
        let root = node(99, 5, 7, None, vec![first, second]);

        // When
        let (first_symbol, initial_start_byte, can_move_to_second, second_symbol) =
            extract_struct_or_variant(&root, |cursor_opt, start_byte| {
                let cursor = cursor_opt
                    .as_mut()
                    .expect("cursor should start at first child");
                let first_symbol = cursor.node().symbol;
                let can_move_to_second = cursor.goto_next_sibling();
                let second_symbol = cursor.node().symbol;
                (first_symbol, *start_byte, can_move_to_second, second_symbol)
            });

        // Then
        assert_eq!(first_symbol, 11);
        assert_eq!(initial_start_byte, 5);
        assert!(can_move_to_second);
        assert_eq!(second_symbol, 22);
    }

    #[test]
    fn given_single_field_struct_when_extract_field_then_parent_node_is_extracted() {
        // Given
        let root = node(7, 2, 5, None, vec![]);
        let mut cursor_opt = Some(TreeCursor::new(&root));
        let mut last_idx = 0;

        // When
        let extracted: String = extract_field::<String, String>(
            &mut cursor_opt,
            b"xxabc",
            &mut last_idx,
            "value",
            None,
        );

        // Then
        assert_eq!(extracted, "abc");
        assert!(cursor_opt.is_none());
        assert_eq!(last_idx, 5);
    }

    #[test]
    fn given_unlabeled_children_when_extracting_named_field_then_result_is_default() {
        // Given
        let child1 = node(1, 0, 1, None, vec![]);
        let child2 = node(2, 1, 2, None, vec![]);
        let root = node(9, 0, 2, None, vec![child1, child2]);
        let mut cursor = TreeCursor::new(&root);
        assert!(cursor.goto_first_child());
        assert!(cursor.goto_next_sibling());
        let mut cursor_opt = Some(cursor);
        let mut last_idx = 1;

        // When
        let extracted: String = extract_field::<String, String>(
            &mut cursor_opt,
            b"ab",
            &mut last_idx,
            "missing_field",
            None,
        );

        // Then
        assert_eq!(extracted, "");
        assert_eq!(last_idx, 2);
        assert!(cursor_opt.is_some());
    }

    #[test]
    fn given_child_with_field_id_but_no_language_when_reading_field_name_then_returns_none() {
        // Given
        let child = node(2, 0, 1, Some(0), vec![]);
        let root = node(1, 0, 1, None, vec![child]);
        let mut cursor = TreeCursor::new(&root);
        assert!(cursor.goto_first_child());

        // When / Then
        assert_eq!(cursor.field_name(), None);
    }

    #[test]
    fn given_valid_field_table_when_reading_field_name_then_cursor_resolves_field_label() {
        // Given
        let child = node(2, 0, 1, Some(1), vec![]);
        let mut root = node(1, 0, 1, None, vec![child]);
        root.language = Some(&FIELD_LANGUAGE as *const _);
        let mut cursor = TreeCursor::new(&root);
        assert!(cursor.goto_first_child());

        // When / Then
        assert_eq!(cursor.field_name(), Some("name"));
    }

    #[test]
    fn given_public_symbol_map_when_converting_pure_node_then_uses_public_symbol_ids() {
        // Given
        let public_symbol_map = [0, 42, 7];
        let language = TSLanguage {
            symbol_count: 3,
            public_symbol_map: public_symbol_map.as_ptr(),
            ..FIELD_LANGUAGE
        };
        let (child, mut root) = crate::pure_parser::work_budget_tests::two_subtrees();
        root.field_id = Some(1);

        // When
        let parts = (root, vec![child], Vec::new(), Default::default());
        let converted = document_nodes_from_parts(parts, &language);

        // Then
        let top = converted.root();
        assert!(!converted.node(top).unwrap().is_error);
        assert_eq!(
            converted.node(top).unwrap().symbol_id,
            adze_ir::SymbolId(42)
        );
        assert_eq!(converted.field_name(top), Some("name"));
        let [child] = converted.children(top) else {
            panic!("the root has one child");
        };
        assert_eq!(
            converted.node(*child).unwrap().symbol_id,
            adze_ir::SymbolId(7)
        );
    }

    #[test]
    fn given_out_of_range_field_id_when_reading_field_name_then_returns_none() {
        // Given
        let child = node(2, 0, 1, Some(2), vec![]);
        let mut root = node(1, 0, 1, None, vec![child]);
        root.language = Some(&FIELD_LANGUAGE as *const _);
        let mut cursor = TreeCursor::new(&root);
        assert!(cursor.goto_first_child());

        // When / Then
        assert_eq!(cursor.field_name(), None);
    }

    #[test]
    fn given_struct_without_children_when_extracting_variant_then_cursor_is_absent() {
        // Given
        let root = node(77, 3, 9, None, vec![]);

        // When
        let (cursor_missing, start_byte) =
            extract_struct_or_variant(&root, |cursor_opt, idx| (cursor_opt.is_none(), *idx));

        // Then
        assert!(cursor_missing);
        assert_eq!(start_byte, 3);
    }

    #[test]
    fn given_missing_cursor_when_extracting_field_then_default_is_returned_without_advancing() {
        // Given
        let mut cursor_opt: Option<TreeCursor> = None;
        let mut last_idx = 4;

        // When
        let extracted: String = extract_field::<String, String>(
            &mut cursor_opt,
            b"abcdef",
            &mut last_idx,
            "name",
            None,
        );

        // Then
        assert_eq!(extracted, "");
        assert_eq!(last_idx, 4);
    }

    #[test]
    fn byte_to_point_tracks_newlines_and_columns() {
        let source = b"ab\ncde\nf";
        assert_eq!(byte_to_point(source, 0), Point { row: 0, column: 0 });
        assert_eq!(byte_to_point(source, 1), Point { row: 0, column: 1 });
        assert_eq!(byte_to_point(source, 2), Point { row: 0, column: 2 });
        assert_eq!(byte_to_point(source, 3), Point { row: 1, column: 0 });
        assert_eq!(byte_to_point(source, 4), Point { row: 1, column: 1 });
        assert_eq!(byte_to_point(source, 7), Point { row: 2, column: 0 });
        assert_eq!(byte_to_point(source, 99), Point { row: 2, column: 1 });
    }

    #[test]
    fn diagnostic_end_for_byte_advances_by_utf8_scalar() {
        let source = "aλ!".as_bytes();

        assert_eq!(diagnostic_end_for_byte(source, 0), 1);
        assert_eq!(diagnostic_end_for_byte(source, 1), 3);
        assert_eq!(diagnostic_end_for_byte(source, 3), 4);
        assert_eq!(diagnostic_end_for_byte(source, 4), 4);
        assert_eq!(diagnostic_end_for_byte(b"\xce\xbb\xff", 0), 2);
        assert_eq!(diagnostic_end_for_byte(b"\xce\xbb\xff", 2), 3);
        assert_eq!(diagnostic_end_for_byte(b"\xe2\x88", 0), 1);
        assert_eq!(diagnostic_end_for_byte(b"abc", usize::MAX), 3);
    }

    #[test]
    fn test_lr_work_limit_uses_explicit_cause_and_bounded_checkpoint() {
        let input = "λ!";
        let limit = crate::errors::ParserWorkLimit {
            limit: 10_000,
            completed_iterations: 10_000,
        };
        for (position, span) in [(1, 0..0), (usize::MAX, 3..3)] {
            let native = crate::pure_parser::ParseError {
                work_limit: Some(limit),
                position,
                point: Point { row: 0, column: 0 },
                // These cannot be token facts for a work refusal. In
                // particular, a nonzero found ID must not change its cause.
                expected: vec![u16::MAX],
                found: 1,
            };
            let typed = map_lr_parse_error(input, &FIELD_LANGUAGE, native, None);
            assert!(matches!(
                typed.reason,
                crate::errors::ParseErrorReason::ParserWorkLimit(actual) if actual == limit
            ));
            assert_eq!(typed.byte_span(), span);
            assert!(typed.expected.is_empty());
        }
    }

    #[test]
    fn test_lr_diagnostic_views_report_end_of_input_where_the_parser_did() {
        let names = [
            c"end".as_ptr() as *const u8,
            c"identifier".as_ptr() as *const u8,
            c",".as_ptr() as *const u8,
            c";".as_ptr() as *const u8,
        ];
        let language = TSLanguage {
            symbol_count: 4,
            token_count: 4,
            symbol_names: names.as_ptr(),
            ..FIELD_LANGUAGE
        };

        for (source, native_expected, span, found, expected) in [
            (
                "alpha;\n \t",
                vec![1],
                9..9,
                "end of input",
                vec!["identifier"],
            ),
            (
                "alpha,",
                vec![0, 1],
                6..6,
                "end of input",
                vec!["end of input", "identifier"],
            ),
            (
                "alpha,",
                vec![1, 2],
                6..6,
                "end of input",
                vec![",", "identifier"],
            ),
        ] {
            let native = crate::pure_parser::ParseError {
                work_limit: None,
                position: source.len(),
                point: byte_to_point(source.as_bytes(), source.len()),
                expected: native_expected,
                found: language.eof_symbol,
            };
            let typed = map_lr_parse_error(source, &language, native.clone(), None);
            let diagnostics = document_diagnostics_for_parse_errors(
                &IndexedSource::new(source),
                &language,
                &[native],
                &[],
            );
            assert_eq!(diagnostics.len(), 1);
            let diagnostic = &diagnostics[0];

            assert_eq!(typed.byte_span(), span);
            assert_eq!(diagnostic.byte_span(), span);
            assert_eq!(typed.expected, expected);
            assert_eq!(diagnostic.expected, expected);
            assert_eq!(diagnostic.found.as_deref(), Some(found));
            assert_eq!(
                diagnostic.point_range,
                crate::document::PointRange::from_byte_range(source, span)
            );
            assert_eq!(
                matches!(typed.reason, crate::errors::ParseErrorReason::UnexpectedEof),
                found == "end of input"
            );
        }
    }

    #[test]
    fn test_document_diagnostics_many_errors_build_line_index_once() {
        // #1068: one shared line index per diagnostic batch, not a prefix
        // rescan per error. Counters are the deterministic witness.
        let names = [
            c"end".as_ptr() as *const u8,
            c"identifier".as_ptr() as *const u8,
        ];
        let language = TSLanguage {
            symbol_count: 2,
            token_count: 2,
            symbol_names: names.as_ptr(),
            ..FIELD_LANGUAGE
        };
        let source = "alpha\nbeta\ngamma\ndelta\n";
        let errors: Vec<crate::pure_parser::ParseError> = (0..8)
            .map(|index| crate::pure_parser::ParseError {
                work_limit: None,
                position: index * 3,
                point: byte_to_point(source.as_bytes(), index * 3),
                expected: vec![1],
                found: 1,
            })
            .collect();
        let before = crate::document::index_build_stats();
        let diagnostics = document_diagnostics_for_parse_errors(
            &IndexedSource::new(source),
            &language,
            &errors,
            &[],
        );
        let after = crate::document::index_build_stats();
        assert_eq!(diagnostics.len(), errors.len());
        assert_eq!(after.0 - before.0, 1, "one line-index build per batch");
        assert_eq!(
            after.1 - before.1,
            source.len(),
            "source bytes inspected once, not once per diagnostic"
        );
        for diagnostic in &diagnostics {
            assert_eq!(
                diagnostic.point_range,
                crate::document::PointRange::from_byte_range(
                    source,
                    diagnostic.start_byte..diagnostic.end_byte
                )
            );
        }
    }

    #[test]
    fn test_lr_diagnostic_views_keep_a_token_named_end_of_input_apart_from_the_end() {
        // A grammar may name a token "end of input". Text before the end is
        // still an unexpected token, whatever its name.
        let source = "x";
        let names = [
            c"end".as_ptr() as *const u8,
            c"end of input".as_ptr() as *const u8,
            c"identifier".as_ptr() as *const u8,
        ];
        let language = TSLanguage {
            symbol_count: 3,
            token_count: 3,
            symbol_names: names.as_ptr(),
            ..FIELD_LANGUAGE
        };
        let native = crate::pure_parser::ParseError {
            work_limit: None,
            position: 0,
            point: Point { row: 0, column: 0 },
            expected: vec![2],
            found: 1,
        };
        assert_ne!(native.found, language.eof_symbol);
        assert!(native.position < source.len());
        let typed = map_lr_parse_error(source, &language, native.clone(), None);
        let indexed = IndexedSource::new(source);
        let diagnostics =
            document_diagnostics_for_parse_errors(&indexed, &language, &[native], &[]);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].found.as_deref(), Some("x"));
        assert_eq!(diagnostics[0].byte_span(), 0..1);
        assert_eq!(diagnostics[0].expected, ["identifier"]);

        let grammar = adze_ir::Grammar::new("legacy_eof_name".to_string());
        let table = adze_glr_core::ParseTable::default();
        let root = synthetic_document_root_for_errors(
            source,
            DocumentStart {
                id: adze_ir::SymbolId(2),
                error_id: adze_ir::SymbolId(0),
            },
            &diagnostics,
        );
        let document = crate::document::AdzeDocument::from_parse_result_with_diagnostics(
            &indexed,
            crate::document::SourceNodes::from_parse_node(&root),
            diagnostics.len(),
            crate::document::DocumentRuntime {
                language_name: "legacy_eof_name",
                grammar: &grammar,
                parse_table: &table,
                field_schema: crate::document::DocumentFieldSchema::Unavailable,
                pure_language: None,
                shared_metadata: None,
            },
            diagnostics,
        );
        let projected = document
            .ast::<()>()
            .expect_err("recorded diagnostics reject extraction before the converter");
        assert_eq!(projected.len(), 1);
        for error in [&typed, &projected[0]] {
            assert!(matches!(
                error.reason,
                crate::errors::ParseErrorReason::UnexpectedToken(_)
            ));
            assert_eq!(error.byte_span(), 0..1);
            assert_eq!(error.expected, ["identifier"]);
        }
    }

    #[test]
    fn expected_symbol_names_for_diagnostic_are_sorted_and_deduped() {
        let names = [
            c"ERROR".as_ptr() as *const u8,
            c"_whitespace".as_ptr() as *const u8,
            c"plus".as_ptr() as *const u8,
            c"number".as_ptr() as *const u8,
        ];
        let metadata = [0, 0x04, 0, 0];
        let language = TSLanguage {
            symbol_count: 4,
            token_count: 4,
            symbol_names: names.as_ptr(),
            symbol_metadata: metadata.as_ptr(),
            ..FIELD_LANGUAGE
        };

        let expected = expected_symbol_names_for_diagnostic(&language, &[3, 2, 1, 3]);
        assert_eq!(expected, vec!["number".to_string(), "plus".to_string()]);
        assert_eq!(
            crate::diagnostic_format::unexpected_token_message("ERROR".to_string(), expected),
            "ERROR; expected one of: number, plus"
        );
    }

    #[test]
    fn expected_symbol_names_for_diagnostic_handles_sparse_public_map() {
        let names = [
            c"end".as_ptr() as *const u8,
            c"number".as_ptr() as *const u8,
            c"expr".as_ptr() as *const u8,
        ];
        let metadata = [0, 0, 0];
        let public_symbol_map = [0, 7, 11];
        let language = TSLanguage {
            symbol_count: 3,
            token_count: 2,
            symbol_names: names.as_ptr(),
            symbol_metadata: metadata.as_ptr(),
            public_symbol_map: public_symbol_map.as_ptr(),
            ..FIELD_LANGUAGE
        };

        let expected = expected_symbol_names_for_diagnostic(&language, &[1]);

        assert_eq!(expected, vec!["number".to_string()]);
    }

    #[test]
    fn expected_symbol_names_for_diagnostic_uses_column_names_with_dense_public_remap() {
        let names = [
            c"end".as_ptr() as *const u8,
            c"number".as_ptr() as *const u8,
            c"expr".as_ptr() as *const u8,
        ];
        let metadata = [0, 0, 0];
        let public_symbol_map = [0, 2, 1];
        let language = TSLanguage {
            symbol_count: 3,
            token_count: 2,
            symbol_names: names.as_ptr(),
            symbol_metadata: metadata.as_ptr(),
            public_symbol_map: public_symbol_map.as_ptr(),
            ..FIELD_LANGUAGE
        };

        let expected = expected_symbol_names_for_diagnostic(&language, &[1]);

        assert_eq!(expected, vec!["number".to_string()]);
    }

    #[test]
    fn expected_symbol_names_for_diagnostic_normalize_hidden_pattern_names() {
        let names = [
            c"end".as_ptr() as *const u8,
            c"_/[a-z_]+/".as_ptr() as *const u8,
        ];
        let metadata = [0, 0];
        let language = TSLanguage {
            symbol_count: 2,
            token_count: 2,
            symbol_names: names.as_ptr(),
            symbol_metadata: metadata.as_ptr(),
            ..FIELD_LANGUAGE
        };

        let expected = expected_symbol_names_for_diagnostic(&language, &[1]);

        assert_eq!(expected, vec!["identifier".to_string()]);
    }

    #[test]
    #[cfg(feature = "glr")]
    fn given_parse_node_with_known_field_name_when_converting_then_field_id_is_preserved() {
        let parse_node = crate::parser_v4::ParseNode {
            symbol: adze_ir::SymbolId(1),
            symbol_id: adze_ir::SymbolId(1),
            start_byte: 0,
            end_byte: 1,
            field_name: Some("name".to_string()),
            alias_symbol_id: None,
            children: vec![],
        };

        let converted = convert_parse_node_v4_to_pure(&parse_node, &FIELD_LANGUAGE, b"x");
        assert_eq!(converted.field_id, Some(1));
    }

    #[test]
    #[cfg(feature = "glr")]
    fn given_nested_parse_nodes_with_field_names_when_converting_then_nested_field_ids_are_preserved()
     {
        let parse_node = crate::parser_v4::ParseNode {
            symbol: adze_ir::SymbolId(1),
            symbol_id: adze_ir::SymbolId(1),
            start_byte: 0,
            end_byte: 2,
            field_name: None,
            alias_symbol_id: None,
            children: vec![crate::parser_v4::ParseNode {
                symbol: adze_ir::SymbolId(2),
                symbol_id: adze_ir::SymbolId(2),
                start_byte: 0,
                end_byte: 2,
                field_name: Some("value".to_string()),
                alias_symbol_id: None,
                children: vec![crate::parser_v4::ParseNode {
                    symbol: adze_ir::SymbolId(3),
                    symbol_id: adze_ir::SymbolId(3),
                    start_byte: 0,
                    end_byte: 1,
                    field_name: Some("name".to_string()),
                    alias_symbol_id: None,
                    children: vec![],
                }],
            }],
        };

        let converted = convert_parse_node_v4_to_pure(&parse_node, &FIELD_LANGUAGE, b"xy");
        assert_eq!(converted.children[0].field_id, Some(0));
        assert_eq!(converted.children[0].children[0].field_id, Some(1));
    }

    #[test]
    #[cfg(feature = "glr")]
    fn given_parse_node_with_missing_or_unknown_field_when_converting_then_field_id_is_none() {
        let absent = crate::parser_v4::ParseNode {
            symbol: adze_ir::SymbolId(1),
            symbol_id: adze_ir::SymbolId(1),
            start_byte: 0,
            end_byte: 1,
            field_name: None,
            alias_symbol_id: None,
            children: vec![],
        };
        let unknown = crate::parser_v4::ParseNode {
            symbol: adze_ir::SymbolId(1),
            symbol_id: adze_ir::SymbolId(1),
            start_byte: 0,
            end_byte: 1,
            field_name: Some("does_not_exist".to_string()),
            alias_symbol_id: None,
            children: vec![],
        };

        let converted_absent = convert_parse_node_v4_to_pure(&absent, &FIELD_LANGUAGE, b"x");
        let converted_unknown = convert_parse_node_v4_to_pure(&unknown, &FIELD_LANGUAGE, b"x");
        assert_eq!(converted_absent.field_id, None);
        assert_eq!(converted_unknown.field_id, None);
    }
}
