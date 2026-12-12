#[adze::grammar("json_like")]
pub mod grammar {
    /// A simple JSON-like object: `{ "key": 123, "other": 456 }`
    #[adze::language]
    #[derive(Debug)]
    pub struct Object {
        #[adze::leaf(text = "{")]
        _open: (),
        #[adze::delimited(
            #[adze::leaf(text = ",")]
            ()
        )]
        pub(super) entries: Vec<Entry>,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    #[derive(Debug)]
    pub struct Entry {
        #[adze::leaf(pattern = r#""[^"]*""#, transform = |v| v[1..v.len()-1].to_string())]
        pub(super) key: String,
        #[adze::leaf(text = ":")]
        _colon: (),
        #[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())]
        pub(super) value: i32,
    }

    #[adze::extra]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _whitespace: (),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_like_empty_object() {
        insta::assert_debug_snapshot!(grammar::parse("{}"));
    }

    fn entries(input: &str) -> Vec<(String, i32)> {
        grammar::parse(input)
            .unwrap()
            .entries
            .into_iter()
            .map(|e| (e.key, e.value))
            .collect()
    }

    #[test]
    fn json_like_single_entry() {
        assert_eq!(entries(r#"{ "name": 42 }"#), [("name".into(), 42)]);
    }

    #[test]
    fn json_like_multiple_entries() {
        assert_eq!(
            entries(r#"{ "a": 1, "b": 2, "c": 3 }"#),
            [("a".into(), 1), ("b".into(), 2), ("c".into(), 3)]
        );
    }

    #[test]
    fn json_like_error_cases() {
        // Missing braces
        assert!(grammar::parse(r#""a": 1"#).is_err());
        // Missing colon
        assert!(grammar::parse(r#"{ "a" 1 }"#).is_err());
        // Empty input
        assert!(grammar::parse("").is_err());
    }
}
