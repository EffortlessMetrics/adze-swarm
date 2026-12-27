//! End-to-end checks for grammar Markdown and source preservation.

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;

#[test]
fn test_doc_rejects_invalid_syntax_and_preserves_existing_output() {
    let temp = tempfile::tempdir().expect("tempdir");
    let broken = temp.path().join("broken.rs");
    std::fs::write(
        &broken,
        "#[adze::grammar(\"broken\")]\npub mod grammar {\n    #[adze::language]\n    pub struct Program {\n        #[adze::leaf(pattern = r\"\\d+\", text = true)]\n        pub number: String\n    }\n",
    )
    .expect("write broken grammar");
    let output = temp.path().join("docs.md");
    std::fs::write(&output, "sentinel docs\n").expect("write sentinel output");

    let mut cmd = cargo_bin_cmd!("adze");
    cmd.arg("doc")
        .arg(&broken)
        .arg("-o")
        .arg(&output)
        .assert()
        .failure()
        .stderr(predicate::str::contains("Grammar syntax is invalid"))
        .stdout(predicate::str::contains("Documentation written").not());
    assert_eq!(
        std::fs::read_to_string(&output).expect("read output"),
        "sentinel docs\n",
        "failed doc generation must preserve the existing output file"
    );
}

#[test]
fn test_doc_rejects_non_grammar_and_preserves_existing_output() {
    let temp = tempfile::tempdir().expect("tempdir");
    let not_a_grammar = temp.path().join("not_a_grammar.rs");
    std::fs::write(&not_a_grammar, "/// Plain docs\npub struct PlainRust;\n")
        .expect("write non-grammar");
    let output = temp.path().join("docs.md");
    std::fs::write(&output, "sentinel docs\n").expect("write sentinel output");

    let mut cmd = cargo_bin_cmd!("adze");
    cmd.arg("doc")
        .arg(&not_a_grammar)
        .arg("-o")
        .arg(&output)
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "No adze grammar definitions found",
        ))
        .stdout(predicate::str::contains("Documentation written").not());
    assert_eq!(
        std::fs::read_to_string(&output).expect("read output"),
        "sentinel docs\n"
    );
}

#[test]
fn test_doc_refuses_to_overwrite_grammar_file_itself() {
    let temp = tempfile::tempdir().expect("tempdir");
    let grammar = temp.path().join("grammar.rs");
    let source = "/// Number grammar\n#[adze::grammar(\"num\")]\npub mod grammar {\n    #[adze::language]\n    pub struct Program {\n        #[adze::leaf(pattern = r\"\\d+\", text = true)]\n        pub number: String,\n    }\n}\n";
    std::fs::write(&grammar, source).expect("write grammar");

    let mut cmd = cargo_bin_cmd!("adze");
    cmd.arg("doc")
        .arg(&grammar)
        .arg("-o")
        .arg(&grammar)
        .assert()
        .failure()
        .stderr(predicate::str::contains("preserved"));
    assert_eq!(
        std::fs::read_to_string(&grammar).expect("read grammar"),
        source,
        "doc must never clobber its own grammar input"
    );
}

#[test]
fn test_doc_valid_grammar_writes_doc_comments() {
    let temp = tempfile::tempdir().expect("tempdir");
    let grammar = temp.path().join("grammar.rs");
    let source = r#"/// Parcel grammar.
#[adze::grammar("parcel")]
pub mod grammar {
    /// A parcel identifier.
    #[adze::language]
    pub struct Parcel {
        /// Printed tracking number.
        #[adze::leaf(pattern = r"\d+", text = true)]
        pub number: String,
    }
}
"#;
    std::fs::write(&grammar, source).expect("write grammar");
    let output = temp.path().join("docs.md");

    let mut cmd = cargo_bin_cmd!("adze");
    cmd.arg("doc")
        .arg(&grammar)
        .arg("-o")
        .arg(&output)
        .assert()
        .success()
        .stdout(predicate::str::contains("Documentation written"));
    let docs = std::fs::read_to_string(&output).expect("read docs");
    assert_eq!(
        docs,
        "# Grammar Documentation\n\nParcel grammar.\n\n### `Parcel`\n\nA parcel identifier.\n\n- `number`: Printed tracking number.\n"
    );
}

