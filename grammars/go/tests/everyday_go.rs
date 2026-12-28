//! Everyday Go source must give the tree that Go's own parser gives.

#[path = "support/outline.rs"]
mod outline;

use adze_go::grammar::{parse, parse_document};

/// Each `.outline` file was printed from the output of `go/parser` by
/// `support/go_ast_outline.go`, so it is an independent expectation.
fn assert_same_tree_as_go(source: &str, expected: &str) {
    let file = parse(source).unwrap_or_else(|errors| panic!("valid Go was refused: {errors:?}"));
    let actual = outline::source_file(&file);
    for (actual, expected) in actual.lines().zip(expected.lines()) {
        assert_eq!(actual, expected);
    }
    assert_eq!(actual.lines().count(), expected.lines().count());
}

macro_rules! same_tree_as_go {
    ($($name:ident),+ $(,)?) => {$(
        #[test]
        #[cfg_attr(not(feature = "glr"), ignore = "the Go grammar needs glr")]
        fn $name() {
            assert_same_tree_as_go(
                include_str!(concat!("fixtures/", stringify!($name), ".go")),
                include_str!(concat!("fixtures/", stringify!($name), ".outline")),
            );
        }
    )+};
}

same_tree_as_go!(server, generics, concurrency, expressions);

/// Print the declarations of a small file.
fn declarations(source: &str) -> String {
    let source = format!("package p\n{source}");
    let file = parse(&source).unwrap_or_else(|errors| panic!("{source}: {errors:?}"));
    let printed = outline::source_file(&file);
    printed["(file p\n".len()..printed.len() - 1].to_string()
}

fn refused(source: &str) -> bool {
    parse(&format!("package p\n{source}")).is_err()
}

#[test]
#[cfg_attr(not(feature = "glr"), ignore = "the Go grammar needs glr")]
fn line_ends_separate_statements_only_where_one_can_end() {
    let expected = "(func _ f _ (fields) _ (block (expr (call a)) (expr (call b))))";
    for body in [
        "a()\nb()",
        "a();b()",
        "\n\na()\n\n\nb()\n\n",
        " a() // x\n\tb() ",
        "a(\n)\r\nb()",
    ] {
        assert_eq!(
            declarations(&format!("func f() {{{body}}}")),
            expected,
            "{body:?}"
        );
    }
    assert_eq!(
        declarations("var x = 1 +\n\t2"),
        "(var (spec (x) _ ((bin + 1 2))))"
    );
    assert!(refused("func f() { a() b() }"));
    assert!(refused("var x = 1 var y = 2"));
}

#[test]
fn a_line_end_closes_a_part_of_a_header() {
    for (split, joined) in [
        ("if a()\nb { }", "if a(); b { }"),
        ("switch a()\n{ case b: }", "switch a(); { case b: }"),
        ("switch a := b\na { }", "switch a := b; a { }"),
        ("for i := 0\ni < 3\ni++ { }", "for i := 0; i < 3; i++ { }"),
        ("for i := 0;\ni < 3;\ni++ { }", "for i := 0; i < 3; i++ { }"),
        ("for i := 0;\n; i++ { }", "for i := 0; ; i++ { }"),
        ("for ;\ni < 3\n{ }", "for ; i < 3; { }"),
        ("for ;; { }", "for { }"),
    ] {
        assert_eq!(
            declarations(&format!("func f() {{ {split} }}")),
            declarations(&format!("func f() {{ {joined} }}")),
            "{split:?}"
        );
    }
    assert_eq!(
        declarations("func f() { switch a()\n{ case b: } }"),
        "(func _ f _ (fields) _ (block (switch (expr (call a)) _ (clause (b)))))"
    );
    assert!(refused("func f() { if a\n{ } }"));
    assert!(refused("func f() { for a\n{ } }"));
}

#[test]
#[cfg_attr(not(feature = "glr"), ignore = "the Go grammar needs glr")]
fn a_number_has_the_kind_that_its_prefix_gives() {
    fn has(node: &adze::pure_parser::ParsedNode, kind: &str) -> bool {
        node.kind() == kind || node.children().iter().any(|child| has(child, kind))
    }
    for (number, kind) in [
        ("0", "DecimalInteger"),
        ("90", "DecimalInteger"),
        ("0755", "OctalInteger"),
        ("0_7", "OctalInteger"),
        ("0o7", "OctalInteger"),
        ("0x7", "HexadecimalInteger"),
        ("0b1", "BinaryInteger"),
        ("089.5", "DecimalFloat"),
        ("1e3", "DecimalFloat"),
        ("089i", "ImaginaryLiteral"),
    ] {
        let root = adze_go::parse(&format!("package p\nvar x = {number}\n")).unwrap();
        assert!(has(&root, kind), "{number} is not a {kind}");
    }
    assert!(refused("var x = 089"));
}

#[test]
fn a_raw_string_drops_carriage_returns() {
    assert_eq!(
        declarations("var x = `a\r\nb`"),
        "(var (spec (x) _ (`a\nb`)))"
    );
}

#[test]
#[cfg_attr(not(feature = "glr"), ignore = "the Go grammar needs glr")]
fn a_brace_after_a_header_starts_the_body() {
    assert_eq!(
        declarations("func f() { if x == y { z() } }"),
        "(func _ f _ (fields) _ (block (if _ (bin == x y) (block (expr (call z))) _)))"
    );
    assert_eq!(
        declarations("func f() { for _, x := range []T{a} { } }"),
        "(func _ f _ (fields) _ (block (range (_ x) := (lit (array _ T) a) (block))))"
    );
}

#[test]
#[cfg_attr(not(feature = "glr"), ignore = "the Go grammar needs glr")]
fn adjacent_parameter_names_share_a_type() {
    assert_eq!(
        declarations("func f(a, b int, c string)"),
        "(func _ f _ (fields (field (a b) int) (field (c) string)) _ _)"
    );
    assert_eq!(
        declarations("func f(int, string)"),
        "(func _ f _ (fields (field () int) (field () string)) _ _)"
    );
}

#[test]
fn broken_source_is_refused() {
    for source in [
        "func f( {}",
        "func f() { return",
        "func f() { x := }",
        "func f() { if { } }",
        "func f(a int b int) {}",
        "import \"fmt",
        "import fmt",
        "var x",
        "var s = \"one\ntwo\"",
        "var r = 'ab'",
        "type T struct { a, b }",
        "x := 1",
        "func f() { for i := 0; i < 3 { } }",
        "func f() { a[] }",
        "}",
    ] {
        assert!(refused(source), "{source:?} was accepted");
    }
    assert!(
        parse("import \"fmt\"\n").is_err(),
        "the package clause is required"
    );
}

#[test]
#[cfg_attr(not(feature = "glr"), ignore = "the Go grammar needs glr")]
fn a_document_covers_the_whole_file_without_diagnostics() {
    let source = include_str!("fixtures/server.go");
    let document = parse_document(source).unwrap();
    assert!(
        document.diagnostics().is_empty(),
        "{:?}",
        document.diagnostics()
    );
    assert_eq!(document.tree().root().byte_range(), 0..source.len());
}
