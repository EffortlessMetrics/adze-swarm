//! #983: the symbol-normalization explanation must describe the code as
//! it is. This contract fails when the page drifts back into claiming
//! behavior the implementation does not have.

use std::path::Path;

fn normalization_doc() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("docs")
        .join("explanations")
        .join("symbol-normalization.md");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn doc_does_not_claim_fallible_normalize_or_mutating_compute() {
    let doc = normalization_doc();
    assert!(
        !doc.replace("try_normalize()?", "").contains("normalize()?"),
        "normalize() returns Vec<Rule>, not a Result"
    );
    assert!(
        !doc.contains("compute(&mut grammar)"),
        "FirstFollowSets::compute takes &Grammar and clones internally"
    );
}

#[test]
fn doc_explains_helper_allocation_and_production_identity() {
    let doc = normalization_doc();
    for claim in [
        "reserves `SymbolId(0)` for EOF",
        "lowest free nonzero ID",
        "Helper symbols do not receive entries in `Grammar::rule_names`",
        "Each helper alternative gets a fresh `ProductionId`",
        "Rules with compatible field and alias metadata may share a production slot",
        "builder calls `refresh_production_ids()`",
        "Normalization rebuilds the same map after expansion",
        "`Sequence` flattens inline without allocating a helper",
    ] {
        assert!(
            doc.contains(claim),
            "missing normalization contract: {claim}"
        );
    }
    for stale in [
        "max_rule_lhs + 1000",
        "every helper rule is created with `ProductionId(0)`",
        "with equivalent accepted language",
        "Generated parser behavior is identical",
        "may be named either way",
        "`SymbolId(0)` is not refused as input",
        "get generated rule names",
    ] {
        assert!(
            !doc.contains(stale),
            "superseded normalization claim: {stale}"
        );
    }
}

#[test]
fn doc_states_exact_signatures_and_error_behavior() {
    let doc = normalization_doc();
    for claim in [
        "`try_normalize(&mut self) -> Result<Vec<Rule>, GrammarError>`",
        "`Grammar::normalize(&mut self) -> Vec<Rule>`",
        "panics if it returns an error",
        "`AliasOnExpandedSequence`",
        "`GrammarError::SymbolCategoryMismatch`",
        "A rule owner may have token metadata",
        "Consuming that same ID as input returns `GrammarError::ConflictError`",
        "Each scanner slot needs a distinct ID separate from rule owners",
        "`GrammarError::UnresolvedExternalSymbolInRule`",
        "Undeclared zero used as a terminal, external token or extra",
        "An extra must resolve to a token, scanner or rule",
        "set_wrapper_token_relation",
        "Assign separate IDs when generating a native parser",
        "compute(&Grammar)",
        "compute_normalized(&mut Grammar)",
        "Equivalence of generated parsers requires separate evidence",
    ] {
        assert!(
            doc.contains(claim),
            "missing API or evidence boundary: {claim}"
        );
    }
}

#[test]
fn doc_links_tracked_defects_and_repairs() {
    let doc = normalization_doc();
    for issue in ["978", "980", "981", "982", "1059", "1060"] {
        assert!(
            doc.contains(&format!("issues/{issue}")),
            "doc must link issue #{issue}"
        );
    }
}

/// The page's Rust example. The same file is compiled here and compared
/// byte for byte with the page's fenced block, so the page cannot show
/// code that differs from what this test binary built.
mod page_example {
    include!("doc_examples/symbol_normalization_example.rs");

    pub const SOURCE: &str = include_str!("doc_examples/symbol_normalization_example.rs");

    pub fn run(grammar: &mut Grammar) -> Result<Vec<Rule>, GrammarError> {
        normalized_rules(grammar)
    }
}

fn raw_normalization_doc() -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/explanations/symbol-normalization.md"),
    )
    .expect("page is readable")
    .replace("\r\n", "\n")
}

/// A CommonMark fence line: its character, run length and what follows.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let line = line.trim_start_matches(' ');
    let marker = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = line.chars().take_while(|c| *c == marker).count();
    (length >= 3).then(|| (marker, length, line.get(length..).unwrap_or("").trim()))
}

/// Bodies of the page's Rust fenced blocks (backtick or tilde fences of
/// any length), without the fence lines.
fn rust_blocks(page: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    // (fence character, fence length, is rust, body)
    let mut open: Option<(char, usize, bool, String)> = None;
    for line in page.lines() {
        let Some((marker, length, rust, body)) = open.as_mut() else {
            if let Some((marker, length, info)) = fence(line) {
                let language = info.split([' ', ',']).next().unwrap_or("");
                let rust = language.eq_ignore_ascii_case("rust") || language == "rs";
                open = Some((marker, length, rust, String::new()));
            }
            continue;
        };
        let closes =
            fence(line).is_some_and(|(m, l, rest)| m == *marker && l >= *length && rest.is_empty());
        if closes {
            if *rust {
                blocks.push(std::mem::take(body));
            }
            open = None;
        } else {
            body.push_str(line);
            body.push('\n');
        }
    }
    assert!(open.is_none(), "unterminated fenced block");
    blocks
}

fn page_shows_compiled_example(page: &str) -> bool {
    let compiled = page_example::SOURCE.replace("\r\n", "\n");
    let blocks = rust_blocks(page);
    blocks.len() == 1 && blocks.iter().all(|block| *block == compiled)
}

