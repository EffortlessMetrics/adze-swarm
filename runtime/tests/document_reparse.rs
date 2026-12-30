//! `AdzeDocument::reparse` gives the document that a fresh parse would, and
//! never claims work that it did not save.
#![cfg(feature = "pure-rust")]

use adze::document::{AdzeDocument, IncrementalFallbackReason, ParseOptions, SourceEdit};
use adze_example::arithmetic::grammar::parse_document;

fn edit(start_byte: usize, old_end_byte: usize, new_end_byte: usize) -> SourceEdit {
    SourceEdit {
        start_byte,
        old_end_byte,
        new_end_byte,
    }
}

/// Everything a document says about its text, apart from how it was made.
fn facts(document: &AdzeDocument) -> String {
    let mut facts = format!("{:?}\n", document.diagnostics());
    let mut pending = vec![document.tree().root()];
    while let Some(node) = pending.pop() {
        facts += &format!(
            "{:?} {:?} {} {}\n",
            node.kind_name(),
            node.byte_range(),
            node.is_error(),
            node.is_missing()
        );
        pending.extend((0..node.child_count()).filter_map(|index| node.child(index)));
    }
    facts
}

#[test]
fn a_reparse_equals_a_fresh_parse_and_reports_the_fallback() {
    let old = parse_document("1 - 2").unwrap();
    for (source, edits) in [
        ("1 - 23", vec![edit(5, 5, 6)]),
        ("10 - 2 * 3", vec![edit(1, 1, 2), edit(6, 6, 10)]),
        ("1 -", vec![edit(3, 5, 3)]),
        ("", vec![edit(0, 5, 0)]),
        ("1 - 2", vec![]),
    ] {
        let new = old.reparse(source, &edits, ParseOptions::default());
        let new = new.unwrap();
        assert_eq!(new.source_text(), source);
        assert_eq!(facts(&new), facts(&parse_document(source).unwrap()));
        let metadata = new.metadata();
        assert!(metadata.incremental_requested && !metadata.incremental_used);
        assert!(metadata.full_reparse_fallback());
        let reason = IncrementalFallbackReason::FullReparseOnly;
        assert_eq!(metadata.fallback_reason, Some(reason), "{source:?}");
        assert_eq!(old.changed_ranges(&new).next().is_some(), source != "1 - 2");
    }
    assert_eq!(old.source_text(), "1 - 2");
    assert!(!old.metadata().incremental_requested);
}

#[test]
fn edits_that_do_not_describe_the_new_text_are_reported() {
    let old = parse_document("1 - 2").unwrap();
    for (source, edits) in [
        ("1 - 3", vec![]),
        ("1 - 23", vec![]),
        ("1 - 23", vec![edit(5, 5, 7)]),
        // The length fits, but another byte changed too.
        ("7 - 3", vec![edit(4, 5, 5)]),
        ("1 - 2", vec![edit(3, 2, 2)]),
        ("1 - 2", vec![edit(3, 9, 9)]),
        ("1 - 2", vec![edit(0, 0, usize::MAX)]),
    ] {
        let new = old.reparse(source, &edits, ParseOptions::default());
        let new = new.unwrap();
        assert_eq!(facts(&new), facts(&parse_document(source).unwrap()));
        let reason = IncrementalFallbackReason::UnsupportedEdit;
        let found = new.metadata().fallback_reason.clone();
        assert_eq!(found, Some(reason), "{source:?} {edits:?}");
    }
}

/// An empty list is a complete document, so a reparse can also start from one.
#[test]
fn a_document_can_become_empty_and_be_filled_again() {
    use adze_example::repetitions::grammar2::{NumberList, parse_document};
    let mut document = parse_document("").unwrap();
    let mut length = 0;
    for (source, numbers) in [
        ("1 2", &[1, 2][..]),
        ("", &[]),
        ("", &[]),
        (" 34\n", &[34]),
        ("", &[]),
    ] {
        let edits = [edit(0, length, source.len())];
        document = document
            .reparse(source, &edits, ParseOptions::default())
            .unwrap();
        length = source.len();
        assert_eq!(facts(&document), facts(&parse_document(source).unwrap()));
        let list = document.ast::<NumberList>().unwrap().numbers;
        let found: Vec<_> = list.value.iter().map(|number| number.value).collect();
        assert_eq!(found, numbers, "{source:?}");
    }
}

#[test]
fn a_reparsed_or_cloned_document_can_be_reparsed() {
    let mut document = parse_document("1").unwrap();
    for length in 2..6 {
        let source = "1".repeat(length);
        let edits = [edit(length - 1, length - 1, length)];
        let next = document.clone();
        document = next
            .reparse(&source, &edits, ParseOptions::default())
            .unwrap();
        assert_eq!(document.source_text(), source);
    }
}

#[test]
fn a_document_moves_between_threads() {
    fn check<T: Send + Sync>() {}
    check::<AdzeDocument>();
}
