//! Compare Windows job accounting with the returned list of process IDs.

use std::io;
use std::time::{Duration, Instant};

const RETRY_INTERVAL: Duration = Duration::from_millis(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct JobCounts {
    pub(crate) active: u32,
    pub(crate) total: u32,
}

impl JobCounts {
    // Accounting sizes the buffer. A process may exit before the next
    // query. An incomplete list can never establish membership, even
    // when later accounting happens to report the same number of IDs.
    //
    // `WouldBlock` means that processes are still exiting: Windows counts
    // one that it no longer lists, or fewer remain than were just listed.
    // `until_settled` then starts over. Every other error is final.
    pub(crate) fn confirmed_len(
        self,
        assigned: u32,
        listed: u32,
        deadline: Instant,
        refresh: impl FnOnce() -> io::Result<Self>,
    ) -> io::Result<usize> {
        if assigned != listed || listed > self.active {
            let kind = if listed < assigned && assigned <= self.active {
                io::ErrorKind::WouldBlock
            } else {
                io::ErrorKind::Other
            };
            return Err(io::Error::new(
                kind,
                format!(
                    "incomplete or growing job process list: capacity {}, assigned {assigned}, listed {listed}",
                    self.active
                ),
            ));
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
                let kind = if after.total == self.total && after.active < listed {
                    io::ErrorKind::WouldBlock
                } else {
                    io::ErrorKind::Other
                };
                return Err(io::Error::new(
                    kind,
                    format!(
                        "job membership changed during enumeration: {self:?}, listed {listed}, then {after:?}"
                    ),
                ));
            }
        }
        Ok(listed as usize)
    }

    /// Observe the job again while its processes are exiting, until the
    /// original deadline. The job may only shrink between observations.
    pub(crate) fn until_settled<T>(
        self,
        deadline: Instant,
        mut refresh: impl FnMut() -> io::Result<Self>,
        mut observe: impl FnMut(Self) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut counts = self;
        loop {
            let unsettled = match observe(counts) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => error,
                result => return result,
            };
            let left = deadline.saturating_duration_since(Instant::now());
            std::thread::sleep(left.min(RETRY_INTERVAL));
            let after = refresh()?;
            // Check after both steps. Either can use up the remaining time,
            // and a job that is empty by then was still confirmed too late.
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("job enumeration exceeded cleanup grace: {unsettled}"),
                ));
            }
            if after.total != self.total || after.active > counts.active {
                return Err(io::Error::other(format!(
                    "job membership changed during enumeration: {counts:?}, then {after:?}; {unsettled}"
                )));
            }
            counts = after;
        }
    }
}
