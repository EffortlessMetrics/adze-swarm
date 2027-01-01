//! Documents whose tree comes from `adze-engine`.
//!
//! The engine numbers symbols and fields as Tree-sitter does. Everything that
//! leaves this module has the document's own numbers.

use super::{
    DocumentPoint, EdgeRange, EdgeRecord, FieldId, LanguageMetadata, NodeFlags, NodeId, NodeKind,
    NodeLinks, NodeRecord, ParseDiagnostic, ParseOutcome, PointRange, SyntaxTree,
};
use crate::__private::END_OF_INPUT;
use crate::diagnostic_format::{diagnostic_symbol_name, unexpected_token_message};
use crate::errors::{ParseError, ParseErrorReason};
use adze_engine::abi::{SYM_ERROR, TSPoint, TSSymbol};
use adze_engine::language::Lang;
use adze_engine::view::{self, Found, Node, Shape, Tree};
use adze_ir::SymbolId;
use std::collections::HashMap;
use std::num::NonZeroUsize;

/// The public number of Tree-sitter's `ERROR`, which is the same there.
pub(crate) const ERROR_ID: SymbolId = SymbolId(SYM_ERROR);

/// What a document tells about the symbols of an engine language.
pub(crate) struct EngineSymbols {
    /// By the engine's number, with the aliases last.
    symbols: Vec<SymbolFacts>,
    /// By the engine's number, from 1 on.
    fields: Vec<Option<FieldId>>,
    /// Kinds that Adze's own tables do not have, in the order of their numbers.
    pub(super) added: Vec<NodeKind>,
}

#[derive(Clone, Copy)]
struct SymbolFacts {
    id: SymbolId,
    named: bool,
    visible: bool,
    terminal: bool,
    supertype: bool,
}

const ERROR_FACTS: SymbolFacts = SymbolFacts {
    id: ERROR_ID,
    named: true,
    visible: true,
    terminal: false,
    supertype: false,
};

impl EngineSymbols {
    /// Find the kind of each symbol by its name. `kinds` are in the order of
    /// their numbers.
    pub(crate) fn new(language: Lang, kinds: &[NodeKind], fields: &[String]) -> Self {
        let mut by_name: HashMap<&str, Vec<&NodeKind>> = HashMap::new();
        for kind in kinds {
            by_name.entry(kind.name()).or_default().push(kind);
        }
        let mut next = kinds
            .last()
            .map_or(0, |kind| u32::from(kind.symbol_id.0) + 1);
        let mut added = Vec::new();
        let (own, tokens) = (language.symbol_count(), language.token_count());
        let symbols = (0..own + language.alias_count())
            .map(|number| {
                let symbol = number as TSSymbol;
                let name = view::name_of(language, symbol);
                let metadata = language.metadata(symbol);
                let (is_alias, is_token) = (number >= own, number < tokens);
                let fit = |kind: &&&NodeKind| {
                    let as_named = kind.is_named() == metadata.named;
                    let as_token = is_alias || kind.is_terminal() == is_token;
                    (as_token, as_named, std::cmp::Reverse(kind.symbol_id.0))
                };
                let known = by_name
                    .get(name)
                    .and_then(|kinds| kinds.iter().max_by_key(fit));
                let kind = known.map_or_else(
                    || {
                        let kind = NodeKind {
                            symbol_id: SymbolId(next as u16),
                            name: name.to_owned(),
                            is_visible: metadata.visible,
                            is_named: metadata.visible && metadata.named,
                            is_supertype: metadata.supertype,
                            is_terminal: is_token,
                            is_extra: false,
                        };
                        next += 1;
                        added.push(kind.clone());
                        kind
                    },
                    |kind| (**kind).clone(),
                );
                SymbolFacts {
                    id: kind.symbol_id,
                    named: kind.is_named,
                    visible: kind.is_visible,
                    terminal: kind.is_terminal,
                    supertype: kind.is_supertype,
                }
            })
            .collect();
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
            symbols,
            fields,
            added,
        }
    }

    /// What callers see of a node.
    fn shown(&self, node: Node<'_>) -> SymbolFacts {
        if node.alias() == 0 {
            return self.facts(node.symbol());
        }
        let facts = self.facts(node.alias());
        // An alias shows a node even under the name of a hidden rule.
        SymbolFacts {
            named: facts.named || !facts.visible,
            visible: true,
            ..facts
        }
    }

    fn facts(&self, symbol: TSSymbol) -> SymbolFacts {
        (self.symbols.get(usize::from(symbol)).copied()).unwrap_or(ERROR_FACTS)
    }
}

