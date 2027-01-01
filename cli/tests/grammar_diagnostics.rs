//! Check source locations and refuse partial grammar results before writing output.
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use std::{fs, path::Path};

const GOOD: &str = r#"#[adze::grammar("choice")]
pub mod grammar {
    #[adze::language]
    pub struct Choice {
        #[adze::leaf(text = "yes")]
        pub yes: (),
    }
}
"#;

fn grammar_command(root: &Path, name: &str, source: &str) -> assert_cmd::Command {
    let mut cmd = cargo_bin_cmd!("adze");
    cmd.current_dir(root).arg(name).arg(source);
    match name {
        "doc" => {
            cmd.args(["-o", "report.md"]);
        }
        "build" => {
            cmd.args(["-o", "generated"]);
        }
        "parse" => {
            cmd.arg("input.txt");
        }
        _ => {}
    }
    cmd
}

#[test]
fn a_tree_sitter_grammar_points_to_the_import_guide() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("input.txt"), "yes").unwrap();
    fs::write(
        path.join("grammar.js"),
        "module.exports = grammar({ name: 'x' })",
    )
    .unwrap();
    fs::write(path.join("grammar.json"), "{}").unwrap();
    for source in ["grammar.js", "grammar.json"] {
        for name in ["check", "stats", "build", "doc", "parse"] {
            grammar_command(path, name, source)
                .assert()
                .code(1)
                .stderr(predicate::str::contains("is a Tree-sitter grammar"))
                .stderr(predicate::str::contains("build_parser_from_grammar_js"))
                .stderr(predicate::str::contains("import-a-tree-sitter-grammar.md"));
        }
    }
    // A project that imports a grammar has no Rust grammar to build.
    fs::create_dir(path.join("src")).unwrap();
    fs::write(path.join("src/main.rs"), "fn main() {}").unwrap();
    for target in [".", "src/main.rs"] {
        grammar_command(path, "build", target)
            .assert()
            .code(1)
            .stderr(predicate::str::contains(
                "No adze grammar definitions found",
            ))
            .stderr(predicate::str::contains("import-a-tree-sitter-grammar.md"));
    }
    // A mistyped path is not an imported grammar.
    grammar_command(path, "parse", "other/grammar.js")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("Could not read grammar file"));
}

#[test]
fn direct_syntax_errors_keep_the_cause_and_one_based_location() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("grammar.rs"), "// α\r\n\r\npub enum { A }\r\n").unwrap();
    fs::write(path.join("input.txt"), "yes").unwrap();
    for name in ["check", "stats", "build", "doc", "parse"] {
        grammar_command(path, name, "grammar.rs")
            .assert()
            .failure()
            .stderr(predicate::str::contains("grammar.rs:3:10"))
            .stderr(predicate::str::contains("expected identifier"))
            .stderr(predicate::str::contains("panicked").not());
    }
    for source in [
        "pub struct",
        "\u{feff}pub struct\n",
        "\u{feff}pub struct\r\n",
    ] {
        fs::write(path.join("grammar.rs"), source).unwrap();
        for name in ["check", "stats", "build", "doc", "parse"] {
            grammar_command(path, name, "grammar.rs")
                .assert()
                .code(1)
                .stderr(predicate::str::contains("grammar.rs:1:11:"))
                .stderr(predicate::str::contains("expected identifier"));
        }
    }
    assert!(!path.join("generated").exists());
    assert!(!path.join("report.md").exists());
}

#[test]
fn malformed_import_names_the_broken_file_and_its_declaration() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("lib.rs"), "// entry\nmod rules;\n").unwrap();
    fs::write(path.join("rules.rs"), "\n\npub enum { Bad }").unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs")
            .assert()
            .failure()
            .stderr(predicate::str::contains("rules.rs:3:10"))
            .stderr(predicate::str::contains("expected identifier"))
            .stderr(predicate::str::contains("lib.rs:2:1"))
            .stderr(predicate::str::contains("No adze grammar definitions").not());
    }
    assert!(!path.join("generated").exists());
    assert!(!path.join("report.md").exists());
    fs::write(path.join("rules.rs"), GOOD).unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs").assert().success();
    }
    assert!(
        path.join("generated/grammar_choice/parser_choice.rs")
            .is_file()
    );
    assert!(path.join("report.md").is_file());
}

