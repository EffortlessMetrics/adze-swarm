//! Documents whose tree comes from `adze-engine`.
//!
//! The engine numbers symbols and fields as Tree-sitter does. Everything that
//! leaves this module has the document's own numbers.

use super::field_projection::Projection;
use super::lazy::Syntax;
use super::place::Ids;
use super::source_text::Source;
use super::{
    AdzeDocument, DocumentPoint, DocumentRuntime, DocumentSnapshot, EdgeRange, EdgeRecord, FieldId,
    LanguageMetadata, NodeFlags, NodeId, NodeKind, NodeLinks, NodeRecord, NodeRef, ParseDiagnostic,
    ParseMetadata, ParseOutcome, PointRange, Short, SyntaxTree,
};
use crate::__private::END_OF_INPUT;
use crate::diagnostic_format::{diagnostic_symbol_name, unexpected_token_message};
use crate::errors::ParseErrorReason;
use crate::parse_stop::{is_limited, requested};
use adze_engine::abi::{SYM_ERROR, TSInputEdit, TSPoint, TSSymbol};
use adze_engine::generated::Generated;
use adze_engine::view::{self, Found, Node, Shape, Stop, Tree};
use adze_ir::SymbolId;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// The public number of Tree-sitter's `ERROR`, which is the same there.
pub(crate) const ERROR_ID: SymbolId = SymbolId(SYM_ERROR);

/// What a generated parser says about its engine. Generated code makes this.
pub struct EngineLink {
    /// The language with Tree-sitter's tables.
    pub language: Generated,
    /// The symbols that Adze's tables name in another way: the engine's number,
    /// the name there, and whether a visible node of this name is named.
    pub names: &'static [(u16, &'static str, bool)],
}

/// What a document tells about the symbols of an engine language.
pub(crate) struct EngineSymbols {
    link: &'static EngineLink,
    /// By the engine's number, with the aliases last.
    symbols: Vec<SymbolFacts>,
    /// By the engine's number, from 1 on.
    fields: Vec<Option<FieldId>>,
    /// Kinds that Adze's own tables do not have, in the order of their numbers.
    pub(super) added: Vec<NodeKind>,
    #[cfg(feature = "query")]
    queries: crate::query::engine_search::Plans,
}

#[derive(Clone, Copy)]
struct SymbolFacts {
    /// The symbol in the grammar.
    id: SymbolId,
    /// The name that callers see. It is another one if the grammar gives the
    /// symbol the same alias everywhere.
    shown: SymbolId,
    /// Where the language has the kind of that name.
    place: usize,
    /// Whether that name is an alias.
    aliased: bool,
    named: bool,
    visible: bool,
    terminal: bool,
    supertype: bool,
}

const ERROR_FACTS: SymbolFacts = SymbolFacts {
    id: ERROR_ID,
    shown: ERROR_ID,
    place: usize::MAX,
    aliased: false,
    named: true,
    visible: true,
    terminal: false,
    supertype: false,
};

/// Finds the kinds of a document by their names.
struct Kinds<'a> {
    by_name: HashMap<&'a str, Vec<&'a NodeKind>>,
    next: u32,
    added: Vec<NodeKind>,
}

impl Kinds<'_> {
    /// The kind for one symbol or alias. There is a new one if none fits.
    fn find(&mut self, wanted: NodeKind, is_alias: bool) -> NodeKind {
        let looks_same = |kind: &NodeKind| {
            (kind.is_visible, kind.is_named) == (wanted.is_visible, wanted.is_named)
        };
        let known = self.by_name.get(wanted.name()).and_then(|kinds| {
            (kinds.iter().copied())
                // An alias can have the name of a hidden rule.
                .filter(|kind| !is_alias || !kind.is_visible || looks_same(kind))
                .max_by_key(|kind| {
                    let as_token = is_alias || kind.is_terminal == wanted.is_terminal;
                    (looks_same(kind), as_token, Reverse(kind.symbol_id.0))
                })
        });
        let known = known.or_else(|| {
            (self.added.iter()).find(|kind| kind.name == wanted.name && looks_same(kind))
        });
        if let Some(kind) = known {
            return kind.clone();
        }
        let kind = NodeKind {
            symbol_id: SymbolId(self.next as u16),
            ..wanted
        };
        self.next += 1;
        self.added.push(kind.clone());
        kind
    }
}

