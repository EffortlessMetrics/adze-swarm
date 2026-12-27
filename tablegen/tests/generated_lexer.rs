//! Characterization tests for mode-aware non-destructive generated lexer (#926).

use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::builder::GrammarBuilder;
use adze_ir::{Grammar, LexicalMetadata, SymbolId};
use adze_tablegen::lexer_gen::{generate_lexer, generate_lexer_with_table};
use std::collections::BTreeMap;

fn build_table(grammar: &Grammar) -> adze_glr_core::ParseTable {
    let mut working = grammar.clone();
    let first_follow = FirstFollowSets::compute_normalized(&mut working).expect("FIRST/FOLLOW");
    build_lr1_automaton(&working, &first_follow).expect("LR(1)")
}

fn codegen(grammar: &Grammar, table: Option<&adze_glr_core::ParseTable>) -> String {
    let symbol_to_index: BTreeMap<SymbolId, usize> = grammar
        .tokens
        .keys()
        .enumerate()
        .map(|(idx, id)| (*id, idx + 1))
        .collect();
    generate_lexer_with_table(grammar, &symbol_to_index, table).to_string()
}

#[test]
fn generated_lexer_uses_non_destructive_byte_peek() {
    let grammar = GrammarBuilder::new("peek")
        .token("if_kw", "if")
        .token("in_kw", "in")
        .rule("S", vec!["if_kw"])
        .start("S")
        .build();
    let code = codegen(&grammar, None);
    assert!(code.contains("lexer_byte_at_rel"), "non-destructive peek");
    assert!(code.contains("lexer_set_pos"), "commit cursor once");
    assert!(
        !code.contains("advance)(lexer"),
        "no destructive advance in candidates"
    );
}

#[test]
fn generated_run_matchers_have_no_constant_conditions() {
    // Clippy denies `!false || ..` by default and warns about the others.
    // This code is compiled as part of the user's crate. The tokens select
    // an optional run, a required run and an optional fraction.
    let grammar = GrammarBuilder::new("runs")
        .token("comment", r"//[^\r\n]*")
        .token("prefixed", r"x[0-9]+")
        .token("fraction", r"\d+(?:\.\d+)?")
        .rule("S", vec!["comment", "prefixed", "fraction"])
        .start("S")
        .build();
    let code = codegen(&grammar, None);
    assert!(code.contains("run_limit"), "a run matcher was selected");
    assert!(
        code.contains("(pos > start) . then_some (pos)"),
        "a required run was selected"
    );
    for constant in ["! false", "! true", "!= true", "!= false"] {
        assert!(!code.contains(constant), "{constant} in {code}");
    }
}

#[test]
fn generated_lexer_maximal_munch_emits_both_eq_candidates() {
    let grammar = GrammarBuilder::new("eq")
        .token("assign", "=")
        .token("eq_eq", "==")
        .rule("S", vec!["assign", "eq_eq"])
        .start("S")
        .build();
    let code = codegen(&grammar, None);
    assert!(code.contains("better_match"), "maximal-munch selector");
    assert!(code.contains("61u32"), "'=' byte check");
    assert!(
        code.matches("61u32").count() >= 2,
        "'==' uses two byte checks"
    );
}

#[test]
fn generated_lexer_enforces_lex_mode_dispatch() {
    let grammar = GrammarBuilder::new("modes")
        .token("a", "a")
        .token("b", "b")
        .rule("S", vec!["a", "b"])
        .start("S")
        .build();
    let table = build_table(&grammar);
    let code = codegen(&grammar, Some(&table));
    assert!(
        code.contains("lex_mode") && code.contains("lex_state"),
        "generated lexer must read lex_mode; code snippet: {}",
        &code[code.find("lexer_fn").unwrap_or(0)
            ..code.len().min(code.find("lexer_fn").unwrap_or(0) + 400)]
    );
}

