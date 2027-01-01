// Tool crate is mostly safe, with minimal unsafe for optimizations
#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(feature = "strict_docs", deny(missing_docs))]
#![cfg_attr(not(feature = "strict_docs"), allow(missing_docs))]

//! Build-time parser generation for [`adze`](https://docs.rs/adze) grammars.
//!
//! Add this crate to `[build-dependencies]` and call [`try_build_parsers`] from
//! `build.rs` with the file that holds your `#[adze::grammar]` module:
//!
//! ```ignore
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
//!     adze_tool::try_build_parsers(std::path::Path::new("src/lib.rs"))?;
//!     Ok(())
//! }
//! ```
//!
//! To build a parser from a Tree-sitter `grammar.js` instead, use
//! [`build_parser_from_grammar_js`].

use serde_json::Value;
use syn::{Item, parse_quote};

mod expansion;
use expansion::*;

mod grammar_converter;
/// Re-exported grammar format converter.
pub use grammar_converter::GrammarConverter;

/// Grammar and parse tree visualization tools.
pub mod visualization;
/// Re-exported grammar visualizer.
pub use visualization::GrammarVisualizer;

/// JavaScript grammar.js parsing and conversion.
pub mod grammar_js;
/// Re-exported grammar.js converter and parser.
pub use grammar_js::{GrammarJsConverter, parse_grammar_js};

/// Pure-Rust parser builder bypassing C code generation.
pub mod pure_rust_builder;
/// Re-exported builder types and entry points.
pub use pure_rust_builder::{
    BuildOptions, BuildResult, build_parser, build_parser_for_crate, build_parser_from_grammar_js,
};

/// Command-line interface for the adze build tool.
#[cfg(feature = "cli")]
#[doc(hidden)]
pub mod cli;
/// Build system integration for external scanners.
#[doc(hidden)]
pub mod scanner_build;

/// Source lines for grammar errors, shared with the `adze` command.
#[doc(hidden)]
pub mod source_excerpt;

/// Error types for the build tool.
pub mod error;
/// Re-exported error types.
pub use error::{Result as ToolResult, ToolError};

// Use tree-sitter-generate's version for compatibility
// Version 0.25.1 is what we depend on in Cargo.toml
#[cfg(any(feature = "build_parsers", test))]
pub(crate) const GENERATED_SEMANTIC_VERSION: Option<(u8, u8, u8)> = Some((0, 25, 1));

/// Generates JSON strings defining Tree Sitter grammars for every Adze
/// grammar found in the given module and recursive submodules.
///
/// An unreadable or malformed root returns [`ToolError::Io`] or
/// [`ToolError::SynError`]. Nested module discovery remains best effort.
pub fn generate_grammars(root_file: &Path) -> ToolResult<Vec<Value>> {
    let file = load_grammar_file(root_file, |_, _| {})?;
    Ok(grammar_values(&file.output().items, Some(root_file))
        .map_err(|e| e.source)?
        .into_iter()
        .map(|(_, value)| value)
        .collect())
}

// The inliner's convenience function unwraps the root load. Keep the
// original I/O error or syntax span, including when Cargo traces inputs.
fn load_grammar_file(
    root_file: &Path,
    on_load: impl FnMut(&Path, String),
) -> ToolResult<syn_inline_mod::InliningResult> {
    syn_inline_mod::InlinerBuilder::default()
        .inline_with_callback(root_file, on_load)
        .map_err(|error| match error {
            syn_inline_mod::Error::Io(error) => ToolError::Io(error),
            syn_inline_mod::Error::Parse(syn_error) => ToolError::SynError { syn_error },
        })
}

struct ExpansionError {
    source: ToolError,
    location: Option<Box<syn::Error>>,
}

impl ExpansionError {
    /// The place of the mistake, as a message and its source line. An error
    /// that already names its place gets the line alone.
    #[cfg(feature = "build_parsers")]
    fn place(&self) -> Option<String> {
        if let Some(location) = &self.location {
            let excerpt = source_excerpt::located_excerpt(location)?;
            return Some(format!("{location}\n{excerpt}"));
        }
        match &self.source {
            ToolError::SynError { syn_error } => source_excerpt::located_excerpt(syn_error),
            _ => None,
        }
    }
}

