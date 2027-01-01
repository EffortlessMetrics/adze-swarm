//! Highlighting of documents, with local names and languages inside others.
#![cfg(all(feature = "pure-rust", feature = "query"))]

use adze::query::{HighlightEvent, HighlightLanguage, HighlightLanguageError, QuerySchemaError};
use adze_example::fielded_precedence_typed_cst_contract::grammar as sums;
use adze_example::ini_file::grammar as ini;

const KEYS: &str = r#"
    (Section name: _ @section)
    (Pair key: _ @key "=" @operator)
    (Comment) @comment
"#;

fn ini_with(highlights: &str, injections: &str, locals: &str) -> HighlightLanguage {
    HighlightLanguage::new("ini", ini::parse_document, highlights, injections, locals).unwrap()
}

fn sum() -> HighlightLanguage {
    let highlights = "(Expr_Add left: _ @left operator: _ @plus right: _ @right)";
    HighlightLanguage::new("sum", sums::parse_document, highlights, "", "").unwrap()
}

/// Write the text with each highlight as `<name:text>`.
fn render<'a>(
    language: &'a HighlightLanguage,
    source: &str,
    others: &'a [&'a HighlightLanguage],
) -> String {
    let document = ini::parse_document(source).unwrap();
    let find = |name: &str| {
        let others = others.iter().copied();
        others.chain([language]).find(|it| it.name() == name)
    };
    let mut text = String::new();
    let mut position = 0;
    let mut open = 0;
    for event in language.highlight(&document, find).unwrap() {
        match event {
            HighlightEvent::Source(range) => {
                assert_eq!(range.start, position);
                position = range.end;
                text.push_str(&source[range]);
            }
            HighlightEvent::Start(name) => {
                open += 1;
                text.push_str(&format!("<{name}:"));
            }
            HighlightEvent::End => {
                open -= 1;
                text.push('>');
            }
        }
    }
    assert_eq!((position, open), (source.len(), 0));
    text
}

#[test]
fn highlights_cover_the_text_in_order() {
    let language = ini_with(KEYS, "", "");
    assert_eq!(
        render(&language, "[é]\n", &[]),
        "[é]\n",
        "an unreadable text stays plain"
    );
    assert_eq!(
        render(&language, "[a]\n# é\nb=1\n", &[]),
        "[<section:a>]\n<comment:# é>\n<key:b><operator:=>1\n"
    );
    assert_eq!(render(&language, "", &[]), "");
}

