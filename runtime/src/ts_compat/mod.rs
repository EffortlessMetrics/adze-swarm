//! Minimal Tree-sitter compatibility shims (edits, points, language wrapper).
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

//! Tree-sitter compatibility API
//!
//! This module provides a compatibility layer that mimics the Tree-sitter API,
//! allowing existing Tree-sitter code to work with adze with minimal changes.

use crate::__private::{Input, parse_document_with_schema, parse_input};
use crate::document::{
    AdzeDocument, DocumentFieldSchema, DocumentPoint, Ids, NodeRef, Older, SourceEdit, TreeView,
};
use crate::generated_identity::NativeLanguageIdentityV1;
use crate::generated_schema::GeneratedLanguageDescriptorV2;
use crate::parser_v4::Parser as CoreParser;
use crate::pure_incremental::Edit as CoreEdit;
use crate::pure_parser;
use adze_engine::abi::{TSInputEdit, TSPoint, TSRange};
use adze_glr_core::ParseTable;
use adze_ir::Grammar;
use std::borrow::Cow;
use std::num::NonZeroU16;
use std::sync::Arc;

mod changed_ranges;
mod generated;
mod tree_cursor_nav;
use tree_cursor_nav::Walk;

/// A position in a document, identified by row and column.
///
/// Both count from zero. The column counts bytes.
#[derive(Copy, Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Point {
    pub row: usize,
    pub column: usize,
}

impl Point {
    /// Create a position from a row and a column.
    pub const fn new(row: usize, column: usize) -> Self {
        Self { row, column }
    }
}

/// Writes `(row, column)`, as Tree-sitter does.
impl std::fmt::Display for Point {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({}, {})", self.row, self.column)
    }
}

impl From<DocumentPoint> for Point {
    fn from(value: DocumentPoint) -> Self {
        Self {
            row: value.row as usize,
            column: value.column as usize,
        }
    }
}

impl From<(usize, usize)> for Point {
    fn from((row, column): (usize, usize)) -> Self {
        Point { row, column }
    }
}

impl From<Point> for (usize, usize) {
    fn from(p: Point) -> Self {
        (p.row, p.column)
    }
}

/// A byte and point range in a parsed document.
#[derive(Copy, Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Range {
    pub start_byte: usize,
    pub end_byte: usize,
    pub start_point: Point,
    pub end_point: Point,
}

/// A nonzero Tree-sitter-compatible field identifier.
pub type FieldId = NonZeroU16;

/// An edit to a document.
#[derive(Clone, Debug, Default)]
pub struct InputEdit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start_position: Point,
    pub old_end_position: Point,
    pub new_end_position: Point,
}

impl From<InputEdit> for CoreEdit {
    fn from(e: InputEdit) -> Self {
        CoreEdit {
            start_byte: e.start_byte,
            old_end_byte: e.old_end_byte,
            new_end_byte: e.new_end_byte,
            start_point: core_point(e.start_position),
            old_end_point: core_point(e.old_end_position),
            new_end_point: core_point(e.new_end_position),
        }
    }
}

fn core_point(point: Point) -> pure_parser::Point {
    let narrow = |value| u32::try_from(value).unwrap_or(u32::MAX);
    pure_parser::Point {
        row: narrow(point.row),
        column: narrow(point.column),
    }
}

/// An edit for `adze-engine`. Text beyond its numbers cannot be parsed anyway.
fn engine_edit(edit: &InputEdit) -> TSInputEdit {
    let byte = |value| u32::try_from(value).unwrap_or(u32::MAX);
    let point = |value| {
        let pure_parser::Point { row, column } = core_point(value);
        TSPoint { row, column }
    };
    TSInputEdit {
        start_byte: byte(edit.start_byte),
        old_end_byte: byte(edit.old_end_byte),
        new_end_byte: byte(edit.new_end_byte),
        start_point: point(edit.start_position),
        old_end_point: point(edit.old_end_position),
        new_end_point: point(edit.new_end_position),
    }
}

fn engine_range(range: &TSRange) -> Range {
    let point = |point: TSPoint| Point::new(point.row as usize, point.column as usize);
    Range {
        start_byte: range.start_byte as usize,
        end_byte: range.end_byte as usize,
        start_point: point(range.start_point),
        end_point: point(range.end_point),
    }
}

// A raw TSLanguage has no slot for the co-generated field projection or
// the source owner's identity. Never infer either from a grammar name.
#[derive(Clone)]
enum NativeSource {
    Raw(&'static pure_parser::TSLanguage),
    Generated {
        descriptor: &'static GeneratedLanguageDescriptorV2,
        identity: NativeLanguageIdentityV1,
        node_types: Arc<str>,
    },
}

impl std::fmt::Debug for NativeSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Raw(_) => "Raw",
            Self::Generated { .. } => "Generated",
        })
    }
}

/// A language definition containing grammar and parse tables.
///
/// A clone shares the tables, so it is cheap. The fields are those of
/// [`LanguageData`]. Changing one of them copies shared data first.
#[derive(Clone, Debug)]
pub struct Language(Arc<LanguageData>);

/// The content of a [`Language`].
#[derive(Clone, Debug)]
pub struct LanguageData {
    pub name: String,
    pub grammar: Grammar,
    pub table: ParseTable,
    // Decoded-only languages have no native token patterns.
    source: Option<NativeSource>,
}

impl std::ops::Deref for Language {
    type Target = LanguageData;

    fn deref(&self) -> &LanguageData {
        &self.0
    }
}

impl AsRef<Language> for Language {
    fn as_ref(&self) -> &Language {
        self
    }
}

impl std::ops::DerefMut for Language {
    fn deref_mut(&mut self) -> &mut LanguageData {
        Arc::make_mut(&mut self.0)
    }
}

impl Language {
    pub fn new(name: impl Into<String>, grammar: Grammar, table: ParseTable) -> Self {
        Self(Arc::new(LanguageData {
            name: name.into(),
            grammar,
            table,
            source: None,
        }))
    }