// A file-backed build keeps its existing best-effort import policy and
// source lookup. A caller supplying an expanded file owns both operations.
// Keep each value paired with the exact module that produced it until
// admission finishes. Inlined modules can have identical names and tokens.
fn grammar_values<'a>(
    items: &'a [Item],
    root_file: Option<&Path>,
) -> Result<Vec<(&'a syn::ItemMod, Value)>, ExpansionError> {
    let mut out = vec![];
    for item in items {
        generate_all_grammars(item, &mut out, root_file)?;
    }
    Ok(out)
}

/// Files actually read by the existing inliner, plus source directories whose
/// contents can change module resolution. This is not arbitrary Rust closure.
#[cfg(feature = "pure_rust_parsers")]
#[derive(Debug, Default)]
pub(crate) struct GrammarInputs {
    pub(crate) files: std::collections::BTreeSet<std::path::PathBuf>,
    pub(crate) directories: std::collections::BTreeSet<std::path::PathBuf>,
    // A failed load/normalization cannot establish a complete discovered graph.
    pub(crate) incomplete: bool,
}

#[cfg(feature = "pure_rust_parsers")]
pub(crate) struct TracedFile {
    pub(crate) file: ToolResult<syn::File>,
    pub(crate) inputs: GrammarInputs,
}

/// Cargo-only tracing reuses the inliner's actual reads. Public generation
/// keeps its existing API/error path and never emits build-script directives.
#[cfg(feature = "pure_rust_parsers")]
pub(crate) fn load_grammar_file_with_inputs(root_file: &Path) -> TracedFile {
    let mut inputs = GrammarInputs::default();
    // Keep the attempted root even when loading/parsing fails before a callback.
    inputs.files.insert(root_file.to_path_buf());
    let inlined = load_grammar_file(root_file, |path, _contents| {
        inputs.files.insert(path.to_path_buf());
    });
    inputs.incomplete = inlined.is_err();
    let normalized = (|| -> ToolResult<()> {
        // Preserve the existing best-effort nested-inlining policy, including
        // attempted external paths and parents that can change resolution.
        if let Ok(inlined) = &inlined {
            for error in inlined.errors() {
                inputs.files.insert(error.src_path().to_path_buf());
                add_existing_source_parent(
                    &mut inputs.directories,
                    &std::path::absolute(error.path())?,
                );
            }
        }
        inputs.files = inputs
            .files
            .iter()
            .map(std::path::absolute)
            .collect::<std::io::Result<_>>()?;
        for file in &inputs.files {
            add_existing_source_parent(&mut inputs.directories, file);
        }
        Ok(())
    })();
    inputs.incomplete |= normalized.is_err();
    // Cargo receives discovered inputs even if loading or expansion fails.
    let file = normalized
        .and(inlined)
        .map(|inlined| inlined.into_output_and_errors().0);
    TracedFile { file, inputs }
}

#[cfg(feature = "pure_rust_parsers")]
fn add_existing_source_parent(
    directories: &mut std::collections::BTreeSet<std::path::PathBuf>,
    file: &Path,
) {
    if let Some(parent) = file.ancestors().skip(1).find(|parent| parent.is_dir()) {
        directories.insert(parent.to_path_buf());
    }
}

fn generate_all_grammars<'a>(
    item: &'a Item,
    out: &mut Vec<(&'a syn::ItemMod, Value)>,
    root_file: Option<&Path>,
) -> Result<(), ExpansionError> {
    if let Item::Mod(m) = item {
        if let Some((_, items)) = &m.content {
            for item in items {
                generate_all_grammars(item, out, root_file)?;
            }
        }

        if m.attrs
            .iter()
            .any(|a| a.path() == &parse_quote!(adze::grammar))
        {
            out.push((m, generate_grammar_from(m, root_file)?));
        }
    }
    Ok(())
}

#[cfg(feature = "pure_rust_parsers")]
mod build_parsers;
#[cfg(feature = "pure_rust_parsers")]
pub use build_parsers::{build_parsers, try_build_parsers};

