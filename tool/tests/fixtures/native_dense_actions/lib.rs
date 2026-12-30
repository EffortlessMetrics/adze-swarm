use adze::document::ParseOutcome;
use adze::pure_parser::{Parser, TSLanguage};
use adze_glr_core::Action;
use adze_ir::{FieldId, ProductionId, RuleId, SymbolId};
use std::collections::BTreeSet;
mod shared_patterns {
    include!("shared_patterns.rs");
}
mod field_labels {
    include!("field_labels.rs");
}
mod source_file_root {
    include!("source_file_root.rs");
}
mod words {
    include!("words.rs");
}
mod optional_list_cases {
    include!("optional_lists.rs");

    #[test]
    fn a_document_gives_the_same_optional_lists() {
        for (source, parts) in optional_list_tests::LISTS {
            let document = optional_lists::parse_document(source).unwrap();
            let value = document.ast::<optional_lists::Lists>().unwrap();
            assert_eq!(value, optional_list_tests::lists(parts), "{source}");
        }
        for (source, expected) in optional_list_tests::variants() {
            let document = optional_list_variants::parse_document(source).unwrap();
            let value = document.ast::<optional_list_variants::Item>().unwrap();
            assert_eq!(value, expected, "{source}");
        }
    }

    // One absent list must not hide the fields beside it.
    fn assert_field(document: &adze::document::AdzeDocument, kind: &str, name: &str, text: &str) {
        let source = document.tree().root().utf8_text().unwrap();
        let mut owner = document.tree().root();
        while owner.kind_name() != Some(kind) {
            owner = owner.child(0).unwrap();
        }
        let expected: Vec<_> = text.chars().map(String::from).collect();
        document.validate_fields_strict_at(owner.node_id()).unwrap();
        let view = document
            .field_projection_view(owner.node_id(), &[name])
            .unwrap();
        let selected: Vec<_> = view
            .nodes(name)
            .map(|target| document.tree().node(target.node_id()).unwrap())
            .map(|node| node.utf8_text().unwrap())
            .collect();
        assert_eq!(selected, expected, "{source}: {name}");
        #[cfg(feature = "query")]
        {
            let query = format!("({kind} {name}: _ @hit)");
            let query = adze::query::compile_query_for_document(&query, document).unwrap();
            let found: Vec<_> = query
                .matches_document(document)
                .unwrap()
                .iter()
                .flat_map(|found| &found.captures)
                .map(|hit| document.tree().node(hit.node_id).unwrap())
                .map(|node| node.utf8_text().unwrap())
                .collect();
            assert_eq!(found, expected, "{source}: query for {name}");
        }
    }

    #[test]
    fn an_absent_list_leaves_the_fields_of_its_siblings_available() {
        for (source, parts) in optional_list_tests::LISTS {
            let document = optional_lists::parse_document(source).unwrap();
            for (name, text) in ["plain", "delimited", "non_empty", "tokens"]
                .into_iter()
                .zip(parts)
            {
                assert_field(&document, "Lists", name, text);
            }
            let mut owner = document.tree().root();
            while owner.kind_name() != Some("Lists") {
                owner = owner.child(0).unwrap();
            }
            let lists = optional_lists::syntax::Lists::cast(&document, owner.node_id()).unwrap();
            let counts = [
                lists.plain().len(),
                lists.delimited().len(),
                lists.non_empty().len(),
                lists.tokens().len(),
            ];
            assert_eq!(counts, parts.map(str::len), "{source}");
        }
        for (source, _) in optional_list_tests::variants() {
            let document = optional_list_variants::parse_document(source).unwrap();
            let digits: String = source.chars().filter(char::is_ascii_digit).collect();
            match source.as_bytes()[0] {
                b'n' => assert_field(&document, "Item", "words", &digits),
                b't' => assert_field(&document, "Item", "Item_Tuple_1", &digits),
                _ => assert_field(&document, "Item", "part", &(digits + "?")),
            }
        }
    }
}
mod typed_shapes {
    include!("typed_shapes.rs");
}
mod optional_elements {
    include!("optional_elements.rs");
}
mod alternatives {
    include!("alternatives.rs");
}
mod constructor_shapes {
    include!("constructor_shapes.rs");
}
include!("mixed.rs");
include!("mixed_terminals.rs");
macro_rules! generated {
    ($name:ident) => {
        mod $name {
            include!(concat!(
                env!("OUT_DIR"),
                "/grammar_",
                stringify!($name),
                "/parser_",
                stringify!($name),
                ".rs"
            ));
            pub(super) fn action_records() -> Vec<adze::pure_parser::TSParseAction> {
                PARSE_ACTIONS.to_vec()
            }
        }
    };
}
generated!(dense);
generated!(dense_super);
generated!(paired_super);
#[cfg(feature = "glr")]
generated!(dense_super_glr);
#[cfg(feature = "glr")]
generated!(paired_super_glr);
#[cfg(feature = "glr")]
generated!(paired_siblings);
generated!(dense_siblings);
generated!(dense_super_many);
#[cfg(feature = "glr")]
generated!(paired_super_many);
generated!(dense_super_optional);
generated!(dense_super_plus);
#[cfg(feature = "glr")]
generated!(paired_super_optional);
#[cfg(feature = "glr")]
generated!(paired_super_plus);
generated!(dense_hoisted);
#[cfg(feature = "glr")]
generated!(paired_hoisted);
generated!(scanner_super);
generated!(dense_compound);
generated!(dense_nested);
generated!(dense_anonymous);
generated!(dense_optional_pair);
#[cfg(feature = "glr")]
generated!(paired_optional_pair);
#[cfg(not(feature = "glr"))]
generated!(overlap);
#[cfg(not(feature = "glr"))]
generated!(wrapped_overlap);
generated!(dense_optional_direct);
#[cfg(feature = "glr")]
generated!(paired_optional_direct);
generated!(dense_plus_direct);
#[cfg(feature = "glr")]
generated!(paired_plus_direct);
generated!(dense_star_direct);
#[cfg(feature = "glr")]
generated!(paired_star_direct);
generated!(dense_choice_direct);
#[cfg(feature = "glr")]
generated!(paired_choice_direct);
generated!(dense_sequence_direct);
#[cfg(feature = "glr")]
generated!(paired_sequence_direct);
#[cfg(feature = "glr")]
generated!(paired_anonymous);
#[cfg(feature = "glr")]
generated!(paired_nested);
#[cfg(feature = "glr")]
generated!(paired_compound);
mod visibility;
generated!(paired);
generated!(dense_rev);
generated!(paired_rev);
generated!(dense_comment);
generated!(paired_comment);
generated!(dense_relation);
generated!(paired_relation);
generated!(dense_origin);
generated!(paired_origin);
generated!(dense_bound);
generated!(paired_bound);
generated!(dense_external);
generated!(paired_external);
generated!(dense_wrapped);
generated!(paired_wrapped);
generated!(dense_handoff);
generated!(paired_handoff);
generated!(dense_shadow);
generated!(paired_shadow);
generated!(dense_shadow_extra);
generated!(paired_shadow_extra);
generated!(dense_shadow_reserved);
generated!(paired_shadow_reserved);
generated!(dense_slots);
generated!(paired_slots);
generated!(dense_zero);
generated!(paired_zero);
generated!(dense_zero_start);
generated!(paired_zero_start);
generated!(dense_zero_conflict);
generated!(paired_zero_conflict);
generated!(dense_zero_start_conflict);
generated!(paired_zero_start_conflict);
generated!(dense_near);
generated!(paired_near);
generated!(dense_far);
generated!(paired_far);
generated!(dense_same);
generated!(paired_same);
generated!(dense_empty_list);
generated!(paired_empty_list);
generated!(dense_suffix);
generated!(paired_suffix);
generated!(dense_ranked);
generated!(paired_ranked);
generated!(dense_nested_suffix);
generated!(paired_nested_suffix);
generated!(dense_named_suffix);
generated!(paired_named_suffix);
generated!(dense_outer_suffix);
generated!(paired_outer_suffix);
generated!(dense_token_suffix);
generated!(paired_token_suffix);
generated!(dense_immediate_suffix);
generated!(paired_immediate_suffix);
generated!(dense_unit);
generated!(paired_unit);
generated!(dense_only);
generated!(paired_only);
generated!(dense_stronger);
generated!(paired_stronger);
generated!(dense_nested_unit);
generated!(paired_nested_unit);
generated!(dense_overloaded);
generated!(paired_overloaded);
generated!(dense_indirect);
generated!(paired_indirect);
generated!(dense_direct);
generated!(paired_direct);
generated!(dense_direct_helper);
generated!(paired_direct_helper);
generated!(dense_whole);
generated!(paired_whole);
generated!(dense_outer);
generated!(paired_outer);
generated!(dense_related);
generated!(paired_related);

