//! Timing statistics and fixture hashing for the perf receipt runner (#869).
//!
//! Correctness is the caller's job: the runner validates every fixture with
//! its oracle before any sample in this module is recorded.

use sha2::{Digest, Sha256};

/// Summary of per-iteration nanosecond samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimingSummary {
    /// Number of timed iterations.
    pub samples: usize,
    /// Minimum sample in nanoseconds.
    pub min_ns: u64,
    /// Median sample in nanoseconds.
    pub median_ns: u64,
    /// Mean sample in nanoseconds (rounded).
    pub mean_ns: u64,
    /// Maximum sample in nanoseconds.
    pub max_ns: u64,
}

/// Summarize samples; returns `None` for an empty set so a zero-iteration
/// run can never be presented as a measurement.
pub fn summarize_samples(mut samples: Vec<u64>) -> Option<TimingSummary> {
    if samples.is_empty() {
        return None;
    }
    samples.sort_unstable();
    let samples_len = samples.len();
    let median_ns = if samples_len % 2 == 1 {
        samples[samples_len / 2]
    } else {
        ((u128::from(samples[samples_len / 2 - 1]) + u128::from(samples[samples_len / 2])) / 2)
            as u64
    };
    let sum: u128 = samples.iter().map(|v| u128::from(*v)).sum();
    Some(TimingSummary {
        samples: samples_len,
        min_ns: samples[0],
        median_ns,
        mean_ns: (sum / samples_len as u128) as u64,
        max_ns: samples[samples_len - 1],
    })
}

/// Lowercase hex SHA-256 of fixture bytes, recorded in receipts.
pub fn fixture_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_samples_empty_is_none() {
        assert_eq!(summarize_samples(Vec::new()), None);
    }

    #[test]
    fn summarize_samples_odd_median_and_bounds() {
        let s = summarize_samples(vec![30, 10, 20]).expect("non-empty");
        assert_eq!(s.samples, 3);
        assert_eq!(s.min_ns, 10);
        assert_eq!(s.median_ns, 20);
        assert_eq!(s.mean_ns, 20);
        assert_eq!(s.max_ns, 30);
    }

    #[test]
    fn summarize_samples_even_median_averages_middle_pair() {
        let s = summarize_samples(vec![40, 10, 30, 20]).expect("non-empty");
        assert_eq!(s.median_ns, 25);
    }

    #[test]
    fn summarize_samples_even_median_does_not_overflow() {
        let s = summarize_samples(vec![u64::MAX, u64::MAX]).expect("non-empty");
        assert_eq!(s.median_ns, u64::MAX);
    }

    #[test]
    fn fixture_sha256_matches_known_empty_digest() {
        assert_eq!(
            fixture_sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
