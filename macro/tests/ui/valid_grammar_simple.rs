// Compiled and executed with the actual runtime and generated parser by
// pattern_leaf_native. This is the corrected single-root declaration.
#[adze::grammar("policy")]
pub mod policy {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Decision {
        #[adze::leaf(text = "go")]
        Go,
        #[adze::leaf(text = "stop")]
        Stop,
    }
}

#[test]
fn corrected_annotation_selects_the_expected_root() {
    use adze::document::ParseOutcome;
    use policy::Decision;

    for (input, expected) in [("go", Decision::Go), ("stop", Decision::Stop)] {
        assert_eq!(policy::parse(input).unwrap(), expected);
        let document = policy::parse_document(input).unwrap();
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.ast::<Decision>().unwrap(), expected);
    }
    assert!(policy::parse("go!").is_err());
}
