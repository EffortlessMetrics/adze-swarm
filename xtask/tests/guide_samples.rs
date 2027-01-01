//! Build the grammars and scanner shown in the task guides, then run the
//! tests the guides tell the reader to add.

use std::fs;
use std::path::Path;
use std::process::Command;

const EMPTY_RULES: &str = include_str!("../../docs/explanations/empty-rules.md");
const CPP_TEMPLATES: &str = include_str!("../../docs/how-to/cookbook-cpp-templates.md");
const ARENA: &str = include_str!("../../docs/guides/ARENA_ALLOCATOR_GUIDE.md");
const LIFECYCLE: &str = include_str!("../../docs/explanations/incremental-parsing-theory.md");
const EXTERNAL_SCANNERS: &str = include_str!("../../docs/how-to/external-scanners.md");
const PRECEDENCE: &str = include_str!("../../docs/how-to/handle-precedence.md");
const TREE_SITTER_REWRITE: &str = include_str!("../../MIGRATION_GUIDE.md");

/// Assertions for the results that `empty-rules.md` states in prose.
const EMPTY_RULE_TESTS: &str = r#"
#[cfg(test)]
mod empty_rule_tests {
    use super::{module_file, name_list};

    #[test]
    fn empty_module_is_accepted() {
        assert!(module_file::parse("").unwrap().names.is_empty());
        assert_eq!(module_file::parse("a b").unwrap().names.len(), 2);
    }

    #[test]
    fn empty_brackets_are_accepted() {
        assert!(name_list::parse("[]").unwrap().names.is_empty());
        assert!(name_list::parse("[ ]").unwrap().names.is_empty());
        assert_eq!(name_list::parse("[a, b]").unwrap().names.len(), 2);
        assert!(name_list::parse("[a,]").is_err());
    }
}
"#;

/// The lifecycle sample parses `1 - 2` with the reader's own `grammar` module.
const DIFFERENCE_GRAMMAR: &str = r#"
#[adze::grammar("difference")]
pub mod difference {
    #[adze::language]
    pub struct Difference {
        #[adze::leaf(pattern = r"[0-9]+", transform = |text| text.parse().unwrap())]
        pub left: u32,
        #[adze::leaf(text = "-")]
        pub minus: (),
        #[adze::leaf(pattern = r"[0-9]+", transform = |text| text.parse().unwrap())]
        pub right: u32,
    }

    #[adze::extra]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s")]
        _space: (),
    }
}
"#;

/// `MIGRATION_GUIDE.md` shows one language as a `grammar.js` and as Rust types.
/// Both must accept the same input, and the query must match the Rust tree.
const REWRITE_TESTS: &str = r#"
#[cfg(test)]
mod rewrite_tests {
    use adze::document::{AdzeDocument, ParseOutcome};
    use adze::query::compile_query_for_document;

    #[allow(dead_code)]
    mod imported {
        include!(concat!(env!("OUT_DIR"), "/grammar_tiny_js/parser_tiny_js.rs"));
    }

    fn names(document: &AdzeDocument, pattern: &str) -> usize {
        let query = compile_query_for_document(pattern, document).unwrap();
        query.matches_document(document).unwrap().len()
    }

    #[test]
    fn both_grammars_accept_the_same_input() {
        for (source, accepted) in [
            ("", true),
            ("a + 2 * -b;", true),
            ("fn area(w, h) -> int { w * -h + 1; } // size", true),
            ("fn outer() { fn inner() { 1; } }", true),
            ("fn empty() {}", false),
            ("fna() { 1; }", false),
            ("fn a(b,) { 1; }", false),
            ("a + ;", false),
        ] {
            let rust = crate::tiny::parse_document(source).unwrap();
            let js = imported::parse_document(source).unwrap();
            assert_eq!(rust.outcome() == ParseOutcome::Complete, accepted, "{source:?}");
            assert_eq!(js.outcome() == ParseOutcome::Complete, accepted, "{source:?}");
        }
    }

