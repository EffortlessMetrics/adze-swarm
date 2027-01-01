//! Parts of a document that are only built when somebody asks for them.

use super::{EngineTree, NodeDiagnostics, NodeId, ParseDiagnostic, SyntaxTree};
use crate::parse_stop::StopCause;
use adze_engine::view::Shape;
use std::ops::Deref;
use std::sync::OnceLock;

/// For work that belongs to no parse.
pub(super) fn never_stop() -> bool {
    false
}

/// The selected tree as tables. If the engine made the tree, the first use
/// builds them.
#[derive(Clone, Debug)]
pub(super) struct Syntax {
    flat: OnceLock<SyntaxTree>,
    pub(super) engine: Option<EngineTree>,
}

impl Syntax {
    pub(super) fn engine(tree: EngineTree) -> Self {
        Self {
            flat: OnceLock::new(),
            engine: Some(tree),
        }
    }

    /// Build the tables now, unless the parse on this thread has to stop.
    pub(super) fn prepare(&self) {
        if let Some(engine) = &self.engine
            && self.flat.get().is_none()
            && let Some(tree) = engine.flat(Shape::Rules, crate::parse_stop::requested)
        {
            self.flat.get_or_init(|| tree);
        }
    }
}

impl From<SyntaxTree> for Syntax {
    fn from(tree: SyntaxTree) -> Self {
        Self {
            flat: OnceLock::from(tree),
            engine: None,
        }
    }
}

impl Deref for Syntax {
    type Target = SyntaxTree;

    fn deref(&self) -> &SyntaxTree {
        self.flat.get_or_init(|| {
            let engine = self.engine.as_ref();
            (engine.and_then(|engine| engine.flat(Shape::Rules, never_stop)))
                // A parser that makes tables hands them over at once.
                .unwrap_or_else(|| SyntaxTree {
                    root_id: NodeId::new(0),
                    nodes: Vec::new(),
                    edges: Vec::new(),
                    links: Vec::new(),
                    vectors: Default::default(),
                })
        })
    }
}

/// Tests damage the tables to see that somebody notices.
#[cfg(test)]
impl std::ops::DerefMut for Syntax {
    fn deref_mut(&mut self) -> &mut SyntaxTree {
        let tree = SyntaxTree::clone(self);
        *self = Self::from(tree);
        self.flat.get_mut().expect("the tables were just set")
    }
}

/// The diagnostics of a document, and which of them belong to a node.
#[derive(Clone, Debug)]
pub(super) struct Diagnostics {
    pub(super) list: Vec<ParseDiagnostic>,
    pub(super) by_node: NodeDiagnostics,
}

impl Diagnostics {
    /// For a caller whose limit ended the search.
    pub(super) fn stopped(cause: StopCause) -> &'static Self {
        static BY_CAUSE: [OnceLock<Diagnostics>; 2] = [const { OnceLock::new() }; 2];
        let [time, flag] = &BY_CAUSE;
        let known = match cause {
            StopCause::TimeLimit => time,
            StopCause::StopFlag => flag,
        };
        known.get_or_init(|| {
            let diagnostic = ParseDiagnostic {
                start_byte: 0,
                end_byte: 0,
                point_range: Default::default(),
                found: None,
                message: cause.to_string(),
                expected: Vec::new(),
                related_nodes: Vec::new(),
            };
            vec![diagnostic].into()
        })
    }
}

impl From<Vec<ParseDiagnostic>> for Diagnostics {
    fn from(list: Vec<ParseDiagnostic>) -> Self {
        Self {
            by_node: NodeDiagnostics::new(&list),
            list,
        }
    }
}
