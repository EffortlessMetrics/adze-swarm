//! The tool sees grammar attributes before the Rust macro can diagnose them.

use std::fs;

use assert_cmd::cargo::cargo_bin_cmd;

#[test]
fn test_unsupported_starter_pattern_points_to_the_literal_and_preserves_the_parser() {
    let dir = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("adze")
        .current_dir(dir.path())
        .args(["init", "calc"])
        .assert()
        .success();
    let project = dir.path().join("calc");
    let source = project.join("src/grammar.rs");
    let parser = project.join("target/adze-build/grammar_calc/parser_calc.rs");
    let valid = fs::read_to_string(&source).unwrap();
    let pattern = "[0-9]+$";
    let literal = format!("r\"{pattern}\"");
    // A non-ASCII comment distinguishes character offsets from byte offsets.
    let broken = valid.replacen(r#"r"\d+""#, &format!("/* π */ {literal}"), 1);
    let (index, line) = broken
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(&literal))
        .unwrap();
    let column = line.split_once(&literal).unwrap().0.chars().count() + 1;
    let location = format!("grammar.rs:{}:{column}:", index + 1);
    let build = || {
        cargo_bin_cmd!("adze")
            .current_dir(&project)
            .args(["build", "."])
            .assert()
            .success();
    };
    build();
    let before = fs::read(&parser).unwrap();
    fs::write(&source, &broken).unwrap();
    for args in [
        ["check", "src/grammar.rs"],
        ["check", "src/lib.rs"],
        ["doc", "src/lib.rs"],
        ["stats", "src/lib.rs"],
        ["build", "."],
    ] {
        let failed = cargo_bin_cmd!("adze")
            .current_dir(&project)
            .args(args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        for message in [
            &location,
            "Expr::Number",
            "adze::leaf",
            pattern,
            "unsupported lexical pattern",
        ] {
            assert!(stderr.contains(message), "missing {message:?}: {stderr}");
        }
        assert_eq!(fs::read(&parser).unwrap(), before);
        assert_eq!(fs::read_to_string(&source).unwrap(), broken);
    }
    fs::write(&source, valid).unwrap();
    build();
}

#[test]
fn test_lexer_rejections_name_the_field_or_variant_and_explain_the_reason_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("lib.rs");
    let grammar = dir.path().join("syntax.rs");
    fs::write(&root, "mod syntax;").unwrap();
    for (kind, value, reason) in [
        ("pattern", "(?=a)a", "positive lookahead"),
        ("pattern", "", "empty"),
        ("text", "", "zero-width"),
        ("pattern", "[Z-A]", "unsupported lexical pattern"),
        ("pattern", "[0-9]+$", "unsupported lexical pattern"),
    ] {
        let literal = format!("r\"{value}\"");
        let leaf = format!("#[adze::leaf({kind} = {literal})]");
        for (item, owner) in [
            (
                format!(
                    "struct Entry {{ #[adze::leaf(text = \":\")] prefix: (), {leaf} value: String }}"
                ),
                "field `value`",
            ),
            (
                format!("enum Entry {{ Word({leaf} String) }}"),
                "Entry::Word",
            ),
            (
                format!("enum Entry {{ {leaf} Word(String) }}"),
                "Entry::Word",
            ),
        ] {
            let location = format!("syntax.rs:4:{}:", item.find(&literal).unwrap() + 1);
            fs::write(
                &grammar,
                format!(
                    "#[adze::grammar(\"custom_name\")]\nmod rules {{\n#[adze::language]\n{item}\n}}"
                ),
            )
            .unwrap();
            let result = cargo_bin_cmd!("adze")
                .arg("check")
                .arg(&root)
                .assert()
                .failure();
            let error = String::from_utf8_lossy(&result.get_output().stderr);
            for expected in [
                &location,
                owner,
                "custom_name",
                "Entry",
                "adze::leaf",
                reason,
            ] {
                assert!(
                    error.contains(expected),
                    "missing {expected:?} for {item}: {error}"
                );
            }
            assert!(
                error.matches("unsupported lexical pattern").count() <= 1,
                "{error}"
            );
        }
    }
}

