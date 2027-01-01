//! The rows of a document, made from the replay's own tree.
//!
//! The typed route turns that tree into a forest, a [`Subtree`] and a parse
//! node one after another. A document needs none of these. This gives each node
//! the names, extras and symbols that it gets on that way.

use super::live::{Followed, Walked};
use crate::__private::{public_symbol_id_for_index, public_table_symbol_id};
use crate::document::{SourceNode, SourceNodes};
use crate::glr_streaming_runtime::extras::{Ending, Part, SkippedExtras};
use crate::glr_streaming_runtime::fields_for_production;
use crate::pure_parser::TSLanguage;
use crate::subtree::{ChildEdge, Subtree};
use adze_glr_core::ParseTable;
use adze_ir::{RuleId, SymbolId};

/// The field and the alias that a rule gives to one of its parts.
type Names = (Option<u32>, Option<SymbolId>);

/// A row that has no parent yet, and what its last tokens are.
type Open = (usize, Ending);

struct Rows<'a> {
    language: &'static TSLanguage,
    table: &'a ParseTable,
    extras: &'a SkippedExtras,
    field_names: &'a [Option<&'a str>],
    /// The names of each rule met so far, up to the last part that has any.
    names: Vec<Option<Box<[Names]>>>,
    nodes: Vec<SourceNode>,
    children: Vec<usize>,
    open: Vec<Open>,
}

impl Followed<'_, '_> {
    /// Its rows, extras included. `None` if the tree
    /// does not fit the table, which only a faulty table causes.
    pub(in super::super) fn rows<'n>(
        &self,
        language: &'static TSLanguage,
        extras: &SkippedExtras,
        input: usize,
        field_names: &[Option<&'n str>],
    ) -> Option<SourceNodes<'n>> {
        let size = self.replay.trees.len();
        let mut rows = Rows {
            language,
            table: &self.replay.table,
            extras,
            field_names,
            names: vec![None; self.replay.table.rules.len()],
            nodes: Vec::with_capacity(size),
            children: Vec::with_capacity(size),
            open: Vec::new(),
        };
        self.replay.walk(self.root, |node| rows.add(node))?;
        let (root, ending) = rows.open.pop()?;
        rows.around(root, ending, input)?;
        let names = field_names.iter().map(|name| name.unwrap_or_default());
        Some(SourceNodes::from_rows(
            root,
            rows.nodes,
            rows.children,
            names.collect(),
        ))
    }
}