use std::path::Path;
#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::{GENERATED_SEMANTIC_VERSION, generate_grammar, generate_grammars};
    use tree_sitter_generate::generate_parser_for_grammar;

    #[cfg(not(debug_assertions))]
    macro_rules! debug_trace {
        ($($arg:tt)*) => {};
    }

    #[cfg(debug_assertions)]
    macro_rules! debug_trace {
        ($($arg:tt)*) => {
            if std::env::var("RUST_LOG")
                .ok()
                .unwrap_or_default()
                .contains("debug")
            {
                eprintln!($($arg)*);
            }
        };
    }

    #[test]
    fn generate_grammars_collects_nested_annotated_modules_only() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().join("lib.rs");
        std::fs::write(
            &root,
            r##"
            mod ignored {
                pub struct NotAGrammar;
            }

            pub mod outer {
                #[adze::grammar("first")]
                pub mod first {
                    #[adze::language]
                    pub struct Root {
                        #[adze::leaf(text = "a")]
                        a: (),
                    }
                }

                pub mod nested {
                    #[adze::grammar("second")]
                    pub mod second {
                        #[adze::language]
                        pub struct Root {
                            #[adze::leaf(pattern = r"[b]")]
                            b: (),
                        }
                    }
                }
            }
            "##,
        )
        .expect("write root module");

        let grammars = generate_grammars(&root).expect("generate grammars");
        let names: Vec<_> = grammars
            .iter()
            .map(|grammar| grammar["name"].as_str().expect("grammar name"))
            .collect();

        assert_eq!(names, ["first", "second"]);
        assert_eq!(grammars[0]["rules"]["source_file"]["name"], "Root");
        assert_eq!(grammars[1]["rules"]["source_file"]["name"], "Root");
    }

    #[test]
    fn generate_grammars_inlines_external_modules() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().join("lib.rs");
        let nested_dir = dir.path().join("nested");
        std::fs::create_dir(&nested_dir).expect("create nested module dir");
        std::fs::write(
            &root,
            r##"
            mod inline_grammar;
            mod nested;
            "##,
        )
        .expect("write root module");
        std::fs::write(
            dir.path().join("inline_grammar.rs"),
            r##"
            #[adze::grammar("external_file")]
            pub mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(text = "x")]
                    x: (),
                }
            }
            "##,
        )
        .expect("write external module");
        std::fs::write(
            nested_dir.join("mod.rs"),
            r##"
            #[adze::grammar("nested_mod_rs")]
            pub mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(text = "y")]
                    y: (),
                }
            }
            "##,
        )
        .expect("write nested module");

        let grammars = generate_grammars(&root).expect("generate grammars");
        let names: Vec<_> = grammars
            .iter()
            .map(|grammar| grammar["name"].as_str().expect("grammar name"))
            .collect();

        assert_eq!(names, ["external_file", "nested_mod_rs"]);
    }

    #[test]
    fn enum_with_named_field() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub enum Expr {
                    Number(
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                            u32
                    ),
                    Neg {
                        #[adze::leaf(text = "!")]
                        _bang: (),
                        value: Box<Expr>,
                    }
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn enum_transformed_fields() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub enum Expression {
                    Number(
                        #[adze::leaf(pattern = r"\d+", transform = |v: &str| v.parse::<i32>().unwrap())]
                        i32
                    ),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn enum_recursive() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub enum Expression {
                    Number(
                        #[adze::leaf(pattern = r"\d+", transform = |v: &str| v.parse::<i32>().unwrap())]
                        i32
                    ),
                    Neg(
                        #[adze::leaf(text = "-", transform = |v| ())]
                        (),
                        Box<Expression>
                    ),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn enum_prec_left() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub enum Expression {
                    Number(
                        #[adze::leaf(pattern = r"\d+", transform = |v: &str| v.parse::<i32>().unwrap())]
                        i32
                    ),
                    #[adze::prec_left(1)]
                    Sub(
                        Box<Expression>,
                        #[adze::leaf(text = "-", transform = |v| ())]
                        (),
                        Box<Expression>
                    ),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn enum_prec_left_preserves_fielded_inlined_operator() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub enum Expression {
                    Number(
                        #[adze::leaf(pattern = r"\d+", transform = |v: &str| v.parse::<i32>().unwrap())]
                        i32
                    ),
                    #[adze::prec_left(1)]
                    Add {
                        #[adze::field("left")]
                        left: Box<Expression>,
                        #[adze::field("operator")]
                        #[adze::leaf(text = "+", transform = |v| ())]
                        operator: (),
                        #[adze::field("right")]
                        right: Box<Expression>,
                    },
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        let add_rule = &grammar["rules"]["Expression_Add"];

        assert!(
            contains_fielded_string(add_rule, "operator", "+"),
            "precedence operator inlining should preserve explicit FIELD metadata"
        );
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    fn scored_statement(attributes: &str) -> super::ToolResult<serde_json::Value> {
        let source = format!(
            r#"mod grammar {{
                #[adze::language]
                pub enum Statement {{
                    {attributes}
                    Declare(Name, #[adze::leaf(text = "*")] (), Name),
                }}
                pub struct Name(#[adze::leaf(pattern = r"[a-z]+")] String);
            }}"#
        );
        let mut module: syn::ItemMod = syn::parse_str(&source).expect("test module");
        module.attrs.push(parse_quote!(#[adze::grammar("test")]));
        generate_grammar(&module)
    }

    #[test]
    fn prec_dynamic_emits_a_signed_score() {
        for (literal, score) in [("1", 1), ("0", 0), ("-128", -128), ("127", 127)] {
            let grammar = scored_statement(&format!("#[adze::prec_dynamic({literal})]"))
                .expect("scored grammar");
            let rule = &grammar["rules"]["Statement_Declare"];
            assert_eq!(rule["type"], "PREC_DYNAMIC", "{literal}");
            assert_eq!(rule["value"], score, "{literal}");
        }
    }

    #[test]
    fn prec_dynamic_refuses_values_it_cannot_store() {
        for literal in ["128", "-129", "\"1\"", "LEVEL", "!1"] {
            let error = scored_statement(&format!("#[adze::prec_dynamic({literal})]"))
                .expect_err(literal)
                .to_string();
            assert!(
                error.contains("score from -128 to 127"),
                "{literal}: {error}"
            );
        }
    }

    #[test]
    fn prec_dynamic_refuses_a_second_precedence_attribute() {
        for (first, second) in [
            ("prec_left", "prec_dynamic"),
            ("prec_dynamic", "prec"),
            ("prec_dynamic", "prec_dynamic"),
        ] {
            let error = scored_statement(&format!("#[adze::{first}(1)] #[adze::{second}(1)]"))
                .expect_err(first)
                .to_string();
            assert!(
                error.contains("prec_right, and prec_dynamic can be specified")
                    && error.contains(&format!("found: {first}, {second}")),
                "{error}"
            );
        }
    }

    #[test]
    fn grammar_with_extras() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub enum Expression {
                    Number(
                        #[adze::leaf(pattern = r"\d+", transform = |v: &str| v.parse::<i32>().unwrap())]
                        i32
                    ),
                }

                #[adze::extra]
                struct Whitespace {
                    #[adze::leaf(pattern = r"\s", transform = |_v| ())]
                    _whitespace: (),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn grammar_unboxed_field() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub struct Language {
                    e: Expression,
                }

                pub enum Expression {
                    Number(
                        #[adze::leaf(pattern = r"\d+", transform = |v: &str| v.parse::<i32>().unwrap())]
                        i32
                    ),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    fn contains_fielded_string(value: &serde_json::Value, field_name: &str, text: &str) -> bool {
        let Some(object) = value.as_object() else {
            return false;
        };

        if object.get("type").and_then(serde_json::Value::as_str) == Some("FIELD")
            && object.get("name").and_then(serde_json::Value::as_str) == Some(field_name)
            && object
                .get("content")
                .and_then(|content| content.get("type"))
                .and_then(serde_json::Value::as_str)
                == Some("STRING")
            && object
                .get("content")
                .and_then(|content| content.get("value"))
                .and_then(serde_json::Value::as_str)
                == Some(text)
        {
            return true;
        }

        object.values().any(|child| {
            if let Some(children) = child.as_array() {
                children
                    .iter()
                    .any(|item| contains_fielded_string(item, field_name, text))
            } else {
                contains_fielded_string(child, field_name, text)
            }
        })
    }

    #[test]
    fn grammar_repeat() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            pub mod grammar {
                #[adze::language]
                pub struct NumberList {
                    #[adze::repeat(non_empty = true)]
                    #[adze::delimited(
                        #[adze::leaf(text = ",")]
                        ()
                    )]
                    numbers: Vec<Number>,
                }

                pub struct Number {
                    #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                    v: i32,
                }

                #[adze::extra]
                struct Whitespace {
                    #[adze::leaf(pattern = r"\s")]
                    _whitespace: (),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn grammar_repeat_no_delimiter() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            pub mod grammar {
                #[adze::language]
                pub struct NumberList {
                    #[adze::repeat(non_empty = true)]
                    numbers: Vec<Number>,
                }

                pub struct Number {
                    #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                    v: i32,
                }

                #[adze::extra]
                struct Whitespace {
                    #[adze::leaf(pattern = r"\s")]
                    _whitespace: (),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn grammar_repeat1() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            pub mod grammar {
                #[adze::language]
                pub struct NumberList {
                    #[adze::repeat(non_empty = true)]
                    #[adze::delimited(
                        #[adze::leaf(text = ",")]
                        ()
                    )]
                    numbers: Vec<Number>,
                }

                pub struct Number {
                    #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                    v: i32,
                }

                #[adze::extra]
                struct Whitespace {
                    #[adze::leaf(pattern = r"\s")]
                    _whitespace: (),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn struct_optional() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub struct Language {
                    #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                    v: Option<i32>,
                    #[adze::leaf(pattern = r" ", transform = |v| ())]
                    space: (),
                    t: Option<Number>,
                }

                pub struct Number {
                    #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                    v: i32
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn enum_with_unamed_vector() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                pub struct Number {
                        #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                        value: u32
                }

                #[adze::language]
                pub enum Expr {
                    Numbers(
                        #[adze::repeat(non_empty = true)]
                        Vec<Number>
                    )
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[test]
    fn spanned_in_vec() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                use adze::Spanned;

                #[adze::language]
                pub struct NumberList {
                    #[adze::repeat(non_empty = true)]
                    #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                    numbers: Vec<Spanned<i32>>,
                }

                #[adze::extra]
                struct Whitespace {
                    #[adze::leaf(pattern = r"\s")]
                    _whitespace: (),
                }
            }
        } {
            m
        } else {
            panic!()
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        insta::assert_snapshot!(grammar);
        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    /// CRITICAL BUG REPRODUCTION: Test Binary variant generation with inlining
    /// https://github.com/EffortlessMetrics/adze/issues/BINARY_VARIANT_MISSING
    #[test]
    fn test_binary_variant_inlined_generation() {
        // This test reproduces the critical bug where Binary variant disappears
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("test_binary")]
            pub mod grammar {
                #[adze::language]
                #[derive(Debug)]
                pub enum Expr {
                    Binary(
                        Box<Expr>,
                        #[adze::leaf(pattern = r"[-+*/]")] String,
                        Box<Expr>,
                    ),
                    Number(#[adze::leaf(pattern = r"\d+")] i32),
                }

                /// Whitespace handling - match real ambiguous_expr grammar
                #[adze::extra]
                struct Whitespace {
                    #[adze::leaf(pattern = r"\s")]
                    _whitespace: (),
                }
            }
        } {
            m
        } else {
            panic!("Failed to parse test module")
        };

        debug_trace!("\n=== Testing Binary Variant Inlined Generation ===\n");

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        debug_trace!(
            "Generated grammar:\n{}",
            serde_json::to_string_pretty(&grammar).unwrap()
        );

        // Extract rules
        let rules = grammar.get("rules").expect("No rules in grammar");
        let rules_obj = rules.as_object().expect("Rules not an object");

        debug_trace!("\n=== All Rules ===");
        for (name, _rule) in rules_obj {
            debug_trace!("  - {}", name);
        }

        // Find the Expr rule
        let expr_rule = rules_obj.get("Expr").expect("No Expr rule found!");
        debug_trace!(
            "\n=== Expr Rule ===\n{}",
            serde_json::to_string_pretty(expr_rule).unwrap()
        );

        // Expr should be a CHOICE
        let expr_type = expr_rule.get("type").and_then(serde_json::Value::as_str);
        assert_eq!(expr_type, Some("CHOICE"), "Expr should be a CHOICE");

        // Get CHOICE members
        let members = expr_rule.get("members").expect("No members in Expr CHOICE");
        let members_array = members.as_array().expect("Members not an array");

        debug_trace!("\n=== Expr CHOICE Members ({}) ===", members_array.len());
        for (i, member) in members_array.iter().enumerate() {
            debug_trace!(
                "Member {}:\n{}",
                i,
                serde_json::to_string_pretty(member).unwrap()
            );
        }

        // CRITICAL ASSERTION: Expr CHOICE should have 2 members (Binary + Number)
        assert_eq!(
            members_array.len(),
            2,
            "CONTRACT VIOLATION: Expr should have 2 CHOICE members (Binary + Number), found {}.\n\
             This indicates the Binary variant is missing from grammar generation!",
            members_array.len()
        );

        // Check first member (should be Binary - a SEQ with 3 fields)
        let binary_member = &members_array[0];
        let binary_type = binary_member
            .get("type")
            .and_then(serde_json::Value::as_str);

        assert_eq!(
            binary_type,
            Some("SEQ"),
            "Binary variant should be inlined as SEQ, got: {:?}",
            binary_type
        );

        // Binary SEQ should have 3 members (Expr, Op, Expr)
        let binary_members = binary_member
            .get("members")
            .expect("No members in Binary SEQ");
        let binary_members_array = binary_members
            .as_array()
            .expect("Binary members not an array");

        assert_eq!(
            binary_members_array.len(),
            3,
            "Binary SEQ should have 3 members (Expr, Op, Expr), found {}",
            binary_members_array.len()
        );

        // Check second member (should be Number - a PATTERN)
        let number_member = &members_array[1];
        let number_type = number_member
            .get("type")
            .and_then(serde_json::Value::as_str);

        assert_eq!(
            number_type,
            Some("PATTERN"),
            "Number variant should be inlined as PATTERN, got: {:?}",
            number_type
        );

        debug_trace!("\n✅ TEST PASSED: Binary variant generates correctly!\n");
    }

    #[test]
    fn single_field_non_leaf_variants_preserve_identity_for_reduce_reduce() {
        let m = if let syn::Item::Mod(m) = parse_quote! {
            #[adze::grammar("reduce_reduce")]
            pub mod grammar {
                #[adze::language]
                pub enum Choice {
                    FromA(FromA),
                    FromB(FromB),
                }

                pub struct FromA(#[adze::leaf(text = "x")] ());

                pub struct FromB(#[adze::leaf(text = "x")] ());
            }
        } {
            m
        } else {
            panic!("Failed to parse test module")
        };

        let grammar = generate_grammar(&m).expect("Failed to generate grammar");
        let rules = grammar["rules"].as_object().expect("rules object");
        let choice = rules.get("Choice").expect("Choice rule");
        let members = choice["members"].as_array().expect("Choice members");

        let member_names: Vec<_> = members
            .iter()
            .map(|member| member["name"].as_str().expect("symbol member"))
            .collect();

        assert_eq!(
            member_names,
            ["Choice_FromA", "Choice_FromB"],
            "single-field non-leaf variants must keep wrapper symbols so \
             generated reduce/reduce conflicts survive table generation"
        );
        assert!(
            rules.contains_key("Choice_FromA"),
            "Choice_FromA wrapper rule should be generated"
        );
        assert!(
            rules.contains_key("Choice_FromB"),
            "Choice_FromB wrapper rule should be generated"
        );

        generate_parser_for_grammar(
            &serde_json::to_string(&grammar).unwrap(),
            GENERATED_SEMANTIC_VERSION,
        )
        .unwrap();
    }

    #[cfg(feature = "build_parsers")]
    #[test]
    fn test_emit_artifacts_functionality() {
        use std::env;
        use std::path::Path;

        // Set up test environment
        let original_target = env::var("TARGET").ok();
        let original_out_dir = env::var("OUT_DIR").ok();
        let original_emit = env::var("ADZE_EMIT_ARTIFACTS").ok();
        let original_opt_level = env::var("OPT_LEVEL").ok();
        let original_host = env::var("HOST").ok();
        let original_profile = env::var("PROFILE").ok();

        // Set required environment variables for the current platform
        let target = if cfg!(target_os = "windows") {
            "x86_64-pc-windows-msvc"
        } else if cfg!(target_os = "macos") {
            "x86_64-apple-darwin"
        } else {
            "x86_64-unknown-linux-gnu"
        };

        unsafe {
            env::set_var("TARGET", target);
            env::set_var("OPT_LEVEL", "0");
            env::set_var("HOST", target);
            env::set_var("PROFILE", "debug");
            env::set_var("ADZE_EMIT_ARTIFACTS", "true");
        }

        let test_dir = "./test_emit_artifacts_output";
        std::fs::create_dir_all(test_dir).unwrap();
        unsafe {
            env::set_var("OUT_DIR", test_dir);
        }

        // Create a simple test grammar file
        let test_grammar = r#"
#[adze::grammar("test_emit")]
mod grammar {
    #[adze::language]
    pub enum Expression {
        Number(
            #[adze::leaf(pattern = r"\d+", transform = |v: &str| v.parse::<i32>().unwrap())]
            i32
        ),
    }
}
"#;

        let grammar_file = "test_emit_grammar.rs";
        std::fs::write(grammar_file, test_grammar).unwrap();

        // Test that build_parsers doesn't panic with ADZE_EMIT_ARTIFACTS=true
        let result = std::panic::catch_unwind(|| {
            super::build_parsers(Path::new(grammar_file));
        });

        // Clean up
        let _ = std::fs::remove_file(grammar_file);
        let _ = std::fs::remove_dir_all(test_dir);

        // Restore original environment variables
        unsafe {
            match original_target {
                Some(val) => env::set_var("TARGET", val),
                None => env::remove_var("TARGET"),
            }
        }
        unsafe {
            match original_out_dir {
                Some(val) => env::set_var("OUT_DIR", val),
                None => env::remove_var("OUT_DIR"),
            }
        }
        unsafe {
            match original_emit {
                Some(val) => env::set_var("ADZE_EMIT_ARTIFACTS", val),
                None => env::remove_var("ADZE_EMIT_ARTIFACTS"),
            }
        }
        unsafe {
            match original_opt_level {
                Some(val) => env::set_var("OPT_LEVEL", val),
                None => env::remove_var("OPT_LEVEL"),
            }
        }
        unsafe {
            match original_host {
                Some(val) => env::set_var("HOST", val),
                None => env::remove_var("HOST"),
            }
        }
        unsafe {
            match original_profile {
                Some(val) => env::set_var("PROFILE", val),
                None => env::remove_var("PROFILE"),
            }
        }

        // Assert that the function completed successfully
        assert!(
            result.is_ok(),
            "build_parsers should not panic with ADZE_EMIT_ARTIFACTS=true"
        );
    }
}

#[cfg(all(test, feature = "build_parsers"))]
mod traced_failure_tests {
    use super::*;

    #[test]
    fn test_expansion_failure_preserves_loaded_external_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let external = dir.path().join("external");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&external).unwrap();
        let root = source.join("root.rs");
        let child = external.join("child.rs");
        std::fs::write(&root, "#[path = \"../external/child.rs\"] mod child;").unwrap();
        std::fs::write(
            &child,
            r#"#[adze::grammar("failure")]
            mod grammar { #[adze::language] pub struct Word {} }"#,
        )
        .unwrap();
        let mut watched = false;
        let error = pure_rust_builder::build_parser_for_crate_with_inputs(
            &root,
            BuildOptions::default(),
            pure_rust_builder::ScannerBuild::Scanner,
            |inputs| {
                assert!(!inputs.incomplete);
                assert!(inputs.files.contains(&root));
                assert!(
                    inputs
                        .files
                        .iter()
                        .any(|path| path.canonicalize().ok() == child.canonicalize().ok())
                );
                assert!(
                    inputs
                        .directories
                        .iter()
                        .any(|path| path.canonicalize().ok() == external.canonicalize().ok())
                );
                watched = true;
                Ok(())
            },
            |_| {},
        )
        .unwrap_err();
        assert!(watched);
        assert!(
            matches!(error.downcast_ref::<ToolError>(),
                Some(ToolError::StructHasNoFields { name }) if name == "Word"
            ),
            "actual expansion error: {error:#}"
        );
    }

    #[test]
    fn test_failed_root_load_retains_attempt_and_requires_revalidation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("absent.rs");
        let traced = load_grammar_file_with_inputs(&root);
        assert!(matches!(traced.file, Err(ToolError::Io(_))));
        assert!(traced.inputs.files.contains(&root));
        assert!(traced.inputs.directories.contains(dir.path()));
        assert!(traced.inputs.incomplete);
    }
}
