//! Parse timeouts are opt-in. The standard library has no monotonic clock on
//! bare WebAssembly, where even calling Instant::now() traps.
use std::time::Instant;

pub(crate) enum ParseTimeout {
    Disabled,
    Unavailable,
    Running { start: Instant, micros: u64 },
}

impl ParseTimeout {
    pub(crate) fn start(micros: u64) -> Self {
        Self::with_clock(micros, || {
            (!cfg!(all(target_family = "wasm", target_os = "unknown"))).then(Instant::now)
        })
    }

    fn with_clock(micros: u64, now: impl FnOnce() -> Option<Instant>) -> Self {
        if micros == 0 {
            return Self::Disabled;
        }
        match now() {
            Some(start) => Self::Running { start, micros },
            None => Self::Unavailable,
        }
    }

    pub(crate) fn expired(&self) -> bool {
        match self {
            Self::Disabled => false,
            // Do not silently run an explicitly time-limited parse without a limit.
            Self::Unavailable => true,
            Self::Running { start, micros } => start.elapsed().as_micros() > u128::from(*micros),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_timeout_never_consults_the_clock() {
        let mut calls = 0;
        let timer = ParseTimeout::with_clock(0, || {
            calls += 1;
            None
        });
        assert_eq!(calls, 0);
        assert!(!timer.expired());
    }

    #[test]
    fn requested_timeout_without_a_clock_stops_the_parse() {
        let timer = ParseTimeout::with_clock(1, || None);
        assert!(timer.expired());
    }

    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    #[test]
    fn requested_timeout_keeps_the_native_deadline() {
        let timer = ParseTimeout::start(u64::MAX);
        assert!(!timer.expired());

        let earlier = Instant::now().checked_sub(std::time::Duration::from_millis(1));
        let timer = ParseTimeout::with_clock(1, || earlier);
        assert!(matches!(timer, ParseTimeout::Running { .. }));
        assert!(timer.expired());
    }
}
