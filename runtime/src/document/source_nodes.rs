//! Parser output as one flat table, the input of the tree builder.
//!
//! Child lists hold row numbers, so moving a child between parents copies one
//! number and dropping the table frees no individual nodes.

use super::ParseNode;
use adze_ir::SymbolId;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Debug)]
pub(crate) struct SourceNode {
    /// Every row of a large text is one of these, so its children take up no
    /// more than needed.
    first_child: usize,
    child_count: u32,
    pub(crate) symbol_id: SymbolId,
    pub(crate) alias_symbol_id: Option<SymbolId>,
    pub(crate) is_error: bool,
    /// Whether the parser skipped this node. `None` leaves it to the symbol.
    pub(crate) is_extra: Option<bool>,
    pub(crate) bytes: Range<usize>,
    /// Position in [`SourceNodes::field_names`].
    pub(crate) field: Option<u32>,
}

impl SourceNode {
    pub(crate) fn new(symbol_id: SymbolId, bytes: Range<usize>, is_error: bool) -> Self {
        Self {
            symbol_id,
            alias_symbol_id: None,
            is_error,
            is_extra: None,
            bytes,
            field: None,
            first_child: 0,
            child_count: 0,
        }
    }

    /// Take the children in these places of the table's child list.
    pub(crate) fn with_children(mut self, places: Range<usize>) -> Self {
        self.first_child = places.start;
        self.child_count = u32::try_from(places.len()).unwrap_or(u32::MAX);
        self
    }

    pub(crate) fn child_slots(&self) -> Range<usize> {
        self.first_child..self.first_child + self.child_count as usize
    }

    pub(super) fn is_leaf(&self) -> bool {
        self.child_count == 0
    }
}

#[derive(Debug)]
pub(crate) struct SourceNodes<'a> {
    root: usize,
    nodes: Vec<SourceNode>,
    children: Vec<usize>,
    field_names: Vec<&'a str>,
}

impl<'a> SourceNodes<'a> {
    /// Take rows in any order. `children` holds the row numbers that
    /// [`SourceNode::with_children`] refers to.
    #[cfg(feature = "pure-rust")]
    pub(crate) fn from_rows(
        root: usize,
        nodes: Vec<SourceNode>,
        children: Vec<usize>,
        field_names: Vec<&'a str>,
    ) -> Self {
        Self {
            root,
            nodes,
            children,
            field_names,
        }
    }

    /// Copy a tree in preorder. `describe` returns a node and its children.
    fn collect<T, I>(
        root: T,
        field_names: Vec<&'a str>,
        mut describe: impl FnMut(T) -> (SourceNode, I),
    ) -> Self
    where
        I: DoubleEndedIterator<Item = T> + ExactSizeIterator,
    {
        let mut nodes = Vec::new();
        let mut children: Vec<usize> = Vec::new();
        let mut pending = vec![(root, None::<usize>)];
        while let Some((node, slot)) = pending.pop() {
            if let Some(child) = slot.and_then(|slot| children.get_mut(slot)) {
                *child = nodes.len();
            }
            let (row, below) = describe(node);
            // Reserve the parent's slots together. Each child fills in its
            // own row on arrival, after all preceding subtrees.
            let slots = children.len()..children.len() + below.len();
            children.resize(slots.end, 0);
            nodes.push(row.with_children(slots.clone()));
            pending.extend(
                below
                    .zip(slots)
                    .rev()
                    .map(|(child, slot)| (child, Some(slot))),
            );
            if crate::parse_stop::requested() {
                // Nobody gets to see the tree, so the root is enough.
                nodes.truncate(1);
                children.clear();
                if let Some(root) = nodes.first_mut() {
                    *root = root.clone().with_children(0..0);
                }
                break;
            }
        }
        Self {
            root: 0,
            nodes,
            children,
            field_names,
        }
    }

    /// Leave out rows that are not below the root. The LR engine keeps the
    /// nodes that it gives up.
    #[cfg(feature = "pure-rust")]
    pub(crate) fn without_spares(self) -> Self {
        let children = self.nodes.iter().map(|node| node.child_slots().len());
        if children.sum::<usize>() + 1 == self.nodes.len() {
            return self;
        }
        Self::collect(self.root, self.field_names.clone(), |row| {
            let node = self.nodes.get(row).cloned();
            let node = node.unwrap_or_else(|| SourceNode::new(SymbolId(0), 0..0, true));
            (node, self.children(row).iter().copied())
        })
    }

