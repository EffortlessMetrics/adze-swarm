//! Exercise the actual generated matchers through both public parse paths.
#[adze::grammar("upper_marker")]
pub mod marker {
    use adze::Spanned;

    #[derive(Debug)]
    #[adze::language]
    pub struct Tag {
        #[adze::leaf(text = "<")]
        _open: (),
        #[adze::leaf(pattern = r"[A-Z]+")]
        pub name: Spanned<String>,
        #[adze::leaf(text = ">")]
        _close: (),
    }
}

#[adze::grammar("ascii_record")]
pub mod record {
    #[derive(Debug)]
    #[adze::language]
    pub struct Record {
        #[adze::word]
        #[adze::leaf(pattern = r"[A-Z_]+")]
        pub key: String,
        #[adze::leaf(text = ":")]
        _separator: (),
        #[adze::leaf(pattern = r"[0-9a-f]+")]
        pub hex: String,
        #[adze::leaf(text = "/")]
        _slash: (),
        #[adze::leaf(pattern = r"[a-cX-Z]")]
        pub suffix: String,
    }
}

#[test]
fn test_uppercase_ranges_consume_only_the_declared_bytes() {
    for input in ["<A>", "<Z>", "<ADZE>", "<XYZABC>"] {
        let doc = marker::parse_document(input).unwrap();
        assert!(
            doc.diagnostics().is_empty(),
            "{input}: {:?}",
            doc.diagnostics()
        );
        for tag in [
            marker::parse(input).unwrap(),
            doc.ast::<marker::Tag>().unwrap(),
        ] {
            assert_eq!(tag.name.value, input[1..input.len() - 1]);
            assert_eq!(tag.name.span, (1, input.len() - 1));
        }
    }
    for input in ["<>", "<a>", "<_>", "<0>", "<ABc>", "<Å>", "<A\0B>"] {
        assert!(marker::parse(input).is_err(), "{input:?}");
    }
}

#[test]
fn test_word_hex_and_single_character_classes_preserve_their_own_ranges() {
    for (input, key, hex, suffix) in [("A:0/X", "A", "0", "X"), ("Q_Z:7af/c", "Q_Z", "7af", "c")] {
        let doc = record::parse_document(input).unwrap();
        assert!(
            doc.diagnostics().is_empty(),
            "{input}: {:?}",
            doc.diagnostics()
        );
        for result in [
            record::parse(input).unwrap(),
            doc.ast::<record::Record>().unwrap(),
        ] {
            assert_eq!(
                (
                    result.key.as_str(),
                    result.hex.as_str(),
                    result.suffix.as_str()
                ),
                (key, hex, suffix)
            );
        }
    }
    for input in [
        "a:0/X", "A2:0/X", "A:g/a", "A:FF/a", "A:a/d", "A:a/XX", "A:a/é",
    ] {
        assert!(record::parse(input).is_err(), "{input:?}");
    }
}

#[adze::grammar("ascii_controls")]
pub mod controls {
    #[derive(Debug)]
    #[adze::language]
    pub struct Controls {
        #[adze::leaf(pattern = r"[\x00-\x02\x7f]+")]
        pub bytes: String,
    }
}

#[test]
fn test_class_at_end_of_input_distinguishes_nul_from_eof() {
    for input in ["\0", "\x7f\0\x01\x02", "\0\0\0"] {
        let doc = controls::parse_document(input).unwrap();
        assert!(
            doc.diagnostics().is_empty(),
            "{input:?}: {:?}",
            doc.diagnostics()
        );
        assert_eq!(controls::parse(input).unwrap().bytes, input);
        assert_eq!(doc.ast::<controls::Controls>().unwrap().bytes, input);
    }
    for input in ["", "\x03", "\0x", "\0λ"] {
        assert!(controls::parse(input).is_err(), "{input:?}");
    }
}
