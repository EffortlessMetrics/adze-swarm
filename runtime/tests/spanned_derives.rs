//! `Spanned<T>` supports the comparisons that grammar types derive.
//!
//! A grammar struct with a `Spanned` field commonly derives `PartialEq`, and
//! the documented examples compare parsed values with `assert_eq!`.

use adze::Spanned;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};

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

/// Records every byte a `Hash` implementation writes.
#[derive(Default)]
struct Recorder(Vec<u8>);

impl Hasher for Recorder {
    fn finish(&self) -> u64 {
        0
    }
    fn write(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

fn recorded(write: impl FnOnce(&mut Recorder)) -> Vec<u8> {
    let mut recorder = Recorder::default();
    write(&mut recorder);
    recorder.0
}

#[test]
fn value_only_comparison_goes_through_the_value_field() {
    // Before the derives, `spanned.eq(&42)` reached `u32::eq` through `Deref`.
    // The method now resolves to `Spanned`'s own `PartialEq`, so code that
    // compares against a bare value names the field.
    let spanned = Spanned {
        value: 42_u32,
        span: (0, 2),
    };
    assert!(spanned.value.eq(&42_u32));
    assert!(spanned.value == 42);
    assert!(*spanned == 42);
}

#[test]
fn value_only_hashing_goes_through_the_value_field() {
    // Before the derives, `spanned.hash(..)` hashed only the value through
    // `Deref`. It now hashes the value and then the span.
    let spanned = Spanned {
        value: 42_u32,
        span: (0_usize, 2_usize),
    };
    let bare = recorded(|h| 42_u32.hash(h));
    let value_only = recorded(|h| spanned.value.hash(h));
    let whole = recorded(|h| spanned.hash(h));
    let value_then_span = recorded(|h| {
        spanned.value.hash(h);
        spanned.span.hash(h);
    });
    assert_eq!(value_only, bare);
    assert_eq!(whole, value_then_span);
    assert_ne!(whole, value_only);
}