#[test]
fn test_doc_from_starter_entry_matches_the_grammar_and_creates_parent_directories() {
    let temp = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("adze")
        .current_dir(temp.path())
        .args(["init", "calc"])
        .assert()
        .success();
    let project = temp.path().join("calc");
    let stdout = |path| {
        cargo_bin_cmd!("adze")
            .current_dir(&project)
            .args(["doc", path])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    let direct = stdout("src/grammar.rs");
    assert_eq!(stdout("src/lib.rs"), direct);
    assert!(direct.starts_with(b"# Grammar Documentation\n\n"));
    assert!(String::from_utf8_lossy(&direct).contains("Arithmetic expression grammar."));
    let output = project.join("new docs/grammar.md");
    for _ in 0..2 {
        cargo_bin_cmd!("adze")
            .current_dir(&project)
            .args(["doc", "src/lib.rs", "--output", "new docs/grammar.md"])
            .assert()
            .success()
            .stdout(predicate::str::contains("Documentation written"));
        assert_eq!(std::fs::read(&output).unwrap(), direct);
    }
}

const DOC_GRAMMAR: &str = r##"
/// Product IDs.
#[adze::grammar("product")]
pub mod codes {
    #[doc = "The order number."]
    #[adze::language]
    pub struct Id {
        /// Keep zeros.
        ///
        ///     00017
        #[doc = "    12345"]
        #[adze::leaf(pattern = r"\d+", text = true)]
        pub number: String,
    }
}
"##;

#[test]
fn test_doc_walks_only_grammar_docs_and_preserves_indentation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("lib.rs");
    std::fs::write(&root, format!(
        "/// Unrelated\npub fn helper() {{}}\nconst RAW: &str = \"\n/// Plain text\n\";\nmod api {{\n{DOC_GRAMMAR}\n}}\n"
    )).unwrap();
    cargo_bin_cmd!("adze").arg("doc").arg(root).assert().success().stdout(
        "# Grammar Documentation\n\nProduct IDs.\n\n### `Id`\n\nThe order number.\n\n- `number`: Keep zeros.\n\n      00017\n      12345\n"
    );
}

#[test]
fn test_doc_names_each_type_variant_and_field() {
    let temp = tempfile::tempdir().unwrap();
    let grammar = temp.path().join("grammar.rs");
    let source = r#"#[adze::grammar("shapes")]
pub mod grammar {
    #[adze::language]
    pub enum Shape {
        /// A square.
        Square(
            #[adze::leaf(text = "square")] (),
            /// The side in millimetres.
            #[adze::leaf(pattern = "[0-9]+")] String,
        ),
        Line {
            /// ```text
            /// l12
            /// ```
            /// Never negative.
            #[adze::leaf(pattern = "l[0-9]+")]
            r#type: String,
        },
    }

    pub struct Undocumented {
        #[adze::leaf(text = "u")]
        _u: (),
    }

    /// The longest side.
    pub const LIMIT: u32 = 99;

    /// Skipped between tokens.
    #[adze::extra]
    struct Space {
        #[adze::leaf(pattern = " ")]
        _space: (),
    }
}
"#;
    std::fs::write(&grammar, source).unwrap();
    cargo_bin_cmd!("adze")
        .arg("doc")
        .arg(&grammar)
        .assert()
        .success()
        .stdout(
            "# Grammar Documentation\n\n### `Shape`\n\n- `Square`: A square.\n- `Square.1`: The side in millimetres.\n- `Line.type`:\n\n  ```text\n  l12\n  ```\n  Never negative.\n\n### `LIMIT`\n\nThe longest side.\n\n### `Space`\n\nSkipped between tokens.\n",
        );
}

#[test]
fn test_doc_groups_multiple_grammars_and_explains_undocumented_ones() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("lib.rs");
    let plain = r#"#[adze::grammar("score")]
        pub mod points {
            #[adze::language]
            pub struct Score {
                #[adze::leaf(pattern = r"\d+", text = true)]
                pub value: String,
            }
        }
    "#;
    std::fs::write(&root, format!("{DOC_GRAMMAR}\n{plain}")).unwrap();
    let doc = cargo_bin_cmd!("adze")
        .arg("doc")
        .arg(&root)
        .assert()
        .success();
    let text = std::str::from_utf8(&doc.get_output().stdout).unwrap();
    assert!(text.contains("## `product`\n\nProduct IDs."));
    assert!(text.contains("## `score`\n\n"));
    assert_eq!(text.matches("Keep zeros.").count(), 1);
    std::fs::write(&root, plain).unwrap();
    cargo_bin_cmd!("adze")
        .arg("doc")
        .arg(&root)
        .assert()
        .success()
        .stdout(predicate::str::contains("## `score`"))
        .stdout(predicate::str::contains("///"));
}