#[test]
fn doc_rust_example_is_the_compiled_one() {
    assert!(
        page_shows_compiled_example(&raw_normalization_doc()),
        "the page's only rust block must equal ir/tests/doc_examples/symbol_normalization_example.rs"
    );
    let mut grammar = adze_ir::Grammar::new("example".to_string());
    assert!(
        page_example::run(&mut grammar)
            .expect("an empty grammar normalizes")
            .is_empty()
    );
}

/// Negative controls: single-token edits that break or change the example
/// must be seen. The trailing semicolon makes the block fail with E0308.
#[test]
fn doc_rust_example_check_rejects_mutated_pages() {
    let page = raw_normalization_doc();
    for (from, to) in [
        (
            "    grammar.try_normalize()\n}",
            "    grammar.try_normalize();\n}",
        ),
        (
            "    grammar.try_normalize()\n}",
            "    grammar.normalize()\n}",
        ),
        ("Result<Vec<Rule>, GrammarError>", "Vec<Rule>"),
        ("```rust\nuse adze_ir", "```rust\n\nuse adze_ir"),
    ] {
        let block_start = page.find("```rust").expect("page has a rust block");
        let (head, tail) = page.split_at(block_start);
        assert!(tail.contains(from), "control no longer applies: {from}");
        let mutated = format!("{head}{}", tail.replacen(from, to, 1));
        assert!(
            !page_shows_compiled_example(&mutated),
            "mutation went unnoticed: {from} -> {to}"
        );
    }
    for (open, close) in [
        ("```rust", "```"),
        ("~~~rust", "~~~"),
        ("````rust", "````"),
        ("~~~~ Rust,ignore", "~~~~~"),
        ("```rs", "```"),
    ] {
        let second_block = format!("{page}\n{open}\nfn other() {{}}\n{close}\n");
        assert!(
            !page_shows_compiled_example(&second_block),
            "second block went unnoticed: {open}"
        );
    }
}

#[test]
fn doc_links_only_existing_test_files() {
    let raw = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/explanations/symbol-normalization.md"),
    )
    .expect("page is readable");
    let mut linked = 0;
    for target in raw.split("](../../").skip(1) {
        let relative = target.split(')').next().expect("link target");
        assert!(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(relative)
                .is_file(),
            "page links a missing file: {relative}"
        );
        linked += 1;
    }
    assert!(linked >= 6, "expected the page to link its owning tests");
}

mod known_limits {
    use adze_glr_core::{FirstFollowSets, GLRError, build_lr1_automaton};
    use adze_ir::{
        Grammar, GrammarError, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern,
    };

    fn grammar(start: u16, rhs: Vec<Symbol>) -> Grammar {
        let mut grammar = Grammar::new("limits".to_string());
        grammar.start_symbol = Some(SymbolId(start));
        for (id, name) in [(2, "a"), (3, "b")] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: name.to_string(),
                    pattern: TokenPattern::String(name.to_string()),
                    fragile: false,
                },
            );
        }
        grammar.add_rule(Rule {
            lhs: SymbolId(start),
            rhs,
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar
    }

    #[test]
    fn test_doc_limit_undefined_reference_normalizes_and_validate_reports_it() {
        let mut grammar = grammar(
            1,
            vec![Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(9))))],
        );
        grammar.try_normalize().expect("undefined reference passes");
        assert!(
            matches!(
                grammar.validate(),
                Err(GrammarError::UnresolvedSymbolInRule {
                    symbol: SymbolId(9),
                    ..
                })
            ),
            "validate must name the undefined symbol, got {:?}",
            grammar.validate()
        );
    }

    #[test]
    fn test_doc_limit_reserved_eof_owner_normalizes() {
        let mut grammar = grammar(
            0,
            vec![Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(2))))],
        );
        grammar.try_normalize().expect("EOF owner is not refused");
        assert_eq!(
            grammar
                .all_rules()
                .filter(|rule| rule.lhs == SymbolId(0))
                .count(),
            1,
            "no helper takes the reserved ID"
        );
    }

    #[test]
    fn test_doc_limit_epsilon_in_longer_rhs_is_kept_and_refused_by_lr() {
        let mut grammar = grammar(
            1,
            vec![
                Symbol::Sequence(vec![Symbol::Terminal(SymbolId(2)), Symbol::Epsilon]),
                Symbol::Terminal(SymbolId(3)),
            ],
        );
        grammar.try_normalize().expect("normalizes");
        let start = grammar.all_rules().next().expect("start rule");
        assert_eq!(
            start.rhs,
            vec![
                Symbol::Terminal(SymbolId(2)),
                Symbol::Epsilon,
                Symbol::Terminal(SymbolId(3)),
            ]
        );
        let first_follow = FirstFollowSets::compute(&grammar).expect("first/follow");
        let error = build_lr1_automaton(&grammar, &first_follow).expect_err("LR refuses it");
        assert!(
            matches!(error, GLRError::ComplexSymbolsNotNormalized { .. }),
            "expected ComplexSymbolsNotNormalized, got {error:?}"
        );
    }
}

#[test]
fn doc_states_known_limits() {
    let doc = normalization_doc();
    for claim in [
        "## Known limits",
        "A reference to an unassigned nonzero ID can pass `try_normalize`",
        "A rule owner at zero can normalize",
        "A registered token or scanner at zero can instead supply input",
        "The v2 table adapter reserves zero for EOF",
        "`GLRError::ComplexSymbolsNotNormalized`",
        "issues/984",
    ] {
        assert!(doc.contains(claim), "missing known limit: {claim}");
    }
    assert!(
        !doc.contains("tracks symbol validation and error propagation through callers"),
        "category admission landed in #1059; the page must not call it untracked"
    );
}