#[test]
fn test_ranked_single_fields_compete_at_the_completed_rule() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    macro_rules! case {
        ($grammar:ident, $field:literal, $input:literal) => {
            (
                stringify!($grammar),
                &$grammar::START_IDENTITY,
                $grammar::parse_document as Parse,
                $field,
                $input,
            )
        };
    }
    for (name, identity, parse, field, input) in [
        case!(dense_unit, "v", "x"),
        case!(paired_unit, "v", "x"),
        case!(dense_only, "v", "x"),
        case!(paired_only, "v", "x"),
        case!(dense_stronger, "other", "x"),
        case!(paired_stronger, "other", "x"),
        case!(dense_nested_unit, "v", "[x]"),
        case!(paired_nested_unit, "v", "[x]"),
        case!(dense_overloaded, "high", "x"),
        case!(paired_overloaded, "high", "x"),
        case!(dense_indirect, "high", "x"),
        case!(paired_indirect, "high", "x"),
        case!(dense_direct, "high", "x"),
        case!(paired_direct, "high", "x"),
        case!(dense_direct_helper, "high", "x"),
        case!(paired_direct_helper, "high", "x"),
        case!(dense_whole, "high", "x"),
        case!(paired_whole, "high", "x"),
        case!(dense_outer, "high", "x"),
        case!(paired_outer, "high", "x"),
        case!(dense_related, "high", "x"),
        case!(paired_related, "high", "x"),
    ] {
        let language = identity.language;
        let table = identity.decode_for(language).unwrap();
        assert_eq!(
            table
                .action_table
                .iter()
                .flatten()
                .filter(|cell| cell.len() > 1)
                .count(),
            0,
            "{name}"
        );
        assert_eq!(
            engine_dispatch_for_language(language),
            EngineDispatch::DeterministicLr,
            "{name}"
        );
        let document = parse(input).unwrap();
        assert_eq!(
            document.outcome(),
            ParseOutcome::Complete,
            "{name} {:?}",
            document.diagnostics()
        );
        let root = document.tree().root();
        assert_eq!(root.child_count(), input.len());
        let offset = input.find('x').unwrap();
        let selected = root.child(offset).unwrap();
        assert_eq!(selected.child_count(), 0, "{name}");
        assert_eq!(selected.field_name(), Some(field), "{name}");
        assert_eq!(selected.byte_range(), offset..offset + 1);
        assert_eq!(selected.utf8_text().unwrap(), "x");
        assert_eq!(
            document.ast::<Leaves>().unwrap(),
            Leaves(input.chars().map(|c| c.to_string()).collect())
        );
    }
    for parse in [
        dense_whole::parse_document as Parse,
        paired_whole::parse_document,
        dense_outer::parse_document,
        paired_outer::parse_document,
        dense_related::parse_document,
        paired_related::parse_document,
    ] {
        let document = parse("!x").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert_eq!(document.tree().root().byte_range(), 0..2);
        assert_eq!(
            document.ast::<Leaves>().unwrap(),
            Leaves(vec!["!".into(), "x".into()])
        );
    }
}

#[test]
fn test_later_suffix_distinguishes_equal_wrappers_without_an_early_reduction() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    macro_rules! case {
        ($grammar:ident, $prefix:literal, $both_fields:literal) => {
            (
                stringify!($grammar),
                &$grammar::START_IDENTITY,
                $grammar::parse_document as Parse,
                $prefix,
                $both_fields,
            )
        };
    }
    for (name, identity, parse, prefix, both_fields) in [
        case!(dense_suffix, "x", true),
        case!(paired_suffix, "x", true),
        case!(dense_ranked, "x", false),
        case!(paired_ranked, "x", false),
        case!(dense_nested_suffix, "x", false),
        case!(paired_nested_suffix, "x", false),
        case!(dense_named_suffix, "x", false),
        case!(paired_named_suffix, "x", false),
        case!(dense_outer_suffix, "x", false),
        case!(paired_outer_suffix, "x", false),
        case!(dense_token_suffix, "xy", false),
        case!(paired_token_suffix, "xy", false),
        case!(dense_immediate_suffix, "xy", false),
        case!(paired_immediate_suffix, "xy", false),
    ] {
        let language = identity.language;
        let table = identity.decode_for(language).unwrap();
        let conflicts = table
            .action_table
            .iter()
            .flatten()
            .filter(|cell| cell.len() > 1)
            .count();
        let inputs = ["a", "b"].map(|suffix| format!("{prefix}:{suffix}"));
        let documents = inputs.each_ref().map(|text| parse(text).unwrap());
        let outcomes = documents.each_ref().map(|d| d.outcome());
        assert_eq!(
            outcomes,
            [ParseOutcome::Complete; 2],
            "{name}, {conflicts} conflict cells"
        );
        assert_eq!(conflicts, 0);
        assert_eq!(
            engine_dispatch_for_language(language),
            EngineDispatch::DeterministicLr
        );
        for (document, text) in documents.iter().zip(&inputs) {
            let root = document.tree().root();
            assert_eq!(root.byte_range(), 0..text.len());
            let mut first = root;
            while let Some(child) = first.child(0) {
                first = child;
            }
            assert_eq!(
                first.field_name(),
                (both_fields || text.ends_with(":a")).then_some("v"),
                "{name} {text}"
            );
            assert_eq!(first.byte_range(), 0..prefix.len());
            let mut last = root;
            while last.child_count() > 0 {
                last = last.child(last.child_count() - 1).unwrap();
            }
            assert_eq!(last.byte_range(), prefix.len() + 1..text.len());
            let leaves = Leaves(vec![
                prefix.to_owned(),
                ":".to_owned(),
                text[prefix.len() + 1..].to_owned(),
            ]);
            assert_eq!(document.ast::<Leaves>().unwrap(), leaves);
            assert_eq!(
                adze::__private::parse_with_identity::<Leaves>(text, language, Some(identity))
                    .unwrap(),
                leaves
            );
        }
        assert_ne!(
            parse(&format!("{prefix}:c")).unwrap().outcome(),
            ParseOutcome::Complete
        );
    }
}

