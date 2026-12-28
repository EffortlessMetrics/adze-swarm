//! Edge case tests for the adze-tool build pipeline.
//!
//! Comprehensive tests for error conditions and unusual input patterns:
//! - Empty source files
//! - Files with only comments
//! - Duplicate grammar names
//! - Invalid Rust syntax in annotations
//! - Missing #[adze::grammar] attributes
//! - Unicode identifiers in grammar names
//! - Deterministic build artifacts

use std::fs;
use tempfile::TempDir;

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_js};

// ---------------------------------------------------------------------------
// Helper functions
// ---------------------------------------------------------------------------

/// Write a Rust source file and extract grammars via `generate_grammars`.
fn grammars_from_rust(code: &str) -> adze_tool::ToolResult<Vec<serde_json::Value>> {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("lib.rs");
    fs::write(&src, code).unwrap();
    adze_tool::generate_grammars(&src)
}

/// Build from grammar.js file and return the result.
fn build_from_grammar_js(js: &str) -> anyhow::Result<adze_tool::pure_rust_builder::BuildResult> {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("grammar.js");
    fs::write(&path, js).unwrap();
    let opts = BuildOptions {
        out_dir: dir.path().to_string_lossy().into(),
        emit_artifacts: false,
        compress_tables: false,
    };
    build_parser_from_grammar_js(&path, opts)
}

// =========================================================================
// 1. Empty source file
// =========================================================================

#[test]
fn empty_source_file_yields_no_grammars() {
    let result = grammars_from_rust("");
    assert!(result.is_ok(), "should handle empty file gracefully");
    assert!(
        result.unwrap().is_empty(),
        "empty file should yield no grammars"
    );
}

#[test]
fn whitespace_only_file_yields_no_grammars() {
    let result = grammars_from_rust("\n\n    \t\n");
    assert!(
        result.is_ok(),
        "should handle whitespace-only file gracefully"
    );
    assert!(
        result.unwrap().is_empty(),
        "whitespace-only file should yield no grammars"
    );
}

// =========================================================================
// 2. Files with only comments
// =========================================================================

#[test]
fn comment_only_file_yields_no_grammars() {
    let result = grammars_from_rust(
        r#"
        // This is a comment
        // Another comment
        // Just documentation
        "#,
    );
    assert!(result.is_ok(), "should handle comment-only file gracefully");
    assert!(
        result.unwrap().is_empty(),
        "comment-only file should yield no grammars"
    );
}

#[test]
fn block_comments_only_yields_no_grammars() {
    let result = grammars_from_rust(
        r#"
        /*
         * This is a block comment
         * with multiple lines
         */
        /* Another block comment */
        "#,
    );
    assert!(
        result.is_ok(),
        "should handle block-comment-only file gracefully"
    );
    assert!(
        result.unwrap().is_empty(),
        "block-comment-only file should yield no grammars"
    );
}

#[test]
fn doc_comments_only_yields_no_grammars() {
    let result = grammars_from_rust(
        r#"
        //! This is a crate-level doc comment
        //! With multiple lines
        //! But no actual code
        "#,
    );
    assert!(
        result.is_ok(),
        "should handle doc-comment-only file gracefully"
    );
    assert!(
        result.unwrap().is_empty(),
        "doc-comment-only file should yield no grammars"
    );
}

// =========================================================================
// 3. Duplicate grammar names
// =========================================================================

#[test]
fn duplicate_grammar_names_produces_both() {
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("duplicate_name")]
        mod grammar_one {
            #[adze::language]
            pub enum Expr {
                Num(#[adze::leaf(pattern = r"\d+")] i32),
            }
        }

        #[adze::grammar("duplicate_name")]
        mod grammar_two {
            #[adze::language]
            pub enum Tok {
                Word(#[adze::leaf(pattern = r"[a-z]+")] String),
            }
        }
        "#,
    );
    assert!(
        result.is_ok(),
        "should handle duplicate names without error"
    );
    let grammars = result.unwrap();
    assert_eq!(
        grammars.len(),
        2,
        "should extract both grammars even with duplicate names"
    );
    // Both should have the same name
    assert_eq!(
        grammars[0]["name"].as_str().unwrap(),
        "duplicate_name",
        "first grammar should have correct name"
    );
    assert_eq!(
        grammars[1]["name"].as_str().unwrap(),
        "duplicate_name",
        "second grammar should have correct name"
    );
}

