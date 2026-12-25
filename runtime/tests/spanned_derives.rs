//! `Spanned<T>` supports the comparisons that grammar types derive.
//!
//! A grammar struct with a `Spanned` field commonly derives `PartialEq`, and
//! the documented examples compare parsed values with `assert_eq!`.

use adze::Spanned;
use std::collections::HashSet;

/// A downstream grammar-shaped type with a spanned field.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Number {
    value: Spanned<u32>,
    name: Option<Spanned<String>>,
}

fn number(value: u32, span: (usize, usize)) -> Number {
    Number {
        value: Spanned { value, span },
        name: None,
    }
}

#[test]
fn spanned_field_lets_the_owner_derive_partial_eq() {
    assert_eq!(number(42, (0, 2)), number(42, (0, 2)));
    assert_ne!(number(42, (0, 2)), number(7, (0, 2)));
}

#[test]
fn spanned_equality_includes_the_span() {
    let first = Spanned {
        value: "x",
        span: (0, 1),
    };
    let later = Spanned {
        value: "x",
        span: (4, 5),
    };
    assert_ne!(first, later);
    // Compare values alone through the public field or `Deref`.
    assert_eq!(first.value, later.value);
    assert_eq!(*first, *later);
}

#[test]
fn spanned_hash_agrees_with_equality() {
    let mut seen = HashSet::new();
    assert!(seen.insert(number(42, (0, 2))));
    assert!(!seen.insert(number(42, (0, 2))));
    assert!(seen.insert(number(42, (3, 5))));
    assert_eq!(seen.len(), 2);

    fn requires_eq<T: Eq + std::hash::Hash>() {}
    requires_eq::<Spanned<String>>();
}

#[test]
fn spanned_of_a_type_without_equality_still_compiles() {
    // The derives are conditional on `T`, so `Spanned<f64>` is `PartialEq`
    // but not `Eq`, and a value type with neither keeps `Clone` and `Debug`.
    #[derive(Clone, Debug)]
    struct Opaque;
    let opaque = Spanned {
        value: Opaque,
        span: (1, 2),
    };
    assert_eq!(opaque.clone().span, (1, 2));
    assert_eq!(
        Spanned {
            value: 1.5_f64,
            span: (0, 3)
        },
        Spanned {
            value: 1.5_f64,
            span: (0, 3)
        }
    );
}