#[test]
fn test_missing_leaf_comma_reports_the_starter_declaration_and_preserves_the_parser() {
    let dir = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("adze")
        .current_dir(dir.path())
        .args(["init", "calc"])
        .assert()
        .success();
    let project = dir.path().join("calc");
    let source = project.join("src/grammar.rs");
    let parser = project.join("target/adze-build/grammar_calc/parser_calc.rs");
    let valid = fs::read_to_string(&source).unwrap();
    let broken = valid.replacen(", try_transform", " try_transform", 1);
    assert_ne!(valid, broken);
    let (index, line) = broken
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("try_transform"))
        .unwrap();
    let column = line.find("try_transform").unwrap() + 1;
    let location = format!("grammar.rs:{}:{column}", index + 1);

    let build = || {
        cargo_bin_cmd!("adze")
            .current_dir(&project)
            .args(["build", "."])
            .assert()
            .success();
    };
    build();
    let before = fs::read(&parser).unwrap();
    fs::write(&source, &broken).unwrap();
    for args in [["check", "src/grammar.rs"], ["build", "."]] {
        let failed = cargo_bin_cmd!("adze")
            .current_dir(&project)
            .args(args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        for message in [&location, "adze::leaf", "Expr::Number", "expected `,`"] {
            assert!(stderr.contains(message), "missing {message:?}: {stderr}");
        }
        assert!(!stderr.contains("Symbol 'i32'"), "{stderr}");
        assert!(!stderr.contains("grammar.js"), "{stderr}");
        assert_eq!(fs::read(&parser).unwrap(), before);
        assert_eq!(fs::read_to_string(&source).unwrap(), broken);
    }
    fs::write(&source, valid).unwrap();
    build();
}

#[test]
fn test_malformed_operator_leaf_cannot_become_an_ordinary_field() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("syntax.rs");
    let grammar = r#"
        #[adze::grammar("words")]
        mod words {
            #[adze::language]
            enum Expr {
                Word(#[adze::leaf(text = "word")] ()),
                #[adze::prec_left(1)]
                Add(Box<Expr>, #[adze::leaf(text = "+" transform = |_| ())] (), Box<Expr>),
            }
        }
    "#;
    fs::write(&file, grammar).unwrap();
    let failed = cargo_bin_cmd!("adze")
        .arg("check")
        .arg(&file)
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
    for message in ["syntax.rs:8:", "adze::leaf", "Expr::Add", "expected `,`"] {
        assert!(stderr.contains(message), "missing {message:?}: {stderr}");
    }
    fs::write(&file, grammar.replace(" transform", ", transform")).unwrap();
    cargo_bin_cmd!("adze")
        .arg("check")
        .arg(file)
        .assert()
        .success();
}

#[test]
fn test_ambiguous_inlined_declarations_never_guess_a_filename() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("lib.rs");
    let grammar = r#"
        #[adze::grammar("left")]
        mod grammar {
            #[adze::language]
            pub struct Token {
                #[adze::leaf(pattern = "[a-z]+" transform = |s| s.to_owned())]
                pub word: String,
            }
        }
    "#;
    // The parser strips a byte-order mark or shebang, so comparing raw
    // byte offsets can pick the wrong file even for identical declarations.
    let other = grammar.replace("left", "also");
    let different = other.replace("a-z", "A-Z");
    for (prefix, second_prefix, second, line) in [
        ("", "", &other, 6),
        ("\u{feff}", "", &other, 6),
        ("#!/bin/example\n", "\n", &other, 7),
        ("", "", &different, 6),
        ("\u{feff}", "", &different, 6),
        ("#!/bin/example\n", "\n", &different, 7),
    ] {
        let first = format!("{prefix}{grammar}");
        let other = format!("{second_prefix}{second}");
        // Both declarations can have identical text at identical offsets.
        // Reverse the traversal to prove the location follows the failed span.
        for (selected, bad, owner, rejected, sibling) in [
            ("first", &first, "left", "other", &other),
            ("other", &other, "also", "first", &first),
        ] {
            fs::write(dir.path().join(format!("{selected}.rs")), bad).unwrap();
            // Also put a valid declaration first. Keep the line and column
            // coverage identical, so the builder must use the second file's span.
            for (order, source) in [
                (format!("mod {selected}; mod {rejected};"), sibling.clone()),
                (
                    format!("mod {rejected}; mod {selected};"),
                    sibling.replace(" transform", ",transform"),
                ),
            ] {
                fs::write(dir.path().join(format!("{rejected}.rs")), source).unwrap();
                fs::write(&root, order).unwrap();
                let failed = cargo_bin_cmd!("adze")
                    .arg("check")
                    .arg(&root)
                    .assert()
                    .failure();
                let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
                for message in [owner, "Token", "field `word`", "adze::leaf", "expected `,`"] {
                    assert!(stderr.contains(message), "missing {message:?}: {stderr}");
                }
                assert!(!stderr.contains(&format!("{rejected}.rs:")), "{stderr}");
                assert!(
                    stderr.contains(&format!("{selected}.rs:{line}:49:")),
                    "{stderr}"
                );
            }
        }
    }
}

