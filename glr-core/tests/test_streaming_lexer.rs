//! Exercise GLR streaming with the terminal layout extracted from tree-sitter-json.

#[cfg(feature = "json-parity")]
#[path = "support/json_table.rs"]
mod json_table;

// This is a fixture lexer for the valid examples below. Tree-sitter JSON
// shifts quotes and string content separately. It also treats whitespace
// inside a string as significant.
fn lex(input: &str) -> Vec<(&str, u32, u32)> {
    let mut tokens = Vec::new();
    let mut offset = 0;
    let mut quoted = false;
    while offset < input.len() {
        let remaining = &input[offset..];
        let (name, len) = match remaining.as_bytes()[0] {
            b'"' => {
                quoted = !quoted;
                ("\"", 1)
            }
            b'\\' if quoted => ("escape_sequence", 2),
            _ if quoted => (
                "string_content",
                remaining.find(['"', '\\']).expect("closing quote"),
            ),
            b' ' | b'\t' | b'\n' | b'\r' => {
                offset += 1;
                continue;
            }
            b'0'..=b'9' | b'-' => {
                let len = remaining
                    .bytes()
                    .take_while(|b| {
                        b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'e' | b'E' | b'+')
                    })
                    .count();
                ("number", len)
            }
            b't' if remaining.starts_with("true") => ("true", 4),
            b'f' if remaining.starts_with("false") => ("false", 5),
            b'n' if remaining.starts_with("null") => ("null", 4),
            b'{' | b'}' | b'[' | b']' | b':' | b',' => (&remaining[..1], 1),
            _ => panic!("unexpected fixture input at byte {offset}"),
        };
        tokens.push((name, offset as u32, (offset + len) as u32));
        offset += len;
    }
    assert!(!quoted);
    tokens
}

#[test]
fn json_lexer_retains_quoted_content_and_byte_spans() {
    assert_eq!(
        lex(" \"é x\\n\" "),
        [
            ("\"", 1, 2),
            ("string_content", 2, 6),
            ("escape_sequence", 6, 8),
            ("\"", 8, 9)
        ]
    );
}

#[cfg(feature = "json-parity")]
#[test]
fn test_streaming_json_parser() {
    use adze_glr_core::{Driver, LexMode, ts_lexer::NextToken};
    use json_table::{load, symbol};

    let table = load();
    let mut driver = Driver::new(&table);
    for input in [
        "{}",
        "[]",
        r#"{"key": "value"}"#,
        "[1, 2, 3]",
        r#"{"nested": {"object": true}}"#,
        r#"{"é x": [false, null, -1.25e+2, "a\nb"]}"#,
    ] {
        let expected: Vec<NextToken> = lex(input)
            .into_iter()
            .map(|(name, start, end)| NextToken {
                kind: u32::from(symbol(&table, name).0),
                start,
                end,
            })
            .collect();
        let forest = driver
            .parse_streaming(
                input,
                |_, pos, _| {
                    expected
                        .iter()
                        .find(|token| token.start as usize >= pos)
                        .copied()
                },
                None::<fn(&str, usize, &[bool], LexMode) -> Option<NextToken>>,
            )
            .unwrap_or_else(|e| panic!("failed to parse {input}: {e}"));
        let view = forest.view();
        let [root] = view.roots() else {
            panic!("expected one document for {input}, got {:?}", view.roots())
        };
        assert_eq!(view.kind(*root), u32::from(table.start_symbol.0));
        assert_eq!(
            view.span(*root).start..view.span(*root).end,
            0..input.len() as u32
        );

        let mut stack = vec![*root];
        let mut leaves = Vec::new();
        while let Some(node) = stack.pop() {
            let meta = view.error_meta(node);
            assert!(
                !meta.is_error && !meta.missing && meta.cost == 0,
                "recovery in {input}"
            );
            let children = view.best_children(node);
            if children.is_empty() {
                let span = view.span(node);
                leaves.push(NextToken {
                    kind: view.kind(node),
                    start: span.start,
                    end: span.end,
                });
            } else {
                stack.extend(children.iter().rev().copied());
            }
        }
        assert_eq!(leaves, expected, "terminal sequence for {input}");
    }
}