#[test]
#[cfg(feature = "glr")]
fn test_empty_list_reduction_is_needed_for_the_required_tail() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    for (identity, parse) in [
        (
            &dense_empty_list::START_IDENTITY,
            dense_empty_list::parse_document as Parse,
        ),
        (
            &paired_empty_list::START_IDENTITY,
            paired_empty_list::parse_document,
        ),
    ] {
        let language = identity.language;
        let table = identity.decode_for(language).unwrap();
        let cell = &table.action_table[0][1];
        assert!(matches!(cell.first(), Some(Action::Shift(_))), "{cell:?}");
        assert!(
            cell.iter().any(|a| matches!(
                a, Action::Reduce(rule) if table.rules[usize::from(rule.0)].rhs_len == 0
            )),
            "missing empty list: {cell:?}"
        );
        assert_eq!(
            engine_dispatch_for_language(language),
            EngineDispatch::StreamingGlr
        );
        for text in ["x", "xx"] {
            let document = parse(text).unwrap();
            assert_eq!(document.outcome(), ParseOutcome::Complete, "{text:?}");
            let root = document.tree().root();
            assert_eq!(root.child_count(), 2);
            let split = text.len() - 1;
            let list = root.child(0).unwrap();
            assert_eq!(
                (list.kind_name(), list.byte_range(), list.child_count()),
                (Some("item_vec_contents"), 0..split, split)
            );
            assert_eq!(root.child(1).unwrap().byte_range(), split..text.len());
            let expected = Leaves(vec!["x".to_owned(); text.len()]);
            assert_eq!(document.ast::<Leaves>().unwrap(), expected);
            assert_eq!(
                adze::__private::parse_with_identity::<Leaves>(text, language, Some(identity))
                    .unwrap(),
                expected
            );
        }
        for text in ["", "xxx", "xλ"] {
            assert_ne!(parse(text).unwrap().outcome(), ParseOutcome::Complete);
            assert!(
                adze::__private::parse_with_identity::<Leaves>(text, language, Some(identity))
                    .is_err()
            );
        }
    }
}

#[derive(Debug, PartialEq)]
struct Leaves(Vec<String>);
impl adze::Extract<Leaves> for Leaves {
    type LeafFn = ();
    fn extract(
        node: Option<&adze::pure_parser::ParsedNode>,
        source: &[u8],
        _: usize,
        _: Option<&()>,
    ) -> Self {
        let mut stack = vec![node.unwrap()];
        let mut spelling = Vec::new();
        let mut offset = 0;
        while let Some(next) = stack.pop() {
            assert!(!next.has_error());
            if next.child_count() == 0 {
                if next.start_byte() == next.end_byte() {
                    assert_eq!(next.kind(), "item_vec_contents");
                    continue;
                }
                let leaf = next.utf8_text(source).unwrap();
                assert_eq!(
                    next.start_byte()..next.end_byte(),
                    offset..offset + leaf.len()
                );
                offset += leaf.len();
                spelling.push(leaf.to_owned());
            } else {
                stack.extend(next.children().iter().rev());
            }
        }
        Self(spelling)
    }
}

#[test]
fn test_list_starters_cannot_erase_an_unrelated_reduction() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    let mut lost = Vec::new();
    for (name, identity, parse, x, start) in [
        (
            "dense_near",
            &dense_near::START_IDENTITY,
            dense_near::parse_document as Parse,
            0,
            "zz",
        ),
        (
            "paired_near",
            &paired_near::START_IDENTITY,
            paired_near::parse_document,
            0,
            "zz",
        ),
        (
            "dense_far",
            &dense_far::START_IDENTITY,
            dense_far::parse_document,
            0,
            "zz",
        ),
        (
            "paired_far",
            &paired_far::START_IDENTITY,
            paired_far::parse_document,
            0,
            "zz",
        ),
        (
            "dense_same",
            &dense_same::START_IDENTITY,
            dense_same::parse_document,
            1,
            "xx",
        ),
        (
            "paired_same",
            &paired_same::START_IDENTITY,
            paired_same::parse_document,
            1,
            "xx",
        ),
    ] {
        let language = identity.language;
        let table = identity.decode_for(language).unwrap();
        let column = table.symbol_to_index[&SymbolId(x)];
        assert_eq!(column, 1);
        let conflict = table.action_table.iter().any(|row| {
            matches!(row[column].first(), Some(Action::Shift(_))) && row[column].iter().any(|a| {
                matches!(
                    a, Action::Reduce(rule) if table.rules[usize::from(rule.0)].lhs == SymbolId(11)
                )
            })
        });
        let route = engine_dispatch_for_language(language);
        let direct = |source| {
            adze::__private::parse_with_identity::<Leaves>(source, language, Some(identity))
        };
        if !conflict {
            lost.push((
                name,
                route,
                direct("yxz").is_ok(),
                parse("yxz").unwrap().outcome(),
            ));
            continue;
        }
        let glr = cfg!(feature = "glr");
        assert_eq!(
            route,
            if glr {
                EngineDispatch::StreamingGlr
            } else {
                EngineDispatch::DeterministicLr
            }
        );
        for text in ["yx", start, "yxz"] {
            let document = parse(text).unwrap();
            if !glr && text == "yxz" {
                assert_ne!(document.outcome(), ParseOutcome::Complete);
                assert!(direct(text).is_err());
                continue;
            }
            assert_eq!(document.outcome(), ParseOutcome::Complete, "{name} {text}");
            let expected = Leaves(text.chars().map(|c| c.to_string()).collect());
            assert_eq!(direct(text).unwrap(), expected);
            assert_eq!(document.ast::<Leaves>().unwrap(), expected);
        }
        for text in ["y", "yxλ", "yxzz"] {
            assert!(direct(text).is_err(), "{name} {text}");
            assert_ne!(parse(text).unwrap().outcome(), ParseOutcome::Complete);
        }
    }
    assert!(
        lost.is_empty(),
        "lost prefix branch (grammar, engine, yxz typed, document): {lost:?}"
    );
}