impl EngineSymbols {
    /// Find the kind of each symbol by its name. `kinds` are in the order of
    /// their numbers.
    pub(crate) fn new(link: &'static EngineLink, kinds: &[NodeKind], fields: &[String]) -> Self {
        let language = link.language.lang();
        let mut by_name: HashMap<&str, Vec<&NodeKind>> = HashMap::new();
        for kind in kinds {
            by_name.entry(kind.name()).or_default().push(kind);
        }
        let places: HashMap<SymbolId, usize> = (kinds.iter().enumerate())
            .map(|(index, kind)| (kind.symbol_id, index))
            .collect();
        let own_kinds = kinds.len();
        let mut kinds = Kinds {
            by_name,
            next: (kinds.last()).map_or(0, |kind| u32::from(kind.symbol_id.0) + 1),
            added: Vec::new(),
        };
        let (own, tokens) = (language.symbol_count(), language.token_count());
        let mut names = link.names.iter().peekable();
        let symbols = (0..own + language.alias_count())
            .map(|number| {
                let symbol = number as TSSymbol;
                let metadata = language.metadata(symbol);
                let kind = |name: &str, visible, named| NodeKind {
                    symbol_id: SymbolId(0),
                    name: name.to_owned(),
                    is_visible: visible,
                    is_named: visible && named,
                    is_supertype: metadata.supertype,
                    is_terminal: number < tokens,
                    is_extra: false,
                };
                let shown = kind(
                    view::name_of(language, symbol),
                    metadata.visible,
                    metadata.named,
                );
                let rule = (names.next_if(|entry| entry.0 == symbol)).map(|&(_, name, named)| {
                    let visible = metadata.visible && !name.starts_with('_');
                    kinds.find(kind(name, visible, named), false)
                });
                let is_alias = number >= own || rule.is_some() && metadata.visible;
                let shown = match &rule {
                    Some(rule) if !is_alias => rule.clone(),
                    _ => kinds.find(shown, is_alias),
                };
                let rule = rule.unwrap_or_else(|| shown.clone());
                let place = places.get(&shown.symbol_id).copied().or_else(|| {
                    let added = kinds.added.iter();
                    let index = { added }.position(|kind| kind.symbol_id == shown.symbol_id)?;
                    Some(own_kinds + index)
                });
                SymbolFacts {
                    id: rule.symbol_id,
                    shown: shown.symbol_id,
                    place: place.unwrap_or(usize::MAX),
                    aliased: is_alias,
                    named: metadata.visible && metadata.named,
                    visible: metadata.visible,
                    terminal: rule.is_terminal,
                    supertype: rule.is_supertype,
                }
            })
            .collect();
        let mut added = kinds.added;
        added.push(NodeKind {
            symbol_id: ERROR_ID,
            name: "ERROR".to_owned(),
            is_visible: true,
            is_named: true,
            is_supertype: false,
            is_terminal: false,
            is_extra: false,
        });
        let fields = (0..=language.field_count())
            .map(|number| {
                let name = view::name_of_field(language, number as u16);
                let index = fields.iter().position(|field| field == name)?;
                u16::try_from(index + 1).ok().and_then(FieldId::new)
            })
            .collect();
        Self {
            link,
            symbols,
            fields,
            added,
            #[cfg(feature = "query")]
            queries: Default::default(),
        }
    }

    /// What callers see of a node.
    #[inline]
    fn shown(&self, node: Node<'_>) -> SymbolFacts {
        self.facts(match node.alias() {
            0 => node.symbol(),
            alias => alias,
        })
    }

    #[inline]
    fn facts(&self, symbol: TSSymbol) -> SymbolFacts {
        (self.symbols.get(usize::from(symbol)).copied()).unwrap_or(ERROR_FACTS)
    }
}

impl AdzeDocument {
    /// The engine's tree and what the language remembers of queries.
    #[cfg(feature = "query")]
    pub(crate) fn engine_search(&self) -> Option<(&Tree, &crate::query::engine_search::Plans)> {
        let engine = self.engine()?;
        Some((&engine.tree, &engine.symbols.queries))
    }

