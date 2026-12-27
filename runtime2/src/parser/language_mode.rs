//! Language-backed parser flow.
//!
//! This module owns the standard parser mode that routes through a configured
//! [`Language`](crate::Language).

#[cfg(feature = "glr")]
use crate::{builder::forest_to_tree, deadline::Deadline, engine::parse_full};
use crate::{error::ParseError, tree::Tree};

use super::Parser;

impl Parser {
    pub(super) fn parse_language(
        &mut self,
        input: &[u8],
        old_tree: Option<&Tree>,
    ) -> Result<Tree, ParseError> {
        let language = self.language.as_ref().ok_or(ParseError::no_language())?;

        #[cfg(feature = "glr")]
        {
            let deadline = Deadline::after(self.timeout);
            deadline.check()?;

            #[cfg(feature = "incremental_glr")]
            if let Some(old) = old_tree
                && old.last_edit.is_none()
                && old.language_id == self.language_id
                && old.source_bytes() == Some(input)
            {
                return Ok(old.clone());
            }
            #[cfg(not(feature = "incremental_glr"))]
            let _ = old_tree;

            let mut tree = forest_to_tree(parse_full(language, input, deadline)?);
            tree.set_language(language.clone());
            tree.set_source(input.to_vec());
            #[cfg(feature = "incremental_glr")]
            {
                tree.language_id = self.language_id;
            }
            deadline.check()?;
            Ok(tree)
        }

        #[cfg(not(feature = "glr"))]
        {
            let _ = (language, input, old_tree);
            Err(ParseError::with_msg("GLR core feature not enabled"))
        }
    }
}
