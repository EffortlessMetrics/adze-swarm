//! The point in time at which a parse has to give up.

use crate::error::ParseError;
use std::time::{Duration, Instant};

/// Deadline for one parse. The default never expires.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Deadline(Option<Instant>);

impl Deadline {
    /// Start the clock. A timeout too long to represent never expires.
    pub(crate) fn after(timeout: Option<Duration>) -> Self {
        Self(timeout.and_then(|timeout| Instant::now().checked_add(timeout)))
    }

    pub(crate) fn expired(&self) -> bool {
        self.0.is_some_and(|deadline| Instant::now() >= deadline)
    }

    pub(crate) fn check(&self) -> Result<(), ParseError> {
        if self.expired() {
            Err(ParseError::timeout())
        } else {
            Ok(())
        }
    }
}