    /// The children of a node as Tree-sitter shows them, if the engine made this
    /// document.
    #[cfg(feature = "query")]
    pub(crate) fn engine_children(&self, node: NodeId) -> Option<Vec<NodeId>> {
        let tree = &self.engine()?.tree;
        let node = tree.node_at(Shape::Rules, node.as_usize())?;
        let mut numbers = tree.numbers(Shape::Rules);
        // The shape still has the tokens without a name that C leaves out.
        (node
            .children(Shape::Visible)
            .filter(|child| child.is_visible()))
        .map(|child| numbers.of(child).map(NodeId::new))
        .collect()
    }

    /// Whether queries pass over the nodes of each symbol of the engine.
    #[cfg(feature = "query")]
    pub(crate) fn engine_extras(&self) -> Vec<bool> {
        let symbols = self.engine().map(|engine| engine.symbols.symbols.iter());
        (symbols.into_iter().flatten())
            .map(|facts| (self.language().symbol(facts.shown)).is_some_and(NodeKind::is_extra))
            .collect()
    }

    /// A document for a tree of `adze-engine`.
    pub(crate) fn from_engine(
        source: Source,
        tree: EngineTree,
        runtime: DocumentRuntime<'_>,
    ) -> Self {
        let build = || {
            let mut language = Self::language_metadata(&runtime);
            language.symbols.extend(tree.symbols.added.iter().cloned());
            language
        };
        let language = match runtime.shared_metadata {
            Some(shared) => shared.get_or_build(runtime.language_name, runtime.field_schema, build),
            None => Arc::new(build()),
        };
        let metadata = ParseMetadata::new(tree.mistake_count());
        let document = Self {
            snapshot: Arc::new(DocumentSnapshot::of_engine(source, tree, language)),
            metadata,
            pure_language: runtime.pure_language,
            parser: None,
        };
        document.find_mistakes_in_time();
        document
    }

    /// A caller who limits the time of a parse does not expect that the first
    /// look at the diagnostics takes long. So find them as a part of the parse.
    fn find_mistakes_in_time(&self) {
        if is_limited()
            && self.metadata.error_count > 0
            && let Some(engine) = self.engine()
            && let Some(list) = engine.diagnostics(self, requested)
        {
            self.snapshot.diagnostics.get_or_init(|| list.into());
        }
    }

    /// Build the tables that typed values are read from.
    pub(crate) fn prepare_tables(&self) {
        self.snapshot.syntax.prepare();
    }

    /// The document for the text after `edits`, if this one has an engine tree.
    /// The edits come from the end of the text to its start. `source` is the
    /// same as `text`.
    pub(super) fn reparse_engine(
        &self,
        text: &str,
        source: Source,
        edits: &[TSInputEdit],
    ) -> Option<Self> {
        let old = self.engine()?;
        let edited = old.tree.edited(edits);
        let tree = EngineTree::parse(text.as_bytes(), old.symbols, Some(&edited))?;
        let mut metadata = ParseMetadata::new(tree.mistake_count());
        metadata.incremental_requested = true;
        metadata.incremental_used = true;
        let snapshot = &self.snapshot;
        let document = Self {
            snapshot: Arc::new(DocumentSnapshot::of_engine(
                source,
                tree,
                snapshot.language.clone(),
            )),
            metadata,
            pure_language: self.pure_language,
            parser: self.parser,
        };
        document.find_mistakes_in_time();
        #[cfg(feature = "glr")]
        if let Some(later) = &snapshot.later_ambiguities {
            return Some(document.with_later_ambiguities(later.search));
        }
        Some(document)
    }
}

impl DocumentSnapshot {
    pub(super) fn of_engine(
        source: Source,
        tree: EngineTree,
        language: Arc<LanguageMetadata>,
    ) -> Self {
        Self {
            source,
            projection: Projection::default(),
            #[cfg(feature = "ts-compat")]
            shown: OnceLock::new(),
            syntax: Syntax::engine(tree),
            language,
            diagnostics: OnceLock::new(),
            #[cfg(feature = "glr")]
            streaming_rejection: None,
            ambiguities: Vec::new(),
            #[cfg(feature = "glr")]
            keeps_hidden: false,
            #[cfg(feature = "glr")]
            later_ambiguities: None,
        }
    }
}

/// An engine tree with the numbers of its document.
#[derive(Clone)]
pub(crate) struct EngineTree {
    pub(super) tree: Arc<Tree>,
    pub(super) symbols: &'static EngineSymbols,
    /// Whether the text of the document is what the engine read. It is not if
    /// that was no valid UTF-8.
    pub(crate) is_of_text: bool,
}

impl std::fmt::Debug for EngineTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EngineTree")
    }
}