    /// Build a language with the same start identity and field projection
    /// as the generated `parse_document` entry point. Pass the grammar's
    /// `GRAMMAR_NAME`, `&LANGUAGE_DESCRIPTOR_V2` and `&START_IDENTITY`.
    ///
    /// Returns an error for inconsistent or unsupported metadata. No raw
    /// language fallback is attempted.
    pub fn from_generated(
        name: impl Into<String>,
        descriptor: &'static GeneratedLanguageDescriptorV2,
        identity: &NativeLanguageIdentityV1,
    ) -> Result<Self, String> {
        descriptor.validate().map_err(|error| error.to_string())?;
        let table = identity
            .decode_for(descriptor.language)
            .map_err(|error| error.to_string())?;
        let node_types = generated::node_types(&descriptor.field_schema, &table)?.into();
        Ok(Self(Arc::new(LanguageData {
            name: name.into(),
            grammar: table.grammar.clone(),
            table,
            source: Some(NativeSource::Generated {
                descriptor,
                identity: *identity,
                node_types,
            }),
        })))
    }

    /// Parse using only a raw `TSLanguage`. This retains native lexing,
    /// but cannot supply the generated start identity or project fields
    /// across hidden helpers. Use [`Self::from_generated`] when available.
    #[cfg(feature = "pure-rust")]
    pub fn from_ts_language(
        name: impl Into<String>,
        language: &'static pure_parser::TSLanguage,
    ) -> Self {
        Self(Arc::new(LanguageData {
            name: name.into(),
            grammar: crate::decoder::decode_grammar(language),
            table: crate::decoder::decode_parse_table(language),
            source: Some(NativeSource::Raw(language)),
        }))
    }

    fn symbol_metadata_for_id(&self, id: u16) -> Option<&adze_glr_core::SymbolMetadata> {
        let symbol = adze_ir::SymbolId(id);

        self.table
            .symbol_metadata
            .get(id as usize)
            .filter(|metadata| metadata.symbol_id == symbol)
            .or_else(|| {
                self.table
                    .symbol_metadata
                    .iter()
                    .find(|metadata| metadata.symbol_id == symbol)
            })
    }

    /// Get the number of distinct node kinds in this language.
    pub fn node_kind_count(&self) -> usize {
        self.table.symbol_count
    }

    /// Get the node kind name for the given numeric symbol id.
    pub fn node_kind_for_id(&self, id: u16) -> Option<&str> {
        self.symbol_metadata_for_id(id)
            .map(|metadata| metadata.name.as_str())
    }

    /// Get the numeric symbol id for the given node kind and namedness.
    ///
    /// Returns `0` when no matching symbol exists, matching Tree-sitter's
    /// sentinel convention.
    pub fn id_for_node_kind(&self, kind: &str, named: bool) -> u16 {
        self.table
            .symbol_metadata
            .iter()
            .find(|metadata| metadata.name == kind && metadata.is_named == named)
            .map(|metadata| metadata.symbol_id.0)
            .unwrap_or(0)
    }

    /// Check whether the given node kind id is named.
    pub fn node_kind_is_named(&self, id: u16) -> bool {
        self.symbol_metadata_for_id(id)
            .map(|metadata| metadata.is_named)
            .unwrap_or(false)
    }

    /// Check whether the given node kind id is visible.
    pub fn node_kind_is_visible(&self, id: u16) -> bool {
        self.symbol_metadata_for_id(id)
            .map(|metadata| metadata.is_visible)
            .unwrap_or(false)
    }

    /// Check whether the given node kind id is a supertype.
    pub fn node_kind_is_supertype(&self, id: u16) -> bool {
        self.symbol_metadata_for_id(id)
            .map(|metadata| metadata.is_supertype)
            .unwrap_or(false)
    }

    /// Get the number of distinct field names in this language.
    pub fn field_count(&self) -> usize {
        self.table.field_names.len()
    }

    /// Get the field name for a nonzero Tree-sitter-style field id.
    pub fn field_name_for_id(&self, field_id: u16) -> Option<&str> {
        let index = usize::from(field_id.checked_sub(1)?);
        self.table.field_names.get(index).map(String::as_str)
    }

    /// Get the nonzero Tree-sitter-style field id for the given field name.
    pub fn field_id_for_name(&self, field_name: impl AsRef<[u8]>) -> Option<FieldId> {
        let field_name = field_name.as_ref();
        self.table
            .field_names
            .iter()
            .position(|name| name.as_bytes() == field_name)
            .and_then(|index| index.checked_add(1))
            .and_then(|id| u16::try_from(id).ok())
            .and_then(FieldId::new)
    }

    /// Generate advisory Tree-sitter-style `node-types.json` metadata.
    ///
    /// [`Self::from_generated`] uses the producer's field, child and subtype
    /// facts. Raw decoded languages have no source schema and may expose
    /// placeholder names. A field is required only when every alternative guarantees it.
    /// Its types include anonymous literals by ABI display name. A custom
    /// display name can differ from the original matched text. This API
    /// lists visible named tokens as top-level entries. For a generated or
    /// decoded language it keeps grammar names where a tree shows an alias.
    /// The `NODE_TYPES.json` file that a build writes lists the aliases.
    pub fn node_types_json(&self) -> String {
        if let Some(NativeSource::Generated { node_types, .. }) = &self.source {
            return node_types.to_string();
        }
        adze_tablegen::StaticLanguageGenerator::new(self.grammar.clone(), self.table.clone())
            .generate_node_types()
    }
}

/// A parser that can parse source code using a language.
///
/// It can move to another thread. Threads that parse at the same time each
/// need their own, and can share the [`Language`].
pub struct Parser {
    core: Option<CoreParser>,
    lang: Option<Language>,
}

/// The error of [`Parser::set_language`].
///
/// No language is refused today: [`Language::from_generated`] checks it before.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LanguageError(());

impl std::fmt::Display for LanguageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the parser cannot use this language")
    }
}

impl std::error::Error for LanguageError {}

impl From<LanguageError> for String {
    fn from(error: LanguageError) -> Self {
        error.to_string()
    }
}

/// The text with each byte that is not UTF-8 replaced by the control character
/// SUBSTITUTE, so that all positions stay.
fn as_utf8(text: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(text) {
        return Cow::Borrowed(text);
    }
    let mut valid = String::with_capacity(text.len());
    for chunk in text.utf8_chunks() {
        valid.push_str(chunk.valid());
        valid.extend(chunk.invalid().iter().map(|_| '\u{1a}'));
    }
    Cow::Owned(valid)
}

impl Parser {
    /// Create a new parser.
    pub fn new() -> Self {
        Self {
            core: None,
            lang: None,
        }
    }

    /// Set the language for this parser.
    ///
    /// The language can be a `&Language`, as in Tree-sitter, a `Language` or an
    /// `Arc<Language>`.
    pub fn set_language(&mut self, language: impl AsRef<Language>) -> Result<(), LanguageError> {
        let language = language.as_ref();
        // Generated languages take the native document path. Building a
        // second parser would clone a table and grammar that are never used.
        self.core = language.source.is_none().then(|| {
            CoreParser::new(
                language.grammar.clone(),
                language.table.clone(),
                language.name.clone(),
            )
        });
        self.lang = Some(language.clone());
        Ok(())
    }

