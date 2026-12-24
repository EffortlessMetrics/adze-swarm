//! Compare Windows job accounting with the returned list of process IDs.

use std::io;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct JobCounts {
    pub(crate) active: u32,
    pub(crate) total: u32,
}

impl JobCounts {
    // Accounting sizes the buffer. A process may exit before the next
    // query. An incomplete list can never establish membership, even
    // when later accounting happens to report the same number of IDs.
    pub(crate) fn confirmed_len(
        self,
        assigned: u32,
        listed: u32,
        deadline: Instant,
        refresh: impl FnOnce() -> io::Result<Self>,
    ) -> io::Result<usize> {
        if assigned != listed || listed > self.active {
            return Err(io::Error::other(format!(
                "incomplete or growing job process list: capacity {}, assigned {assigned}, listed {listed}",
                self.active
            )));
        }
        if listed < self.active {
            // Confirm a complete shorter list once, on the original
            // deadline. A new assignment can hide behind a net decrease.
            let check_time = || {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "job enumeration exceeded cleanup grace",
                    ));
                }
                Ok(())
            };
            check_time()?;
            let after = refresh()?;
            check_time()?;
            if after.total != self.total || after.active != listed {
                return Err(io::Error::other(format!(
                    "job membership changed during enumeration: {self:?}, listed {listed}, then {after:?}"
                )));
            }
        }
        Ok(listed as usize)
    }
}