#[derive(Debug, PartialEq)]
struct Number(u32);
impl adze::Extract<Number> for Number {
    type LeafFn = ();
    fn extract(
        node: Option<&adze::pure_parser::ParsedNode>,
        source: &[u8],
        _: usize,
        _: Option<&()>,
    ) -> Self {
        let mut leaf = node.expect("number root");
        assert!(!leaf.has_error());
        while leaf.child_count() != 0 {
            assert_eq!(leaf.child_count(), 1);
            leaf = leaf.child(0).unwrap();
        }
        assert_eq!(
            (leaf.kind(), leaf.start_byte(), leaf.end_byte()),
            ("number", 0, source.len())
        );
        assert!(!leaf.is_error());
        Self(leaf.utf8_text(source).unwrap().parse().unwrap())
    }
}

#[test]
#[cfg(feature = "glr")]
fn test_streaming_preserves_public_zero_in_both_layouts() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    for (identity, parse, root_id, token_id) in [
        (
            &dense_zero_conflict::START_IDENTITY,
            dense_zero_conflict::parse_document as Parse,
            3,
            0,
        ),
        (
            &paired_zero_conflict::START_IDENTITY,
            paired_zero_conflict::parse_document,
            3,
            0,
        ),
        (
            &dense_zero_start_conflict::START_IDENTITY,
            dense_zero_start_conflict::parse_document,
            0,
            3,
        ),
        (
            &paired_zero_start_conflict::START_IDENTITY,
            paired_zero_start_conflict::parse_document,
            0,
            3,
        ),
    ] {
        let language = identity.language;
        assert_eq!(
            engine_dispatch_for_language(language),
            EngineDispatch::StreamingGlr
        );
        let direct = |source| {
            adze::__private::parse_with_identity::<Number>(source, language, Some(identity))
        };
        let table = identity.decode_for(language).unwrap();
        assert_ne!(table.eof_symbol, SymbolId(0));
        for (source, span) in [("", 0..0), ("2λ", 1..3), ("2\0", 1..2)] {
            assert_eq!(direct(source).unwrap_err()[0].byte_span(), span);
            let rejected = parse(source).unwrap();
            assert_ne!(rejected.outcome(), ParseOutcome::Complete);
            assert_eq!(rejected.diagnostics()[0].byte_span(), span);
            assert!(rejected.ast::<Number>().is_err());
            let root = rejected.tree().root();
            assert_eq!(root.grammar_id(), SymbolId(root_id));
            assert!(root.has_error() && !root.is_error());
            let mut stack = vec![root];
            while let Some(node) = stack.pop() {
                if node.is_error() {
                    assert_eq!(node.grammar_id(), table.eof_symbol);
                    assert_ne!(node.kind_name(), Some("number"));
                }
                for index in 0..node.child_count() {
                    stack.push(node.child(index).unwrap());
                }
            }
        }
        let document = parse("23").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.ast::<Number>().unwrap(), Number(23));
        assert_eq!(direct("23").unwrap(), Number(23));
        let mut node = document.tree().root();
        assert_eq!(node.grammar_id(), SymbolId(root_id));
        assert_eq!(node.kind_name(), Some("root"));
        while node.child_count() != 0 {
            assert!(!node.has_error() && !node.is_error());
            assert_eq!(node.child_count(), 1);
            node = node.child(0).unwrap();
        }
        assert_eq!(
            (node.grammar_id(), node.byte_range()),
            (SymbolId(token_id), 0..2)
        );
        assert_eq!(node.kind_name(), Some("number"));
        assert!(!node.has_error() && !node.is_error());
    }
}

#[test]
fn test_public_zero_is_distinct_from_the_eof_column() {
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    for (identity, parse, root_id, token_id) in [
        (
            &dense_zero::START_IDENTITY,
            dense_zero::parse_document as Parse,
            3,
            0,
        ),
        (
            &paired_zero::START_IDENTITY,
            paired_zero::parse_document,
            3,
            0,
        ),
        (
            &dense_zero_start::START_IDENTITY,
            dense_zero_start::parse_document,
            0,
            3,
        ),
        (
            &paired_zero_start::START_IDENTITY,
            paired_zero_start::parse_document,
            0,
            3,
        ),
    ] {
        let table = identity.decode_for(identity.language).unwrap();
        assert_eq!(table.start_symbol, SymbolId(root_id));
        assert_eq!(table.symbol_to_index[&table.eof_symbol], 0);
        assert_eq!(table.symbol_to_index[&SymbolId(token_id)], 1);
        assert_eq!(table.symbol_to_index[&SymbolId(root_id)], 2);
        assert_eq!(table.symbol_to_index.len(), 3);
        assert_eq!(
            table.index_to_symbol,
            [table.eof_symbol, SymbolId(token_id), SymbolId(root_id)]
        );
        assert_ne!(table.eof_symbol, SymbolId(0));
        let direct = |source| {
            adze::__private::parse_with_identity::<Number>(
                source,
                identity.language,
                Some(identity),
            )
        };
        let mut parser = Parser::new();
        parser.set_language(identity.language).unwrap();
        for (source, span) in [("", 0..0), ("2λ", 1..3), ("2\0", 1..2)] {
            assert!(!parser.parse_string(source).errors.is_empty(), "{source:?}");
            let invalid = parse(source).unwrap();
            assert_ne!(invalid.outcome(), ParseOutcome::Complete, "{source:?}");
            assert_eq!(invalid.diagnostics()[0].byte_span(), span);
            assert_eq!(direct(source).unwrap_err()[0].byte_span(), span);
            assert!(invalid.ast::<Number>().is_err());
            let root = invalid.tree().root();
            assert_eq!(root.grammar_id(), SymbolId(root_id));
            assert!(root.has_error());
            assert!(!root.is_error());
            for node in (0..root.child_count()).filter_map(|i| root.child(i)) {
                if node.is_error() {
                    assert_eq!(node.grammar_id(), table.eof_symbol);
                    assert_ne!(node.kind_name(), Some("number"));
                }
            }
        }
        let raw = parser.parse_string("23");
        assert!(raw.errors.is_empty(), "{:?}", raw.errors);
        let document = parse("23").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        assert_eq!(direct("23").unwrap(), Number(23));
        assert_eq!(document.ast::<Number>().unwrap(), Number(23));
        let root = document.tree().root();
        assert_eq!(root.grammar_id(), SymbolId(root_id));
        assert_eq!(root.kind_name(), Some("root"));
        assert!(!root.has_error() && !root.is_error());
        let token = root.child(0).unwrap();
        assert_eq!(token.kind_name(), Some("number"));
        assert!(!token.has_error() && !token.is_error());
        assert_eq!(
            (token.grammar_id(), token.byte_range()),
            (SymbolId(token_id), 0..2)
        );
    }
}