#[test]
fn test_doc_refuses_a_loaded_source_file_and_its_hard_link() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("lib.rs");
    let source = temp.path().join("with space.rs");
    let link = temp.path().join("alias.md");
    std::fs::write(&root, "#[path = \"with space.rs\"]\nmod inner;\n").unwrap();
    std::fs::write(&source, DOC_GRAMMAR).unwrap();
    std::fs::hard_link(&source, &link).unwrap();
    for target in [&source, &link] {
        cargo_bin_cmd!("adze")
            .arg("doc")
            .arg(&root)
            .arg("-o")
            .arg(target)
            .assert()
            .failure()
            .stderr(predicate::str::contains("preserved"));
        assert_eq!(std::fs::read_to_string(&source).unwrap(), DOC_GRAMMAR);
        assert_eq!(std::fs::read_to_string(&link).unwrap(), DOC_GRAMMAR);
    }
}

#[cfg(unix)]
#[test]
fn test_doc_preserves_symlinked_sources() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("grammar.rs");
    let link = temp.path().join("alias.md");
    std::fs::write(&source, DOC_GRAMMAR).unwrap();
    std::os::unix::fs::symlink(&source, &link).unwrap();
    cargo_bin_cmd!("adze")
        .arg("doc")
        .arg(&source)
        .arg("-o")
        .arg(&link)
        .assert()
        .failure()
        .stderr(predicate::str::contains("preserved"));
    assert!(link.is_symlink());
    assert_eq!(std::fs::read_to_string(&source).unwrap(), DOC_GRAMMAR);
}

#[test]
fn test_doc_preserves_output_on_incomplete_module_expansion() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("lib.rs");
    let output = temp.path().join("grammar.md");
    std::fs::write(&root, format!("{DOC_GRAMMAR}\nmod missing;")).unwrap();
    std::fs::write(&output, "existing docs\n").unwrap();
    cargo_bin_cmd!("adze")
        .arg("doc")
        .arg(&root)
        .arg("-o")
        .arg(&output)
        .assert()
        .failure()
        .stderr(predicate::str::contains("missing"));
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "existing docs\n");
}

#[test]
fn test_doc_names_a_broken_import_without_creating_output() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("lib.rs");
    let dest = temp.path().join("docs");
    std::fs::write(&root, "mod checkout;").unwrap();
    std::fs::write(temp.path().join("checkout.rs"), "mod incomplete {").unwrap();
    cargo_bin_cmd!("adze")
        .arg("doc")
        .arg(root)
        .arg("-o")
        .arg(dest.join("grammar.md"))
        .assert()
        .failure()
        .stderr(predicate::str::contains("checkout.rs"));
    assert!(!dest.exists());
}

#[test]
fn test_doc_replaces_only_regular_writable_outputs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("lib.rs");
    std::fs::write(&root, DOC_GRAMMAR).unwrap();
    let dest = temp.path().join("guide.md");
    std::fs::write(&dest, "original").unwrap();
    let original = dest.metadata().unwrap().permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    std::fs::set_permissions(&dest, locked).unwrap();
    for path in [dest.as_path(), temp.path()] {
        cargo_bin_cmd!("adze")
            .arg("doc")
            .arg(&root)
            .arg("-o")
            .arg(path)
            .assert()
            .failure()
            .stderr(predicate::str::contains("preserved"));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "original");
    }
    std::fs::set_permissions(&dest, original.clone()).unwrap();
    cargo_bin_cmd!("adze")
        .current_dir(temp.path())
        .args(["doc", "lib.rs", "-o", "guide.md"])
        .assert()
        .success();
    assert_eq!(dest.metadata().unwrap().permissions(), original);
    assert!(
        std::fs::read_to_string(&dest)
            .unwrap()
            .contains("Product IDs.")
    );
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn test_doc_replacement_respects_the_callers_actual_write_access() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("lib.rs");
    std::fs::write(&root, DOC_GRAMMAR).unwrap();
    let dest = temp.path().join("guide.md");
    for mode in [0o464, 0o200] {
        std::fs::write(&dest, "existing documentation").unwrap();
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(mode)).unwrap();
        // Privileged test users can still write 0464. Compare with an
        // actual non-truncating open, not the presence of any write bit.
        let writable = std::fs::OpenOptions::new().write(true).open(&dest).is_ok();
        let result = cargo_bin_cmd!("adze")
            .arg("doc")
            .arg(&root)
            .arg("-o")
            .arg(&dest)
            .assert();
        assert_eq!(dest.metadata().unwrap().permissions().mode() & 0o777, mode);
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o600)).unwrap();
        let contents = std::fs::read_to_string(&dest).unwrap();
        if writable {
            result.success();
            assert!(contents.contains("Product IDs."));
        } else {
            result
                .failure()
                .stderr(predicate::str::contains("preserved"));
            assert_eq!(contents, "existing documentation");
        }
    }
}