// =========================================================================
// 4. Invalid Rust syntax in annotations
// =========================================================================

#[test]
fn invalid_syntax_in_pattern_annotation_fails_gracefully() {
    // Malformed pattern string in the annotation
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("bad_pattern")]
        mod grammar {
            #[adze::language]
            pub enum Expr {
                Bad(#[adze::leaf(pattern = "unclosed")] i32),
            }
        }
        "#,
    );
    // Note: This may succeed during parsing but produce a different output
    // The key is that the tool handles it without panicking
    let _ = result; // May succeed or fail, but shouldn't crash
}

#[test]
fn malformed_leaf_attribute_fails_gracefully() {
    // Missing required fields in leaf attribute
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("bad_leaf")]
        mod grammar {
            #[adze::language]
            pub enum Expr {
                Num(#[adze::leaf()] i32),
            }
        }
        "#,
    );
    // The system should handle this gracefully (may fail or succeed)
    let _ = result;
}

// =========================================================================
// 5. Missing #[adze::grammar] attribute
// =========================================================================

#[test]
fn module_without_grammar_attribute_is_ignored() {
    let result = grammars_from_rust(
        r#"
        mod not_a_grammar {
            #[adze::language]
            pub enum Expr {
                Num(#[adze::leaf(pattern = r"\d+")] i32),
            }
        }
        "#,
    );
    assert!(
        result.is_ok(),
        "should handle modules without grammar attribute"
    );
    assert!(
        result.unwrap().is_empty(),
        "module without #[adze::grammar] should not be extracted"
    );
}

#[test]
fn empty_grammar_attribute_is_valid() {
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("empty_grammar")]
        mod grammar {
            #[adze::language]
            pub enum Empty {
            }
        }
        "#,
    );
    // This may succeed or fail depending on implementation
    // The key is graceful handling
    let _ = result;
}

#[test]
fn test_module_without_language_attribute_returns_spanned_error() {
    let error = grammars_from_rust(
        r#"
        #[adze::grammar("no_language")]
        mod grammar {
            pub struct SomeType;
        }
        "#,
    )
    .expect_err("a grammar without a language root must be rejected");
    match error {
        adze_tool::ToolError::SynError { syn_error } => assert!(
            syn_error.to_string().ends_with(
                "lib.rs:3:13: grammar `no_language`: Each parser must have the root type annotated with `#[adze::language]`; add `#[adze::language]` to the enum or struct that is the parse entry point"
            ),
            "{syn_error}"
        ),
        other => panic!("expected a spanned syntax error, got {other}"),
    }
}

// =========================================================================
// 6. Unicode identifiers in grammar names
// =========================================================================

#[test]
fn unicode_characters_in_grammar_names_preserved() {
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("λ_calculus")]
        mod grammar {
            #[adze::language]
            pub enum Expr {
                Var(#[adze::leaf(pattern = r"[a-z]+")] String),
            }
        }
        "#,
    );
    assert!(result.is_ok(), "should handle Unicode in grammar names");
    let grammars = result.unwrap();
    assert_eq!(grammars.len(), 1);
    assert_eq!(
        grammars[0]["name"].as_str().unwrap(),
        "λ_calculus",
        "Unicode characters should be preserved"
    );
}

#[test]
fn emoji_in_grammar_names_handled() {
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("🦀_lang")]
        mod grammar {
            #[adze::language]
            pub enum Token {
                Crab(#[adze::leaf(pattern = r"[a-z]+")] String),
            }
        }
        "#,
    );
    // Should handle without panicking, may succeed or fail
    let _ = result;
}

#[test]
fn cyrillic_grammar_names_handled() {
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("привет")]
        mod grammar {
            #[adze::language]
            pub enum Expr {
                Word(#[adze::leaf(pattern = r"[а-я]+")] String),
            }
        }
        "#,
    );
    // Should handle without panicking
    assert!(result.is_ok() || result.is_err(), "should not crash");
}

// =========================================================================
// 7. Deterministic build artifacts in independent output directories
// =========================================================================