#[test]
fn test_mixed_scanner_uses_the_required_token_once() {
    use adze::lex::TsLexer;
    use core::ffi::c_void;
    unsafe extern "C" fn scan(_: *mut c_void, ptr: *mut c_void, valid: *const bool) -> bool {
        let lexer = ptr.cast::<TsLexer>();
        // SAFETY: the generated language has two scanner slots. The parser
        // lends a live lexer and a one-based mask for the duration of scan.
        unsafe {
            let slot = match ((*lexer).lookahead)(lexer) {
                c if c == u32::from(b'x') => 1,
                c if c == u32::from(b'#') => 2,
                _ => return false,
            };
            if !*valid.add(slot) {
                return false;
            }
            ((*lexer).advance)(lexer, false);
            ((*lexer).mark_end)(lexer);
            (*lexer).result_symbol = slot as u16;
        }
        true
    }
    for generated in [&dense_slots::LANGUAGE, &paired_slots::LANGUAGE] {
        let mut language = *generated;
        assert_eq!(language.external_token_count, 2);
        // SAFETY: there is a generated lex mode for the initial state.
        assert_eq!(unsafe { (*language.lex_modes).external_lex_state }, 3);
        let table = adze::decoder::decode_parse_table(generated);
        let slots = &table.grammar.externals;
        assert_eq!((&*slots[0].name, &*slots[1].name), ("required", "trivia"));
        let symbol =
            |idx: usize| u16::try_from(table.symbol_to_index[&slots[idx].symbol_id]).unwrap();
        language.external_scanner.symbol_map =
            Box::leak(Box::new([0, symbol(0), symbol(1)])).as_ptr();
        language.external_scanner.scan = Some(scan);
        let mut parser = Parser::new();
        parser.set_language(Box::leak(Box::new(language))).unwrap();
        for input in ["xa", "#x#a#", "##xa#", "x##a"] {
            let result = parser.parse_string(input);
            assert!(result.errors.is_empty(), "{input:?} {:?}", result.errors);
            let root = result.root.unwrap();
            assert_eq!((root.start_byte(), root.end_byte()), (0, input.len()));
            let required = root
                .children()
                .iter()
                .filter(|c| c.symbol() == symbol(0))
                .map(|c| (c.start_byte(), c.end_byte()))
                .collect::<Vec<_>>();
            let start = input.find('x').unwrap();
            assert_eq!(required, [(start, start + 1)]);
        }
        for invalid in ["a", "#a", "#xxa#", "#x#"] {
            assert!(
                !parser.parse_string(invalid).errors.is_empty(),
                "{invalid:?}"
            );
        }
        assert!(parser.parse_string("#xa#").errors.is_empty());
    }
}

#[test]
fn test_lr_external_terminals_are_action_columns() {
    use adze::lex::TsLexer;
    use adze::pure_parser::TSLexState;
    use core::ffi::c_void;

    // This controlled callback selects a known column. The fixture has
    // generated masks. No scanner is registered, so its hook declines.
    unsafe extern "C" fn handoff(state: *mut c_void, _: TSLexState) -> bool {
        let lexer = state.cast::<TsLexer>();
        // SAFETY: the parser supplies a live TsLexer until this call ends.
        unsafe {
            if ((*lexer).lookahead)(lexer) != u32::from(b'x') {
                return false;
            }
            ((*lexer).advance)(lexer, false);
            ((*lexer).mark_end)(lexer);
            (*lexer).result_symbol = 1;
        }
        true
    }
    for generated in [&dense_handoff::LANGUAGE, &paired_handoff::LANGUAGE] {
        assert_eq!(
            (generated.token_count, generated.external_token_count),
            (1, 1)
        );
        assert!(generated.external_scanner.scan.is_some());
        let table = adze::decoder::decode_parse_table(generated);
        assert!(matches!(&table.action_table[0][1][..], [Action::Shift(_)]));
        let mut language = *generated;
        language.lex_fn = Some(handoff);
        let mut parser = Parser::new();
        parser.set_language(Box::leak(Box::new(language))).unwrap();
        assert_eq!(parser.parse_string("").errors[0].expected, [1]);
        let parsed = parser.parse_string("x");
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        assert_eq!(parsed.root.unwrap().end_byte(), 1);
        assert!(!parser.parse_string("x@").errors.is_empty());
    }
}

#[test]
fn test_shadowed_scanner_keeps_one_visible_item_rule() {
    for document in [
        dense_shadow::parse_document("a").unwrap(),
        paired_shadow::parse_document("a").unwrap(),
    ] {
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        let root = document.tree().root();
        let child = root.child(0).unwrap();
        assert_eq!(child.grammar_name(), Some("item"));
        assert_eq!(child.utf8_text().unwrap(), "a");
        let items: Vec<_> = document
            .language()
            .symbols()
            .iter()
            .filter(|k| k.name() == "item" && k.is_visible() && k.is_named())
            .map(|k| k.symbol_id())
            .collect();
        assert_eq!(items, [child.grammar_id()]);
    }
}

#[test]
fn test_lr_stateless_scanner_extra_skips_in_both_layouts() {
    use adze::lex::TsLexer;
    use core::ffi::c_void;

    unsafe extern "C" fn scan(_: *mut c_void, ptr: *mut c_void, valid: *const bool) -> bool {
        let lexer = ptr.cast::<TsLexer>();
        // SAFETY: this language has a one-based mask with one external
        // token, and the parser lends a live TsLexer for this call.
        unsafe {
            if !*valid.add(1) || ((*lexer).lookahead)(lexer) != u32::from(b'#') {
                return false;
            }
            ((*lexer).advance)(lexer, false);
            ((*lexer).mark_end)(lexer);
            (*lexer).result_symbol = 1;
        }
        true
    }
    let single = ["#a", "a#", "#a#", "a"];
    let sequence = ["#ab", "ab#", "#ab#", "ab", "a#b"];
    for (generated, inputs) in [
        (&dense_external::LANGUAGE, single.as_slice()),
        (&paired_external::LANGUAGE, &single),
        (&dense_wrapped::LANGUAGE, &single),
        (&paired_wrapped::LANGUAGE, &single),
        (&dense_shadow_extra::LANGUAGE, &sequence),
        (&paired_shadow_extra::LANGUAGE, &sequence),
        (&dense_shadow_reserved::LANGUAGE, &sequence),
        (&paired_shadow_reserved::LANGUAGE, &sequence),
    ] {
        assert_eq!(generated.external_token_count, 1);
        let mut language = *generated;
        for i in 0..language.state_count as usize {
            // SAFETY: the generated module declares one mode per state.
            let mode = unsafe { *language.lex_modes.add(i) };
            assert_eq!(mode.external_lex_state, 1, "state {i}");
        }
        let symbol = u16::try_from(language.token_count).unwrap();
        language.external_scanner.symbol_map = Box::leak(Box::new([0, symbol])).as_ptr();
        language.external_scanner.scan = Some(scan);
        let mut parser = Parser::new();
        parser.set_language(Box::leak(Box::new(language))).unwrap();
        for &input in inputs {
            let result = parser.parse_string(input);
            assert!(result.errors.is_empty(), "{input:?} {:?}", result.errors);
            let root = result.root.unwrap();
            assert_eq!((root.start_byte(), root.end_byte()), (0, input.len()));
        }
        assert!(!parser.parse_string("#@").errors.is_empty());
    }
}

