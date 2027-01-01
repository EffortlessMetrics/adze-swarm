//! Handles on nodes, for trees in tables and for those of the engine.
//!
//! Navigation in an engine tree reads that tree. Its tables are only built for
//! callers that ask for a [`NodeId`] or a record.

use super::{
    AdzeDocument, EdgeRecord, EngineTree, FieldId, NodeFlags, NodeId, NodeKind, NodeRecord,
    PointRange, SyntaxTree,
};
#[cfg(feature = "ts-compat")]
use adze_engine::view::Cursor;
use adze_engine::view::{Children, Node, Shape};
use adze_ir::SymbolId;
use std::ops::Range;

/// A node of the selected tree.
#[derive(Clone, Copy, Debug)]
pub(crate) enum NodeRef<'doc> {
    /// A row of the tables.
    Row(NodeId),
    Engine(Node<'doc>),
}

/// The numbers of a node, as its record has them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ids {
    pub(crate) visible: SymbolId,
    pub(crate) grammar: SymbolId,
    pub(crate) alias: Option<SymbolId>,
}

impl Ids {
    pub(crate) fn of(record: &NodeRecord) -> Self {
        Self {
            visible: record.visible_id,
            grammar: record.grammar_id,
            alias: record.alias_symbol_id,
        }
    }
}

/// A node with its place in its parent.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EdgeRef<'doc> {
    Row(&'doc EdgeRecord),
    Engine {
        parent: Node<'doc>,
        child: Node<'doc>,
        index: usize,
    },
}

impl<'doc> EdgeRef<'doc> {
    pub(crate) fn child(self) -> NodeRef<'doc> {
        match self {
            Self::Row(edge) => NodeRef::Row(edge.child_id()),
            Self::Engine { child, .. } => NodeRef::Engine(child),
        }
    }

    pub(crate) fn parent(self) -> NodeRef<'doc> {
        match self {
            Self::Row(edge) => NodeRef::Row(edge.parent_id()),
            Self::Engine { parent, .. } => NodeRef::Engine(parent),
        }
    }

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Row(edge) => edge.child_index(),
            Self::Engine { index, .. } => index,
        }
    }
}

/// The number of a field and its name. A name can also come without a number.
pub(crate) type Field<'doc> = (Option<FieldId>, Option<&'doc str>);

/// The edges to the children of one node.
pub(crate) enum Edges<'doc> {
    Row(std::slice::Iter<'doc, EdgeRecord>),
    Engine {
        parent: Node<'doc>,
        children: std::iter::Enumerate<Children<'doc>>,
    },
}

impl<'doc> Iterator for Edges<'doc> {
    type Item = EdgeRef<'doc>;

    fn next(&mut self) -> Option<EdgeRef<'doc>> {
        match self {
            Self::Row(edges) => edges.next().map(EdgeRef::Row),
            Self::Engine { parent, children } => {
                children.next().map(|(index, child)| EdgeRef::Engine {
                    parent: *parent,
                    child,
                    index,
                })
            }
        }
    }
}

/// The selected tree of a document, with or without the rules that the grammar
/// hides.
#[derive(Clone, Copy)]
pub(crate) struct TreeView<'doc> {
    document: &'doc AdzeDocument,
    shape: Shape,
}

impl AdzeDocument {
    pub(crate) fn view(&self) -> TreeView<'_> {
        TreeView {
            document: self,
            shape: Shape::Rules,
        }
    }

    /// The tree that [`Self::shown_syntax`] has in tables.
    #[cfg(feature = "ts-compat")]
    pub(crate) fn shown_view(&self) -> TreeView<'_> {
        TreeView {
            document: self,
            shape: Shape::Visible,
        }
    }
}