#[test]
fn missing_import_lists_both_standard_paths_but_only_the_explicit_path() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::create_dir(path.join("src")).unwrap();
    let lib = path.join("src/lib.rs");
    fs::write(&lib, "// entry\nmod rules;\n").unwrap();
    for name in ["check", "stats", "build", "doc"] {
        let result = grammar_command(path, name, "src/lib.rs").assert().failure();
        let error = String::from_utf8_lossy(&result.get_output().stderr).replace('\\', "/");
        assert!(
            error.contains("src/rules.rs") && error.contains("src/rules/mod.rs"),
            "{error}"
        );
        assert!(error.contains("src/lib.rs:2:1"), "{error}");
    }
    fs::write(&lib, "#[path = \"custom/mod.rs\"]\nmod rules;\n").unwrap();
    for name in ["check", "stats", "build", "doc"] {
        let result = grammar_command(path, name, "src/lib.rs").assert().failure();
        let error = String::from_utf8_lossy(&result.get_output().stderr).replace('\\', "/");
        assert!(error.contains("src/custom/mod.rs"), "{error}");
        assert!(
            !error.contains("custom.rs") && !error.contains("rules.rs"),
            "{error}"
        );
    }
}

#[test]
fn a_valid_grammar_does_not_hide_a_missing_or_broken_sibling() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("lib.rs"), "mod grammar;\nmod other;\n").unwrap();
    fs::write(path.join("grammar.rs"), GOOD).unwrap();
    let output = path.join("generated/grammar_choice/parser_choice.rs");
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    fs::write(&output, "previous parser").unwrap();
    fs::write(path.join("report.md"), "previous docs").unwrap();

    for invalid in [None, Some("pub enum { Bad }")] {
        if let Some(source) = invalid {
            fs::write(path.join("other.rs"), source).unwrap();
        }
        for name in ["check", "stats", "build", "doc"] {
            grammar_command(path, name, "lib.rs")
                .assert()
                .failure()
                .stderr(predicate::str::contains("other"))
                .stderr(predicate::str::contains("lib.rs:2:1"))
                .stdout(predicate::str::contains("syntax is valid").not())
                .stdout(predicate::str::contains("States:").not());
            assert_eq!(fs::read_to_string(&output).unwrap(), "previous parser");
            assert_eq!(
                fs::read_to_string(path.join("report.md")).unwrap(),
                "previous docs"
            );
        }
    }
    // The user can select just the grammar file, independent of the sibling.
    grammar_command(path, "check", "grammar.rs")
        .assert()
        .success();
}

#[test]
fn build_checks_all_discovered_roots_before_replacing_a_parser() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("a_grammar.rs"), GOOD).unwrap();
    fs::write(path.join("z_grammar.rs"), "pub enum { Bad }").unwrap();
    grammar_command(path, "build", ".")
        .assert()
        .failure()
        .stderr(predicate::str::contains("z_grammar.rs:1:10"));
    assert!(!path.join("generated").exists());
}

#[test]
fn conditional_imports_do_not_silently_invalidate_a_standalone_grammar() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(
        path.join("lib.rs"),
        format!("{GOOD}\n#[cfg(test)] mod test_helper;"),
    )
    .unwrap();
    for name in ["check", "stats", "build"] {
        grammar_command(path, name, "lib.rs")
            .assert()
            .success()
            .stderr(predicate::str::contains("test_helper"))
            .stderr(predicate::str::contains("conditional"));
    }
    // The documentation writer needs the complete input set to protect aliases.
    grammar_command(path, "doc", "lib.rs").assert().failure();
    assert!(!path.join("report.md").exists());
}