fn point(point: TSPoint) -> DocumentPoint {
    DocumentPoint {
        row: point.row,
        column: point.column,
    }
}

impl EngineTree {
    /// Parse a text that fits the engine's numbers, unless the parse on this
    /// thread has to stop. `old` is the tree of an earlier text with its edits.
    pub(crate) fn parse(
        text: &[u8],
        symbols: &'static EngineSymbols,
        old: Option<&Tree>,
    ) -> Option<Self> {
        let stop = is_limited().then_some(requested as Stop);
        let tree = view::parse_generated(symbols.link.language, text, old, stop)?;
        // The engine does not ask about a short text.
        if requested() {
            return None;
        }
        Some(Self {
            tree: Arc::new(tree),
            symbols,
            is_of_text: true,
        })
    }

    pub(super) fn mistake_count(&self) -> usize {
        if self.tree.root().has_error() {
            self.tree.mistake_count()
        } else {
            0
        }
    }

    /// See [`super::AdzeDocument::outcome`].
    pub(super) fn outcome(&self) -> ParseOutcome {
        let root = self.tree.root();
        if !root.has_error() {
            return ParseOutcome::Complete;
        }
        let mut cursor = root.walk(Shape::Rules);
        let mut inside = cursor.goto_first_child();
        while inside {
            let node = cursor.node();
            let names = self.symbols.shown(node);
            if names.named && !node.is_error() && !node.is_missing() {
                return ParseOutcome::Recovered;
            }
            inside = cursor.goto_next();
        }
        ParseOutcome::Failed
    }

    /// What a record of the node says, apart from its edges.
    pub(super) fn record(&self, node: Node<'_>, edges: EdgeRange) -> NodeRecord {
        let ids = self.ids(node);
        NodeRecord {
            visible_id: ids.visible,
            grammar_id: ids.grammar,
            byte_range: node.start_byte()..node.end_byte(),
            point_range: Self::points(node),
            edge_range: edges,
            alias_symbol_id: ids.alias,
            flags: self.flags(node),
        }
    }

