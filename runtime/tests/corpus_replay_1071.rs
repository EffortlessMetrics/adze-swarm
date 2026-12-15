//! #1071 bounded corpus replay. Lexer, fixed-token GLR and ParserV4 keep
//! independent controls. With GLR and runtime-e2e, the same files also
//! exercise generated LR and streaming GLR through both public entry points.
//!
//! Seeds are persisted under `tests/corpus_1071/` (seed persistence). Each
//! executed case keeps its identity (file name + FNV-1a digest of the exact
//! bytes). Non-UTF-8 bytes are counted as unsupported for `&str` routes, never
//! lossy-converted. A replay receipt written to disk must reproduce the same
//! outcome kinds without a new exploratory fuzz campaign.

#![cfg(all(test, feature = "pure-rust", feature = "ts-compat"))]

use adze::{
    adze_glr_core::{FirstFollowSets, ParseTable, build_lr1_automaton},
    adze_ir::{Grammar, PrecedenceKind, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern},
    document::{AdzeDocument, DocumentPoint, NodeId, PointRange},
    glr_lexer::GLRLexer,
    glr_parser::GLRParser,
    parser_v4::Parser as CoreParser,
};
use std::{io::Read, path::PathBuf, sync::Arc};

#[cfg(all(feature = "glr", feature = "runtime-e2e"))]
#[path = "support/generated_corpus.rs"]
mod generated;

const MAX_INPUT: usize = 4096;

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/corpus_1071")
}