#[test]
fn test_check_reports_a_container_without_an_inner_type() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("grammar.rs");
    let check_source = |grammar: String| {
        fs::write(&source, grammar).unwrap();
        cargo_bin_cmd!("adze")
            .current_dir(dir.path())
            .args(["check", "grammar.rs"])
            .assert()
    };
    let check = |unit: &str, delimiter: &str| {
        check_source(format!(
            r#"#[adze::grammar("series")]
mod grammar {{
    #[adze::language]
    pub struct Series {{
        #[adze::leaf(text = "x")]
        unit: {unit},
        #[adze::delimited({delimiter})]
        #[adze::leaf(pattern = r"\d+")]
        numbers: Vec<String>,
    }}
}}
"#
        ))
    };
    // A tuple with one matched field is read as a single token.
    let check_tuple = |delimiter: &str| {
        check_source(format!(
            r#"#[adze::grammar("series")]
mod grammar {{
    #[adze::language]
    pub struct Series(
        #[adze::delimited({delimiter})]
        #[adze::leaf(pattern = r"\d+")]
        Vec<String>,
    );
}}
"#
        ))
    };
    let comma = "#[adze::leaf(text = \",\")] ";

    check("()", &format!("{comma}()")).success();
    check_tuple(&format!("{comma}()")).success();
    for (assert, line) in [
        (check("Vec<>", &format!("{comma}()")), 6),
        (check("()", &format!("{comma}Vec<>")), 7),
        (check("()", "Vec<>"), 7),
        (check("(Vec<>)", &format!("{comma}()")), 6),
        (check("()", &format!("{comma}(Vec<>)")), 7),
        (check_tuple(&format!("{comma}Vec<>")), 5),
        (check_tuple(&format!("{comma}(Vec<>)")), 5),
        (check_tuple("Vec<>"), 5),
    ] {
        let failed = assert.failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        for message in [
            format!("grammar.rs:{line}:"),
            "`Vec` needs an inner type".to_string(),
        ] {
            assert!(stderr.contains(&message), "missing {message:?}: {stderr}");
        }
    }
}

#[test]
fn test_check_never_ignores_a_misspelled_or_malformed_delimiter() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("grammar.rs");
    let check = |fields: &str| {
        let item = format!(
            "#[adze::grammar(\"series\")]\nmod grammar {{\n#[adze::language]\npub struct Series{fields}\n}}\n"
        );
        fs::write(&source, item).unwrap();
        cargo_bin_cmd!("adze")
            .current_dir(dir.path())
            .args(["check", "grammar.rs"])
            .assert()
    };
    let number = r#"#[adze::leaf(pattern = "[0-9]+")]"#;
    // A named and a tuple grammar with the attributes on line 5.
    let shapes = |attributes: &str| {
        [
            format!("{{\n{attributes}\n{number} numbers: Vec<String> }}"),
            format!("(\n{attributes}\n{number} Vec<String>);"),
        ]
    };
    let comma = r#"#[adze::leaf(text = ",")]"#;

    for valid in [
        format!("#[adze::delimited({comma} ())]"),
        format!("#[adze::delimited({comma} r#Box<()>)]"),
        format!("#[adze::delimited({comma} Option<(r#Vec<u8>)>)]"),
        String::new(),
    ] {
        for fields in shapes(&valid) {
            check(&fields).success();
        }
    }
    for (delimiter, message) in [
        (format!("{comma} ((std::vec::r#Vec<>))"), "`Vec` needs"),
        (format!("{comma} r#Option<(Vec<>)>"), "`Vec` needs"),
        (
            format!("{comma} (::std::boxed::r#Box<'static>)"),
            "`Box` needs",
        ),
        (format!("{comma} r#Spanned<(Box<>)>"), "`Box` needs"),
        (format!("{comma} Vec<(r#Spanned<0>)>"), "`Spanned` needs"),
        (String::new(), "invalid #[adze::delimited]"),
        (format!("{comma} Vec<>?"), "invalid #[adze::delimited]"),
        (
            format!("{comma} (), non_empty ="),
            "invalid #[adze::delimited]",
        ),
        (
            r#"#[adze::r#leaf(text = ",")] ()"#.to_string(),
            "write `leaf` instead of `r#leaf`",
        ),
        (
            r#"#[::adze::leaf(text = ",")] ()"#.to_string(),
            "remove the leading `::`",
        ),
    ] {
        for second in [false, true] {
            let mut attributes = format!("#[adze::delimited({delimiter})]");
            if second {
                attributes = format!("#[adze::delimited({comma} ())] {attributes}");
            }
            for fields in shapes(&attributes) {
                let failed = check(&fields).failure();
                let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
                for expected in ["grammar.rs:5:", message] {
                    assert!(
                        stderr.contains(expected),
                        "missing {expected:?} for {fields}: {stderr}"
                    );
                }
            }
        }
    }
    for (path, message) in [
        ("adze::r#delimited", "instead of `r#"),
        ("r#adze::delimited", "instead of `r#"),
        ("::adze::delimited", "remove the leading `::`"),
    ] {
        for fields in shapes(&format!("#[{path}({comma} ())]")) {
            let failed = check(&fields).failure();
            let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
            for expected in ["grammar.rs:5:", message] {
                assert!(stderr.contains(expected), "missing {expected:?}: {stderr}");
            }
        }
    }
}

