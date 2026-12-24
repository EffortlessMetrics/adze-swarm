#[adze::grammar("disjoint")]
pub mod disjoint {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u8>())] u8),
        Word(#[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_owned())] String),
    }
}

#[adze::grammar("reversed")]
pub mod reversed {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        Word(#[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_owned())] String),
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u8>())] u8),
    }
}

#[adze::grammar("overlapping")]
pub mod overlapping {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        Narrow(#[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_owned())] String),
        Broad(#[adze::leaf(pattern = r"\w+", transform = |text| text.to_owned())] String),
    }
}

#[adze::grammar("selected_error")]
pub mod selected_error {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        Broad(
            #[adze::leaf(pattern = r"\w+", try_transform = |_| Err::<String, _>("selected broad rejected"))]
             String,
        ),
        Lower(#[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_owned())] String),
    }
}

#[adze::grammar("single_pattern")]
pub mod single_pattern {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u8>())] u8),
    }
}

#[adze::grammar("literal")]
pub mod literal {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        #[adze::leaf(text = "yes", transform = |_| true)]
        Yes(bool),
        #[adze::leaf(text = "no", transform = |_| false)]
        No(bool),
    }
}

#[adze::grammar("variant_pattern")]
pub mod variant_pattern {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        #[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u8>())]
        Number(u8),
        #[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_owned())]
        Word(String),
    }
}

#[adze::grammar("no_inline_pattern")]
pub mod no_inline_pattern {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        #[adze::no_inline]
        Number(#[adze::leaf(pattern = r"\d+", transform = |text| text.parse::<u8>().unwrap())] u8),
    }
}

#[adze::grammar("precedence_pattern")]
pub mod precedence_pattern {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        #[adze::prec(1)]
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u8>())] u8),
    }
}

#[adze::grammar("shared_pattern_identity")]
pub mod shared_pattern_identity {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Root {
        pub seed: ASeed,
        #[adze::leaf(text = ";")]
        _separator: (),
        pub choice: Choice,
    }
    #[derive(Debug, PartialEq)]
    pub struct ASeed {
        #[adze::leaf(pattern = r"\d+", transform = |text| text.to_owned())]
        pub value: String,
    }
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        #[adze::no_inline]
        Wrapped(#[adze::leaf(pattern = r"\d+", transform = |text| text.to_owned())] String),
        Inline(#[adze::leaf(pattern = r"\d+", transform = |text| text.to_owned())] String),
    }
}

#[adze::grammar("same_regex_wrapped_siblings")]
pub mod same_regex_wrapped_siblings {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        #[adze::no_inline]
        ZFirst(#[adze::leaf(pattern = r"\d+", transform = |text| format!("z:{text}"))] String),
        #[adze::no_inline]
        ASecond(#[adze::leaf(pattern = r"\d+", transform = |text| format!("a:{text}"))] String),
    }
}

#[adze::grammar("same_named_leaves")]
pub mod same_named_leaves {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        ZFirst {
            #[adze::field("value")]
            #[adze::leaf(pattern = r"\d+", transform = |text| format!("first:{text}"))]
            number: String,
        },
        ASecond {
            #[adze::field("value")]
            #[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u8>())]
            number: u8,
        },
    }
}

#[adze::grammar("list_or_number")]
pub mod list_or_number {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Choice {
        Words {
            #[adze::field("V_1")]
            #[adze::leaf(pattern = "[a-z]+", transform = |text| text.to_owned())]
            #[adze::repeat(non_empty = true)]
            #[adze::delimited(#[adze::leaf(text = ",")] ())]
            values: Vec<String>,
        },
        Number {
            #[adze::field("V_1")]
            #[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u8>())]
            number: u8,
        },
    }
}

// The fixture builder replaces the annotated vector with an undeclared
// lookalike. A BLANK rule with the old optional name is not a vector.
#[adze::grammar("shadowed_list")]
pub mod shadowed_list {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Root {
        Words {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_owned())]
            #[adze::delimited(#[adze::leaf(text = ",")] ())]
            words: Vec<String>,
        },
        Number {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[0-9]+", try_transform = |s| s.parse::<u8>())]
            number: u8,
        },
    }
}

