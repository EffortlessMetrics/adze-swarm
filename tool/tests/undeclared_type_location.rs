//! A field whose type is not declared in the grammar module must stop
//! generation at that type, in the author's file, before any parser changes.

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_for_crate};
use std::{fs, path::Path};

fn options(dir: &Path) -> BuildOptions {
    BuildOptions {
        out_dir: dir.to_str().unwrap().into(),
        emit_artifacts: false,
        compress_tables: true,
    }
}

const VALID: &str = r#"
#[adze::grammar("policy")]
pub mod grammar {
    #[adze::language]
    pub struct Policy {
        #[adze::leaf(text = "retry")]
        _keyword: (),
        pub backoff: Option<Backoff>,
    }
    pub struct Backoff {
        #[adze::leaf(pattern = r"\d+")]
        pub seconds: String,
    }
    pub enum Mode {
        Fixed(Box<Backoff>),
    }
}
"#;

#[test]
fn a_second_language_annotation_on_one_type_stops_generation_at_that_attribute()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("policy λ.rs");
    let out = dir.path().join("output");
    for ty in [
        "struct Decision { #[adze::leaf(text = \"go\")] token: () }",
        "enum Decision { #[adze::leaf(text = \"go\")] Go }",
    ] {
        let source = format!(
            "#[adze::grammar(\"policy\")]\npub mod grammar {{\n    #[adze::language]\n    pub {ty}\n}}\n"
        );
        fs::write(&root, &source)?;
        let built = build_parser_for_crate(&root, options(&out))?;
        let [parser] = built.as_slice() else {
            anyhow::bail!("expected one parser for {ty}")
        };
        let original = fs::read(&parser.parser_path)?;
        assert!(!original.is_empty());
        // Changing the literal makes an accidental rewrite observable.
        let broken = source.replace("go", "stop").replace(
            "    pub ",
            "    #[derive(Debug)]\n    #[adze::language]\n    pub ",
        );
        fs::write(&root, &broken)?;
        let Err(error) = build_parser_for_crate(&root, options(&out)) else {
            anyhow::bail!("a second root annotation generated a parser for {ty}");
        };
        let message = format!("{error:#}");
        for part in [
            format!("{}:5:5:", root.display()),
            "duplicate".into(),
            "#[adze::language]".into(),
            "Decision".into(),
            "remove".into(),
        ] {
            assert!(message.contains(&part), "missing {part} in {message}");
        }
        let error = adze_tool::generate_grammars(&root).unwrap_err();
        assert!(error.to_string().contains("duplicate"), "{error}");
        assert_eq!(fs::read(&parser.parser_path)?, original);

        fs::write(&root, source.replace("go", "stop"))?;
        let repaired = build_parser_for_crate(&root, options(&out))?;
        assert_eq!(repaired.len(), 1);
        assert_ne!(fs::read(&repaired[0].parser_path)?, original);
    }
    Ok(())
}

#[test]
fn legacy_text_capture_still_requires_a_pattern_matcher() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("rules λ.rs");
    let out = dir.path().join("output");
    let matcher = r#"pattern = r"\d+""#;
    fs::write(&root, VALID)?;
    let built = build_parser_for_crate(&root, options(&out))?;
    let original = fs::read(&built[0].parser_path)?;
    for capture in [
        format!("{matcher}, text = true"),
        format!("text = true, {matcher}"),
    ] {
        fs::write(&root, VALID.replace(matcher, &capture))?;
        build_parser_for_crate(&root, options(&out))?;
        assert!(fs::read(&built[0].parser_path)? == original);
    }
    for (bad, name) in [
        ("text = true", "text"),
        ("text = false", "text"),
        ("pattern = true", "pattern"),
        ("text = true, pattern = 42", "pattern"),
        ("pattern = 42, text = true", "pattern"),
        ("pattern = TOKEN, text = true", "pattern"),
        (r#"pattern = r"\d+", text = 42"#, "text"),
    ] {
        let source = VALID.replace(matcher, bad);
        fs::write(&root, &source)?;
        let error = build_parser_for_crate(&root, options(&out)).unwrap_err();
        let detail = format!("{error:#}");
        assert!(
            detail.contains("rules λ.rs:")
                && detail.contains("Backoff")
                && detail.contains("seconds")
                && detail.contains(name)
                && detail.contains("string literal"),
            "{bad}: {detail}"
        );
        assert!(fs::read(&built[0].parser_path)? == original);
        assert_eq!(fs::read_to_string(&root)?, source);
    }
    Ok(())
}