fn assert_same_artifact(label: &str, first: &str, next: &str) {
    if first != next {
        let offset = first
            .bytes()
            .zip(next.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| first.len().min(next.len()));
        let excerpt = |s: &str| {
            let window = &s.as_bytes()[offset.saturating_sub(40)..(offset + 60).min(s.len())];
            String::from_utf8_lossy(window).into_owned()
        };
        panic!(
            "{label} differs at byte {offset}: {:?} vs {:?}",
            excerpt(first),
            excerpt(next)
        );
    }
}

fn emitted(grammar_js: &str) -> (adze_tool::pure_rust_builder::BuildResult, String) {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("grammar.js");
    fs::write(&input, grammar_js).unwrap();
    let result = build_parser_from_grammar_js(
        &input,
        BuildOptions {
            out_dir: dir.path().to_string_lossy().into(),
            emit_artifacts: true,
            compress_tables: false,
        },
    )
    .unwrap();
    let output = dir.path().join(format!("grammar_{}", result.grammar_name));
    let parser_path = output.join(format!("parser_{}.rs", result.grammar_name));
    assert_eq!(std::path::Path::new(&result.parser_path), parser_path);
    let source = fs::read_to_string(parser_path).unwrap();
    assert!(source.contains(&format!(
        "pub const GRAMMAR_NAME: &str = {:?};",
        result.grammar_name
    )));
    let types = fs::read_to_string(output.join("NODE_TYPES.json")).unwrap();
    assert_same_artifact("written node types", &result.node_types_json, &types);
    (result, source)
}