    #[test]
    fn the_translated_query_finds_the_same_functions() {
        let source = "fn outer() { fn inner() { 1; } }";
        let rust = crate::tiny::parse_document(source).unwrap();
        let js = imported::parse_document(source).unwrap();
        assert_eq!(names(&rust, include_str!("tiny.scm")), 2);
        assert_eq!(names(&js, "(function name: (identifier) @name)"), 2);
    }
}
"#;

const EXPECTED_TESTS: &[&str] = &[
    "arena_sample_0",
    "arena_sample_1",
    "arena_sample_2",
    "arena_sample_3",
    "comparison_requires_two_names",
    "cpp_template_tests::an_open_list_is_an_error",
    "cpp_template_tests::shift_stays_one_operator",
    "cpp_template_tests::three_lists_can_close_together",
    "cpp_template_tests::two_closing_brackets_end_two_lists",
    "empty_rule_tests::empty_brackets_are_accepted",
    "empty_rule_tests::empty_module_is_accepted",
    "lifecycle_sample",
    "nested_comment_tests::comment_is_refused_where_the_parser_cannot_use_it",
    "nested_comment_tests::nested_comment_is_one_token",
    "nested_comment_tests::unfinished_or_missing_comment_is_refused",
    "registered_comment_tests::registered_scanner_supplies_the_comment",
    "rewrite_tests::both_grammars_accept_the_same_input",
    "rewrite_tests::the_translated_query_finds_the_same_functions",
    "tiny_tests::reads_a_function",
    "tiny_tests::refuses_other_input",
];