#[test]
fn nested_conditional_does_not_mask_a_required_module() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let source = format!("#[cfg(test)] mod helpers {{ mod absent; }}\n{GOOD}");
    fs::write(path.join("lib.rs"), &source).unwrap();
    grammar_command(path, "check", "lib.rs")
        .assert()
        .success()
        .stderr(predicate::str::contains("absent"));
    fs::write(path.join("lib.rs"), format!("{source}\nmod required;")).unwrap();
    grammar_command(path, "check", "lib.rs")
        .assert()
        .failure()
        .stderr(predicate::str::contains("module 'required'"))
        .stdout(predicate::str::contains("syntax is valid").not());

    // A present but malformed module has a concrete parse error, even if
    // conditionally included. It must never be treated like a missing file.
    fs::write(
        path.join("lib.rs"),
        format!("#[cfg(test)] mod malformed;\n{GOOD}"),
    )
    .unwrap();
    fs::write(path.join("malformed.rs"), "pub enum { Bad }").unwrap();
    grammar_command(path, "check", "lib.rs")
        .assert()
        .failure()
        .stderr(predicate::str::contains("malformed.rs:1:10"))
        .stderr(predicate::str::contains("expected identifier"));
}

#[test]
fn literal_module_paths_and_unicode_use_the_edited_source_location() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(
        path.join("lib.rs"),
        "#[path = \"rules π.rs\"]\nmod grammar;",
    )
    .unwrap();
    fs::write(path.join("rules π.rs"), "/* π */ pub enum { A }").unwrap();
    for name in ["check", "stats", "doc", "build"] {
        grammar_command(path, name, "lib.rs")
            .assert()
            .failure()
            .stderr(predicate::str::contains("rules π.rs:1:18"))
            .stderr(predicate::str::contains("expected identifier"));
    }
    fs::write(path.join("rules π.rs"), GOOD).unwrap();
    grammar_command(path, "check", "lib.rs").assert().success();
}

#[test]
fn parse_explains_how_to_select_a_starter_grammar() {
    let temp = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("adze")
        .current_dir(temp.path())
        .args(["init", "calc"])
        .assert()
        .success();
    let project = temp.path().join("calc");
    let path = project.as_path();
    fs::write(path.join("input.txt"), "1 + 2").unwrap();
    grammar_command(path, "check", "src/lib.rs")
        .assert()
        .success();
    grammar_command(path, "parse", "src/lib.rs")
        .assert()
        .failure()
        .stderr(predicate::str::contains("No top-level adze grammar module"))
        .stderr(predicate::str::contains("src/grammar.rs"))
        .stderr(predicate::str::contains("#[adze::grammar"));
}

#[test]
fn nested_path_loads_the_actual_source_even_if_there_is_a_shadow_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::create_dir(path.join("rules")).unwrap();
    fs::write(path.join("lib.rs"), "mod rules;\n").unwrap();
    fs::write(path.join("rules.rs"), "#[path = \"custom.rs\"]\nmod child;").unwrap();
    let real = path.join("custom.rs");
    let shadow = path.join("rules/custom.rs");
    fs::write(&real, GOOD).unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs").assert().success();
    }

    // The path attribute in rules.rs starts at its containing directory.
    fs::write(&shadow, GOOD).unwrap();
    let alias = path.join("alias.md");
    fs::hard_link(&real, &alias).unwrap();
    for output in ["custom.rs", "alias.md"] {
        cargo_bin_cmd!("adze")
            .current_dir(path)
            .args(["doc", "lib.rs", "-o", output])
            .assert()
            .failure()
            .stderr(predicate::str::contains("grammar source file"));
        assert_eq!(fs::read_to_string(&real).unwrap(), GOOD);
        assert_eq!(fs::read_to_string(&alias).unwrap(), GOOD);
    }

    fs::write(&real, "pub enum { Broken }").unwrap();
    let parser = path.join("generated/grammar_choice/parser_choice.rs");
    fs::write(&parser, "prior parser").unwrap();
    let report = path.join("report.md");
    fs::write(&report, "prior docs").unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs")
            .assert()
            .failure()
            .stderr(predicate::str::contains("custom.rs:1:10"))
            .stderr(predicate::str::contains("rules.rs:2:1"));
        assert_eq!(fs::read_to_string(&parser).unwrap(), "prior parser");
        assert_eq!(fs::read_to_string(&report).unwrap(), "prior docs");
    }
}

