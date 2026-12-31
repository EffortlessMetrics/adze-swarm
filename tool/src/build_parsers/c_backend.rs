//! Tree-sitter C backend generation and compilation.

use serde_json::Value;
use tree_sitter_generate::generate_parser_for_grammar;

use super::{BuildParserOptions, artifacts, scanner, sysroot};
use crate::GENERATED_SEMANTIC_VERSION;

pub(crate) fn ensure_tree_sitter_cli_if_required() {
    if std::env::var("ADZE_REQUIRE_TS_CLI").is_ok()
        && let Err(e) = std::process::Command::new("tree-sitter")
            .arg("--version")
            .output()
    {
        eprintln!("Warning: tree-sitter CLI not found or not executable");
        eprintln!("  Details: {}", e);
        eprintln!("  Hint: Install tree-sitter CLI >= 0.22 with: npm install -g tree-sitter-cli");
        eprintln!("  Then verify with: tree-sitter --version");
    }
}

// An anonymous regex in an inline tuple variant otherwise disappears
// from the native tree. For example, both the identifier and number arms
// of an enum can become the same childless node. Keep a named alias on
// the selected token. The pure Rust builder already has token identity.
pub(super) fn grammars(root_file: &std::path::Path) -> crate::ToolResult<Vec<Value>> {
    let file = crate::load_grammar_file(root_file, |_, _| {}).inspect_err(|error| {
        // The caller reports the cause. Show its place here.
        if let crate::ToolError::SynError { syn_error } = error
            && let Ok(source) = std::fs::read_to_string(root_file)
        {
            let (message, excerpt) =
                crate::source_excerpt::explain_syntax_error(&source, syn_error);
            eprintln!("{}:{message}", root_file.display());
            if let Some(excerpt) = excerpt {
                eprintln!("{excerpt}");
            }
        }
    })?;
    crate::grammar_values(&file.output().items, Some(root_file))
        .map_err(|error| {
            // The caller reports the cause. Show its place here.
            if let Some(place) = error.place() {
                eprintln!("{place}");
            }
            error.source
        })?
        .into_iter()
        .map(|(module, mut grammar)| {
            if let Some((_, items)) = &module.content {
                for item in items {
                    if let syn::Item::Enum(decl) = item {
                        alias_inline_patterns(decl, &mut grammar)?;
                    }
                }
            }
            if release_repeated_word(&mut grammar) {
                println!(
                    "cargo:warning=adze: the Tree-sitter C generator ignores `#[adze::word]` \
                     in `{}`, because another leaf repeats its pattern",
                    module.ident
                );
            }
            Ok(grammar)
        })
        .collect()
}

/// Tree-sitter refuses a word rule whose token has another use. Drop the word
/// of a rule that is only a pattern when another leaf repeats that pattern.
fn release_repeated_word(grammar: &mut Value) -> bool {
    fn uses(value: &Value, pattern: &Value) -> usize {
        if value == pattern {
            return 1;
        }
        match value {
            Value::Array(items) => items.iter().map(|item| uses(item, pattern)).sum(),
            Value::Object(entries) => entries.values().map(|item| uses(item, pattern)).sum(),
            _ => 0,
        }
    }
    let repeated = grammar
        .get("word")
        .and_then(Value::as_str)
        .zip(grammar.get("rules"))
        .is_some_and(|(word, rules)| {
            rules.get(word).is_some_and(|rule| {
                rule.get("type").is_some_and(|kind| kind == "PATTERN") && uses(rules, rule) > 1
            })
        });
    if repeated && let Some(word) = grammar.get_mut("word") {
        *word = Value::Null;
    }
    repeated
}

