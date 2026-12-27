// Compiled verbatim in the native and both Tree-sitter consumers. The root type
// has the name of the rule that adze otherwise puts around a root type.
#[adze::grammar("struct_source_file")]
mod struct_source_file {
    #[adze::language]
    #[allow(non_camel_case_types)]
    #[derive(Debug, PartialEq)]
    pub struct source_file {
        #[adze::leaf(pattern = "[0-9]+", transform = |s| s.to_string())]
        pub text: String,
    }
}

#[adze::grammar("enum_source_file")]
mod enum_source_file {
    #[derive(Debug, PartialEq)]
    pub struct Name(#[adze::leaf(pattern = "[a-z]+", transform = |s| s.to_string())] pub String);

    #[adze::language]
    #[allow(non_camel_case_types)]
    #[derive(Debug, PartialEq)]
    pub enum source_file {
        Number(#[adze::leaf(pattern = "[0-9]+", transform = |s| s.parse().unwrap())] u8),
        Nothing(#[adze::leaf(text = "-")] ()),
        Word(Name),
        Pair(Name, #[adze::leaf(text = "=")] (), Name),
        Nested(
            #[adze::leaf(text = "(")] (),
            Box<source_file>,
            #[adze::leaf(text = ")")] (),
        ),
    }

    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " +")]
        _space: (),
    }
}

#[cfg(test)]
mod source_file_tests {
    use super::{enum_source_file, struct_source_file};
    use enum_source_file::{Name, source_file as Item};

    fn items() -> Vec<(&'static str, Item)> {
        let name = |text: &str| Name(text.into());
        let pair = || Item::Pair(name("a"), (), name("b"));
        vec![
            ("7", Item::Number(7)),
            (" - ", Item::Nothing(())),
            ("ab", Item::Word(name("ab"))),
            ("a = b", pair()),
            ("(7)", Item::Nested((), Box::new(Item::Number(7)), ())),
            (
                "( (a=b) )",
                Item::Nested((), Box::new(Item::Nested((), Box::new(pair()), ())), ()),
            ),
        ]
    }

    #[test]
    fn a_struct_named_source_file_keeps_its_value() {
        assert_eq!(struct_source_file::parse("123").unwrap().text, "123");
        assert!(struct_source_file::parse("x").is_err());
    }

    #[test]
    fn an_enum_named_source_file_keeps_its_variant() {
        for (source, expected) in items() {
            assert_eq!(
                enum_source_file::parse(source).unwrap(),
                expected,
                "{source}"
            );
        }
        assert!(enum_source_file::parse("a =").is_err());
    }

    #[cfg(feature = "pure-rust")]
    #[test]
    fn the_document_gives_the_same_value() {
        let document = struct_source_file::parse_document("123").unwrap();
        let value = document.ast::<struct_source_file::source_file>().unwrap();
        assert_eq!(value.text, "123");
        for (source, expected) in items() {
            let document = enum_source_file::parse_document(source).unwrap();
            assert_eq!(document.ast::<Item>().unwrap(), expected, "{source}");
            let root = document.tree().root_id();
            let value = document.ast_from_node::<Item>(root).unwrap();
            assert_eq!(value.value(), &expected, "{source}");
            let value = document.ast::<Box<Item>>();
            assert_eq!(*value.unwrap(), expected, "{source}");
        }
    }
}
