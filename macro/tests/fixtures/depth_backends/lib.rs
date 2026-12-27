//! Exercise emitted code with a real Tree-sitter grammar. Each retained
//! JSON array maps to one optional boxed child of the same type.

#[adze::grammar("json")]
pub mod plain {
    #[adze::language]
    #[derive(Debug)]
    pub struct Root {
        pub array: Option<Box<Root>>,
    }
}

#[adze::grammar("json")]
pub mod checked {
    #[adze::language]
    #[derive(Debug)]
    pub struct Root {
        pub array: Option<Box<Root>>,
        #[adze::leaf(pattern = r"\d+", try_transform = |s| s.parse::<u8>())]
        pub number: Option<u8>,
    }
}

#[adze::grammar("json")]
pub mod number {
    #[adze::language]
    #[derive(Debug)]
    pub struct Root {
        #[adze::leaf(pattern = r"\d+", try_transform = |s| s.parse::<u8>())]
        pub number: u8,
    }
}

#[adze::grammar("json")]
pub mod ordinary {
    #[adze::language]
    #[derive(Debug)]
    pub struct Root {
        #[adze::leaf(pattern = r"\d+", transform = |text| format!("number={text}"))]
        pub number: String,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze::errors::{ParseError, ParseErrorReason};

    // Force the real C language symbol to be linked for the generated entrypoints.
    fn json() -> adze::tree_sitter::Language {
        tree_sitter_json::LANGUAGE.into()
    }

    #[test]
    fn ordinary_leaf_checks_source_and_transform_before_conversion() {
        use adze::{Extract, WithLeaf};
        let language = json();
        let mut parser = adze::tree_sitter::Parser::new();
        parser.set_language(&language).unwrap();
        let bytes = b" 29";
        let tree = parser.parse(bytes, None).unwrap();
        let root = tree.root_node();
        let token = root.named_child(0).unwrap();
        assert_eq!(token.byte_range(), 1..3);
        assert_eq!(ordinary::parse(" 29").unwrap().number, "number=29");
        let read = |source: &[u8]| ordinary::Root::try_extract(Some(root), source, 0, None);
        assert_eq!(read(bytes).unwrap().number, "number=29");
        for source in [b" \xff!".as_slice(), b" 2"] {
            for error in [
                read(source).unwrap_err(),
                String::try_extract(Some(token), source, 0, None).unwrap_err(),
                WithLeaf::<usize>::try_extract(Some(token), source, 0, Some(&str::len))
                    .unwrap_err(),
            ] {
                assert_eq!(error.byte_span(), 1..3);
                assert!(matches!(
                    error.reason,
                    ParseErrorReason::ConversionFailed(_)
                ));
            }
        }
        let missing = WithLeaf::<usize>::try_extract(Some(token), bytes, 0, None).unwrap_err();
        assert_eq!(missing.byte_span(), 1..3);
        assert!(matches!(
            missing.reason,
            ParseErrorReason::ConversionFailed(message) if message.contains("no transform")
        ));
        assert_eq!(read(bytes).unwrap().number, "number=29");
    }

    #[test]
    fn conversion_stays_distinct_from_depth() {
        let _language = json();
        assert_eq!(number::parse("29").unwrap().number, 29);
        let errors = number::parse("256").unwrap_err();
        assert!(matches!(
            errors[0].reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!((errors[0].start, errors[0].end), (0, 3));
    }

    fn refusal(errors: Vec<ParseError>, at: usize) {
        assert_eq!(errors.len(), 1);
        assert!(
            matches!(
                errors[0].reason,
                ParseErrorReason::RecursionLimit {
                    depth: 1025,
                    limit: 1024
                }
            ),
            "{errors:?}"
        );
        assert_eq!((errors[0].start, errors[0].end), (at, at));
    }

    #[test]
    fn c_backend_reports_the_invalid_leaf_before_typed_extraction() {
        let _language = json();
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                for depth in [2, 4096] {
                    let text = format!("{}@{}", "[".repeat(depth), "]".repeat(depth));
                    for errors in [plain::parse(&text).unwrap_err(), checked::parse(&text).unwrap_err()] {
                        assert_eq!(errors.len(), 1);
                        let mut error = &errors[0];
                        while let ParseErrorReason::FailedNode(inner) = &error.reason {
                            assert_eq!(inner.len(), 1);
                            error = &inner[0];
                        }
                        assert_eq!((error.start, error.end), (depth, depth + 1));
                        assert!(matches!(&error.reason, ParseErrorReason::UnexpectedToken(token) if token == "@"));
                    }
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn c_backend_enforces_the_same_depth_limit() {
        let _language = json();
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                // Whitespace is not part of the refused array. The document is depth zero.
                let spaced = format!("{}   []{}", "[".repeat(1024), "]".repeat(1024));
                refusal(plain::parse(&spaced).unwrap_err(), 1027);
                refusal(checked::parse(&spaced).unwrap_err(), 1027);
                for depth in [1024, 1025, 2048] {
                    let text = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
                    if depth == 1024 {
                        let value = plain::parse(&text).unwrap();
                        let mut current = &value;
                        for _ in 0..depth {
                            current = current.array.as_deref().unwrap();
                        }
                        assert!(current.array.is_none());
                        drop(checked::parse(&text).unwrap());
                    } else {
                        refusal(plain::parse(&text).unwrap_err(), 1024);
                        refusal(checked::parse(&text).unwrap_err(), 1024);
                    }
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