#[test]
fn explicit_parent_inline_and_raw_names_resolve_like_rust() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::create_dir(path.join("folder")).unwrap();
    fs::write(path.join("lib.rs"), "#[path=\"renamed.rs\"] mod rules;").unwrap();
    fs::write(path.join("renamed.rs"), "mod r#type;").unwrap();
    fs::write(
        path.join("type.rs"),
        "#[path=\"folder\"] mod inline { mod child; }",
    )
    .unwrap();
    fs::write(path.join("folder/child.rs"), GOOD).unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs").assert().success();
    }
    assert!(
        path.join("generated/grammar_choice/parser_choice.rs")
            .is_file()
    );
    assert!(
        fs::read_to_string(path.join("report.md"))
            .unwrap()
            .contains("choice")
    );
}

#[test]
fn ambiguity_and_circular_imports_are_errors_but_siblings_may_share_a_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::create_dir(path.join("rules")).unwrap();
    fs::write(path.join("lib.rs"), format!("mod rules;\n{GOOD}")).unwrap();
    fs::write(path.join("rules/mod.rs"), "").unwrap();
    fs::write(path.join("rules.rs"), "").unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs")
            .assert()
            .failure()
            .stderr(predicate::str::contains("both"))
            .stderr(predicate::str::contains("rules.rs"))
            .stderr(predicate::str::contains("mod.rs"));
    }
    fs::remove_file(path.join("rules.rs")).unwrap();
    fs::write(path.join("rules/mod.rs"), "#[path=\"mod.rs\"]\nmod child;").unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs")
            .assert()
            .code(1)
            .stderr(predicate::str::contains("circular module"))
            .stderr(predicate::str::contains("mod.rs:2:1"));
    }
    assert!(!path.join("generated").exists());
    assert!(!path.join("report.md").exists());
    fs::write(path.join("rules/mod.rs"), "").unwrap();
    fs::write(
        path.join("lib.rs"),
        format!("mod rules;\n#[path=\"rules/mod.rs\"] mod again;\n{GOOD}"),
    )
    .unwrap();
    grammar_command(path, "check", "lib.rs").assert().success();
}

#[test]
fn repeated_file_in_a_different_module_directory_can_terminate() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::create_dir_all(path.join("nested/nested")).unwrap();
    fs::write(path.join("lib.rs"), format!("mod first;\n{GOOD}")).unwrap();
    fs::write(
        path.join("first.rs"),
        r#"#[path="nested/next.rs"] mod next;"#,
    )
    .unwrap();
    fs::hard_link(path.join("first.rs"), path.join("nested/next.rs")).unwrap();
    fs::write(path.join("nested/nested/next.rs"), "").unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs").assert().success();
    }

    // Reaching the same file from the same directory via a lexical alias
    // must still stop at the circular import.
    fs::write(
        path.join("first.rs"),
        r#"#[path="nested/../first.rs"] mod next;"#,
    )
    .unwrap();
    grammar_command(path, "check", "lib.rs")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("circular module"));
}

