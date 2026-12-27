use super::expected;
use adze::{
    document::{AdzeDocument, AdzeNode, ParseOutcome, SyntaxNode},
    query::{DocumentQueryError, QueryError, compile_query_for_document},
    ts_compat::Language,
};
use adze_example::fielded_cardinality_contract::{
    grammar as g, list_alternatives as lists, repeated_binding as pair,
};

fn check_schema(doc: &AdzeDocument, ts: &Language) {
    assert_eq!(
        doc.outcome(),
        ParseOutcome::Complete,
        "{}",
        doc.source_text()
    );
    assert_eq!(doc.validate_fields(), Ok(()));
    assert_eq!(doc.validate_children(), Ok(()));
    let lang = doc.language();
    assert_eq!(lang.name(), ts.name);
    for row in expected::check_node_types(lang.name(), &ts.node_types_json()) {
        let owner = lang
            .symbols()
            .iter()
            .find(|s| !s.is_terminal() && s.name() == row.owner)
            .unwrap();
        let fact = lang
            .checked_field_semantics(owner.symbol_id(), row.name)
            .unwrap()
            .unwrap();
        let mut targets: Vec<_> = fact
            .target_kinds
            .iter()
            .map(|&id| {
                let kind = lang.symbol(id).unwrap();
                (kind.name(), kind.is_named())
            })
            .collect();
        targets.sort_unstable();
        assert_eq!(
            (fact.required, fact.multiple, targets.as_slice()),
            (row.required, row.multiple, row.targets),
            "{} {}.{}",
            lang.name(),
            row.owner,
            row.name
        );
    }
}

fn captures<'a>(doc: &'a AdzeDocument, pattern: &str) -> Vec<AdzeNode<'a>> {
    let query = compile_query_for_document(pattern, doc).unwrap();
    let matches = query.matches_document(doc).unwrap();
    let [m] = matches.as_slice() else {
        panic!(
            "expected one match for {pattern} on {:?}",
            doc.source_text()
        )
    };
    m.captures
        .iter()
        .map(|c| doc.tree().node(c.node_id).unwrap())
        .collect()
}

#[test]
fn declared_optional_and_repeated_payloads_reach_checked_queries() {
    let ts = Language::from_generated(
        g::GRAMMAR_NAME,
        &g::LANGUAGE_DESCRIPTOR_V2,
        &g::START_IDENTITY,
    )
    .unwrap();
    for (src, suffix, items) in [
        ("(1)[x]{}", None, vec![]),
        ("(1q)[7]{x}", Some("q"), vec!["x"]),
        ("(1q)[7]{x,7,x}", Some("q"), vec!["x", "7", "x"]),
    ] {
        let doc = g::parse_document(src).unwrap();
        check_schema(&doc, &ts);
        let root = doc.tree().root().child(0).unwrap();
        let typed = g::syntax::Document::try_cast(&doc, root.node_id())
            .unwrap()
            .unwrap();
        let pair = typed.pair().unwrap();
        assert_eq!(pair.first().unwrap().text(), Some("1"));
        assert_eq!(pair.second().and_then(|s| s.text()), suffix);
        let list = typed.list().unwrap();
        let actual = list.item();
        // A comma is a real child. A quantified run stops at it, even
        // though the typed accessor returns every field occurrence.
        let run = captures(&doc, "(List item: (Payload @part)*)");
        assert_eq!(run.len(), usize::from(!items.is_empty()));
        assert_eq!(
            run.first().map(|n| n.node_id()),
            actual.first().map(|n| n.node_id())
        );
        let matches = if items.len() == 3 {
            captures(
                &doc,
                "(List . item: (Payload @part) . item: (Payload @part) . item: (Payload @part) .)",
            )
        } else {
            run
        };
        assert_eq!(actual.len(), items.len());
        assert_eq!(matches.len(), items.len());
        for ((part, node), literal) in actual.iter().zip(matches).zip(items) {
            assert_eq!(node.node_id(), part.node_id());
            assert_eq!(node.utf8_text().unwrap(), literal);
            assert_eq!(node.field_name(), Some("item"));
            assert_eq!(node.parent_id(), Some(list.node_id()));
        }
        assert!(matches!(
            compile_query_for_document("(List item: (Pair))",&doc),
            Err(DocumentQueryError::Query(QueryError::InvalidChild {owner,child})) if owner=="List" && child=="Pair"
        ));
        assert!(matches!(
            compile_query_for_document("(Content value: (Payload @part)*)", &doc),
            Err(DocumentQueryError::Query(QueryError::InvalidQuantifier {
                quantifier: "*",
                ..
            }))
        ));
    }
}