#[test]
fn test_declared_external_extra_keeps_its_state_zero_loop() {
    for lang in [
        &dense_external::LANGUAGE,
        &paired_external::LANGUAGE,
        &dense_wrapped::LANGUAGE,
        &paired_wrapped::LANGUAGE,
    ] {
        let table = adze::decoder::decode_parse_table(lang);
        assert_eq!(table.grammar.externals.len(), 1);
        let token = &table.grammar.externals[0];
        let column = table.symbol_to_index[&token.symbol_id];
        assert_eq!(token.name, "trivia");
        assert_eq!(table.extras, [token.symbol_id]);
        assert!(table.symbol_metadata[column].is_extra);
        assert!(table.symbol_metadata[column].is_terminal);
        for (state, row) in table.action_table.iter().enumerate() {
            assert_eq!(row[column], [Action::Shift(adze_ir::StateId(state as u16))]);
        }
    }
}

#[test]
fn test_declared_nonterminal_extra_is_not_a_goto_overwrite() {
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    let dense = adze::decoder::decode_parse_table(&dense_comment::LANGUAGE);
    let pairs = adze::decoder::decode_parse_table(&paired_comment::LANGUAGE);
    assert_eq!(dense.goto_table, pairs.goto_table);
    assert_eq!(dense.action_table, pairs.action_table);
    assert_eq!(dense.extras, pairs.extras);
    assert!(!dense.extras.is_empty());
    for (lang, parse) in [
        (
            &paired_comment::LANGUAGE,
            paired_comment::parse_document as Parse,
        ),
        (&dense_comment::LANGUAGE, dense_comment::parse_document),
        (&paired_relation::LANGUAGE, paired_relation::parse_document),
        (&dense_relation::LANGUAGE, dense_relation::parse_document),
    ] {
        let mut parser = Parser::new();
        parser.set_language(lang).unwrap();
        for input in ["a", " a ", "a  "] {
            let raw = parser.parse_string(input);
            assert!(raw.errors.is_empty(), "{input:?} {:?}", raw.errors);
            let doc = parse(input).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Complete);
            assert_eq!(doc.source_bytes(), input.as_bytes());
        }
        assert_ne!(parse("a @").unwrap().outcome(), ParseOutcome::Complete);
    }
}

#[test]
fn test_generated_identity_requires_total_rule_map() {
    use adze::generated_identity::NativeIdentityError;
    static OUT_OF_RANGE: [u16; 4] = [9, 9, 5, 10];
    for mut identity in [dense::START_IDENTITY, paired::START_IDENTITY] {
        let original = identity.language;
        for map in [std::ptr::null(), OUT_OF_RANGE.as_ptr()] {
            let lang = Box::leak(Box::new(TSLanguage {
                production_id_map: map,
                ..*original
            }));
            identity.language = lang;
            assert_eq!(
                identity.validate_for(lang),
                Err(NativeIdentityError::InvalidPublicMap)
            );
            assert!(identity.decode_for(lang).is_err());
        }
    }
}

#[test]
fn test_dense_malformed_records_do_not_dispatch() {
    use adze::ts_format::TSActionTag;
    let records = dense::action_records();
    let index = records
        .iter()
        .position(|record| record.action_type == TSActionTag::Reduce as u8 && record.symbol == 2)
        .unwrap();
    let lang = &dense::LANGUAGE;
    let has_rule = |lang| {
        adze::decoder::decode_parse_table(lang)
            .action_table
            .iter()
            .flatten()
            .flatten()
            .any(|action| *action == Action::Reduce(RuleId(2)))
    };
    assert!(has_rule(lang));
    for case in ["truncated", "version", "width", "id", "extra", "map"] {
        let mut bad = records.clone();
        let mut malformed = *lang;
        match case {
            "truncated" => bad[0].symbol = (index - 1) as u16,
            "version" => bad[0].extra += 1,
            "width" => bad[index].child_count += 1,
            "id" => bad[index].symbol = lang.rule_count,
            "extra" => bad[index].extra = 1,
            "map" => malformed.production_id_map = std::ptr::null(),
            _ => unreachable!(),
        }
        malformed.parse_actions = Box::leak(bad.into_boxed_slice()).as_ptr();
        let broken = Box::leak(Box::new(malformed));
        assert!(!has_rule(broken), "accepted {case}");
        let mut parser = Parser::new();
        if parser.set_language(broken).is_ok() {
            assert!(
                !parser.parse_string("x").errors.is_empty(),
                "accepted {case}"
            );
        }
        parser.set_language(lang).unwrap();
        assert!(parser.parse_string("x").errors.is_empty());
    }
}

#[test]
fn test_mixed_requires_both_sections() {
    let mut mixed = *sum::language();
    assert!(mixed.large_state_count > 0 && mixed.large_state_count < mixed.state_count);
    mixed.small_parse_table_map = std::ptr::null();
    let mut parser = Parser::new();
    assert!(parser.set_language(Box::leak(Box::new(mixed))).is_err());
    parser.set_language(sum::language()).unwrap();
}

#[derive(Debug, PartialEq)]
struct Tail(String);

impl adze::Extract<Tail> for Tail {
    type LeafFn = ();
    fn extract(
        node: Option<&adze::pure_parser::ParsedNode>,
        source: &[u8],
        _: usize,
        _: Option<&()>,
    ) -> Self {
        let root = node.unwrap();
        assert_eq!(root.child_count(), 3);
        let chosen = root
            .children()
            .iter()
            .find(|child| child.field_name() == Some("chosen"))
            .unwrap();
        assert_eq!((chosen.start_byte(), chosen.end_byte()), (2, 3));
        Self(chosen.utf8_text(source).unwrap().to_owned())
    }
}

#[test]
fn test_normalized_field_and_alias_select_the_original_tail() {
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    for (identity, parse, prefix) in [
        (
            &paired_origin::START_IDENTITY,
            paired_origin::parse_document as Parse,
            None,
        ),
        (
            &dense_origin::START_IDENTITY,
            dense_origin::parse_document,
            None,
        ),
        (
            &paired_bound::START_IDENTITY,
            paired_bound::parse_document,
            Some("pair"),
        ),
        (
            &dense_bound::START_IDENTITY,
            dense_bound::parse_document,
            Some("pair"),
        ),
    ] {
        let language = identity.language;
        let table = adze::decoder::decode_parse_table(language);
        assert_eq!(
            table.grammar.production_id_for_rule(RuleId(0)),
            Some(ProductionId(7))
        );
        assert_eq!(table.alias_sequences[0], [None, None, Some(SymbolId(17))]);
        let mut parser = Parser::new();
        parser.set_language(language).unwrap();
        let direct =
            |input| adze::__private::parse_with_identity::<Tail>(input, language, Some(identity));
        let expected = Tail("c".into());
        for invalid in ["abcλ", "abc🦀", "abc\0", "abx"] {
            let start = if invalid == "abx" { 2 } else { 3 };
            assert!(!parser.parse_string(invalid).errors.is_empty());
            assert_eq!(
                direct(invalid).unwrap_err()[0].byte_span(),
                start..invalid.len()
            );
            let rejected = parse(invalid).unwrap();
            assert_ne!(rejected.outcome(), ParseOutcome::Complete);
            assert_eq!(rejected.diagnostics()[0].byte_span(), start..invalid.len());
            assert!(rejected.ast::<Tail>().is_err());
        }
        let raw = parser.parse_string("abc");
        assert!(raw.errors.is_empty(), "{:?}", raw.errors);
        let raw = raw.root.unwrap();
        assert_eq!(raw.child_count(), 3);
        for i in 0..2 {
            assert_eq!(raw.child(i).unwrap().field_name(), prefix);
        }
        assert_eq!(raw.child(2).unwrap().field_name(), Some("chosen"));
        assert_eq!(direct("abc").unwrap(), expected);
        let document = parse("abc").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        let root = document.tree().root();
        assert_eq!((root.grammar_id(), root.child_count()), (SymbolId(70), 3));
        for i in 0..2 {
            let child = root.child(i).unwrap();
            assert_eq!(child.byte_range(), i..i + 1);
            assert_eq!(child.field_name(), prefix);
            assert_eq!(child.grammar_id(), [SymbolId(2), SymbolId(3)][i]);
            assert_eq!(child.utf8_text().unwrap(), ["a", "b"][i]);
            assert!(!child.identity().has_alias());
        }
        let tail = root.child_by_field_name("chosen").unwrap();
        assert_eq!(tail.node_id(), root.child(2).unwrap().node_id());
        assert_eq!(tail.byte_range(), 2..3);
        assert_eq!(tail.utf8_text().unwrap(), "c");
        assert_eq!(tail.grammar_id(), SymbolId(4));
        assert_eq!(tail.grammar_name(), Some("tail"));
        assert_eq!(tail.identity().alias_symbol_id(), Some(SymbolId(17)));
        assert_eq!(tail.kind_name(), Some("c"));
        assert_eq!(document.ast::<Tail>().unwrap(), expected);
        assert_eq!(
            document
                .ast_from_node::<Tail>(root.node_id())
                .unwrap()
                .value(),
            &expected
        );
    }
}