#[test]
fn enclosing_conditions_and_conditional_paths_have_explicit_boundaries() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let root = path.join("lib.rs");
    for condition in [
        "#![cfg(test)]\nmod absent;",
        "#[cfg(test)] fn helper() { #[path=\"absent.rs\"] mod absent; }",
        "struct A; impl A { #[cfg(test)] fn helper() { #[path=\"absent.rs\"] mod absent; } }",
        "trait B { #[cfg(test)] fn helper() { #[path=\"absent.rs\"] mod absent; } }",
    ] {
        fs::write(&root, format!("{condition}\n{GOOD}")).unwrap();
        grammar_command(path, "check", "lib.rs")
            .assert()
            .success()
            .stderr(predicate::str::contains("conditional"));
        grammar_command(path, "doc", "lib.rs").assert().failure();
    }
    fs::write(&root, format!("#[cfg(all())] mod required;\n{GOOD}")).unwrap();
    grammar_command(path, "check", "lib.rs").assert().failure();

    fs::write(path.join("custom.rs"), GOOD).unwrap();
    fs::write(&root, "#[cfg_attr(all(), path=\"custom.rs\")] mod rules;").unwrap();
    grammar_command(path, "check", "lib.rs").assert().success();
    fs::write(path.join("rules.rs"), GOOD).unwrap();
    fs::write(path.join("custom.rs"), "pub enum { Bad }").unwrap();
    grammar_command(path, "check", "lib.rs")
        .assert()
        .failure()
        .stderr(predicate::str::contains("custom.rs:1:10"));
    fs::write(&root, "#[cfg_attr(any(), path=\"custom.rs\")] mod rules;").unwrap();
    grammar_command(path, "check", "lib.rs").assert().success();
    fs::write(
        &root,
        "#[cfg_attr(feature=\"special\", path=\"custom.rs\")] mod rules;",
    )
    .unwrap();
    for name in ["check", "stats", "build", "doc"] {
        grammar_command(path, name, "lib.rs")
            .assert()
            .failure()
            .stderr(predicate::str::contains("cfg_attr"))
            .stderr(predicate::str::contains("Cargo"));
    }
    assert!(!path.join("generated").exists());
    assert!(!path.join("report.md").exists());
}

#[test]
fn declaration_locations_skip_attributes_and_truncated_files_point_to_the_end() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(
        path.join("lib.rs"),
        "/// description\n/// more\n#[allow(dead_code)]\n#[path=\"custom.rs\"]\npub mod rules;",
    )
    .unwrap();
    fs::write(
        path.join("custom.rs"),
        "// incomplete\r\n\r\npub struct\r\n",
    )
    .unwrap();
    grammar_command(path, "check", "lib.rs")
        .assert()
        .failure()
        .stderr(predicate::str::contains("lib.rs:5:5"))
        .stderr(predicate::str::contains("custom.rs:3:11"))
        .stderr(predicate::str::contains("expected identifier"));
}

#[test]
fn build_must_not_replace_a_module_or_an_alias_of_it() {
    for linked in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        let parser = path.join("out/grammar_choice/parser_choice.rs");
        fs::create_dir_all(parser.parent().unwrap()).unwrap();
        let input = if linked {
            path.join("helper.rs")
        } else {
            parser.clone()
        };
        fs::write(&input, "pub const MESSAGE: &str = \"kept\";").unwrap();
        if linked {
            fs::hard_link(&input, &parser).unwrap();
        }
        let relative = if linked {
            "helper.rs"
        } else {
            "out/grammar_choice/parser_choice.rs"
        };
        fs::write(
            path.join("lib.rs"),
            format!("#[path=\"{relative}\"] mod helper;\n{GOOD}"),
        )
        .unwrap();
        cargo_bin_cmd!("adze")
            .current_dir(path)
            .args(["build", "lib.rs", "-o", "out"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("grammar source file"));
        assert_eq!(
            fs::read_to_string(&input).unwrap(),
            "pub const MESSAGE: &str = \"kept\";"
        );
        assert_eq!(fs::read(&parser).unwrap(), fs::read(&input).unwrap());
    }
}

#[test]
fn an_invalid_token_in_a_later_root_keeps_the_previous_parser() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("a_grammar.rs"), GOOD).unwrap();
    let broken = GOOD
        .replace("choice", "later")
        .replace("text = \"yes\"", "pattern = \"[0-9a-f]+$\"");
    fs::write(path.join("z_grammar.rs"), broken).unwrap();
    let previous = path.join("generated/grammar_choice/parser_choice.rs");
    fs::create_dir_all(previous.parent().unwrap()).unwrap();
    fs::write(&previous, "previous parser").unwrap();
    grammar_command(path, "build", ".")
        .assert()
        .failure()
        .stderr(predicate::str::contains("[0-9a-f]"));
    assert_eq!(fs::read_to_string(&previous).unwrap(), "previous parser");
    assert!(!path.join("generated/grammar_later").exists());
}