#[adze::grammar("empty_list_variant")]
pub mod empty_list_variant {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::leaf(text = "[")]
        pub open: (),
        pub contents: Choice,
        #[adze::leaf(text = "]")]
        pub close: (),
    }

    #[derive(Debug, PartialEq)]
    pub enum Choice {
        Number {
            #[adze::field("value")]
            #[adze::leaf(pattern = r"\d+", try_transform = |text| text.parse::<u8>())]
            number: u8,
        },
        Words {
            #[adze::field("value")]
            #[adze::leaf(pattern = "[a-z]+", transform = |text| text.to_owned())]
            #[adze::delimited(#[adze::leaf(text = ",")] ())]
            values: Vec<String>,
        },
    }
}

// The annotated modules above consume the unchanged public build outputs.
mod same_named_leaves_controlled {
    include!(concat!(
        env!("OUT_DIR"),
        "/controlled/grammar_same_named_leaves/parser_same_named_leaves.rs"
    ));
    pub fn parse(
        input: &str,
    ) -> Result<super::same_named_leaves::Choice, Vec<adze::errors::ParseError>> {
        adze::__private::parse_with_identity(input, &LANGUAGE, Some(&START_IDENTITY))
    }
}

// These separate modules consume explicitly priority-controlled IR outputs.
mod shared_pattern_identity_controlled {
    include!(concat!(
        env!("OUT_DIR"),
        "/controlled/grammar_shared_pattern_identity/parser_shared_pattern_identity.rs"
    ));
    pub fn parse(
        input: &str,
    ) -> Result<super::shared_pattern_identity::Root, Vec<adze::errors::ParseError>> {
        adze::__private::parse::<super::shared_pattern_identity::Root>(input, || &LANGUAGE)
    }
}
mod same_regex_wrapped_siblings_controlled {
    include!(concat!(
        env!("OUT_DIR"),
        "/controlled/grammar_same_regex_wrapped_siblings/parser_same_regex_wrapped_siblings.rs"
    ));
    pub fn parse(
        input: &str,
    ) -> Result<super::same_regex_wrapped_siblings::Choice, Vec<adze::errors::ParseError>> {
        adze::__private::parse::<super::same_regex_wrapped_siblings::Choice>(input, || &LANGUAGE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze::document::NodeId;
    use adze::document::{AdzeDocument, ParseOutcome};

    fn selected_values<'a>(document: &'a AdzeDocument, label: &str) -> Vec<&'a str> {
        let tree = document.tree();
        let owner = (0..tree.node_count())
            .map(|i| tree.node(NodeId::new(i)).unwrap())
            .find(|n| n.kind_name() == Some("Choice"))
            .expect("choice owner");
        document
            .field_projection_view(owner.node_id(), &[label])
            .unwrap()
            .nodes(label)
            .map(|target| tree.node(target.node_id()).unwrap().utf8_text().unwrap())
            .collect()
    }

    fn selected_number(text: &str) -> AdzeDocument {
        let doc = same_named_leaves_controlled::parse_document(text).unwrap();
        assert_leaf(&doc, text, r"_/\d+/");
        assert_eq!(selected_values(&doc, "value"), [text]);
        let token = (0..doc.tree().node_count())
            .map(|i| doc.tree().node(NodeId::new(i)).unwrap())
            .find(|n| n.flags().is_terminal())
            .unwrap();
        assert_eq!(
            token.grammar_id().0,
            env!("SELECTED_NAMED_TOKEN").parse::<u16>().unwrap()
        );
        doc
    }

    #[test]
    fn test_same_field_and_regex_do_not_guess_the_first_variant() {
        use same_named_leaves::Choice;
        let doc = selected_number("17");
        let selected = Choice::ASecond { number: 17 };
        assert_eq!(same_named_leaves_controlled::parse("17").unwrap(), selected);
        assert_eq!(doc.ast::<Choice>().unwrap(), selected);
    }