#[test]
fn type_aliases_and_imports_do_not_get_duplicate_declaration_advice() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("policy.rs");
    let out = dir.path().join("output");
    fs::write(&root, VALID)?;
    let built = build_parser_for_crate(&root, options(&out))?;
    let original = fs::read(&built[0].parser_path)?;
    for declaration in [
        "type Delay = Backoff;",
        "use self::Backoff as Delay;",
        "use self::{Backoff as Delay};",
    ] {
        let source = VALID
            .replace(
                "pub enum Mode",
                &format!("{declaration}\n    pub enum Mode"),
            )
            .replace("Option<Backoff>", "Option<Delay>");
        fs::write(&root, &source)?;
        let error = build_parser_for_crate(&root, options(&out)).unwrap_err();
        let message = format!("{error:#}");
        for expected in [
            "policy.rs:8:29:",
            "grammar `policy`, `Policy`, field `backoff`",
            "type `Delay` is not declared as a struct or enum in this grammar module",
            "Use the exact name of a grammar struct or enum",
            "set `text` or `pattern`",
        ] {
            assert!(message.contains(expected), "{declaration}: {message}");
        }
        assert!(
            !message.contains("declare a struct or enum named"),
            "{message}"
        );
        assert_eq!(fs::read(&built[0].parser_path)?, original);
        assert_eq!(fs::read_to_string(&root)?, source);
        fs::write(&root, source.replace("Option<Delay>", "Option<Backoff>"))?;
        build_parser_for_crate(&root, options(&out))?;
        assert_eq!(fs::read(&built[0].parser_path)?, original);
    }
    Ok(())
}

#[test]
fn test_undeclared_field_type_reports_file_line_column_and_owner() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("lib.rs");
    let out = dir.path().join("output");
    fs::write(&root, VALID)?;
    let built = build_parser_for_crate(&root, options(&out))?;
    assert_eq!(built.len(), 1);
    let original = fs::read(&built[0].parser_path)?;

    for (from, to, owner) in [
        (
            "pub backoff: Option<Backoff>",
            "pub backoff: Option<MissingBackoff>",
            "`Policy`, field `backoff`",
        ),
        (
            "Fixed(Box<Backoff>)",
            "Fixed(Box<MissingBackoff>)",
            "`Mode::Fixed`",
        ),
    ] {
        let broken = VALID.replace(from, to);
        let (index, line) = broken
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains("MissingBackoff"))
            .unwrap();
        let location = format!(
            "{}:{}:{}:",
            root.display(),
            index + 1,
            line.find("MissingBackoff").unwrap() + 1
        );
        fs::write(&root, &broken)?;
        let Err(error) = build_parser_for_crate(&root, options(&out)) else {
            panic!("undeclared type admitted for {owner}")
        };
        let message = format!("{error:#}");
        for part in [
            location.as_str(),
            "grammar `policy`",
            owner,
            "type `MissingBackoff` is not declared as a struct or enum in this grammar module",
        ] {
            assert!(message.contains(part), "missing {part:?} from {message:?}");
        }
        // The old report named generated helper symbols and internal stages.
        for internal in ["grammar.js", "JSON", "_vec_contents"] {
            assert!(!message.contains(internal), "{internal:?} in {message:?}");
        }
        assert_eq!(fs::read(&built[0].parser_path)?, original);
    }

    fs::write(&root, VALID)?;
    build_parser_for_crate(&root, options(&out))?;
    Ok(())
}

#[test]
fn test_variant_leaf_errors_do_not_blame_the_inner_rust_type() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("lib.rs");
    let out = dir.path().join("output");
    let valid = r#"#[adze::grammar("sample")]