#[test]
fn duplicate_output_names_require_a_decision_before_replacing_a_parser() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("a_grammar.rs"), GOOD).unwrap();
    fs::write(path.join("z_grammar.rs"), GOOD.replace("yes", "no")).unwrap();
    grammar_command(path, "build", ".")
        .assert()
        .failure()
        .stderr(predicate::str::contains("parser_choice.rs"))
        .stderr(predicate::str::contains("unique name"));
    assert!(!path.join("generated").exists());
}

#[test]
fn raw_attribute_names_protect_the_real_file_instead_of_a_shadow() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let real = path.join("custom.rs");
    fs::write(path.join("rules.rs"), "").unwrap();
    for attribute in [
        r#"#[r#path = "custom.rs"]"#,
        r#"#[r#cfg_attr(all(), path = "custom.rs")]"#,
        r#"#[cfg_attr(not(any()), r#path = "custom.rs")]"#,
        r#"#[cfg_attr(true, path = "custom.rs")]"#,
    ] {
        fs::write(
            path.join("lib.rs"),
            format!("{attribute}\nmod rules;\n{GOOD}"),
        )
        .unwrap();
        fs::write(&real, "pub fn helper() {}").unwrap();
        grammar_command(path, "check", "lib.rs").assert().success();
        cargo_bin_cmd!("adze")
            .current_dir(path)
            .args(["doc", "lib.rs", "-o", "custom.rs"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("grammar source file"));
        assert_eq!(fs::read_to_string(&real).unwrap(), "pub fn helper() {}");
        fs::write(&real, "pub enum { Invalid }").unwrap();
        for name in ["check", "stats", "build", "doc"] {
            grammar_command(path, name, "lib.rs")
                .assert()
                .failure()
                .stderr(predicate::str::contains("custom.rs:1:10"));
        }
        assert!(!path.join("generated").exists());
        assert!(!path.join("report.md").exists());
    }
}

#[test]
fn conditional_blocks_warn_only_for_their_own_missing_imports() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    for source in [
        r#"fn f() { #[cfg(test)] { #[path="absent.rs"] mod helper; } }"#,
        r#"fn f() { #[cfg(test)] let _ = { #[path="absent.rs"] mod helper; }; }"#,
        r#"struct S; impl S { #[cfg(test)] const C: () = { #[path="absent.rs"] mod helper; }; }"#,
        r#"#[cfg(test)] type X = [u8; { #[path="absent.rs"] mod helper; 1 }];"#,
        r#"#[cfg(test)] struct Example([u8; { #[path="absent.rs"] mod helper; 1 }]);"#,
        r#"#[cfg(test)] type F = unsafe extern "C" fn(...) -> [u8; { #[path="absent.rs"] mod helper; 1 }];"#,
        "#[r#cfg(test)] mod absent;",
        "#[cfg_attr(all(), cfg(test))] mod absent;",
    ] {
        let root = path.join("lib.rs");
        fs::write(&root, format!("{source}\n{GOOD}")).unwrap();
        grammar_command(path, "check", "lib.rs")
            .assert()
            .success()
            .stderr(predicate::str::contains("conditional"));
        fs::write(&root, format!("{source}\n{GOOD}\nmod required;")).unwrap();
        grammar_command(path, "check", "lib.rs")
            .assert()
            .failure()
            .stderr(predicate::str::contains("required.rs"));
    }
    for source in [
        "#[cfg(not(any()))] mod required;",
        "#[cfg(true)] mod required;",
        "#[cfg(all(),)] mod required;",
        "#[cfg(true,)] mod required;",
        r#"#[cfg(any(feature = "x", all()))] mod required;"#,
        r#"unsafe extern "C" fn f(#[cfg(any())] ...) { #[path="required.rs"] mod helper; }"#,
        r#"type F = unsafe extern "C" fn(#[cfg(any())] ...) -> [u8; { #[path="required.rs"] mod helper; 1 }];"#,
        r#"fn f(#[cfg(test)] x: u8) { #[path="required.rs"] mod helper; }"#,
        r#"fn f() { #[cfg(test)] let x = 0; #[path="required.rs"] mod helper; }"#,
    ] {
        fs::write(path.join("lib.rs"), format!("{source}\n{GOOD}")).unwrap();
        grammar_command(path, "check", "lib.rs")
            .assert()
            .failure()
            .stderr(predicate::str::contains("required.rs"));
    }
}

