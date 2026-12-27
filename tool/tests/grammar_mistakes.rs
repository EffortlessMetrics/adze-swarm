//! A mistake in a grammar definition must stop generation at the author's
//! line and say how to repair it. None of these may be ignored or surface
//! later as an error about a generated symbol.

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_for_crate};
use std::path::Path;

fn build(root: &Path, source: &str) -> anyhow::Result<()> {
    std::fs::write(root, source)?;
    build_parser_for_crate(
        root,
        BuildOptions {
            out_dir: root.with_extension("out").to_str().unwrap().into(),
            emit_artifacts: false,
            compress_tables: true,
        },
    )
    .map(drop)
}

/// Build one module body and require the location of `at` and every part.
fn refuses(body: &str, at: &str, parts: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("rules λ.rs");
    let source = format!("#[adze::grammar(\"notes\")]\npub mod grammar {{\n{body}\n}}\n");
    let offset = source.find(at).unwrap();
    let before = &source[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap().chars().count() + 1;
    let error = match build(&root, &source) {
        Ok(()) => panic!("accepted: {body}"),
        Err(error) => format!("{error:#}"),
    };
    let location = format!("{}:{line}:{column}:", root.display());
    for part in parts.iter().copied().chain([location.as_str()]) {
        assert!(error.contains(part), "missing {part:?} in {error}");
    }
}

fn accepts(body: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("rules.rs");
    let source = format!("#[adze::grammar(\"notes\")]\npub mod grammar {{\n{body}\n}}\n");
    build(&root, &source).unwrap_or_else(|error| panic!("{error:#}\n{body}"));
}

const ITEM: &str = "pub struct Item { #[adze::leaf(text = \"a\")] n: () }";

#[test]
fn a_misspelled_attribute_names_the_closest_known_one() {
    for (body, at, suggestion) in [
        (
            "#[adze::language]\npub struct Root { #[adze::leef(text = \"a\")] n: () }",
            "#[adze::leef",
            "#[adze::leaf]",
        ),
        (
            "#[adze::language]\npub enum Root {\n#[adze::leaf(text = \"a\")] A,\n#[adze::prec_lefft(1)] Add(Box<Root>, #[adze::leaf(text = \"+\")] (), Box<Root>) }",
            "#[adze::prec_lefft",
            "#[adze::prec_left]",
        ),
        (
            "#[adze::language]\npub struct Root { #[adze::leaf(text = \"a\")] n: () }\n#[adze::extras]\nstruct Space { #[adze::leaf(pattern = r\"\\s\")] _s: () }",
            "#[adze::extras",
            "#[adze::extra]",
        ),
        (
            "#[adze::langauge]\npub struct Root { #[adze::leaf(text = \"a\")] n: () }",
            "#[adze::langauge",
            "#[adze::language]",
        ),
        (
            "#[adze::language]\npub struct Root { #[adze::delimited(#[adze::leaff(text = \",\")] ())] v: Vec<Item> }\npub struct Item { #[adze::leaf(text = \"a\")] n: () }",
            "#[adze::leaff",
            "#[adze::leaf]",
        ),
    ] {
        refuses(
            body,
            at,
            &["unknown attribute", at, "Did you mean", suggestion],
        );
    }
    refuses(
        "#[adze::language]\npub struct Root { #[adze::whatever] #[adze::leaf(text = \"a\")] n: () }",
        "#[adze::whatever",
        &["unknown attribute", "`leaf`", "`prec_left`"],
    );
}

#[test]
fn attributes_from_other_crates_are_left_alone() {
    accepts(
        "#[derive(Debug)]\n#[adze::language]\n/// Root.\n#[serde::rename]\npub struct Root { #[serde(skip)] #[adze::leaf(text = \"a\")] n: () }",
    );
}

#[test]
fn a_repeat_setting_that_would_be_ignored_is_refused() {
    let root = |attrs: &str, ty: &str| {
        format!("#[adze::language]\npub struct Root {{ {attrs} v: {ty} }}\n{ITEM}")
    };
    for (attrs, ty, at, part) in [
        (
            "#[adze::repeat(nonempty = true)]",
            "Vec<Item>",
            "nonempty",
            "`non_empty`",
        ),
        (
            "#[adze::repeat(non_empty = 1)]",
            "Vec<Item>",
            "1)]",
            "`true` or `false`",
        ),
        (
            "#[adze::repeat(non_empty)]",
            "Vec<Item>",
            ")] v",
            "invalid #[adze::repeat]",
        ),
        (
            "#[adze::repeat(non_empty = true)]",
            "Item",
            "#[adze::repeat",
            "`Vec`",
        ),
        (
            "#[adze::delimited(#[adze::leaf(text = \",\")] ())]",
            "Item",
            "#[adze::delimited",
            "`Vec`",
        ),
        (
            "#[adze::delimited(\",\")]",
            "Vec<Item>",
            "\",\"",
            "#[adze::leaf(text = \",\")] ()",
        ),
        (
            "#[adze::delimited]",
            "Vec<Item>",
            "#[adze::delimited",
            "#[adze::leaf(text = \",\")] ()",
        ),
    ] {
        refuses(&root(attrs, ty), at, &[part, "field `v`"]);
    }
    for (attrs, ty) in [
        ("#[adze::repeat(non_empty = true)]", "Vec<Item>"),
        (
            "#[adze::leaf(text = \"b\")] _b: (), #[adze::repeat(non_empty = false)] empty: Vec<Comma>, #[adze::repeat]",
            "Vec<Item>",
        ),
        (
            "#[adze::leaf(text = \"b\")] _b: (), #[adze::repeat(non_empty = true)]",
            "Option<Vec<Item>>",
        ),
        (
            "#[adze::repeat(non_empty = true)]",
            "adze::Spanned<Vec<adze::Spanned<Item>>>",
        ),
        (
            "#[adze::repeat(non_empty = true)] #[adze::delimited(Comma)]",
            "Vec<Item>",
        ),
    ] {
        accepts(&format!(
            "{}\npub struct Comma {{ #[adze::leaf(text = \",\")] c: () }}",
            root(attrs, ty)
        ));
    }
}

#[test]
fn a_rule_without_anything_to_read_is_located() {
    refuses(
        "#[adze::language]\npub struct Root { }",
        "{ }",
        &["`Root`", "no non-skipped fields"],
    );
    refuses(
        "#[adze::language]\npub enum Root {\n#[adze::leaf(text = \"a\")] A,\nB { #[adze::skip(0)] n: u8 } }",
        "{ #[adze::skip",
        &["`Root::B`", "no non-skipped fields"],
    );
    for body in [
        "#[adze::language]\npub enum Root { }",
        "#[adze::language]\npub struct Item { #[adze::leaf(text = \"a\")] n: (), r: Option<Root> }\npub enum Root {}",
    ] {
        refuses(body, "Root {", &["enum `Root` has no variants"]);
    }
    // It has no rule even when nothing uses it, so no parser can be built.
    refuses(
        &format!("#[adze::language]\n{ITEM}\npub enum Unused {{}}"),
        "Unused",
        &["enum `Unused` has no variants"],
    );
}

#[test]
fn a_root_that_can_never_finish_names_the_endless_type() {
    refuses(
        "#[adze::language]\npub enum Root { Add(Box<Root>, #[adze::leaf(text = \"+\")] (), Box<Root>) }",
        "Root",
        &["no input can ever match `Root`", "another `Root`"],
    );
    refuses(
        "#[adze::language]\npub struct Root { #[adze::leaf(text = \"let\")] k: (), value: Value }\npub enum Value { #[adze::prec_left(1)] Neg(#[adze::leaf(text = \"-\")] (), Box<Value>) }",
        "Value {",
        &["no input can ever match `Value`"],
    );
    accepts(
        "#[adze::language]\npub struct Root { #[adze::leaf(text = \"(\")] o: (), inner: Option<Box<Root>> }",
    );
    accepts(
        "#[adze::language]\npub struct Root { #[adze::leaf(text = \"(\")] o: (), inner: Vec<Root>, #[adze::leaf(text = \")\")] c: () }",
    );
}

#[test]
fn a_grammar_module_mistake_points_at_the_module() {
    refuses(
        "pub struct Root { #[adze::leaf(text = \"a\")] n: () }",
        "grammar {",
        &["#[adze::language]"],
    );
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("rules.rs");
    for name in ["my grammar!", "my-grammar"] {
        let source = format!(
            "\n#[adze::grammar(\"{name}\")]\npub mod grammar {{ #[adze::language] {ITEM} }}\n"
        );
        let error = format!("{:#}", build(&root, &source).unwrap_err());
        for part in [
            format!("{}:2:17:", root.display()),
            format!("grammar name {name:?}"),
            "letters, digits and underscores".into(),
        ] {
            assert!(error.contains(&part), "missing {part:?} in {error}");
        }
    }
    // Embedded parser modules accept these today.
    for name in ["2d", "λ_x", "type"] {
        let source = format!(
            "#[adze::grammar(\"{name}\")]\npub mod grammar {{ #[adze::language] {ITEM} }}\n"
        );
        build(&root, &source).unwrap_or_else(|error| panic!("{name}: {error:#}"));
    }
}

#[test]
fn a_unit_field_without_a_leaf_asks_for_its_text() {
    let advice = "`#[adze::leaf(text = \"...\")]`";
    for (body, at) in [
        (
            "#[adze::language]\npub struct Root { #[adze::leaf(text = \"do\")] a: (),\n_end: () }",
            "() }",
        ),
        (
            "#[adze::language]\npub enum Root {\n#[adze::leaf(text = \"a\")] A,\nPair(Box<Root>, ()) }",
            "())",
        ),
        (
            "#[adze::language]\npub struct Root { #[adze::leaf(text = \"do\")] a: (),\nend: Option<()> }",
            "()>",
        ),
    ] {
        refuses(
            body,
            at,
            &["a `()` field needs the text it stands for", advice],
        );
    }
    for (body, at) in [
        (
            "#[adze::language]\npub enum Root {\n#[adze::leaf(text = \"a\")] A,\nEmpty }",
            "Empty",
        ),
        ("#[adze::language]\npub struct Root;", "Root;"),
    ] {
        refuses(body, at, &["does not say what text to read", advice]);
    }
}

/// Both lists get the same generated rule, which then contains itself.
#[test]
fn a_list_directly_in_a_list_is_refused_instead_of_looping() {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        refuses(
            &format!(
                "#[adze::language]\npub struct Root {{ #[adze::repeat(non_empty = true)] items: Vec<Vec<Item>> }}\n{ITEM}"
            ),
            "Vec<Vec<Item>>",
            &[
                "`items`",
                "a list cannot hold another list directly",
                "its own struct",
            ],
        );
        sender.send(()).unwrap();
    });
    receiver
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("the check must refuse this grammar");
}

#[test]
fn a_misspelled_scanner_attribute_is_located() {
    refuses(
        &format!(
            "#[adze::language]\n{ITEM}\n#[adze::external_scannner]\ntype Scanner = super::Scanner;"
        ),
        "#[adze::external_scannner",
        &["`Scanner`", "Did you mean `#[adze::external_scanner]`?"],
    );
}

#[test]
fn a_separator_follows_the_rules_for_list_settings() {
    let root = |separator: &str| {
        format!(
            "#[adze::language]\npub struct Root {{ #[adze::delimited({separator})] v: Vec<Item> }}\n{ITEM}"
        )
    };
    refuses(
        &root("#[adze::repeat(non_empty = true)] #[adze::leaf(text = \",\")] ()"),
        "#[adze::repeat",
        &["#[adze::repeat] only applies to a `Vec` field", "field `v`"],
    );
    refuses(
        &root("#[adze::repeat(nonempty = true)] Vec<Item>"),
        "nonempty",
        &["unknown #[adze::repeat] parameter `nonempty`"],
    );
    accepts(&root("#[adze::leaf(text = \",\")] ()"));
}
