//! Adze cookbook: small runnable recipes tied to the generated
//! parser/document architecture (issue #882, parent #853).
//!
//! Each recipe is one complete grammar plus tests that compile and run it.
//! The book index lives at `book/src/cookbook.md` and the task-oriented
//! reference at `docs/reference/parser-cookbook.md`; code lives only here
//! so snippets cannot drift from the checked-in proof.

// Recipe 1: arithmetic with typed values and precedence.
// Prerequisites: first-hour path (#874) / book quickstart for project setup.
// Support boundary: typed extraction (Stable); JSON projection (Experimental,
// pinned schema id only). Expected output: exact typed AST, evaluated value,
// and one AdzeDocument backing AST, ranges, and diagnostics. Limitation:
// i64 arithmetic only, no overflow diagnostics (see Recipe 4).
// Proof: cargo test --manifest-path examples/cookbook/Cargo.toml arithmetic -- --nocapture
// ANCHOR: arithmetic
#[adze::grammar("cookbook_arithmetic")]
pub mod arithmetic {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<i64>())] i64),

        #[adze::prec_left(1)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),

        #[adze::prec_left(2)]
        Mul(Box<Expr>, #[adze::leaf(text = "*")] (), Box<Expr>),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }
}
// ANCHOR_END: arithmetic

// Recipe 2: CSV-like delimited repetition.
// Prerequisites: Recipe 1 (grammar module shape, extras).
// Support boundary: typed extraction (Stable). Expected output: exact
// multi-item Vec values. Limitation: identifier-shaped cells only (the
// generated lexer subset); no quoting/escaping.
// Proof: cargo test --manifest-path examples/cookbook/Cargo.toml csv -- --nocapture
#[adze::grammar("cookbook_csv")]
pub mod csv {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Row {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(
            #[adze::leaf(text = ",")]
            ()
        )]
        pub cells: Vec<Cell>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Cell {
        // This recipe accepts identifier cells. Unsupported regex patterns
        // produce a build error during lexer generation.
        #[adze::leaf(pattern = r"[a-zA-Z_][a-zA-Z0-9_]*", transform = |v| v.to_string())]
        pub value: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }
}

// Recipe 3: fixed-order settings with an optional flag, tags and line comments.
// Prerequisites: Recipes 1–2. The example uses typed parsing (Stable).
// Expected: an omitted debug flag stays None, and [] yields an empty Vec.
// Limits: unquoted identifiers, fixed key order, and no trailing commas.
// Run: cargo run --locked --manifest-path examples/cookbook/Cargo.toml --example config
// Test: cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib config_tests
#[adze::grammar("cookbook_config")]
pub mod config {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Config {
        #[adze::leaf(text = "{")]
        _open: (),
        pub host: HostField,
        #[adze::leaf(text = ",")]
        _comma: (),
        pub port: PortField,
        #[adze::leaf(text = ",")]
        _comma2: (),
        // The optional clause owns its trailing comma. `tags` is always required.
        pub debug: Option<DebugFlag>,
        pub tags: TagsClause,
        #[adze::leaf(text = "}")]
        _close: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct HostField {
        #[adze::leaf(text = "host")]
        _host: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        pub name: Identifier,
    }

    #[derive(Debug, PartialEq)]
    pub struct PortField {
        #[adze::leaf(text = "port")]
        _port: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        pub value: PortNumber,
    }

    #[derive(Debug, PartialEq)]
    pub struct PortNumber {
        #[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<i64>())]
        pub value: i64,
    }

    #[derive(Debug, PartialEq)]
    pub struct DebugFlag {
        #[adze::leaf(text = "debug")]
        _debug: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        pub enabled: Bool,
        #[adze::leaf(text = ",")]
        _comma: (),
    }