    /// Parse a text, with the tree of an older one if there is any.
    ///
    /// Tell the old tree about each change of the text with [`Tree::edit`]
    /// first. Then a grammar imported from Tree-sitter reads only the parts that
    /// changed, and takes over all other nodes. If the edits do not lead to this
    /// text, or cut a character, it reads the whole text. All other grammars
    /// always do. The new tree is the one that the text gives without an old
    /// tree, if the rows and columns of the edits are right.
    ///
    /// Text that is not valid UTF-8 is read too. Each wrong byte counts as one
    /// unknown character (U+001A).
    pub fn parse(&mut self, source: impl AsRef<[u8]>, old: Option<&Tree>) -> Option<Tree> {
        let bytes = source.as_ref();
        let source = &*as_utf8(bytes);
        let lang = self.lang.as_ref()?;

        if let Some(native) = &lang.source {
            let edits: Vec<_> = (old.iter().flat_map(|old| &old.edits))
                .map(|edit| SourceEdit {
                    start_byte: edit.start_byte,
                    old_end_byte: edit.old_end_byte,
                    new_end_byte: edit.new_end_byte,
                })
                .collect();
            let input = Input {
                text: source,
                bytes,
                older: old.map(|old| Older {
                    document: &old.document,
                    edits: &edits,
                }),
            };
            let document = match native {
                NativeSource::Raw(language) => parse_document_with_schema(
                    input,
                    language,
                    &lang.name,
                    DocumentFieldSchema::Unavailable,
                ),
                NativeSource::Generated {
                    descriptor,
                    identity,
                    ..
                } => parse_input(input, descriptor, Some(identity), &lang.name),
            }
            .ok()?;
            return Some(Tree::from_document(lang, &document));
        }

        let core_parser = self.core.as_mut()?;
        match core_parser.parse_document(source) {
            Ok(document) => Some(Tree::from_document(lang, &document)),
            Err(_) => None,
        }
    }

    /// Get the current language.
    pub fn language(&self) -> Option<&Language> {
        self.lang.as_ref()
    }
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

/// A parsed syntax tree.
#[derive(Clone, Debug)]
pub struct Tree {
    /// The nodes of an engine tree are where the edits move them.
    document: AdzeDocument,
    edits: Vec<InputEdit>,
    pub(crate) language: Language,
}

impl Tree {
    /// Build a Tree-sitter-compatible tree from a native parse document.
    ///
    /// The adapter shares the immutable document snapshot, including byte and
    /// point ranges. It remains usable after the original handle is dropped.
    ///
    /// Rules that Tree-sitter hides, such as repetition helpers, supertypes and
    /// names with a leading underscore, do not appear. Their children take their
    /// place and their field. The document keeps every node. Hidden tokens and
    /// skipped whitespace stay as anonymous children, unlike in Tree-sitter.
    /// The first look at a node prepares this for all views of the document.
    ///
    /// The language can be a `Language`, a `&Language` or an `Arc<Language>`.
    pub fn from_document(language: impl AsRef<Language>, document: &AdzeDocument) -> Self {
        Self {
            document: document.clone(),
            edits: Vec::new(),
            language: language.as_ref().clone(),
        }
    }

    fn view(&self) -> TreeView<'_> {
        self.document.shown_view()
    }

    /// Get the language that was used to parse this tree.
    pub fn language(&self) -> &Language {
        &self.language
    }

    /// Tell the tree about a change of the text, so that [`Parser::parse`] can
    /// use it for the new text.
    ///
    /// In a grammar imported from Tree-sitter, the nodes move as they do there:
    /// those behind the change keep their text, and those around it get longer
    /// or shorter. The nodes of all other grammars keep their positions.
    pub fn edit(&mut self, edit: &InputEdit) {
        self.document.edit_nodes(&engine_edit(edit));
        self.edits.push(edit.clone());
    }

    /// Get the ranges where the syntax of a newer tree differs from this one.
    ///
    /// Tell this tree about each change of the text with [`edit`](Self::edit)
    /// first, so that its nodes match the new text. The ranges are positions in
    /// the new text. They come in order and do not touch. As in Tree-sitter,
    /// text that changed without another kind of node, such as a new name for a
    /// variable, is not in them, and a range can hold more than what changed.
    pub fn changed_ranges(&self, other: &Self) -> impl ExactSizeIterator<Item = Range> + use<> {
        let ranges = match self.document.engine_changes(&other.document) {
            Some(ranges) => ranges.iter().map(engine_range).collect(),
            None => changed_ranges::changed_ranges(self, other),
        };
        ranges.into_iter()
    }

    /// Get the root node of this tree.
    pub fn root_node(&self) -> Node<'_> {
        Node::new(self, self.view().root())
    }

    /// Create a cursor that starts at the root node.
    pub fn walk(&self) -> TreeCursor<'_> {
        self.root_node().walk()
    }

    /// Get the root kind as a string.
    pub fn root_kind(&self) -> &str {
        self.root_node().display_name()
    }

    fn kind_for_symbol(&self, sym: u16) -> &str {
        if let Some(metadata) = self.language.symbol_metadata_for_id(sym) {
            return metadata.name.as_str();
        }
        // Try direct rule name mapping first
        if let Some(name) = self
            .language
            .grammar
            .rule_names
            .get(&adze_ir::SymbolId(sym))
        {
            return name.as_str();
        }
        // Fallback: if index_to_symbol is populated, prefer that
        if let Some(name) = self
            .language
            .table
            .index_to_symbol
            .get(sym as usize)
            .and_then(|sid| self.language.grammar.rule_names.get(sid))
        {
            return name.as_str();
        }
        "unknown"
    }

    /// Get the number of errors in this tree.
    pub fn error_count(&self) -> usize {
        self.document.metadata().error_count
    }

    /// Include errors in the selected tree even without a parser event count.
    pub fn has_errors(&self) -> bool {
        self.document.tree().has_errors()
    }
}

/// A node in a syntax tree.
///
/// Nodes are lightweight handles on places in the owning document's selected
/// tree, without cloned subtrees.
#[derive(Clone, Copy)]
pub struct Node<'a> {
    tree: &'a Tree,
    place: NodeRef<'a>,
}

