// Proc-macro crate is safe code only
#![forbid(unsafe_code)]
#![cfg_attr(feature = "strict_docs", deny(missing_docs))]
#![cfg_attr(not(feature = "strict_docs"), allow(missing_docs))]

//! Define a grammar with attributes on ordinary Rust types.
//!
//! Use these attributes through the `adze` crate. Start with `adze init calc`
//! and append any of the complete modules below to `calc/src/lib.rs`, after
//! `pub use grammar_file::grammar;`. Keep the original grammar in
//! `src/grammar.rs`. Run `cargo test` from `calc` to build the parsers and run
//! the starter tests. Call the added module's `parse` function in your own tests.
//!
//! These examples require the grammar crate's `build.rs`. The quickstart checks
//! compile and run the examples outside Rustdoc.
//!
//! - [Expressions](macro@grammar) use an enum, operator levels and checked numbers.
//! - [Lists](macro@delimited) use a struct with a repeated field and local state.
//! - [Keywords](macro@word) distinguish a keyword from a longer identifier.

use quote::ToTokens;
use syn::{ItemMod, parse_macro_input};

mod errors;
mod expansion;
use expansion::*;

#[proc_macro_attribute]
/// Select the type returned by the generated parser.
///
/// Mark exactly one struct or enum inside each [grammar module](macro@grammar).
/// A struct describes a sequence of fields, as in the [list example](macro@delimited).
/// An enum describes alternatives, as in the [expression example](macro@grammar).
pub fn language(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Allow the parser to skip this rule between tokens.
///
/// A typical extra is whitespace. The [expression example](macro@grammar) accepts
/// both `8-3` and `8 - 3` with the same typed result. Match at least one character
/// so the scanner can always advance.
pub fn extra(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Match a token with exactly one of `text` (a literal) or `pattern` (a regular expression).
///
/// Use a literal for punctuation such as `#[adze::leaf(text = "-")] ()`.
/// A unit variant can carry its own attribute, like `Pi` in the
/// [expression example](macro@grammar). For a single-field tuple variant,
/// put the attribute on the variant or its field, once.
///
/// Choose the conversion based on the input.
///
/// - `transform` returns a value directly. The [keyword example](macro@word)
///   copies a matched name into a `String`.
/// - `try_transform` returns a `Result<T, E>`. Parsing `1 - 65536` with the
///   [expression grammar](macro@grammar) reports a conversion error at
///   bytes `4..9` because `65536` exceeds `u16::MAX`.
///
/// Keep the matcher and conversion in the same attribute. Using both conversions,
/// repeating a parameter or misspelling one causes a compile-time error.
pub fn leaf(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Initialize a field without consuming input.
///
/// Pass the expression to use as its initial value, for example
/// `#[adze::skip(false)]` on the `visited` flag in the [list example](macro@delimited).
pub fn skip(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Assign a precedence level without choosing a direction for equal levels.
///
/// Higher levels bind more tightly. In the [expression grammar](macro@grammar)
/// the prefix `~` binds before `^`, so `~pi^2` means `(~pi)^2`.
/// Levels go up to 32767. To specify how an operator chains, use
/// [left](macro@prec_left) or [right](macro@prec_right) associativity.
pub fn prec(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Group operators at this precedence level from the left.
///
/// Apply the attribute to the variant containing the operator token and its
/// operands. In the [expression grammar](macro@grammar), `8 - 3 - 1`
/// produces the tree for `(8 - 3) - 1`.
pub fn prec_left(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Group operators at this precedence level from the right.
///
/// In the [expression grammar](macro@grammar), `2^3^4` produces the tree for
/// `2^(3^4)`. The level on `Pow` is higher than the one on `Sub`, so `^`
/// also binds before `-`.
pub fn prec_right(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Score a rule for choosing between complete readings of ambiguous input.
///
/// Unlike [`prec`](macro@prec), this does not remove a choice when the parser
/// is generated. The GLR parser keeps every reading and selects the tree whose
/// rules have the highest total. The score can be from -128 to 127, and a rule
/// without one counts as zero. A rule takes either a score or one of the other
/// precedence attributes.
///
/// Here `a * b;` can declare `b` as a pointer or multiply two values. With the
/// `glr` feature, `statements::parse("a * b;")` returns `Declare`.
///
/// ```rust,ignore
/// #[adze::grammar("statements")]
/// pub mod statements {
///     #[adze::language]
///     pub enum Statement {
///         #[adze::prec_dynamic(1)]
///         Declare(Name, #[adze::leaf(text = "*")] (), Name, #[adze::leaf(text = ";")] ()),
///         Multiply(Value, #[adze::leaf(text = "*")] (), Value, #[adze::leaf(text = ";")] ()),
///     }
///
///     pub struct Name(#[adze::leaf(pattern = r"[a-z]+")] pub String);
///     pub struct Value(pub Name);
///
///     #[adze::extra]
///     struct Whitespace(#[adze::leaf(pattern = r"\s")] ());
/// }
/// ```
pub fn prec_dynamic(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Parse a separator between elements of a `Vec<T>` field.
///
/// Give the separator as a type, optionally annotated with [`leaf`](macro@leaf).
/// Here a literal comma separates numbers. Use [`repeat`](macro@repeat) to
/// require at least one number. `readings::parse("9,0,42")` returns a series
/// with the numbers in that order and `visited` set to `false`. An empty
/// string or a trailing comma fails.
///
/// Add `trailing = true` after the separator to accept one more after the
/// last element, as in `9,0,42,`. The list has the same elements either way.
/// A lone or doubled separator still fails.
///
/// ```rust,ignore
/// #[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]
/// ```
///
/// ```rust,ignore
/// #[adze::grammar("readings")]
/// pub mod readings {
///     #[adze::language]
///     #[derive(Debug, PartialEq, Eq)]
///     pub struct Series {
///         #[adze::repeat(non_empty = true)]
///         #[adze::delimited(#[adze::leaf(text = ",")] ())]
///         #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<u16>())]
///         pub numbers: Vec<u16>,
///         #[adze::skip(false)]
///         pub visited: bool,
///     }
/// }
/// ```
pub fn delimited(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

#[proc_macro_attribute]
/// Configure a repeated field.
///
/// Use `#[adze::repeat(non_empty = true)]` on a `Vec<T>` field to require
/// one or more items. The [list example](macro@delimited) combines this
/// with a separator and a checked conversion for each item.
pub fn repeat(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

/// Declare a token supplied by an external scanner.
///
/// A declaration such as `#[adze::external] pub struct Indent;` only names the
/// token. Name the scanner that recognizes it with
/// [`external_scanner`](macro@external_scanner).
/// For a literal or pattern, use [`leaf`](macro@leaf).
///
/// A rule with a field of this type requires the token. A token that no rule
/// uses, or one that is also marked [`extra`](macro@extra), can appear
/// between any other tokens.
#[proc_macro_attribute]
pub fn external(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

/// Name the Rust scanner for a grammar's [`external`](macro@external) tokens.
///
/// Experimental. Put a type alias in the grammar module. The type needs
/// `Default` and `adze::external_scanner::ExternalScanner`. Its `scan` gets one
/// `valid_symbols` entry per external token, in declaration order, and
/// `ScanResult::symbol` is an index into that slice.
///
/// ```rust,ignore
/// use adze::external_scanner::{ExternalScanner, Lexer, ScanResult};
///
/// /// Ends a line at a line break or at the end of the input.
/// #[derive(Default)]
/// pub struct LineEnds;
///
/// impl ExternalScanner for LineEnds {
///     fn scan(&mut self, lexer: &mut dyn Lexer, _valid: &[bool]) -> Option<ScanResult> {
///         let length = match lexer.lookahead() {
///             Some(b'\n') => 1,
///             Some(_) => return None,
///             None => 0,
///         };
///         Some(ScanResult { symbol: 0, length })
///     }
///
///     // This scanner remembers nothing between tokens.
///     fn serialize(&self, _buffer: &mut Vec<u8>) {}
///     fn deserialize(&mut self, _buffer: &[u8]) {}
/// }
///
/// #[adze::grammar("lines")]
/// pub mod lines {
///     #[adze::external_scanner]
///     type Scanner = super::LineEnds;
///
///     #[adze::external]
///     pub struct LineEnd;
///
///     #[adze::language]
///     pub struct Lines {
///         #[adze::repeat(non_empty = true)]
///         pub lines: Vec<Line>,
///     }
///
///     pub struct Line {
///         #[adze::leaf(pattern = r"[a-z]+", transform = |text| text.to_string())]
///         pub word: String,
///         pub end: LineEnd,
///     }
/// }
/// ```
///
/// Only the pure-Rust backend uses this scanner. A Tree-sitter backend needs
/// a C scanner in `src/scanner.c`.
#[proc_macro_attribute]
pub fn external_scanner(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    // A Tree-sitter build never reads the alias.
    let item = proc_macro2::TokenStream::from(item);
    quote::quote! { #[allow(dead_code)] #item }.into()
}

/// Mark the word token used to distinguish keywords from identifiers.
///
/// This example accepts lowercase ASCII letters and underscores in names.
/// `condition::parse("if iffy")` yields the name `iffy`. Parsing `ififfy`
/// fails because the keyword would end inside a word.
///
/// ```rust,ignore
/// #[adze::grammar("condition")]
/// pub mod condition {
///     #[adze::language]
///     #[derive(Debug, PartialEq, Eq)]
///     pub struct Condition {
///         #[adze::leaf(text = "if")]
///         _keyword: (),
///         #[adze::word]
///         #[adze::leaf(pattern = r"[a-z_]+", transform = |s| s.to_owned())]
///         pub name: String,
///     }
///
///     #[adze::extra]
///     pub struct Space {
///         #[adze::leaf(pattern = r"\s+")]
///         _space: (),
///     }
/// }
/// ```
#[proc_macro_attribute]
pub fn word(
    _attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    item
}

/// Generate a parser for a module.
///
/// Give each grammar a unique name. Mark one type with [`language`](macro@language)
/// to choose the entry point. Add the module to the `src/lib.rs` processed by
/// your grammar crate's build script.
///
/// For example, `operators::parse("8 - 3 - 1")` builds the tree for `(8 - 3) - 1`.
/// The `()` fields mark literal tokens. [`try_transform`](macro@leaf) converts the
/// matched text and reports overflow at the offending number.
///
/// ```rust,ignore
/// #[adze::grammar("operators")]
/// pub mod operators {
///     #[adze::language]
///     #[derive(Debug, PartialEq, Eq)]
///     pub enum Expr {
///         Number(
///             #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<u16>())]
///             u16,
///         ),
///         #[adze::leaf(text = "pi")]
///         Pi,
///         #[adze::prec_left(1)]
///         Sub(Box<Expr>, #[adze::leaf(text = "-")] (), Box<Expr>),
///         #[adze::prec_right(2)]
///         Pow(Box<Expr>, #[adze::leaf(text = "^")] (), Box<Expr>),
///         #[adze::prec(3)]
///         Invert(#[adze::leaf(text = "~")] (), Box<Expr>),
///     }
///
///     #[adze::extra]
///     pub struct Space {
///         #[adze::leaf(pattern = r"\s+")]
///         _space: (),
///     }
/// }
/// ```
#[proc_macro_attribute]
pub fn grammar(
    attr: proc_macro::TokenStream,
    input: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    let attr_tokens: proc_macro2::TokenStream = attr.into();
    let module: ItemMod = parse_macro_input!(input);
    let expanded = expand_grammar(syn::parse_quote! {
        #[adze::grammar[#attr_tokens]]
        #module
    })
    .map(ToTokens::into_token_stream)
    .unwrap_or_else(syn::Error::into_compile_error);
    proc_macro::TokenStream::from(expanded)
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::process::Command;

    use quote::ToTokens;
    use syn::{Result, parse_quote};
    use tempfile::tempdir;

    use super::expand_grammar;

    fn snapshot_name(base: &str) -> String {
        if cfg!(feature = "pure-rust") {
            format!("{base}__pure_rust")
        } else {
            base.to_owned()
        }
    }

    macro_rules! assert_feature_snapshot {
        ($name:literal, $expr:expr $(,)?) => {
            insta::assert_snapshot!(snapshot_name($name), $expr);
        };
    }

    fn rustfmt_code(code: &str) -> String {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("temp.rs");
        let mut file = File::create(file_path.clone()).unwrap();

        writeln!(file, "{code}").unwrap();
        drop(file);

        // A temporary file has no Cargo edition. Check the formatter exit
        // so a parse failure never looks like a one-line snapshot update.
        let output = Command::new("rustfmt")
            .args(["--edition", "2024"])
            .arg(&file_path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "rustfmt rejected the expansion: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let mut file = File::open(file_path).unwrap();
        let mut data = String::new();
        file.read_to_string(&mut data).unwrap();
        drop(file);
        dir.close().unwrap();
        data
    }

    #[test]
    fn enum_transformed_fields() -> Result<()> {
        assert_feature_snapshot!("enum_transformed_fields", rustfmt_code(
            &expand_grammar(parse_quote! {
                #[adze::grammar("test")]
                mod grammar {
                    #[adze::language]
                    pub enum Expression {
                        Number(
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse::<i32>().unwrap())]
                            i32
                        ),
                    }
                }
            })?
            .to_token_stream()
            .to_string()
        ));

        Ok(())
    }

    #[test]
    fn unit_struct_container_try_transform_selects_fallible_mode() -> Result<()> {
        // Witness for #1085: a unit struct carrying container-level
        // `#[adze::leaf(try_transform = ...)]` must select Fallible mode.
        let expanded = expand_grammar(parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                #[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<u32>())]
                pub struct BigDigit;
            }
        })?
        .to_token_stream()
        .to_string();
        assert!(
            expanded.contains("try_extract"),
            "container-level try_transform on a unit struct must select Fallible mode"
        );
        Ok(())
    }

    #[test]
    fn unit_variant_container_try_transform_selects_fallible_mode() -> Result<()> {
        // Witness for #1085: a unit variant carrying container-level
        // `#[adze::leaf(try_transform = ...)]` must select Fallible mode.
        let expanded = expand_grammar(parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub enum Digit {
                    #[adze::leaf(text = "9", try_transform = |v: &str| v.parse::<u32>())]
                    Nine,
                }
            }
        })?
        .to_token_stream()
        .to_string();
        assert!(
            expanded.contains("try_extract"),
            "container-level try_transform on a unit variant must select Fallible mode"
        );
        Ok(())
    }

    #[test]
    fn leaf_transform_and_try_transform_conflict_is_error() {
        let error = expand_grammar(parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub enum Expression {
                    Number(
                        #[adze::leaf(pattern = r"\d+", transform = |v| v.parse::<i32>().unwrap(), try_transform = |v| v.parse::<i32>())]
                        i32
                    ),
                }
            }
        })
        .expect_err("transform + try_transform must be rejected at expansion time");
        assert!(
            error.to_string().contains("cannot specify both"),
            "conflict error should name both attributes: {error}"
        );
    }

    #[test]
    fn enum_recursive() -> Result<()> {
        assert_feature_snapshot!(
            "enum_recursive",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub enum Expression {
                            Number(
                                #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                                i32
                            ),
                            Neg(
                                #[adze::leaf(text = "-")]
                                (),
                                Box<Expression>
                            ),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );

        Ok(())
    }

    #[test]
    fn enum_prec_left() -> Result<()> {
        assert_feature_snapshot!(
            "enum_prec_left",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub enum Expression {
                            Number(
                                #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                                i32
                            ),
                            #[adze::prec_left(1)]
                            Sub(
                                Box<Expression>,
                                #[adze::leaf(text = "-")]
                                (),
                                Box<Expression>
                            ),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );

        Ok(())
    }

    #[test]
    fn struct_extra() -> Result<()> {
        assert_feature_snapshot!("struct_extra", rustfmt_code(
            &expand_grammar(parse_quote! {
                #[adze::grammar("test")]
                mod grammar {
                    #[adze::language]
                    pub enum Expression {
                        Number(
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())] i32,
                        ),
                    }

                    #[adze::extra]
                    struct Whitespace {
                        #[adze::leaf(pattern = r"\s")]
                        _whitespace: (),
                    }
                }
            })?
            .to_token_stream()
            .to_string()
        ));

        Ok(())
    }

    #[test]
    fn grammar_unboxed_field() -> Result<()> {
        assert_feature_snapshot!("grammar_unboxed_field", rustfmt_code(
            &expand_grammar(parse_quote! {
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
            })?
            .to_token_stream()
            .to_string()
        ));

        Ok(())
    }

    #[test]
    fn struct_repeat() -> Result<()> {
        assert_feature_snapshot!(
            "struct_repeat",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct NumberList {
                            numbers: Vec<Number>,
                        }

                        pub struct Number {
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                            v: i32
                        }

                        #[adze::extra]
                        struct Whitespace {
                            #[adze::leaf(pattern = r"\s")]
                            _whitespace: (),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );

        Ok(())
    }

    #[test]
    fn struct_optional() -> Result<()> {
        assert_feature_snapshot!(
            "struct_optional",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct Language {
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                            v: Option<i32>,
                            t: Option<Number>,
                        }

                        pub struct Number {
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                            v: i32
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );

        Ok(())
    }

    #[test]
    fn enum_with_unamed_vector() -> Result<()> {
        assert_feature_snapshot!(
            "enum_with_unamed_vector",
            rustfmt_code(
                &expand_grammar(parse_quote! {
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
                })?
                .to_token_stream()
                .to_string()
            )
        );

        Ok(())
    }

    #[test]
    fn enum_with_named_field() -> Result<()> {
        assert_feature_snapshot!("enum_with_named_field", rustfmt_code(
            &expand_grammar(parse_quote! {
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
            })?
            .to_token_stream()
            .to_string()
        ));

        Ok(())
    }

    #[test]
    fn spanned_in_vec() -> Result<()> {
        assert_feature_snapshot!(
            "spanned_in_vec",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        use adze::Spanned;

                        #[adze::language]
                        pub struct NumberList {
                            numbers: Vec<Spanned<Number>>,
                        }

                        pub struct Number {
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                            v: i32
                        }

                        #[adze::extra]
                        struct Whitespace {
                            #[adze::leaf(pattern = r"\s")]
                            _whitespace: (),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );

        Ok(())
    }

    // === Error case tests ===

    #[test]
    fn error_grammar_missing_name() {
        let result = expand_grammar(parse_quote! {
            #[adze::grammar]
            mod grammar {
                #[adze::language]
                pub enum Expr {
                    Number(#[adze::leaf(pattern = r"\d+")] String),
                }
            }
        });
        let err = result.unwrap_err();
        assert!(
            err.to_string().contains("grammar name"),
            "Expected 'grammar name' error, got: {err}"
        );
    }

    #[test]
    fn error_grammar_non_string_name() {
        let result = expand_grammar(parse_quote! {
            #[adze::grammar(42)]
            mod grammar {
                #[adze::language]
                pub enum Expr {
                    Number(#[adze::leaf(pattern = r"\d+")] String),
                }
            }
        });
        let err = result.unwrap_err();
        assert!(
            err.to_string().contains("string literal"),
            "Expected 'string literal' error, got: {err}"
        );
    }

    #[test]
    fn error_grammar_missing_language_attr() {
        let result = expand_grammar(parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                pub enum Expr {
                    Number(#[adze::leaf(pattern = r"\d+")] String),
                }
            }
        });
        let err = result.unwrap_err();
        assert!(
            err.to_string().contains("adze::language"),
            "Expected 'adze::language' error, got: {err}"
        );
    }

    #[test]
    fn error_grammar_on_non_module() {
        // expand_grammar expects an ItemMod; using parse_quote with a module
        // that has no body simulates the semicolon-only module case
        let result = expand_grammar(parse_quote! {
            #[adze::grammar("test")]
            mod grammar;
        });
        let err = result.unwrap_err();
        assert!(
            err.to_string().contains("inline contents"),
            "Expected 'inline contents' error, got: {err}"
        );
    }

    // === Valid attribute variation tests ===

    #[test]
    fn enum_prec_right() -> Result<()> {
        assert_feature_snapshot!(
            "enum_prec_right",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub enum Expression {
                            Number(
                                #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                                i32
                            ),
                            #[adze::prec_right(1)]
                            Cons(
                                Box<Expression>,
                                #[adze::leaf(text = "::")]
                                (),
                                Box<Expression>
                            ),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn enum_prec_no_assoc() -> Result<()> {
        assert_feature_snapshot!(
            "enum_prec_no_assoc",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub enum Expression {
                            Number(
                                #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                                i32
                            ),
                            #[adze::prec(2)]
                            Compare(
                                Box<Expression>,
                                #[adze::leaf(text = "==")]
                                (),
                                Box<Expression>
                            ),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn struct_delimited_repeat() -> Result<()> {
        assert_feature_snapshot!(
            "struct_delimited_repeat",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct NumberList {
                            #[adze::delimited(
                                #[adze::leaf(text = ",")]
                                ()
                            )]
                            numbers: Vec<Number>,
                        }

                        pub struct Number {
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                            v: i32
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn struct_with_skip_field() -> Result<()> {
        assert_feature_snapshot!(
            "struct_with_skip_field",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct MyNode {
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                            value: i32,
                            #[adze::skip(false)]
                            visited: bool,
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn struct_repeat_non_empty() -> Result<()> {
        assert_feature_snapshot!(
            "struct_repeat_non_empty",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct NumberList {
                            #[adze::repeat(non_empty = true)]
                            numbers: Vec<Number>,
                        }

                        pub struct Number {
                            #[adze::leaf(pattern = r"\d+", transform = |v| v.parse().unwrap())]
                            v: i32
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn leaf_text_literal() -> Result<()> {
        assert_feature_snapshot!(
            "leaf_text_literal",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub enum Token {
                            #[adze::leaf(text = "+")]
                            Plus,
                            #[adze::leaf(text = "-")]
                            Minus,
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn leaf_pattern_only() -> Result<()> {
        assert_feature_snapshot!(
            "leaf_pattern_only",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct Identifier {
                            #[adze::leaf(pattern = r"[a-zA-Z_]\w*")]
                            name: String,
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn grammar_with_word_attr() -> Result<()> {
        assert_feature_snapshot!(
            "grammar_with_word_attr",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct Code {
                            ident: Identifier,
                        }

                        #[adze::word]
                        pub struct Identifier {
                            #[adze::leaf(pattern = r"[a-zA-Z_]\w*")]
                            name: String,
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn grammar_with_external_attr() -> Result<()> {
        assert_feature_snapshot!(
            "grammar_with_external_attr",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct Code {
                            #[adze::leaf(pattern = r"\w+")]
                            token: String,
                        }

                        #[adze::external]
                        struct IndentToken {
                            #[adze::leaf(pattern = r"\t+")]
                            _indent: (),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn enum_unit_variant_leaf() -> Result<()> {
        // Unit variants with leaf attributes are a special code path
        assert_feature_snapshot!(
            "enum_unit_variant_leaf",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub enum Keyword {
                            #[adze::leaf(text = "if")]
                            If,
                            #[adze::leaf(text = "else")]
                            Else,
                            #[adze::leaf(text = "while")]
                            While,
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn enum_variant_level_leaf_text() -> Result<()> {
        // Variant-level `#[adze::leaf(text = ...)]` on a single-field variant
        // must generate token-kind discrimination between sibling variants
        // (issue #1107), not an unreachable `BoolExpr_Literal` rule check.
        assert_feature_snapshot!(
            "enum_variant_level_leaf_text",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub enum BoolExpr {
                            #[adze::leaf(text = "true", transform = |_| true)]
                            Literal(bool),
                            #[adze::leaf(text = "false", transform = |_| false)]
                            LiteralFalse(bool),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }

    #[test]
    fn multiple_extra_types() -> Result<()> {
        assert_feature_snapshot!(
            "multiple_extra_types",
            rustfmt_code(
                &expand_grammar(parse_quote! {
                    #[adze::grammar("test")]
                    mod grammar {
                        #[adze::language]
                        pub struct Code {
                            #[adze::leaf(pattern = r"\w+")]
                            token: String,
                        }

                        #[adze::extra]
                        struct Whitespace {
                            #[adze::leaf(pattern = r"\s")]
                            _ws: (),
                        }

                        #[adze::extra]
                        struct Comment {
                            #[adze::leaf(pattern = r"//[^\n]*")]
                            _comment: (),
                        }
                    }
                })?
                .to_token_stream()
                .to_string()
            )
        );
        Ok(())
    }
}