/// An engine tree with the numbers of its document.
#[derive(Clone)]
pub(crate) struct EngineTree {
    pub(super) tree: std::sync::Arc<Tree>,
    pub(super) symbols: &'static EngineSymbols,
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
    pub(crate) fn new(tree: Tree, symbols: &'static EngineSymbols) -> Self {
        Self {
            tree: std::sync::Arc::new(tree),
            symbols,
        }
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
        let shown = self.symbols.shown(node);
        NodeRecord {
            visible_id: shown.id,
            grammar_id: self.symbols.facts(node.symbol()).id,
            byte_range: node.start_byte()..node.end_byte(),
            point_range: PointRange {
                start: point(node.start_point()),
                end: point(node.end_point()),
            },
            edge_range: edges,
            alias_symbol_id: (node.alias() != 0).then_some(shown.id),
            flags: NodeFlags {
                named: shown.named,
                visible: shown.visible,
                extra: node.is_extra(),
                terminal: shown.terminal,
                supertype: shown.supertype,
                error: node.is_error(),
                missing: node.is_missing(),
                has_error: node.has_error(),
            },
        }
    }

    pub(super) fn field(&self, node: Node<'_>) -> Option<FieldId> {
        self.symbols
            .fields
            .get(usize::from(node.field()))
            .copied()?
    }

    /// The tree as tables.
    pub(super) fn flat(&self, shape: Shape) -> SyntaxTree {
        let mut nodes: Vec<NodeRecord> = Vec::new();
        let mut edges: Vec<EdgeRecord> = Vec::new();
        let mut links: Vec<NodeLinks> = Vec::new();
        let mut pending = vec![(self.tree.root(), None::<NonZeroUsize>)];
        while let Some((node, incoming)) = pending.pop() {
            let id = NodeId::new(nodes.len());
            if let Some(edge) = incoming.and_then(|index| edges.get_mut(index.get() - 1)) {
                edge.child_id = id;
            }
            links.push(NodeLinks {
                incoming,
                subtree_end: nodes.len() + 1,
            });
            let (first, base) = (edges.len(), pending.len());
            for (child_index, child) in node.children(shape).enumerate() {
                edges.push(EdgeRecord {
                    parent_id: id,
                    child_id: NodeId::new(0),
                    child_index,
                    field_id: self.field(child),
                    unresolved_field_name: None,
                });
                pending.push((child, NonZeroUsize::new(edges.len())));
            }
            pending[base..].reverse();
            nodes.push(self.record(node, EdgeRange::new(first, edges.len() - first)));
        }
        for edge in edges.iter().rev() {
            let (parent, child) = (edge.parent_id.as_usize(), edge.child_id.as_usize());
            links[parent].subtree_end = links[parent].subtree_end.max(links[child].subtree_end);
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
        tree
    }

    /// The mistakes in the text, without the nodes related to them.
    pub(super) fn diagnostics(
        &self,
        source: &str,
        language: &LanguageMetadata,
    ) -> Vec<ParseDiagnostic> {
        let positions = super::SourceLineIndex::new(source);
        let name = |symbol: &TSSymbol| {
            if *symbol == 0 {
                return END_OF_INPUT.to_owned();
            }
            let name = language.symbol_name(self.symbols.facts(*symbol).id);
            diagnostic_symbol_name(name.unwrap_or_default().to_owned())
        };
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
                        _ => start + source[start..].chars().next().map_or(0, char::len_utf8),
                    };
                    let text = Some(&source[start..end]).filter(|text| !text.is_empty());
                    let name = || match found {
                        Found::Token(symbol) => name(&symbol),
                        _ => String::new(),
                    };
                    (end, text.map_or_else(name, str::to_owned))
                }
            };
            let reason = if mistake.found == Found::End {
                ParseErrorReason::UnexpectedEof
            } else {
                let message = unexpected_token_message(found.clone(), expected.clone());
                ParseErrorReason::UnexpectedToken(message)
            };
            let error = ParseError {
                reason,
                start,
                end,
                expected,
            };
            ParseDiagnostic {
                start_byte: start,
                end_byte: end,
                point_range: positions.point_range(start..end),
                found: Some(found),
                message: error.to_string(),
                expected: error.expected,
                related_nodes: Vec::new(),
            }
        };
        self.tree.mistakes().into_iter().map(describe).collect()
    }
}
