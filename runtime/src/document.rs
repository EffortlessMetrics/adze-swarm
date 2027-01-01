//! Native parse documents and borrowed views over the selected syntax tree.
//!
//! A document snapshot owns source, syntax, language, diagnostics and
//! ambiguity facts. Cloning a document shares that immutable snapshot.

pub use crate::glr_parser::AmbiguitySummary;
use crate::parser_v4::ParseNode;
use adze_glr_core::{ParseTable, SymbolMetadata as TableSymbolMetadata};
use std::sync::Arc;

mod changed_ranges;
mod field_projection;
pub use field_projection::{FieldProjectionError, FieldProjectionView, ProjectedTarget};
mod diagnostics;
#[cfg(feature = "ts-compat")]
mod edited;
pub(crate) mod engine_tree;
#[cfg(feature = "serialization")]
mod json_projection;
mod lazy;
mod node_diagnostics;
mod place;
mod reparse;
mod runtime_metadata;
mod source_nodes;
mod source_position;
mod source_text;
#[cfg(feature = "query")]
mod supertypes;
mod syntax_tree;
mod tree_builder;
mod typed_ast;
pub(crate) mod typed_conversion;
mod vector_fields;
#[cfg(feature = "ts-compat")]
mod visible_tree;

use changed_ranges::conservative_changed_ranges;
use diagnostics::{attach_related_nodes, build_diagnostics};
#[cfg(feature = "ts-compat")]
pub(crate) use edited::Older;
pub(crate) use engine_tree::{EngineSymbols, EngineTree};
#[cfg(feature = "serialization")]
use json_projection::{
    ambiguity_to_json, diagnostic_to_json, document_to_json_string, node_to_document_json,
};
use lazy::{Diagnostics, Syntax};
use node_diagnostics::NodeDiagnostics;
pub(crate) use place::{EdgeRef, Ids, NodeRef, TreeView};
pub(crate) use reparse::DocumentParser;
pub use reparse::{ParseOptions, SourceEdit};
pub(crate) use runtime_metadata::{DocumentFieldSchema, DocumentRuntime, SharedLanguageMetadata};
pub use runtime_metadata::{IncrementalFallbackReason, ParseMetadata};
pub(crate) use source_nodes::{SourceNode, SourceNodes};
#[cfg(any(test, all(feature = "runtime-e2e", feature = "pure-rust")))]
pub(crate) use source_position::index_build_stats;
pub use source_position::{DocumentPoint, PointRange};
pub(crate) use source_position::{IndexedSource, SourceLineIndex};
pub(crate) use source_text::Source;
use tree_builder::build_flat_tree;
use typed_ast::TypedAstExtractionTarget;
pub use typed_ast::{Provenance, SyntheticReason, TypedAst};
use typed_conversion::flat_subtree_to_parsed_node;

use adze_ir::{Grammar, SymbolId};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;
use std::ops::Range;

/// Nonzero public field identifier used by native document field metadata.
///
/// This matches Tree-sitter's public field-id convention: ID 0 is the
/// sentinel and real field names start at 1.
pub type FieldId = NonZeroU16;

/// Experimental schema identifier for native document JSON output.
#[cfg(feature = "serialization")]
pub const ADZE_DOCUMENT_JSON_SCHEMA: &str = "adze.document.v1";

/// Explicit outcome of a parse that produced an [`AdzeDocument`].
///
/// This is a pre-1.0 experimental contract. It distinguishes a clean parse
/// from a recovered document (diagnostics plus a trustworthy selected tree)
/// and from a failed document (diagnostics without any trustworthy selected
/// tree content). Failures too severe to construct a document at all are
/// reported by `parse_document()` returning `Err`, not by a document with
/// the `Failed` outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseOutcome {
    /// Clean parse: no diagnostics and no error facts in the selected tree.
    Complete,
    /// Recovered parse: diagnostics exist, and the selected tree still
    /// contains trustworthy named syntax.
    Recovered,
    /// Failed parse: diagnostics exist, and the selected tree contains no
    /// trustworthy named syntax (for example a synthetic error root after a
    /// severe lexer or parser failure).
    Failed,
}

impl ParseOutcome {
    /// Stable lowercase name used by JSON and CLI projections.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Recovered => "recovered",
            Self::Failed => "failed",
        }
    }
}

/// A native parse-product document.
///
/// `AdzeDocument` owns the source text and the parser's selected concrete
/// syntax tree. Additional views should project from this document instead of
/// reparsing or constructing a separate parse truth.
///
/// Threads can share a document or move it. A clone shares the content.
#[derive(Clone, Debug)]
pub struct AdzeDocument {
    snapshot: Arc<DocumentSnapshot>,
    metadata: ParseMetadata,
    pure_language: Option<&'static crate::pure_parser::TSLanguage>,
    parser: Option<DocumentParser>,
}

/// A failed streaming invocation has exactly one native diagnostic. Its
/// token text, span and expected symbols live in that diagnostic. Preserve
/// the discriminator so user token spelling cannot change its meaning.
#[cfg(all(feature = "pure-rust", feature = "glr"))]
#[derive(Clone, Copy, Debug)]
pub(crate) enum StreamingRejection {
    StackLimit(usize),
    Token,
    Eof,
}

#[derive(Clone, Debug)]
struct DocumentSnapshot {
    source: Source,
    syntax: Syntax,
    language: Arc<LanguageMetadata>,
    projection: field_projection::Projection,
    /// The tree without hidden rules, once the compatibility view asks for it.
    #[cfg(feature = "ts-compat")]
    shown: std::sync::OnceLock<Option<SyntaxTree>>,
    /// Those of an engine tree are made when somebody asks.
    diagnostics: std::sync::OnceLock<Diagnostics>,
    #[cfg(all(feature = "pure-rust", feature = "glr"))]
    streaming_rejection: Option<StreamingRejection>,
    ambiguities: Vec<AmbiguitySummary>,
    /// Whether the tree has a node for each supertype. The LR parser leaves out
    /// those with a single child.
    #[cfg(all(feature = "pure-rust", feature = "glr"))]
    keeps_hidden: bool,
    /// Set if the parse did not look for ambiguities.
    #[cfg(all(feature = "pure-rust", feature = "glr"))]
    later_ambiguities: Option<LaterAmbiguities>,
}

/// Ambiguities to find once somebody asks for them, and those found.
#[cfg(all(feature = "pure-rust", feature = "glr"))]
#[derive(Clone, Debug)]
struct LaterAmbiguities {
    search: crate::__private::LaterAmbiguities,
    found: std::sync::OnceLock<Vec<AmbiguitySummary>>,
}

impl AdzeDocument {
    pub(crate) fn from_parse_result(
        source: &str,
        root: ParseNode,
        error_count: usize,
        language_name: &str,
        grammar: &Grammar,
        parse_table: &ParseTable,
    ) -> Self {
        let runtime = DocumentRuntime {
            language_name,
            grammar,
            parse_table,
            field_schema: DocumentFieldSchema::CompleteIr,
            pure_language: None,
            shared_metadata: None,
        };
        let language = Arc::new(LanguageMetadata::from_runtime(
            runtime.language_name,
            runtime.grammar,
            runtime.parse_table,
        ));
        let syntax = build_flat_tree(&root, source, &language, error_count);
        drop(root);
        let diagnostics = build_diagnostics(&syntax, error_count, source);
        Self::from_parse_result_with_built_parts(
            source,
            error_count,
            runtime,
            language,
            syntax,
            diagnostics,
            Vec::new(),
        )
    }

    pub(crate) fn from_parse_result_with_diagnostics(
        source: &IndexedSource<'_>,
        root: SourceNodes<'_>,
        error_count: usize,
        runtime: DocumentRuntime<'_>,
        diagnostics: Vec<ParseDiagnostic>,
    ) -> Self {
        Self::from_parse_result_with_diagnostics_and_ambiguities(
            source,
            root,
            error_count,
            runtime,
            diagnostics,
            Vec::new(),
        )
    }

    pub(crate) fn from_parse_result_with_diagnostics_and_ambiguities(
        source: &IndexedSource<'_>,
        mut root: SourceNodes<'_>,
        error_count: usize,
        runtime: DocumentRuntime<'_>,
        diagnostics: Vec<ParseDiagnostic>,
        ambiguities: Vec<crate::glr_parser::AmbiguitySummary>,
    ) -> Self {
        let build = || Self::language_metadata(&runtime);
        let language = match runtime.shared_metadata {
            Some(shared) => shared.get_or_build(runtime.language_name, runtime.field_schema, build),
            None => Arc::new(build()),
        };
        let syntax = match runtime.field_schema {
            DocumentFieldSchema::Generated(_, Some(program))
                if program.projection_revision
                    == adze_tablegen::field_projection::VECTOR_PROJECTION_REVISION
                    && error_count == 0
                    && diagnostics.is_empty() =>
            {
                tree_builder::build_vector_tree(&mut root, source.positions(), &language, program)
            }
            _ => tree_builder::build_from_index(&root, source.positions(), &language, error_count),
        };
        drop(root);
        Self::from_parse_result_with_built_parts(
            source.text(),
            error_count,
            runtime,
            language,
            syntax,
            diagnostics,
            ambiguities,
        )
    }

    fn from_parse_result_with_built_parts(
        source: &str,
        error_count: usize,
        runtime: DocumentRuntime<'_>,
        language: Arc<LanguageMetadata>,
        syntax: SyntaxTree,
        diagnostics: Vec<ParseDiagnostic>,
        ambiguities: Vec<crate::glr_parser::AmbiguitySummary>,
    ) -> Self {
        let mut diagnostics = diagnostics;
        attach_related_nodes(&syntax, &mut diagnostics);
        let mut document = Self {
            snapshot: Arc::new(DocumentSnapshot {
                source: source.to_owned().into(),
                projection: field_projection::Projection::default(),
                #[cfg(feature = "ts-compat")]
                shown: std::sync::OnceLock::new(),
                syntax: syntax.into(),
                language,
                diagnostics: Diagnostics::from(diagnostics).into(),
                #[cfg(all(feature = "pure-rust", feature = "glr"))]
                streaming_rejection: None,
                ambiguities,
                #[cfg(all(feature = "pure-rust", feature = "glr"))]
                keeps_hidden: false,
                #[cfg(all(feature = "pure-rust", feature = "glr"))]
                later_ambiguities: None,
            }),
            metadata: ParseMetadata::new(error_count),
            pure_language: runtime.pure_language,
            parser: None,
        };
        if matches!(runtime.field_schema, DocumentFieldSchema::CompleteIr) {
            document.bind_complete_ir_projection(runtime.grammar, runtime.parse_table);
        }
        document
    }

    fn language_metadata(runtime: &DocumentRuntime<'_>) -> LanguageMetadata {
        LanguageMetadata::from_runtime_with_schema(
            runtime.language_name,
            runtime.grammar,
            runtime.parse_table,
            runtime.field_schema,
            |id| {
                #[cfg(feature = "pure-rust")]
                if let Some(language) = runtime.pure_language {
                    return crate::__private::public_table_symbol_id(
                        language,
                        runtime.parse_table,
                        id,
                    );
                }
                id
            },
        )
    }

    #[cfg(all(feature = "pure-rust", feature = "glr"))]
    pub(crate) fn with_streaming_rejection(mut self, kind: StreamingRejection) -> Self {
        Arc::make_mut(&mut self.snapshot).streaming_rejection = Some(kind);
        self
    }

    #[cfg(all(feature = "pure-rust", feature = "glr"))]
    pub(crate) fn with_hidden_rules(mut self) -> Self {
        Arc::make_mut(&mut self.snapshot).keeps_hidden = true;
        self
    }

    #[cfg(all(feature = "pure-rust", feature = "glr"))]
    pub(crate) fn with_later_ambiguities(
        mut self,
        search: crate::__private::LaterAmbiguities,
    ) -> Self {
        Arc::make_mut(&mut self.snapshot).later_ambiguities = Some(LaterAmbiguities {
            search,
            found: std::sync::OnceLock::new(),
        });
        self
    }

    /// Whether the parser was generated from a Tree-sitter grammar.
    #[cfg(feature = "query")]
    pub(crate) fn is_imported(&self) -> bool {
        #[cfg(feature = "pure-rust")]
        return (self.pure_language).is_some_and(|language| language.is_imported());
        #[cfg(not(feature = "pure-rust"))]
        false
    }

    /// The extras that are rules with parts, such as a comment with a marker.
    /// Their kinds have no extra flag, because the rule can also stand elsewhere.
    #[cfg(feature = "query")]
    pub(crate) fn extra_rules(&self) -> Vec<SymbolId> {
        #[cfg(feature = "pure-rust")]
        if let Some(language) = self.pure_language {
            return crate::pure_parser::extra::extra_rules(language);
        }
        Vec::new()
    }

    pub(crate) fn matches_native_language(
        &self,
        language: &'static crate::pure_parser::TSLanguage,
    ) -> bool {
        self.pure_language
            .is_some_and(|actual| crate::generated_identity::matches_language(actual, language))
    }

