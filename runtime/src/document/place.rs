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
        match place {
            NodeRef::Row(id) => id,
            NodeRef::Engine(node) => {
                let number = node.tree().number_of(self.shape, node);
                NodeId::new(number.unwrap_or_default())
            }
        }
    }

    /// The node with this number.
    pub(crate) fn node(self, id: NodeId) -> Option<NodeRef<'doc>> {
        match self.document.engine() {
            Some(engine) => (engine.tree.node_at(self.shape, id.as_usize())).map(NodeRef::Engine),
            None => self.table().node_record(id).map(|_| NodeRef::Row(id)),
        }
    }

    pub(crate) fn ids(self, place: NodeRef<'doc>) -> Option<Ids> {
        match (place, self.document.engine()) {
            (NodeRef::Engine(node), Some(engine)) => Some(engine.ids(node)),
            (place, _) => self.table().node_record(self.id(place)).map(Ids::of),
        }
    }

    /// The name and the facts that callers see.
    pub(crate) fn kind(self, place: NodeRef<'doc>) -> Option<&'doc NodeKind> {
        let language = self.document.language();
        if let (NodeRef::Engine(node), Some(engine)) = (place, self.document.engine())
            && let Some(kind) = engine.kind(node, language)
        {
            return Some(kind);
        }
        let ids = self.ids(place)?;
        language.display_kind(ids.grammar, ids.alias)
    }

    #[inline]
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

    pub(crate) fn is_extra(self, place: NodeRef<'doc>) -> bool {
        match place {
            NodeRef::Engine(node) => node.is_extra(),
            NodeRef::Row(_) => self.flags(place).is_extra(),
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
        let own = edge.unresolved_field_name.as_deref().map(AsRef::as_ref);
        let id = edge.field_id();
        (id, own.or_else(|| self.field_name(id)))
    }

    fn field_name(self, id: Option<FieldId>) -> Option<&'doc str> {
        self.document.language().field_name_for_id(id?.get())
    }

    #[inline]
    pub(crate) fn child_count(self, place: NodeRef<'doc>) -> usize {
        match place {
            NodeRef::Engine(node) => node.child_count(self.shape),
            NodeRef::Row(id) => self.table().child_edges(id).len(),
        }
    }

    #[cfg(feature = "ts-compat")]
    #[inline(always)]
    pub(crate) fn child(self, place: NodeRef<'doc>, index: usize) -> Option<NodeRef<'doc>> {
        match place {
            NodeRef::Engine(parent) => parent.child(self.shape, index).map(NodeRef::Engine),
            NodeRef::Row(id) => self.table().child_id(id, index).map(NodeRef::Row),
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

    /// A number that no other node of this tree has.
    #[cfg(feature = "ts-compat")]
    pub(crate) fn address(self, place: NodeRef<'doc>) -> usize {
        match (place, self.document.engine()) {
            (NodeRef::Engine(node), _) => node.id(),
            (NodeRef::Row(id), Some(engine)) => {
                (engine.tree.node_at(self.shape, id.as_usize())).map_or(0, Node::id)
            }
            (NodeRef::Row(id), None) => {
                (self.table().node_record(id)).map_or(0, |record| std::ptr::from_ref(record).addr())
            }
        }
    }

    /// The child of `parent` that is or contains a node somewhere below it.
    /// That node can come from the view of a clone of the document.
    #[cfg(feature = "ts-compat")]
    pub(crate) fn child_around(
        self,
        parent: NodeRef<'doc>,
        view: TreeView<'doc>,
        inner: NodeRef<'doc>,
    ) -> Option<NodeRef<'doc>> {
        if let (NodeRef::Engine(parent), NodeRef::Engine(inner)) = (parent, inner) {
            let same_tree = std::ptr::eq(parent.tree(), inner.tree());
            let way = same_tree.then(|| inner.path_in(self.shape, parent))?;
            return way.first_shown().map(NodeRef::Engine);
        }
        let table = self.table();
        if !std::ptr::eq(table, view.table()) {
            return None;
        }
        let (parent, inner) = (self.id(parent), view.id(inner));
        let inside = table.subtree_range(parent)?.contains(&inner.as_usize());
        if parent == inner || !inside {
            return None;
        }
        // Ids are in preorder, so the last child that does not start behind the
        // node holds it.
        let edges = table.child_edges(parent);
        let behind = edges.partition_point(|edge| edge.child_id().as_usize() <= inner.as_usize());
        edges
            .get(behind.checked_sub(1)?)
            .map(|edge| NodeRef::Row(edge.child_id()))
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