fn alias_inline_patterns(decl: &syn::ItemEnum, grammar: &mut Value) -> crate::ToolResult<()> {
    let name = decl.ident.to_string();
    let word = grammar.get("word").cloned();
    // Tree-sitter's word rule must be a plain token, so the score of a scored
    // variant moves to the place that refers to it.
    let mut word_score = None;
    if let Some(rule) = word
        .as_ref()
        .and_then(Value::as_str)
        .filter(|word| {
            let mut variants = decl.variants.iter();
            variants.any(|variant| format!("{name}_{}", variant.ident) == *word)
        })
        .and_then(|word| grammar.get_mut("rules")?.get_mut(word))
        && rule.get("type").is_some_and(|kind| kind == "PREC_DYNAMIC")
        && let Some(token) = rule.get_mut("content").map(Value::take)
    {
        word_score = rule.get("value").cloned();
        *rule = token;
    }
    // Expansion emits one CHOICE member per Rust variant in source order.
    // Reject drift before pairing a declaration with the wrong matcher.
    let arms = grammar
        .get_mut("rules")
        .and_then(|rules| rules.get_mut(&name))
        .filter(|rule| rule.get("type").is_some_and(|kind| kind == "CHOICE"))
        .and_then(|rule| rule.get_mut("members"))
        .and_then(Value::as_array_mut)
        .filter(|arms| arms.len() == decl.variants.len())
        .ok_or_else(|| crate::ToolError::GrammarValidation {
            reason: format!("C grammar for `{name}` must retain one choice per variant"),
        })?;
    for (variant, arm) in decl.variants.iter().zip(arms) {
        if let Some(score) = &word_score
            && arm.get("name") == word.as_ref()
        {
            let reference = arm.take();
            *arm = serde_json::json!({
                "type": "PREC_DYNAMIC", "value": score, "content": reference,
            });
            continue;
        }
        let leaf = if arm.get("type").is_some_and(|kind| kind == "FIELD") {
            let Some(content) = arm.get_mut("content") else {
                continue;
            };
            content
        } else {
            arm
        };
        if leaf.get("type").is_some_and(|kind| kind == "PATTERN") {
            let path = format!("{name}_{}", variant.ident);
            // Tree-sitter requires the word rule to be the only use of its
            // token. A reference to the rule gives the node the same name.
            *leaf = if word.as_ref().is_some_and(|word| *word == path) {
                serde_json::json!({ "type": "SYMBOL", "name": path })
            } else {
                let pattern = leaf.take();
                serde_json::json!({
                    "type": "ALIAS", "named": true, "value": path, "content": pattern,
                })
            };
        }
    }
    Ok(())
}

// One line, because the cause follows it in both error formats.
const PURE_RUST_HINT: &str = " (adze-tool used the Tree-sitter C generator because this \
package has no `pure-rust` feature enabled; for the pure-Rust parser, set \
`default = [\"pure-rust\"]` and `pure-rust = [\"adze/pure-rust\"]` under [features] in \
Cargo.toml)";

pub(super) fn compile_or_panic(
    root_file: &std::path::Path,
    build: super::CBuild,
    options: &BuildParserOptions,
) {
    if let Err(error) = compile_all(root_file, build, options) {
        panic!("{error:#}");
    }
}

pub(super) fn compile_all(
    root_file: &std::path::Path,
    build: super::CBuild,
    options: &BuildParserOptions,
) -> anyhow::Result<()> {
    use anyhow::Context;
    // The Rust pass already accepted these grammars, so a missing feature is
    // the likely reason that Cargo reached the C generator at all.
    let hint = if build.rust_failure.is_none() {
        PURE_RUST_HINT
    } else {
        ""
    };
    for grammar in &build.grammars {
        compile_grammar(grammar, options).with_context(|| {
            let name = grammar
                .get("name")
                .and_then(|name| name.as_str())
                .unwrap_or("<unnamed>");
            format!(
                "adze: failed to build C parser for {name} from {}{hint}",
                root_file.display()
            )
        })?;
    }
    if let Some(reason) = build.rust_failure {
        for grammar in &build.grammars {
            let name = grammar
                .get("name")
                .and_then(Value::as_str)
                .context("missing grammar name after C generation")?;
            super::pure_rust::invalidate_stale_module(&options.out_dir, name, &reason)
                .with_context(|| {
                    format!(
                        "invalidating Rust output for {name} from {} after {reason}",
                        root_file.display()
                    )
                })?;
        }
    }
    Ok(())
}

pub(super) fn compile_grammar(grammar: &Value, options: &BuildParserOptions) -> anyhow::Result<()> {
    use anyhow::Context;

    let grammar_str = serde_json::to_string(grammar).context("encoding C grammar")?;
    if options.emit_artifacts {
        eprintln!(
            "Generated grammar JSON:\n{}",
            serde_json::to_string_pretty(grammar)?
        );
    }

    // Diagnostic copies are best effort. Never report that a failed dump
    // contains this invocation's grammar.
    let dump_path = artifacts::dump_path(options);
    let dump = std::fs::write(&dump_path, &grammar_str);
    let (grammar_name, grammar_c) =
        generate_parser_for_grammar(&grammar_str, GENERATED_SEMANTIC_VERSION).with_context(
            || {
                let location = match dump {
                    Ok(()) => format!("grammar JSON at {}", dump_path.display()),
                    Err(error) => format!("could not write {}: {error}", dump_path.display()),
                };
                format!("Tree-sitter C generation failed ({location})")
            },
        )?;
    let named_path = dump_path.with_file_name(format!("grammar_{grammar_name}.json"));
    let _ = std::fs::write(named_path, grammar_str);

    let artifacts =
        artifacts::GrammarArtifacts::create(&grammar_name, grammar, &grammar_c, options)?;
    let sysroot_dir = sysroot::write_wasm_sysroot_if_needed(&artifacts.dir)?;

    let mut c_config = cc::Build::new();
    configure_c_compiler(&mut c_config, &artifacts.dir, &sysroot_dir);
    scanner::add_first_available_scanner(&mut c_config, &artifacts.dir);

    c_config
        .try_compile(&library_name(&grammar_name))
        .context("compiling generated parser.c")?;
    // Only our grammar has the generated source_file wrapper. Other
    // Tree-sitter languages in this crate may own that node themselves.
    let key = adze_common::generated_c_wrapper_key(&grammar_name);
    println!("cargo:rustc-env={key}=1");
    Ok(())
}