    pub(crate) fn from_parse_node(root: &'a ParseNode) -> Self {
        let mut field_names = Vec::new();
        let mut known = HashMap::new();
        let mut tree = Self::collect(root, Vec::new(), |node| {
            // Symbol 0 is the document error identity, for leaves and for
            // error nodes that still carry recovered children (#875/#898).
            let mut row = SourceNode::new(
                node.symbol_id,
                node.start_byte..node.end_byte,
                node.symbol.0 == 0,
            );
            row.alias_symbol_id = node.alias_symbol_id;
            row.field = node.field_name.as_deref().map(|name| {
                *known.entry(name).or_insert_with(|| {
                    field_names.push(name);
                    field_names.len() as u32 - 1
                })
            });
            (row, node.children.iter())
        });
        tree.field_names = field_names;
        tree
    }

    /// Put `row` above the current root.
    pub(crate) fn wrap_root(&mut self, row: SourceNode) {
        let slot = self.children.len();
        self.children.push(self.root);
        self.root = self.nodes.len();
        self.nodes.push(row.with_children(slot..slot + 1));
    }

    pub(crate) fn root(&self) -> usize {
        self.root
    }

    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Rows come from `root` and `children`, so they always exist.
    pub(crate) fn node(&self, row: usize) -> Option<&SourceNode> {
        self.nodes.get(row)
    }

    pub(crate) fn children(&self, row: usize) -> &[usize] {
        self.node(row)
            .and_then(|node| self.children.get(node.child_slots()))
            .unwrap_or_default()
    }

    pub(super) fn replace_children(&mut self, row: usize, children: Vec<usize>) {
        let first = self.children.len();
        self.children.extend(children);
        if let Some(node) = self.nodes.get_mut(row) {
            *node = node.clone().with_children(first..self.children.len());
        }
    }

    pub(crate) fn field_names(&self) -> &[&'a str] {
        &self.field_names
    }

    pub(crate) fn field_name(&self, row: usize) -> Option<&'a str> {
        self.field_names
            .get(self.node(row)?.field? as usize)
            .copied()
    }

    /// The position of `name` in the field names, adding it if it is new.
    pub(super) fn field(&mut self, name: &'a str) -> u32 {
        self.field_names
            .iter()
            .position(|known| *known == name)
            .unwrap_or_else(|| {
                self.field_names.push(name);
                self.field_names.len() - 1
            }) as u32
    }

    /// Mark the rows that the parser skipped. `extras` tells it for the last
    /// rows, in preorder. Nodes that wrap the parser's tree come before them.
    /// In an imported grammar a rule can also require such a symbol, so what
    /// the parser did is `exact`.
    #[cfg(all(feature = "glr", feature = "pure-rust"))]
    pub(crate) fn mark_extras(&mut self, extras: &[bool], exact: bool) {
        for (node, extra) in self.nodes.iter_mut().rev().zip(extras.iter().rev()) {
            node.is_extra = (exact || *extra).then_some(*extra);
        }
    }

    pub(super) fn set_field(&mut self, row: usize, field: u32) {
        if let Some(node) = self.nodes.get_mut(row) {
            node.field = Some(field);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(symbol: u16, field: Option<&str>, children: Vec<ParseNode>) -> ParseNode {
        ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte: 0,
            end_byte: 1,
            field_name: field.map(str::to_owned),
            alias_symbol_id: None,
            children,
        }
    }

    fn symbols(tree: &SourceNodes<'_>, rows: &[usize]) -> Vec<u16> {
        rows.iter()
            .map(|&row| tree.node(row).unwrap().symbol_id.0)
            .collect()
    }

    #[test]
    fn test_rows_keep_order_fields_and_errors_through_edits() {
        let inner = node(
            2,
            Some("a"),
            vec![node(3, Some("b"), vec![]), node(0, None, vec![])],
        );
        let root = node(1, None, vec![inner, node(4, Some("a"), vec![])]);
        let mut tree = SourceNodes::from_parse_node(&root);
        assert_eq!(tree.len(), 5);
        let top = tree.children(tree.root()).to_vec();
        assert_eq!(symbols(&tree, &top), [2, 4]);
        let below = tree.children(top[0]).to_vec();
        assert_eq!(symbols(&tree, &below), [3, 0]);
        assert!(tree.node(below[1]).unwrap().is_error);
        assert!(!tree.node(below[0]).unwrap().is_error);
        assert_eq!(tree.field_names(), ["a", "b"]);
        assert_eq!(tree.field_name(top[1]), Some("a"));
        assert_eq!(tree.field_name(below[1]), None);

        let field = tree.field("c");
        assert_eq!(tree.field("c"), field, "a name is added once");
        tree.set_field(below[0], field);
        tree.replace_children(tree.root(), vec![below[0], top[1]]);
        tree.wrap_root(SourceNode::new(SymbolId(9), 0..1, false));
        assert_eq!(symbols(&tree, &[tree.root()]), [9]);
        let old_root = tree.children(tree.root()).to_vec();
        assert_eq!(symbols(&tree, &old_root), [1]);
        assert_eq!(symbols(&tree, tree.children(old_root[0])), [3, 4]);
        assert_eq!(tree.field_name(below[0]), Some("c"));
    }
}
