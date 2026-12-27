//! Parse stack state and structural comparison helpers.

use crate::subtree::Subtree;
use adze_glr_core::VersionInfo;
use adze_ir::StateId;
use std::sync::Arc;

/// A parse stack version (fork) in GLR parsing
#[derive(Debug, Clone)]
pub struct ParseStack {
    /// Stack of states
    pub(crate) states: Vec<StateId>,

    /// Stack of subtrees
    pub(crate) nodes: Vec<Arc<Subtree>>,

    /// Version tracking info for conflict resolution
    pub(crate) version: VersionInfo,

    /// Unique ID for this fork
    #[allow(dead_code)]
    pub(crate) id: usize,
}

impl ParseStack {
    pub(crate) fn new(initial_state: StateId, id: usize) -> Self {
        Self {
            states: vec![initial_state],
            nodes: vec![],
            version: VersionInfo::new(),
            id,
        }
    }

    /// Get the current state
    pub(crate) fn current_state(&self) -> StateId {
        self.states.last().copied().unwrap_or(StateId(0))
    }

    /// Push a new state and node
    pub(crate) fn push(&mut self, state: StateId, node: Arc<Subtree>) {
        // Update version info with dynamic precedence
        self.version.add_dynamic_prec(node.dynamic_prec);

        self.states.push(state);
        self.nodes.push(node);
    }

    /// Pop n states and nodes for a reduction
    pub(crate) fn pop(&mut self, n: usize) -> Vec<Arc<Subtree>> {
        if n >= self.states.len() {
            // Should not happen in valid LR parsing, but protect against overflow
            self.states.truncate(1); // Keep initial state
            return self.nodes.split_off(0);
        }
        self.states.truncate(self.states.len() - n);
        self.nodes.split_off(self.nodes.len() - n)
    }

    /// Clone this stack for forking
    pub(crate) fn fork(&self, new_id: usize) -> Self {
        Self {
            states: self.states.clone(),
            nodes: self.nodes.clone(),
            version: self.version.clone(),
            id: new_id,
        }
    }
}