    /// Return the generic native CST view.
    pub fn tree(&self) -> AdzeTree<'_> {
        AdzeTree { document: self }
    }

    /// Return language metadata recorded for this document.
    pub fn language(&self) -> &LanguageMetadata {
        &self.snapshot.language
    }

    /// Validate every field-carrying edge against canonical field facts.
    ///
    /// This walks the flat selected tree and resolves each edge's field id
    /// through the document language: unknown field ids, field names the
    /// schema never declares, and fields attached to node kinds the schema
    /// never grants them to all fail with a structured
    /// [`FieldValidationError`] instead of degrading into silent empty
    /// results downstream. See [`SyntaxTree::validate_fields`].
    pub fn validate_fields(&self) -> Result<(), FieldValidationError> {
        self.syntax().validate_fields(self.language())
    }

    /// Validate every unfielded child edge against canonical child facts
    /// (node-types `children`, including repeat carriers).
    pub fn validate_children(&self) -> Result<(), ChildValidationError> {
        self.syntax().validate_children(self.language())
    }

    /// Return structured diagnostics recorded for this parse.
    ///
    /// A document from a grammar that `build.rs` imported from Tree-sitter finds
    /// them when somebody first asks, unless a limit from
    /// [`parse_stop`](crate::parse_stop) was in force during the parse. If such a
    /// limit ends that later search, the slice has one diagnostic that says so,
    /// at byte 0. Nothing is kept then, and a later call searches again.
    pub fn diagnostics(&self) -> &[ParseDiagnostic] {
        &self.all_diagnostics().list
    }

    fn all_diagnostics(&self) -> &Diagnostics {
        let known = &self.snapshot.diagnostics;
        if let Some(found) = known.get() {
            return found;
        }
        let engine = self.engine().filter(|_| self.metadata.error_count > 0);
        let find = |stop| engine.and_then(|engine| engine.diagnostics(self, stop));
        if engine.is_some() && crate::parse_stop::is_limited() {
            return match crate::parse_stop::watched(|| find(crate::parse_stop::requested)) {
                Ok(list) => known.get_or_init(|| list.unwrap_or_default().into()),
                Err(cause) => Diagnostics::stopped(cause),
            };
        }
        known.get_or_init(|| find(lazy::never_stop).unwrap_or_default().into())
    }

    /// The tree of the engine, if that made this document.
    fn engine(&self) -> Option<&EngineTree> {
        self.snapshot.syntax.engine.as_ref()
    }

    /// Return the explicit outcome of the parse that produced this document.
    ///
    /// The outcome is derived from the recorded diagnostics and selected
    /// tree facts. When recovery was necessary, at least one named, non-error
    /// node below the root makes the outcome `Recovered`. A root containing only
    /// synthetic errors or missing tokens yields `Failed`, including at EOF.
    pub fn outcome(&self) -> ParseOutcome {
        // The root's aggregate flag includes error and missing descendants,
        // even when the producer did not supply a diagnostic or error count.
        if let Some(engine) = self.engine() {
            return engine.outcome();
        }
        if self.diagnostics().is_empty() && !self.tree().has_errors() {
            return ParseOutcome::Complete;
        }

        // The root wrapper (index 0) is document structure, not content.
        let has_trustworthy_content = self
            .syntax()
            .nodes
            .iter()
            .skip(1)
            .any(|record| record.flags().is_named() && !record.flags().is_error());

        if has_trustworthy_content {
            ParseOutcome::Recovered
        } else {
            ParseOutcome::Failed
        }
    }

    /// Return GLR ambiguity summaries recorded for this document.
    ///
    /// The alpha document path records summaries only when generated
    /// `parse_document()` routes through the true-GLR runtime. Conflict-free
    /// documents return an empty slice.
    ///
    /// A document from a grammar that `build.rs` imported from Tree-sitter
    /// looks for ambiguities when this is first called, unless
    /// `ambiguity_budget::with_ambiguity_limit`
    /// was in force. That parses the text again and can take longer than the
    /// first parse. The slice is empty if the text has more readings than the
    /// built-in limit allows. It is also empty if a limit from `parse_stop`
    /// around this call ends the search, and then does not mean that the text
    /// has only one reading. A later call searches again. In text with a
    /// mistake, the readings are those around Adze's own repair of it, so the
    /// summary does not say which one the document has.
    pub fn ambiguities(&self) -> &[AmbiguitySummary] {
        #[cfg(all(feature = "pure-rust", feature = "glr"))]
        if let Some(later) = &self.snapshot.later_ambiguities {
            let find = || later.search.find(self.source_text());
            if later.found.get().is_none() && crate::parse_stop::is_limited() {
                // Keep only the answer of a search that came to its end.
                return match find() {
                    Ok(found) => later.found.get_or_init(|| found),
                    Err(_) => &[],
                };
            }
            return later.found.get_or_init(|| find().unwrap_or_default());
        }
        &self.snapshot.ambiguities
    }

    /// Return the canonical flat selected-tree records.
    ///
    /// Compatibility projections (notably ts-compat) and the query matcher
    /// resolve traversal, ranges, and flags from these facts instead of
    /// cloning or searching a recursive tree.
    pub(crate) fn syntax(&self) -> &SyntaxTree {
        &self.snapshot.syntax
    }

    /// The selected tree without hidden rules. It has its own node IDs. The
    /// first call builds it, and every handle of this document shares it.
    #[cfg(feature = "ts-compat")]
    pub(crate) fn shown_syntax(&self) -> &SyntaxTree {
        self.snapshot
            .shown
            .get_or_init(|| match self.engine() {
                Some(engine) => engine.flat(adze_engine::view::Shape::Visible, lazy::never_stop),
                None => self.syntax().without_hidden(self.language()),
            })
            .as_ref()
            .unwrap_or_else(|| self.syntax())
    }

    /// Return parse metadata recorded for this document.
    pub fn metadata(&self) -> &ParseMetadata {
        &self.metadata
    }

    /// Return this document with metadata showing an incremental request fell
    /// back to a full reparse.
    ///
    /// This is an experimental lifecycle hook for parser/runtime integration.
    /// It records metadata only; it does not claim incremental reuse happened.
    #[must_use]
    pub fn with_full_reparse_fallback_metadata(
        mut self,
        reason: IncrementalFallbackReason,
    ) -> Self {
        self.metadata.incremental_requested = true;
        self.metadata.incremental_used = false;
        self.metadata.fallback_reason = Some(reason);
        self
    }

    /// Return the original source text.
    pub fn source_text(&self) -> &str {
        self.snapshot.source.as_str()
    }

    fn source(&self) -> &Source {
        &self.snapshot.source
    }

    /// Return the original source bytes.
    pub fn source_bytes(&self) -> &[u8] {
        self.source_text().as_bytes()
    }

    /// Return a UTF-8 source slice for a byte range.
    ///
    /// Returns `None` if the range is outside the document source or does not
    /// align to UTF-8 character boundaries.
    pub fn source_slice(&self, range: Range<usize>) -> Option<&str> {
        self.source_text().get(range)
    }

    /// Return conservative changed byte ranges between this document and a
    /// newer document.
    ///
    /// The returned ranges are byte ranges in `newer`'s source text. This is
    /// an experimental document-lifecycle helper: it reports a source-text
    /// range that changed, but does not claim node reuse, stable cross-document
    /// node identity, or incremental performance.
    pub fn changed_ranges(&self, newer: &Self) -> impl Iterator<Item = Range<usize>> {
        conservative_changed_ranges(self.source_text(), newer.source_text()).into_iter()
    }

    /// Return a schema-versioned JSON value for this native document.
    ///
    /// This experimental projection is intended for canaries and future CLI or
    /// WASM output work. It serializes the selected generic CST, diagnostics,
    /// ambiguity summaries, and metadata from the same document; it is not a
    /// stable `adze-json` contract.
    #[cfg(feature = "serialization")]
    pub fn to_json_value(&self) -> serde_json::Value {
        // Move the built child values into their parents instead of
        // interpolating them through `json!`, which re-serializes by
        // reference and would deep-clone the whole tree a second time.
        // Key insertion order matches the former `json!` literal exactly.
        let mut source_object = serde_json::Map::new();
        source_object.insert(
            "byte_len".to_string(),
            serde_json::Value::from(self.source_bytes().len()),
        );
        let mut language_object = serde_json::Map::new();
        language_object.insert(
            "name".to_string(),
            serde_json::Value::String(self.language().name().to_string()),
        );
        let mut metadata_object = serde_json::Map::new();
        metadata_object.insert(
            "outcome".to_string(),
            serde_json::Value::String(self.outcome().as_str().to_string()),
        );
        metadata_object.insert(
            "error_count".to_string(),
            serde_json::Value::from(self.metadata().error_count),
        );
        metadata_object.insert(
            "incremental_requested".to_string(),
            serde_json::Value::from(self.metadata().incremental_requested),
        );
        metadata_object.insert(
            "incremental_used".to_string(),
            serde_json::Value::from(self.metadata().incremental_used),
        );
        metadata_object.insert(
            "fallback_reason".to_string(),
            self.metadata()
                .fallback_reason
                .as_ref()
                .map(|reason| serde_json::Value::String(reason.as_str().to_string()))
                .unwrap_or(serde_json::Value::Null),
        );
        let mut tree_object = serde_json::Map::new();
        tree_object.insert(
            "root".to_string(),
            node_to_document_json(self.tree().root()),
        );
        let mut document_object = serde_json::Map::new();
        document_object.insert(
            "schema".to_string(),
            serde_json::Value::String(ADZE_DOCUMENT_JSON_SCHEMA.to_string()),
        );
        document_object.insert(
            "source".to_string(),
            serde_json::Value::Object(source_object),
        );
        document_object.insert(
            "language".to_string(),
            serde_json::Value::Object(language_object),
        );
        document_object.insert(
            "metadata".to_string(),
            serde_json::Value::Object(metadata_object),
        );
        document_object.insert(
            "diagnostics".to_string(),
            serde_json::Value::Array(
                self.diagnostics()
                    .iter()
                    .map(diagnostic_to_json)
                    .collect::<Vec<_>>(),
            ),
        );
        document_object.insert(
            "ambiguities".to_string(),
            serde_json::Value::Array(
                self.ambiguities()
                    .iter()
                    .map(ambiguity_to_json)
                    .collect::<Vec<_>>(),
            ),
        );
        document_object.insert("tree".to_string(), serde_json::Value::Object(tree_object));
        serde_json::Value::Object(document_object)
    }

    /// Render this document as a compact JSON string without building a
    /// deep `serde_json::Value`.
    ///
    /// The output is byte-identical to
    /// `serde_json::to_string(&self.to_json_value())` for documents whose
    /// `Value` projection can be built and rendered safely. Unlike that
    /// composition, this method walks the tree with an explicit heap stack,
    /// so deeply nested documents (whose `Value` build, serialization, or
    /// drop would overflow the call stack) render successfully. Prefer this
    /// method over `to_json_value` when only the rendered string is needed.
    #[cfg(feature = "serialization")]
    pub fn to_json_string(&self) -> String {
        document_to_json_string(self)
    }

    /// Return diagnostics directly related to a document-local node id.
    pub fn diagnostics_for_node(
        &self,
        node_id: NodeId,
    ) -> impl Iterator<Item = &ParseDiagnostic> + '_ {
        let all = self.all_diagnostics();
        (all.by_node.indices(node_id)).filter_map(|index| all.list.get(index))
    }

    /// Extract a typed AST from this document's selected tree.
    ///
    /// This alpha view is available for generated pure-Rust documents, where
    /// the document retains the generated language metadata needed by
    /// [`Extract`](crate::Extract). Documents with parser diagnostics return
    /// those diagnostics as parse errors instead of extracting from recovered
    /// syntax.
    pub fn ast<T>(&self) -> Result<T, Vec<crate::errors::ParseError>>
    where
        T: crate::Extract<T>,
    {
        self.ast_with_provenance().map(TypedAst::into_value)
    }

    /// Extract a typed AST and record the document syntax it came from.
    ///
    /// This is an alpha document-level provenance view. It records the selected
    /// document node used as the typed AST extraction root; it does not yet
    /// attempt per-AST-node provenance.
    pub fn ast_with_provenance<T>(&self) -> Result<TypedAst<T>, Vec<crate::errors::ParseError>>
    where
        T: crate::Extract<T>,
    {
        let language = self.typed_ast_language()?;

        // Convert only the extraction-target subtree from flat records: no
        // path replay, full-root conversion, or additional source scan.
        let extraction_target = self.typed_ast_extraction_target(T::IS_SOURCE_FILE);
        let target_id = extraction_target
            .child_index
            .and_then(|child_index| {
                self.snapshot
                    .syntax
                    .child_id(self.snapshot.syntax.root_id(), child_index)
            })
            .unwrap_or_else(|| self.snapshot.syntax.root_id());
        let Some(parsed_target) = flat_subtree_to_parsed_node(
            &self.snapshot.syntax,
            self.language(),
            language,
            target_id,
        ) else {
            return Err(vec![crate::errors::ParseError {
                reason: crate::errors::ParseErrorReason::UnexpectedToken(format!(
                    "typed AST extraction target {} does not exist in document",
                    target_id.as_usize()
                )),
                start: 0,
                end: 0,
                expected: Vec::new(),
            }]);
        };

        let value = <T as crate::Extract<_>>::try_extract(
            Some(&parsed_target),
            self.source_bytes(),
            0,
            None,
        )
        .map_err(|error| vec![error])?;

        Ok(TypedAst {
            value,
            provenance: extraction_target.provenance,
        })
    }

    /// Extract a typed AST from a specific document node.
    ///
    /// This supports typed CST handles as cheap syntax views: generated wrappers
    /// validate their node kind, then ask the backing document to extract the
    /// semantic value from that exact node. The returned provenance records the
    /// supplied node id. Documents with parser diagnostics return those
    /// diagnostics as parse errors instead of extracting from recovered syntax.
    pub fn ast_from_node<T>(
        &self,
        node_id: NodeId,
    ) -> Result<TypedAst<T>, Vec<crate::errors::ParseError>>
    where
        T: crate::Extract<T>,
    {
        let language = self.typed_ast_language()?;
        let Some(parsed_node) =
            flat_subtree_to_parsed_node(&self.snapshot.syntax, self.language(), language, node_id)
        else {
            return Err(vec![crate::errors::ParseError {
                reason: crate::errors::ParseErrorReason::UnexpectedToken(format!(
                    "typed AST extraction node {} does not exist in document",
                    node_id.as_usize()
                )),
                start: 0,
                end: 0,
                expected: Vec::new(),
            }]);
        };

        let value =
            <T as crate::Extract<_>>::try_extract(Some(&parsed_node), self.source_bytes(), 0, None)
                .map_err(|error| vec![error])?;

        Ok(TypedAst {
            value,
            provenance: Provenance::Node(node_id),
        })
    }

    /// The declared root type, inside the `source_file` rule that adze adds
    /// unless the type has that name (`is_source_file`).
    fn typed_ast_extraction_target(&self, is_source_file: bool) -> TypedAstExtractionTarget {
        let root = self.tree().root();
        if is_source_file || root.kind_name() != Some("source_file") {
            return TypedAstExtractionTarget {
                child_index: None,
                provenance: Provenance::Node(root.node_id()),
            };
        }

        let non_extra_children: Vec<_> = root
            .child_edges()
            .filter_map(|edge| {
                let child = edge.child()?;
                (!child.is_extra()).then_some((edge.child_index(), child.node_id()))
            })
            .collect();

        if let [(child_index, child_id)] = non_extra_children.as_slice() {
            return TypedAstExtractionTarget {
                child_index: Some(*child_index),
                provenance: Provenance::Node(*child_id),
            };
        }

        TypedAstExtractionTarget {
            child_index: None,
            provenance: Provenance::Node(root.node_id()),
        }
    }

    fn typed_ast_language(
        &self,
    ) -> Result<&'static crate::pure_parser::TSLanguage, Vec<crate::errors::ParseError>> {
        #[cfg(all(feature = "pure-rust", feature = "glr"))]
        if let Some(kind) = self.snapshot.streaming_rejection
            && let [diagnostic] = self.diagnostics()
        {
            use crate::errors::{ParseError, ParseErrorReason};
            let reason = match kind {
                StreamingRejection::StackLimit(limit) => ParseErrorReason::GlrStackLimit { limit },
                StreamingRejection::Eof => ParseErrorReason::UnexpectedEof,
                StreamingRejection::Token => match &diagnostic.found {
                    Some(found) => ParseErrorReason::UnexpectedToken(
                        crate::diagnostic_format::unexpected_token_message(
                            found.clone(),
                            diagnostic.expected.clone(),
                        ),
                    ),
                    None => ParseErrorReason::GlrRuntimeFailure(
                        "missing native token identity in streaming document".into(),
                    ),
                },
            };
            return Err(vec![ParseError {
                reason,
                start: diagnostic.start_byte,
                end: diagnostic.end_byte,
                expected: diagnostic.expected.clone(),
            }]);
        }
        if !self.diagnostics().is_empty() {
            return Err(self
                .diagnostics()
                .iter()
                .map(ParseDiagnostic::to_parse_error)
                .collect());
        }

        // Guard on tree facts too (#898): recovered/failed syntax must
        // reject extraction before any user Extract/converter runs, even
        // when a producer recorded no diagnostics.
        let outcome = self.outcome();
        if outcome != ParseOutcome::Complete {
            let mut errors: Vec<_> = self
                .snapshot
                .syntax
                .nodes
                .iter()
                .filter(|record| record.flags().is_error() || record.flags().is_missing())
                .map(|record| {
                    let range = record.byte_range();
                    crate::errors::ParseError {
                        reason: if record.flags().is_missing() {
                            crate::errors::ParseErrorReason::MissingToken(
                                "missing token".to_string(),
                            )
                        } else {
                            crate::errors::ParseErrorReason::UnexpectedToken(
                                "error syntax in recovered document".to_string(),
                            )
                        },
                        start: range.start.min(self.snapshot.source.len()),
                        end: range.end.min(self.snapshot.source.len()),
                        expected: Vec::new(),
                    }
                })
                .collect();
            if errors.is_empty() {
                // Fail closed when the outcome is non-Complete solely from
                // recorded error facts (e.g. metadata.error_count > 0) with
                // no diagnostics and no error/missing nodes: synthesize an
                // error from the error count instead of falling through to
                // Extract/converter invocation.
                errors.push(crate::errors::ParseError {
                    reason: crate::errors::ParseErrorReason::UnexpectedToken(format!(
                        "typed AST extraction requires a complete parse: outcome is {} \
                         with {} recorded parse error(s) but no diagnostics or \
                         error/missing syntax nodes",
                        outcome.as_str(),
                        self.metadata.error_count
                    )),
                    start: 0,
                    end: 0,
                    expected: Vec::new(),
                });
            }
            return Err(errors);
        }

        self.pure_language.ok_or_else(|| {
            vec![crate::errors::ParseError {
                reason: crate::errors::ParseErrorReason::UnexpectedToken(
                    "typed AST extraction requires generated pure-Rust language metadata"
                        .to_string(),
                ),
                start: 0,
                end: 0,
                expected: Vec::new(),
            }]
        })
    }
}

/// Document-local node identifier within one [`AdzeDocument`].
///
/// Node IDs are assigned in preorder over the selected parse tree and are
/// stable for the lifetime of the owning document. They are not cross-parse
/// identities: reparsing the same source may yield equal ids only by
/// construction, never by guarantee. Do not persist, compare, or reuse ids
/// across documents, and do not infer incremental node reuse from id equality.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NodeId(usize);

impl NodeId {
    /// Construct a node id from its raw preorder index.
    pub fn new(index: usize) -> Self {
        Self(index)
    }

    /// Return this node id as a raw preorder index.
    pub fn as_usize(self) -> usize {
        self.0
    }
}

/// Canonical selected-tree storage for an [`AdzeDocument`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyntaxTree {
    root_id: NodeId,
    nodes: Vec<NodeRecord>,
    edges: Vec<EdgeRecord>,
    links: Vec<NodeLinks>,
    vectors: vector_fields::Bindings,
}

/// A place in one of the tables of a tree, in half the space. A tree with more
/// nodes than this can count would take some 400 GB. Its last places all get
/// the highest number, which no table reaches.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Short(u32);

impl Short {
    fn new(place: usize) -> Self {
        Self(u32::try_from(place).unwrap_or(u32::MAX))
    }

    fn get(self) -> usize {
        self.0 as usize
    }
}

impl std::fmt::Debug for Short {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl From<NodeId> for Short {
    fn from(id: NodeId) -> Self {
        Self::new(id.as_usize())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct NodeLinks {
    /// One more than the place of the edge from the parent, 0 for the root.
    incoming: Short,
    subtree_end: Short,
}

impl NodeLinks {
    /// The place of the edge from the parent.
    fn incoming(self) -> Option<usize> {
        self.incoming.get().checked_sub(1)
    }
}

impl SyntaxTree {
    /// Validate every field-carrying edge against canonical field facts.
    ///
    /// This is the first genuine consumer of
    /// [`LanguageMetadata::field_semantics`]: each edge with a field id
    /// resolves to a field name through the language field table, and that
    /// name must carry recorded schema facts for the parent node's grammar
    /// kind. Names absent from the language field table are rejected as unknown
    /// fields. Genuinely positional children (no field name or id) are skipped.
    /// A field inside a hidden rule, such as the helper of an optional part,
    /// may also be granted to the node around that rule. A field that belongs to
    /// a supertype is granted to the nodes that hold the supertype.
    /// Structural symmetry is out of scope here; run [`validate`](Self::validate)
    /// for the node/edge/parent diagnosis.
    pub fn validate_fields(&self, language: &LanguageMetadata) -> Result<(), FieldValidationError> {
        if language.field_schema_availability == FieldSchemaAvailability::Unavailable {
            return Err(FieldValidationError::SchemaUnavailable);
        }
        let mut around = None;
        for (edge_index, edge) in self.edges.iter().enumerate() {
            let parent = edge.parent_id();
            let child = edge.child_id();
            if let Some(field_name) = edge.unresolved_field_name.as_ref() {
                let Some(owner_record) = self.node_record(parent) else {
                    return Err(FieldValidationError::UnknownParent { edge_index, parent });
                };
                return Err(FieldValidationError::UnknownField {
                    edge_index,
                    parent,
                    child,
                    owner: owner_record.grammar_id(),
                    field_name: field_name.to_string(),
                });
            }
            let Some(field_id) = edge.field_id else {
                continue;
            };
            let Some(field_name) = language.field_name_for_id(field_id.get()) else {
                return Err(FieldValidationError::UnknownFieldId {
                    edge_index,
                    parent,
                    child,
                    field_id: field_id.get(),
                });
            };
            let Some(owner_record) = self.node_record(parent) else {
                return Err(FieldValidationError::UnknownParent { edge_index, parent });
            };
            let owner = owner_record.grammar_id();
            if language.field_semantics(owner, field_name).is_some() {
                continue;
            }
            let around = around
                .get_or_insert_with(|| self.nodes_around_hidden_rules(language))
                .get(parent.as_usize())
                .and_then(|&node| self.node_record(node));
            let around = around.map_or(owner, NodeRecord::grammar_id);
            if language.field_semantics(around, field_name).is_some()
                || language.is_field_of_supertype(owner, field_name)
                || language.is_field_of_supertype(around, field_name)
            {
                continue;
            }
            if language.field_name_is_known(field_name) {
                return Err(FieldValidationError::FieldNotGranted {
                    edge_index,
                    parent,
                    child,
                    owner,
                    field_name: field_name.to_string(),
                });
            }
            return Err(FieldValidationError::UnknownField {
                edge_index,
                parent,
                child,
                owner,
                field_name: field_name.to_string(),
            });
        }
        Ok(())
    }

    /// For each node, the node that takes the place of the hidden rules around
    /// it, or the node itself if it is no hidden rule.
    fn nodes_around_hidden_rules(&self, language: &LanguageMetadata) -> Vec<NodeId> {
        let mut around: Vec<NodeId> = Vec::with_capacity(self.nodes.len());
        for index in 0..self.nodes.len() {
            let node = NodeId::new(index);
            let hidden = self
                .node_record(node)
                .is_some_and(|record| language.is_hidden_rule(record.grammar_id()));
            // Nodes are in preorder, so the entry of a parent is known.
            let above = self
                .parent_id(node)
                .filter(|_| hidden)
                .and_then(|parent| around.get(parent.as_usize()).copied());
            around.push(above.unwrap_or(node));
        }
        around
    }

    /// The children of a node that carry no field. The children of a hidden
    /// rule or of a supertype stand in its place, as in the schema. A hidden
    /// rule that an alias shows is one child. It has no kind here, and neither
    /// has a child with a field of a supertype: the schema does not list them.
    fn unfielded_children(
        &self,
        language: &LanguageMetadata,
        parent: NodeId,
    ) -> Vec<(NodeId, Option<SymbolId>)> {
        let owner = self.node_record(parent).map(NodeRecord::grammar_id);
        let edges = |node: NodeId| {
            let range = self.node_record(node).map(|record| record.edge_range());
            range
                .and_then(|range| self.edges.get(range.as_range()))
                .unwrap_or_default()
        };
        let mut unfielded = Vec::new();
        // Edges still to visit, and for a renamed rule, where its children begin.
        let mut open = vec![(edges(parent).iter(), None)];
        while let Some((level, renamed)) = open.last_mut() {
            let Some(edge) = level.next() else {
                if let Some((node, first)) = *renamed
                    && unfielded.len() > first
                {
                    unfielded.truncate(first);
                    unfielded.push((node, None));
                }
                open.pop();
                continue;
            };
            let child = edge.child_id();
            if let Some(field) = edge.field_id {
                let name = language.field_name_for_id(field.get());
                if owner.zip(name).is_some_and(|(owner, name)| {
                    language.field_semantics(owner, name).is_none()
                        && language.is_field_of_supertype(owner, name)
                }) {
                    unfielded.push((child, None));
                }
                continue;
            }
            if edge.unresolved_field_name.is_some() {
                continue;
            }
            let Some(record) = self.node_record(child) else {
                continue;
            };
            // Extras (e.g. whitespace) are not RHS children; they ride along
            // as unfielded edges but carry no child grant. Error nodes are
            // recovery artifacts with a synthetic kind; their subtrees are
            // visited as their own parents.
            if record.flags().is_extra() || record.flags().is_error() {
                continue;
            }
            let actual = record.grammar_id();
            // A corrupt child link can form a cycle.
            if language.is_hidden_rule(actual) && open.len() <= self.nodes.len() {
                let alias = record.alias_symbol_id().and_then(|id| language.symbol(id));
                let renamed = alias.is_some_and(|kind| kind.is_visible());
                open.push((
                    edges(child).iter(),
                    renamed.then_some((child, unfielded.len())),
                ));
                continue;
            }
            // Anonymous tokens (e.g. "-") are not named children: canonical
            // child facts are named-only.
            if language.symbol(actual).is_some_and(|kind| !kind.is_named()) {
                continue;
            }
            unfielded.push((child, Some(actual)));
        }
        unfielded
    }

    /// Validate unfielded children against canonical child facts.
    ///
    /// Children of a hidden rule count for the node around it.
    ///
    /// Field-carrying edges are the field consumer's scope; every other
    /// edge must name a kind admitted by the owner's `children` (directly
    /// or as a subtype of an admitted supertype), respect the repeat
    /// carrier (`multiple`), and satisfy `required`. Generated sidecars
    /// and CompleteIR both transport these facts; only an unavailable
    /// schema fails closed.
    pub fn validate_children(
        &self,
        language: &LanguageMetadata,
    ) -> Result<(), ChildValidationError> {
        if language.field_schema_availability == FieldSchemaAvailability::Unavailable {
            return Err(ChildValidationError::SchemaUnavailable);
        }
        for index in 0..self.nodes.len() {
            let parent = NodeId::new(index);
            let Some(record) = self.node_record(parent) else {
                continue;
            };
            // Error/missing parents are recovery placeholders; their edge
            // lists are not grammar productions, so no child fact applies.
            if record.flags().is_error() || record.flags().is_missing() {
                continue;
            }
            let owner = record.grammar_id();
            // Checked with the node around it, or held by a field.
            if language.is_hidden_rule(owner) && language.child_semantics(owner).is_none() {
                continue;
            }
            let unfielded = self.unfielded_children(language, parent);
            let Some(facts) = language.child_semantics(owner) else {
                if record.flags().is_error()
                    || record.flags().is_missing()
                    || language.symbol_name(owner).is_none()
                {
                    continue;
                }
                if let Some((child, Some(actual))) = unfielded.first().copied() {
                    return Err(ChildValidationError::ChildNotGranted {
                        parent,
                        child,
                        owner,
                        actual,
                    });
                }
                continue;
            };
            let mut children = Vec::new();
            for (child, actual) in unfielded {
                let Some(actual) = actual else {
                    children.push(child);
                    continue;
                };
                let admitted = facts
                    .target_kinds
                    .iter()
                    .any(|target| *target == actual || language.is_subtype_of(actual, *target));
                if !admitted {
                    return Err(ChildValidationError::ChildNotGranted {
                        parent,
                        child,
                        owner,
                        actual,
                    });
                }
                children.push(child);
            }
            if children.is_empty() && language.requires_named_child(owner) {
                return Err(ChildValidationError::MissingRequiredChild { parent, owner });
            }
            if !facts.multiple && children.len() > 1 {
                return Err(ChildValidationError::TooManyChildren {
                    parent,
                    owner,
                    children,
                });
            }
        }
        Ok(())
    }
}

/// Contiguous edge range owned by one [`NodeRecord`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EdgeRange {
    start: usize,
    len: usize,
}

impl EdgeRange {
    /// Construct an edge range from a start index and edge count.
    pub fn new(start: usize, len: usize) -> Self {
        Self { start, len }
    }