#[test]
fn generated_lexer_keyword_and_word_token_both_register_candidates() {
    let mut grammar = GrammarBuilder::new("word")
        .token("identifier", "[a-zA-Z_][a-zA-Z0-9_]*")
        .token("if_kw", "if")
        .rule("S", vec!["identifier"])
        .start("S")
        .build();
    let ident = grammar
        .tokens
        .iter()
        .find(|(_, token)| token.name == "identifier")
        .map(|(id, _)| *id)
        .expect("identifier");
    grammar.word_token = Some(ident);
    grammar.set_lexical_metadata(
        ident,
        LexicalMetadata {
            lexical_priority: 0,
            immediate: false,
        },
    );
    let if_id = grammar
        .tokens
        .iter()
        .find(|(_, token)| token.name == "if_kw")
        .map(|(id, _)| *id)
        .expect("if");
    grammar.set_lexical_metadata(
        if_id,
        LexicalMetadata {
            lexical_priority: 1,
            immediate: false,
        },
    );

    let code = codegen(&grammar, None);
    assert!(code.contains("is_identifier_start"), "word-token pattern");
    assert!(code.contains("is_word_char"), "identifier continuation");
    assert!(code.contains("better_match"), "priority tie-break");
}

#[test]
fn test_generated_lexer_uses_literal_lengths_without_a_word_rule() {
    let grammar = GrammarBuilder::new("keyword_lengths")
        .token("keyword", "true")
        .token("longer", "truer")
        .token("underscore", "my_kw")
        .token("separator", ";")
        .rule("S", vec!["keyword", "separator"])
        .start("S")
        .build();
    run_generated_lexer_control(
        &grammar,
        None,
        r###"
fn main() {
    for input in ["true", "true;", "true😀", "true\u{a0}", "truex", "true9", "true_"] {
        check(input, Some((1, 4)));
    }
    check("truerx", Some((2, 5)));
    check("my_kwx", Some((3, 5)));
    check(";", Some((4, 1)));
    check("tru", None);
}
"###,
    );
}

#[test]
fn test_declared_word_only_delimits_text_in_keyword_mode() {
    // Both "if" and "iffy" are text tokens. The single-character /a/
    // regex also lowers to literal byte checks but retains regex semantics.
    let grammar = GrammarBuilder::new("word_boundary")
        .token("keyword", "if")
        .token("long_keyword", "iffy")
        .token("letter", "/a/")
        .token("name", "[a-z_][a-z0-9_]*")
        .word_token("name")
        .rule("S", vec!["keyword", "name"])
        .rule("S", vec!["long_keyword", "name"])
        .rule("S", vec!["letter", "name"])
        .start("S")
        .build();
    let table = build_table(&grammar);
    run_generated_lexer_control(
        &grammar,
        Some(&table),
        r###"
fn main() {
    check("if", Some((1, 2)));
    check("ifλ", Some((1, 2)));
    check("iffy", Some((2, 4)));
    check("iffy_", None);
    check("if9", None);
    check("ifx", None);
    check("abc", Some((3, 1)));
    check("name", None);
}
"###,
    );
}

