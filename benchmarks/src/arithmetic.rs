//! Independent facts for the generated arithmetic parse workload (#869).

use crate::perf_timing::fixture_sha256;
use adze_example::arithmetic::grammar::{Expression, parse};

pub struct Fixture {
    pub label: &'static str,
    pub source: &'static str,
    pairs: i32,
    expected: i64,
}

pub const FIXTURES: [Fixture; 3] = [
    Fixture {
        label: "small",
        source: include_str!("../fixtures/arithmetic/small.expr"),
        pairs: 25,
        expected: -22_749,
    },
    Fixture {
        label: "medium",
        source: include_str!("../fixtures/arithmetic/medium.expr"),
        pairs: 100,
        expected: -1_363_499,
    },
    Fixture {
        label: "large",
        source: include_str!("../fixtures/arithmetic/large.expr"),
        pairs: 250,
        expected: -21_021_249,
    },
];

/// Check the complete left fold 1 - (2 * 3) - (4 * 5) ... before timing.
/// Walk from the last subtraction back to 1, checking both operands in order.
fn checked_value(mut tree: &Expression, pairs: i32) -> Option<i64> {
    use Expression::{Mul, Number, Sub};

    let mut sum = 0;
    for i in (1..=pairs).rev() {
        let Sub(rest, (), product) = tree else {
            return None;
        };
        let Mul(left, (), right) = product.as_ref() else {
            return None;
        };
        let (Number(a), Number(b)) = (left.as_ref(), right.as_ref()) else {
            return None;
        };
        if (*a, *b) != (2 * i, 2 * i + 1) {
            return None;
        }
        sum += i64::from(*a) * i64::from(*b);
        tree = rest;
    }
    matches!(tree, Number(1)).then_some(1 - sum)
}

impl Fixture {
    pub fn validate(&self) {
        self.validate_source(self.source);
    }

    /// Check another copy of this fixture, such as a newly generated file.
    pub fn validate_source(&self, source: &str) {
        let label = self.label;
        let tree = parse(source).unwrap_or_else(|e| panic!("{label} parse failed: {e:?}"));
        assert_eq!(
            checked_value(&tree, self.pairs),
            Some(self.expected),
            "{label} arithmetic tree or value mismatch"
        );
        eprintln!(
            "arithmetic/{label}.expr: {} bytes, sha256={}, {} ordered products, value={}",
            source.len(),
            fixture_sha256(source.as_bytes()),
            self.pairs,
            self.expected
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_wrong_structure_even_when_the_value_matches() {
        use Expression::{Mul, Number, Sub};
        let number = |n| Box::new(Number(n));
        let product = |a, b| Box::new(Mul(number(a), (), number(b)));
        let sub = |a, b| Box::new(Sub(a, (), b));

        assert_eq!(
            checked_value(&sub(sub(number(1), product(2, 3)), product(4, 5)), 2),
            Some(-25)
        );
        // Swapping factors preserves the numeric result.
        assert_eq!(checked_value(&sub(number(1), product(3, 2)), 1), None);
        // (1 - 2) * 3 and 1 - ((2 * 3) - (4 * 5)).
        assert_eq!(
            checked_value(&Mul(sub(number(1), number(2)), (), number(3)), 1),
            None
        );
        assert_eq!(
            checked_value(&sub(number(1), sub(product(2, 3), product(4, 5))), 2),
            None
        );
    }
}