    /// Return the first edge index in this range.
    pub fn start(self) -> usize {
        self.start
    }

    /// Return the number of edges in this range.
    pub fn len(self) -> usize {
        self.len
    }

    /// Return whether this range contains no edges.
    pub fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Return the exclusive end edge index.
    pub fn end(self) -> usize {
        self.start.saturating_add(self.len)
    }

    /// Return this edge range as a standard Rust range.
    pub fn as_range(self) -> Range<usize> {
        self.start()..self.end()
    }

    fn get(self, child_index: usize) -> Option<usize> {
        if child_index >= self.len {
            return None;
        }
        self.start.checked_add(child_index)
    }
}

/// Direct facts for one selected-tree node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NodeRecord {
    visible_id: SymbolId,
    grammar_id: SymbolId,
    byte_range: Range<usize>,
    point_range: PointRange,
    edge_range: EdgeRange,
    alias_symbol_id: Option<SymbolId>,
    flags: NodeFlags,
}

impl NodeRecord {
    /// Return the alias-visible kind id for this node.
    pub fn visible_id(&self) -> SymbolId {
        self.visible_id
    }

    /// Return the grammar kind id for this node, ignoring aliases.
    pub fn grammar_id(&self) -> SymbolId {
        self.grammar_id
    }

    /// Return the source byte range for this node.
    pub fn byte_range(&self) -> Range<usize> {
        self.byte_range.clone()
    }

    /// Return the zero-based point range for this node.
    pub fn point_range(&self) -> PointRange {
        self.point_range
    }

    /// Return this node's contiguous child-edge range.
    pub fn edge_range(&self) -> EdgeRange {
        self.edge_range
    }

    /// Return the alias symbol id applied to this node, if one exists.
    pub fn alias_symbol_id(&self) -> Option<SymbolId> {
        self.alias_symbol_id
    }

    /// Return direct structural flags for this node.
    pub fn flags(&self) -> NodeFlags {
        self.flags
    }
}

/// Direct facts for one selected-tree parent-to-child edge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EdgeRecord {
    parent_id: Short,
    child_id: Short,
    child_index: Short,
    field_id: Option<FieldId>,
    // Preserve names absent from the language table instead of turning them
    // into positional edges. Resolved names remain interned in the language.
    // Hardly any edge has one, so it takes one word here.
    unresolved_field_name: Option<Box<Box<str>>>,
}

impl EdgeRecord {
    #[cfg(feature = "ts-compat")]
    fn has_field(&self) -> bool {
        self.field_id.is_some() || self.unresolved_field_name.is_some()
    }

    /// Return the parent node id for this edge.
    pub fn parent_id(&self) -> NodeId {
        NodeId::new(self.parent_id.get())
    }

    /// Return the child node id for this edge.
    pub fn child_id(&self) -> NodeId {
        NodeId::new(self.child_id.get())
    }

    /// Return the child index within the parent.
    pub fn child_index(&self) -> usize {
        self.child_index.get()
    }

    /// Return the public field id attached to this edge, if any.
    pub fn field_id(&self) -> Option<FieldId> {
        self.field_id
    }
}

/// Native language metadata attached to a parse document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LanguageMetadata {
    name: String,
    symbols: Vec<NodeKind>,
    fields: Vec<String>,
    /// Canonical field facts per owning node kind and field name.
    ///
    /// This is the document-side projection of the canonical schema
    /// (`adze_tablegen::field_schema`): the same required/multiple/target
    /// facts the table generator emits, keyed for direct lookup during
    /// native traversal and query validation instead of re-derivation.
    field_semantics: BTreeMap<SymbolId, BTreeMap<String, FieldSemantics>>,
    /// Canonical non-field child facts per owner (node-types `children`).
    child_semantics: BTreeMap<SymbolId, FieldSemantics>,
    /// Resolved subtype target kinds per declared supertype.
    subtypes: BTreeMap<SymbolId, Vec<SymbolId>>,
    /// Kinds that a rule gives to one of its children in place of its own.
    /// The schema facts list each child by its own kind.
    alias_kinds: BTreeSet<SymbolId>,
    field_schema_availability: FieldSchemaAvailability,
}

/// Provenance and availability of canonical field facts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldSchemaAvailability {
    /// Facts computed from a complete, explicitly supplied IR grammar.
    CompleteIr,
    /// Facts transported by a validated co-generated Rust descriptor.
    Generated {
        /// Sidecar format version, independent of the native ABI version.
        format_version: u32,
        /// Canonical generator schema revision.
        schema_revision: u32,
    },
    /// The caller supplied only native ABI tables, which omit canonical facts.
    Unavailable,
}

/// Native ABI tables alone do not supply canonical field semantics.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("canonical field schema unavailable for this language")]
pub struct FieldSchemaUnavailable;

/// Canonical field cardinality facts for one node's field, as recorded on
/// the document's language metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FieldSemantics {
    /// Whether every alternative provides the field in a non-optional position.
    pub required: bool,
    /// Whether the field may appear more than once (repeat or multi-binding).
    pub multiple: bool,
    /// Grammar node kinds the field may hold, in deterministic order.
    pub target_kinds: Vec<SymbolId>,
}

/// Structured failure for field validation against canonical field facts.
///
/// [`SyntaxTree::validate_fields`] and [`AdzeDocument::validate_fields`] walk
/// the flat selected tree and resolve every edge carrying a field id against
/// [`LanguageMetadata::field_semantics`]. Positional children without a field
/// name or id are skipped; every other edge must resolve, so a
/// mismatch surfaces here instead of degrading into a silent empty query or
/// projection result downstream.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum FieldValidationError {
    /// Canonical facts were not supplied; absence is not a negative field grant.
    #[error("canonical field schema unavailable for this language")]
    SchemaUnavailable,
    /// An edge carries a field id the language's field table does not know.
    #[error(
        "edge {edge_index} from node {parent:?} to node {child:?} carries unknown field id {field_id}"
    )]
    UnknownFieldId {
        /// Index of the offending edge in the flat edge table.
        edge_index: usize,
        /// Document-local parent node id.
        parent: NodeId,
        /// Document-local child node id.
        child: NodeId,
        /// Raw field id that resolved to no field name.
        field_id: u16,
    },
    /// The field name is absent from the language field table or granted to no
    /// node kind in the schema.
    #[error("node {parent:?} ({owner}) carries unknown field {field_name:?} to node {child:?}")]
    UnknownField {
        /// Index of the offending edge in the flat edge table.
        edge_index: usize,
        /// Document-local parent node id.
        parent: NodeId,
        /// Document-local child node id.
        child: NodeId,
        /// Grammar symbol id of the owning parent node.
        owner: SymbolId,
        /// Field name absent from the language table or from all schema facts.
        field_name: String,
    },
    /// The field exists in the schema but was never granted to this owner.
    #[error(
        "node {parent:?} ({owner}) carries field {field_name:?} to node {child:?}, but the schema never grants that field to {owner}"
    )]
    FieldNotGranted {
        /// Index of the offending edge in the flat edge table.
        edge_index: usize,
        /// Document-local parent node id.
        parent: NodeId,
        /// Document-local child node id.
        child: NodeId,
        /// Grammar symbol id of the owning parent node.
        owner: SymbolId,
        /// Resolved field name granted to some other node kind.
        field_name: String,
    },
    /// The edge's parent id points at no node record (corrupt structure).
    ///
    /// Run [`SyntaxTree::validate`] for the full structural diagnosis; field
    /// validation never panics on corrupt parent links.
    #[error("edge {edge_index} points at unknown parent node {parent:?}")]
    UnknownParent {
        /// Index of the offending edge in the flat edge table.
        edge_index: usize,
        /// Parent node id with no matching node record.
        parent: NodeId,
    },
}

/// Structured failure for child validation against canonical child facts.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ChildValidationError {
    /// Canonical facts were not supplied.
    #[error("canonical field schema unavailable for this language")]
    SchemaUnavailable,
    /// An unfielded child kind is not admitted by the owner's children.
    #[error(
        "node {parent:?} ({owner}) carries unfielded child {child:?} of kind {actual:?} not admitted by its children"
    )]
    ChildNotGranted {
        /// Document-local parent node id.
        parent: NodeId,
        /// Document-local child node id.
        child: NodeId,
        /// Grammar symbol id of the owning parent node.
        owner: SymbolId,
        /// Actual grammar kind of the child.
        actual: SymbolId,
    },
    /// A required child is absent.
    #[error("node {parent:?} ({owner}) is missing a required child")]
    MissingRequiredChild {
        /// Document-local parent node id.
        parent: NodeId,
        /// Grammar symbol id of the owning parent node.
        owner: SymbolId,
    },
    /// A non-multiple (non-repeat) child slot has several children.
    #[error("node {parent:?} ({owner}) carries too many unfielded children")]
    TooManyChildren {
        /// Document-local parent node id.
        parent: NodeId,
        /// Grammar symbol id of the owning parent node.
        owner: SymbolId,
        /// Every actual unfielded child, in source order.
        children: Vec<NodeId>,
    },
}

impl LanguageMetadata {
    pub(crate) fn from_runtime(
        language_name: &str,
        grammar: &Grammar,
        parse_table: &ParseTable,
    ) -> Self {
        Self::from_runtime_with_schema(
            language_name,
            grammar,
            parse_table,
            DocumentFieldSchema::CompleteIr,
            std::convert::identity,
        )
    }

    /// The symbols of the tables in the order of their public numbers.
    pub(crate) fn node_kinds(
        grammar: &Grammar,
        parse_table: &ParseTable,
        public_id: impl Fn(SymbolId) -> SymbolId,
    ) -> Vec<NodeKind> {
        let mut symbols = BTreeMap::new();

        for metadata in &parse_table.symbol_metadata {
            let mut kind = NodeKind::from_table_metadata(metadata);
            kind.symbol_id = public_id(kind.symbol_id);
            symbols.insert(kind.symbol_id, kind);
        }

        // Some imported tables expose only a prefix of the metadata.
        // Prefer explicit records and honor the separate extras list for
        // symbols whose flags have to be reconstructed.
        let is_extra =
            |id: &SymbolId| parse_table.extras.contains(id) || grammar.extras.contains(id);
        for (symbol_id, name) in &grammar.rule_names {
            let id = public_id(*symbol_id);
            symbols.entry(id).or_insert_with(|| {
                let token = grammar.tokens.get(symbol_id);
                let visible = !name.starts_with('_');
                NodeKind {
                    symbol_id: id,
                    name: name.clone(),
                    is_visible: visible,
                    is_named: visible
                        && token
                            .is_none_or(|t| matches!(t.pattern, adze_ir::TokenPattern::Regex(_))),
                    is_supertype: grammar.supertypes.contains(symbol_id),
                    is_terminal: token.is_some(),
                    is_extra: is_extra(symbol_id),
                }
            });
        }

        for (symbol_id, token) in &grammar.tokens {
            let id = public_id(*symbol_id);
            symbols.entry(id).or_insert_with(|| NodeKind {
                symbol_id: id,
                name: token.name.clone(),
                is_visible: !token.name.starts_with('_'),
                is_named: matches!(token.pattern, adze_ir::TokenPattern::Regex(_))
                    && !token.name.starts_with('_'),
                is_supertype: grammar.supertypes.contains(symbol_id),
                is_terminal: true,
                is_extra: is_extra(symbol_id),
            });
        }
        symbols.into_values().collect()
    }

    fn from_runtime_with_schema(
        language_name: &str,
        grammar: &Grammar,
        parse_table: &ParseTable,
        schema: DocumentFieldSchema,
        public_id: impl Fn(SymbolId) -> SymbolId,
    ) -> Self {
        let symbols = Self::node_kinds(grammar, parse_table, &public_id);

        // Canonical per-node field facts, resolved once per language through
        // the same schema the table generator consumes. Targets keep their
        // grammar identities; only leaf symbols are stored.
        let leaf_ids = |targets: &[adze_ir::Symbol]| -> Vec<SymbolId> {
            targets
                .iter()
                .filter_map(|target| match target {
                    adze_ir::Symbol::Terminal(id)
                    | adze_ir::Symbol::NonTerminal(id)
                    | adze_ir::Symbol::External(id) => Some(*id),
                    _ => None,
                })
                .collect()
        };
        let (field_schema_availability, field_semantics, child_semantics, subtypes) = match schema {
            DocumentFieldSchema::Unavailable => (
                FieldSchemaAvailability::Unavailable,
                BTreeMap::new(),
                BTreeMap::new(),
                BTreeMap::new(),
            ),
            DocumentFieldSchema::Generated(schema, _) => {
                let mut facts: BTreeMap<SymbolId, BTreeMap<String, FieldSemantics>> =
                    BTreeMap::new();
                for fact in schema.facts {
                    facts.entry(SymbolId(fact.owner)).or_default().insert(
                        fact.name.to_owned(),
                        FieldSemantics {
                            required: fact.required,
                            multiple: fact.multiple,
                            target_kinds: fact.targets.iter().copied().map(SymbolId).collect(),
                        },
                    );
                }
                let children = schema
                    .children
                    .iter()
                    .map(|fact| {
                        (
                            SymbolId(fact.owner),
                            FieldSemantics {
                                required: fact.required,
                                multiple: fact.multiple,
                                target_kinds: fact.targets.iter().copied().map(SymbolId).collect(),
                            },
                        )
                    })
                    .collect();
                let subtypes = schema
                    .subtypes
                    .iter()
                    .map(|fact| {
                        (
                            SymbolId(fact.supertype),
                            fact.targets.iter().copied().map(SymbolId).collect(),
                        )
                    })
                    .collect();
                (
                    FieldSchemaAvailability::Generated {
                        format_version: schema.format_version,
                        schema_revision: schema.schema_revision,
                    },
                    facts,
                    children,
                    subtypes,
                )
            }
            DocumentFieldSchema::CompleteIr => {
                let facts = adze_tablegen::field_schema::field_semantics_for_grammar(grammar)
                    .into_iter()
                    .map(|(owner, fields)| {
                        let semantics = fields
                            .into_iter()
                            .map(|(name, fact)| {
                                let mut targets = Vec::with_capacity(fact.targets.len());
                                for target in &fact.targets {
                                    match target {
                                        adze_ir::Symbol::Terminal(id)
                                        | adze_ir::Symbol::NonTerminal(id)
                                        | adze_ir::Symbol::External(id) => targets.push(*id),
                                        _ => {}
                                    }
                                }
                                (
                                    name,
                                    FieldSemantics {
                                        required: fact.required,
                                        multiple: fact.multiple,
                                        target_kinds: targets,
                                    },
                                )
                            })
                            .collect();
                        (owner, semantics)
                    })
                    .collect();
                // CompleteIR oracle: same tablegen authority the generated
                // sidecar transports, computed here from the full grammar.
                let children = adze_tablegen::field_schema::child_semantics_for_grammar(grammar)
                    .into_iter()
                    .map(|(owner, fact)| {
                        (
                            owner,
                            FieldSemantics {
                                required: fact.required,
                                multiple: fact.multiple,
                                target_kinds: leaf_ids(&fact.targets),
                            },
                        )
                    })
                    .collect();
                let subtypes = adze_tablegen::field_schema::subtype_semantics_for_grammar(grammar)
                    .into_iter()
                    .map(|(supertype, targets)| (supertype, leaf_ids(&targets)))
                    .collect();
                (
                    FieldSchemaAvailability::CompleteIr,
                    facts,
                    children,
                    subtypes,
                )
            }
        };

        let alias_kinds = parse_table
            .alias_sequences
            .iter()
            .flatten()
            .flatten()
            .map(|alias| public_id(*alias))
            .collect();

        Self {
            alias_kinds,
            name: language_name.to_string(),
            symbols,
            fields: parse_table.field_names.clone(),
            field_semantics,
            child_semantics,
            subtypes,
            field_schema_availability,
        }
    }

