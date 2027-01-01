//! The compatibility reference lists every public `ts_compat` method (#878).
//!
//! This reads source text, so it runs without the `ts-compat` feature.

use std::collections::BTreeSet;

const SOURCE: &str = include_str!("../src/ts_compat/mod.rs");
const REFERENCE: &str = include_str!("../../docs/reference/tree-sitter-compatibility.md");

/// `Type::method` for each public method in the source.
fn public_methods() -> BTreeSet<String> {
    let mut owner = "";
    let mut methods = BTreeSet::new();
    for line in SOURCE.lines() {
        if let Some(header) = line.strip_prefix("impl") {
            let header = header.trim_start_matches("<'a>").trim_start();
            owner = header.split([' ', '<']).next().unwrap();
        } else if let Some(signature) = line
            .strip_prefix("    pub ")
            .and_then(|rest| rest.trim_start_matches("const ").strip_prefix("fn "))
        {
            let name = signature.split(['(', '<']).next().unwrap();
            methods.insert(format!("{owner}::{name}"));
        }
    }
    methods
}

/// Names in backticks from a table row's second column.
fn names(cell: &str) -> impl Iterator<Item = &str> {
    cell.split('`').skip(1).step_by(2)
}

fn section<'a>(from: &str, to: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let (_, rest) = REFERENCE.split_once(from).expect(from);
    let (section, _) = rest.split_once(to).expect(to);
    section.lines().filter_map(|line| {
        let mut cells = line.strip_prefix("| ")?.splitn(2, " | ");
        Some((cells.next()?, cells.next()?))
    })
}

#[test]
fn reference_lists_every_public_method() {
    let methods = public_methods();
    assert!(methods.len() > 70, "found only {methods:?}");
    let mut listed = BTreeSet::new();
    for (owner, cell) in section("### Every method", "are Adze additions") {
        for name in names(cell) {
            let method = format!("{}::{name}", owner.trim_matches('`'));
            assert!(listed.insert(method.clone()), "{method} is listed twice");
        }
    }
    assert_eq!(listed, methods);
}

#[test]
fn methods_listed_as_missing_do_not_exist() {
    let methods = public_methods();
    let mut checked = 0;
    let missing = section("do not exist here", "### Generated compatibility matrix");
    for name in missing.flat_map(|(_, cell)| names(cell)) {
        let exists = match name.contains("::") {
            true => methods.contains(name),
            false => methods
                .iter()
                .any(|method| method.rsplit("::").next() == Some(name)),
        };
        assert!(!exists, "{name} exists now; move it to the method table");
        checked += 1;
    }
    assert!(checked > 25, "checked only {checked} names");
}