    // ANCHOR: config_tags
    #[derive(Debug, PartialEq)]
    pub struct TagsClause {
        #[adze::leaf(text = "tags")]
        _tags: (),
        #[adze::leaf(text = ":")]
        _colon: (),
        #[adze::leaf(text = "[")]
        _open: (),
        #[adze::repeat(non_empty = false)]
        #[adze::delimited(
            #[adze::leaf(text = ",")]
            ()
        )]
        pub tags: Vec<Identifier>,
        #[adze::leaf(text = "]")]
        _close: (),
    }
    // ANCHOR_END: config_tags

    #[derive(Debug, PartialEq)]
    pub enum Bool {
        True(TrueKw),
        False(FalseKw),
    }

    #[derive(Debug, PartialEq)]
    pub struct TrueKw {
        #[adze::leaf(text = "true")]
        _t: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct FalseKw {
        #[adze::leaf(text = "false")]
        _f: (),
    }

    #[derive(Debug, PartialEq)]
    pub struct Identifier {
        #[adze::word]
        #[adze::leaf(pattern = r"[a-zA-Z_][a-zA-Z0-9_]*", transform = |v| v.to_string())]
        pub name: String,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Comment {
        #[adze::leaf(pattern = r"#[^\r\n]*")]
        _text: (),
    }
}

// Recipe 4: fallible numeric conversion with structured failure (no unwrap
// on user input). Prerequisites: Recipe 1. Support boundary: typed
// extraction (Stable); conversion failure is a structured diagnostic, not a
// panic. Expected output: valid values keep exact shape; `256` fails as
// ConversionFailed over bytes 0..3. Limitation: single u8 leaf grammar.
// Proof: cargo test --manifest-path examples/cookbook/Cargo.toml fallible -- --nocapture
#[adze::grammar("cookbook_fallible")]
pub mod fallible {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Number(#[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<u8>())] u8),

        #[adze::prec_left(1)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }
}

// Recipe 5: nested block comments from a Rust external scanner (Experimental).
// Prerequisites: Recipe 1. The parser calls `NestedComment` between tokens
// because no rule uses `Comment`. Expected output: the typed words, plus one
// `Comment` node with exact bytes for each comment in the document.
// Limits: lowercase ASCII words. An unterminated comment is a syntax error.
// Run: cargo run --locked --manifest-path examples/cookbook/Cargo.toml --example external_scanner
#[adze::grammar("cookbook_comments")]
pub mod comments {
    #[adze::external_scanner]
    type Scanner = super::NestedComment;

    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Words {
        #[adze::repeat(non_empty = true)]
        pub words: Vec<Word>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Word {
        #[adze::leaf(pattern = r"[a-z]+", transform = |v| v.to_string())]
        pub text: String,
    }

    // No field has this type, so a comment can appear between any tokens.
    #[adze::external]
    pub struct Comment;

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }
}

use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};

/// Position of `Comment` among the grammar's `#[adze::external]` types.
const BLOCK_COMMENT: u16 = 0;

/// Recognizes `/* ... */` with comments nested to any depth.
#[derive(Default)]
pub struct NestedComment;

impl ExternalScanner for NestedComment {
    fn scan(&mut self, lexer: &mut dyn Lexer, valid_symbols: &[bool]) -> Option<ScanResult> {
        // The parser lists which external tokens it can accept here.
        if valid_symbols.get(usize::from(BLOCK_COMMENT)) != Some(&true) {
            return None;
        }
        let mut depth = 0_usize;
        let mut length = 0_usize;
        loop {
            // End of input inside a comment returns `None`: no token.
            let width = match (lexer.lookahead_n(0)?, lexer.lookahead_n(1)) {
                (b'/', Some(b'*')) => {
                    depth += 1;
                    2
                }
                (b'*', Some(b'/')) if depth > 0 => {
                    depth -= 1;
                    2
                }
                // Look before advancing. Nothing is consumed on a mismatch.
                _ if depth == 0 => return None,
                // One step over CRLF consumes both bytes.
                (b'\r', Some(b'\n')) => 2,
                _ => 1,
            };
            lexer.advance(width);
            length += width;
            if depth == 0 {
                lexer.mark_end();
                return Some(ScanResult {
                    symbol: BLOCK_COMMENT,
                    length,
                });
            }
        }
    }

    // The depth never outlives one token, so there is no state to save.
    fn serialize(&self, _buffer: &mut Vec<u8>) {}

    fn deserialize(&mut self, _buffer: &[u8]) {}
}

#[cfg(test)]
mod arithmetic_tests {
    use super::arithmetic::{self, Expr};
    use adze::document::ParseOutcome;

    fn eval(expr: &Expr) -> i64 {
        match expr {
            Expr::Number(n) => *n,
            Expr::Add(l, _, r) => eval(l) + eval(r),
            Expr::Mul(l, _, r) => eval(l) * eval(r),
        }
    }

    #[test]
    fn cookbook_arithmetic_precedence_is_exact() {
        assert_eq!(
            arithmetic::parse("1 + 2 * 3").expect("should parse"),
            Expr::Add(
                Box::new(Expr::Number(1)),
                (),
                Box::new(Expr::Mul(
                    Box::new(Expr::Number(2)),
                    (),
                    Box::new(Expr::Number(3)),
                )),
            )
        );
    }

    #[test]
    fn cookbook_arithmetic_evaluates_typed_values() {
        let expr = arithmetic::parse("1 + 2 * 3").expect("should parse");
        assert_eq!(eval(&expr), 7);
    }

    #[test]
    fn cookbook_arithmetic_parse_and_document_agree() {
        let source = "1 + 2 * 3";
        let typed: Expr = arithmetic::parse(source).expect("typed parse works");
        let doc = arithmetic::parse_document(source).expect("document parses");
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        assert!(doc.diagnostics().is_empty());
        assert_eq!(doc.source_text(), source);
        assert_eq!(doc.source_slice(0..1), Some("1"));
        assert_eq!(doc.source_slice(4..5), Some("2"));
        assert_eq!(doc.ast::<Expr>().expect("document AST works"), typed);
    }

    #[test]
    fn cookbook_arithmetic_bad_input_reports_span() {
        let source = "1 + @";
        let errors = arithmetic::parse(source).expect_err("bad input fails");
        assert_eq!(errors[0].byte_span(), 4..5);
        let rendered = errors[0].display_with_source(source).to_string();
        assert!(rendered.contains("bytes 4..5"));
    }

    #[cfg(feature = "serialization")]
    #[test]
    fn cookbook_arithmetic_document_json_has_pinned_schema() {
        let doc = arithmetic::parse_document("1 + 2").expect("document parses");
        let json = doc.to_json_value().to_string();
        assert!(json.contains(adze::document::ADZE_DOCUMENT_JSON_SCHEMA));
        assert!(json.contains("\"complete\""));
    }
}

#[cfg(test)]
mod csv_tests {
    use super::csv::{self, Cell, Row};

    fn values(row: &Row) -> Vec<&str> {
        row.cells.iter().map(|c| c.value.as_str()).collect()
    }

    #[test]
    fn cookbook_csv_multi_item_row_is_exact() {
        assert_eq!(
            csv::parse("a,b,c").expect("should parse"),
            Row {
                cells: vec![
                    Cell {
                        value: "a".to_string()
                    },
                    Cell {
                        value: "b".to_string()
                    },
                    Cell {
                        value: "c".to_string()
                    },
                ]
            }
        );
    }

    #[test]
    fn cookbook_csv_whitespace_extra_is_ignored() {
        let row = csv::parse("a, b ,c").expect("should parse");
        assert_eq!(values(&row), vec!["a", "b", "c"]);
    }

    #[test]
    fn cookbook_csv_single_item_and_empty_input() {
        assert_eq!(
            values(&csv::parse("solo").expect("single item")),
            vec!["solo"]
        );
        assert!(csv::parse("").is_err(), "empty input fails");
    }
}

#[cfg(test)]
mod config_tests {
    use super::config::{self, Bool, Config, DebugFlag};
    use adze::document::ParseOutcome;

    fn clean_config(source: &str) -> Config {
        let parsed = config::parse(source).expect("valid settings");
        let document = config::parse_document(source).expect("settings document");
        assert_eq!(document.outcome(), ParseOutcome::Complete);
        assert!(document.diagnostics().is_empty());
        assert_eq!(document.source_text(), source);
        assert_eq!(document.ast::<Config>().expect("document AST"), parsed);
        parsed
    }

    #[test]
    fn cookbook_config_full_object_is_exact() {
        let parsed = config::parse("{ host: web, port: 8080, debug: true, tags: [a, b] }")
            .expect("should parse");
        // Token leaves (`{`, `,`, keywords) are private parser detail; the
        // exact-value assertions below read the public semantic fields.
        assert_eq!(parsed.host.name.name, "web");
        assert_eq!(parsed.port.value.value, 8080);
        assert!(
            matches!(
                parsed.debug,
                Some(DebugFlag {
                    enabled: Bool::True(_),
                    ..
                })
            ),
            "debug flag should be present and true"
        );
        let tags: Vec<&str> = parsed.tags.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(tags, vec!["a", "b"]);
    }

    #[test]
    fn cookbook_config_optional_flag_preserves_the_following_list() {
        let source = "{ host: web, port: 8080, tags: [green, blue, green] }";
        let parsed = clean_config(source);
        assert!(parsed.debug.is_none());
        assert_eq!(parsed.host.name.name, "web");
        assert_eq!(parsed.port.value.value, 8080);
        let tags: Vec<_> = parsed
            .tags
            .tags
            .iter()
            .map(|tag| tag.name.as_str())
            .collect();
        assert_eq!(tags, ["green", "blue", "green"]);
    }

    #[test]
    fn cookbook_config_empty_tag_list_is_empty() {
        let source = "{ host: api, port: 80, debug: false, tags: [] }";
        let parsed = clean_config(source);
        assert!(matches!(
            parsed.debug.map(|flag| flag.enabled),
            Some(Bool::False(_))
        ));
        assert!(parsed.tags.tags.is_empty());

        let minimal = clean_config("{ host: api, port: 80, tags: [] }");
        assert!(minimal.debug.is_none());
        assert!(minimal.tags.tags.is_empty());
    }

    #[test]
    fn cookbook_config_comments_are_ignored_at_token_boundaries() {
        let plain = "{ host: api, port: 443, debug: true, tags: [v1, v2] }";
        let source = "# service\r\n{ host: api, port: 443, # port\n\
                      debug: true, tags: [v1, # café\nv2] } # end";
        let parsed = clean_config(source);
        assert_eq!(parsed, config::parse(plain).expect("uncommented input"));
        let empty = clean_config("{ host: api, port: 443, tags: [# no tags\r\n] }");
        assert!(empty.debug.is_none());
        assert!(empty.tags.tags.is_empty());
    }

    #[test]
    fn cookbook_config_multiline_whitespace_is_ignored() {
        let source = "{ host: web,\nport: 80,\ndebug: true,\ntags: [a] }";
        let parsed = config::parse(source).expect("should parse");
        assert_eq!(parsed.port.value.value, 80);
        let tags: Vec<&str> = parsed.tags.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(tags, vec!["a"]);
    }

    #[test]
    fn cookbook_config_keywords_survive_as_identifiers() {
        // Identifier values may start with or contain keyword text; the
        // generated lexer keeps the whole identifier (`hostname`, `truex`).
        let source = "{ host: hostname, port: 1, debug: true, tags: [truex, hostname] }";
        let parsed = config::parse(source).expect("should parse");
        assert_eq!(parsed.host.name.name, "hostname");
        let tags: Vec<&str> = parsed.tags.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(tags, vec!["truex", "hostname"]);

        // A position that expects only an identifier can also use the
        // same text as a keyword. The boolean slot still requires a keyword.
        let source = "{ host: host, port: 1, debug: true, tags: [debug, true] }";
        let parsed = config::parse(source).expect("keyword text in identifier positions");
        assert_eq!(parsed.host.name.name, "host");
        let tags: Vec<&str> = parsed.tags.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(tags, ["debug", "true"]);
        let invalid = "{ host: host, port: 1, debug: truex, tags: [debug, true] }";
        let start = invalid.find("truex").unwrap();
        let errors = config::parse(invalid).unwrap_err();
        assert_eq!(errors[0].start, start);
        let document = config::parse_document(invalid).unwrap();
        assert_eq!(document.diagnostics()[0].start_byte, start);
        assert_eq!(document.diagnostics()[0].expected, ["false", "true"]);
        assert!(document.ast::<config::Config>().is_err());
    }

    #[test]
    fn cookbook_config_bad_value_fails() {
        let source = "{ host: web, port: eighty, tags: [] }";
        let errors = config::parse(source).expect_err("a port must be numeric");
        assert_eq!(errors[0].byte_span(), 19..25);
        assert_eq!(errors[0].expected, ["number"]);
    }

    #[test]
    fn cookbook_config_omission_cannot_hide_a_missing_value() {
        for (source, span, expected) in [
            ("{ host: web, port: 80, debug: , tags: [] }", 30..31, "true"),
            ("{ host: web, port: 80, debug: true tags: [] }", 35..39, ","),
            ("{ host: web, port: 80, tags: [,x] }", 30..31, "identifier"),
            (
                "{ host: web, port: 80, tags: [x,,y] }",
                32..33,
                "identifier",
            ),
            ("{ host: web, port: 80, tags: [x,] }", 32..33, "identifier"),
        ] {
            let errors = config::parse(source).expect_err(source);
            assert_eq!(errors[0].byte_span(), span, "{source}");
            assert!(
                errors[0].expected.iter().any(|token| token == expected),
                "{source}"
            );

            let document = config::parse_document(source).expect("diagnostic document");
            let first = &document.diagnostics()[0];
            assert_eq!(first.start_byte..first.end_byte, span, "{source}");
            assert!(document.ast::<Config>().is_err(), "{source}");
        }
    }

    #[test]
    fn cookbook_config_false_keyword_parses() {
        let parsed =
            config::parse("{ host: web, port: 1, debug: false, tags: [a] }").expect("should parse");
        assert!(matches!(
            parsed.debug,
            Some(DebugFlag {
                enabled: Bool::False(_),
                ..
            })
        ));
    }
}

#[cfg(test)]
mod fallible_tests {
    use super::fallible::{self, Expr};
    use adze::document::ParseOutcome;
    use adze::errors::ParseErrorReason;

    #[test]
    fn cookbook_fallible_valid_values_keep_exact_shape() {
        assert_eq!(
            fallible::parse("200").expect("should parse"),
            Expr::Number(200)
        );
        assert_eq!(
            fallible::parse("200 + 55").expect("should parse"),
            Expr::Add(Box::new(Expr::Number(200)), (), Box::new(Expr::Number(55)))
        );
    }

    #[test]
    fn cookbook_fallible_overflow_is_structured_not_panic() {
        let source = "256";
        let errors = fallible::parse(source).expect_err("u8 overflow fails");
        assert!(
            matches!(errors[0].reason, ParseErrorReason::ConversionFailed(_)),
            "got: {:?}",
            errors[0].reason
        );
        assert_eq!(errors[0].byte_span(), 0..3);
        let rendered = errors[0].display_with_source(source).to_string();
        assert!(rendered.contains("leaf conversion failed"));
        assert!(rendered.contains("bytes 0..3"));
    }

    #[test]
    fn cookbook_fallible_document_keeps_syntax_outcome_but_ast_fails() {
        let doc = fallible::parse_document("256").expect("document is still built");
        assert_eq!(doc.outcome(), ParseOutcome::Complete);
        let errors = doc.ast::<Expr>().expect_err("AST conversion fails");
        assert!(
            errors
                .iter()
                .any(|e| matches!(e.reason, ParseErrorReason::ConversionFailed(_))),
            "got: {:?}",
            errors.iter().map(|e| &e.reason).collect::<Vec<_>>()
        );
    }
}