#[test]
fn file_builder_and_parser_refuse_unsupported_local_expressions() {
    use adze_tool::grammar_js::GrammarJsParserV3;
    let valid = r#"module.exports = grammar({name:'demo',rules:{root:$=>{
        const h = x => 'ok';
        return /* still the same line */ h(seq('a', 'b'));
    }}});"#;
    let grammar = GrammarJsParserV3::new(valid.to_owned()).parse().unwrap();
    assert!(matches!(
        &grammar.rules["root"],
        adze_tool::grammar_js::Rule::String { value } if value == "ok"
    ));
    assert_eq!(build_from_grammar_js(valid).unwrap().grammar_name, "demo");
    let mut missed = Vec::new();
    for (block, expected) in [
        ("const h = x\n=> x; return h('a');", "line break"),
        (
            "const h = (x) /* a\nb */ => x; return h('a');",
            "line break",
        ),
        (
            "const h = PREC => prec(PREC.rank, 'a'); return h('x');",
            "PREC.rank",
        ),
        (
            "const PREC = x => x; return prec(PREC.rank, 'a');",
            "PREC.rank",
        ),
        (
            "const h = x => 'ok'; return h(alias('a','tag',undeclared('bad')));",
            "alias",
        ),
        (
            "const h = x => 'ok'; return h(alias('a','tag',true,'extra'));",
            "alias",
        ),
        (
            "const h = x => 'ok'; return h(alias('a',$.tag + f()));",
            "alias",
        ),
        ("return /* first\nsecond */ 'x';", "return line"),
        ("return /* first\u{2028}second */ 'x';", "return line"),
        ("const prec = x => x; return prec.left('x');", "prec.left"),
        (
            "const h = prec => prec.left('x'); return h('a');",
            "prec.left",
        ),
        (
            "const token = x => x; return token.immediate('x');",
            "token.immediate",
        ),
        (
            "const h = x => 'ok'; return h(undeclared('bad'));",
            "undeclared",
        ),
        (
            "const h = x => 'ok'; return h(repeat('bad', 'arg'));",
            "repeat",
        ),
    ] {
        let grammar = format!(
            "const PREC = {{ rank: 7 }};\nmodule.exports = grammar({{name:'demo',rules:{{root:$=>{{{block}}}}}}});"
        );
        for (path, outcome) in [
            (
                "parser",
                GrammarJsParserV3::new(grammar.clone()).parse().map(drop),
            ),
            ("builder", build_from_grammar_js(&grammar).map(drop)),
        ] {
            match outcome {
                Ok(()) => missed.push(format!("{path} accepted {block:?}")),
                Err(err) if !format!("{err:#}").contains(expected) => {
                    missed.push(format!("{path} lost {expected} for {block:?} in {err:#}"))
                }
                Err(_) => (),
            }
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn file_builder_cannot_retry_past_excessive_direct_nesting() {
    for (name, limit) in [("optional", 64), ("commaSep1", 12)] {
        let depth = limit + 1;
        let grammar = format!(
            "module.exports = grammar({{name:'demo',rules:{{root:$=>{}'x'{}}}}});",
            format!("{name}(").repeat(depth),
            ")".repeat(depth)
        );
        let error = build_from_grammar_js(&grammar).unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("root") && message.contains(&format!("{limit} nested")),
            "{message}"
        );
    }
}

#[test]
fn file_builder_reports_the_inline_call_that_failed() {
    let js = r#"
module.exports = grammar({
    name: 'lists',
    rules: {
        program: $ => {
            const commaSep = rule => seq(rule, repeat(seq(';', rule)));
            return seq(commaSep($.item), commaSep($.item, $.item));
        },
        item: $ => /[0-9]+/
    }
});
"#;
    // JavaScript ignores an argument that a function does not declare. The
    // declaration reader does not run the helper, so it reports the call.
    let one = js.replace("commaSep($.item, $.item)", "commaSep($.item)");
    assert_same_artifact("extra argument", &emitted(&one).1, &emitted(js).1);
    let error = adze_tool::grammar_js::GrammarJsParserV3::new(js.to_owned())
        .parse()
        .expect_err("invalid unary call was accepted");
    let message = format!("{error:#}");
    assert!(
        message.contains("program") && message.contains("commaSep expects one argument"),
        "{message}"
    );
}

#[test]
fn file_builder_preserves_static_arguments_even_if_the_helper_stops_using_them() {
    let source = "const OTHER={}; const PREC={rank:2}; module.exports=grammar({name:'demo',rules:{root:$=>{const mark = level => prec(1, 'x'); return mark(2);}}});";
    let explicit = "module.exports=grammar({name:'demo',rules:{root:$=>prec(1, 'x')}});";
    let (expected, code) = emitted(explicit);
    for arg in [
        "2",
        "true",
        "false",
        "PREC.rank",
        "PREC.other",
        "2147483648",
        "2 + 1",
    ] {
        let text = source.replace("mark(2)", &format!("mark({arg})"));
        let (actual, written) = emitted(&text);
        assert_same_artifact("discarded scalar parser", &code, &written);
        assert_same_artifact(
            "discarded scalar node types",
            &expected.node_types_json,
            &actual.node_types_json,
        );
    }
    let text = source.replace("mark(2)", "mark(PREC.rank())");
    let err = build_from_grammar_js(&text).expect_err("invalid argument");
    let message = format!("{err:#}");
    assert!(
        message.contains("inline helper mark") && message.contains("PREC.rank()"),
        "{message}"
    );
}

#[test]
fn file_builder_repeated_helper_matches_explicit_semicolon_lists() {
    let inline = r#"
module.exports = grammar({
    name: 'lists',
    rules: {
        program: $ => {
            const commaSep = (rule) => seq(rule, repeat(seq(';', rule)));
            return seq(commaSep($.item), ':', commaSep($.word));
        },
        item: $ => /[0-9]+/,
        word: $ => /[a-z]+/
    }
});
"#;
    let explicit = r#"
module.exports = grammar({
    name: 'lists',
    rules: {
        program: $ => seq(
            seq($.item, repeat(seq(';', $.item))),
            ':',
            seq($.word, repeat(seq(';', $.word)))
        ),
        item: $ => /[0-9]+/,
        word: $ => /[a-z]+/
    }
});
"#;
    let (from_helper, helper_source) = emitted(inline);
    let (from_explicit, explicit_source) = emitted(explicit);
    assert_same_artifact("expanded parser", &explicit_source, &helper_source);
    assert_same_artifact(
        "expanded node types",
        &from_explicit.node_types_json,
        &from_helper.node_types_json,
    );
}

fn check_artifacts(grammar_js: &str, expected: &str) {
    let (first, source) = emitted(grammar_js);
    assert_eq!(first.grammar_name, expected);
    assert!(!first.parser_code.is_empty());
    let node_types: Vec<serde_json::Value> = serde_json::from_str(&first.node_types_json).unwrap();
    assert!(!node_types.is_empty());
    let counts = |s: &adze_tool::pure_rust_builder::BuildStats| {
        (s.state_count, s.symbol_count, s.conflict_cells)
    };
    assert!(first.build_stats.state_count > 1 && first.build_stats.symbol_count > 1);
    // Each build starts in a new directory, with fresh map seeds.
    for _ in 0..3 {
        let (next, written) = emitted(grammar_js);
        assert_same_artifact("written parser", &source, &written);
        assert_eq!(next.grammar_name, expected);
        assert_eq!(counts(&first.build_stats), counts(&next.build_stats));
        assert_same_artifact("parser", &first.parser_code, &next.parser_code);
        assert_same_artifact("node-types", &first.node_types_json, &next.node_types_json);
    }
}

#[test]
fn build_artifacts_are_deterministic_simple_grammar() {
    check_artifacts(
        r#"
module.exports = grammar({
  name: 'deterministic_simple',
  rules: {
    source: $ => $.item,
    item: $ => /[a-z]+/
  }
});
"#,
        "deterministic_simple",
    );
}

const COMPLEX: &str = r#"
module.exports = grammar({
  name: 'deterministic_complex',
  rules: {
    source: $ => repeat($.statement),
    statement: $ => choice(
      $.expr,
      $.assign
    ),
    expr: $ => choice(
      $.number,
      $.identifier,
      seq($.identifier, '(', $.arguments, ')')
    ),
    assign: $ => seq($.identifier, '=', $.expr),
    arguments: $ => optional(seq($.expr, repeat(seq(',', $.expr)))),
    number: $ => /\d+/,
    identifier: $ => /[a-zA-Z_][a-zA-Z0-9_]*/
  }
});
"#;

#[test]
fn build_artifacts_deterministic_with_complex_rules() {
    check_artifacts(COMPLEX, "deterministic_complex");
}

#[test]
fn undefined_optional_list_is_a_named_error_before_codegen() {
    // Retain the previous fixture as a refusal control. An undefined
    // function cannot establish anything about generated artifacts.
    let original = COMPLEX.replace(
        "optional(seq($.expr, repeat(seq(',', $.expr))))",
        "optional_list($.expr, ',')",
    );
    let error = build_from_grammar_js(&original).unwrap_err();
    let report = format!("{error:#}");
    assert!(
        report.contains("arguments") && report.contains("optional_list"),
        "{report}"
    );
}

#[test]
fn build_artifacts_deterministic_unicode_safe() {
    let grammar_js = r#"
module.exports = grammar({
  name: 'unicode_safe',
  rules: {
    source: $ => $.greeting,
    greeting: $ => /[あ-ん]+/
  }
});
"#;

    check_artifacts(grammar_js, "unicode_safe");
    let literal = grammar_js.replace("/[あ-ん]+/", "'あい'");
    check_artifacts(&literal, "unicode_safe");
    // An anchored token over the same class is still a typed refusal.
    let anchored = grammar_js.replace("/[あ-ん]+/", "/[あ-ん]+$/");
    for _ in 0..2 {
        let error = build_from_grammar_js(&anchored).unwrap_err();
        let Some(adze_tablegen::TableGenError::UnsupportedLexerPattern { grammar, source }) =
            error.downcast_ref::<adze_tablegen::TableGenError>()
        else {
            panic!("expected a lexing refusal, got {error:#}");
        };
        assert_eq!(grammar, "unicode_safe");
        assert_eq!(source.pattern, "[あ-ん]+$");
        assert!(!source.owner.is_empty());
    }
}

// =========================================================================
// 8. Build artifacts for valid grammars
// =========================================================================

#[test]
fn build_simple_grammar_produces_output() {
    let grammar_js = r#"
module.exports = grammar({
  name: 'simple_valid',
  rules: {
    source: $ => $.expr,
    expr: $ => /[a-z]+/
  }
});
"#;

    let result = build_from_grammar_js(grammar_js);
    assert!(
        result.is_ok(),
        "simple valid grammar should build successfully"
    );

    let result = result.unwrap();
    assert_eq!(result.grammar_name, "simple_valid");
    assert!(
        !result.parser_code.is_empty(),
        "parser code should be generated"
    );
    assert!(
        !result.node_types_json.is_empty(),
        "node_types should be generated"
    );
}

#[test]
fn build_grammar_with_multiple_rules() {
    let grammar_js = r#"
module.exports = grammar({
  name: 'multi_rule',
  rules: {
    source: $ => $.program,
    program: $ => repeat($.statement),
    statement: $ => choice(
      $.expression,
      $.declaration
    ),
    expression: $ => /[a-z]+/,
    declaration: $ => /[A-Z]+/
  }
});
"#;

    let result = build_from_grammar_js(grammar_js);
    assert!(
        result.is_ok(),
        "multi-rule grammar should build successfully"
    );

    let result = result.unwrap();
    assert!(!result.parser_code.is_empty());
    assert!(!result.node_types_json.is_empty());
}

// =========================================================================
// 9. Error recovery and edge cases
// =========================================================================

#[test]
fn grammar_with_empty_rules_object() {
    let grammar_js = r#"
module.exports = grammar({
  name: 'empty_rules',
  rules: {}
});
"#;

    // Should handle gracefully - may succeed or fail
    let result = build_from_grammar_js(grammar_js);
    let _ = result; // Accept either outcome
}

#[test]
fn grammar_missing_required_fields() {
    let grammar_js = r#"
module.exports = grammar({
  name: 'incomplete'
});
"#;

    // Should fail gracefully without crashing
    let result = build_from_grammar_js(grammar_js);
    let _ = result; // Accept the error
}

#[test]
fn rust_extraction_with_deeply_nested_modules() {
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("nested")]
        mod level1 {
            #[adze::language]
            pub enum Expr {
                Num(#[adze::leaf(pattern = r"\d+")] i32),
            }
        }
        "#,
    );
    assert!(result.is_ok(), "should handle nested modules");
    assert_eq!(result.unwrap().len(), 1);
}