    /// Return the language name used to create this document.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return all known node kinds for this language.
    pub fn symbols(&self) -> &[NodeKind] {
        &self.symbols
    }

    /// Return metadata for a symbol id.
    pub fn symbol(&self, symbol_id: SymbolId) -> Option<&NodeKind> {
        // Most languages number their symbols without gaps from zero.
        self.symbols
            .get(usize::from(symbol_id.0))
            .filter(|kind| kind.symbol_id() == symbol_id)
            .or_else(|| {
                let index = self
                    .symbols
                    .binary_search_by_key(&symbol_id, NodeKind::symbol_id)
                    .ok()?;
                self.symbols.get(index)
            })
    }

    /// An unknown alias still has its own ID, but inherits presentation
    /// from the grammar symbol in both native and compatibility views.
    pub(crate) fn display_kind(
        &self,
        grammar: SymbolId,
        alias: Option<SymbolId>,
    ) -> Option<&NodeKind> {
        alias
            .and_then(|id| self.symbol(id))
            .or_else(|| self.symbol(grammar))
    }

    /// Whether some rule can show one of its children as this kind.
    #[cfg(feature = "query")]
    pub(crate) fn is_alias_kind(&self, kind: SymbolId) -> bool {
        self.alias_kinds.contains(&kind)
    }

    /// Whether the children of this node stand in its place in a query and in
    /// the compatibility tree: repetition helpers, supertypes and rules with a
    /// leading underscore. A hidden token stays, because it can hold text or a
    /// field that nothing else shows. Damage to the input always stays,
    /// and so does a node that an alias gives the name of a hidden rule.
    #[cfg(any(feature = "query", feature = "ts-compat"))]
    pub(crate) fn hides(&self, record: &NodeRecord) -> bool {
        record.alias_symbol_id().is_none()
            && !record.flags().is_error()
            && !record.flags().is_missing()
            && self
                .display_kind(record.grammar_id(), record.alias_symbol_id())
                .is_some_and(|kind| !kind.is_visible() && !kind.is_terminal())
    }

    /// Return the display name for a symbol id.
    pub fn symbol_name(&self, symbol_id: SymbolId) -> Option<&str> {
        self.symbol(symbol_id).map(NodeKind::name)
    }

    /// Return the number of public fields in this language.
    pub fn field_count(&self) -> usize {
        self.fields.len()
    }

    /// Return all public field names in their zero-based table order.
    ///
    /// Public field IDs are one-based, so `fields()[0]` corresponds to
    /// [`field_name_for_id(1)`](Self::field_name_for_id).
    pub fn fields(&self) -> &[String] {
        &self.fields
    }

    /// Return a field name for a nonzero public field id.
    pub fn field_name_for_id(&self, field_id: u16) -> Option<&str> {
        let index = field_id.checked_sub(1)? as usize;
        self.fields.get(index).map(String::as_str)
    }

    /// Return the nonzero public field id for a field name.
    pub fn field_id_for_name(&self, field_name: impl AsRef<[u8]>) -> Option<FieldId> {
        let field_name = field_name.as_ref();
        self.fields
            .iter()
            .position(|candidate| candidate.as_bytes() == field_name)
            .and_then(|index| {
                let field_id = u16::try_from(index.checked_add(1)?).ok()?;
                FieldId::new(field_id)
            })
    }

    /// Return canonical cardinality facts for a node's field, if the schema
    /// recorded any.
    ///
    /// This is the document-side projection of the canonical field schema:
    /// the same required/multiple/target facts the table generator emits,
    /// keyed by owning node kind and field name. `None` also covers unavailable
    /// metadata; use [`Self::checked_field_semantics`] to distinguish it from
    /// an absent grant.
    pub fn field_semantics(&self, owner: SymbolId, field_name: &str) -> Option<&FieldSemantics> {
        self.field_semantics.get(&owner)?.get(field_name)
    }

    /// Canonical grants for checked queries. A complete IR analysis table
    /// can supply these without any physical field names or numeric slots.
    pub(crate) fn query_owner_fields(
        &self,
        owner: SymbolId,
    ) -> impl Iterator<Item = (&str, &FieldSemantics)> {
        self.field_semantics
            .get(&owner)
            .into_iter()
            .flatten()
            .map(|(name, facts)| (name.as_str(), facts))
    }

    /// The supertypes whose fields a query finds on `owner`, because the tree
    /// does not show a supertype. The facts of `owner` leave those fields out.
    /// Unlike [`Self::supertypes_below`], this counts those that stand in a field.
    #[cfg(feature = "query")]
    pub(crate) fn supertypes_with_fields_for(&self, owner: SymbolId) -> BTreeSet<SymbolId> {
        let mut found = BTreeSet::new();
        let mut pending = vec![owner];
        while let Some(kind) = pending.pop() {
            let fields = self.field_semantics.get(&kind).into_iter().flatten();
            let children = self.child_semantics.get(&kind);
            let targets = (fields.map(|(_, facts)| facts).chain(children))
                .flat_map(|facts| &facts.target_kinds)
                .chain(self.subtypes.get(&kind).into_iter().flatten());
            for &target in targets {
                let supertype = self
                    .symbol(target)
                    .is_some_and(|kind| kind.is_supertype() && !kind.is_visible());
                if supertype && found.insert(target) {
                    pending.push(target);
                }
            }
        }
        found
    }

    /// Return whether canonical facts are available and how they were obtained.
    pub fn field_schema_availability(&self) -> FieldSchemaAvailability {
        self.field_schema_availability
    }

    /// Look up a field while distinguishing unavailable schema from an absent grant.
    pub fn checked_field_semantics(
        &self,
        owner: SymbolId,
        field_name: &str,
    ) -> Result<Option<&FieldSemantics>, FieldSchemaUnavailable> {
        if self.field_schema_availability == FieldSchemaAvailability::Unavailable {
            return Err(FieldSchemaUnavailable);
        }
        Ok(self.field_semantics(owner, field_name))
    }

    /// Canonical child facts for an owner (node-types `children`).
    pub fn child_semantics(&self, owner: SymbolId) -> Option<&FieldSemantics> {
        self.child_semantics.get(&owner)
    }

    /// Child facts distinguishing unavailable schema from an absent grant.
    pub fn checked_child_semantics(
        &self,
        owner: SymbolId,
    ) -> Result<Option<&FieldSemantics>, FieldSchemaUnavailable> {
        if self.field_schema_availability == FieldSchemaAvailability::Unavailable {
            return Err(FieldSchemaUnavailable);
        }
        Ok(self.child_semantics(owner))
    }

    /// Resolved subtype target kinds for a declared supertype.
    pub fn subtypes(&self, supertype: SymbolId) -> &[SymbolId] {
        self.subtypes
            .get(&supertype)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether `candidate` is `supertype` itself or one of its subtypes.
    pub fn is_subtype_of(&self, candidate: SymbolId, supertype: SymbolId) -> bool {
        candidate == supertype || self.subtypes(supertype).contains(&candidate)
    }

    /// Whether the children of this symbol stand in its place in the schema. It
    /// is the helper for an optional part, another hidden rule, or a supertype.
    fn is_hidden_rule(&self, symbol: SymbolId) -> bool {
        self.symbol(symbol)
            .is_some_and(|kind| !kind.is_visible() && !kind.is_terminal())
    }

    /// The supertypes that can stand among the children of `owner`, also those
    /// inside other supertypes.
    fn supertypes_below(&self, owner: SymbolId) -> BTreeSet<SymbolId> {
        let mut found = BTreeSet::new();
        let mut pending = vec![owner];
        while let Some(symbol) = pending.pop() {
            let facts = self.child_semantics(symbol);
            for &target in facts.iter().flat_map(|facts| &facts.target_kinds) {
                let is_supertype = self.symbol(target).is_some_and(|kind| kind.is_supertype());
                if is_supertype && found.insert(target) {
                    pending.push(target);
                }
            }
        }
        found
    }

    /// Whether a supertype among the children of `owner` has this field.
    fn is_field_of_supertype(&self, owner: SymbolId, field_name: &str) -> bool {
        self.supertypes_below(owner)
            .into_iter()
            .any(|supertype| self.field_semantics(supertype, field_name).is_some())
    }

    /// Whether every form of `owner` has a named child. A supertype can also be
    /// an anonymous token, such as `_` for a pattern in Rust. The facts of its
    /// parent don't say so, but its own facts then require no child.
    fn requires_named_child(&self, owner: SymbolId) -> bool {
        let required = |symbol| {
            self.child_semantics(symbol)
                .is_some_and(|facts| facts.required)
        };
        required(owner) && self.supertypes_below(owner).into_iter().all(required)
    }

    /// Return whether any node kind in the schema is granted this field name.
    ///
    /// Field validation uses this to distinguish a field name the schema
    /// never declares ([`FieldValidationError::UnknownField`]) from a real
    /// field attached to a node kind the schema never grants it to
    /// ([`FieldValidationError::FieldNotGranted`]).
    fn field_name_is_known(&self, field_name: &str) -> bool {
        self.field_semantics
            .values()
            .any(|fields| fields.contains_key(field_name))
    }
}

/// Native metadata for one grammar symbol.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NodeKind {
    symbol_id: SymbolId,
    name: String,
    is_visible: bool,
    is_named: bool,
    is_supertype: bool,
    is_terminal: bool,
    is_extra: bool,
}

impl NodeKind {
    fn from_table_metadata(metadata: &TableSymbolMetadata) -> Self {
        Self {
            symbol_id: metadata.symbol_id,
            name: metadata.name.clone(),
            is_visible: metadata.is_visible,
            is_named: metadata.is_named,
            is_supertype: metadata.is_supertype,
            is_terminal: metadata.is_terminal,
            is_extra: metadata.is_extra,
        }
    }

    /// Return the symbol id for this node kind.
    pub fn symbol_id(&self) -> SymbolId {
        self.symbol_id
    }

    /// Return the display name for this node kind.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Return whether this node kind is visible in syntax output.
    pub fn is_visible(&self) -> bool {
        self.is_visible
    }

    /// Return whether this node kind is named.
    pub fn is_named(&self) -> bool {
        self.is_named
    }

    /// Return whether this node kind is a supertype.
    pub fn is_supertype(&self) -> bool {
        self.is_supertype
    }

    /// Return whether this node kind is a terminal token.
    pub fn is_terminal(&self) -> bool {
        self.is_terminal
    }

    /// Return whether this node kind is extra syntax such as trivia.
    pub fn is_extra(&self) -> bool {
        self.is_extra
    }
}

/// Native identity for one document node.
///
/// Tree-sitter-compatible output distinguishes visible identity from grammar
/// identity. The alpha document keeps those identities separate so production
/// aliases can populate visible identity without forcing compatibility adapters
/// to infer aliases from grammar names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NodeIdentity<'doc> {
    visible_id: SymbolId,
    grammar_id: SymbolId,
    visible_name: Option<&'doc str>,
    grammar_name: Option<&'doc str>,
    alias_symbol_id: Option<SymbolId>,
    visible_is_named: bool,
    grammar_is_named: bool,
}

impl<'doc> NodeIdentity<'doc> {
    /// Return the alias-visible symbol id for this node.
    ///
    /// This differs from [`grammar_id`](Self::grammar_id) when production alias
    /// metadata changes the node's visible identity.
    pub fn visible_id(&self) -> SymbolId {
        self.visible_id
    }

    /// Return the alias-visible node name for this node.
    ///
    /// This differs from [`grammar_name`](Self::grammar_name) when production
    /// alias metadata changes the node's visible identity.
    pub fn visible_name(&self) -> Option<&'doc str> {
        self.visible_name
    }

    /// Return the original grammar symbol id for this node.
    pub fn grammar_id(&self) -> SymbolId {
        self.grammar_id
    }

    /// Return the original grammar symbol name for this node.
    pub fn grammar_name(&self) -> Option<&'doc str> {
        self.grammar_name
    }

    /// Return the alias symbol id applied to this node, when one is known.
    pub fn alias_symbol_id(&self) -> Option<SymbolId> {
        self.alias_symbol_id
    }

    /// Return whether this node has an alias entry or alias-visible identity
    /// distinct from its grammar identity.
    pub fn has_alias(&self) -> bool {
        self.alias_symbol_id.is_some()
            || self.visible_id != self.grammar_id
            || self.visible_name != self.grammar_name
            || self.visible_is_named != self.grammar_is_named
    }

    /// Return whether the alias-visible identity is named.
    pub fn visible_is_named(&self) -> bool {
        self.visible_is_named
    }

    /// Return whether the original grammar identity is named.
    pub fn grammar_is_named(&self) -> bool {
        self.grammar_is_named
    }
}

/// Native structural flags for one document node.
///
/// These flags are computed from the selected document tree and language
/// metadata. They are the native source for generated typed CST wrappers and
/// Tree-sitter-compatible projections that need named/extra/error/missing
/// behavior without inventing local adapter state.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NodeFlags {
    named: bool,
    visible: bool,
    extra: bool,
    terminal: bool,
    supertype: bool,
    error: bool,
    missing: bool,
    has_error: bool,
}

impl NodeFlags {
    /// Return whether the node is named in visible syntax.
    pub fn is_named(&self) -> bool {
        self.named
    }

    /// Return whether the node is visible in syntax output.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Return whether the node is extra syntax such as trivia.
    pub fn is_extra(&self) -> bool {
        self.extra
    }

    /// Return whether the node is a terminal token.
    pub fn is_terminal(&self) -> bool {
        self.terminal
    }

    /// Return whether the node is a supertype.
    pub fn is_supertype(&self) -> bool {
        self.supertype
    }

    /// Return whether the node is a node-local synthetic error.
    pub fn is_error(&self) -> bool {
        self.error
    }

    /// Return whether the node is a zero-width synthetic missing node.
    pub fn is_missing(&self) -> bool {
        self.missing
    }

    /// Return whether this node or its descendants carry error state.
    pub fn has_error(&self) -> bool {
        self.has_error
    }
}

/// A structured parse diagnostic attached to a native document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParseDiagnostic {
    /// Byte offset where the diagnostic begins.
    pub start_byte: usize,
    /// Byte offset where the diagnostic ends.
    pub end_byte: usize,
    /// Zero-based row/column range covered by the diagnostic.
    pub point_range: PointRange,
    /// Human-readable found token or symbol name, when known.
    pub found: Option<String>,
    /// Human-readable expected token or symbol names, when known.
    pub expected: Vec<String>,
    /// Document-local nodes related to this diagnostic.
    pub related_nodes: Vec<NodeId>,
    /// Human-readable diagnostic summary.
    pub message: String,
}

impl ParseDiagnostic {
    /// Return the byte span covered by this diagnostic.
    #[must_use]
    pub fn byte_span(&self) -> Range<usize> {
        self.start_byte..self.end_byte
    }

    /// Return a formatter that includes source location and context.
    ///
    /// Locations use byte columns. The marker covers the visible part of
    /// the span on its first line, with tabs expanded to eight-cell stops.
    #[must_use]
    pub fn display_with_source<'a>(&'a self, source: &'a str) -> ParseDiagnosticWithSource<'a> {
        ParseDiagnosticWithSource {
            diagnostic: self,
            source,
        }
    }

    // Source text can read "end of input" too, but then it has a width.
    fn at_end_of_input(&self) -> bool {
        self.start_byte == self.end_byte && self.found.as_deref() == Some("end of input")
    }

    /// What ended the search for the diagnostics, if this stands for that.
    fn stop_cause(&self) -> Option<crate::parse_stop::StopCause> {
        use crate::parse_stop::StopCause;
        let all = [StopCause::TimeLimit, StopCause::StopFlag];
        let mut all = all.into_iter().filter(|_| self.found.is_none());
        all.find(|cause| self.message == cause.to_string())
    }

    // A hard GLR failure stores a complete native error in the message
    // (and JSON). Recovery stores only a short summary. Recognize both
    // exact renderings, reconstructing the reason from structured facts
    // so neither the location nor the summary becomes the offending token.
    fn native_error(&self) -> Option<crate::errors::ParseError> {
        use crate::errors::{ParseError, ParseErrorReason};
        if !self.message.starts_with("unexpected ") {
            return None;
        }
        let found = self.found.as_ref()?;
        let (reason, recovered) = if self.at_end_of_input() {
            (
                ParseErrorReason::UnexpectedEof,
                self.message == "unexpected end of input",
            )
        } else {
            (
                ParseErrorReason::UnexpectedToken(
                    crate::diagnostic_format::unexpected_token_message(
                        found.clone(),
                        self.expected.clone(),
                    ),
                ),
                self.message == format!("unexpected token {found:?}"),
            )
        };
        let error = ParseError {
            reason,
            start: self.start_byte,
            end: self.end_byte,
            expected: self.expected.clone(),
        };
        (recovered || self.message == error.to_string()).then_some(error)
    }

    fn to_parse_error(&self) -> crate::errors::ParseError {
        if let Some(cause) = self.stop_cause() {
            return crate::parse_stop::stopped(cause);
        }
        if let Some(error) = self.native_error() {
            return error;
        }
        let reason = if self.at_end_of_input() {
            crate::errors::ParseErrorReason::UnexpectedEof
        } else {
            crate::errors::ParseErrorReason::UnexpectedToken(self.message.clone())
        };
        crate::errors::ParseError {
            reason,
            start: self.start_byte,
            end: self.end_byte,
            expected: self.expected.clone(),
        }
    }