impl<'doc> TreeView<'doc> {
    /// The tree in tables. This builds them if necessary.
    pub(crate) fn table(self) -> &'doc SyntaxTree {
        #[cfg(feature = "ts-compat")]
        if self.shape == Shape::Visible {
            return self.document.shown_syntax();
        }
        self.document.syntax()
    }

    pub(crate) fn root(self) -> NodeRef<'doc> {
        match self.document.engine() {
            Some(engine) => NodeRef::Engine(engine.tree.root()),
            None => NodeRef::Row(self.document.syntax().root_id()),
        }
    }

    /// The number of a node.
    pub(crate) fn id(self, place: NodeRef<'doc>) -> NodeId {
        let node = match place {
            NodeRef::Row(id) => return id,
            NodeRef::Engine(node) => node,
        };
        if node == node.tree().root() {
            return NodeId::new(0);
        }
        // On the way up, note where each node starts and how many siblings in
        // front of it start there too. Then the tables lead down again.
        let mut way = Vec::new();
        let mut cursor = node.path(self.shape);
        while !cursor.is_at_start() {
            let start = cursor.node().start_byte();
            let mut before = cursor.clone();
            let mut equal = 0;
            while before.goto_prev_sibling() && before.node().start_byte() == start {
                equal += 1;
            }
            way.push((start, equal));
            if !cursor.goto_parent() {
                break;
            }
        }
        let table = self.table();
        let mut id = table.root_id();
        for (start, equal) in way.into_iter().rev() {
            let edges = table.child_edges(id);
            let first = edges.partition_point(|edge| {
                (table.node_record(edge.child_id()))
                    .is_some_and(|child| child.byte_range.start < start)
            });
            match edges.get(first + equal) {
                Some(edge) => id = edge.child_id(),
                None => break,
            }
        }
        id
    }

    pub(crate) fn ids(self, place: NodeRef<'doc>) -> Option<Ids> {
        match (place, self.document.engine()) {
            (NodeRef::Engine(node), Some(engine)) => Some(engine.ids(node)),
            (place, _) => self.table().node_record(self.id(place)).map(Ids::of),
        }
    }

    /// The name and the facts that callers see.
    pub(crate) fn kind(self, place: NodeRef<'doc>) -> Option<&'doc NodeKind> {
        let ids = self.ids(place)?;
        (self.document.language()).display_kind(ids.grammar, ids.alias)
    }

    pub(crate) fn byte_range(self, place: NodeRef<'doc>) -> Range<usize> {
        match place {
            NodeRef::Engine(node) => node.start_byte()..node.end_byte(),
            NodeRef::Row(id) => {
                (self.table().node_record(id)).map_or(0..0, |record| record.byte_range.clone())
            }
        }
    }

    pub(crate) fn point_range(self, place: NodeRef<'doc>) -> PointRange {
        match place {
            NodeRef::Engine(node) => EngineTree::points(node),
            NodeRef::Row(id) => {
                (self.table().node_record(id)).map_or_else(Default::default, |it| it.point_range)
            }
        }
    }

    pub(crate) fn flags(self, place: NodeRef<'doc>) -> NodeFlags {
        match (place, self.document.engine()) {
            (NodeRef::Engine(node), Some(engine)) => engine.flags(node),
            (place, _) => {
                let record = self.table().node_record(self.id(place));
                record.map_or_else(NodeFlags::default, NodeRecord::flags)
            }
        }
    }

    /// The field that the parent gives a node, and its name.
    pub(crate) fn field(self, place: NodeRef<'doc>) -> Field<'doc> {
        match place {
            NodeRef::Engine(node) => self.engine_field(node),
            NodeRef::Row(id) => {
                (self.table().parent_edge_record(id)).map_or((None, None), |edge| self.label(edge))
            }
        }
    }

    pub(crate) fn edge_field(self, edge: EdgeRef<'doc>) -> Field<'doc> {
        match edge {
            EdgeRef::Engine { child, .. } => self.engine_field(child),
            EdgeRef::Row(edge) => self.label(edge),
        }
    }

    fn engine_field(self, node: Node<'doc>) -> Field<'doc> {
        let id = (self.document.engine()).and_then(|engine| engine.field(node));
        (id, self.field_name(id))
    }

    fn label(self, edge: &'doc EdgeRecord) -> Field<'doc> {
        let own = edge.unresolved_field_name.as_deref();
        let id = edge.field_id();
        (id, own.or_else(|| self.field_name(id)))
    }

    fn field_name(self, id: Option<FieldId>) -> Option<&'doc str> {
        self.document.language().field_name_for_id(id?.get())
    }

    pub(crate) fn child_count(self, place: NodeRef<'doc>) -> usize {
        match place {
            NodeRef::Engine(node) => node.child_count(self.shape),
            NodeRef::Row(id) => self.table().child_edges(id).len(),
        }
    }

    pub(crate) fn edge(self, place: NodeRef<'doc>, index: usize) -> Option<EdgeRef<'doc>> {
        match place {
            NodeRef::Engine(parent) => {
                let child = parent.child(self.shape, index)?;
                Some(EdgeRef::Engine {
                    parent,
                    child,
                    index,
                })
            }
            NodeRef::Row(id) => self.table().child_edge_record(id, index).map(EdgeRef::Row),
        }
    }

    pub(crate) fn child(self, place: NodeRef<'doc>, index: usize) -> Option<NodeRef<'doc>> {
        self.edge(place, index).map(EdgeRef::child)
    }

    pub(crate) fn edges(self, place: NodeRef<'doc>) -> Edges<'doc> {
        match place {
            NodeRef::Engine(parent) => Edges::Engine {
                parent,
                children: parent.children(self.shape).enumerate(),
            },
            NodeRef::Row(id) => Edges::Row(self.table().child_edges(id).iter()),
        }
    }

    /// Whether to look for a parent in the tables. An engine node does not know
    /// its parent, so the way there starts at the root. Callers who do that for
    /// many nodes of a deep tree get the tables at some point.
    fn row(self, place: NodeRef<'doc>) -> Result<NodeId, Node<'doc>> {
        match place {
            NodeRef::Engine(node) if !node.tree().is_searched_through() => Err(node),
            place => Ok(self.id(place)),
        }
    }

    pub(crate) fn parent_edge(self, place: NodeRef<'doc>) -> Option<EdgeRef<'doc>> {
        let child = match self.row(place) {
            Ok(id) => return self.table().parent_edge_record(id).map(EdgeRef::Row),
            Err(node) => node,
        };
        let parent = child.parent(self.shape)?;
        let index = parent.index_of(self.shape, child)?;
        Some(EdgeRef::Engine {
            parent,
            child,
            index,
        })
    }

    pub(crate) fn parent(self, place: NodeRef<'doc>) -> Option<NodeRef<'doc>> {
        match self.row(place) {
            Ok(id) => self.table().parent_id(id).map(NodeRef::Row),
            Err(node) => node.parent(self.shape).map(NodeRef::Engine),
        }
    }

    pub(crate) fn next_sibling(self, place: NodeRef<'doc>) -> Option<NodeRef<'doc>> {
        match self.row(place) {
            Ok(id) => self.table().next_sibling_id(id).map(NodeRef::Row),
            Err(node) => node.next_sibling(self.shape).map(NodeRef::Engine),
        }
    }

    pub(crate) fn prev_sibling(self, place: NodeRef<'doc>) -> Option<NodeRef<'doc>> {
        match self.row(place) {
            Ok(id) => self.table().prev_sibling_id(id).map(NodeRef::Row),
            Err(node) => node.prev_sibling(self.shape).map(NodeRef::Engine),
        }
    }

    /// A cursor for an engine node.
    #[cfg(feature = "ts-compat")]
    pub(crate) fn cursor(self, node: Node<'doc>) -> Cursor<'doc> {
        node.walk(self.shape)
    }
}

impl SyntaxTree {
    /// The edges to the children of a node.
    fn child_edges(&self, parent: NodeId) -> &[EdgeRecord] {
        self.node_record(parent)
            .and_then(|record| self.edges.get(record.edge_range().as_range()))
            .unwrap_or_default()
    }
}