impl<'a> Node<'a> {
    fn new(tree: &'a Tree, place: NodeRef<'a>) -> Self {
        Self { tree, place }
    }

    #[inline]
    fn view(&self) -> TreeView<'a> {
        self.tree.view()
    }

    fn ids(&self) -> Option<Ids> {
        self.view().ids(self.place)
    }

    fn all_children(&self) -> impl Iterator<Item = Node<'a>> + use<'a> {
        let tree = self.tree;
        (self.view().edges(self.place)).map(move |edge| Node::new(tree, edge.child()))
    }

    /// Get a number that no other node of this tree has.
    ///
    /// Clones of a tree share the numbers. So do the nodes that
    /// [`Parser::parse`] or [`AdzeDocument::reparse`] takes over from an older
    /// tree, as in Tree-sitter. An [edit](Tree::edit) can give a new number to
    /// the nodes that it changes. All other nodes of trees that exist at the same
    /// time have different numbers.
    pub fn id(&self) -> usize {
        self.view().address(self.place)
    }

    /// Get the language that was used to parse this node's tree.
    pub fn language(&self) -> &'a Language {
        self.tree.language()
    }

    fn document_kind(&self) -> Option<&'a crate::document::NodeKind> {
        self.view().kind(self.place)
    }

    fn display_name(&self) -> &'a str {
        self.document_kind()
            .map(|kind| kind.name())
            .unwrap_or_else(|| self.tree.kind_for_symbol(self.kind_id()))
    }

    /// Get the kind of this node as a string.
    pub fn kind(&self) -> &'a str {
        self.display_name()
    }

    /// Get this node's kind as a numerical symbol id.
    pub fn kind_id(&self) -> u16 {
        self.ids().map_or(0, |ids| ids.visible.0)
    }

    /// Get this node's grammar symbol id, ignoring aliases.
    ///
    /// Alias-visible `kind_id()` may differ from this value when production
    /// alias metadata applies.
    pub fn grammar_id(&self) -> u16 {
        self.ids().map_or(0, |ids| ids.grammar.0)
    }

    /// Get this node's grammar symbol name, ignoring aliases.
    ///
    /// Alias-visible `kind()` may differ from this value when production alias
    /// metadata applies.
    pub fn grammar_name(&self) -> &'a str {
        self.tree
            .document
            .language()
            .symbol_name(adze_ir::SymbolId(self.grammar_id()))
            .unwrap_or_else(|| self.tree.kind_for_symbol(self.grammar_id()))
    }

    /// Get the start byte of this node.
    #[inline]
    pub fn start_byte(&self) -> usize {
        self.byte_range().start
    }

    /// Get the end byte of this node.
    #[inline]
    pub fn end_byte(&self) -> usize {
        self.byte_range().end
    }

    /// Get the start position of this node.
    pub fn start_position(&self) -> Point {
        self.view().point_range(self.place).start.into()
    }

    /// Get the end position of this node.
    pub fn end_position(&self) -> Point {
        self.view().point_range(self.place).end.into()
    }

    /// Get the full byte and point range of this node.
    pub fn range(&self) -> Range {
        Range {
            start_byte: self.start_byte(),
            end_byte: self.end_byte(),
            start_point: self.start_position(),
            end_point: self.end_position(),
        }
    }

    /// Get the number of children.
    #[inline]
    pub fn child_count(&self) -> usize {
        self.view().child_count(self.place)
    }

    /// Get this node's descendant count, including the node itself.
    pub fn descendant_count(&self) -> usize {
        let view = self.view();
        (view.table().subtree_range(view.id(self.place))).map_or(0, |range| range.len())
    }

    /// Get a child by index.
    #[inline]
    pub fn child(&self, index: usize) -> Option<Node<'a>> {
        (self.view().child(self.place, index)).map(|child| Node::new(self.tree, child))
    }

    /// Iterate over this node's children.
    ///
    /// The cursor is reset to this node first. Get one from [`Node::walk`] or
    /// [`Tree::walk`] and reuse it for further calls.
    pub fn children<'cursor>(
        &self,
        cursor: &'cursor mut TreeCursor<'a>,
    ) -> impl ExactSizeIterator<Item = Node<'a>> + use<'a, 'cursor> {
        cursor.reset(*self);
        cursor.goto_first_child();
        (0..self.child_count()).map(move |_| {
            let child = cursor.node();
            cursor.goto_next_sibling();
            child
        })
    }

    /// Iterate over this node's named children. See also [`Node::children`].
    pub fn named_children<'cursor>(
        &self,
        cursor: &'cursor mut TreeCursor<'a>,
    ) -> impl ExactSizeIterator<Item = Node<'a>> + use<'a, 'cursor> {
        cursor.reset(*self);
        cursor.goto_first_child();
        (0..self.named_child_count()).map(move |_| {
            while !cursor.node().is_named() && cursor.goto_next_sibling() {}
            let child = cursor.node();
            cursor.goto_next_sibling();
            child
        })
    }

    /// Iterate over the children with the given field name. See also
    /// [`Node::children`].
    pub fn children_by_field_name<'cursor>(
        &self,
        field_name: &str,
        cursor: &'cursor mut TreeCursor<'a>,
    ) -> impl Iterator<Item = Node<'a>> + use<'a, 'cursor> {
        let language = self.language();
        let field = language
            .field_id_for_name(field_name)
            .and_then(|id| language.field_name_for_id(id.get()));
        self.children_in_field(field, cursor)
    }

    /// Iterate over the children with the given field id. See also
    /// [`Node::children`].
    pub fn children_by_field_id<'cursor>(
        &self,
        field_id: FieldId,
        cursor: &'cursor mut TreeCursor<'a>,
    ) -> impl Iterator<Item = Node<'a>> + use<'a, 'cursor> {
        let field = self.language().field_name_for_id(field_id.get());
        self.children_in_field(field, cursor)
    }

    fn children_in_field<'cursor>(
        &self,
        field: Option<&'a str>,
        cursor: &'cursor mut TreeCursor<'a>,
    ) -> impl Iterator<Item = Node<'a>> + use<'a, 'cursor> {
        cursor.reset(*self);
        let mut more = field.is_some() && cursor.goto_first_child();
        std::iter::from_fn(move || {
            while more {
                let child = (cursor.field_name() == field).then(|| cursor.node());
                more = cursor.goto_next_sibling();
                if child.is_some() {
                    return child;
                }
            }
            None
        })
    }

    /// Get this node's child that is or contains the given descendant.
    ///
    /// The result is `None` if `descendant` is not below this node.
    pub fn child_with_descendant(&self, descendant: Node<'a>) -> Option<Node<'a>> {
        let child = (self.view()).child_around(self.place, descendant.view(), descendant.place)?;
        Some(Node::new(self.tree, child))
    }

    /// Get this node's first child that contains or starts after the given byte.
    pub fn first_child_for_byte(&self, byte: usize) -> Option<Node<'a>> {
        self.all_children().find(|child| child.end_byte() > byte)
    }

    /// Get this node's first named child that contains or starts after the given byte.
    pub fn first_named_child_for_byte(&self, byte: usize) -> Option<Node<'a>> {
        self.all_children()
            .find(|child| child.end_byte() > byte && child.is_named())
    }

    /// Get this node's parent, if it is not the root node.
    pub fn parent(&self) -> Option<Node<'a>> {
        (self.view().parent(self.place)).map(|parent| Node::new(self.tree, parent))
    }

    /// Get this node's next sibling, if any.
    pub fn next_sibling(&self) -> Option<Node<'a>> {
        (self.view().next_sibling(self.place)).map(|place| Node::new(self.tree, place))
    }

    /// Get this node's previous sibling, if any.
    pub fn prev_sibling(&self) -> Option<Node<'a>> {
        (self.view().prev_sibling(self.place)).map(|place| Node::new(self.tree, place))
    }

    /// Check if this node is named after applying alias-visible identity.
    pub fn is_named(&self) -> bool {
        if let Some(kind) = self.document_kind() {
            let is_alias = || self.ids().is_some_and(|ids| ids.alias.is_some());
            return kind.is_named() || !kind.is_visible() && is_alias();
        }
        // Older manual trees can have no native kind metadata at all.
        let visible_symbol = self.kind_id();
        self.tree
            .language
            .symbol_metadata_for_id(visible_symbol)
            .map(|metadata| metadata.is_named)
            .unwrap_or_else(|| {
                !self
                    .tree
                    .language
                    .grammar
                    .tokens
                    .contains_key(&adze_ir::SymbolId(visible_symbol))
            })
    }

    /// Check if this node is extra after applying alias-visible identity.
    pub fn is_extra(&self) -> bool {
        let is_extra = self.view().is_extra(self.place);
        if is_extra || self.document_kind().is_some() {
            return is_extra;
        }
        let visible_symbol = self.kind_id();
        self.tree
            .language
            .symbol_metadata_for_id(visible_symbol)
            .map(|metadata| metadata.is_extra)
            .unwrap_or_else(|| {
                self.tree
                    .language
                    .table
                    .extras
                    .contains(&adze_ir::SymbolId(visible_symbol))
            })
    }

    /// Get the number of named children.
    pub fn named_child_count(&self) -> usize {
        self.all_children().filter(Node::is_named).count()
    }

    /// Get a named child by named-child index.
    pub fn named_child(&self, index: usize) -> Option<Node<'a>> {
        self.all_children().filter(Node::is_named).nth(index)
    }

    /// Get the smallest descendant that contains the given byte range.
    pub fn descendant_for_byte_range(&self, start: usize, end: usize) -> Option<Node<'a>> {
        self.deepest_containing(false, start, end, Self::byte_range)
    }

    /// Get the smallest named descendant that contains the given byte range.
    pub fn named_descendant_for_byte_range(&self, start: usize, end: usize) -> Option<Node<'a>> {
        self.deepest_containing(true, start, end, Self::byte_range)
    }

    fn point_range(&self) -> std::ops::Range<Point> {
        self.start_position()..self.end_position()
    }

    /// Get the smallest descendant that contains the given point range.
    pub fn descendant_for_point_range(&self, start: Point, end: Point) -> Option<Node<'a>> {
        self.deepest_containing(false, start, end, Self::point_range)
    }

    /// Get the smallest named descendant that contains the given point range.
    pub fn named_descendant_for_point_range(&self, start: Point, end: Point) -> Option<Node<'a>> {
        self.deepest_containing(true, start, end, Self::point_range)
    }

    fn deepest_containing<P: Ord>(
        &self,
        named_only: bool,
        start: P,
        end: P,
        range: impl Fn(&Self) -> std::ops::Range<P>,
    ) -> Option<Self> {
        let bounds = range(self);
        if end < start || start < bounds.start || end > bounds.end {
            return None;
        }
        let mut current = Some(*self);
        let mut best = None;
        while let Some(node) = current {
            // An anonymous node may still have a named descendant.
            if !named_only || node.is_named() {
                best = Some(node);
            }
            current = node.all_children().find(|child| {
                let span = range(child);
                // At a boundary, skip the preceding nonempty child.
                // An empty child at that position (e.g. missing at EOF)
                // is itself a match.
                span.start <= start
                    && end <= span.end
                    && (start < span.end || span.start == span.end)
            });
        }
        best
    }

    /// Get this node's next named sibling, skipping anonymous siblings.
    pub fn next_named_sibling(&self) -> Option<Node<'a>> {
        std::iter::successors(self.next_sibling(), Node::next_sibling).find(Node::is_named)
    }

    /// Get this node's previous named sibling, skipping anonymous siblings.
    pub fn prev_named_sibling(&self) -> Option<Node<'a>> {
        std::iter::successors(self.prev_sibling(), Node::prev_sibling).find(Node::is_named)
    }

    /// Convert this node and its named descendants to a Tree-sitter-style S-expression.
    pub fn to_sexp(&self) -> String {
        let mut result = String::new();
        self.write_sexp_head(&mut result);
        let mut stack = vec![self.view().edges(self.place)];
        while let Some(edges) = stack.last_mut() {
            let Some(edge) = edges.next() else {
                result.push(')');
                stack.pop();
                continue;
            };
            let child = Node::new(self.tree, edge.child());
            if !child.is_named() && !child.is_error() && !child.is_missing() {
                continue;
            }
            result.push(' ');
            if let (Some(_), Some(field)) = self.view().edge_field(edge) {
                result.push_str(field);
                result.push_str(": ");
            }
            child.write_sexp_head(&mut result);
            stack.push(self.view().edges(child.place));
        }
        result
    }

    fn write_sexp_head(&self, result: &mut String) {
        result.push('(');
        if self.is_missing() {
            result.push_str("MISSING");
        } else if self.is_error() {
            result.push_str("ERROR");
        } else {
            result.push_str(self.kind());
        }
    }

    /// Create a cursor rooted at this node.
    pub fn walk(&self) -> TreeCursor<'a> {
        TreeCursor::new(self.tree, self.place)
    }

    /// Get the field name attached to this node's edge from its parent.
    pub fn field_name(&self) -> Option<&'a str> {
        let (id, name) = self.view().field(self.place);
        id.and(name)
    }

    /// Get the field name for a child edge by child index.
    pub fn field_name_for_child(&self, index: usize) -> Option<&'a str> {
        let view = self.view();
        let (id, name) = view.edge_field(view.edge(self.place, index)?);
        id.and(name)
    }

    /// Get the field name of a named child by named-child index.
    pub fn field_name_for_named_child(&self, index: u32) -> Option<&'a str> {
        self.named_child(usize::try_from(index).ok()?)?.field_name()
    }

    /// Get the nonzero Tree-sitter-style field id for a child edge by child index.
    pub fn field_id_for_child(&self, index: usize) -> Option<FieldId> {
        let field_name = self.field_name_for_child(index)?;
        self.language().field_id_for_name(field_name)
    }

    /// Get the first child attached through the given field name.
    pub fn child_by_field_name(&self, field_name: impl AsRef<[u8]>) -> Option<Node<'a>> {
        let (view, wanted) = (self.view(), field_name.as_ref());
        let edge = view.edges(self.place).find(|edge| {
            let (id, name) = view.edge_field(*edge);
            id.and(name).is_some_and(|name| name.as_bytes() == wanted)
        })?;
        Some(Node::new(self.tree, edge.child()))
    }

    /// Get the first child attached through the given Tree-sitter-style field id.
    pub fn child_by_field_id(&self, field_id: u16) -> Option<Node<'a>> {
        let field_name = self.language().field_name_for_id(field_id)?;
        self.child_by_field_name(field_name)
    }

    /// Check if this node is an error node.
    ///
    /// A missing node is not one. See [`Node::is_missing`].
    pub fn is_error(&self) -> bool {
        let flags = self.view().flags(self.place);
        flags.is_error() && !flags.is_missing()
    }

    /// Check if this node is missing (was expected but not found).
    pub fn is_missing(&self) -> bool {
        self.view().flags(self.place).is_missing()
    }

    /// Check if this node or any descendant is an error node.
    pub fn has_error(&self) -> bool {
        // Flat error flags already fold in descendant errors (and the ambient
        // error count at the document root), matching the recursive walk.
        self.view().flags(self.place).has_error()
    }

    /// Get the byte range of this node.
    #[inline]
    pub fn byte_range(&self) -> std::ops::Range<usize> {
        self.view().byte_range(self.place)
    }

    /// Get the text content of this node.
    pub fn utf8_text<'b>(&self, source: &'b [u8]) -> Result<&'b str, std::str::Utf8Error> {
        let range = self.byte_range();
        let slice = source.get(range).unwrap_or(&[]);
        std::str::from_utf8(slice)
    }

    /// Get the text content of this node as a string.
    pub fn text(&self, source: &[u8]) -> String {
        self.utf8_text(source).unwrap_or("").to_string()
    }
}