mod sequence;
#[cfg(test)]
mod accessor_fields {
    include!("accessor_names.rs");
}

#[derive(Debug, PartialEq)]
enum Selected {
    Atom(String),
    Pair(String, String),
}

// The consumer is deliberately implemented outside Adze. Even if the
// visible alias is identical for two alternatives, extraction needs the real rule.
impl adze::Extract<Selected> for Selected {
    type LeafFn = ();
    fn extract(
        node: Option<&adze::pure_parser::ParsedNode>,
        source: &[u8],
        _: usize,
        _: Option<&()>,
    ) -> Self {
        let root = node.unwrap();
        let selected = if root.kind() == "source_file" {
            root.child(0).unwrap()
        } else {
            root
        };
        let text = |index| {
            selected
                .child(index)
                .unwrap()
                .utf8_text(source)
                .unwrap()
                .to_owned()
        };
        match selected.kind() {
            "atom" => Self::Atom(text(0)),
            "pair" => Self::Pair(text(0), text(1)),
            other => panic!("wrong grammar identity {other}"),
        }
    }
}

#[test]
fn test_shared_alias_preserves_typed_selection() {
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    for (identity, parse) in [
        (&paired::START_IDENTITY, paired::parse_document as Parse),
        (&dense::START_IDENTITY, dense::parse_document),
        (&paired_rev::START_IDENTITY, paired_rev::parse_document),
        (&dense_rev::START_IDENTITY, dense_rev::parse_document),
    ] {
        for (input, wanted) in [
            ("x", Selected::Atom("x".into())),
            ("y!", Selected::Pair("y".into(), "!".into())),
        ] {
            let direct = adze::__private::parse_with_identity::<Selected>(
                input,
                identity.language,
                Some(identity),
            )
            .unwrap();
            let doc = parse(input).unwrap();
            assert_eq!(direct, wanted);
            assert_eq!(doc.ast::<Selected>().unwrap(), wanted);
            assert_eq!(
                doc.ast_from_node::<Selected>(doc.tree().root().node_id())
                    .unwrap()
                    .value(),
                &wanted
            );
        }
    }
}

#[adze::grammar("dense_record")]
mod record {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Record {
        #[adze::field("label")]
        #[adze::leaf(pattern="[a-z]+",transform=|s|s.to_owned())]
        pub label: Option<String>,
        #[adze::leaf(text = ":")]
        pub colon: (),
        #[adze::field("entry")]
        #[adze::leaf(pattern="[0-9]+",try_transform=|s|s.parse::<u8>())]
        #[adze::delimited(#[adze::leaf(text=",")] ())]
        pub values: Vec<u8>,
    }
}

#[test]
fn test_dense_record_retains_optional_and_repeated_fields() {
    use record::Record;
    let language = record::language();
    assert_eq!(language.large_state_count, language.state_count);
    for (input, label, values) in [
        (":", None, vec![]),
        (":7", None, vec![7]),
        ("foo:1,2,3", Some("foo".to_owned()), vec![1, 2, 3]),
    ] {
        let wanted = Record {
            label,
            colon: (),
            values,
        };
        assert_eq!(record::parse(input).unwrap(), wanted);
        let doc = record::parse_document(input).unwrap();
        assert_eq!(doc.ast::<Record>().unwrap(), wanted);
        assert_eq!(doc.tree().root().byte_range(), 0..input.len());
    }
    assert_eq!(record::parse(":256").unwrap_err()[0].byte_span(), 1..4);
    assert_eq!(record::parse(":4λ").unwrap_err()[0].byte_span(), 2..4);
    assert_eq!(record::parse(":9").unwrap().values, vec![9]);
}

#[adze::grammar("dense_sum")]
mod sum {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Digit(#[adze::leaf(pattern="[0-9]+",try_transform=|s|s.parse::<u8>())] u8),
        Plus {
            #[adze::field("left")]
            left: Box<Expr>,
            #[adze::field("op")]
            #[adze::leaf(text = "+")]
            op: (),
            #[adze::field("right")]
            right: Box<Expr>,
        },
    }
}

#[cfg(feature = "glr")]
#[test]
fn test_uncompressed_conflict_keeps_every_branch() {
    use adze::__private::{EngineDispatch, engine_dispatch_for_language};
    use sum::Expr;
    let language = sum::language();
    assert!(language.large_state_count > 0 && language.large_state_count < language.state_count);
    assert_eq!(
        engine_dispatch_for_language(language),
        EngineDispatch::StreamingGlr
    );
    let table = sum::START_IDENTITY.decode_for(language).unwrap();
    assert!(table.action_table.iter().flatten().any(|c| c.len() == 2
        && c.iter().any(|a| matches!(a, Action::Reduce(_)))
        && c.iter().any(|a| matches!(a, Action::Shift(_)))));
    let input = "1+2+3";
    let plus = |a, b| Expr::Plus {
        left: Box::new(a),
        op: (),
        right: Box::new(b),
    };
    let wanted = plus(Expr::Digit(1), plus(Expr::Digit(2), Expr::Digit(3)));
    let doc = sum::parse_document(input).unwrap();
    assert!(!doc.ambiguities().is_empty());
    assert_eq!(doc.ast::<Expr>().unwrap(), wanted);
    assert_eq!(sum::parse(input).unwrap(), wanted);
    assert_eq!(sum::parse("1+2+3λ").unwrap_err()[0].byte_span(), 5..7);
    assert_eq!(sum::parse("4").unwrap(), Expr::Digit(4));
}