#[test]
fn different_spellings_of_the_same_destination_cannot_overwrite_each_other() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(path.join("a_grammar.rs"), GOOD).unwrap();
    fs::write(path.join("z_grammar.rs"), GOOD.replace("choice", "Choice")).unwrap();
    let dir = path.join("generated/grammar_choice");
    fs::create_dir_all(&dir).unwrap();
    let parser = dir.join("parser_choice.rs");
    fs::write(&parser, "previous parser").unwrap();
    #[cfg(unix)]
    if !path.join("generated/grammar_Choice").exists() {
        std::os::unix::fs::symlink(&dir, path.join("generated/grammar_Choice")).unwrap();
    }
    grammar_command(path, "build", ".")
        .assert()
        .failure()
        .stderr(predicate::str::contains("unique name"));
    assert_eq!(fs::read_to_string(parser).unwrap(), "previous parser");
}

#[test]
fn module_identifiers_are_normalized_but_explicit_paths_remain_literal() {
    for (declaration, target, alternate) in [
        ("mod \u{212a};", "K.rs", "\u{212a}.rs"),
        (
            "mod cafe\u{301} { mod child; }",
            "café/child.rs",
            "cafe\u{301}/child.rs",
        ),
        (
            "#[path=\"cafe\u{301}.rs\"] mod rules;",
            "cafe\u{301}.rs",
            "café.rs",
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let real = root.join(target);
        let alternate = root.join(alternate);
        fs::create_dir_all(real.parent().unwrap()).unwrap();
        fs::create_dir_all(alternate.parent().unwrap()).unwrap();
        fs::write(root.join("lib.rs"), format!("{declaration}\n{GOOD}")).unwrap();
        fs::write(&real, "pub fn helper() {}").unwrap();
        // Some filesystems resolve both Unicode spellings to the same file.
        if !alternate.exists() {
            fs::write(alternate, "").unwrap();
        }
        grammar_command(root, "check", "lib.rs").assert().success();
        cargo_bin_cmd!("adze")
            .current_dir(root)
            .args(["doc", "lib.rs", "-o", target])
            .assert()
            .failure()
            .stderr(predicate::str::contains("grammar source file"));
        assert_eq!(fs::read_to_string(&real).unwrap(), "pub fn helper() {}");
        fs::write(real, "pub enum { Invalid }").unwrap();
        for name in ["check", "stats", "build", "doc"] {
            grammar_command(root, name, "lib.rs")
                .assert()
                .failure()
                .stderr(predicate::str::contains("expected identifier"));
        }
    }
}

#[test]
fn first_build_refuses_output_aliases_before_creating_any_parser() {
    for names in [["choice", "Choice"], ["Choice", "choice"]] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        for (index, name) in names.iter().enumerate() {
            fs::write(
                path.join(format!("grammar{index}.rs")),
                GOOD.replace("choice", name),
            )
            .unwrap();
        }
        fs::create_dir(path.join("generated")).unwrap();
        // On a case-sensitive filesystem this link only starts resolving
        // once the first grammar creates its directory. On Windows the
        // directories already collide without any link.
        #[cfg(unix)]
        std::os::unix::fs::symlink("grammar_choice", path.join("generated/grammar_Choice"))
            .unwrap();
        grammar_command(path, "build", ".")
            .assert()
            .failure()
            .stderr(
                predicate::str::contains("Cannot resolve parser directory")
                    .or(predicate::str::contains("unique name")),
            );
        assert!(
            !path
                .join("generated/grammar_choice/parser_choice.rs")
                .exists()
        );
        #[cfg(unix)]
        assert!(path.join("generated/grammar_Choice").is_symlink());
    }
}

