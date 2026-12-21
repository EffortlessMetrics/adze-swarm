//! Lex complete, valid inputs. The recovery workload lives in parser_bench.

use adze::lexer::{self, GrammarLexer};
use adze_ir::{SymbolId, TokenPattern};
use criterion::{Criterion, criterion_group, criterion_main};
use std::hint::black_box;

fn configured_lexer(
    token_patterns: &[(SymbolId, TokenPattern, i32)],
    skip_symbols: &[SymbolId],
) -> GrammarLexer {
    let mut lexer = GrammarLexer::new(token_patterns);
    lexer.set_skip_symbols(skip_symbols.to_vec());
    lexer
}

fn lex_all(lexer: &mut GrammarLexer, input: &str) -> Vec<lexer::Token> {
    let mut tokens = Vec::new();
    let mut position = 0;
    loop {
        let token = lexer
            .next_token(input.as_bytes(), position)
            .expect("unrecognized byte in lexer fixture");
        if token.symbol == SymbolId(0) {
            assert_eq!(token.start..token.end, input.len()..input.len());
            tokens.push(token);
            return tokens;
        }
        assert!(token.end > position, "lexer stopped advancing");
        position = token.end;
        tokens.push(token);
    }
}

fn measure(
    c: &mut Criterion,
    name: &str,
    patterns: &[(SymbolId, TokenPattern, i32)],
    skip: &[SymbolId],
    input: &str,
    expected: usize,
) {
    let scan = |input| lex_all(&mut configured_lexer(patterns, skip), input);
    let tokens = scan(input);
    assert_eq!(tokens.len(), expected + 1, "{name} plus EOF");
    let mut cursor = 0;
    for token in &tokens {
        // These fixtures contain whitespace but no comments.
        assert!(input[cursor..token.start].trim().is_empty(), "{name}");
        assert_eq!(token.text, &input.as_bytes()[token.start..token.end]);
        cursor = token.end;
    }
    c.bench_function(name, |b| b.iter(|| scan(black_box(input))));
}

fn benchmark_lexer_simple(c: &mut Criterion) {
    // Create token patterns for a simple grammar
    let token_patterns = vec![
        (SymbolId(1), TokenPattern::String("+".to_string()), 0),
        (SymbolId(2), TokenPattern::String("-".to_string()), 0),
        (SymbolId(3), TokenPattern::String("*".to_string()), 0),
        (SymbolId(4), TokenPattern::String("/".to_string()), 0),
        (SymbolId(5), TokenPattern::Regex(r"\d+".to_string()), 0),
        (
            SymbolId(6),
            TokenPattern::Regex(r"[a-zA-Z_][a-zA-Z0-9_]*".to_string()),
            0,
        ),
        (
            SymbolId(7),
            TokenPattern::Regex(r"[ \t\n\r]+".to_string()),
            10,
        ), // whitespace (skip)
        (SymbolId(8), TokenPattern::String("(".to_string()), 0),
        (SymbolId(9), TokenPattern::String(")".to_string()), 0),
    ];

    let input = "123 + 456 * 789 - x / y";
    measure(
        c,
        "lexer_arithmetic_expression",
        &token_patterns,
        &[SymbolId(7)],
        input,
        9,
    );

    let expr = "a + b * c - d / e + f * g - h / i + j * k - l / m + n * o - p / q";
    measure(
        c,
        "lexer_long_expression",
        &token_patterns,
        &[SymbolId(7)],
        expr,
        33,
    );

    let expr = "((a + b) * (c - d)) / ((e + f) * (g - h))";
    measure(
        c,
        "lexer_nested_expression",
        &token_patterns,
        &[SymbolId(7)],
        expr,
        27,
    );
}