    // Keep the complete native message in JSON, but print the location
    // once. Only an exact native rendering at this checkpoint qualifies.
    // Typed extraction uses the retained driver fact, never this test.
    fn display_error(&self) -> Option<crate::errors::ParseError> {
        // The message can be the flattened token and list, without a location.
        // Preserve that field and custom notes, but render the sentence from
        // the structured facts when the stored text matches exactly.
        if !self.expected.is_empty()
            && let Some(found) = &self.found
            && self.message
                == crate::diagnostic_format::unexpected_token_message(
                    found.clone(),
                    self.expected.clone(),
                )
        {
            return Some(self.to_parse_error());
        }
        #[cfg(all(feature = "pure-rust", feature = "glr"))]
        if self.found.is_none() && self.expected.is_empty() && self.start_byte == self.end_byte {
            // The link bound grows with long input, so read the number back.
            let numbers = self.message.split(|c: char| !c.is_ascii_digit());
            for limit in numbers.filter_map(|number| number.parse().ok()) {
                let refusal = crate::errors::ParseError::glr_stack_limit(self.start_byte, limit);
                if self.message == refusal.to_string() {
                    return Some(refusal);
                }
            }
        }
        self.native_error()
    }
}

impl std::fmt::Display for ParseDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(error) = self.display_error() {
            error.write_summary(f)?;
        } else {
            f.write_str(&self.message)?;
        }
        write!(
            f,
            " at {}:{} (bytes {}..{})",
            self.point_range.start.row + 1,
            self.point_range.start.column + 1,
            self.start_byte,
            self.end_byte
        )
    }
}

/// Display helper returned by [`ParseDiagnostic::display_with_source`].
pub struct ParseDiagnosticWithSource<'a> {
    diagnostic: &'a ParseDiagnostic,
    source: &'a str,
}

impl std::fmt::Display for ParseDiagnosticWithSource<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        crate::diagnostic_format::write_with_source(
            f,
            &self.diagnostic.to_string(),
            self.source,
            self.diagnostic.byte_span(),
        )
    }
}

/// Borrowed generic CST view for an [`AdzeDocument`].
#[derive(Clone, Copy, Debug)]
pub struct AdzeTree<'doc> {
    document: &'doc AdzeDocument,
}

impl<'doc> AdzeTree<'doc> {
    /// Return language metadata for this tree.
    pub fn language(&self) -> &'doc LanguageMetadata {
        self.document.language()
    }

    /// Return the root node id.
    pub fn root_id(&self) -> NodeId {
        self.document.view().id(self.document.view().root())
    }

    /// Return the number of indexed nodes in this tree.
    pub fn node_count(&self) -> usize {
        self.document.syntax().node_count()
    }

    /// Return the number of direct parent-to-child edges in this tree.
    pub fn edge_count(&self) -> usize {
        self.document.syntax().edge_count()
    }

    /// Validate flat node, edge, and parent records for structural symmetry.
    ///
    /// This is the consumer-facing checked path for [`SyntaxTree::validate`]:
    /// every edge points at a valid node and every non-root parent relation
    /// is symmetric.
    pub fn validate_structure(&self) -> Result<(), &'static str> {
        self.document.syntax().validate()
    }

    /// Return the direct selected-tree record for a node id.
    pub fn node_record(&self, node_id: NodeId) -> Option<&'doc NodeRecord> {
        self.document.syntax().node_record(node_id)
    }

    /// Return the direct selected-tree record for an edge index.
    pub fn edge_record(&self, edge_index: usize) -> Option<&'doc EdgeRecord> {
        self.document.syntax().edge_record(edge_index)
    }

    /// Return a node by document-local id.
    ///
    /// This resolves directly from a list of all nodes; it never replays a
    /// root-to-node child path.
    pub fn node(&self, node_id: NodeId) -> Option<AdzeNode<'doc>> {
        let place = self.document.view().node(node_id)?;
        Some(AdzeNode {
            document: self.document,
            place,
        })
    }

    /// Return the root node.
    pub fn root(&self) -> AdzeNode<'doc> {
        AdzeNode {
            document: self.document,
            place: self.document.view().root(),
        }
    }

    /// Return whether this tree has parser errors.
    pub fn has_errors(&self) -> bool {
        self.root().has_error()
    }

    /// Return the number of parser recovery/error events.
    pub fn error_count(&self) -> usize {
        self.document.metadata.error_count
    }
}

/// Borrowed generic CST node view.
///
/// This is a cheap handle on a place in the selected tree. In the document of
/// an imported grammar, navigation reads the tree that the parser left. Only
/// [`Self::node_id`], [`Self::record`] and what needs them build the flat
/// [`SyntaxTree`] records. In other documents the records are always there.
#[derive(Clone, Copy, Debug)]
pub struct AdzeNode<'doc> {
    document: &'doc AdzeDocument,
    place: NodeRef<'doc>,
}

impl<'doc> AdzeNode<'doc> {
    fn view(&self) -> TreeView<'doc> {
        self.document.view()
    }

    fn at(&self, place: NodeRef<'doc>) -> Self {
        Self {
            document: self.document,
            place,
        }
    }

    fn edge(&self, edge: EdgeRef<'doc>) -> AdzeEdge<'doc> {
        AdzeEdge {
            document: self.document,
            edge,
        }
    }

    fn ids(&self) -> Ids {
        (self.view().ids(self.place)).unwrap_or_else(|| Ids::of(self.record()))
    }

    /// Return this node's document-local id.
    pub fn node_id(&self) -> NodeId {
        self.view().id(self.place)
    }

    /// Return this node's direct selected-tree record.
    pub fn record(&self) -> &'doc NodeRecord {
        recorded(self.document.syntax().node_record(self.node_id()))
    }

    /// Return this node's parent id, if it is not the root.
    pub fn parent_id(&self) -> Option<NodeId> {
        let view = self.view();
        view.parent(self.place).map(|parent| view.id(parent))
    }

    /// Return this node's parent, if it is not the root.
    pub fn parent(&self) -> Option<AdzeNode<'doc>> {
        self.view().parent(self.place).map(|parent| self.at(parent))
    }

    /// Return the edge that connects this node to its parent.
    pub fn parent_edge(&self) -> Option<AdzeEdge<'doc>> {
        (self.view().parent_edge(self.place)).map(|edge| self.edge(edge))
    }

    /// Return metadata for this node's kind, when known.
    pub fn kind(&self) -> Option<&'doc NodeKind> {
        self.document.language().symbol(self.symbol_id())
    }

    /// Return this node's native identity.
    ///
    /// The document keeps raw grammar identity separate from alias-visible
    /// identity so compatibility projections can expose Tree-sitter-style
    /// aliases without losing the original grammar symbol.
    pub fn identity(&self) -> NodeIdentity<'doc> {
        let ids = self.ids();
        let grammar_kind = self.document.language().symbol(ids.grammar);
        let grammar_name = grammar_kind.map(NodeKind::name);
        let grammar_is_named = grammar_kind.map(NodeKind::is_named).unwrap_or(false);
        let alias_kind = (ids.alias).and_then(|alias| self.document.language().symbol(alias));
        let visible_kind = alias_kind.or(grammar_kind);
        let visible_id = ids.visible;
        let visible_name = visible_kind.map(NodeKind::name);
        // An alias names a node even under the name of a hidden rule.
        let visible_is_named = visible_kind
            .map(|kind| kind.is_named() || self.is_named())
            .unwrap_or(grammar_is_named);

        NodeIdentity {
            visible_id,
            grammar_id: ids.grammar,
            visible_name,
            grammar_name,
            alias_symbol_id: ids.alias,
            visible_is_named,
            grammar_is_named,
        }
    }

    /// Return this node's display kind name, when known.
    pub fn kind_name(&self) -> Option<&'doc str> {
        self.view().kind(self.place).map(NodeKind::name)
    }

    /// Return this node's grammar symbol name, ignoring aliases.
    pub fn grammar_name(&self) -> Option<&'doc str> {
        self.identity().grammar_name()
    }

    /// Return this node's visible kind id.
    pub fn kind_id(&self) -> SymbolId {
        self.ids().visible
    }

    /// Return this node's grammar symbol id, ignoring aliases.
    pub fn grammar_id(&self) -> SymbolId {
        self.ids().grammar
    }

    /// Return the node's grammar symbol id.
    pub fn symbol_id(&self) -> SymbolId {
        self.ids().grammar
    }

    /// Return the start byte for this node.
    pub fn start_byte(&self) -> usize {
        self.byte_range().start
    }

    /// Return the end byte for this node.
    pub fn end_byte(&self) -> usize {
        self.byte_range().end
    }

    /// Return the byte range for this node.
    pub fn byte_range(&self) -> Range<usize> {
        self.view().byte_range(self.place)
    }

    /// Return this node's zero-based point range.
    pub fn point_range(&self) -> PointRange {
        self.view().point_range(self.place)
    }

    /// Return this node's source text if the byte range is valid UTF-8.
    pub fn utf8_text(&self) -> Result<&'doc str, std::str::Utf8Error> {
        let slice = self
            .document
            .source_bytes()
            .get(self.byte_range())
            .unwrap_or(&[]);
        std::str::from_utf8(slice)
    }

    /// Return the field name attached to this node's parent edge, if any.
    pub fn field_name(&self) -> Option<&'doc str> {
        self.view().field(self.place).1
    }

    /// Return the public field id attached to this node's parent edge, if any.
    pub fn field_id(&self) -> Option<FieldId> {
        self.view().field(self.place).0
    }

    /// Return the number of direct children.
    ///
    /// This reads the node's own list of children and never the whole tree.
    pub fn child_count(&self) -> usize {
        self.view().child_count(self.place)
    }

    /// Return a child by index.
    pub fn child(&self, index: usize) -> Option<AdzeNode<'doc>> {
        self.child_edge(index)?.child()
    }

    /// Return a child edge by index.
    ///
    /// This reads the node's own list of children and never the whole tree.
    pub fn child_edge(&self, index: usize) -> Option<AdzeEdge<'doc>> {
        (self.view().edge(self.place, index)).map(|edge| self.edge(edge))
    }

    /// Return direct child edges in source order.
    pub fn child_edges(&self) -> impl Iterator<Item = AdzeEdge<'doc>> + '_ {
        self.view().edges(self.place).map(|edge| self.edge(edge))
    }

    /// Return the field name for a child edge by index.
    pub fn field_name_for_child(&self, index: usize) -> Option<&'doc str> {
        self.child_edge(index).and_then(|edge| edge.field_name())
    }

    /// Return the public field id for a child edge by index.
    pub fn field_id_for_child(&self, index: usize) -> Option<FieldId> {
        self.child_edge(index).and_then(|edge| edge.field_id())
    }

    /// Return the first child edge attached through the given field name.
    pub fn edge_by_field_name(&self, field_name: &str) -> Option<AdzeEdge<'doc>> {
        self.child_edges()
            .find(|edge| edge.field_name() == Some(field_name))
    }

    /// Return the first child attached through the given field name.
    pub fn child_by_field_name(&self, field_name: &str) -> Option<AdzeNode<'doc>> {
        self.edge_by_field_name(field_name)?.child()
    }

    /// Return the first child attached through the given public field id.
    pub fn child_by_field_id(&self, field_id: FieldId) -> Option<AdzeNode<'doc>> {
        self.child_edges()
            .find(|edge| edge.field_id() == Some(field_id))?
            .child()
    }

    /// Return this node's child index within its parent, if it is not the root.
    pub fn child_index(&self) -> Option<usize> {
        self.view().parent_edge(self.place).map(EdgeRef::index)
    }

    /// Return the next sibling in source order, if one exists.
    pub fn next_sibling(&self) -> Option<AdzeNode<'doc>> {
        (self.view().next_sibling(self.place)).map(|sibling| self.at(sibling))
    }

    /// Return the previous sibling in source order, if one exists.
    pub fn prev_sibling(&self) -> Option<AdzeNode<'doc>> {
        (self.view().prev_sibling(self.place)).map(|sibling| self.at(sibling))
    }

    /// Return native structural flags for this node.
    pub fn flags(&self) -> NodeFlags {
        self.view().flags(self.place)
    }

    /// Return whether this node is named according to language metadata.
    pub fn is_named(&self) -> bool {
        self.flags().is_named()
    }

    /// Return whether this node is visible according to language metadata.
    pub fn is_visible(&self) -> bool {
        self.flags().is_visible()
    }

    /// Return whether the parser skipped this node, such as a comment.
    pub fn is_extra(&self) -> bool {
        self.view().is_extra(self.place)
    }

    /// Return whether this node is a terminal token according to metadata.
    pub fn is_terminal(&self) -> bool {
        self.flags().is_terminal()
    }

    /// Return whether this node is a supertype according to metadata.
    pub fn is_supertype(&self) -> bool {
        self.flags().is_supertype()
    }

    /// Return whether this node is a local synthetic error node.
    pub fn is_error(&self) -> bool {
        self.flags().is_error()
    }

    /// Return whether this node is a zero-width synthetic missing node.
    pub fn is_missing(&self) -> bool {
        self.flags().is_missing()
    }

    /// Return whether this node or its descendants carry error state.
    pub fn has_error(&self) -> bool {
        self.flags().has_error()
    }

    /// Return diagnostics directly related to this node.
    pub fn diagnostics(&self) -> impl Iterator<Item = &'doc ParseDiagnostic> + 'doc {
        self.document.diagnostics_for_node(self.node_id())
    }
}

/// The record of something that a handle points to.
fn recorded<T>(record: Option<T>) -> T {
    record.expect("handles point only to what their document has")
}

/// Borrowed parent-to-child CST edge view.
///
/// Field labels belong to edges, not globally to child nodes. `AdzeEdge`
/// makes that relationship explicit for native syntax tooling and future
/// generated typed CST accessors.
#[derive(Clone, Copy, Debug)]
pub struct AdzeEdge<'doc> {
    document: &'doc AdzeDocument,
    edge: EdgeRef<'doc>,
}

impl<'doc> AdzeEdge<'doc> {
    /// Return this edge's direct selected-tree record.
    pub fn record(&self) -> &'doc EdgeRecord {
        let view = self.document.view();
        match self.edge {
            EdgeRef::Row(record) => record,
            edge => recorded(view.table().parent_edge_record(view.id(edge.child()))),
        }
    }

    /// Return the parent node id for this edge.
    pub fn parent_id(&self) -> NodeId {
        self.document.view().id(self.edge.parent())
    }

    /// Return this edge's child index within its parent.
    pub fn child_index(&self) -> usize {
        self.edge.index()
    }

    /// Return the child node id for this edge.
    pub fn child_id(&self) -> NodeId {
        self.document.view().id(self.edge.child())
    }

    /// Return the child node for this edge.
    pub fn child(&self) -> Option<AdzeNode<'doc>> {
        Some(AdzeNode {
            document: self.document,
            place: self.edge.child(),
        })
    }

    /// Return the field name attached to this edge, if any.
    pub fn field_name(&self) -> Option<&'doc str> {
        self.document.view().edge_field(self.edge).1
    }

    /// Return the public field id attached to this edge, if any.
    pub fn field_id(&self) -> Option<FieldId> {
        self.document.view().edge_field(self.edge).0
    }
}