#[test]
fn test_raw_lr_expected_symbols_exclude_extras_and_gotos() {
    for (lang, packed) in [
        (&dense::LANGUAGE, &paired::LANGUAGE),
        (&dense_rev::LANGUAGE, &paired_rev::LANGUAGE),
    ] {
        let mut first = Parser::new();
        let mut second = Parser::new();
        first.set_language(lang).unwrap();
        second.set_language(packed).unwrap();
        let table = adze::decoder::decode_parse_table(lang);
        for (source, at, expected) in [
            ("", 0, vec![11, 31]),
            (" @", 1, vec![11, 31]),
            ("y", 1, vec![7]),
            ("y @", 2, vec![7]),
        ] {
            let left = first.parse_string(source);
            let right = second.parse_string(source);
            let a = &left.errors[0];
            let b = &right.errors[0];
            assert_eq!((a.position, b.position), (at, at));
            assert_eq!(a.expected, b.expected, "{source:?}");
            let mut ids: Vec<_> = a
                .expected
                .iter()
                .map(|&column| table.index_to_symbol[usize::from(column)].0)
                .collect();
            ids.sort_unstable();
            assert_eq!(ids, expected, "{source:?}");
        }
    }
}

#[test]
fn test_real_dense_rule_indexed_actions() {
    for (lang, packed, reverse) in [
        (&dense::LANGUAGE, &paired::LANGUAGE, false),
        (&dense_rev::LANGUAGE, &paired_rev::LANGUAGE, true),
    ] {
        assert!(lang.state_count > 0);
        assert_eq!(
            lang.large_state_count, lang.state_count,
            "must exercise the generated large-state decoder"
        );
        assert_eq!(packed.large_state_count, 0);
        assert_eq!((lang.rule_count, lang.production_id_count), (4, 10));
        let decoded = adze::decoder::decode_parse_table(lang);
        let reference = adze::decoder::decode_parse_table(packed);
        for table in [&decoded, &reference] {
            let space = table.symbol_to_index[&SymbolId(19)];
            assert_eq!(table.extras, [SymbolId(19)]);
            for (state, row) in table.action_table.iter().enumerate() {
                assert_eq!(row[space], [Action::Shift(adze_ir::StateId(state as u16))]);
            }
        }
        assert_eq!(decoded.action_table, reference.action_table);
        assert_eq!(decoded.goto_table, reference.goto_table);
        assert_eq!(decoded.alias_sequences, reference.alias_sequences);
        let mut shapes = vec![(70, 1), (70, 1), (17, 1), (42, 2)];
        if reverse {
            shapes.swap(2, 3);
        }
        assert_eq!(
            decoded
                .rules
                .iter()
                .map(|r| (r.lhs.0, r.rhs_len))
                .collect::<Vec<_>>(),
            shapes
        );
        assert_eq!(decoded.alias_sequences[0], [Some(SymbolId(70))]);
        assert_eq!(decoded.alias_sequences[1], [Some(SymbolId(70))]);
        for table in [&decoded, &reference] {
            let grammar = &table.grammar;
            assert_eq!(grammar.production_ids.len(), 4);
            for (slot, ids, field) in [(9, [0, 1], 1), (5, [2, 3], 0)] {
                let production = ProductionId(slot);
                assert_eq!(
                    grammar
                        .rule_ids_for_production(production)
                        .collect::<Vec<_>>(),
                    ids.map(RuleId)
                );
                for id in ids.map(RuleId) {
                    assert_eq!(grammar.production_id_for_rule(id), Some(production));
                    let rule = grammar.rule_by_id(id).unwrap();
                    assert_eq!(rule.production_id, production);
                    assert_eq!(rule.fields, [(FieldId(field), 0)]);
                    assert_eq!(table.field_map.get(&(id, 0)), Some(&field));
                }
            }
        }
        let mut seen = BTreeSet::new();
        for row in &decoded.action_table {
            for cell in row {
                for action in cell {
                    if let Action::Reduce(RuleId(id)) = action {
                        seen.insert(*id);
                    }
                }
            }
        }
        assert_eq!(seen, BTreeSet::from([0, 1, 2, 3]));
    }
}

#[test]
fn test_dense_and_compressed_generated_semantics() {
    type Parse = fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>;
    for (lang, parse) in [
        (&paired::LANGUAGE, paired::parse_document as Parse),
        (&dense::LANGUAGE, dense::parse_document),
        (&paired_rev::LANGUAGE, paired_rev::parse_document),
        (&dense_rev::LANGUAGE, dense_rev::parse_document),
    ] {
        inspect(lang, parse);
    }
}

fn inspect(
    lang: &'static TSLanguage,
    parse: fn(&str) -> Result<adze::document::AdzeDocument, Vec<adze::errors::ParseError>>,
) {
    let mut parser = Parser::new();
    parser.set_language(lang).unwrap();
    for source in [" x ", " y ! "] {
        assert!(parser.parse_string(source).errors.is_empty(), "{source:?}");
        assert_eq!(parse(source).unwrap().outcome(), ParseOutcome::Complete);
    }
    for (input, owner, token, width) in [("x", 17, 31, 1), ("y!", 42, 11, 2), ("x", 17, 31, 1)] {
        let raw = parser.parse_string(input);
        assert!(raw.errors.is_empty(), "{input} {:?}", raw.errors);
        let root = raw.root.unwrap();
        assert_eq!(root.child_count(), 1);
        let branch = root.child(0).unwrap();
        assert_eq!(
            (branch.start_byte(), branch.end_byte(), branch.child_count()),
            (0, input.len(), width)
        );
        let doc = parse(input).unwrap();
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert!(doc.diagnostics().is_empty());
        let root = doc.tree().root();
        assert_eq!(
            (root.grammar_id().0, root.byte_range(), root.child_count()),
            (70, 0..input.len(), 1)
        );
        let child = root.child_by_field_name("value").unwrap();
        assert_eq!(child.grammar_id().0, owner);
        assert_eq!(child.identity().alias_symbol_id(), Some(SymbolId(70)));
        assert_eq!(child.kind_name(), Some("source_file"));
        assert_eq!(
            child.grammar_name(),
            Some(if owner == 17 { "atom" } else { "pair" })
        );
        assert_eq!(child.byte_range(), 0..input.len());
        assert_eq!(child.child_count(), width);
        let leaf = child.child_by_field_name("head").unwrap();
        assert!(!leaf.identity().has_alias());
        assert_eq!((leaf.grammar_id().0, leaf.byte_range()), (token, 0..1));
        assert_eq!(leaf.utf8_text().unwrap(), &input[..1]);
        if width == 2 {
            let last = child.child(1).unwrap();
            assert_eq!(
                (last.grammar_id().0, last.byte_range(), last.field_name()),
                (7, 1..2, None)
            );
        }
        let bad = parse(&format!("{input}λ")).unwrap();
        assert_ne!(bad.outcome(), ParseOutcome::Complete);
        assert_eq!(
            bad.diagnostics()[0].byte_span(),
            input.len()..input.len() + 2
        );
    }
}