fn digest(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Seed {
    name: String,
    bytes: Vec<u8>,
}
impl Seed {
    fn id(&self) -> String {
        format!("{}:{}", self.name, digest(&self.bytes))
    }
    fn text(&self) -> Option<&str> {
        std::str::from_utf8(&self.bytes).ok()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum LoadError {
    EmptyCorpus,
    Oversize(String),
    Io(String),
}

fn load_corpus(dir: &std::path::Path) -> Result<Vec<Seed>, LoadError> {
    let mut seeds = Vec::new();
    let entries = std::fs::read_dir(dir).map_err(|e| LoadError::Io(e.to_string()))?;
    for e in entries {
        let e = e.map_err(|x| LoadError::Io(x.to_string()))?;
        if e.file_type()
            .map_err(|x| LoadError::Io(x.to_string()))?
            .is_file()
        {
            let name = e
                .file_name()
                .into_string()
                .map_err(|name| LoadError::Io(format!("invalid seed name {name:?}")))?;
            let mut bytes = Vec::new();
            std::fs::File::open(e.path())
                .and_then(|f| f.take(MAX_INPUT as u64 + 1).read_to_end(&mut bytes))
                .map_err(|x| LoadError::Io(x.to_string()))?;
            if bytes.len() > MAX_INPUT {
                return Err(LoadError::Oversize(name));
            }
            seeds.push(Seed { name, bytes });
        }
    }
    seeds.sort_by(|a, b| a.name.cmp(&b.name));
    if seeds.is_empty() {
        return Err(LoadError::EmptyCorpus);
    }
    Ok(seeds)
}

/// Pin every original, including the exact whitespace, NUL count and invalid
/// bytes. Neither dropping a file nor replacing it with another valid seed is
/// a qualifying replay. Keep expectations separate from the files under test.
fn original_corpus() -> Vec<Seed> {
    let expected: &[(&str, &[u8])] = &[
        ("01_valid_expr.txt", b"1-2*3"),
        ("02_empty.txt", b""),
        ("03_whitespace.txt", b"  \t\n "),
        ("04_nul.txt", b"1+2\0"),
        ("05_multibyte.txt", "é+1".as_bytes()),
        ("06_malformed.txt", b"1++"),
        ("07_repeated_mul.txt", b"1*2*3"),
        ("08_trailing_nul.txt", b"1+2\0\0"),
        ("09_eof_partial.txt", b"1+"),
        ("10_ident.txt", b"foo+bar"),
        ("11_invalid_bytes.bin", b"1+\xff\xfe"),
        ("12_nested_parens.txt", b"((1+2)*3)"),
    ];
    let seeds = load_corpus(&corpus_dir()).expect("persisted corpus must load");
    assert_eq!(seeds.len(), expected.len(), "original seed inventory");
    for (seed, &(name, bytes)) in seeds.iter().zip(expected) {
        assert_eq!(seed.name, name);
        assert_eq!(seed.bytes, bytes, "{name}: original bytes");
    }
    seeds
}

// --- GLR fixture grammar (mirrors runtime/fuzz fuzz_glr_parser) ---
fn glr_grammar() -> Arc<Grammar> {
    let mut g = Grammar::new("corpus_expr".to_string());
    let (expr, num, ident, plus, star, lp, rp) = (
        SymbolId(10),
        SymbolId(1),
        SymbolId(2),
        SymbolId(3),
        SymbolId(4),
        SymbolId(5),
        SymbolId(6),
    );
    g.rule_names.insert(expr, "expression".to_string());
    for (id, name, pat) in [
        (num, "number", TokenPattern::Regex(r"\d+".into())),
        (
            ident,
            "identifier",
            TokenPattern::Regex(r"[a-zA-Z_]\w*".into()),
        ),
        (plus, "plus", TokenPattern::String("+".into())),
        (star, "star", TokenPattern::String("*".into())),
        (lp, "lparen", TokenPattern::String("(".into())),
        (SymbolId(7), "minus", TokenPattern::String("-".into())),
        (rp, "rparen", TokenPattern::String(")".into())),
    ] {
        g.tokens.insert(
            id,
            Token {
                name: name.into(),
                pattern: pat,
                fragile: false,
            },
        );
    }
    for (pid, rhs, prec) in [
        (
            0,
            vec![
                Symbol::NonTerminal(expr),
                Symbol::Terminal(plus),
                Symbol::NonTerminal(expr),
            ],
            Some(PrecedenceKind::Static(1)),
        ),
        (
            1,
            vec![
                Symbol::NonTerminal(expr),
                Symbol::Terminal(star),
                Symbol::NonTerminal(expr),
            ],
            Some(PrecedenceKind::Static(2)),
        ),
        (
            2,
            vec![
                Symbol::Terminal(lp),
                Symbol::NonTerminal(expr),
                Symbol::Terminal(rp),
            ],
            None,
        ),
        (3, vec![Symbol::Terminal(num)], None),
        (4, vec![Symbol::Terminal(ident)], None),
        (
            5,
            vec![
                Symbol::NonTerminal(expr),
                Symbol::Terminal(SymbolId(7)),
                Symbol::NonTerminal(expr),
            ],
            Some(PrecedenceKind::Static(1)),
        ),
    ] {
        g.add_rule(Rule {
            lhs: expr,
            rhs,
            production_id: ProductionId(pid),
            precedence: prec,
            associativity: None,
            fields: vec![],
        });
    }
    g.set_start_symbol(expr);
    Arc::new(g)
}

fn parse_table(grammar: &Grammar) -> ParseTable {
    let ff = FirstFollowSets::compute(grammar).expect("fixture FIRST/FOLLOW");
    build_lr1_automaton(grammar, &ff)
        .expect("fixture LR1 automaton must build before any input coverage is claimed")
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    LexTokens(usize),
    ParseOk,
    ParseErr(String),
    DocOk { nodes: usize, errors: usize },
    DocErr(String),
    UnsupportedBytes,
    BoundedSkipped,
}

/// Independent lexer invariants: offsets are in-bounds, ordered, and the
/// token text is exactly the source slice at its offset.
fn check_tokens(source: &str, tokens: &[adze::glr_lexer::TokenWithPosition]) -> Result<(), String> {
    let mut prev_end = 0usize;
    for t in tokens {
        if t.byte_offset < prev_end {
            return Err(format!(
                "token at {} overlaps previous end {prev_end}",
                t.byte_offset
            ));
        }
        let end = t.byte_offset + t.text.len();
        if end > source.len() || source.get(t.byte_offset..end) != Some(t.text.as_str()) {
            return Err(format!(
                "token {:?} not source slice at {}",
                t.text, t.byte_offset
            ));
        }
        prev_end = end;
    }
    Ok(())
}

fn run_lexer_parser(source: &str, grammar: &Grammar, table: &ParseTable) -> Vec<Outcome> {
    let mut lexer = GLRLexer::new(grammar, source.to_string()).expect("lexer build");
    let tokens = lexer.tokenize_all();
    if let Some((s, e)) = lexer.invalid_span() {
        assert!(
            s <= e && e <= source.len(),
            "invalid_span {s}..{e} out of bounds"
        );
    }
    check_tokens(source, &tokens).expect("lexer invariants");
    let mut parser = GLRParser::new(table.clone(), (*grammar).clone());
    for t in &tokens {
        parser.process_token(t.symbol_id, &t.text, t.byte_offset);
    }
    parser.process_eof(source.len());
    let parse = match parser.finish() {
        Ok(_) => Outcome::ParseOk,
        Err(e) => Outcome::ParseErr(e),
    };
    vec![Outcome::LexTokens(tokens.len()), parse]
}

/// Independent point recomputation (does not call production conversion):
/// row = LF count before offset, column = bytes since last LF.
fn point_at(source: &str, byte: usize) -> DocumentPoint {
    let mut row = 0u32;
    let mut col = 0u32;
    for &b in &source.as_bytes()[..byte.min(source.len())] {
        if b == b'\n' {
            row += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    DocumentPoint { row, column: col }
}

fn check_ranges(
    source: &str,
    ranges: &[(std::ops::Range<usize>, PointRange)],
) -> Result<(), String> {
    for (bytes, points) in ranges {
        if bytes.start > bytes.end || bytes.end > source.len() {
            return Err(format!("byte range {bytes:?} out of bounds"));
        }
        if !source.is_char_boundary(bytes.start) || !source.is_char_boundary(bytes.end) {
            return Err(format!("byte range {bytes:?} not on char boundary"));
        }
        let expect = PointRange {
            start: point_at(source, bytes.start),
            end: point_at(source, bytes.end),
        };
        if *points != expect {
            return Err(format!(
                "point range {points:?} != independent {expect:?} for {bytes:?}"
            ));
        }
    }
    Ok(())
}

fn check_document(source: &str, doc: &AdzeDocument) -> Result<(), String> {
    if doc.source_text() != source {
        return Err("document source_text does not preserve input identity".into());
    }
    doc.tree().validate_structure().map_err(|e| e.to_string())?;
    let tree = doc.tree();
    let mut ranges = Vec::new();
    for i in 0..tree.node_count() {
        let Some(node) = tree.node(NodeId::new(i)) else {
            continue;
        };
        let r = node.record().byte_range();
        // child must lie within parent
        if let Some(parent) = node.parent_id().and_then(|p| tree.node(p)) {
            let pr = parent.record().byte_range();
            if r.start < pr.start || r.end > pr.end {
                return Err(format!("child {r:?} outside parent {pr:?}"));
            }
        }
        ranges.push((r, node.record().point_range()));
    }
    check_ranges(source, &ranges)
}

fn run_document(source: &str) -> Outcome {
    let lang = adze_example::ts_langs::arithmetic();
    let mut parser = CoreParser::new(lang.grammar.clone(), lang.table.clone(), lang.name.clone());
    match parser.parse_document(source) {
        Ok(doc) => {
            check_document(source, &doc).expect("document invariants");
            Outcome::DocOk {
                nodes: doc.tree().node_count(),
                errors: doc.metadata().error_count,
            }
        }
        Err(e) => Outcome::DocErr(format!("{e:?}")),
    }
}

fn run_seed(seed: &Seed, grammar: &Grammar, table: &ParseTable) -> Vec<(String, Outcome)> {
    if seed.bytes.len() > MAX_INPUT {
        return vec![("bounded".into(), Outcome::BoundedSkipped)];
    }
    let Some(text) = seed.text() else {
        return vec![("bytes".into(), Outcome::UnsupportedBytes)];
    };
    let mut out: Vec<(String, Outcome)> = run_lexer_parser(text, grammar, table)
        .into_iter()
        .map(|o| {
            let route = if matches!(o, Outcome::LexTokens(_)) {
                "lexer"
            } else {
                "parser"
            };
            (route.into(), o)
        })
        .collect();
    out.push(("document".into(), run_document(text)));
    out
}

fn receipt_line(seed: &Seed, route: &str, outcome: &Outcome) -> String {
    format!("{}\t{route}\t{outcome:?}", seed.id())
}

#[test]
fn corpus_replay_all_routes_clean_with_counts() {
    let seeds = original_corpus();
    let grammar = glr_grammar();
    let table = parse_table(&grammar);
    let (mut lex, mut parse, mut doc, mut unsupported, mut bounded) = (0, 0, 0, 0, 0);
    for seed in &seeds {
        for (route, outcome) in run_seed(seed, &grammar, &table) {
            match route.as_str() {
                "lexer" => lex += 1,
                "parser" => parse += 1,
                "document" => doc += 1,
                "bytes" => unsupported += 1,
                "bounded" => bounded += 1,
                _ => {}
            }
            // Valid seeds carry an exact oracle, not just no-panic.
            if seed.name.starts_with("01_")
                || seed.name.starts_with("07_")
                || seed.name.starts_with("10_")
                || seed.name.starts_with("12_")
            {
                if route == "parser" {
                    assert_eq!(
                        outcome,
                        Outcome::ParseOk,
                        "valid seed {} must parse",
                        seed.name
                    );
                }
                // Document route uses the generated arithmetic grammar, which
                // has no `+`/identifier/paren productions: only 01/07 are
                // document-valid; other GLR-valid seeds are counted via
                // their DocOk-with-errors / DocErr outcome, not dropped.
                if route == "document"
                    && (seed.name.starts_with("01_") || seed.name.starts_with("07_"))
                {
                    assert!(
                        matches!(outcome, Outcome::DocOk { errors: 0, .. }),
                        "valid doc {}: {outcome:?}",
                        seed.name
                    );
                }
            }
            if seed.name.starts_with("02_") || seed.name.starts_with("03_") {
                assert_ne!(
                    outcome,
                    Outcome::ParseOk,
                    "empty/whitespace {} must not claim parse success",
                    seed.name
                );
            }
            // Exact per-seed oracle for every persisted seed, not only the
            // valid ones: a regression that starts accepting a malformed,
            // NUL-bearing, multibyte, or EOF-partial seed (or that starts
            // rejecting a valid one, or reports a clean document for one)
            // must fail here instead of passing as an unexamined count.
            // Lexer counts are the recorded tokenization of each seed
            // (invalid spans contribute no tokens; seed 05's leading
            // multibyte char yields zero tokens before the invalid span).
            let prefix = &seed.name[..3];
            let (want_lex, want_parse_ok, want_doc_clean) = match prefix {
                "01_" => (Some(5), true, true),
                "02_" => (Some(0), false, false),
                "03_" => (Some(0), false, false),
                "04_" => (Some(3), false, false),
                "05_" => (Some(0), false, false),
                "06_" => (Some(3), false, false),
                "07_" => (Some(5), true, true),
                "08_" => (Some(3), false, false),
                "09_" => (Some(2), false, false),
                "10_" => (Some(3), true, false),
                "12_" => (Some(9), true, false),
                _ => (None, false, false),
            };
            match route.as_str() {
                "lexer" => {
                    if let Some(want) = want_lex {
                        assert_eq!(
                            outcome,
                            Outcome::LexTokens(want),
                            "lexer token count for {}",
                            seed.name
                        );
                    }
                }
                "parser" => assert_eq!(
                    matches!(outcome, Outcome::ParseOk),
                    want_parse_ok,
                    "parser outcome for {}: {outcome:?}",
                    seed.name
                ),
                "document" => match &outcome {
                    Outcome::DocOk { errors, .. } => assert_eq!(
                        *errors == 0,
                        want_doc_clean,
                        "document cleanliness for {}: {outcome:?}",
                        seed.name
                    ),
                    other => panic!("document route for {}: {other:?}", seed.name),
                },
                _ => {}
            }
        }
    }
    assert_eq!((lex, parse, doc), (11, 11, 11));
    assert_eq!(
        unsupported, 1,
        "exactly the .bin seed is unsupported-bytes, got {unsupported}"
    );
    assert_eq!(bounded, 0);
    eprintln!(
        "corpus counts: seeds={} lexer={lex} parser={parse} document={doc} unsupported={unsupported}",
        seeds.len()
    );
}

#[test]
fn seed_persistence_and_failure_replay_from_receipt() {
    let seeds = original_corpus();
    let grammar = glr_grammar();
    let table = parse_table(&grammar);
    // Persist receipt (seed persistence) then replay from it alone.
    let dir = tempfile::tempdir().unwrap();
    let receipt = dir.path().join("receipt.tsv");
    let mut lines = Vec::new();
    for seed in &seeds {
        for (route, outcome) in run_seed(seed, &grammar, &table) {
            lines.push(receipt_line(seed, &route, &outcome));
        }
    }
    std::fs::write(&receipt, lines.join("\n")).unwrap();
    let persisted = std::fs::read_to_string(&receipt).unwrap();
    // Failure replay: the malformed seed's recorded failure must reproduce.
    let malformed = seeds.iter().find(|s| s.name.starts_with("06_")).unwrap();
    let recorded: Vec<_> = persisted
        .lines()
        .filter(|l| l.starts_with(&malformed.id()))
        .collect();
    assert!(!recorded.is_empty(), "malformed seed must be in receipt");
    let replayed = run_seed(malformed, &grammar, &table);
    for (route, outcome) in &replayed {
        let line = receipt_line(malformed, route, outcome);
        assert!(
            recorded.contains(&line.as_str()),
            "failure replay mismatch: {line} vs {recorded:?}"
        );
        if route == "parser" {
            assert_ne!(
                *outcome,
                Outcome::ParseOk,
                "malformed seed must remain a failure on replay"
            );
        }
    }
    // Tamper detection: changing one byte changes identity, so no line of
    // the old receipt may validate the tampered seed.
    let mut tampered = malformed.clone();
    tampered.bytes.push(b'1');
    assert_ne!(tampered.id(), malformed.id());
    assert!(
        persisted.lines().all(|l| !l.starts_with(&tampered.id())),
        "receipt for the original seed must not match the tampered identity"
    );
    assert!(
        !recorded.contains(
            &receipt_line(&tampered, "parser", &Outcome::ParseErr(String::new())).as_str()
        ),
        "a receipt line minted under the tampered identity must not already exist"
    );
    // Empty corpus is non-qualifying, not a clean pass.
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(load_corpus(empty.path()), Err(LoadError::EmptyCorpus));
    // Oversized input is bounded-skipped, not executed.
    let big = Seed {
        name: "big".into(),
        bytes: vec![b'1'; MAX_INPUT + 1],
    };
    let path = empty.path().join(&big.name);
    std::fs::write(&path, &big.bytes[..MAX_INPUT]).unwrap();
    assert_eq!(load_corpus(empty.path()).unwrap()[0].bytes.len(), MAX_INPUT);
    std::fs::write(&path, &big.bytes).unwrap();
    assert_eq!(
        load_corpus(empty.path()),
        Err(LoadError::Oversize(big.name.clone()))
    );
    assert_eq!(
        run_seed(&big, &grammar, &table),
        vec![("bounded".to_string(), Outcome::BoundedSkipped)]
    );
}

#[test]
fn clean_after_malformed_on_reused_parser_matches_fresh() {
    let grammar = glr_grammar();
    let table = parse_table(&grammar);
    let run = |p: &mut GLRParser, src: &str| {
        let mut lexer = GLRLexer::new(&grammar, src.to_string()).unwrap();
        for t in lexer.tokenize_all() {
            p.process_token(t.symbol_id, &t.text, t.byte_offset);
        }
        p.process_eof(src.len());
        p.finish().is_ok()
    };
    let mut reused = GLRParser::new(table.clone(), grammar.as_ref().clone());
    assert!(run(&mut reused, "1+2"));
    reused.reset();
    assert!(!run(&mut reused, "1++"));
    reused.reset();
    let second_clean = run(&mut reused, "1+2");
    let mut fresh = GLRParser::new(table.clone(), grammar.as_ref().clone());
    assert_eq!(
        second_clean,
        run(&mut fresh, "1+2"),
        "clean-after-failure must match fresh instance (stale state)"
    );
    assert!(second_clean);
}

#[test]
fn independent_checker_rejects_corrupted_ranges() {
    let source = "1+2";
    let lang = adze_example::ts_langs::arithmetic();
    let mut parser = CoreParser::new(lang.grammar.clone(), lang.table.clone(), lang.name.clone());
    let doc = parser.parse_document(source).unwrap();
    let tree = doc.tree();
    let root = tree.root();
    let good = vec![(root.record().byte_range(), root.record().point_range())];
    assert!(check_ranges(source, &good).is_ok());
    let mut bad = good.clone();
    bad[0].0.end += 1; // corrupted end beyond a token boundary / point mismatch
    assert!(
        check_ranges(source, &bad).is_err(),
        "corrupted range must fail independent checker"
    );
    let mut bad2 = good.clone();
    bad2[0].1.end.row += 1;
    assert!(
        check_ranges(source, &bad2).is_err(),
        "corrupted point must fail independent checker"
    );
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config {
        cases: 32,
        failure_persistence: Some(Box::new(
            proptest::test_runner::FileFailurePersistence::WithSource("proptest-regressions")
        )),
        ..proptest::test_runner::Config::default()
    })]
    #[test]
    fn mutated_valid_seeds_never_panic_and_replay_deterministically(
        seed_idx in 0usize..3,
        insert in 0usize..6,
        ch in proptest::char::range(' ', '~'),
    ) {
        let bases = ["1+2*3", "((1+2)*3)", "foo+bar"];
        let mut s = bases[seed_idx].to_string();
        let at = insert.min(s.len());
        if s.is_char_boundary(at) { s.insert(at, ch); }
        let grammar = glr_grammar();
        let table = parse_table(&grammar);
        let seed = Seed { name: format!("mut{seed_idx}"), bytes: s.as_bytes().to_vec() };
        let a = run_seed(&seed, &grammar, &table);
        let b = run_seed(&seed, &grammar, &table);
        // ParseErr text may vary; compare discriminants via Debug prefix before '('
        let key = |v: &Vec<(String, Outcome)>| v.iter().map(|(r, o)| format!("{r}:{}", format!("{o:?}").split('(').next().unwrap())).collect::<Vec<_>>();
        proptest::prop_assert_eq!(key(&a), key(&b));
    }
}
