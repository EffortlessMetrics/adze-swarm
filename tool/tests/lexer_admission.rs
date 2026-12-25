//! A successful pure-Rust build must not omit a reachable terminal (#1429).
use adze_tool::pure_rust_builder::{BuildOptions, build_parser_for_crate, build_parser_from_json};
use serde_json::json;
use std::fs;
use std::path::Path;

const BAD: &str = "[0-9a-f]+$";

fn options(dir: &Path, compress_tables: bool) -> BuildOptions {
    BuildOptions {
        out_dir: dir.to_string_lossy().into_owned(),
        emit_artifacts: true,
        compress_tables,
    }
}

fn source(name: &str, pattern: &str) -> String {
    format!(
        r##"
#[adze::grammar("{name}")]
pub mod {name} {{
    #[adze::language]
    pub struct Entry {{
        #[adze::leaf(text = ":")]
        pub prefix: (),
        #[adze::leaf(pattern = r"{pattern}")]
        pub value: String,
    }}
}}
"##
    )
}

#[test]
fn refuses_compound_before_overwriting_any_module() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("authored rules é.rs");
    let out = dir.path().join("output");
    let sentinel = dir.path().join("user-notes");
    fs::write(&sentinel, b"leave intact")?;
    let good = source("first", "[A-Z]+") + &source("hex", "[0-9a-f]+");
    fs::write(&root, good)?;
    let built = build_parser_for_crate(&root, options(&out, true))?;
    assert_eq!(built.len(), 2);
    let originals: Vec<_> = built
        .iter()
        .map(|r| fs::read(&r.parser_path))
        .collect::<Result<_, _>>()?;
    let changed = source("first", "[A-Z_]+") + &source("hex", BAD);
    let (index, line) = changed
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(BAD))
        .unwrap();
    let location = format!(
        "{}:{}:{}:",
        root.display(),
        index + 1,
        line.find("r\"").unwrap() + 1
    );
    fs::write(&root, changed)?;
    let attempted = build_parser_for_crate(&root, options(&out, true));
    let Err(error) = attempted else {
        panic!("silently emitted parser with no matcher for {BAD}")
    };
    let message = format!("{error:#}");
    assert!(matches!(
        error.downcast_ref::<adze_tablegen::TableGenError>(),
        Some(adze_tablegen::TableGenError::UnsupportedLexerPattern { .. })
    ));
    for text in [
        &location,
        "hex",
        "Entry",
        "field `value`",
        "adze::leaf",
        BAD,
        "token",
        "unsupported",
    ] {
        assert!(message.contains(text), "missing {text:?} from {message:?}");
    }
    for (result, bytes) in built.iter().zip(originals) {
        assert_eq!(
            fs::read(&result.parser_path)?,
            bytes,
            "overwrote {}",
            result.grammar_name
        );
    }
    assert_eq!(fs::read(sentinel)?, b"leave intact");
    Ok(())
}

