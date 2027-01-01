//! One program parses from many threads, with several grammars at once.
#![cfg(all(feature = "pure-rust", feature = "glr"))]

use adze::document::{AdzeDocument, AdzeNode, AdzeTree, ParseOptions, SourceEdit};
use adze_example::{
    dangling_else::grammar as conditional, native_failure_facts_1030::grammar as ambiguous,
    scanned_outline::grammar as outline, typed_ast_contract::grammar as arithmetic,
};
use std::sync::{Arc, Barrier, mpsc};

type Parse = fn(&str) -> Result<AdzeDocument, Vec<adze::errors::ParseError>>;

/// Good and bad text for a grammar with a scanner that keeps state, one that
/// is ambiguous, and two others.
fn inputs() -> Vec<(Parse, String)> {
    let mut inputs: Vec<(Parse, String)> = Vec::new();
    for source in ["ab\n cd\n", "ab\n cd", "ab\ncd\n", ""] {
        inputs.push((outline::parse_document, source.into()));
    }
    for source in ["1", "1+1+1+1", "1++1"] {
        inputs.push((ambiguous::parse_document, source.into()));
    }
    for source in ["if a then if b then other else other", "if a"] {
        inputs.push((conditional::parse_document, source.into()));
    }
    inputs.push((
        arithmetic::parse_document,
        ["1"; 300].join(" + ") + " 1 + + 2",
    ));
    inputs
}

fn describe(document: &AdzeDocument) -> String {
    format!("{document:?} {:?}", document.ambiguities())
}

/// Symbol, range and number of children of each node.
fn nodes(document: &AdzeDocument) -> Vec<(u16, std::ops::Range<usize>, usize)> {
    let mut nodes = Vec::new();
    let mut next = vec![document.tree().root()];
    while let Some(node) = next.pop() {
        nodes.push((node.symbol_id().0, node.byte_range(), node.child_count()));
        next.extend((0..node.child_count()).filter_map(|index| node.child(index)));
    }
    nodes
}

fn assert_shareable<T: Send + Sync>() {}

#[test]
fn results_can_be_shared_between_threads() {
    assert_shareable::<AdzeDocument>();
    assert_shareable::<AdzeTree<'static>>();
    assert_shareable::<AdzeNode<'static>>();
    assert_shareable::<adze::errors::ParseError>();
    #[cfg(feature = "query")]
    assert_shareable::<adze::query::Query>();
    #[cfg(feature = "ts-compat")]
    {
        assert_shareable::<adze::ts_compat::Language>();
        assert_shareable::<adze::ts_compat::Parser>();
        assert_shareable::<adze::ts_compat::Tree>();
        assert_shareable::<adze::ts_compat::Node<'static>>();
    }
    // The parser for hand-built tables, which `ts_compat::Parser` can hold.
    assert_shareable::<adze::parser_v4::Parser>();
}

#[test]
fn every_thread_gets_the_same_documents() {
    let inputs = inputs();
    let start = Barrier::new(8);
    let results: Vec<Vec<String>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|worker| {
                let (inputs, start) = (&inputs, &start);
                scope.spawn(move || {
                    let mut found = vec![String::new(); inputs.len()];
                    start.wait();
                    for round in 0..20 {
                        // Each thread takes the grammars in its own order.
                        for step in 0..inputs.len() {
                            let index = (step * 3 + worker + round) % inputs.len();
                            let (parse, source) = &inputs[index];
                            let text = describe(&parse(source).unwrap());
                            if found[index].is_empty() {
                                found[index] = text;
                            } else {
                                assert_eq!(found[index], text);
                            }
                        }
                    }
                    found
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    let alone: Vec<_> = inputs
        .iter()
        .map(|(parse, source)| describe(&parse(source).unwrap()))
        .collect();
    for result in results {
        assert_eq!(result, alone);
    }
}

#[test]
fn one_document_serves_several_threads() {
    let (send, receive) = mpsc::channel();
    // The thread that parses ends before the document is read.
    std::thread::spawn(move || {
        for (parse, source) in inputs() {
            send.send((parse, Arc::new(parse(&source).unwrap()), source))
                .unwrap();
        }
    })
    .join()
    .unwrap();
    for (parse, document, source) in receive {
        let start = Barrier::new(4);
        let edited = format!(" {source}");
        let expected = parse(&edited).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    // Both are worked out when first asked for.
                    let shown = describe(&document);
                    assert_eq!(shown, describe(&parse(&source).unwrap()));
                    let edit = SourceEdit {
                        start_byte: 0,
                        old_end_byte: 0,
                        new_end_byte: 1,
                    };
                    let again = document
                        .reparse(&edited, &[edit], ParseOptions::default())
                        .unwrap();
                    assert_eq!(again.outcome(), expected.outcome());
                    assert_eq!(nodes(&again), nodes(&expected));
                });
            }
        });
    }
}

#[test]
fn a_limit_holds_only_on_its_own_thread() {
    let source = ["1"; 12].join("+");
    adze::ambiguity_budget::with_ambiguity_limit(0, || {
        assert!(ambiguous::parse(&source).is_err());
        std::thread::scope(|scope| {
            assert!(
                scope
                    .spawn(|| ambiguous::parse(&source).is_ok())
                    .join()
                    .unwrap()
            );
        });
        assert!(ambiguous::parse(&source).is_err());
    });
}

#[cfg(feature = "ts-compat")]
#[test]
fn a_compatible_parser_moves_to_another_thread() {
    use adze::ts_compat::{Parser, Tree};
    let language = adze_example::ts_langs::arithmetic();
    let mut parser = Parser::new();
    parser.set_language(language).unwrap();
    let shape = |tree: &Tree| format!("{} {}", tree.root_kind(), tree.root_node().child_count());
    let here = shape(&parser.parse("1-2*3", None).unwrap());
    let (mut parser, tree) = std::thread::spawn(move || {
        let tree = parser.parse("1-2*3", None).unwrap();
        (parser, tree)
    })
    .join()
    .unwrap();
    assert_eq!(shape(&tree), here);
    assert_eq!(shape(&parser.parse("1-2*3", None).unwrap()), here);
}