#[test]
fn test_check_refuses_a_grammar_whose_only_field_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("grammar.rs");
    let check = |item: &str| {
        let text = format!(
            "#[adze::grammar(\"entry\")]\nmod grammar {{\n#[adze::language]\npub {item}\n}}\n"
        );
        fs::write(&source, text).unwrap();
        cargo_bin_cmd!("adze")
            .current_dir(dir.path())
            .args(["check", "grammar.rs"])
            .assert()
    };
    let leaf = "#[adze::leaf(text = \"x\")]";
    let skip = "#[adze::skip(0)]";
    for valid in [
        format!("struct Entry({leaf} ());"),
        format!("struct Entry({leaf} (), {skip} u8);"),
        format!("enum Entry {{ One({leaf} (), {skip} u8) }}"),
    ] {
        check(&valid).success();
    }
    for invalid in [
        format!("struct Entry({skip} u8);"),
        format!("struct Entry({skip} {leaf} u8);"),
        format!("enum Entry {{ One({skip} {leaf} u8) }}"),
        format!("enum Entry {{ {leaf} One({skip} u8) }}"),
    ] {
        let failed = check(&invalid).failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        assert!(stderr.contains("Entry"), "{invalid}: {stderr}");
    }
}

#[test]
fn test_check_refuses_declarations_that_the_grammar_macro_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("grammar.rs");
    let check = |item: &str| {
        fs::write(
            &source,
            format!("#[adze::grammar(\"counts\")]\nmod grammar {{\n#[adze::language]\n{item}\n}}"),
        )
        .unwrap();
        cargo_bin_cmd!("adze")
            .current_dir(dir.path())
            .args(["check", "grammar.rs"])
            .assert()
    };
    let digits = "pattern = \"[0-9]+\"";
    let plain = "transform = |v| v.parse().unwrap()";
    let checked = "try_transform = |v| v.parse()";
    let field = |attrs: &str| format!("struct Count {{ {attrs} value: u16 }}");
    let leaf = |params: &str| field(&format!("#[adze::leaf({params})]"));
    let skip = |skip: &str| {
        field(&format!(
            "{skip} seen: bool, #[adze::leaf({digits}, {checked})]"
        ))
    };

    for valid in [
        leaf(&format!("{digits}, {plain}")),
        leaf(&format!("{digits}, {checked}")),
        leaf(&format!("text = \"1\", {digits}, {plain}")),
        skip("#[adze::skip(false)]"),
        skip(&format!(
            "#[adze::skip(false)] #[adze::leaf({plain}, {checked})]"
        )),
        "struct Count { #[adze::skip(7)] a: u8, #[adze::skip(13)] b: u8, #[adze::leaf(text = \"x\")] c: () }".into(),
        format!("struct Count<T = u8> {{ #[adze::leaf({digits}, {plain})] value: T }}"),
    ] {
        check(&valid).success();
    }

    // The location is that of the text after the `>>` marker.
    for (marked, owner, reason) in [
        (
            leaf(&format!("{digits}, >>pattern = \"x\", {plain}")),
            "`Count`, field `value`",
            "duplicate `#[adze::leaf]` parameter `pattern`",
        ),
        (
            leaf(&format!("{digits}, {plain}, >>{plain}")),
            "`Count`, field `value`",
            "duplicate `#[adze::leaf]` parameter `transform`",
        ),
        (
            leaf(&format!(
                "{digits}, {plain}, try_transform = >>|v| v.parse()"
            )),
            "`Count`, field `value`",
            "cannot specify both `transform` and `try_transform`",
        ),
        (
            field(&format!("#[adze::leaf({digits})] >>#[adze::leaf({plain})]")),
            "`Count`, field `value`",
            "duplicate `#[adze::leaf]` attribute",
        ),
        (
            "enum Count { #[adze::leaf(text = \"a\")] A(>>#[adze::leaf(text = \"a\")] ()) }".into(),
            "`Count::A`",
            "duplicate `#[adze::leaf]` on the field of variant `A`",
        ),
        (
            "enum Count { #[adze::leaf(text = \"a\", >>text = \"b\")] A }".into(),
            "`Count::A`",
            "duplicate `#[adze::leaf]` parameter `text`",
        ),
        (
            format!("#[adze::leaf(>>txt = \"a\")] struct Count(#[adze::leaf({digits})] String);"),
            "`Count`",
            "unknown #[adze::leaf] parameter `txt`",
        ),
        (
            skip("#[>>adze::skip]"),
            "`Count`, field `seen`",
            "invalid #[adze::skip]",
        ),
        (
            skip("#[adze::skip(true, >>false)]").replace(", >>", ">>, "),
            "`Count`, field `seen`",
            "Give one value for the field, such as `#[adze::skip(false)]`",
        ),
        (
            skip("#[adze::skip(true)] >>#[adze::skip(false)]"),
            "`Count`, field `seen`",
            "duplicate `#[adze::skip]` attribute",
        ),
        (
            skip("/* λ */ #[adze::skip(true)] >>#[adze::skip]"),
            "`Count`, field `seen`",
            "duplicate `#[adze::skip]` attribute",
        ),
        (
            "enum Count { A(#[adze::leaf(text = \"a\")] (), #[adze::skip(1)] >>#[adze::skip(2)] u8) }"
                .into(),
            "`Count::A`",
            "duplicate `#[adze::skip]` attribute",
        ),
        // Another spelling next to a plain `skip`, in either order.
        (
            skip("#[adze::skip(true)] #[>>::adze::skip(false)]"),
            "`Count`, field `seen`",
            "remove the leading `::`",
        ),
        (
            skip("#[>>::adze::skip(false)] #[adze::skip(true)]"),
            "`Count`, field `seen`",
            "remove the leading `::`",
        ),
        (
            skip("#[adze::skip(true)] #[adze::>>r#skip(false)]"),
            "`Count`, field `seen`",
            "write `skip` instead of `r#skip`",
        ),
        (
            skip("#[adze::>>r#skip(false)] #[adze::skip(true)]"),
            "`Count`, field `seen`",
            "write `skip` instead of `r#skip`",
        ),
        (
            skip("#[adze::skip(true)] #[>>r#adze::skip(false)]"),
            "`Count`, field `seen`",
            "write `adze` instead of `r#adze`",
        ),
        (
            format!("struct Count<>>T> {{ #[adze::leaf({digits}, {plain})] value: T }}"),
            "`Count`",
            "grammar type `Count` cannot have generic parameters",
        ),
        (
            format!("struct Count<>>'a> {{ #[adze::leaf({digits})] value: &'a str }}"),
            "`Count`",
            "grammar type `Count` cannot have generic parameters",
        ),
    ] {
        let (before, _) = marked.split_once(">>").unwrap();
        let column = before.rsplit('\n').next().unwrap().chars().count() + 1;
        let failed = check(&marked.replacen(">>", "", 1)).failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        for message in [&format!("grammar.rs:4:{column}: "), owner, reason] {
            assert!(
                stderr.contains(message),
                "missing {message:?} for {marked}: {stderr}"
            );
        }
        assert_eq!(stderr.matches(reason).count(), 1, "{stderr}");
        // The declaration's line follows, with a marker below its column.
        let marker = format!("\n  | {}^", " ".repeat(column - 1));
        assert!(
            stderr.contains("\n4 | ") && stderr.contains(&marker),
            "missing source line for {marked}: {stderr}"
        );
    }
}