    /// The kind that callers see, if it is where the symbol says.
    #[inline]
    pub(super) fn kind<'l>(
        &self,
        node: Node<'_>,
        language: &'l LanguageMetadata,
    ) -> Option<&'l NodeKind> {
        let shown = self.symbols.shown(node);
        (language.symbols.get(shown.place)).filter(|kind| kind.symbol_id == shown.shown)
    }

    #[inline]
    pub(super) fn ids(&self, node: Node<'_>) -> Ids {
        let own = self.symbols.facts(node.symbol());
        let shown = self.symbols.shown(node);
        let aliased = node.alias() != 0 || shown.aliased;
        Ids {
            visible: shown.shown,
            grammar: own.id,
            alias: aliased.then_some(shown.shown),
        }
    }

    #[inline]
    pub(super) fn flags(&self, node: Node<'_>) -> NodeFlags {
        let shown = self.symbols.shown(node);
        NodeFlags {
            named: shown.named,
            visible: shown.visible,
            extra: node.is_extra(),
            terminal: shown.terminal,
            supertype: shown.supertype,
            error: node.is_error(),
            missing: node.is_missing(),
            has_error: node.has_error(),
        }
    }

    /// Whether the tree leaves out a node of this rule around the node with this
    /// number, which is all that the rule holds there.
    #[cfg(feature = "query")]
    pub(super) fn is_alone_in(&self, node: NodeId, rule: SymbolId) -> bool {
        let around = self.tree.rules_around_one();
        let first = around.partition_point(|(number, _)| *number < node.as_usize());
        (around.iter().skip(first))
            .take_while(|(number, _)| *number == node.as_usize())
            .any(|(_, symbol)| self.symbols.facts(*symbol).id == rule)
    }

    pub(super) fn points(node: Node<'_>) -> PointRange {
        PointRange {
            start: point(node.start_point()),
            end: point(node.end_point()),
        }
    }

    pub(super) fn field(&self, node: Node<'_>) -> Option<FieldId> {
        self.symbols
            .fields
            .get(usize::from(node.field()))
            .copied()?
    }

    /// The tree as tables. `None` if `stop` says so on the way.
    pub(super) fn flat(&self, shape: Shape, stop: Stop) -> Option<SyntaxTree> {
        let mut nodes: Vec<NodeRecord> = Vec::new();
        let mut edges: Vec<EdgeRecord> = Vec::new();
        let mut links: Vec<NodeLinks> = Vec::new();
        let mut pending = vec![(self.tree.root(), 0_usize)];
        while let Some((node, incoming)) = pending.pop() {
            if stop() {
                return None;
            }
            let id = Short::new(nodes.len());
            if let Some(edge) = (incoming.checked_sub(1)).and_then(|index| edges.get_mut(index)) {
                edge.child_id = id;
            }
            links.push(NodeLinks {
                incoming: Short::new(incoming),
                subtree_end: Short::new(nodes.len() + 1),
            });
            let (first, base) = (edges.len(), pending.len());
            for (child_index, child) in node.children(shape).enumerate() {
                edges.push(EdgeRecord {
                    parent_id: id,
                    child_id: Short::new(0),
                    child_index: Short::new(child_index),
                    field_id: self.field(child),
                    unresolved_field_name: None,
                });
                pending.push((child, edges.len()));
            }
            if let Some(children) = pending.get_mut(base..) {
                children.reverse();
            }
            nodes.push(self.record(node, EdgeRange::new(first, edges.len() - first)));
        }
        for edge in edges.iter().rev() {
            let (parent, child) = (edge.parent_id.get(), edge.child_id.get());
            let Some(end) = links.get(child).map(|link| link.subtree_end) else {
                continue;
            };
            if let Some(parent) = links.get_mut(parent) {
                parent.subtree_end = Short::new(parent.subtree_end.get().max(end.get()));
            }
        }
        nodes.shrink_to_fit();
        edges.shrink_to_fit();
        links.shrink_to_fit();
        let tree = SyntaxTree {
            root_id: NodeId::new(0),
            nodes,
            edges,
            links,
            vectors: Default::default(),
        };
        debug_assert_eq!(tree.validate(), Ok(()));
        Some(tree)
    }

    /// The mistakes in the text of the document that has this tree. `None` if
    /// `stop` says so on the way.
    pub(super) fn diagnostics(
        &self,
        document: &AdzeDocument,
        stop: Stop,
    ) -> Option<Vec<ParseDiagnostic>> {
        let (source, language) = (document.source_text(), document.language());
        let positions = super::SourceLineIndex::new(source);
        let name = |symbol: &TSSymbol| {
            if *symbol == 0 {
                return END_OF_INPUT.to_owned();
            }
            let name = language.symbol_name(self.symbols.facts(*symbol).id);
            diagnostic_symbol_name(name.unwrap_or_default().to_owned())
        };
        let text = |start: usize, end: usize| source.get(start..end).unwrap_or_default();
        let describe = |mistake: view::Mistake<'_>| {
            let start = source.floor_char_boundary(mistake.start);
            let mut expected: Vec<_> = mistake.expected.iter().map(name).collect();
            expected.sort();
            expected.dedup();
            let (end, found) = match mistake.found {
                Found::End => (start, END_OF_INPUT.to_owned()),
                found => {
                    let end = match found {
                        Found::Token(_) => source.ceil_char_boundary(mistake.end),
                        _ => {
                            start
                                + text(start, source.len())
                                    .chars()
                                    .next()
                                    .map_or(0, char::len_utf8)
                        }
                    };
                    let text = Some(text(start, end)).filter(|text| !text.is_empty());
                    let name = || match found {
                        Found::Token(symbol) => name(&symbol),
                        _ => String::new(),
                    };
                    (end, text.map_or_else(name, str::to_owned))
                }
            };
            // Programs read this form, which the other parsers write as well.
            // The displayed diagnostic is a sentence.
            let message = if !expected.is_empty() {
                unexpected_token_message(found.clone(), expected.clone())
            } else if mistake.found == Found::End {
                ParseErrorReason::UnexpectedEof.to_string()
            } else {
                format!("unexpected token {found:?}")
            };
            ParseDiagnostic {
                start_byte: start,
                end_byte: end,
                point_range: positions.point_range(start..end),
                found: Some(found),
                message,
                expected,
                related_nodes: vec![document.view().id(NodeRef::Engine(mistake.node))],
            }
        };
        let mistakes = self.tree.mistakes(stop).into_iter();
        let all = mistakes.map(|mistake| (!stop()).then(|| describe(mistake)));
        all.collect::<Option<Vec<_>>>().filter(|_| !stop())
    }
}