/// Two nodes are equal if they are the same node of the same tree, or of a clone
/// of it. Nodes with the same kind and text are not.
impl PartialEq for Node<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for Node<'_> {}

impl std::hash::Hash for Node<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id().hash(state);
    }
}

/// Writes the kind and the positions, as Tree-sitter does.
impl std::fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{{Node {} {} - {}}}",
            self.kind(),
            self.start_position(),
            self.end_position()
        )
    }
}

/// A cursor for walking a syntax tree without allocating child vectors.
#[derive(Debug, Clone)]
pub struct TreeCursor<'a> {
    walk: Walk<'a>,
}

impl<'a> TreeCursor<'a> {
    fn new(tree: &'a Tree, place: NodeRef<'a>) -> Self {
        Self {
            walk: Walk::new(tree, place),
        }
    }

    /// Get the cursor's current node.
    pub fn node(&self) -> Node<'a> {
        Node::new(self.walk.tree(), self.walk.place())
    }

    /// Get the cursor depth relative to the node used to create it.
    pub fn depth(&self) -> usize {
        self.walk.depth()
    }

    /// Get the current node's preorder descendant index relative to the cursor root.
    ///
    /// Preorder flat ids are dense, so the index is the id offset from the
    /// cursor root.
    pub fn descendant_index(&self) -> usize {
        self.walk.descendant_index()
    }

    /// Move to the node at the given preorder descendant index, if it exists.
    pub fn goto_descendant(&mut self, descendant_index: usize) {
        self.walk.goto_descendant(descendant_index);
    }

    /// Move to the first child of the current node.
    pub fn goto_first_child(&mut self) -> bool {
        self.walk.goto_first_child()
    }

    /// Move to the last child of the current node.
    pub fn goto_last_child(&mut self) -> bool {
        self.walk.goto_last_child()
    }

    /// Move to the first child that contains or starts after the given byte.
    pub fn goto_first_child_for_byte(&mut self, byte: usize) -> Option<usize> {
        self.goto_first_child_where(|child| child.end_byte() > byte)
    }

    /// Move to the first child that contains or starts after the given point.
    pub fn goto_first_child_for_point(&mut self, point: Point) -> Option<usize> {
        self.goto_first_child_where(|child| child.end_position() > point)
    }

    fn goto_first_child_where(&mut self, fits: impl Fn(&Node<'a>) -> bool) -> Option<usize> {
        let index = self.node().all_children().position(|child| fits(&child))?;
        let mut moved = self.goto_first_child();
        for _ in 0..index {
            moved = moved && self.goto_next_sibling();
        }
        moved.then_some(index)
    }

    /// Move to the next sibling of the current node.
    pub fn goto_next_sibling(&mut self) -> bool {
        self.walk.goto_next_sibling()
    }

    /// Move to the previous sibling of the current node.
    pub fn goto_previous_sibling(&mut self) -> bool {
        self.walk.goto_previous_sibling()
    }

    /// Move to the parent of the current node.
    pub fn goto_parent(&mut self) -> bool {
        self.walk.goto_parent()
    }

    /// Get the field name attached to the current node's parent edge.
    pub fn field_name(&self) -> Option<&'a str> {
        if self.depth() == 0 {
            return None;
        }
        let (id, name) = self.walk.tree().view().field(self.walk.place());
        id.and(name)
    }

    /// Get the nonzero Tree-sitter-style field id for the current parent edge.
    pub fn field_id(&self) -> Option<FieldId> {
        let field_name = self.field_name()?;
        self.walk.tree().language().field_id_for_name(field_name)
    }

    /// Reset this cursor to the given node and clear parent traversal state.
    pub fn reset(&mut self, node: Node<'a>) {
        *self = Self::new(node.tree, node.place);
    }

    /// Reset this cursor to another cursor's node and parent traversal state.
    pub fn reset_to(&mut self, cursor: &Self) {
        self.walk.clone_from(&cursor.walk);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser_v4::ParseNode;
    use adze_glr_core::Action;
    use adze_ir::SymbolId;
    use std::collections::BTreeMap;

    fn empty_parse_table_language() -> Arc<Language> {
        Arc::new(Language::new(
            "ts_compat_empty_parse_table",
            Grammar::default(),
            ParseTable::default(),
        ))
    }

    fn accept_on_eof_language() -> Arc<Language> {
        let parse_table = ParseTable {
            symbol_to_index: BTreeMap::from([(SymbolId(0), 0)]),
            action_table: vec![vec![vec![Action::Accept]]],
            ..Default::default()
        };

        Arc::new(Language::new(
            "ts_compat_accept_on_eof",
            Grammar::default(),
            parse_table,
        ))
    }

    fn parse_node(symbol: u16, start_byte: usize, end_byte: usize) -> ParseNode {
        ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte,
            end_byte,
            field_name: None,
            alias_symbol_id: None,
            children: Vec::new(),
        }
    }

    fn branch_node(
        symbol: u16,
        start_byte: usize,
        end_byte: usize,
        children: Vec<ParseNode>,
    ) -> ParseNode {
        ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte,
            end_byte,
            field_name: None,
            alias_symbol_id: None,
            children,
        }
    }

    fn compat_tree(root: ParseNode, source: &str, error_count: usize) -> Tree {
        let language = empty_parse_table_language();
        let document = AdzeDocument::from_parse_result(
            source,
            root,
            error_count,
            &language.name,
            &language.grammar,
            &language.table,
        );
        Tree::from_document(Arc::clone(&language), &document)
    }

    /// Root(1, 0..5) with left(2, 0..2) holding leaf(4, 0..1) and
    /// right(3, 2..5): exercises parent chains and sibling edges below the root.
    fn nested_compat_tree() -> Tree {
        let leaf = parse_node(4, 0, 1);
        let left = branch_node(2, 0, 2, vec![leaf]);
        let right = parse_node(3, 2, 5);
        let root = branch_node(1, 0, 5, vec![left, right]);
        compat_tree(root, "abcde", 0)
    }

    #[test]
    fn test_adapter_reuses_native_points_without_indexing_source_again() {
        let language = empty_parse_table_language();
        let source = "α\r\n漢";
        let doc = AdzeDocument::from_parse_result(
            source,
            branch_node(1, 0, 7, vec![parse_node(2, 4, 7)]),
            0,
            &language.name,
            &language.grammar,
            &language.table,
        );
        let before = crate::document::index_build_stats();
        let tree = Tree::from_document(language, &doc);
        let child = tree.root_node().child(0).unwrap();
        assert_eq!(child.start_position(), Point { row: 1, column: 0 });
        assert_eq!(child.end_position(), Point { row: 1, column: 3 });
        let mut cursor = tree.root_node().walk();
        assert_eq!(
            cursor.goto_first_child_for_point(Point { row: 1, column: 1 }),
            Some(0)
        );
        assert_eq!(crate::document::index_build_stats(), before);
        assert!(std::ptr::eq(
            doc.tree().root().record(),
            tree.view()
                .table()
                .node_record(tree.view().id(tree.root_node().place))
                .unwrap()
        ));
    }

    #[test]
    fn test_deep_sexp_renders_each_node_on_a_small_stack() {
        const DEPTH: usize = 16_384;
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let mut root = parse_node(1, 0, 1);
                for _ in 1..DEPTH {
                    root = branch_node(1, 0, 1, vec![root]);
                }
                let tree = compat_tree(root, "x", 0);
                let root = tree.root_node();
                assert_eq!(root.descendant_count(), DEPTH);
                assert_eq!(
                    root.to_sexp(),
                    format!(
                        "{}(unknown){}",
                        "(unknown ".repeat(DEPTH - 1),
                        ")".repeat(DEPTH - 1)
                    )
                );
                let mut cursor = root.walk();
                cursor.goto_descendant(DEPTH - 1);
                assert_eq!(cursor.depth(), DEPTH - 1);
                assert_eq!(cursor.node().descendant_count(), 1);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn tree_clone_shares_single_document_store() {
        let tree = nested_compat_tree();
        let shared = tree.clone();

        // Cloned trees read one canonical document store: no second tree copy.
        assert!(std::ptr::eq(
            tree.document.syntax(),
            shared.document.syntax()
        ));
        assert!(std::ptr::eq(
            tree.document.source_text(),
            shared.document.source_text()
        ));

        // Nodes resolved through either view read identical canonical records.
        let (root, shared_root) = (tree.root_node(), shared.root_node());
        assert_eq!(root.byte_range(), shared_root.byte_range());
        assert_eq!(root.to_sexp(), shared_root.to_sexp());

        let leaf = root
            .child(0)
            .and_then(|left| left.child(0))
            .expect("leaf should exist");
        let shared_leaf = shared_root
            .child(0)
            .and_then(|left| left.child(0))
            .expect("leaf should exist through the cloned tree");
        assert_eq!(leaf.byte_range(), shared_leaf.byte_range());
        assert_eq!(leaf.range(), shared_leaf.range());
        // Parent chains agree across views: no per-tree drift.
        let chain = |node: Node<'_>| {
            node.parent()
                .and_then(|parent| parent.parent())
                .map(|grandparent| grandparent.byte_range())
        };
        assert_eq!(chain(leaf), chain(shared_leaf));
        assert_eq!(chain(leaf), Some(root.byte_range()));
    }

    #[test]
    fn test_multiline_tree_clone_shares_storage_and_preserves_points() {
        let source = "α\nbeta\nγ";
        let root = branch_node(
            1,
            0,
            source.len(),
            vec![
                parse_node(2, 0, 2),
                parse_node(2, 3, 7),
                parse_node(2, 8, 10),
            ],
        );
        let tree = compat_tree(root, source, 0);
        let shared = tree.clone();
        assert!(std::ptr::eq(
            tree.document.source_text(),
            shared.document.source_text()
        ));
        assert!(std::ptr::eq(
            tree.document.syntax(),
            shared.document.syntax()
        ));
        drop(tree);

        let last = shared.root_node().child(2).expect("last line exists");
        assert_eq!(last.byte_range(), 8..10);
        assert_eq!(last.start_position(), Point { row: 2, column: 0 });
        assert_eq!(last.end_position(), Point { row: 2, column: 2 });
    }

    #[test]
    fn node_parent_and_sibling_navigation_uses_direct_edge_records() {
        let tree = nested_compat_tree();
        let root = tree.root_node();
        assert!(root.parent().is_none());

        let left = root.child(0).expect("left child should exist");
        let right = root.child(1).expect("right child should exist");
        assert!(root.child(2).is_none());

        // Sibling navigation resolves through parent edge records.
        assert_eq!(
            left.next_sibling().map(|node| node.byte_range()),
            Some(right.byte_range())
        );
        assert_eq!(
            right.prev_sibling().map(|node| node.byte_range()),
            Some(left.byte_range())
        );
        assert!(left.prev_sibling().is_none());
        assert!(right.next_sibling().is_none());

        // Parent lookup is direct: the grandchild resolves to its recorded
        // parent without replaying a path from the root.
        let leaf = left.child(0).expect("leaf should exist");
        assert_eq!(
            leaf.parent().map(|node| node.byte_range()),
            Some(left.byte_range())
        );
        assert_eq!(
            leaf.parent()
                .and_then(|parent| parent.parent())
                .map(|node| node.byte_range()),
            Some(root.byte_range())
        );

        // Repeated navigation and point reads are stable: no rescan drift.
        let expected = Range {
            start_byte: 0,
            end_byte: 1,
            start_point: Point { row: 0, column: 0 },
            end_point: Point { row: 0, column: 1 },
        };
        for _ in 0..3 {
            assert_eq!(leaf.range(), expected);
            assert_eq!(
                leaf.parent().map(|node| node.byte_range()),
                Some(left.byte_range())
            );
            assert_eq!(leaf.start_position(), left.start_position());
            assert!(leaf.next_sibling().is_none());
        }
    }

    #[test]
    fn parse_ignores_old_tree_source() {
        let mut parser = Parser::new();
        parser.set_language(empty_parse_table_language()).unwrap();

        let old_tree = parser.parse("old", None).unwrap();
        let new_source = "incrementally updated";

        let reparsed = parser.parse(new_source, Some(&old_tree)).unwrap();
        assert_eq!(reparsed.document.source_bytes(), new_source.as_bytes());
        assert_ne!(
            reparsed.document.source_bytes(),
            old_tree.document.source_bytes()
        );
    }

    #[test]
    fn parse_returns_none_on_core_parse_error() {
        let mut parser = Parser::new();
        parser.set_language(accept_on_eof_language()).unwrap();

        let tree = parser.parse("any input", None);

        assert!(tree.is_none());
    }

    #[test]
    fn node_has_error_propagates_from_descendant_error_node() {
        let error_child = parse_node(0, 1, 1);
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 1,
            field_name: None,
            alias_symbol_id: None,
            children: vec![error_child],
        };
        let tree = compat_tree(root, "x", 0);

        assert_eq!(tree.error_count(), 0, "no ambient errors were supplied");
        assert!(
            tree.has_errors(),
            "the selected tree still contains a missing node"
        );
        let root = tree.root_node();
        let child = root.child(0).expect("root should expose error child");

        assert!(!root.is_error());
        assert!(root.has_error());
        assert!(!child.is_error());
        assert!(child.is_missing());
        assert!(child.has_error());
    }

    #[test]
    fn test_error_node_with_children_uses_document_flags() {
        let root = branch_node(0, 0, 1, vec![parse_node(4, 0, 1)]);
        let tree = compat_tree(root, "x", 1);
        let node = tree.root_node();
        assert!(node.is_error());
        assert!(node.has_error());
        assert!(!node.is_missing());
        assert!(!node.child(0).unwrap().is_error());
        assert_eq!(node.to_sexp(), "(ERROR (unknown))");
    }

    #[test]
    fn test_empty_ranges_find_right_child_and_eof_missing_in_bytes_and_points() {
        let root = branch_node(
            1,
            0,
            5,
            vec![
                parse_node(2, 0, 3),
                parse_node(3, 3, 5),
                parse_node(0, 5, 5),
            ],
        );
        let tree = compat_tree(root, "α\nβ", 1);
        let node = tree.root_node();
        for (byte, column, expected) in [(3, 0, 3), (5, 2, 0)] {
            let point = Point { row: 1, column };
            let by_byte = node.descendant_for_byte_range(byte, byte).unwrap();
            let by_point = node.descendant_for_point_range(point, point).unwrap();
            assert_eq!(by_byte.kind_id(), expected);
            assert_eq!(by_point.id(), by_byte.id());
        }
        assert_eq!(node.descendant_for_byte_range(0, 3).unwrap().kind_id(), 2);
    }

    #[test]
    fn node_is_missing_reports_only_zero_width_error_nodes() {
        let zero_width_error = parse_node(0, 1, 1);
        let spanning_error = parse_node(0, 2, 3);
        let zero_width_non_error = parse_node(2, 3, 3);
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 3,
            field_name: None,
            alias_symbol_id: None,
            children: vec![zero_width_error, spanning_error, zero_width_non_error],
        };
        let tree = compat_tree(root, "abc", 0);

        let root = tree.root_node();
        let missing = root.child(0).expect("missing child should exist");
        let error = root.child(1).expect("spanning error child should exist");
        let empty_regular = root
            .child(2)
            .expect("zero-width regular child should exist");

        assert!(!missing.is_error());
        assert!(missing.is_missing());
        assert!(error.is_error());
        assert!(!error.is_missing());
        assert!(!empty_regular.is_error());
        assert!(!empty_regular.is_missing());
    }

    #[test]
    fn node_to_sexp_renders_error_and_missing_nodes() {
        let missing_child = parse_node(0, 1, 1);
        let spanning_error_child = parse_node(0, 2, 3);
        let root = ParseNode {
            symbol: SymbolId(1),
            symbol_id: SymbolId(1),
            start_byte: 0,
            end_byte: 3,
            field_name: None,
            alias_symbol_id: None,
            children: vec![missing_child, spanning_error_child],
        };
        let tree = compat_tree(root, "abc", 0);

        assert_eq!(tree.root_node().to_sexp(), "(unknown (MISSING) (ERROR))");
    }
}