#[test]
fn test_tokens_shared_by_modes_compete_with_the_tokens_of_one_mode() {
    // The first mode accepts both keywords, which later modes also accept, and
    // a letter and a longer text that no other mode accepts.
    let grammar = GrammarBuilder::new("shared_tokens")
        .token("keyword", "if")
        .token("long_keyword", "iffy")
        .token("letter", "/[a-z]/")
        .token("longest", "iffy!")
        .token("comma", ",")
        .token("name", "[a-z_][a-z0-9_]*")
        .word_token("name")
        .rule("S", vec!["keyword", "comma", "keyword"])
        .rule("S", vec!["long_keyword", "comma", "long_keyword"])
        .rule("S", vec!["letter", "name"])
        .rule("S", vec!["longest", "name"])
        .start("S")
        .build();
    let table = build_table(&grammar);
    let code = codegen(&grammar, Some(&table));
    for (symbol, shared) in [(1, true), (2, true), (3, false), (4, false)] {
        assert_eq!(
            code.contains(&format!("fn match_token_{symbol} ")),
            shared,
            "symbol {symbol}"
        );
    }
    run_generated_lexer_control(
        &grammar,
        Some(&table),
        r###"
fn main() {
    check("if", Some((1, 2)));
    check("if,", Some((1, 2)));
    check("iffy", Some((2, 4)));
    check("iffy!", Some((4, 5)));
    check("i", Some((3, 1)));
    // The word check refuses both keywords, but not the letter.
    check("ifx", Some((3, 1)));
    check("iffyx", Some((3, 1)));
    check("9", None);
}
"###,
    );
}

#[test]
fn test_declared_fraction_needs_a_complete_match_to_block_a_literal() {
    for (pattern, control) in [
        (
            r"[0-9]+\.[0-9]+",
            r#"fn main() {
                check("123456", Some((1, 2)));
                check("123456.", Some((1, 2)));
                check("123456.7", None);
            }"#,
        ),
        (
            r"[0-9]+(\.[0-9]+)?",
            r#"fn main() {
                check("12.", Some((1, 2)));
                check("12.3", None);
                check("123456", None);
            }"#,
        ),
    ] {
        let grammar = GrammarBuilder::new("fraction_boundary")
            .token("literal", "12")
            .token("number", pattern)
            .word_token("number")
            .rule("S", vec!["literal", "number"])
            .start("S")
            .build();
        // In the first mode only the literal can be shifted.
        run_generated_lexer_control(&grammar, Some(&build_table(&grammar)), control);
        // With both candidates eligible the winner must consume the full number.
        run_generated_lexer_control(
            &grammar,
            None,
            r#"fn main() { check("123456.789;", Some((2, 10))); }"#,
        );
    }
}

#[test]
fn generated_lexer_duplicate_patterns_keep_distinct_symbols() {
    use adze_ir::{Grammar, Token, TokenPattern};
    let mut grammar = Grammar::new("dup".to_string());
    grammar.tokens.insert(
        SymbolId(1),
        Token {
            name: "plus_a".to_string(),
            pattern: TokenPattern::String("+".into()),
            fragile: false,
        },
    );
    grammar.tokens.insert(
        SymbolId(2),
        Token {
            name: "plus_b".to_string(),
            pattern: TokenPattern::String("+".into()),
            fragile: false,
        },
    );
    let map = BTreeMap::from([(SymbolId(1), 1usize), (SymbolId(2), 2usize)]);
    let code = generate_lexer_with_table(&grammar, &map, None).to_string();
    assert!(
        code.matches("better_match").count() >= 2,
        "duplicate literals should register distinct candidates"
    );
}

#[test]
fn legacy_generate_lexer_entry_still_available() {
    let grammar = GrammarBuilder::new("legacy")
        .token("x", "x")
        .rule("S", vec!["x"])
        .start("S")
        .build();
    let map = BTreeMap::from([(SymbolId(1), 1usize)]);
    let code = generate_lexer(&grammar, &map).to_string();
    assert!(code.contains("lexer_fn"));
}

#[test]
fn test_generated_lexer_executes_config_numeric_whitespace_and_comment_patterns() {
    use adze_ir::{Token, TokenPattern};

    let mut grammar = Grammar::new("config_lexical_subset".to_string());
    for (id, name, pattern) in [
        (1, "number", r"[0-9]+"),
        (2, "space", r"[ \t\r\n]+"),
        (3, "comment", r"#[^\r\n]*"),
    ] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: name.to_owned(),
                pattern: TokenPattern::Regex(pattern.to_owned()),
                fragile: false,
            },
        );
    }
    run_generated_lexer_control(
        &grammar,
        None,
        r###"
fn main() {
    check("0", Some((1, 1)));
    check("65535;", Some((1, 5)));
    check("-1", None);
    check("١", None);
    check(" \t\r\nx", Some((2, 4)));
    check("\u{000b}", None);
    check("\u{000c}", None);
    check("#", Some((3, 1)));
    check("# café λ\r\nnext", Some((3, "# café λ".len())));
    check("##\n", Some((3, 2)));
    check("# no final newline", Some((3, 18)));
    check("# before\0after\n", Some((3, "# before\0after".len())));
    check("x#", None);
}
"###,
    );
}

