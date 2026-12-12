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