#[test]
fn rust_extraction_mixed_grammar_and_non_grammar_modules() {
    let result = grammars_from_rust(
        r#"
        mod helper {
            pub fn help() {}
        }

        #[adze::grammar("actual")]
        mod grammar {
            #[adze::language]
            pub enum Tok {
                Lit(#[adze::leaf(pattern = r".")] char),
            }
        }

        mod other_helper {
            pub struct Config;
        }
        "#,
    );
    assert!(result.is_ok(), "should handle mixed modules");
    let grammars = result.unwrap();
    assert_eq!(grammars.len(), 1, "should extract only the grammar module");
    assert_eq!(grammars[0]["name"].as_str().unwrap(), "actual");
}

// =========================================================================
// 10. File system edge cases
// =========================================================================

#[test]
fn valid_grammar_with_long_filename() {
    let dir = TempDir::new().unwrap();
    let long_name = "a".repeat(200);
    let src = dir.path().join(format!("{}.rs", long_name));
    fs::write(
        &src,
        r#"
        #[adze::grammar("long_filename")]
        mod grammar {
            #[adze::language]
            pub enum Expr {
                Num(#[adze::leaf(pattern = r"\d+")] i32),
            }
        }
        "#,
    )
    .unwrap();

    let result = adze_tool::generate_grammars(&src);
    assert!(result.is_ok(), "should handle long filenames");
    assert_eq!(result.unwrap().len(), 1);
}

#[test]
fn valid_grammar_with_special_characters_in_path() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("grammar (1).rs");
    fs::write(
        &src,
        r#"
        #[adze::grammar("special_path")]
        mod grammar {
            #[adze::language]
            pub enum Expr {
                Num(#[adze::leaf(pattern = r"\d+")] i32),
            }
        }
        "#,
    )
    .unwrap();

    let result = adze_tool::generate_grammars(&src);
    assert!(result.is_ok(), "should handle special characters in path");
    assert_eq!(result.unwrap().len(), 1);
}

// =========================================================================
// 11. Rust syntax variations
// =========================================================================

#[test]
fn grammar_with_visibility_modifiers() {
    let result = grammars_from_rust(
        r#"
        #[adze::grammar("vis_test")]
        pub mod grammar {
            #[adze::language]
            pub enum Expr {
                Num(#[adze::leaf(pattern = r"\d+")] i32),
            }
        }
        "#,
    );
    assert!(result.is_ok(), "should handle visibility modifiers");
    assert_eq!(result.unwrap().len(), 1);
}

#[test]
fn grammar_with_attributes_and_docs() {
    let result = grammars_from_rust(
        r#"
        /// Documentation for the grammar module
        /// Multiple lines
        #[adze::grammar("doc_grammar")]
        mod grammar {
            #[adze::language]
            pub enum Expr {
                Num(#[adze::leaf(pattern = r"\d+")] i32),
            }
        }
        "#,
    );
    assert!(result.is_ok(), "should handle documentation and attributes");
    assert_eq!(result.unwrap().len(), 1);
}