#[test]
fn the_last_pattern_for_a_node_wins_and_inner_nodes_lie_inside_outer_ones() {
    let language = ini_with(
        r#"(Pair key: _ @any)
           ((Pair key: _ @special) (#eq? @special "b"))
           (Pair) @pair
           (Pair value: _ @_private)"#,
        "",
        "",
    );
    assert_eq!(
        render(&language, "a=1\nb=2", &[]),
        "<pair:<any:a>=1>\n<pair:<special:b>=2>"
    );
}

#[test]
fn a_longer_pattern_later_in_the_query_covers_an_inner_node_at_the_same_place() {
    // Tree-sitter gives out `@pair` only once it has found the value, after
    // the key. TOML queries color a key that way.
    let language = ini_with(
        r#"(Pair key: _ @key) ((Pair value: _ @_v) @pair (#eq? @_v "1"))"#,
        "",
        "",
    );
    let text = render(&language, "a=1\nb=2", &[]);
    assert_eq!(text, "<key:<pair:a=1>>\n<key:b>=2");
    // Every pair has a key, so this pattern has nothing to wait for.
    let language = ini_with("(Pair key: _ @key) (Pair key: _) @pair", "", "");
    assert_eq!(render(&language, "a=1", &[]), "<pair:<key:a>=1>");
}

#[test]
fn recognized_names_replace_the_captures() {
    let query = r#"(Pair key: _ @variable.member.key "=" @operator) (Comment) @comment"#;
    let language = ini_with(query, "", "").recognize(&[
        "member",
        "variable.key",
        "comment.block",
        "operator",
        "key.operator",
    ]);
    assert_eq!(
        render(&language, "# c\na=1", &[]),
        "# c\n<variable.key:a><operator:=>1"
    );
}

#[test]
fn a_reference_has_the_highlight_of_its_definition() {
    let highlights = r#"
        (Section name: _ @section)
        ((Section name: _ @builtin) (#is-not? local))
        (Pair key: _ @key)"#;
    let locals = r#"
        (IniFile) @local.scope
        (Pair key: _ @local.definition value: _ @local.definition-value)
        (Section name: _ @local.reference)"#;
    let source = "[a]\na=1\n[a]\n[b]";
    assert_eq!(
        render(&ini_with(highlights, "", locals), source, &[]),
        "[<builtin:a>]\n<key:a>=1\n[<key:a>]\n[<builtin:b>]"
    );
    // Here each entry is a scope of its own.
    let narrow = format!("{locals} (Entry) @local.scope");
    assert_eq!(
        render(&ini_with(highlights, "", &narrow), source, &[]),
        "[<builtin:a>]\n<key:a>=1\n[<builtin:a>]\n[<builtin:b>]"
    );
}

#[test]
fn a_scope_can_hide_the_names_around_it() {
    let highlights = "(Section name: _ @section) (Pair key: _ @key)";
    let locals = |inherits| {
        format!(
            r#"(Pair key: _ @local.definition) (Section name: _ @local.reference)
               ((Section) @local.scope (#set! local.scope-inherits {inherits}))"#
        )
    };
    let text = |inherits| {
        let language = ini_with(highlights, "", &locals(inherits));
        render(&language, "a=1\n[a]", &[])
    };
    assert_eq!(text("true"), "<key:a>=1\n[<key:a>]");
    assert_eq!(text("false"), "<key:a>=1\n[<section:a>]");
}

#[test]
fn an_injection_names_its_language_in_the_text_or_in_the_query() {
    let sum = sum();
    let fixed = ini_with(
        KEYS,
        r#"((Pair value: _ @injection.content) (#set! injection.language "sum"))"#,
        "",
    );
    assert_eq!(
        render(&fixed, "a=1+2\nb=3", &[&sum]),
        "<key:a><operator:=><left:1><plus:+><right:2>\n<key:b><operator:=>3"
    );
    // The setting belongs to one pattern and not to the one behind it.
    let named = ini_with(
        KEYS,
        r#"((Comment) @injection.content (#set! injection.language "none"))
           (Pair key: _ @injection.language value: _ @injection.content)"#,
        "",
    );
    assert_eq!(
        render(&named, "sum=1+2\nb=1+2", &[&sum]),
        "<key:sum><operator:=><left:1><plus:+><right:2>\n<key:b><operator:=>1+2"
    );
}

#[test]
fn an_injection_can_be_in_its_own_language() {
    let injections = "((Pair value: _ @injection.content) (#set! injection.self))";
    assert_eq!(
        render(&ini_with(KEYS, injections, ""), "a=b=c=1", &[]),
        "<key:a><operator:=><key:b><operator:=><key:c><operator:=>1"
    );
    // This one contains itself.
    let endless = r#"((Section) @injection.content
        (#set! injection.self) (#set! injection.include-children))"#;
    assert_eq!(
        render(&ini_with(KEYS, endless, ""), "[a]", &[]),
        "[<section:a>]"
    );
}

#[test]
fn an_injection_can_be_in_the_language_around_it() {
    let value = |setting| format!("((Pair value: _ @injection.content) (#set! {setting}))");
    let outer = ini_with(KEYS, &value(r#"injection.language "inner""#), "");
    let new = |injections: &str| {
        let highlights = "(Pair key: _ @inner)";
        HighlightLanguage::new("inner", ini::parse_document, highlights, injections, "").unwrap()
    };
    assert_eq!(
        render(&outer, "a=b=c=d=1", &[&new(&value("injection.parent"))]),
        "<key:a><operator:=><inner:b>=<key:c><operator:=><inner:d>=1"
    );
    // At the top no language is around it.
    assert_eq!(
        render(&new(&value("injection.parent")), "a=b=1", &[]),
        "<inner:a>=b=1"
    );
}

#[test]
fn a_combined_injection_reads_its_parts_as_one_text() {
    let sum = sum();
    let source = "a=1+\nb=2";
    let combined = ini_with(
        KEYS,
        r#"((Pair value: _ @injection.content)
            (#set! injection.language "sum") (#set! injection.combined))"#,
        "",
    );
    assert_eq!(
        render(&combined, source, &[&sum]),
        "<key:a><operator:=><left:1><plus:+>\n<key:b><operator:=><right:2>"
    );
}

#[test]
fn an_injection_leaves_out_the_children_of_its_node() {
    // Only the spaces in a pair are its own text.
    let injections =
        |more| format!(r#"((Pair) @injection.content (#set! injection.language "ini") {more})"#);
    let marked =
        HighlightLanguage::new("ini", ini::parse_document, "(Pair key: _ @inner)", "", "").unwrap();
    let text = |more| {
        let outer =
            HighlightLanguage::new("outer", ini::parse_document, KEYS, &injections(more), "")
                .unwrap();
        render(&outer, "a=1", &[&marked])
    };
    assert_eq!(text(""), "<key:a><operator:=>1");
    assert_eq!(
        text("(#set! injection.include-children)"),
        "<inner:a><operator:=>1"
    );
}

#[test]
fn errors_name_the_query_or_the_wrong_document() {
    let new = |highlights, injections, locals| {
        HighlightLanguage::new("ini", ini::parse_document, highlights, injections, locals)
            .unwrap_err()
    };
    assert!(matches!(
        new("(Nothing) @a", "", ""),
        HighlightLanguageError::Highlights(_)
    ));
    assert!(matches!(
        new("", "(Nothing) @a", ""),
        HighlightLanguageError::Injections(_)
    ));
    let error = new("", "", "(Pair");
    assert!(matches!(error, HighlightLanguageError::Locals(_)));
    assert!(error.to_string().starts_with("locals query: "), "{error}");

    let document = sums::parse_document("1+2").unwrap();
    let language = ini_with(KEYS, "", "");
    let result = language.highlight(&document, |_| None);
    assert!(matches!(
        result,
        Err(QuerySchemaError::LanguageMismatch { .. })
    ));
}