#[test]
fn inline_module_inside_a_block_starts_at_the_containing_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    for dir in ["inline", "rules/inline"] {
        fs::create_dir_all(path.join(dir)).unwrap();
    }
    fs::write(path.join("lib.rs"), format!("mod rules;\n{GOOD}")).unwrap();
    fs::write(path.join("rules/inline/real.rs"), "").unwrap();
    fs::write(path.join("rules/sibling.rs"), "").unwrap();
    let real = path.join("inline/real.rs");
    for declaration in [
        r#"fn f() { mod inline { #[path="real.rs"] mod child; } }"#,
        r#"const C: () = { mod inline { #[path="real.rs"] mod child; } };"#,
        r#"fn f() { #[path="inline"] mod inline { mod real; } }"#,
    ] {
        fs::write(
            path.join("rules.rs"),
            format!("{declaration}\nmod sibling;"),
        )
        .unwrap();
        fs::write(&real, "pub fn keep() {}").unwrap();
        grammar_command(path, "check", "lib.rs").assert().success();
        cargo_bin_cmd!("adze")
            .current_dir(path)
            .args(["doc", "lib.rs", "-o", "inline/real.rs"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("grammar source file"));
        assert_eq!(fs::read_to_string(&real).unwrap(), "pub fn keep() {}");
        fs::write(&real, "pub enum { Bad }").unwrap();
        for name in ["check", "stats", "build", "doc"] {
            grammar_command(path, name, "lib.rs")
                .assert()
                .failure()
                .stderr(predicate::str::contains("real.rs:1:10"));
        }
    }
}

#[test]
fn a_file_module_in_a_block_needs_an_explicit_path() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    fs::write(
        path.join("lib.rs"),
        format!("fn f() {{ mod helper; }}\n{GOOD}"),
    )
    .unwrap();
    fs::write(path.join("helper.rs"), "").unwrap();
    grammar_command(path, "check", "lib.rs")
        .assert()
        .failure()
        .stderr(predicate::str::contains("#[path"))
        .stderr(predicate::str::contains("Could not find module file").not())
        .stderr(predicate::str::contains("lib.rs:1:10"));
}

#[test]
fn unmatched_brackets_and_quotes_are_named_at_their_position() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    for (from, to, position, reason) in [
        // The struct never closes, so the module keeps its last brace.
        ("yes: (),\n    }", "yes: (),", "2:17", "`{` has no matching"),
        ("\"yes\")]", "\"yes\"]", "5:34", "`]` does not match"),
        (
            "yes: (),\n    }",
            "yes: (),\n    }}",
            "8:1",
            "`}` does not match",
        ),
        ("\"yes\"", "\"yes", "5:29", "quote starts a literal"),
    ] {
        fs::write(path.join("grammar.rs"), GOOD.replace(from, to)).unwrap();
        for name in ["check", "build"] {
            grammar_command(path, name, "grammar.rs")
                .assert()
                .failure()
                .stderr(predicate::str::contains(format!("grammar.rs:{position}:")))
                .stderr(predicate::str::contains(reason));
        }
    }
}

#[test]
fn a_misspelled_attribute_and_an_ignored_setting_are_located() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    for (from, to, reasons) in [
        (
            "adze::leaf",
            "adze::leef",
            ["grammar.rs:5:9:", "Did you mean `#[adze::leaf]`?"],
        ),
        (
            "pub yes: (),",
            "pub yes: (),\n#[adze::delimited(\",\")]\npub more: Vec<Choice>,",
            ["grammar.rs:7:19:", "field `more`"],
        ),
        (
            "\"choice\"",
            "\"my choice\"",
            ["grammar.rs:1:17:", "cannot be used in a function name"],
        ),
        (
            "#[adze::language]",
            "",
            ["grammar.rs:2:9:", "#[adze::language]"],
        ),
    ] {
        fs::write(path.join("grammar.rs"), GOOD.replacen(from, to, 1)).unwrap();
        for name in ["check", "build", "stats"] {
            let mut command = grammar_command(path, name, "grammar.rs").assert().failure();
            for reason in reasons {
                command = command.stderr(predicate::str::contains(reason));
            }
        }
    }
    assert!(!path.join("generated").exists());
}