#[test]
fn mandatory_and_optional_item_keep_the_selected_slot() {
    let ts = Language::from_generated(
        pair::GRAMMAR_NAME,
        &pair::LANGUAGE_DESCRIPTOR_V2,
        &pair::START_IDENTITY,
    )
    .unwrap();
    for (src, second) in [("(003)", None), ("(003ab)", Some("ab"))] {
        let doc = pair::parse_document(src).unwrap();
        check_schema(&doc, &ts);
        let expected = pair::Root {
            _open: (),
            first: 3,
            second: second.map(str::to_owned),
            _close: (),
        };
        assert_eq!(pair::parse(src).unwrap(), expected);
        assert_eq!(doc.ast::<pair::Root>().unwrap(), expected);

        // Both item targets are anonymous. Capture their owner and read each edge.
        let nodes = captures(&doc, r#"(Root @row "003")"#);
        let [owner] = nodes.as_slice() else {
            panic!("one row")
        };
        assert_eq!(doc.validate_fields_strict_at(owner.node_id()), Ok(()));
        let raw: Vec<_> = owner
            .child_edges()
            .filter(|e| e.field_name() == Some("item"))
            .map(|e| e.child().unwrap())
            .collect();
        assert_eq!(raw.len(), 1 + usize::from(second.is_some()));
        let typed = pair::syntax::Root::try_cast(&doc, owner.node_id())
            .unwrap()
            .unwrap();
        let digits = typed.item_d();
        let words = typed.item_a_z();
        assert_eq!(digits.len(), 1);
        assert_eq!(digits[0].node_id(), raw[0].node_id());
        assert_eq!(digits[0].text(), Some("003"));
        assert_eq!(raw[0].byte_range(), 1..4);
        assert_eq!(words.len(), usize::from(second.is_some()));
        if let Some(word) = second {
            assert_eq!(words[0].node_id(), raw[1].node_id());
            assert_eq!(words[0].text(), Some(word));
            assert_eq!(raw[1].byte_range(), 4..6);
        }
    }
}

#[test]
fn repeated_alternatives_select_only_their_own_targets() {
    let ts = Language::from_generated(
        lists::GRAMMAR_NAME,
        &lists::LANGUAGE_DESCRIPTOR_V2,
        &lists::START_IDENTITY,
    )
    .unwrap();
    for (src, words, numbers) in [
        ("", vec![], vec![]),
        ("abc", vec!["abc"], vec![]),
        ("a,bb,a", vec!["a", "bb", "a"], vec![]),
        ("03", vec![], vec!["03"]),
        ("3,12,3", vec![], vec!["3", "12", "3"]),
    ] {
        let doc = lists::parse_document(src).unwrap();
        check_schema(&doc, &ts);
        let nodes = captures(&doc, "(Root @row)");
        let [owner] = nodes.as_slice() else {
            panic!("one row")
        };
        assert_eq!(doc.validate_fields_strict_at(owner.node_id()), Ok(()));
        let typed = lists::syntax::Root::try_cast(&doc, owner.node_id())
            .unwrap()
            .unwrap();
        let letters = typed.value_a_z();
        let digits = typed.value_0_9();
        assert_eq!(
            letters
                .iter()
                .map(|x| x.text().unwrap())
                .collect::<Vec<_>>(),
            words
        );
        assert_eq!(
            digits.iter().map(|x| x.text().unwrap()).collect::<Vec<_>>(),
            numbers
        );

        // The first and last tokens can have equal text. Check their identities
        // and individual byte ranges before and after the comma as well.
        let ids = letters
            .iter()
            .map(|n| n.node_id())
            .chain(digits.iter().map(|n| n.node_id()))
            .collect::<Vec<_>>();
        let slots = owner
            .child_edges()
            .filter(|edge| edge.field_name() == Some("value"))
            .map(|edge| edge.child().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(slots.iter().map(|n| n.node_id()).collect::<Vec<_>>(), ids);
        let mut start = 0;
        for (slot, text) in slots.iter().zip(words.iter().chain(&numbers)) {
            assert_eq!(slot.byte_range(), start..start + text.len());
            start += text.len() + 1;
        }
    }
}