/// Common handle contract for generated typed CST wrappers.
///
/// Typed CST wrappers should be cheap views over [`AdzeDocument`] node IDs.
/// The default helpers are fallible so a wrapper can preserve honest behavior
/// when constructed around stale, recovered, or dynamically discovered syntax.
/// Generated wrappers are expected to validate their kind in their own `cast`
/// constructors before implementing typed field accessors.
pub trait SyntaxNode<'doc>: Copy {
    /// Return the document backing this typed CST handle.
    fn document(&self) -> &'doc AdzeDocument;

    /// Return the document-local node id represented by this handle.
    fn node_id(&self) -> NodeId;

    /// Return the generic CST node for this typed handle.
    fn node(&self) -> Option<AdzeNode<'doc>> {
        self.document().tree().node(self.node_id())
    }

    /// Return this handle's display kind name, when the node resolves.
    fn kind_name(&self) -> Option<&'doc str> {
        self.node().and_then(|node| node.kind_name())
    }

    /// Return this handle's byte range, when the node resolves.
    fn byte_range(&self) -> Option<Range<usize>> {
        self.node().map(|node| node.byte_range())
    }

    /// Return this handle's zero-based point range, when the node resolves.
    fn point_range(&self) -> Option<PointRange> {
        self.node().map(|node| node.point_range())
    }

    /// Return this handle's source text, when the range is a valid UTF-8 slice.
    fn text(&self) -> Option<&'doc str> {
        self.byte_range()
            .and_then(|range| self.document().source_slice(range))
    }

    /// Return a child node by index, when the node and child resolve.
    fn child(&self, index: usize) -> Option<AdzeNode<'doc>> {
        self.node()?.child(index)
    }

    /// Return a child edge by index, when the node and edge resolve.
    fn child_edge(&self, index: usize) -> Option<AdzeEdge<'doc>> {
        self.node()?.child_edge(index)
    }

    /// Return a child edge by native field name.
    fn edge_by_field_name(&self, field_name: &str) -> Option<AdzeEdge<'doc>> {
        self.node()?.edge_by_field_name(field_name)
    }

    /// Return a child node by native field name.
    fn child_by_field_name(&self, field_name: &str) -> Option<AdzeNode<'doc>> {
        self.node()?.child_by_field_name(field_name)
    }

    /// Return the document-local parent id, when the node resolves and is not the root.
    fn parent_id(&self) -> Option<NodeId> {
        self.node()?.parent_id()
    }

    /// Return the parent node, when the node resolves and is not the root.
    fn parent(&self) -> Option<AdzeNode<'doc>> {
        self.node()?.parent()
    }

    /// Return the number of direct children, or zero when the node is stale.
    fn child_count(&self) -> usize {
        self.node().map(|node| node.child_count()).unwrap_or(0)
    }

    /// Return this handle's child index within its parent, when it resolves.
    fn child_index(&self) -> Option<usize> {
        self.node()?.child_index()
    }

    /// Return the next sibling in source order, when it resolves.
    fn next_sibling(&self) -> Option<AdzeNode<'doc>> {
        self.node()?.next_sibling()
    }

    /// Return the previous sibling in source order, when it resolves.
    fn prev_sibling(&self) -> Option<AdzeNode<'doc>> {
        self.node()?.prev_sibling()
    }

    /// Return whether this handle resolves to a node-local synthetic error.
    fn is_error(&self) -> bool {
        self.node().map(|node| node.is_error()).unwrap_or(false)
    }

    /// Return whether this handle resolves to a zero-width missing node.
    fn is_missing(&self) -> bool {
        self.node().map(|node| node.is_missing()).unwrap_or(false)
    }

    /// Return whether this handle resolves to syntax that carries error state.
    fn has_error(&self) -> bool {
        self.node().map(|node| node.has_error()).unwrap_or(false)
    }

    /// Extract a typed AST from this typed CST handle's node.
    ///
    /// This is an alpha bridge between typed CST and typed AST views. The
    /// wrapper remains a cheap node handle; extraction still happens through
    /// the backing [`AdzeDocument`] and records this handle's node id as
    /// document-level provenance.
    fn ast<T>(&self) -> Result<TypedAst<T>, Vec<crate::errors::ParseError>>
    where
        T: crate::Extract<T>,
    {
        self.document().ast_from_node(self.node_id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol_metadata(name: &str, symbol_id: SymbolId, is_named: bool) -> TableSymbolMetadata {
        TableSymbolMetadata {
            name: name.to_string(),
            is_visible: true,
            is_named,
            is_supertype: false,
            is_terminal: !is_named,
            is_extra: false,
            is_fragile: false,
            symbol_id,
        }
    }

    fn fielded_language() -> (Grammar, ParseTable) {
        let mut table = ParseTable::default();
        table.symbol_metadata = vec![
            symbol_metadata("ERROR", SymbolId(0), true),
            symbol_metadata("source_file", SymbolId(1), true),
            symbol_metadata("expression", SymbolId(2), true),
            symbol_metadata("number", SymbolId(3), true),
            symbol_metadata("-", SymbolId(4), false),
        ];
        table.symbol_count = table.symbol_metadata.len();
        table.index_to_symbol = table
            .symbol_metadata
            .iter()
            .map(|metadata| metadata.symbol_id)
            .collect();
        table.field_names = vec![
            "left".to_string(),
            "operator".to_string(),
            "right".to_string(),
        ];

        (Grammar::new("fielded".to_string()), table)
    }

    fn fielded_document(source: &str) -> AdzeDocument {
        let (grammar, table) = fielded_language();
        let source_file = SymbolId(1);
        let expression = SymbolId(2);
        let number = SymbolId(3);

        let root = ParseNode {
            symbol: source_file,
            symbol_id: source_file,
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![ParseNode {
                symbol: expression,
                symbol_id: expression,
                start_byte: 0,
                end_byte: source.len(),
                field_name: None,
                alias_symbol_id: None,
                children: vec![ParseNode {
                    symbol: number,
                    symbol_id: number,
                    start_byte: 0,
                    end_byte: source.len(),
                    field_name: Some("left".to_string()),
                    alias_symbol_id: None,
                    children: Vec::new(),
                }],
            }],
        };

        AdzeDocument::from_parse_result(source, root, 0, "fielded", &grammar, &table)
    }

    #[test]
    fn test_nested_composite_repeat_projection_is_explicit_incomplete() {
        // Rev4 fail-closed oracle: Choice/Optional/Repeat inside Repeat are
        // producer-recorded, but no projection revision on this base admits
        // them. The owner must report explicit Incomplete, never a silent
        // empty field, Ok, or facts-only Unavailable.
        use crate::document::field_projection::FieldProjectionError;
        use adze_ir::{FieldId, ProductionId, Rule, Symbol};
        let mut grammar = Grammar::new("nested-repeat".to_string());
        grammar.fields.insert(FieldId(1), "xs".to_string());
        grammar.rule_names.insert(SymbolId(10), "doc".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::Repeat(Box::new(Symbol::Choice(vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::Terminal(SymbolId(2)),
            ])))],
            fields: vec![(FieldId(1), 0)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        });
        let sites = grammar.try_normalize_with_repeat_field_origins().unwrap();
        assert_eq!(sites.len(), 1, "nested composite site is producer-recorded");
        assert!(sites[0].is_nested_composite());
        let helper = sites[0].helper();
        let mut table = ParseTable::default();
        table.symbol_metadata = vec![
            symbol_metadata("ERROR", SymbolId(0), true),
            symbol_metadata("a", SymbolId(1), true),
            symbol_metadata("b", SymbolId(2), false),
            symbol_metadata("doc", SymbolId(10), true),
            symbol_metadata("repeat_helper", helper, true),
        ];
        table.symbol_count = table.symbol_metadata.len();
        table.index_to_symbol = table
            .symbol_metadata
            .iter()
            .map(|metadata| metadata.symbol_id)
            .collect();
        table.field_names = vec!["xs".to_string()];
        let source = "a";
        let node =
            |symbol: SymbolId, start: usize, end: usize, children: Vec<ParseNode>| ParseNode {
                symbol,
                symbol_id: symbol,
                start_byte: start,
                end_byte: end,
                field_name: None,
                alias_symbol_id: None,
                children,
            };
        let root = node(
            SymbolId(10),
            0,
            1,
            vec![node(helper, 0, 1, vec![node(SymbolId(1), 0, 1, vec![])])],
        );
        #[cfg(feature = "query")]
        for errors in [0, 1] {
            use crate::query::compile_query_for_document;
            let doc = AdzeDocument::from_parse_result(
                source,
                root.clone(),
                errors,
                "nested-repeat",
                &grammar,
                &table,
            );
            assert_eq!(doc.outcome() == ParseOutcome::Complete, errors == 0);
            for pattern in ["(doc xs: (a @v)*)", "(doc xs: (a @v)?)"] {
                let query = compile_query_for_document(pattern, &doc).unwrap();
                assert!(
                    query.matches_document(&doc).unwrap().is_empty(),
                    "{errors}: {pattern}"
                );
            }
        }
        let document =
            AdzeDocument::from_parse_result(source, root, 0, "nested-repeat", &grammar, &table);
        let owner = (0..document.tree().node_count())
            .map(NodeId::new)
            .find(|id| document.tree().node(*id).unwrap().grammar_id() == SymbolId(10))
            .unwrap();
        assert_eq!(
            document.validate_fields_strict_at(owner),
            Err(FieldProjectionError::Incomplete { node: owner })
        );
        assert_eq!(
            document.field_projection_view(owner, &["xs"]).unwrap_err(),
            FieldProjectionError::Incomplete { node: owner }
        );
    }

    #[test]
    fn test_repeat_one_leaf_projection_one_and_several_in_order() {
        // Revision-3 admission oracle for leaf `RepeatOne` (`OneOrMore`):
        // the base alternative holds exactly one item, so one target is the
        // minimum and zero stays impossible. Targets arrive in source order
        // with exact spans; the item node stays opaque (its letter child is
        // never a separate target).
        use adze_ir::{FieldId, ProductionId, Rule, Symbol};
        let mut grammar = Grammar::new("repeat-one-leaf".to_string());
        grammar.fields.insert(FieldId(1), "items".to_string());
        grammar
            .rule_names
            .insert(SymbolId(10), "source_file".to_string());
        grammar.rule_names.insert(SymbolId(11), "item".to_string());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![
                Symbol::Terminal(SymbolId(2)),
                Symbol::RepeatOne(Box::new(Symbol::NonTerminal(SymbolId(11)))),
                Symbol::Terminal(SymbolId(3)),
            ],
            fields: vec![(FieldId(1), 1)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(11),
            rhs: vec![Symbol::Terminal(SymbolId(1))],
            fields: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(1),
        });
        grammar.normalize();
        assert_eq!(grammar.repeat_field_origins.len(), 1);
        assert_eq!(
            grammar.repeat_field_origins[0].kind(),
            adze_ir::RepeatKind::OneOrMore
        );
        let helper = grammar.repeat_field_origins[0].helper();
        let mut table = ParseTable::default();
        table.symbol_metadata = vec![
            symbol_metadata("ERROR", SymbolId(0), true),
            symbol_metadata("letter", SymbolId(1), false),
            symbol_metadata("open", SymbolId(2), false),
            symbol_metadata("close", SymbolId(3), false),
            symbol_metadata("source_file", SymbolId(10), true),
            symbol_metadata("item", SymbolId(11), true),
            symbol_metadata("repeat_helper", helper, true),
        ];
        table.symbol_count = table.symbol_metadata.len();
        table.index_to_symbol = table
            .symbol_metadata
            .iter()
            .map(|metadata| metadata.symbol_id)
            .collect();
        table.field_names = vec!["items".to_string()];
        let node =
            |symbol: SymbolId, start: usize, end: usize, children: Vec<ParseNode>| ParseNode {
                symbol,
                symbol_id: symbol,
                start_byte: start,
                end_byte: end,
                field_name: None,
                alias_symbol_id: None,
                children,
            };
        let item = |start: usize, end: usize| {
            node(
                SymbolId(11),
                start,
                end,
                vec![node(SymbolId(1), start, end, vec![])],
            )
        };
        // Left-recursive carrier chain over the bracketed letters: the H1
        // base holds exactly one item (`OneOrMore` has no empty carrier),
        // each wider Hn holds [H(n-1), item_n] in source order.
        let carrier_chain = |letters: &str| {
            let mut current = node(helper, 1, 2, vec![item(1, 2)]);
            for (index, _) in letters.char_indices().skip(1) {
                let start = 1 + index;
                current = node(helper, 1, start + 1, vec![current, item(start, start + 1)]);
            }
            current
        };
        for (source, expected) in [("[a]", vec!["a"]), ("[abc]", vec!["a", "b", "c"])] {
            let letters = &source[1..source.len() - 1];
            assert_eq!(letters.len(), expected.len());
            let root = node(
                SymbolId(10),
                0,
                source.len(),
                vec![
                    node(SymbolId(2), 0, 1, vec![]),
                    carrier_chain(letters),
                    node(SymbolId(3), source.len() - 1, source.len(), vec![]),
                ],
            );
            let document = AdzeDocument::from_parse_result(
                source,
                root,
                0,
                "repeat-one-leaf",
                &grammar,
                &table,
            );
            assert_eq!(document.outcome(), ParseOutcome::Complete);
            assert!(document.diagnostics().is_empty());
            let owner = document.tree().root().node_id();
            assert_eq!(document.validate_fields_strict_at(owner), Ok(()));
            let view = document
                .field_projection_view(owner, &["items"])
                .expect("leaf RepeatOne owner must have a checked projection");
            let actual: Vec<_> = view
                .nodes("items")
                .map(|target| {
                    let product = document.tree().node(target.node_id()).unwrap();
                    // Opaque named target: the item node itself, never its
                    // letter child (grammar 1).
                    assert_eq!(product.grammar_id(), SymbolId(11));
                    let bytes = product.byte_range();
                    (
                        target.node_id(),
                        product.utf8_text().unwrap().to_owned(),
                        bytes.start,
                        bytes.end,
                    )
                })
                .collect();
            assert_eq!(actual.len(), expected.len(), "{source:?}");
            for (index, (_, text, start, end)) in actual.iter().enumerate() {
                assert_eq!(text, expected[index], "{source:?}");
                assert_eq!((*start, *end), (1 + index, 2 + index), "{source:?}");
            }
            // Source order is document order: NodeIds strictly increase.
            let ids: Vec<_> = actual.iter().map(|(id, _, _, _)| id.as_usize()).collect();
            let mut ordered = ids.clone();
            ordered.sort_unstable();
            assert_eq!(
                ids, ordered,
                "targets must be in source order for {source:?}"
            );
        }
    }

    #[test]
    fn reparse_fallback_metadata_records_full_reparse_fallback() {
        let (grammar, table) = fielded_language();
        let source_file = SymbolId(1);
        let expression = SymbolId(2);
        let number = SymbolId(3);
        let source = "1";

        let root = ParseNode {
            symbol: source_file,
            symbol_id: source_file,
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![ParseNode {
                symbol: expression,
                symbol_id: expression,
                start_byte: 0,
                end_byte: source.len(),
                field_name: None,
                alias_symbol_id: None,
                children: vec![ParseNode {
                    symbol: number,
                    symbol_id: number,
                    start_byte: 0,
                    end_byte: source.len(),
                    field_name: Some("left".to_string()),
                    alias_symbol_id: None,
                    children: Vec::new(),
                }],
            }],
        };
        let document =
            AdzeDocument::from_parse_result(source, root, 0, "fielded", &grammar, &table);

        assert!(!document.metadata().incremental_requested);
        assert!(!document.metadata().incremental_used);
        assert!(!document.metadata().full_reparse_fallback());

        let document = document
            .with_full_reparse_fallback_metadata(IncrementalFallbackReason::FullReparseOnly);

        assert!(document.metadata().incremental_requested);
        assert!(!document.metadata().incremental_used);
        assert_eq!(
            document.metadata().fallback_reason.as_ref(),
            Some(&IncrementalFallbackReason::FullReparseOnly)
        );
        assert!(document.metadata().full_reparse_fallback());
    }

    #[test]
    fn test_typed_ast_language_when_error_count_without_diagnostics_or_error_nodes_rejects() {
        let (grammar, table) = fielded_language();
        let source_file = SymbolId(1);
        let expression = SymbolId(2);
        let number = SymbolId(3);
        let source = "1";

        let root = ParseNode {
            symbol: source_file,
            symbol_id: source_file,
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![ParseNode {
                symbol: expression,
                symbol_id: expression,
                start_byte: 0,
                end_byte: source.len(),
                field_name: None,
                alias_symbol_id: None,
                children: vec![ParseNode {
                    symbol: number,
                    symbol_id: number,
                    start_byte: 0,
                    end_byte: source.len(),
                    field_name: Some("left".to_string()),
                    alias_symbol_id: None,
                    children: Vec::new(),
                }],
            }],
        };
        // Latent state: error_count > 0 alone makes the outcome
        // non-Complete, with empty diagnostics and no error/missing nodes.
        let document = AdzeDocument::from_parse_result_with_diagnostics(
            &IndexedSource::new(source),
            SourceNodes::from_parse_node(&root),
            2,
            DocumentRuntime {
                language_name: "fielded",
                grammar: &grammar,
                parse_table: &table,
                field_schema: DocumentFieldSchema::CompleteIr,
                pure_language: None,
                shared_metadata: None,
            },
            Vec::new(),
        );

        assert!(document.diagnostics().is_empty());
        assert_eq!(document.metadata().error_count, 2);
        assert_eq!(document.outcome(), ParseOutcome::Recovered);
        assert!(
            document
                .syntax()
                .nodes
                .iter()
                .all(|record| !record.flags().is_error() && !record.flags().is_missing())
        );

        let errors = document
            .typed_ast_language()
            .expect_err("non-Complete outcome must reject typed extraction");
        assert_eq!(errors.len(), 1);
        let crate::errors::ParseErrorReason::UnexpectedToken(message) = &errors[0].reason else {
            panic!(
                "expected synthesized UnexpectedToken, got {:?}",
                errors[0].reason
            );
        };
        assert!(
            message.contains("recovered") && message.contains('2'),
            "synthesized error should name outcome and error_count, got: {message}"
        );
        assert!(
            !message.contains("pure-Rust language metadata"),
            "guard must fire before the pure-language fallthrough, got: {message}"
        );
    }

    #[test]
    fn changed_ranges_returns_empty_when_sources_match() {
        let old = fielded_document("1 + 2");
        let newer = fielded_document("1 + 2");

        let ranges: Vec<Range<usize>> = old.changed_ranges(&newer).collect();

        assert!(ranges.is_empty());
    }

    #[test]
    fn changed_ranges_reports_new_document_byte_range() {
        let old = fielded_document("1 + 2");
        let newer = fielded_document("1 + 3");

        let ranges: Vec<Range<usize>> = old.changed_ranges(&newer).collect();

        assert_eq!(ranges, vec![4..5]);
        assert_eq!(newer.source_slice(ranges[0].clone()), Some("3"));
    }

    #[test]
    fn changed_ranges_preserves_utf8_boundaries() {
        let old = fielded_document("a é c");
        let newer = fielded_document("a ê c");

        let ranges: Vec<Range<usize>> = old.changed_ranges(&newer).collect();

        assert_eq!(ranges, vec![2..4]);
        assert_eq!(newer.source_slice(ranges[0].clone()), Some("ê"));
    }

    #[test]
    fn field_lookup_resolves_missing_error_child() {
        let (grammar, table) = fielded_language();
        let source_file = SymbolId(1);
        let expression = SymbolId(2);
        let number = SymbolId(3);
        let operator = SymbolId(4);
        let error = SymbolId(0);
        let source = "1-";

        let root = ParseNode {
            symbol: source_file,
            symbol_id: source_file,
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![ParseNode {
                symbol: expression,
                symbol_id: expression,
                start_byte: 0,
                end_byte: source.len(),
                field_name: None,
                alias_symbol_id: None,
                children: vec![
                    ParseNode {
                        symbol: number,
                        symbol_id: number,
                        start_byte: 0,
                        end_byte: 1,
                        field_name: Some("left".to_string()),
                        alias_symbol_id: None,
                        children: Vec::new(),
                    },
                    ParseNode {
                        symbol: operator,
                        symbol_id: operator,
                        start_byte: 1,
                        end_byte: 2,
                        field_name: Some("operator".to_string()),
                        alias_symbol_id: None,
                        children: Vec::new(),
                    },
                    ParseNode {
                        symbol: error,
                        symbol_id: error,
                        start_byte: 2,
                        end_byte: 2,
                        field_name: Some("right".to_string()),
                        alias_symbol_id: None,
                        children: Vec::new(),
                    },
                ],
            }],
        };
        let document =
            AdzeDocument::from_parse_result(source, root, 1, "fielded", &grammar, &table);

        let expression = document
            .tree()
            .root()
            .child(0)
            .expect("root should expose expression child");
        let right_field = document
            .language()
            .field_id_for_name("right")
            .expect("right field should resolve");
        let right_edge = expression
            .edge_by_field_name("right")
            .expect("right edge should resolve even when its child is missing");
        let right_child = right_edge.child().expect("right edge child should resolve");

        assert_eq!(expression.field_name_for_child(2), Some("right"));
        assert_eq!(expression.field_id_for_child(2), Some(right_field));
        assert_eq!(right_edge.field_name(), Some("right"));
        assert_eq!(right_edge.field_id(), Some(right_field));
        assert_eq!(
            expression
                .child_by_field_name("right")
                .expect("right field lookup should return the missing child")
                .node_id(),
            right_child.node_id()
        );
        assert_eq!(
            expression
                .child_by_field_id(right_field)
                .expect("right field-id lookup should return the missing child")
                .node_id(),
            right_child.node_id()
        );
        assert_eq!(right_child.field_name(), Some("right"));
        assert_eq!(right_child.field_id(), Some(right_field));
        assert!(right_child.is_error());
        assert!(right_child.is_missing());
        assert!(right_child.has_error());
        assert!(document.tree().has_errors());
    }

    #[test]
    fn test_build_diagnostics_when_error_span_is_zero_width_at_eof_marks_end_of_input() {
        let (grammar, table) = fielded_language();
        let source_file = SymbolId(1);
        let error = SymbolId(0);
        let source = "1-";

        let root = ParseNode {
            symbol: source_file,
            symbol_id: source_file,
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![ParseNode {
                symbol: error,
                symbol_id: error,
                start_byte: source.len(),
                end_byte: source.len(),
                field_name: None,
                alias_symbol_id: None,
                children: Vec::new(),
            }],
        };
        let document =
            AdzeDocument::from_parse_result(source, root, 1, "fielded", &grammar, &table);

        let diagnostic = document
            .diagnostics()
            .first()
            .expect("error document should carry one diagnostic");
        assert_eq!(diagnostic.found.as_deref(), Some("end of input"));
        let parse_error = diagnostic.to_parse_error();
        assert!(
            matches!(
                parse_error.reason,
                crate::errors::ParseErrorReason::UnexpectedEof
            ),
            "EOF diagnostic should convert to the explicit EOF reason, got: {:?}",
            parse_error.reason
        );
    }

    #[cfg(all(feature = "pure-rust", feature = "glr"))]
    #[test]
    fn test_capacity_diagnostic_keeps_its_reason_for_every_limit() {
        use crate::errors::{ParseError, ParseErrorReason};
        for bound in [1_024, 1_048_576, 2_000_896] {
            let message = ParseError::glr_stack_limit(7, bound).to_string();
            let mut diagnostic = ParseDiagnostic {
                message,
                start_byte: 7,
                end_byte: 7,
                point_range: PointRange::default(),
                found: None,
                expected: Vec::new(),
                related_nodes: Vec::new(),
            };
            assert!(matches!(
                diagnostic.display_error().map(|error| error.reason),
                Some(ParseErrorReason::GlrStackLimit { limit }) if limit == bound
            ));
            // The text alone is not enough: it must name this position.
            diagnostic.start_byte = 8;
            diagnostic.end_byte = 8;
            assert!(!matches!(
                diagnostic.display_error().map(|error| error.reason),
                Some(ParseErrorReason::GlrStackLimit { .. })
            ));
        }
    }

    #[test]
    fn test_build_diagnostics_when_root_is_synthetic_error_at_eof_keeps_found_unset() {
        let (grammar, table) = fielded_language();
        let error = SymbolId(0);
        let source = "x";

        // A lone synthetic error node at the source end also results from
        // skipping an invalid final byte; that is not an EOF failure.
        let root = ParseNode {
            symbol: error,
            symbol_id: error,
            start_byte: source.len(),
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: Vec::new(),
        };
        let document =
            AdzeDocument::from_parse_result(source, root, 1, "fielded", &grammar, &table);

        let diagnostic = document
            .diagnostics()
            .first()
            .expect("error document should carry one diagnostic");
        assert_eq!(diagnostic.found, None);
    }

    fn wide_document(source: &str) -> AdzeDocument {
        let (grammar, table) = fielded_language();
        let source_file = SymbolId(1);
        let expression = SymbolId(2);
        let number = SymbolId(3);
        let operator = SymbolId(4);

        let root = ParseNode {
            symbol: source_file,
            symbol_id: source_file,
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![ParseNode {
                symbol: expression,
                symbol_id: expression,
                start_byte: 0,
                end_byte: source.len(),
                field_name: None,
                alias_symbol_id: None,
                children: vec![
                    ParseNode {
                        symbol: number,
                        symbol_id: number,
                        start_byte: 0,
                        end_byte: 1,
                        field_name: Some("left".to_string()),
                        alias_symbol_id: None,
                        children: Vec::new(),
                    },
                    ParseNode {
                        symbol: operator,
                        symbol_id: operator,
                        start_byte: 1,
                        end_byte: 2,
                        field_name: Some("operator".to_string()),
                        alias_symbol_id: None,
                        children: Vec::new(),
                    },
                    ParseNode {
                        symbol: number,
                        symbol_id: number,
                        start_byte: 2,
                        end_byte: 3,
                        field_name: Some("right".to_string()),
                        alias_symbol_id: None,
                        children: Vec::new(),
                    },
                ],
            }],
        };

        AdzeDocument::from_parse_result(source, root, 0, "fielded", &grammar, &table)
    }

    #[test]
    fn flat_records_validate_and_resolve_every_id_directly() {
        let document = wide_document("1-2");
        let tree = document.tree();

        assert_eq!(tree.validate_structure(), Ok(()));
        assert_eq!(tree.node_count(), 5);
        assert_eq!(tree.edge_count(), 4);

        for index in 0..tree.node_count() {
            let node_id = NodeId::new(index);
            let node = tree
                .node(node_id)
                .unwrap_or_else(|| panic!("flat id {index} should resolve without path replay"));
            assert_eq!(node.node_id(), node_id);
            assert_eq!(
                node.record(),
                tree.node_record(node_id).expect("record should exist")
            );
            assert_eq!(node.child_count(), node.record().edge_range().len());
        }
        assert!(tree.node(NodeId::new(tree.node_count())).is_none());

        assert_eq!(
            tree.edge_count(),
            (0..tree.node_count())
                .filter_map(|index| tree.node(NodeId::new(index)))
                .map(|node| node.child_count())
                .sum::<usize>(),
            "direct edge records should cover every parent-to-child relation"
        );
    }

    #[test]
    fn flat_parent_child_sibling_traversal_is_symmetric() {
        let document = wide_document("1-2");
        let tree = document.tree();

        let root = tree.root();
        assert_eq!(root.parent_id(), None);
        assert!(root.parent().is_none());
        assert!(root.parent_edge().is_none());
        assert_eq!(root.child_index(), None);
        assert!(root.next_sibling().is_none());
        assert!(root.prev_sibling().is_none());

        let expression = root.child(0).expect("root should expose expression child");
        assert_eq!(expression.parent_id(), Some(root.node_id()));
        assert_eq!(
            expression
                .parent()
                .expect("parent should resolve")
                .node_id(),
            root.node_id()
        );
        assert_eq!(expression.child_count(), 3);

        let children: Vec<_> = (0..3)
            .map(|index| {
                expression
                    .child(index)
                    .unwrap_or_else(|| panic!("child {index} should resolve"))
            })
            .collect();
        for (index, child) in children.iter().enumerate() {
            assert_eq!(child.child_index(), Some(index));
            assert_eq!(child.parent_id(), Some(expression.node_id()));
            assert_eq!(
                child
                    .parent()
                    .expect("child parent should resolve")
                    .node_id(),
                expression.node_id()
            );
            assert_eq!(
                child
                    .parent_edge()
                    .expect("child edge should resolve")
                    .child_index(),
                index
            );
            assert_eq!(
                tree.node(child.node_id())
                    .expect("sibling id should resolve")
                    .byte_range(),
                child.byte_range()
            );
        }

        assert!(children[0].prev_sibling().is_none());
        assert_eq!(
            children[0]
                .next_sibling()
                .expect("first child should have a next sibling")
                .node_id(),
            children[1].node_id()
        );
        assert_eq!(
            children[1]
                .prev_sibling()
                .expect("middle child should have a previous sibling")
                .node_id(),
            children[0].node_id()
        );
        assert_eq!(
            children[1]
                .next_sibling()
                .expect("middle child should have a next sibling")
                .node_id(),
            children[2].node_id()
        );
        assert_eq!(
            children[2]
                .prev_sibling()
                .expect("last child should have a previous sibling")
                .node_id(),
            children[1].node_id()
        );
        assert!(children[2].next_sibling().is_none());

        let syntax_ids: Vec<Option<NodeId>> = (0..3)
            .map(|index| document.syntax().child_id(expression.node_id(), index))
            .collect();
        assert_eq!(
            syntax_ids,
            children
                .iter()
                .map(|child| Some(child.node_id()))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            document.syntax().next_sibling_id(children[0].node_id()),
            Some(children[1].node_id())
        );
        assert_eq!(
            document.syntax().prev_sibling_id(children[2].node_id()),
            Some(children[1].node_id())
        );
        assert_eq!(
            document.syntax().next_sibling_id(children[2].node_id()),
            None
        );
        assert_eq!(
            document.syntax().prev_sibling_id(children[0].node_id()),
            None
        );
    }

    #[test]
    fn flat_validation_rejects_truncated_node_records() {
        let document = wide_document("1-2");
        assert_eq!(document.tree().validate_structure(), Ok(()));

        let mut truncated = document.syntax().clone();
        truncated.nodes.pop();
        assert!(
            truncated.validate().is_err(),
            "dropping a node record must break edge/parent symmetry"
        );

        let mut unparented = document.syntax().clone();
        unparented.links[2].incoming = Short(0);
        assert!(
            unparented.validate().is_err(),
            "clearing a non-root parent must fail validation"
        );
    }

    #[test]
    fn test_flat_validation_rejects_unused_edges_and_non_preorder_ids() {
        let document = wide_document("1-2");
        let mut unused = document.syntax().clone();
        unused.edges.push(unused.edges[0].clone());
        assert!(unused.validate().is_err(), "every edge must be owned");

        let mut swapped = document.syntax().clone();
        // Both children still have the right parent, but flat offsets no
        // longer encode the preorder that subtree projections depend on.
        swapped.edges[1].child_id = Short(3);
        swapped.edges[2].child_id = Short(2);
        assert!(swapped.validate().is_err(), "siblings must be in preorder");
    }

    #[test]
    fn test_flat_validation_rejects_overflow_without_panicking() {
        let document = wide_document("1-2");
        let mut broken = document.syntax().clone();
        broken.nodes[1].edge_range = EdgeRange::new(usize::MAX, 3);
        assert!(broken.validate().is_err());
        assert!(broken.parent_edge_record(NodeId::new(2)).is_none());
    }

    #[test]
    fn test_document_clones_share_immutable_source_and_tree() {
        let document = wide_document("1-2");
        let other = document.clone();
        assert!(std::ptr::eq(document.source_text(), other.source_text()));
        assert!(std::ptr::eq(
            document.tree().root().record(),
            other.tree().root().record()
        ));
        assert!(std::ptr::eq(document.language(), other.language()));
        drop(document);
        let expression = other.tree().root().child(0).unwrap();
        assert_eq!(expression.child(2).unwrap().utf8_text().unwrap(), "2");
        assert_eq!(expression.field_name_for_child(2), Some("right"));
    }

    fn schema_test_grammar() -> Grammar {
        use adze_ir::{FieldId, ProductionId, Rule, Token, TokenPattern};

        let mut grammar = Grammar::new("field-schema-doc".to_string());
        for (id, name, pattern) in [
            (1u16, "num", TokenPattern::Regex(r"\d+".to_string())),
            (2, "word", TokenPattern::Regex("[a-z]+".to_string())),
        ] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern,
                    fragile: false,
                },
            );
        }
        for (id, name) in [(10u16, "doc"), (11, "item"), (12, "group")] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        grammar.fields.insert(FieldId(2), "items".to_string());
        grammar.fields.insert(FieldId(1), "value".to_string());
        let mut pid = ProductionId(0);
        let mut add_rule = |grammar: &mut Grammar,
                            lhs: u16,
                            rhs: Vec<adze_ir::Symbol>,
                            fields: Vec<(FieldId, usize)>| {
            grammar.add_rule(Rule {
                lhs: SymbolId(lhs),
                rhs,
                precedence: None,
                associativity: None,
                fields,
                production_id: pid,
            });
            pid = ProductionId(pid.0 + 1);
        };
        use adze_ir::Symbol::{NonTerminal as nt, Repeat, Terminal as term};
        // doc -> item (single mandatory field).
        add_rule(
            &mut grammar,
            10,
            vec![nt(SymbolId(11))],
            vec![(FieldId(1), 0)],
        );
        // item -> num | word (same-named field, different target kinds).
        add_rule(
            &mut grammar,
            11,
            vec![term(SymbolId(1))],
            vec![(FieldId(1), 0)],
        );
        add_rule(
            &mut grammar,
            11,
            vec![term(SymbolId(2))],
            vec![(FieldId(1), 0)],
        );
        // group -> item* (zero or more repeated children).
        add_rule(
            &mut grammar,
            12,
            vec![Repeat(Box::new(nt(SymbolId(11))))],
            vec![(FieldId(2), 0)],
        );
        grammar.set_start_symbol(SymbolId(10));
        grammar
    }

    fn schema_test_language() -> LanguageMetadata {
        use adze_glr_core::ParseTable;

        let mut grammar = schema_test_grammar();
        grammar.try_normalize().expect("schema fixture normalizes");
        grammar.validate().expect("normalized grammar validates");
        LanguageMetadata::from_runtime("schema-fixture", &grammar, &ParseTable::default())
    }

    #[test]
    fn test_language_metadata_carries_canonical_field_facts() {
        let language = schema_test_language();

        // Optional to keep the contract honest: undeclared fields and
        // unknown owners report absence rather than a default.
        assert_eq!(language.field_semantics(SymbolId(10), "missing"), None);
        assert_eq!(language.field_semantics(SymbolId(999), "value"), None);

        let value = language
            .field_semantics(SymbolId(11), "value")
            .expect("item.value must have recorded facts");
        assert!(value.required, "every alternative provides value");
        assert!(!value.multiple, "single binding per alternative");
        assert_eq!(value.target_kinds, vec![SymbolId(1), SymbolId(2)]);

        let items = language
            .field_semantics(SymbolId(12), "items")
            .expect("group.items must have recorded facts");
        assert!(!items.required, "zero repetitions admit absence");
        assert!(items.multiple, "repetition admits several children");
        assert_eq!(items.target_kinds, vec![SymbolId(11)]);
    }

    #[test]
    fn test_complete_ir_oracle_carries_child_and_subtype_facts() {
        // CompleteIR oracle: child/subtype facts computed from the full
        // grammar must match the authority the generated sidecar transports.
        use adze_ir::{ProductionId, Rule, Token, TokenPattern};
        let mut grammar = Grammar::new("child-oracle".to_string());
        for (id, name, pattern) in [
            (1u16, "num", TokenPattern::Regex(r"\d+".to_string())),
            (2, "word", TokenPattern::Regex("[a-z]+".to_string())),
            (3, "plus", TokenPattern::String("+".to_string())),
        ] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern,
                    fragile: false,
                },
            );
        }
        for (id, name) in [
            (10u16, "list"),
            (11, "item"),
            (12, "expr"),
            (13, "binary"),
            (14, "leaf"),
        ] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        let mut pid = ProductionId(0);
        let mut add = |grammar: &mut Grammar, lhs: u16, rhs: Vec<adze_ir::Symbol>| {
            grammar.add_rule(Rule {
                lhs: SymbolId(lhs),
                rhs,
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: pid,
            });
            pid = ProductionId(pid.0 + 1);
        };
        use adze_ir::Symbol::{NonTerminal as nt, Repeat, Terminal as term};
        add(&mut grammar, 10, vec![Repeat(Box::new(nt(SymbolId(11))))]);
        add(&mut grammar, 11, vec![term(SymbolId(1))]);
        add(&mut grammar, 12, vec![nt(SymbolId(13))]);
        add(&mut grammar, 12, vec![nt(SymbolId(14))]);
        add(
            &mut grammar,
            13,
            vec![nt(SymbolId(12)), term(SymbolId(3)), nt(SymbolId(12))],
        );
        add(&mut grammar, 14, vec![term(SymbolId(2))]);
        grammar.supertypes.push(SymbolId(12));
        grammar.set_start_symbol(SymbolId(10));
        let language =
            LanguageMetadata::from_runtime("child-oracle", &grammar, &ParseTable::default());
        assert_eq!(
            language.field_schema_availability(),
            FieldSchemaAvailability::CompleteIr
        );
        let list = language
            .child_semantics(SymbolId(10))
            .expect("list child facts");
        assert!(list.multiple && !list.required);
        assert_eq!(list.target_kinds, vec![SymbolId(11)]);
        let item = language
            .child_semantics(SymbolId(11))
            .expect("item child facts");
        assert!(item.required && !item.multiple);
        assert_eq!(item.target_kinds, vec![SymbolId(1)]);
        assert_eq!(
            language.subtypes(SymbolId(12)),
            &[SymbolId(13), SymbolId(14)]
        );
        assert!(language.is_subtype_of(SymbolId(13), SymbolId(12)));
        assert!(!language.is_subtype_of(SymbolId(11), SymbolId(12)));
        // Generated transport and CompleteIR must agree on the same authority.
        let transported = adze_tablegen::field_schema::child_semantics_for_grammar(&grammar);
        for (owner, fact) in &transported {
            let actual = language.child_semantics(*owner).unwrap();
            assert_eq!(
                (actual.required, actual.multiple),
                (fact.required, fact.multiple)
            );
        }
    }

    #[test]
    fn test_field_semantics_agree_with_node_types_facts() {
        // The same normalized grammar feeds both the table generator and
        // the document metadata; required/multiple must agree.
        let mut grammar = schema_test_grammar();
        grammar.try_normalize().expect("schema fixture normalizes");
        let language = schema_test_language();
        let json = adze_tablegen::NodeTypesGenerator::new(&grammar)
            .generate()
            .expect("node types generate");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid node types JSON");
        let by_name: std::collections::HashMap<&str, &serde_json::Value> = parsed
            .as_array()
            .expect("top-level array")
            .iter()
            .map(|node| (node["type"].as_str().unwrap_or(""), node))
            .collect();

        for (owner, field) in [(11u16, "value"), (12, "items")] {
            let semantics = language
                .field_semantics(SymbolId(owner), field)
                .unwrap_or_else(|| panic!("owner {owner} field {field} must have facts"));
            let node = by_name
                .values()
                .find(|node| node["fields"][field].is_object())
                .unwrap_or_else(|| panic!("node types must declare {field}"));
            assert_eq!(
                node["fields"][field]["required"],
                serde_json::Value::Bool(semantics.required),
                "required must agree for owner {owner} field {field}"
            );
            assert_eq!(
                node["fields"][field]["multiple"],
                serde_json::Value::Bool(semantics.multiple),
                "multiple must agree for owner {owner} field {field}"
            );
        }
    }

    fn child_schema_grammar() -> Grammar {
        use adze_ir::{ProductionId, Rule, Token, TokenPattern};
        let mut grammar = Grammar::new("child-schema-doc".to_string());
        for (id, name, pattern) in [
            (1u16, "num", TokenPattern::Regex(r"\d+".to_string())),
            (2, "word", TokenPattern::Regex("[a-z]+".to_string())),
            (3, "plus", TokenPattern::String("+".to_string())),
        ] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern,
                    fragile: false,
                },
            );
        }
        for (id, name) in [
            (10u16, "list"),
            (11, "item"),
            (12, "expr"),
            (13, "binary"),
            (14, "leaf"),
        ] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        let mut pid = ProductionId(0);
        let mut add = |grammar: &mut Grammar, lhs: u16, rhs: Vec<adze_ir::Symbol>| {
            grammar.add_rule(Rule {
                lhs: SymbolId(lhs),
                rhs,
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: pid,
            });
            pid = ProductionId(pid.0 + 1);
        };
        use adze_ir::Symbol::{NonTerminal as nt, Repeat, Terminal as term};
        // list -> item* (repeat carrier, unfielded children)
        add(&mut grammar, 10, vec![Repeat(Box::new(nt(SymbolId(11))))]);
        // item -> num
        add(&mut grammar, 11, vec![term(SymbolId(1))]);
        // expr (supertype) -> binary | leaf
        add(&mut grammar, 12, vec![nt(SymbolId(13))]);
        add(&mut grammar, 12, vec![nt(SymbolId(14))]);
        // binary -> expr plus expr (three unfielded children)
        add(
            &mut grammar,
            13,
            vec![nt(SymbolId(12)), term(SymbolId(3)), nt(SymbolId(12))],
        );
        // leaf -> word
        add(&mut grammar, 14, vec![term(SymbolId(2))]);
        grammar.supertypes.push(SymbolId(12));
        grammar.set_start_symbol(SymbolId(10));
        grammar
    }

    #[test]
    fn test_language_metadata_carries_child_and_subtype_facts() {
        let grammar = child_schema_grammar();
        let language =
            LanguageMetadata::from_runtime("child-fixture", &grammar, &ParseTable::default());
        let list = language
            .child_semantics(SymbolId(10))
            .expect("list must have child facts");
        assert!(list.multiple, "repeat carrier admits several children");
        assert!(!list.required, "zero repetitions admit absence");
        assert_eq!(list.target_kinds, vec![SymbolId(11)]);
        let item = language
            .child_semantics(SymbolId(11))
            .expect("item must have child facts");
        assert!(item.required && !item.multiple);
        assert_eq!(item.target_kinds, vec![SymbolId(1)]);
        assert_eq!(
            language.subtypes(SymbolId(12)),
            &[SymbolId(13), SymbolId(14)]
        );
        assert!(language.is_subtype_of(SymbolId(13), SymbolId(12)));
        assert!(!language.is_subtype_of(SymbolId(11), SymbolId(12)));
    }

    #[test]
    fn test_child_and_subtype_facts_agree_with_node_types() {
        let grammar = child_schema_grammar();
        let language =
            LanguageMetadata::from_runtime("child-fixture", &grammar, &ParseTable::default());
        let json = adze_tablegen::NodeTypesGenerator::new(&grammar)
            .generate()
            .expect("node types generate");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        let entry = |name: &str| {
            parsed
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["type"] == name)
                .unwrap_or_else(|| panic!("node-types must contain {name}"))
                .clone()
        };
        let list_children = &entry("list")["children"];
        assert_eq!(list_children["multiple"], serde_json::Value::Bool(true));
        assert_eq!(list_children["required"], serde_json::Value::Bool(false));
        assert_eq!(list_children["types"][0]["type"], "item");
        let facts = language.child_semantics(SymbolId(10)).unwrap();
        assert_eq!(facts.multiple, list_children["multiple"].as_bool().unwrap());
        assert_eq!(facts.required, list_children["required"].as_bool().unwrap());
        let expr_entry = entry("expr");
        let subtype_names: Vec<&str> = expr_entry["subtypes"]
            .as_array()
            .expect("expr subtypes")
            .iter()
            .map(|sub| sub["type"].as_str().unwrap())
            .collect();
        assert_eq!(subtype_names, vec!["binary", "leaf"]);
        let document_names: Vec<&str> = language
            .subtypes(SymbolId(12))
            .iter()
            .map(|id| language.symbol_name(*id).unwrap())
            .collect();
        assert_eq!(document_names, subtype_names);
    }

    #[test]
    fn test_validate_children_repeat_carrier_and_wrong_kind() {
        let grammar = child_schema_grammar();
        let leaf = |symbol: u16, start: usize| ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte: start,
            end_byte: start + 1,
            field_name: None,
            alias_symbol_id: None,
            children: Vec::new(),
        };
        let item = |start: usize, child: ParseNode| ParseNode {
            symbol: SymbolId(11),
            symbol_id: SymbolId(11),
            start_byte: start,
            end_byte: start + 1,
            field_name: None,
            alias_symbol_id: None,
            children: vec![child],
        };
        let table = ParseTable::default();
        // Two items under the repeat carrier validate.
        let ok = AdzeDocument::from_parse_result(
            "12",
            ParseNode {
                symbol: SymbolId(10),
                symbol_id: SymbolId(10),
                start_byte: 0,
                end_byte: 2,
                field_name: None,
                alias_symbol_id: None,
                children: vec![item(0, leaf(1, 0)), item(1, leaf(1, 1))],
            },
            0,
            "child-fixture",
            &grammar,
            &table,
        );
        assert_eq!(ok.validate_children(), Ok(()));
        // A genuinely absent named child still fails, even if an
        // anonymous token is present in its place.
        let missing = AdzeDocument::from_parse_result(
            "+",
            item(0, leaf(3, 0)),
            0,
            "child-fixture",
            &grammar,
            &table,
        );
        assert!(matches!(
            missing.validate_children(),
            Err(ChildValidationError::MissingRequiredChild { owner, .. }) if owner == SymbolId(11)
        ));
        // A word under item (which admits only num) is not granted.
        let bad = AdzeDocument::from_parse_result(
            "ab",
            ParseNode {
                symbol: SymbolId(10),
                symbol_id: SymbolId(10),
                start_byte: 0,
                end_byte: 2,
                field_name: None,
                alias_symbol_id: None,
                children: vec![item(0, leaf(2, 0))],
            },
            0,
            "child-fixture",
            &grammar,
            &table,
        );
        assert!(matches!(
            bad.validate_children(),
            Err(ChildValidationError::ChildNotGranted { actual, .. }) if actual == SymbolId(2)
        ));
        // Two num children under singular item exceed the non-repeat slot.
        let many = AdzeDocument::from_parse_result(
            "12",
            ParseNode {
                symbol: SymbolId(10),
                symbol_id: SymbolId(10),
                start_byte: 0,
                end_byte: 2,
                field_name: None,
                alias_symbol_id: None,
                children: vec![ParseNode {
                    symbol: SymbolId(11),
                    symbol_id: SymbolId(11),
                    start_byte: 0,
                    end_byte: 1,
                    field_name: None,
                    alias_symbol_id: None,
                    children: vec![leaf(1, 0), leaf(1, 1)],
                }],
            },
            0,
            "child-fixture",
            &grammar,
            &table,
        );
        assert!(matches!(
            many.validate_children(),
            Err(ChildValidationError::TooManyChildren { owner, .. }) if owner == SymbolId(11)
        ));
    }

    #[test]
    fn children_of_a_hidden_rule_count_for_the_node_around_it() {
        use adze_ir::{ProductionId, Rule, Symbol};
        let mut grammar = child_schema_grammar();
        // sign -> _tail, _tail -> num
        for (id, name, rhs) in [
            (15u16, "_tail", Symbol::Terminal(SymbolId(1))),
            (16, "sign", Symbol::NonTerminal(SymbolId(15))),
        ] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
            grammar.add_rule(Rule {
                lhs: SymbolId(id),
                rhs: vec![rhs],
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: ProductionId(id),
            });
        }
        let node = |symbol: u16, children: Vec<ParseNode>| ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte: 0,
            end_byte: 1,
            field_name: None,
            alias_symbol_id: None,
            children,
        };
        let check = |tail: Vec<ParseNode>| {
            AdzeDocument::from_parse_result(
                "1",
                node(16, vec![node(15, tail)]),
                0,
                "child-fixture",
                &grammar,
                &ParseTable::default(),
            )
            .validate_children()
        };
        assert_eq!(check(vec![node(1, vec![])]), Ok(()));
        assert!(matches!(
            check(vec![node(2, vec![])]),
            Err(ChildValidationError::ChildNotGranted { owner, actual, .. })
                if owner == SymbolId(16) && actual == SymbolId(2)
        ));
        assert!(matches!(
            check(vec![]),
            Err(ChildValidationError::MissingRequiredChild { owner, .. }) if owner == SymbolId(16)
        ));

        // The same for a supertype, which can be an anonymous token as well:
        // _tail -> num | "+"
        grammar.supertypes.push(SymbolId(15));
        let check = |grammar: &adze_ir::Grammar, tail| {
            let document = AdzeDocument::from_parse_result(
                "1",
                node(16, vec![node(15, tail)]),
                0,
                "child-fixture",
                grammar,
                &ParseTable::default(),
            );
            document.validate_children()
        };
        assert_eq!(check(&grammar, vec![node(1, vec![])]), Ok(()));
        assert!(matches!(
            check(&grammar, vec![node(2, vec![])]),
            Err(ChildValidationError::ChildNotGranted { actual, .. }) if actual == SymbolId(2)
        ));
        assert!(matches!(
            check(&grammar, vec![]),
            Err(ChildValidationError::MissingRequiredChild { .. })
        ));
        grammar.tokens.insert(
            SymbolId(30),
            adze_ir::Token {
                name: "+".to_string(),
                pattern: adze_ir::TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        grammar.add_rule(Rule {
            lhs: SymbolId(15),
            rhs: vec![Symbol::Terminal(SymbolId(30))],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(30),
        });
        assert_eq!(check(&grammar, vec![node(30, vec![])]), Ok(()));
    }

    #[test]
    fn test_validate_children_rejects_child_under_childless_owner() {
        let grammar = child_schema_grammar();
        let table = ParseTable::default();
        // num (1) is a terminal leaf: it admits no children at all, so a
        // spurious word child under it must not pass by absence of facts.
        let item = ParseNode {
            symbol: SymbolId(11),
            symbol_id: SymbolId(11),
            start_byte: 0,
            end_byte: 1,
            field_name: None,
            alias_symbol_id: None,
            children: vec![ParseNode {
                symbol: SymbolId(1),
                symbol_id: SymbolId(1),
                start_byte: 0,
                end_byte: 1,
                field_name: None,
                alias_symbol_id: None,
                children: vec![ParseNode {
                    symbol: SymbolId(2),
                    symbol_id: SymbolId(2),
                    start_byte: 0,
                    end_byte: 1,
                    field_name: None,
                    alias_symbol_id: None,
                    children: Vec::new(),
                }],
            }],
        };
        let doc = AdzeDocument::from_parse_result(
            "1",
            ParseNode {
                symbol: SymbolId(10),
                symbol_id: SymbolId(10),
                start_byte: 0,
                end_byte: 1,
                field_name: None,
                alias_symbol_id: None,
                children: vec![item],
            },
            0,
            "child-fixture",
            &grammar,
            &table,
        );
        assert!(matches!(
            doc.validate_children(),
            Err(ChildValidationError::ChildNotGranted { owner, actual, .. })
                if owner == SymbolId(1) && actual == SymbolId(2)
        ));
    }

    fn schema_leaf(symbol: u16, start: usize, end: usize, field: &str) -> ParseNode {
        ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte: start,
            end_byte: end,
            field_name: Some(field.to_string()),
            alias_symbol_id: None,
            children: Vec::new(),
        }
    }

    fn schema_test_document(root: ParseNode, source: &str) -> AdzeDocument {
        let mut grammar = schema_test_grammar();
        grammar.try_normalize().expect("schema fixture normalizes");
        // Table order fixes public field ids: FieldId(1) -> "value",
        // FieldId(2) -> "items". "bogus" stays table-known but
        // schema-unknown, so it exercises the unknown-field rule without
        // inventing a parallel grammar fixture.
        let table = ParseTable {
            field_names: vec![
                "value".to_string(),
                "items".to_string(),
                "bogus".to_string(),
            ],
            ..Default::default()
        };
        AdzeDocument::from_parse_result(source, root, 0, "schema-fixture", &grammar, &table)
    }

    /// Valid fielded tree over the shared schema fixture:
    /// doc -value-> item -value-> num, plus group -items-> item -value-> word.
    fn schema_field_document(num_field: &str, word_field: &str) -> AdzeDocument {
        let source = "1a2b";
        let root = ParseNode {
            symbol: SymbolId(10),
            symbol_id: SymbolId(10),
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![
                ParseNode {
                    symbol: SymbolId(11),
                    symbol_id: SymbolId(11),
                    start_byte: 0,
                    end_byte: 2,
                    field_name: Some("value".to_string()),
                    alias_symbol_id: None,
                    children: vec![schema_leaf(1, 0, 1, num_field)],
                },
                ParseNode {
                    symbol: SymbolId(12),
                    symbol_id: SymbolId(12),
                    start_byte: 2,
                    end_byte: source.len(),
                    field_name: None,
                    alias_symbol_id: None,
                    children: vec![ParseNode {
                        symbol: SymbolId(11),
                        symbol_id: SymbolId(11),
                        start_byte: 2,
                        end_byte: source.len(),
                        field_name: Some("items".to_string()),
                        alias_symbol_id: None,
                        children: vec![schema_leaf(2, 2, 3, word_field)],
                    }],
                },
            ],
        };
        schema_test_document(root, source)
    }

    #[test]
    fn test_validate_fields_when_tree_matches_schema_passes() {
        let document = schema_field_document("value", "value");

        assert!(document.tree().validate_structure().is_ok());
        assert_eq!(document.validate_fields(), Ok(()));
    }

    // Direct-edge controls deliberately avoid normalization carriers: the
    // canonical doc.value grant is required, singular, and targets item(11).
    fn direct_schema_document(children: Vec<ParseNode>) -> AdzeDocument {
        schema_test_document(
            ParseNode {
                symbol: SymbolId(10),
                symbol_id: SymbolId(10),
                start_byte: 0,
                end_byte: 2,
                field_name: None,
                alias_symbol_id: None,
                children,
            },
            "12",
        )
    }

    fn direct_schema_item(start: usize) -> ParseNode {
        ParseNode {
            symbol: SymbolId(11),
            symbol_id: SymbolId(11),
            start_byte: start,
            end_byte: start + 1,
            field_name: Some("value".to_string()),
            alias_symbol_id: None,
            children: vec![schema_leaf(1, start, start + 1, "value")],
        }
    }

    #[test]
    fn test_validate_fields_legacy_grants_accept_direct_payload_alternatives() {
        for payload in [1u16, 2] {
            let mut item = direct_schema_item(0);
            item.children[0].symbol = SymbolId(payload);
            item.children[0].symbol_id = SymbolId(payload);
            let document = direct_schema_document(vec![item]);
            assert!(document.tree().validate_structure().is_ok());
            assert!(document.diagnostics().is_empty());
            let fact = document
                .language()
                .field_semantics(SymbolId(10), "value")
                .unwrap();
            assert!(fact.required);
            assert!(!fact.multiple);
            assert_eq!(fact.target_kinds, vec![SymbolId(11)]);
            assert_eq!(document.validate_fields(), Ok(()));
        }
    }

    #[test]
    fn test_validate_fields_strict_at_direct_owner_accepts_both_payload_alternatives() {
        for payload in [1u16, 2] {
            let mut item = direct_schema_item(0);
            item.children[0].symbol = SymbolId(payload);
            item.children[0].symbol_id = SymbolId(payload);
            let document = direct_schema_document(vec![item]);
            assert_eq!(
                document.validate_fields_strict_at(document.tree().root().node_id()),
                Ok(())
            );
            // This operation validates only this owner, not item.value's selected alternative.
            assert_eq!(document.validate_fields(), Ok(()));
        }
    }

    #[test]
    fn test_validate_fields_strict_at_rejects_unfielded_extra_rhs_slot() {
        let mut extra = schema_leaf(1, 1, 2, "value");
        extra.field_name = None;
        let document = direct_schema_document(vec![direct_schema_item(0), extra]);
        let node = document.tree().root().node_id();
        assert!(document.tree().validate_structure().is_ok());
        assert_eq!(document.validate_fields(), Ok(()));
        assert_eq!(
            document.validate_fields_strict_at(node),
            Err(FieldProjectionError::Incomplete { node })
        );
    }

    #[test]
    fn test_validate_fields_rejects_direct_wrong_target() {
        let document = direct_schema_document(vec![schema_leaf(1, 0, 1, "value")]);
        let fact = document
            .language()
            .field_semantics(SymbolId(10), "value")
            .unwrap();
        assert_eq!(fact.target_kinds, vec![SymbolId(11)]);
        assert!(document.tree().validate_structure().is_ok());
        assert!(document.diagnostics().is_empty());
        let node = document.tree().root().node_id();
        let target = document.tree().root().child(0).unwrap().node_id();
        assert_eq!(
            document.validate_fields_strict_at(node),
            Err(FieldProjectionError::WrongTarget {
                node,
                field: "value".into(),
                target,
                actual: SymbolId(1)
            })
        );
    }

    #[test]
    fn test_validate_fields_rejects_direct_missing_required() {
        let document = direct_schema_document(Vec::new());
        let fact = document
            .language()
            .field_semantics(SymbolId(10), "value")
            .unwrap();
        assert!(fact.required);
        assert!(document.tree().validate_structure().is_ok());
        assert!(document.diagnostics().is_empty());
        let node = document.tree().root().node_id();
        assert_eq!(
            document.validate_fields_strict_at(node),
            Err(FieldProjectionError::MissingRequired {
                node,
                field: "value".into()
            })
        );
    }

    #[test]
    fn test_validate_fields_rejects_direct_duplicate_single() {
        let document = direct_schema_document(vec![direct_schema_item(0), direct_schema_item(1)]);
        let fact = document
            .language()
            .field_semantics(SymbolId(10), "value")
            .unwrap();
        assert!(!fact.multiple);
        assert!(document.tree().validate_structure().is_ok());
        assert!(document.diagnostics().is_empty());
        let node = document.tree().root().node_id();
        let targets = document
            .tree()
            .root()
            .child_edges()
            .map(|edge| edge.child().unwrap().node_id())
            .collect();
        assert_eq!(
            document.validate_fields_strict_at(node),
            Err(FieldProjectionError::TooMany {
                node,
                field: "value".into(),
                targets
            })
        );
    }

    #[test]
    fn test_validate_fields_when_field_unknown_to_schema_fails() {
        // "bogus" resolves through the field table but no node kind in the
        // schema is ever granted it.
        let document = schema_field_document("value", "bogus");

        assert_eq!(
            document.validate_fields(),
            Err(FieldValidationError::UnknownField {
                edge_index: 4,
                parent: NodeId::new(4),
                child: NodeId::new(5),
                owner: SymbolId(11),
                field_name: "bogus".to_string(),
            })
        );
    }

    #[test]
    fn test_validate_fields_when_field_name_unknown_to_table_fails() {
        let document = schema_field_document("value", "typo");

        assert_eq!(
            document.tree().node(NodeId::new(5)).unwrap().field_name(),
            Some("typo")
        );
        assert_eq!(
            document.tree().node(NodeId::new(5)).unwrap().field_id(),
            None
        );
        assert_eq!(
            document.validate_fields(),
            Err(FieldValidationError::UnknownField {
                edge_index: 4,
                parent: NodeId::new(4),
                child: NodeId::new(5),
                owner: SymbolId(11),
                field_name: "typo".to_string(),
            })
        );
    }

    #[test]
    fn test_validate_fields_when_field_not_granted_to_owner_fails() {
        // "items" is a real schema field, but only group (12) is granted it;
        // item (11) carrying it must fail rather than validate silently.
        let document = schema_field_document("items", "value");

        assert_eq!(
            document.validate_fields(),
            Err(FieldValidationError::FieldNotGranted {
                edge_index: 2,
                parent: NodeId::new(1),
                child: NodeId::new(2),
                owner: SymbolId(11),
                field_name: "items".to_string(),
            })
        );
    }

    #[test]
    fn test_validate_fields_uses_grammar_owner_despite_visible_alias() {
        let mut document = schema_field_document("value", "value");
        Arc::make_mut(&mut document.snapshot).syntax.nodes[1].visible_id = SymbolId(999);
        Arc::make_mut(&mut document.snapshot).syntax.nodes[1].alias_symbol_id = Some(SymbolId(999));
        assert_eq!(document.validate_fields(), Ok(()));
    }

    #[test]
    fn test_validate_fields_when_field_parent_unknown_fails() {
        let mut document = schema_field_document("value", "value");
        Arc::make_mut(&mut document.snapshot).syntax.edges[0].parent_id = Short(999);
        assert_eq!(
            document.validate_fields(),
            Err(FieldValidationError::UnknownParent {
                edge_index: 0,
                parent: NodeId::new(999),
            })
        );
    }

    #[test]
    fn test_validate_fields_when_field_id_unknown_to_table_fails() {
        let mut document = schema_field_document("value", "value");
        Arc::make_mut(&mut document.snapshot).syntax.edges[0].field_id = FieldId::new(99);

        assert_eq!(
            document.validate_fields(),
            Err(FieldValidationError::UnknownFieldId {
                edge_index: 0,
                parent: NodeId::new(0),
                child: NodeId::new(1),
                field_id: 99,
            })
        );
    }
}