#[test]
fn expanded_input_keeps_the_literal_span_without_reopening_files() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("absent.rs");
    let source = format!(
        r##"
        #[adze::grammar("hex")]
        mod grammar {{
            #[adze::language]
            enum Expr {{
                #[adze::leaf(pattern = r#"{BAD}"#)]
                Code(String),
            }}
        }}
        "##
    );
    let file = syn::parse_file(&source)?;
    let error = adze_tool::pure_rust_builder::build_parser_from_expanded_file(
        &root,
        &file,
        options(dir.path(), false),
    )
    .unwrap_err();
    let Some(adze_tool::ToolError::SynError { syn_error }) = error.downcast_ref() else {
        panic!("missing declaration context: {error:#}");
    };
    assert!(syn_error.to_string().contains("Expr::Code"), "{error:#}");
    assert_eq!(
        syn_error.span().source_text(),
        Some(format!("r#\"{BAD}\"#"))
    );
    assert!(matches!(
        error.downcast_ref::<adze_tablegen::TableGenError>(),
        Some(adze_tablegen::TableGenError::UnsupportedLexerPattern { .. })
    ));
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
fn earlier_lexical_failure_preserves_the_literal_location_and_typed_cause() -> anyhow::Result<()> {
    for (kind, value) in [("pattern", "(?=a)a"), ("text", ""), ("pattern", "")] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("grammar.rs");
        let declaration = format!(r#"#[adze::leaf({kind} = "{value}")]"#);
        let input = format!(
            r#"
#[adze::grammar("numbers")]
mod syntax {{
    #[adze::language]
    struct Entry {{
        #[adze::leaf(text = ":")] prefix: (),
        {declaration} value: String,
    }}
}}
"#
        );
        fs::write(&root, &input)?;
        let error =
            build_parser_for_crate(&root, options(&dir.path().join("out"), true)).unwrap_err();
        let column = 9 + declaration.find('"').unwrap();
        let location = format!("grammar.rs:7:{column}:");
        let cause = format!("{error:#}");
        for part in [&location, "Entry", "numbers", "field `value`", "adze::leaf"] {
            assert!(
                cause.contains(part),
                "missing {part:?} for {kind} {value:?} in {cause}"
            );
        }
        if kind == "pattern" && value.is_empty() {
            assert!(
                matches!(
                    error.downcast_ref::<adze_tool::ToolError>(),
                    Some(adze_tool::ToolError::GrammarValidation { .. })
                ),
                "{cause}"
            );
        } else {
            let lexical = error
                .downcast_ref::<adze_ir::LexicalPatternError>()
                .expect("typed IR error");
            assert_eq!(lexical.pattern, value);
        }
        assert!(!dir.path().join("out").exists());
    }
    Ok(())
}

#[test]
fn refused_delimiter_identifies_the_nested_leaf_and_owning_field() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("rules.rs");
    fs::write(
        &root,
        format!(
            r##"#[adze::grammar("items")]
mod grammar {{
 #[adze::language]
 struct List {{
   #[adze::leaf(pattern = r"\d+")]
   #[adze::delimited(#[adze::leaf(pattern = r"{BAD}")] ())]
   items: Vec<String>,
 }}
}}"##
        ),
    )?;
    let error = build_parser_for_crate(&root, options(dir.path(), false)).unwrap_err();
    let cause = format!("{error:#}");
    for part in ["rules.rs:6:45:", "List", "field `items`", "adze::leaf", BAD] {
        assert!(cause.contains(part), "missing {part:?} in {cause}");
    }
    Ok(())
}

