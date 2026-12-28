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
    let file = crate::load_grammar_file(root_file, |_, _| {})?;
    crate::grammar_values(&file.output().items, Some(root_file))
        .map_err(|e| e.source)?
        .into_iter()
        .map(|(module, mut grammar)| {
            if let Some((_, items)) = &module.content {
                for item in items {
                    if let syn::Item::Enum(decl) = item {
                        alias_inline_patterns(decl, &mut grammar)?;
                    }
                }
            }
            share_equal_tokens(&mut grammar);
            Ok(grammar)
        })
        .collect()
}

/// Give fields with equal matchers the matcher itself, under the name of the
/// rule that held it.
///
/// Tree-sitter otherwise has to reduce that rule before it reads the token
/// that tells two variants apart, and reports a conflict. The alias keeps the
/// kind of every node, which typed extraction reads.
fn share_equal_tokens(grammar: &mut Value) {
    use std::collections::{HashMap, HashSet};
    let names = |value: Option<&Value>| -> HashSet<String> {
        let mut found = HashSet::new();
        if let Some(value) = value {
            collect_strings(value, &mut found);
        }
        found
    };
    // Extras, conflicts and the keyword token refer to rules by name. Extras
    // are matched between tokens, so their rules keep their own form.
    let extras = names(grammar.get("extras"));
    let word = grammar
        .get("word")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut fixed = extras.clone();
    for key in [
        "conflicts",
        "externals",
        "inline",
        "supertypes",
        "precedences",
    ] {
        fixed.extend(names(grammar.get(key)));
    }
    let wrappers: Vec<String> = grammar
        .get("wrapper_token_relations")
        .and_then(Value::as_object)
        .map(|relations| relations.keys().cloned().collect())
        .unwrap_or_default();
    let Some(rules) = grammar.get_mut("rules").and_then(Value::as_object_mut) else {
        return;
    };
    // The first rule is the start rule.
    fixed.extend(rules.keys().next().cloned());
    for extra in &extras {
        fixed.extend(names(rules.get(extra)));
    }
    // A variant with a precedence holds short texts directly, so count the
    // uses of a matcher and not only the rules that hold one.
    let mut uses = HashMap::new();
    rules
        .values()
        .for_each(|rule| count_matchers(rule, &mut uses));
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for name in wrappers {
        if let Some(matcher) = rules.get(&name).filter(|_| !fixed.contains(&name)) {
            groups.entry(matcher.to_string()).or_default().push(name);
        }
    }
    let mut matchers = HashMap::new();
    for (_, group) in groups
        .into_iter()
        .filter(|(matcher, _)| uses.get(matcher).is_some_and(|count| *count > 1))
    {
        let keyword = word.as_ref().filter(|word| group.contains(word));
        for name in group.iter().filter(|name| Some(*name) != keyword) {
            let content = match keyword {
                Some(word) => Some(serde_json::json!({"type": "SYMBOL", "name": word})),
                None => rules.get(name).cloned(),
            };
            let Some(content) = content else { continue };
            // A hidden rule leaves only its token in the tree, so an alias
            // would add a node. The keyword rule is visible and needs one.
            let matcher = if name.starts_with('_') && keyword.is_none() {
                content
            } else {
                serde_json::json!({
                    "type": "ALIAS", "named": true, "value": name, "content": content,
                })
            };
            matchers.insert(name.clone(), matcher);
        }
    }
    rules.retain(|name, _| !matchers.contains_key(name));
    for rule in rules.values_mut() {
        replace_symbols(rule, &matchers);
    }
}

fn count_matchers(rule: &Value, uses: &mut std::collections::HashMap<String, usize>) {
    if rule
        .get("type")
        .is_some_and(|kind| kind == "STRING" || kind == "PATTERN")
    {
        *uses.entry(rule.to_string()).or_default() += 1;
        return;
    }
    match rule {
        Value::Array(items) => items.iter().for_each(|item| count_matchers(item, uses)),
        Value::Object(items) => items.values().for_each(|item| count_matchers(item, uses)),
        _ => {}
    }
}

fn collect_strings(value: &Value, found: &mut std::collections::HashSet<String>) {
    match value {
        Value::String(text) => {
            found.insert(text.clone());
        }
        Value::Array(items) => items.iter().for_each(|item| collect_strings(item, found)),
        Value::Object(items) => items.values().for_each(|item| collect_strings(item, found)),
        _ => {}
    }
}

