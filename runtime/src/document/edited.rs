//! Documents whose nodes follow the edits of a text, for `ts_compat`.
//!
//! Tree-sitter keeps one tree that a caller edits and hands to the next parse.
//! An edited document has the nodes of such a tree, but still its own text.

use super::reparse::{SourceEdit, source_after};
use super::{AdzeDocument, DocumentSnapshot, EngineSymbols, Source, Syntax};
use adze_engine::abi::{TSInputEdit, TSRange};
use adze_engine::view::Tree;
use std::sync::Arc;

/// What a parse can take over from an older text.
#[derive(Clone, Copy)]
pub(crate) struct Older<'a> {
    /// The document with its nodes moved by the edits.
    pub(crate) document: &'a AdzeDocument,
    pub(crate) edits: &'a [SourceEdit],
}

impl<'a> Older<'a> {
    /// The tree for the engine, and `text` as a source. `None` if the edits do
    /// not lead to that text, or if the engine did not make the document with
    /// this language.
    pub(crate) fn for_text(
        self,
        text: &str,
        symbols: &EngineSymbols,
    ) -> Option<(&'a Tree, Source)> {
        let engine =
            (self.document.engine()).filter(|engine| std::ptr::eq(engine.symbols, symbols))?;
        let source = source_after(self.document.source(), text, self.edits)?;
        Some((&engine.tree, source))
    }
}

impl AdzeDocument {
    /// Whether the nodes follow edits. Only those of the engine do.
    pub(crate) fn moves_nodes(&self) -> bool {
        self.engine().is_some()
    }

    /// Move the nodes as an edit moves the text, if they follow edits. The text
    /// stays.
    pub(crate) fn edit_nodes(&mut self, edit: &TSInputEdit) {
        // As in Tree-sitter, nobody else has to have the tree for its nodes to
        // stay what they are.
        if let Some(snapshot) = Arc::get_mut(&mut self.snapshot)
            && let Some(mut engine) = snapshot.syntax.engine.take()
        {
            if let Some(tree) = Arc::get_mut(&mut engine.tree) {
                tree.edit(edit);
            } else {
                engine.tree = Arc::new(engine.tree.edited(&[*edit]));
            }
            snapshot.syntax = Syntax::engine(engine);
            snapshot.shown.take();
            snapshot.diagnostics.take();
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let mut engine = engine.clone();
        engine.tree = Arc::new(engine.tree.edited(&[*edit]));
        let old = &self.snapshot;
        self.snapshot = Arc::new(DocumentSnapshot::of_engine(
            old.source.clone(),
            engine,
            old.language.clone(),
        ));
    }

    /// The ranges where a newer document differs from this one, whose nodes have
    /// followed the edits. `None` if the two do not come from the engine with
    /// the same language.
    pub(crate) fn engine_changes(&self, newer: &Self) -> Option<Vec<TSRange>> {
        (self.engine()?.tree).changed_ranges(&newer.engine()?.tree)
    }
}