#[test]
fn nested_delimiters_cannot_blame_an_unrelated_literal() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("nested.rs");
    for depth in [2, 3, 4, 8] {
        let mut inner = format!(r#"#[adze::leaf(pattern = r"{BAD}")] ()"#);
        for _ in 1..depth {
            inner = format!(r#"#[adze::leaf(text=",")] #[adze::delimited({inner})] Vec<()>"#);
        }
        let delimiter = format!("   #[adze::delimited({inner})]");
        let column = delimiter.find("r\"").unwrap() + 1;
        for suffix in [
            String::new(),
            format!(r#"#[adze::leaf(text="{BAD}")] suffix: ()"#),
        ] {
            fs::write(
                &root,
                format!(
                    r##"#[adze::grammar("items")]
mod grammar {{
 #[adze::language]
 struct List {{
   #[adze::leaf(pattern = r"\d+")]
{delimiter}
   items: Vec<String>,
   {suffix}
 }}
}}"##
                ),
            )?;
            let error = build_parser_for_crate(&root, options(dir.path(), true)).unwrap_err();
            let cause = format!("{error:#}");
            assert!(
                cause.contains(BAD) && cause.contains("unsupported lexical pattern"),
                "{cause}"
            );
            assert!(!cause.contains("field `suffix`"), "{cause}");
            if suffix.is_empty() {
                assert!(
                    cause.contains(&format!("nested.rs:6:{column}:"))
                        && cause.contains("field `items`"),
                    "{cause}"
                );
            } else {
                assert!(
                    !cause.contains("field `items`"),
                    "ambiguous literal: {cause}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn mixed_spelling_of_a_rejected_value_cannot_point_to_another_variant() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("syntax.rs");
    for (first, other) in [("text", "pattern"), ("pattern", "text")] {
        let input = format!(
            r#"
            #[adze::grammar("custom")]
            mod syntax {{
                #[adze::language]
                enum E {{
                    A(#[adze::leaf({first}="")] ()),
                    B(#[adze::leaf({other}="")] String)
                }}
            }}
        "#
        );
        fs::write(&root, input)?;
        let error = build_parser_for_crate(&root, options(dir.path(), false)).unwrap_err();
        let cause = format!("{error:#}");
        assert!(
            cause.contains("custom") && cause.contains("zero-width"),
            "{cause}"
        );
        assert!(
            !cause.contains("E::B") && !cause.contains("E::A"),
            "{cause}"
        );
    }
    Ok(())
}

#[test]
fn repeated_pattern_in_one_grammar_does_not_guess_a_field() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("same.rs");
    let repeated = source("hex", BAD).replace("text = \":\"", &format!("pattern = \"{BAD}\""));
    assert_eq!(repeated.matches(BAD).count(), 2);
    fs::write(&root, repeated)?;
    let error = build_parser_for_crate(&root, options(dir.path(), true)).unwrap_err();
    let cause = format!("{error:#}");
    assert!(cause.contains(BAD) && cause.contains("hex"), "{cause}");
    assert!(
        error.downcast_ref::<adze_tool::ToolError>().is_none(),
        "{cause}"
    );
    assert!(!cause.contains("field `"), "{cause}");
    Ok(())
}

#[test]
fn unsupported_extra_and_conflicted_token_cannot_bypass_admission() -> anyhow::Result<()> {
    for compressed in [true, false] {
        for extra in [false, true] {
            let dir = tempfile::tempdir()?;
            let atom = if extra { "[0-9a-f]+" } else { BAD };
            let mut input = json!({
               "name": "expr",
               "rules": {
                 "source": {"type":"CHOICE","members":[
                     {"type":"SEQ","members":[
                       {"type":"SYMBOL","name":"source"},
                       {"type":"STRING","value":"+"},
                       {"type":"SYMBOL","name":"source"}
                     ]},
                     {"type":"PATTERN","value":atom}
                 ]}
               }
            });
            if extra {
                input["extras"] = json!([{"type":"PATTERN","value": BAD}]);
            }
            let result = build_parser_from_json(input.to_string(), options(dir.path(), compressed));
            let Err(e) = result else {
                panic!("unsupported terminal admitted (extra={extra})")
            };
            let cause = format!("{e:#}");
            assert!(
                cause.contains(BAD) && cause.contains("expr") && cause.contains("unsupported"),
                "{cause}"
            );
            assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        }
    }
    Ok(())
}

#[test]
fn lexical_error_is_typed_for_both_native_abi_entry_points() {
    use adze_glr_core::ParseTable;
    use adze_ir::{TokenPattern, builder::GrammarBuilder};
    use adze_tablegen::{AbiLanguageBuilder, TableGenError, lexer_gen::unsupported_pattern_reason};
    for text in [
        BAD,
        "",
        "a*",
        r"\s*",
        r"(ab)+$",
        r"\b(ab)+",
        "(",
        "[Z-A]",
        "+",
        "[^,]*",
        r"[01]*1[01]{14}",
        "^",
        r"'([^'\]|\.)*'",
    ] {
        let mut grammar = GrammarBuilder::new("author")
            .token("component", "[a-z]+")
            .word_token("component")
            .rule("root", vec!["component"])
            .start("root")
            .build();
        let pattern = TokenPattern::Regex(text.into());
        grammar.tokens.values_mut().next().unwrap().pattern = pattern.clone();
        let reason = unsupported_pattern_reason(&pattern, true).expect("unsupported word");
        // A missing table column must never hide an invalid declaration.
        let table = ParseTable::default();
        let builder = AbiLanguageBuilder::new(&grammar, &table);
        for result in [builder.try_generate(), builder.try_generate_for_module()] {
            let Err(TableGenError::UnsupportedLexerPattern { grammar, source }) = result else {
                panic!("expected lexical refusal for {text:?}");
            };
            assert_eq!(grammar, "author");
            assert_eq!(source.owner, "component");
            assert_eq!(source.pattern, text);
            assert!(reason.contains(&source.message));
        }
    }
}

#[test]
fn no_whitespace_rewrite_can_hide_an_invalid_extra() -> anyhow::Result<()> {
    for pattern in [r"\s*", r"\s+$", "[", ""] {
        let dir = tempfile::tempdir()?;
        let input = json!({"name":"comments",
            "rules":{"root":{"type":"STRING","value":"word"}},
            "extras":[{"type":"PATTERN","value":pattern}]});
        let Err(error) = build_parser_from_json(input.to_string(), options(dir.path(), false))
        else {
            panic!("silently admitted extra {pattern:?}")
        };
        let Some(adze_tablegen::TableGenError::UnsupportedLexerPattern { grammar, source }) =
            error.downcast_ref::<adze_tablegen::TableGenError>()
        else {
            panic!("unexpected error {error:#}")
        };
        assert_eq!(source.pattern, pattern);
        assert_eq!(grammar, "comments");
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    }
    Ok(())
}

#[cfg(feature = "build_parsers")]
#[test]
fn downstream_build_rejects_an_unemittable_declaration_then_recovers() -> anyhow::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let fixture = tempfile::Builder::new().prefix("adze-lexer-").tempdir()?;
    let dir = fixture.path();
    fs::create_dir(dir.join("src"))?;
    fs::copy(root.join("Cargo.lock"), dir.join("Cargo.lock"))?;
    fs::write(
        dir.join("Cargo.toml"),
        format!(
            r#"[package]
name = "lexer-consumer"
version = "0.0.0"
edition = "2024"
[workspace]
[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
[dependencies]
adze = {{path = {:?}, default-features = false}}
[build-dependencies]
adze-tool = {{path = {:?}}}
"#,
            root.join("runtime"),
            root.join("tool")
        ),
    )?;
    fs::write(
        dir.join("build.rs"),
        r#"fn main() { adze_tool::build_parsers(std::path::Path::new("src/main.rs")); }"#,
    )?;
    let valid = r##"
#[adze::grammar("record")]
pub mod record {
    use adze::Spanned;
    #[derive(Debug)]
    #[adze::language]
    pub struct Entry {
        #[adze::word]
        #[adze::leaf(pattern = r"[A-Z_]+")]
        pub key: String,
        #[adze::leaf(text = ":")]
        _separator: (),
        #[adze::leaf(pattern = r"[0-9a-f]+")]
        pub value: Spanned<String>,
    }
}
#[adze::grammar("operators")]
pub mod operators {
    use adze::Spanned;
    #[derive(Debug)]
    #[adze::language]
    pub struct Operation {
        #[adze::leaf(pattern = r"[a-z_][a-z0-9_]*")]
        pub name: Spanned<String>,
        #[adze::leaf(pattern = r"\+")]
        _op: (),
        #[adze::leaf(pattern = r"\d+\.\d+")]
        pub exact: Spanned<String>,
        #[adze::leaf(text = ":")]
        _sep: (),
        #[adze::leaf(pattern = r"[0-9]+(\.[0-9]+)?")]
        pub optional: Spanned<String>,
        #[adze::leaf(pattern = r"/\*[^*]*\*+(?:[^/*][^*]*\*+)*/")]
        pub block: Spanned<String>,
        #[adze::leaf(pattern = r"foo|bar|baz")]
        pub kind: Spanned<String>,
        #[adze::leaf(pattern = r".")]
        pub scalar: Spanned<String>,
        #[adze::leaf(pattern = r"//[^\n]*")]
        pub comment: Spanned<String>,
    }
}
#[adze::grammar("tokens")]
pub mod tokens {
    use adze::Spanned;
    #[derive(Debug)]
    #[adze::language]
    pub struct Row {
        #[adze::leaf(pattern = r"-?\d+")]
        pub int: Spanned<String>,
        #[adze::leaf(text = ";")]
        _a: (),
        #[adze::leaf(pattern = r"[a-z]+(-[a-z]+)*")]
        pub kebab: Spanned<String>,
        #[adze::leaf(text = ";")]
        _b: (),
        #[adze::leaf(pattern = r#""(\\.|[^"\\])*""#)]
        pub text: Spanned<String>,
        #[adze::leaf(pattern = r"(?s)/\*.*?\*/")]
        pub block: Spanned<String>,
        #[adze::leaf(pattern = r"\d{4}-\d{2}-\d{2}")]
        pub date: Spanned<String>,
        #[adze::leaf(pattern = r"(?i)select")]
        pub keyword: Spanned<String>,
        #[adze::leaf(pattern = r"\p{Lu}\p{L}*")]
        pub name: Spanned<String>,
    }
}
// Compound, lazy, counted, case-insensitive and Unicode tokens have no
// specialized matcher. Each is compiled to an automaton.
fn tokens_check() {
    for (int, kebab, text, block, date, keyword, name) in [
        ("-12", "foo-bar-baz", r#""a\"b""#, "/*x*/", "2026-12-24", "sElEcT", "Élan"),
        ("7", "x", r#""""#, "/* a\n * b **/", "0000-00-00", "SELECT", "Ωmega"),
    ] {
        let input = format!("{int};{kebab};{text}{block}{date}{keyword}{name}");
        let row = tokens::parse(&input).unwrap();
        let mut start = 0usize;
        for (item, expected, skip) in [
            (row.int, int, 0), (row.kebab, kebab, 1), (row.text, text, 1),
            (row.block, block, 0), (row.date, date, 0), (row.keyword, keyword, 0),
            (row.name, name, 0),
        ] {
            start += skip;
            let end = start + expected.len();
            assert_eq!(item.value, expected);
            assert_eq!(item.span, (start, end));
            start = end;
        }
        assert_eq!(start, input.len());
    }
    for input in [
        r#"-;a;""/**/2026-12-24selectA"#, r#"1;a-;""/**/2026-12-24selectA"#,
        r#"1;a;"open/**/2026-12-24selectA"#, r#"1;a;""/**/*/2026-12-24selectA"#,
        r#"1;a;""/**/2026-12-2selectA"#, r#"1;a;""/**/2026-12-24selecA"#,
        r#"1;a;""/**/2026-12-24selecta"#, r#"1;A;""/**/2026-12-24selectA"#,
    ] {
        assert!(tokens::parse(input).is_err(), "accepted {input:?}");
    }
}
fn operators_check() {
    for (num, block, kind, scalar, comment) in [
        ("9", "/**/", "foo", "é", "//"),
        ("0.15", "/*Ω*one**two***/", "bar", "🦀", "//más"),
        ("08", "/***/", "baz", "x", "//last"),
    ] {
        let input = format!("_a9+7.30:{num}{block}{kind}{scalar}{comment}");
        let row = operators::parse(&input).unwrap();
        let mut start = 0usize;
        for (item, expected, skip) in [
            (row.name, "_a9", 0), (row.exact, "7.30", 1), (row.optional, num, 1),
            (row.block, block, 0), (row.kind, kind, 0), (row.scalar, scalar, 0),
            (row.comment, comment, 0),
        ] {
            start += skip;
            let end = start + expected.len();
            assert_eq!(item.value, expected);
            assert_eq!(item.span, (start, end));
            start = end;
        }
        assert_eq!(start, input.len());
    }
    for input in [
        "A+1.2:3/**/foox//", "a+1:3/**/foox//", "a+1.:3/**/foox//",
        "a+1.2:3./**/foox//", "a+1.2:3e2/**/foox//", "a+1.2:3/*foox//",
        "a+1.2:3/**/xxx/**/foox//", "a+1.2:3/**/nopex//",
        "a+1.2:3/**/foo\n//", "a+1.2:3/**/foox//a\nb",
    ] {
        assert!(operators::parse(input).is_err(), "accepted {input:?}");
    }
}
pub fn exercise() {
    operators_check();
    tokens_check();
    let input = "A_:09af";
    let doc = record::parse_document(input).unwrap();
    assert!(doc.diagnostics().is_empty());
    for item in [record::parse(input).unwrap(), doc.ast::<record::Entry>().unwrap()] {
        assert_eq!(item.key, "A_");
        assert_eq!(item.value.value, "09af");
        assert_eq!(item.value.span, (3,7));
    }
    for invalid in ["a:0", "A:ffZ", "A:0-9", "A1:0"] {
        assert!(record::parse(invalid).is_err());
    }
    println!("checked record");
}
"##;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("target"))
        .join("build-script-error-consumer");
    // Keep the build-script entry point fixed. Only the sibling grammar is
    // edited and repaired, as in a generated starter.
    fs::write(
        dir.join("src/main.rs"),
        "mod grammar; fn main() { grammar::exercise(); }",
    )?;
    let run = |source: &str| -> anyhow::Result<_> {
        fs::write(dir.join("src/grammar.rs"), source)?;
        Ok(std::process::Command::new(env!("CARGO"))
            .args(["run", "--quiet", "--offline"])
            .current_dir(dir)
            .env("CARGO_TARGET_DIR", &target)
            .env("ADZE_USE_PURE_RUST", "1")
            .output()?)
    };
    let rejected = run(&valid.replace("[0-9a-f]+", BAD))?;
    let err = String::from_utf8_lossy(&rejected.stderr);
    assert!(!rejected.status.success(), "missing lexer admitted");
    for part in [
        "src/main.rs",
        "grammar.rs:13:32:",
        "field `value`",
        "adze::leaf",
        "record",
        "token",
        "unsupported lexical pattern",
        BAD,
    ] {
        assert!(err.contains(part), "missing {part:?} in {err}");
    }
    assert!(!err.contains("main.rs:13:32:"), "{err}");
    let accepted = run(valid)?;
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    assert_eq!(String::from_utf8(accepted.stdout)?.trim(), "checked record");
    Ok(())
}

#[test]
fn grammar_js_refusal_names_the_authored_file() -> anyhow::Result<()> {
    use adze_tool::pure_rust_builder::build_parser_from_grammar_js;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("grammar.js");
    let source = r#"module.exports = grammar({
        name: 'codes',
        rules: {
            source_file: $ => $.identifier,
            identifier: $ => /[0-9a-f]+$/
        }
    });"#;
    fs::write(&path, source)?;
    let output = dir.path().join("out");
    let Err(error) = build_parser_from_grammar_js(&path, options(&output, false)) else {
        panic!("unemittable grammar.js terminal admitted")
    };
    let message = format!("{error:#}");
    for part in [path.to_str().unwrap(), "codes", BAD, "token", "unsupported"] {
        assert!(message.contains(part), "{part} missing from {message}");
    }
    assert!(!output.exists());
    fs::write(&path, source.replace(BAD, "[0-9a-f]+"))?;
    let result = build_parser_from_grammar_js(&path, options(&output, false))?;
    assert!(Path::new(&result.parser_path).is_file());
    Ok(())
}