fn configure_c_compiler(
    c_config: &mut cc::Build,
    dir: &std::path::Path,
    sysroot_dir: &std::path::Path,
) {
    c_config.std("c11").include(dir).include(sysroot_dir);
    c_config.warnings(false);

    if cfg!(target_env = "msvc") {
        c_config.flag_if_supported("/EHsc");
    } else {
        c_config.flag_if_supported("-fno-exceptions");
    }

    c_config.file(dir.join("parser.c"));
}

fn library_name(grammar_name: &str) -> String {
    grammar_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_kept_unless_another_leaf_repeats_its_pattern() {
        let mut grammar = serde_json::json!({
            "word": "Expr_Name",
            "rules": {
                "Expr_Name": {"type": "PATTERN", "value": "[a-z]+"},
                "Expr_Let_1": {"type": "PATTERN", "value": "[a-z]*"}
            }
        });
        assert!(!release_repeated_word(&mut grammar));
        assert_eq!(grammar["word"], "Expr_Name");
        grammar["rules"]["Expr_Let_1"] = grammar["rules"]["Expr_Name"].clone();
        assert!(release_repeated_word(&mut grammar));
        assert_eq!(grammar["word"], Value::Null);
    }

    #[test]
    fn c_failure_names_the_missing_pure_rust_feature() {
        let root = tempfile::tempdir().unwrap();
        let options = BuildParserOptions {
            out_dir: root.path().display().to_string(),
            emit_artifacts: false,
            use_pure_rust: false,
        };
        let fail = |rust_failure: Option<&str>| {
            let build = super::super::CBuild {
                grammars: vec![serde_json::json!({
                    "name": "broken",
                    "rules": {"source_file": {"type": "SYMBOL", "name": "missing_rule"}}
                })],
                rust_failure: rust_failure.map(str::to_owned),
            };
            let error = compile_all(std::path::Path::new("src/lib.rs"), build, &options);
            format!("{:#}", error.unwrap_err())
        };
        let message = fail(None);
        assert!(
            message.contains(r#"pure-rust = ["adze/pure-rust"]"#),
            "{message}"
        );
        assert!(message.contains("missing_rule"), "{message}");
        // The feature would not help a grammar that the Rust pass rejected.
        let message = fail(Some("unsupported pattern"));
        assert!(!message.contains("[features]"), "{message}");
    }

    #[test]
    fn failed_generation_never_claims_an_unwritten_diagnostic_dump() {
        let root = tempfile::tempdir().unwrap();
        let options = BuildParserOptions {
            out_dir: root.path().display().to_string(),
            emit_artifacts: false,
            use_pure_rust: false,
        };
        let dump = artifacts::dump_path(&options);
        let grammar = serde_json::json!({
            "name": "broken",
            "rules": {"source_file": {"type":"SYMBOL","name":"missing_rule"}}
        });
        std::fs::create_dir(&dump).unwrap();
        let failed = compile_grammar(&grammar, &options).unwrap_err();
        let message = format!("{failed:#}");
        assert!(
            message.contains("Tree-sitter C generation failed"),
            "{message}"
        );
        assert!(message.contains("missing_rule"), "{message}");
        assert!(
            message.contains(&format!("could not write {}", dump.display())),
            "{message}"
        );
        assert!(!message.contains("grammar JSON at"), "{message}");

        std::fs::remove_dir(&dump).unwrap();
        let saved = compile_grammar(&grammar, &options).unwrap_err();
        assert!(format!("{saved:#}").contains(&format!("grammar JSON at {}", dump.display())));
        assert_eq!(std::fs::read_to_string(dump).unwrap(), grammar.to_string());
    }
}
