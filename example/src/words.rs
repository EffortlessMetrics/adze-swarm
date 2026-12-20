#[adze::grammar("words")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug)]
    pub struct Words {
        #[adze::leaf(text = r"if")]
        _keyword: (),
        #[adze::word]
        #[adze::leaf(pattern = r"[a-z_]+", transform = |v| v.to_string())]
        _word: String,
    }

    impl Words {
        pub fn word(&self) -> &str {
            &self._word
        }
    }

    #[adze::extra]
    pub struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

/// A word can carry its original byte range alongside the extracted name.
/// In `let letter = 7`, the first `let` is a keyword and `letter` spans 4..10.
#[adze::grammar("word_binding")]
pub mod binding {
    use adze::Spanned;

    #[adze::language]
    #[derive(Debug)]
    pub struct Binding {
        #[adze::leaf(text = "let")]
        _keyword: (),
        #[adze::word]
        #[adze::leaf(pattern = r"[a-z_]+", transform = |text| text.to_owned())]
        pub name: Spanned<String>,
        #[adze::leaf(text = "=")]
        _equals: (),
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |text| text.parse::<u16>())]
        pub value: u16,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Comment {
        #[adze::leaf(pattern = r"#[^\r\n]*")]
        _text: (),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_grammar() {
        insta::assert_debug_snapshot!(grammar::parse("if"));
        insta::assert_debug_snapshot!(grammar::parse("hello"));
        insta::assert_debug_snapshot!(grammar::parse("ifhello"));
        insta::assert_debug_snapshot!(grammar::parse("if hello"));
    }

    #[test]
    fn words_keyword_boundary() {
        for word in ["iffy", "hello_world", "___"] {
            assert_eq!(grammar::parse(&format!("if {word}")).unwrap().word(), word);
        }
        assert!(grammar::parse("ifhello").is_err());
    }

    #[test]
    fn words_error_cases() {
        // Empty
        assert!(grammar::parse("").is_err());
        // Whitespace only
        assert!(grammar::parse("   ").is_err());
        // Number input
        assert!(grammar::parse("123").is_err());
        // Uppercase
        assert!(grammar::parse("if HELLO").is_err());
    }

    #[test]
    fn words_special_inputs() {
        assert!(grammar::parse("hello").is_err());
        for word in ["abcdefghijklmnop", "a"] {
            assert_eq!(grammar::parse(&format!("if {word}")).unwrap().word(), word);
        }
    }
}