mod grammar {
    #[adze::language]
    pub enum Expr {
        #[adze::leaf(text = "1")]
        Num(i32),
    }
}"#;
    fs::write(&root, valid)?;
    let built = build_parser_for_crate(&root, options(&out))?;
    let original = fs::read(&built[0].parser_path)?;
    let mut failed = Vec::new();
    for (param, expected) in [
        ("text = 123", "expected string literal for text"),
        ("pattern = 123", "expected string literal for pattern"),
        ("", "text"),
        ("pattern = TOKEN", "string literal"),
        ("patern = \"x\"", "patern"),
    ] {
        let broken = valid.replace("text = \"1\"", param);
        fs::write(&root, &broken)?;
        let Err(error) = build_parser_for_crate(&root, options(&out)) else {
            panic!("accepted {param}")
        };
        let message = format!("{error:#}");
        let location = param.find("123").map(|offset| {
            let column = "        #[adze::leaf(".len() + offset + 1;
            format!("{}:5:{column}:", root.display())
        });
        if message.contains("not declared")
            || message.contains("or add")
            || !message.contains(expected)
            || location.is_some_and(|at| {
                !message.contains(&at) || !message.contains("grammar `sample`, `Expr::Num`")
            })
        {
            failed.push(format!("{param:?} got {message}"));
        }
        assert_eq!(fs::read(&built[0].parser_path)?, original);
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}

#[test]
fn test_declaration_errors_do_not_recommend_another_rust_declaration() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("lib.rs");
    let out = dir.path().join("output");
    fs::write(&root, VALID)?;
    let built = build_parser_for_crate(&root, options(&out))?;
    let original = fs::read(&built[0].parser_path)?;
    let mut failed = Vec::new();
    for (ty, name, needle, expected) in [
        ("Option<r#Backoff>", "Backoff", "r#Backoff", "spelling"),
        ("Option<Backoff>", "r#Backoff", "Backoff", "spelling"),
        ("Option<Cafe\u{301}>", "Café", "Cafe\u{301}", "spelling"),
        (
            "Option<MissingBackoff>",
            "Café",
            "MissingBackoff",
            "not declared",
        ),
        ("Option<Cafés>", "Café", "Cafés", "not declared"),
        ("Box<Self>", "Backoff", "Self", "spelling"),
        (
            "Option<Box<MissingBackoff>>",
            "Backoff",
            "MissingBackoff",
            "not declared",
        ),
        ("String", "Backoff", "patern", "leaf"),
        ("Vec<String>", "Backoff", "TOKEN", "leaf"),
        ("Option<String>", "Backoff", "TEXT", "leaf"),
    ] {
        let attr = match needle {
            "patern" => r#"#[adze::leaf(patern = "[a-z]+")] "#,
            "TOKEN" => "#[adze::leaf(pattern = TOKEN)] ",
            "TEXT" => "#[adze::leaf(text = TEXT)] ",
            _ => "",
        };
        let line = format!("        /* {needle} 你好 λ 🦀 */ {attr}pub backoff: {ty},");
        let broken = VALID
            .replace("        pub backoff: Option<Backoff>,", &line)
            .replace("struct Backoff", &format!("struct {name}"))
            .replace("Fixed(Box<Backoff>)", &format!("Fixed(Box<{name}>)"));
        fs::write(&root, &broken)?;
        let location = format!(
            "{}:8:{}:",
            root.display(),
            line[..line.rfind(needle).unwrap()].chars().count() + 1
        );
        let Err(error) = build_parser_for_crate(&root, options(&out)) else {
            panic!("accepted {line}");
        };
        let message = format!("{error:#}");
        if !message.contains(&location)
            || !message.contains("grammar `policy`, `Policy`, field `backoff`")
            || !message.contains(expected)
            || (expected != "not declared"
                && (message.contains("not declared") || message.contains("or add")))
        {
            failed.push(format!(
                "{ty} {name}, expected {location} {expected}, got {message}"
            ));
        }
        assert_eq!(fs::read(&built[0].parser_path)?, original);
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    fs::write(&root, VALID)?;
    build_parser_for_crate(&root, options(&out))?;
    Ok(())
}