fn toml_path(path: &Path) -> String {
    path.to_str()
        .expect("repository path must be UTF-8")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

fn rust_blocks(guide: &str, starts: &[&str]) -> Vec<String> {
    code_blocks(guide, "rust", starts)
}

/// Blocks in `language` that begin with one of `starts`, in the order of `starts`. Each start
/// must select exactly one block, so a changed or removed sample fails the test.
fn code_blocks(guide: &str, language: &str, starts: &[&str]) -> Vec<String> {
    let guide = guide.replace("\r\n", "\n");
    let fence = format!("```{language}\n");
    let blocks: Vec<&str> = guide
        .split(fence.as_str())
        .skip(1)
        .filter_map(|block| block.split_once("\n```"))
        .map(|(code, _)| code)
        .collect();
    starts
        .iter()
        .map(|start| {
            let mut matches = blocks.iter().filter(|code| code.starts_with(start));
            let block = matches
                .next()
                .unwrap_or_else(|| panic!("no guide sample starts with {start:?}"));
            assert!(
                matches.next().is_none(),
                "several guide samples start with {start:?}"
            );
            (*block).to_owned()
        })
        .collect()
}

#[test]
#[should_panic(expected = "several guide samples start with")]
fn a_duplicate_sample_cannot_replace_a_missing_one() {
    rust_blocks(
        "```rust\nlet one = 1;\n```\n```rust\nlet one = 1;\n```\n",
        &["let one", "let two"],
    );
}

#[test]
#[should_panic(expected = "no guide sample starts with")]
fn a_missing_sample_is_reported() {
    rust_blocks("```rust\nlet one = 1;\n```\n", &["let one", "let two"]);
}

#[test]
fn guide_samples_build_and_pass() {
    let mut library = Vec::new();
    library.extend(rust_blocks(
        EMPTY_RULES,
        &[
            "#[adze::grammar(\"module_file\")]",
            "#[adze::grammar(\"name_list\")]",
        ],
    ));
    library.push(EMPTY_RULE_TESTS.to_owned());
    library.extend(rust_blocks(
        CPP_TEMPLATES,
        &[
            "#[adze::grammar(\"cpp_templates\")]",
            "#[cfg(test)]\nmod cpp_template_tests",
        ],
    ));
    library.extend(rust_blocks(
        EXTERNAL_SCANNERS,
        &[
            "use adze::external_scanner::",
            "#[cfg(test)]\nmod nested_comment_tests",
            "pub fn register_nested_comments()",
            "#[cfg(test)]\nmod registered_comment_tests",
        ],
    ));

    library.extend(rust_blocks(
        PRECEDENCE,
        &["#[adze::grammar(\"comparison\")]"],
    ));
    library.extend(rust_blocks(
        TREE_SITTER_REWRITE,
        &["#[adze::grammar(\"tiny\")]", "#[cfg(test)]\nmod tiny_tests"],
    ));
    library.push(REWRITE_TESTS.to_owned());
    // Both grammars are called `tiny`, and their generated files must not collide.
    let grammar_js = code_blocks(
        TREE_SITTER_REWRITE,
        "javascript",
        &["module.exports = grammar({\n  name: 'tiny',"],
    )
    .remove(0)
    .replace("name: 'tiny'", "name: 'tiny_js'");
    let query = code_blocks(TREE_SITTER_REWRITE, "scheme", &["(Function name:"]).remove(0);

    // These samples are statements, so each one becomes the body of a test.
    let arena = rust_blocks(
        ARENA,
        &[
            "use adze::arena_allocator::{TreeArena, TreeNode};\n\nlet mut arena = TreeArena::new();\nlet one",
            "use adze::arena_allocator::{TreeArena, TreeNode};\n\nlet mut arena = TreeArena::new();\nlet leaf",
            "use adze::arena_allocator::{TreeArena, TreeNode};\n\nlet mut arena = TreeArena::with_capacity(4);",
            "use adze::arena_allocator::NodeHandle;",
        ],
    );
    for (index, sample) in arena.iter().enumerate() {
        library.push(format!(
            "#[cfg(test)]\n#[test]\nfn arena_sample_{index}() {{\n{sample}\n}}"
        ));
    }
    let lifecycle = rust_blocks(
        LIFECYCLE,
        &["use adze::document::{ParseOptions, SourceEdit};"],
    )
    .remove(0);
    library.push(DIFFERENCE_GRAMMAR.to_owned());
    library.push(format!(
        "#[cfg(test)]\n#[test]\nfn lifecycle_sample() -> Result<(), Vec<adze::errors::ParseError>> {{\n\
         use crate::difference as grammar;\n\
         {lifecycle}\nassert_eq!(changed.len(), 1);\nOk(())\n}}"
    ));

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repository root");
    let temp = tempfile::tempdir().expect("temporary downstream project");
    let project = temp.path();
    fs::create_dir_all(project.join("src")).expect("source directory");
    fs::write(
        project.join("Cargo.toml"),
        format!(
            r#"[package]
name = "guide-samples"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[dependencies]
adze = {{ path = "{}", features = ["external_scanners", "query"] }}
adze-glr-core = {{ path = "{}" }}
adze-ir = {{ path = "{}" }}

[build-dependencies]
adze-tool = {{ path = "{}" }}

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
"#,
            toml_path(&root.join("runtime")),
            toml_path(&root.join("glr-core")),
            toml_path(&root.join("ir")),
            toml_path(&root.join("tool")),
        ),
    )
    .expect("write manifest");
    fs::write(
        project.join("build.rs"),
        r#"fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    adze_tool::try_build_parsers(std::path::Path::new("src/lib.rs"))?;
    adze_tool::pure_rust_builder::build_parser_from_grammar_js(
        std::path::Path::new("grammar.js"),
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )?;
    Ok(())
}
"#,
    )
    .expect("write build script");
    fs::write(project.join("src/lib.rs"), library.join("\n\n")).expect("write guide samples");
    fs::write(project.join("grammar.js"), grammar_js).expect("write grammar.js");
    fs::write(project.join("src/tiny.scm"), query).expect("write query");
    fs::copy(root.join("Cargo.lock"), project.join("Cargo.lock")).expect("copy lockfile");

    let output = Command::new("cargo")
        .args(["test", "--lib", "--", "--test-threads=1"])
        .current_dir(project)
        .env("CARGO_TARGET_DIR", project.join("target"))
        .env("CARGO_BUILD_BUILD_DIR", project.join("target"))
        .output()
        .expect("run guide samples");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "guide samples failed\nstdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr),
    );
    let mut passed: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("test ")?.strip_suffix(" ... ok"))
        .collect();
    passed.sort_unstable();
    assert_eq!(passed, EXPECTED_TESTS, "every guide test must run");
}