impl Rows<'_> {
    /// Add a node over the last open rows.
    fn add(&mut self, node: Walked) -> Option<()> {
        let ((symbol, start, end), rule, count) = node;
        let symbol = SymbolId(u16::try_from(symbol).ok()?);
        let column = if self.language.public_symbol_map.is_null() {
            symbol.0
        } else {
            let column = self.table.symbol_to_index.get(&symbol);
            column.map_or(Some(symbol.0), |column| u16::try_from(*column).ok())?
        };
        let bytes = start as usize..end as usize;
        if let Some(rule) = rule {
            let syntax = self.table.rules.get(usize::from(rule.0))?;
            if syntax.lhs != symbol || usize::from(syntax.rhs_len) != count {
                return None;
            }
        }
        let first = self.open.len().checked_sub(count)?;
        if let Some(rule) = rule {
            self.name_parts(rule, first)?;
        }
        let mut from = self.children.len();
        let own = self.open.get(first..)?;
        let nodes = &self.nodes;
        let place = |row: usize| nodes.get(row).map(|node| node.bytes.clone());
        let places = own.iter().filter_map(|&(row, _)| place(row));
        let ending = if count == 0 {
            Ending::of_leaf(self.language, column, &bytes)
        } else if self.extras.none_between(places) {
            self.children.extend(own.iter().map(|&(row, _)| row));
            own.iter()
                .fold(Ending::Nothing, |ending, part| ending.then(part.1))
        } else {
            let ending;
            (from, ending) = self.place_extras(first)?;
            ending
        };
        self.open.truncate(first);
        let children = from..self.children.len();
        self.open.push((self.nodes.len(), ending));
        self.push(column, bytes, false, children);
        Some(())
    }

    fn push(
        &mut self,
        column: u16,
        bytes: std::ops::Range<usize>,
        extra: bool,
        children: std::ops::Range<usize>,
    ) {
        let symbol = public_symbol_id_for_index(self.language, column);
        // Symbol 0 stands for an error in a document.
        let error = symbol.0 == 0 && public_symbol_id_for_index(self.language, 0).0 == 0;
        let mut node = SourceNode::new(symbol, bytes, error).with_children(children);
        node.is_extra = Some(extra);
        self.nodes.push(node);
    }

    /// Give the open rows from `first` on the names that `rule` has for them.
    fn name_parts(&mut self, rule: RuleId, first: usize) -> Option<()> {
        let known = self.names.get_mut(usize::from(rule.0))?;
        let names = match known {
            Some(names) => names,
            None => {
                let names = names(self.language, self.table, self.field_names, rule);
                known.insert(names)
            }
        };
        for ((row, _), &(field, alias)) in self.open.get(first..)?.iter().zip(&**names) {
            let node = self.nodes.get_mut(*row)?;
            (node.field, node.alias_symbol_id) = (field, alias);
        }
        Some(())
    }

    /// Put the open rows from `first` on, and the extras between them, among
    /// the children. Gives the first of their slots, which come after those of
    /// the parts of the extras.
    fn place_extras(&mut self, first: usize) -> Option<(usize, Ending)> {
        let extras = self.extras;
        let mut parts = Vec::new();
        let place = |&(row, ending): &Open| {
            let node = self.nodes.get(row);
            (node.map_or(0..0, |node| node.bytes.clone()), ending)
        };
        let own = self.open.get(first..)?.iter().copied();
        extras.between(own, place, |part| parts.push(part));
        let mut ending = Ending::Nothing;
        let mut rows = Vec::with_capacity(parts.len());
        for part in parts {
            let (row, last) = match part {
                Part::Own(open) => open,
                Part::Extra(extra) => self.extra(extra)?,
            };
            ending = ending.then(last);
            rows.push(row);
        }
        let from = self.children.len();
        self.children.append(&mut rows);
        Some((from, ending))
    }

    /// Add the rows of an extra, which can have parts.
    fn extra(&mut self, extra: &Subtree) -> Option<Open> {
        let mut open: Vec<Open> = Vec::new();
        let mut pending = vec![(extra, None::<&ChildEdge>, false)];
        while let Some((tree, edge, done)) = pending.pop() {
            if !done && !tree.children.is_empty() {
                pending.push((tree, edge, true));
                let parts = tree.children.iter().rev();
                pending.extend(parts.map(|edge| (&*edge.subtree, Some(edge), false)));
                continue;
            }
            let node = &tree.node;
            if node.is_error {
                return None;
            }
            let from = self.children.len();
            let first = open.len().checked_sub(tree.children.len())?;
            let mut ending = Ending::Nothing;
            for (row, last) in open.drain(first..) {
                self.children.push(row);
                ending = ending.then(last);
            }
            if tree.children.is_empty() {
                ending = Ending::of_leaf(self.language, node.symbol_id.0, &node.byte_range);
            }
            open.push((self.nodes.len(), ending));
            let is_extra = edge.is_none_or(|edge| edge.is_extra);
            let children = from..self.children.len();
            self.push(
                node.symbol_id.0,
                node.byte_range.clone(),
                is_extra,
                children,
            );
            if let (Some(edge), Some(node)) = (edge, self.nodes.last_mut()) {
                node.alias_symbol_id = edge.shown_alias(self.language);
                let field = usize::from(edge.field_id);
                let name = self.field_names.get(field).copied().flatten();
                node.field = name.map(|_| u32::from(edge.field_id));
            }
        }
        open.pop()
    }

    /// Restore the extras around the whole tree and widen the root over them.
    fn around(&mut self, root: usize, ending: Ending, input: usize) -> Option<()> {
        let node = self.nodes.get(root)?;
        let own = node.child_slots();
        let extras = self.extras;
        let (before, after, whole) = extras.outside(node.bytes.clone(), ending, input);
        let slots = if before.is_empty() && after.is_empty() {
            own
        } else {
            let mut rows = Vec::with_capacity(before.len() + own.len() + after.len());
            for extra in before {
                rows.push(self.extra(extra)?.0);
            }
            rows.extend_from_slice(self.children.get(own)?);
            for extra in after {
                rows.push(self.extra(extra)?.0);
            }
            let from = self.children.len();
            self.children.append(&mut rows);
            from..self.children.len()
        };
        let node = self.nodes.get_mut(root)?;
        let mut widened = node.clone().with_children(slots);
        widened.bytes = whole;
        *node = widened;
        Some(())
    }
}

fn names(
    language: &'static TSLanguage,
    table: &ParseTable,
    field_names: &[Option<&str>],
    rule: RuleId,
) -> Box<[Names]> {
    let rule = usize::from(rule.0);
    let count = (table.rules.get(rule)).map_or(0, |rule| usize::from(rule.rhs_len));
    let fields = fields_for_production(language, table, rule);
    let aliases = table.alias_sequences.get(rule);
    let mut names: Vec<Names> = (0..count)
        .map(|child| {
            let field = fields.iter().find(|(_, position)| *position == child);
            let field = field.map(|(field, _)| u32::from(*field));
            let known = |&field: &u32| field_names.get(field as usize).is_some_and(Option::is_some);
            let alias = aliases.and_then(|row| row.get(child).copied().flatten());
            let alias = alias.map(|alias| public_table_symbol_id(language, table, alias));
            (field.filter(known), alias)
        })
        .collect();
    let used = names.iter().rposition(|names| *names != (None, None));
    names.truncate(used.map_or(0, |last| last + 1));
    names.into_boxed_slice()
}