#[test]
fn test_generated_lexer_executes_single_lowercase_and_preserves_lowercase_plus() {
    use adze_ir::{Token, TokenPattern};

    let mut grammar = Grammar::new("single_lowercase".to_string());
    grammar.tokens.insert(
        SymbolId(1),
        Token {
            name: "letter".to_owned(),
            pattern: TokenPattern::Regex(r"[a-z]".to_owned()),
            fragile: false,
        },
    );
    run_generated_lexer_control(
        &grammar,
        None,
        r###"
fn main() {
    check("", None);
    for byte in 0u8..=127 {
        let input = char::from(byte).to_string();
        let expected = (b'a'..=b'z').contains(&byte).then_some((1, 1));
        check(&input, expected);
    }
    check("abcdefghijklmnopqrstuvwxyz", Some((1, 1)));
    check("abc]", Some((1, 1)));
    check("za", Some((1, 1)));
    check("aé", Some((1, 1)));
    check("a\0", Some((1, 1)));
    check("éa", None);
    check("λ", None);
    check("١", None);
}
"###,
    );

    grammar
        .tokens
        .get_mut(&SymbolId(1))
        .expect("letter")
        .pattern = TokenPattern::Regex(r"[a-z]+".to_owned());
    run_generated_lexer_control(
        &grammar,
        None,
        r###"
fn main() {
    check("", None);
    for byte in 0u8..=127 {
        let input = char::from(byte).to_string();
        let expected = (b'a'..=b'z').contains(&byte).then_some((1, 1));
        check(&input, expected);
    }
    check("abcdefghijklmnopqrstuvwxyz", Some((1, 26)));
    check("abc]", Some((1, 3)));
    check("za", Some((1, 2)));
    check("aé", Some((1, 1)));
    check("a\0", Some((1, 1)));
    check("éa", None);
    check("λ", None);
    check("١", None);
}
"###,
    );
}