fn benchmark_lexer_programming_language(c: &mut Criterion) {
    // More complex token patterns resembling a programming language
    let token_patterns = vec![
        // Keywords
        (SymbolId(10), TokenPattern::String("if".to_string()), 100),
        (SymbolId(11), TokenPattern::String("else".to_string()), 100),
        (SymbolId(12), TokenPattern::String("while".to_string()), 100),
        (SymbolId(13), TokenPattern::String("for".to_string()), 100),
        (
            SymbolId(14),
            TokenPattern::String("return".to_string()),
            100,
        ),
        (
            SymbolId(15),
            TokenPattern::String("function".to_string()),
            100,
        ),
        (SymbolId(16), TokenPattern::String("var".to_string()), 100),
        (SymbolId(17), TokenPattern::String("const".to_string()), 100),
        // Operators
        (SymbolId(20), TokenPattern::String("==".to_string()), 50),
        (SymbolId(21), TokenPattern::String("!=".to_string()), 50),
        (SymbolId(22), TokenPattern::String("<=".to_string()), 50),
        (SymbolId(23), TokenPattern::String(">=".to_string()), 50),
        (SymbolId(24), TokenPattern::String("&&".to_string()), 50),
        (SymbolId(25), TokenPattern::String("||".to_string()), 50),
        (SymbolId(26), TokenPattern::String("=".to_string()), 40),
        (SymbolId(27), TokenPattern::String("+".to_string()), 40),
        (SymbolId(28), TokenPattern::String("-".to_string()), 40),
        (SymbolId(29), TokenPattern::String("*".to_string()), 40),
        (SymbolId(30), TokenPattern::String("/".to_string()), 40),
        (SymbolId(31), TokenPattern::String("<".to_string()), 40),
        (SymbolId(32), TokenPattern::String(">".to_string()), 40),
        // Delimiters
        (SymbolId(40), TokenPattern::String("(".to_string()), 20),
        (SymbolId(41), TokenPattern::String(")".to_string()), 20),
        (SymbolId(42), TokenPattern::String("{".to_string()), 20),
        (SymbolId(43), TokenPattern::String("}".to_string()), 20),
        (SymbolId(44), TokenPattern::String("[".to_string()), 20),
        (SymbolId(45), TokenPattern::String("]".to_string()), 20),
        (SymbolId(46), TokenPattern::String(";".to_string()), 20),
        (SymbolId(47), TokenPattern::String(",".to_string()), 20),
        // Literals
        (
            SymbolId(50),
            TokenPattern::Regex(r"\d+(\.\d+)?".to_string()),
            10,
        ),
        (
            SymbolId(51),
            TokenPattern::Regex(r#""[^"]*""#.to_string()),
            10,
        ),
        (
            SymbolId(52),
            TokenPattern::Regex(r"'[^']*'".to_string()),
            10,
        ),
        // Identifier (lowest priority)
        (
            SymbolId(60),
            TokenPattern::Regex(r"[a-zA-Z_][a-zA-Z0-9_]*".to_string()),
            0,
        ),
        // Whitespace and comments (skip)
        (
            SymbolId(70),
            TokenPattern::Regex(r"[ \t\n\r]+".to_string()),
            1000,
        ),
        (
            SymbolId(71),
            TokenPattern::Regex(r"//[^\n]*".to_string()),
            1000,
        ),
    ];

    let program = r#"
            function factorial(n) {
                if (n <= 1) {
                    return 1;
                } else {
                    return n * factorial(n - 1);
                }
            }

            const result = factorial(5);
        "#;
    measure(
        c,
        "lexer_simple_program",
        &token_patterns,
        &[SymbolId(70), SymbolId(71)],
        program,
        39,
    );

    let program = r#"
            function quickSort(arr, left, right) {
                if (left < right) {
                    const pivotIndex = partition(arr, left, right);
                    quickSort(arr, left, pivotIndex - 1);
                    quickSort(arr, pivotIndex + 1, right);
                }
            }

            function partition(arr, left, right) {
                const pivot = arr[right];
                var i = left - 1;

                for (var j = left; j < right; j = j + 1) {
                    if (arr[j] <= pivot) {
                        i = i + 1;
                        const temp = arr[i];
                        arr[i] = arr[j];
                        arr[j] = temp;
                    }
                }

                const temp = arr[i + 1];
                arr[i + 1] = arr[right];
                arr[right] = temp;

                return i + 1;
            }

            const numbers = [64, 34, 25, 12, 22, 11, 90];
            quickSort(numbers, 0, 6);
        "#;
    measure(
        c,
        "lexer_complex_program",
        &token_patterns,
        &[SymbolId(70), SymbolId(71)],
        program,
        202,
    );
}

fn benchmark_lexer_edge_cases(c: &mut Criterion) {
    let token_patterns = vec![
        (
            SymbolId(1),
            TokenPattern::Regex(r"[a-zA-Z_][a-zA-Z0-9_]*".to_string()),
            0,
        ),
        (SymbolId(2), TokenPattern::Regex(r"\d+".to_string()), 10),
        (
            SymbolId(3),
            TokenPattern::Regex(r"[ \t\n\r]+".to_string()),
            100,
        ),
    ];

    let ident = "a".repeat(100);
    measure(
        c,
        "lexer_long_identifier",
        &token_patterns,
        &[SymbolId(3)],
        &ident,
        1,
    );

    let input = "a b c d e f g h i j k l m n o p q r s t u v w x y z ".repeat(10);
    measure(
        c,
        "lexer_many_tokens",
        &token_patterns,
        &[SymbolId(3)],
        &input,
        260,
    );
}

criterion_group!(
    benches,
    benchmark_lexer_simple,
    benchmark_lexer_programming_language,
    benchmark_lexer_edge_cases
);
criterion_main!(benches);