    #[test]
    fn test_conversion_failure_does_not_fall_back_to_a_sibling_with_the_same_label() {
        let doc = selected_number("256");
        for errors in [
            same_named_leaves_controlled::parse("256").unwrap_err(),
            doc.ast::<same_named_leaves::Choice>().unwrap_err(),
        ] {
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].start..errors[0].end, 0..3);
            assert!(matches!(
                errors[0].reason,
                adze::errors::ParseErrorReason::ConversionFailed(_)
            ));
        }
    }

    #[test]
    fn test_inlined_field_name_can_look_like_a_tuple_position() {
        let doc = list_or_number::parse_document("27").unwrap();
        assert_eq!(selected_values(&doc, "V_1"), ["27"]);
        let selected = list_or_number::Choice::Number { number: 27 };
        assert_eq!(list_or_number::parse("27").unwrap(), selected);
        assert_eq!(doc.ast::<list_or_number::Choice>().unwrap(), selected);
    }

    #[test]
    fn test_an_imported_blank_cannot_select_a_vector_by_name() {
        use shadowed_list::Root;
        let document = shadowed_list::parse_document("").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(shadowed_list::parse("").is_err());
        assert!(document.ast::<Root>().is_err());
        assert_eq!(
            shadowed_list::parse("34").unwrap(),
            Root::Number { number: 34 }
        );
    }

    #[test]
    fn test_empty_vector_selects_its_own_variant_inside_a_row() {
        use empty_list_variant::{Choice, Row};
        for (source, values, expected) in [
            ("[]", vec![], Choice::Words { values: vec![] }),
            (
                "[a,b]",
                vec!["a", "b"],
                Choice::Words {
                    values: vec!["a".into(), "b".into()],
                },
            ),
            ("[34]", vec!["34"], Choice::Number { number: 34 }),
        ] {
            let doc = empty_list_variant::parse_document(source).unwrap();
            assert_eq!(doc.outcome(), ParseOutcome::Complete);
            assert_eq!(selected_values(&doc, "value"), values);
            assert_eq!(
                empty_list_variant::parse(source).unwrap().contents,
                expected
            );
            assert_eq!(doc.ast::<Row>().unwrap().contents, expected);
        }
        assert!(empty_list_variant::parse("[,]").is_err());
    }

    #[test]
    fn test_single_named_vector_variant_extracts_the_selected_list() {
        use list_or_number::Choice;
        for (source, words) in [("one", vec!["one"]), ("a,bc,d", vec!["a", "bc", "d"])] {
            let doc = list_or_number::parse_document(source).unwrap();
            assert_eq!(selected_values(&doc, "V_1"), words);
            let selected = Choice::Words {
                values: words.into_iter().map(str::to_owned).collect(),
            };
            assert_eq!(list_or_number::parse(source).unwrap(), selected);
            assert_eq!(doc.ast::<Choice>().unwrap(), selected);
        }
    }
    fn assert_leaf(document: &AdzeDocument, source: &str, kind: &str) {
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.tree().root().byte_range(), 0..source.len());
        let leaves: Vec<_> = (0..document.tree().node_count())
            .map(|i| {
                document
                    .tree()
                    .node(adze::document::NodeId::new(i))
                    .unwrap()
            })
            .filter(|node| node.flags().is_terminal())
            .collect();
        assert_eq!(leaves.len(), 1);
        assert_eq!(leaves[0].kind_name(), Some(kind));
        assert_eq!(leaves[0].utf8_text().unwrap(), source);
        assert_eq!(leaves[0].byte_range(), 0..source.len());
    }
    #[test]
    fn test_disjoint_pattern_native_identity_selects_exact_values() {
        assert_leaf(&disjoint::parse_document("17").unwrap(), "17", r"/\d+/");
        assert_leaf(&disjoint::parse_document("x").unwrap(), "x", "/[a-z]+/");
        assert_eq!(disjoint::parse("17").unwrap(), disjoint::Choice::Number(17));
        assert_eq!(
            disjoint::parse("x").unwrap(),
            disjoint::Choice::Word("x".into())
        );
    }
    #[test]
    fn test_reversed_declaration_uses_selected_native_identity() {
        assert_leaf(&reversed::parse_document("17").unwrap(), "17", r"/\d+/");
        assert_leaf(&reversed::parse_document("x").unwrap(), "x", "/[a-z]+/");
        assert_eq!(
            reversed::parse("x").unwrap(),
            reversed::Choice::Word("x".into())
        );
        assert_eq!(reversed::parse("17").unwrap(), reversed::Choice::Number(17));
    }
    #[test]
    fn test_overlapping_patterns_follow_native_maximal_munch_and_tie() {
        assert_leaf(
            &overlapping::parse_document("abc1").unwrap(),
            "abc1",
            r"/\w+/",
        );
        assert_eq!(
            overlapping::parse("abc1").unwrap(),
            overlapping::Choice::Broad("abc1".into())
        );
        assert_leaf(
            &overlapping::parse_document("abc").unwrap(),
            "abc",
            "/[a-z]+/",
        );
        assert_eq!(
            overlapping::parse("abc").unwrap(),
            overlapping::Choice::Narrow("abc".into())
        );
    }
    #[test]
    fn test_selected_overlapping_transform_error_never_tries_next_variant() {
        assert_leaf(&selected_error::parse_document("x").unwrap(), "x", r"/\w+/");
        let errors = selected_error::parse("x").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].start..errors[0].end, 0..1);
        assert!(
            matches!(&errors[0].reason, adze::errors::ParseErrorReason::ConversionFailed(message) if message == "selected broad rejected")
        );
    }
    #[test]
    fn test_selected_numeric_transform_error_preserves_span() {
        assert_leaf(&disjoint::parse_document("256").unwrap(), "256", r"/\d+/");
        let errors = disjoint::parse("256").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].start..errors[0].end, 0..3);
        assert!(matches!(
            &errors[0].reason,
            adze::errors::ParseErrorReason::ConversionFailed(_)
        ));
    }
    #[test]
    fn test_single_pattern_value_and_fallible_error_remain_exact() {
        assert_leaf(
            &single_pattern::parse_document("17").unwrap(),
            "17",
            r"/\d+/",
        );
        assert_eq!(
            single_pattern::parse("17").unwrap(),
            single_pattern::Choice::Number(17)
        );
        let errors = single_pattern::parse("256").unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].start..errors[0].end, 0..3);
        assert!(matches!(
            &errors[0].reason,
            adze::errors::ParseErrorReason::ConversionFailed(_)
        ));
    }
    #[test]
    fn test_existing_literal_leaf_identity_dispatch_remains_exact() {
        assert_leaf(&literal::parse_document("yes").unwrap(), "yes", "\"yes\"");
        assert_leaf(&literal::parse_document("no").unwrap(), "no", "\"no\"");
        assert_eq!(literal::parse("yes").unwrap(), literal::Choice::Yes(true));
        assert_eq!(literal::parse("no").unwrap(), literal::Choice::No(false));
    }
    #[test]
    fn test_variant_level_regex_identity_selects_exact_values() {
        assert_leaf(
            &variant_pattern::parse_document("17").unwrap(),
            "17",
            r"/\d+/",
        );
        assert_leaf(
            &variant_pattern::parse_document("x").unwrap(),
            "x",
            "/[a-z]+/",
        );
        assert_eq!(
            variant_pattern::parse("17").unwrap(),
            variant_pattern::Choice::Number(17)
        );
        assert_eq!(
            variant_pattern::parse("x").unwrap(),
            variant_pattern::Choice::Word("x".into())
        );
    }
    #[test]
    fn test_no_inline_regex_keeps_its_named_variant_dispatch() {
        let document = no_inline_pattern::parse_document("17").unwrap();
        assert_leaf(&document, "17", r"_/\d+/");
        assert_eq!(
            no_inline_pattern::parse("17").unwrap(),
            no_inline_pattern::Choice::Number(17)
        );
        assert!((0..document.tree().node_count()).any(|i| {
            document
                .tree()
                .node(adze::document::NodeId::new(i))
                .unwrap()
                .kind_name()
                == Some("Choice_Number")
        }));
    }
    #[test]
    fn test_precedence_regex_keeps_its_named_variant_dispatch() {
        let document = precedence_pattern::parse_document("17").unwrap();
        assert_leaf(&document, "17", r"_/\d+/");
        assert_eq!(
            precedence_pattern::parse("17").unwrap(),
            precedence_pattern::Choice::Number(17)
        );
        assert!((0..document.tree().node_count()).any(|i| {
            document
                .tree()
                .node(adze::document::NodeId::new(i))
                .unwrap()
                .kind_name()
                == Some("Choice_Number")
        }));
    }
    #[test]
    fn test_shared_regex_inline_token_cannot_dispatch_as_wrapped_sibling() {
        let document = shared_pattern_identity_controlled::parse_document("7;17").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        let selected = (0..document.tree().node_count())
            .map(|i| {
                document
                    .tree()
                    .node(adze::document::NodeId::new(i))
                    .unwrap()
            })
            .find(|node| node.flags().is_terminal() && node.byte_range() == (2..4))
            .unwrap();
        assert_eq!(selected.kind_name(), Some(r"/\d+/"));
        assert_eq!(selected.utf8_text().unwrap(), "17");
        let ast = shared_pattern_identity_controlled::parse("7;17").unwrap();
        assert_eq!(ast.seed.value, "7");
        assert_eq!(
            ast.choice,
            shared_pattern_identity::Choice::Inline("17".into())
        );
    }
    #[test]
    fn test_shared_regex_wrapped_siblings_keep_selected_second_variant_identity() {
        let document = same_regex_wrapped_siblings_controlled::parse_document("17").unwrap();
        assert_leaf(&document, "17", r"_/\d+/");
        let names: Vec<_> = (0..document.tree().node_count())
            .map(|i| {
                document
                    .tree()
                    .node(adze::document::NodeId::new(i))
                    .unwrap()
                    .kind_name()
            })
            .collect();
        assert!(names.contains(&Some("Choice_ASecond")));
        assert!(!names.contains(&Some("Choice_ZFirst")));
        assert_eq!(
            same_regex_wrapped_siblings_controlled::parse("17").unwrap(),
            same_regex_wrapped_siblings::Choice::ASecond("a:17".into())
        );
    }
    #[test]
    fn test_shared_regex_ordinary_build_route_parses_without_assuming_tie_winner() {
        let document = shared_pattern_identity::parse_document("7;17").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        let ast = shared_pattern_identity::parse("7;17").unwrap();
        assert_eq!(ast.seed.value, "7");
        let names: Vec<_> = (0..document.tree().node_count())
            .map(|i| {
                document
                    .tree()
                    .node(adze::document::NodeId::new(i))
                    .unwrap()
                    .kind_name()
            })
            .collect();
        match ast.choice {
            shared_pattern_identity::Choice::Wrapped(value) => {
                assert_eq!(value, "17");
                assert!(names.contains(&Some("Choice_Wrapped")));
            }
            shared_pattern_identity::Choice::Inline(value) => {
                assert_eq!(value, "17");
                assert!(!names.contains(&Some("Choice_Wrapped")));
            }
        }
    }
    #[test]
    fn test_equal_wrapped_regex_ordinary_build_route_follows_selected_native_identity() {
        let document = same_regex_wrapped_siblings::parse_document("17").unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        let names: Vec<_> = (0..document.tree().node_count())
            .map(|i| {
                document
                    .tree()
                    .node(adze::document::NodeId::new(i))
                    .unwrap()
                    .kind_name()
            })
            .collect();
        match same_regex_wrapped_siblings::parse("17").unwrap() {
            same_regex_wrapped_siblings::Choice::ZFirst(value) => {
                assert_eq!(value, "z:17");
                assert!(names.contains(&Some("Choice_ZFirst")));
                assert!(!names.contains(&Some("Choice_ASecond")));
            }
            same_regex_wrapped_siblings::Choice::ASecond(value) => {
                assert_eq!(value, "a:17");
                assert!(names.contains(&Some("Choice_ASecond")));
                assert!(!names.contains(&Some("Choice_ZFirst")));
            }
        }
    }
}