fn replace_symbols(rule: &mut Value, aliases: &std::collections::HashMap<String, Value>) {
    let alias = rule
        .get("name")
        .filter(|_| rule.get("type").is_some_and(|kind| kind == "SYMBOL"))
        .and_then(Value::as_str)
        .and_then(|name| aliases.get(name));
    if let Some(alias) = alias {
        *rule = alias.clone();
        return;
    }
    match rule {
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| replace_symbols(item, aliases)),
        Value::Object(items) => items
            .values_mut()
            .for_each(|item| replace_symbols(item, aliases)),
        _ => {}
    }
}

fn alias_inline_patterns(decl: &syn::ItemEnum, grammar: &mut Value) -> crate::ToolResult<()> {
    let name = decl.ident.to_string();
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
        let leaf = if arm.get("type").is_some_and(|kind| kind == "FIELD") {
            let Some(content) = arm.get_mut("content") else {
                continue;
            };
            content
        } else {
            arm
        };
        if leaf.get("type").is_some_and(|kind| kind == "PATTERN") {
            let pattern = leaf.take();
            *leaf = serde_json::json!({
                "type": "ALIAS", "named": true,
                "value": format!("{name}_{}", variant.ident), "content": pattern,
            });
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

    fn shared(extra: Value) -> Value {
        let symbol = |name: &str| serde_json::json!({"type": "SYMBOL", "name": name});
        let digits = serde_json::json!({"type": "PATTERN", "value": "[0-9]+"});
        let mut grammar = serde_json::json!({
            "name": "shared",
            "rules": {
                "source_file": {"type": "CHOICE", "members": [
                    {"type": "SEQ", "members": [symbol("A"), {"type": "STRING", "value": "+"}]},
                    {"type": "SEQ", "members": [symbol("B"), {"type": "STRING", "value": "-"}]},
                    symbol("Single"),
                ]},
                "A": digits, "B": digits, "Gap": digits,
                "Single": {"type": "STRING", "value": "!"},
            },
            "wrapper_token_relations": {"A": "d", "B": "d", "Gap": "d", "Single": "!"},
        });
        for (key, value) in extra.as_object().unwrap() {
            grammar[key] = value.clone();
        }
        share_equal_tokens(&mut grammar);
        grammar
    }

    #[test]
    fn equal_tokens_become_aliases_of_one_matcher() {
        let grammar = shared(serde_json::json!({"extras": [{"type": "SYMBOL", "name": "Gap"}]}));
        let rules = grammar["rules"].as_object().unwrap();
        // The extra and the only use of `!` keep their rules.
        assert_eq!(
            rules.keys().collect::<Vec<_>>(),
            ["source_file", "Gap", "Single"]
        );
        for (member, name) in [(0, "A"), (1, "B")] {
            let alias = &rules["source_file"]["members"][member]["members"][0];
            assert_eq!(alias["type"], "ALIAS");
            assert_eq!(alias["named"], true);
            assert_eq!(alias["value"], name);
            assert_eq!(alias["content"]["value"], "[0-9]+");
        }
    }

    #[test]
    fn equal_tokens_become_aliases_of_the_keyword_token() {
        let grammar = shared(serde_json::json!({"word": "B"}));
        let rules = grammar["rules"].as_object().unwrap();
        assert!(rules.contains_key("B") && !rules.contains_key("A"));
        let content = |member: usize| &rules["source_file"]["members"][member]["members"][0];
        assert_eq!(content(0)["content"]["name"], "B");
        assert_eq!(
            *content(1),
            serde_json::json!({"type": "SYMBOL", "name": "B"})
        );
    }

    #[test]
    fn a_start_rule_and_a_hidden_rule_add_no_alias() {
        let ok = serde_json::json!({"type": "STRING", "value": "ok"});
        let symbol = |name: &str| serde_json::json!({"type": "SYMBOL", "name": name});
        // Both rules hold the same text, and nothing uses the second one.
        let mut start = serde_json::json!({
            "rules": {"source_file": ok, "Other": ok},
            "wrapper_token_relations": {"source_file": "ok", "Other": "ok"},
        });
        share_equal_tokens(&mut start);
        assert_eq!(start["rules"]["source_file"], ok);

        let mut hidden = serde_json::json!({
            "rules": {
                "source_file": {"type": "SEQ", "members": [symbol("_Pair_a"), symbol("_Pair_b")]},
                "_Pair_a": ok, "_Pair_b": ok,
            },
            "wrapper_token_relations": {"_Pair_a": "ok", "_Pair_b": "ok"},
        });
        share_equal_tokens(&mut hidden);
        assert_eq!(
            hidden["rules"],
            serde_json::json!({"source_file": {"type": "SEQ", "members": [ok, ok]}})
        );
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