/// Text past the reported lookahead must never change a token. Incremental
/// parsing keeps tokens on the strength of that report.
#[test]
fn test_reported_lookahead_covers_everything_that_decides_a_token() {
    // Each pattern with the pieces its inputs are built from.
    let cases: &[(&str, &[&str])] = &[
        (r"/\*[^*]*\*+(?:[^/*][^*]*\*+)*/", &["/", "*", "a"]),
        (r"\d+(?:\.\d+)?", &["1", ".", "a"]),
        (r"\d+\.\d+", &["1", ".", "a"]),
        (r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?", &["1", ".", "e", "+"]),
        (r"\d+", &["1", "a", "."]),
        (r"\w+", &["a", "1", "é", "."]),
        (r"[a-z]", &["a", "1"]),
        (r"[a-z]+", &["a", "1", "é"]),
        (r"[a-z_]+", &["a", "_", "1"]),
        (r"[a-z][a-z0-9]*", &["a", "1", "_"]),
        (r"[a-zA-Z0-9]", &["a", "1", "_"]),
        (r"[a-zA-Z_][a-zA-Z0-9_]*", &["a", "1", "é"]),
        (r"[a-zA-Z_$][a-zA-Z0-9_$]*", &["a", "1", "$", "é"]),
        (
            r"[\p{XID_Start}_][\p{XID_Continue}_]*",
            &["a", "é", "1", "."],
        ),
        (r"[-+*/]", &["-", "a"]),
        (r"\s", &[" ", "\n", "a"]),
        (r"\s+", &[" ", "\n", "a"]),
        (r"[ \t]+", &[" ", "\n", "a"]),
        (r#""[^"]*""#, &["\"", "a", "é"]),
        (r#""[^"]*"|'[^']*'"#, &["\"", "'", "a"]),
        (r"'([^'\\]|\\.)*'", &["'", "\\", "a", "\n"]),
        (r"#[^\r\n]*", &["#", "a", "\n"]),
        (r"[^\r\n]+", &["a", "é", "\n"]),
        (r"[0-9a-f]+", &["1", "a", "z"]),
        (r"//[^\n]*", &["/", "a", "é", "\n"]),
        (r"\$[a-z]+", &["$", "a", "1"]),
        (r"true|false", &["t", "rue", "false", "f"]),
        (r"[^\n]", &["a", "é", "\n"]),
        // Compiled to byte tables.
        (r"/\*.*?\*/", &["/", "*", "a", "\n"]),
        (r"[a-z]+(-[a-z]+)*", &["a", "-", "1"]),
        (r"\d+[a-z]*", &["1", "a", "."]),
        (r"\d{2}-\d{2}", &["1", "-", "a"]),
        (r"(a|ab)(c|bcd)", &["a", "b", "c", "d"]),
        (r"a+?b*", &["a", "b", "c"]),
        (r"\p{L}+", &["a", "é", "1"]),
        (r"[a-z]+[?!]?", &["a", "?", "1"]),
    ];
    let mut modules = String::new();
    let mut calls = String::new();
    for (index, (pattern, pieces)) in cases.iter().enumerate() {
        // Literals of two lengths also exercise the early stops of a run.
        let mut grammar = GrammarBuilder::new("reach")
            .token("pattern", &format!("/{pattern}/"))
            .token("short", "a1")
            .token("long", "/a*")
            .rule("S", vec!["pattern", "short", "long"])
            .start("S")
            .build();
        for token in grammar.tokens.values_mut() {
            if token.name == "pattern" {
                token.pattern = adze_ir::TokenPattern::Regex((*pattern).to_string());
            }
        }
        let code = codegen(&grammar, None);
        modules += &format!(
            "mod p{index} {{ use super::adze; {code} pub fn run(p: *mut std::ffi::c_void) -> bool {{ unsafe {{ lexer_fn(p, adze::pure_parser::TSLexState {{ lex_state: 0 }}) }} }} }}\n"
        );
        calls += &format!("    explore({pattern:?}, &{pieces:?}, p{index}::run);\n");
    }
    let control = r###"
type Token = Option<(u16, usize)>;
fn lex(input: &[u8], run: fn(*mut std::ffi::c_void) -> bool) -> (Token, usize) {
    let mut backing = Backing { input, pos: 0 };
    let mut lexer = adze::lex::TsLexer {
        data: &mut backing as *mut _ as *mut std::ffi::c_void,
        result_symbol: u16::MAX,
        mark_end,
    };
    let matched = run(&mut lexer as *mut _ as *mut std::ffi::c_void);
    let furthest = adze::lex::FURTHEST.get();
    // The same rule as `adze::lex::lookahead::settled`.
    let read = furthest.max(backing.pos + 1);
    let settled = if read >= input.len() { input.len() + 1 } else { read };
    (matched.then_some((lexer.result_symbol, backing.pos)), settled)
}
fn explore(pattern: &str, pieces: &[&str], run: fn(*mut std::ffi::c_void) -> bool) {
    let mut inputs = vec![String::new()];
    let mut from = 0;
    for _ in 0..7 {
        let end = inputs.len();
        for index in from..end {
            for piece in pieces {
                inputs.push(format!("{}{piece}", inputs[index]));
            }
        }
        from = end;
    }
    // What each prefix alone was said to decide.
    let mut decided = std::collections::HashMap::<&[u8], (Token, &str)>::new();
    for input in &inputs {
        let (token, settled) = lex(input.as_bytes(), run);
        if settled < input.len() {
            decided.entry(&input.as_bytes()[..settled]).or_insert((token, input));
        }
    }
    let mut matches = 0;
    for input in &inputs {
        let (token, _) = lex(input.as_bytes(), run);
        matches += usize::from(token.is_some());
        for end in 0..=input.len() {
            if let Some((expected, source)) = decided.get(&input.as_bytes()[..end]) {
                assert_eq!(token, *expected, "{pattern}: {source:?} -> {input:?}");
            }
        }
    }
    assert!(matches > 0 && !decided.is_empty(), "{pattern}");
}
"###;
    run_program(
        &modules,
        &format!("{control}\nfn main() {{\n{calls}}}\n"),
        "text past the reported lookahead changed a token",
    );
}

fn run_generated_lexer_control(
    grammar: &Grammar,
    table: Option<&adze_glr_core::ParseTable>,
    control: &str,
) {
    let check = r###"
fn check(input: &str, expected: Option<(u16, usize)>) {
    let mut backing = Backing { input: input.as_bytes(), pos: 0 };
    let mut lexer = adze::lex::TsLexer {
        data: &mut backing as *mut _ as *mut std::ffi::c_void,
        result_symbol: u16::MAX,
        mark_end,
    };
    let matched = unsafe { lexer_fn(&mut lexer as *mut _ as *mut std::ffi::c_void,
        adze::pure_parser::TSLexState { lex_state: 0 }) };
    assert_eq!(matched, expected.is_some(), "input {input:?}");
    if let Some((symbol, length)) = expected {
        assert_eq!((lexer.result_symbol, backing.pos), (symbol, length), "input {input:?}");
    } else {
        assert_eq!(backing.pos, 0, "failed candidates must not consume input {input:?}");
    }
}
"###;
    run_program(
        &codegen(grammar, table),
        &[check, control].concat(),
        "generated lexer must honor exact byte spans",
    );
}

fn run_program(generated: &str, control: &str, failure: &str) {
    use std::process::Command;

    // Compile and execute the emitted matcher. The minimal callback ABI below
    // provides the same repr(C) input-slice/position backing as the runtime.
    let source = [
        r###"
mod adze {
    pub mod pure_parser { pub struct TSLexState { pub lex_state: u16 } }
    pub mod lex {
        thread_local! { pub static FURTHEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
        pub fn report_lookahead(furthest: usize) { FURTHEST.set(furthest); }
        pub struct TsLexer {
            pub data: *mut std::ffi::c_void,
            pub result_symbol: u16,
            pub mark_end: unsafe extern "C" fn(*mut TsLexer),
        }
    }
}
"###,
        generated,
        r###"
#[repr(C)]
struct Backing<'a> { input: &'a [u8], pos: usize }
unsafe extern "C" fn mark_end(_: *mut adze::lex::TsLexer) {}
"###,
        control,
    ]
    .concat();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("timestamp")
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("adze-config-lexer-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&directory).expect("owned compiler test directory");
    let source_path = directory.join("lexer.rs");
    let executable = directory.join(format!("lexer{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&source_path, source).expect("generated lexer source");
    let compiler = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .args(["--edition=2024", "-Copt-level=1", "-Dunused-variables"])
        .arg(&source_path)
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("execute compiler for emitted matcher");
    assert!(
        compiler.status.success(),
        "generated lexer must compile: {}",
        String::from_utf8_lossy(&compiler.stderr)
    );
    let execution = Command::new(&executable)
        .output()
        .expect("execute emitted matcher");
    assert!(
        execution.status.success(),
        "{failure}: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    std::fs::remove_dir_all(directory).expect("remove only the owned compiler test directory");
}