#[test]
fn transform_only_errors_do_not_recommend_another_leaf() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("lib.rs");
    let out = dir.path().join("output");
    let mut failures = Vec::new();
    for declaration in [
        "pub struct Expr { #[adze::leaf(transform = |v| v.to_owned())] value: String }",
        "pub enum Expr { #[adze::leaf(try_transform = |v| v.parse())] Num(i32) }",
        "pub enum Expr { Num(#[adze::leaf(transform = |v| v.parse())] i32) }",
        "pub enum Expr { #[adze::leaf()] End }",
        "pub enum Expr { #[adze::leaf(transform = |v| ())] End }",
        "pub struct Expr { #[adze::leaf()] end: () }",
        "pub struct Expr { #[adze::leaf(try_transform = |v| Ok(()))] end: () }",
    ] {
        fs::write(
            &root,
            format!(
                "#[adze::grammar(\"sample\")] mod grammar {{ #[adze::language] {declaration} }}"
            ),
        )?;
        let Err(error) = build_parser_for_crate(&root, options(&out)) else {
            panic!("missing matcher admitted for {declaration}");
        };
        let message = format!("{error:#}");
        if !message.contains(&format!("{}:1:", root.display()))
            || message.contains("or add")
            || !message.contains("`text` or `pattern`")
            || !message.contains("grammar `sample`")
        {
            failures.push(message);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn transforms_without_a_matcher_keep_declared_type_fields() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("lib.rs");
    let out = dir.path().join("output");
    fs::write(&root, VALID)?;
    let built = build_parser_for_crate(&root, options(&out))?;
    let original = fs::read(&built[0].parser_path)?;
    for transform in [
        "transform = |v| Backoff { seconds: v.to_owned() }",
        "try_transform = |v| Ok(Backoff { seconds: v.to_owned() })",
    ] {
        let source = VALID.replace(
            "pub backoff: Option<Backoff>",
            &format!("#[adze::leaf({transform})] pub backoff: Option<Backoff>"),
        );
        fs::write(&root, source)?;
        let rebuilt = build_parser_for_crate(&root, options(&out))?;
        assert_eq!(fs::read(&rebuilt[0].parser_path)?, original);

        // ADR-0003 inlines leaf variants. Compare the two placements with
        // each other and check the declared target in the grammar itself.
        let mut field_parser = None;
        for source in [
            VALID.replace(
                "Fixed(Box<Backoff>)",
                &format!("Fixed(#[adze::leaf({transform})] Box<Backoff>)"),
            ),
            VALID.replace(
                "Fixed(Box<Backoff>)",
                &format!("#[adze::leaf({transform})] Fixed(Box<Backoff>)"),
            ),
        ] {
            fs::write(&root, source)?;
            let grammars = adze_tool::generate_grammars(&root)?;
            let fixed = &grammars[0]["rules"]["Mode"]["members"][0];
            assert_eq!(fixed["content"]["name"], "Backoff", "{fixed}");
            let rebuilt = build_parser_for_crate(&root, options(&out))?;
            let parser = fs::read(&rebuilt[0].parser_path)?;
            if let Some(ref expected) = field_parser {
                assert!(&parser == expected, "variant changed the generated parser");
            }
            field_parser = Some(parser);
        }
    }
    Ok(())
}

#[test]
fn conversion_only_preserves_type_spelling_diagnostics() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("lib.rs");
    let out = dir.path().join("output");
    for (ty, name) in [("r#Backoff", "Backoff"), ("Cafe\u{301}", "Café")] {
        let line = format!("        #[adze::leaf(transform = |v| v)] pub backoff: Option<{ty}>,");
        let source = VALID
            .replace("        pub backoff: Option<Backoff>,", &line)
            .replace("struct Backoff", &format!("struct {name}"))
            .replace("Fixed(Box<Backoff>)", &format!("Fixed(Box<{name}>)"));
        fs::write(&root, source)?;
        let Err(error) = build_parser_for_crate(&root, options(&out)) else {
            panic!("accepted {line}");
        };
        let message = format!("{error:#}");
        let col = line.find(ty).unwrap() + 1;
        assert!(
            message.contains("exact spelling")
                && message.contains(&format!("{}:8:{col}:", root.display())),
            "{message}"
        );
    }
    Ok(())
}
