//! Measure lexer construction, recovery and parsing pre-tokenized input.

#[path = "support/arithmetic.rs"]
mod arithmetic;
#[path = "support/fixed.rs"]
mod fixed;

use adze::lexer::{ErrorRecoveringLexer, ErrorRecoveryMode, GrammarLexer, Token};
use adze_ir::{SymbolId, TokenPattern};
use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn lexer(c: &mut Criterion) {
    const SPACE: SymbolId = SymbolId(100);
    const ERROR: SymbolId = SymbolId(101);
    let grammar = arithmetic::grammar();
    let mut patterns: Vec<_> = grammar
        .tokens
        .iter()
        .map(|(&id, token)| (id, token.pattern.clone(), 0))
        .collect();
    patterns.push((SPACE, TokenPattern::Regex(r"\s+".into()), 0));

    let scan = |source: &str, recover: bool| {
        let mut base = GrammarLexer::new(&patterns);
        base.set_skip_symbols(vec![SPACE]);
        let mut lexer = ErrorRecoveringLexer::new(base, ERROR);
        lexer.set_recovery_mode(if recover {
            ErrorRecoveryMode::SkipChar
        } else {
            ErrorRecoveryMode::Fail
        });
        let mut position = 0;
        let mut tokens: Vec<Token> = Vec::new();
        loop {
            let token = lexer
                .next_token(source.as_bytes(), position)
                .expect("lex full fixture");
            if token.symbol == SymbolId(0) {
                assert_eq!(token.end, source.len());
                return tokens;
            }
            assert!(token.end > position);
            position = token.end;
            tokens.push(token);
        }
    };

    for (name, input, count, errors) in [
        ("lexer_simple", "123 + 456 * 789", 5, 0),
        (
            "lexer_complex",
            "(123 + 456) * (789 + 321) * (654 + 987)",
            17,
            0,
        ),
        ("lexer_with_errors", "123 + @ 456 * # 789", 7, 2),
    ] {
        let tokens = scan(input, errors > 0);
        assert_eq!(tokens.len(), count);
        let rejected: Vec<_> = tokens.iter().filter(|t| t.symbol == ERROR).collect();
        assert_eq!(rejected.len(), errors);
        if errors > 0 {
            assert_eq!(rejected[0].text, b"@");
            assert_eq!(rejected[1].text, b"#");
        }
        c.bench_function(name, |b| b.iter(|| scan(black_box(input), errors > 0)));
    }
}

fn parser(c: &mut Criterion) {
    let fixture = fixed::Fixture::new(arithmetic::grammar());
    for (name, input) in [
        ("parser_simple", "123"),
        ("parser_expression", "123 + 456 * 789"),
    ] {
        fixture.check(input);
        let tokens = fixture.tokens(input);
        c.bench_function(name, |b| {
            b.iter(|| fixture.parse_tokens(black_box(&tokens), input.len()))
        });
    }
}

criterion_group!(benches, lexer, parser);
criterion_main!(benches);
