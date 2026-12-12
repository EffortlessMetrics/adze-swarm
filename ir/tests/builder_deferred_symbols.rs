//! Both rule constructors resolve references against the final declarations.
use adze_ir::{Associativity, Symbol, builder::GrammarBuilder};

#[test]
fn test_builder_symbols_ignore_declaration_order_and_preserve_external_kind() {
    for early in [true, false] {
        let declare = |b: GrammarBuilder| b.token("word", "[a-z]+").external("indent");
        let mut builder = GrammarBuilder::new("deferred");
        if early {
            builder = declare(builder);
        }
        builder = builder
            .rule("root", vec!["word", "indent", "Tail"])
            .rule_with_precedence(
                "root",
                vec!["indent", "word", "Tail"],
                2,
                Associativity::Left,
            )
            .rule("Tail", vec![]);
        if !early {
            builder = declare(builder);
        }
        let grammar = builder.start("root").build();
        let word = Symbol::Terminal(*grammar.tokens.keys().next().unwrap());
        let indent = Symbol::External(grammar.externals[0].symbol_id);
        let tail = Symbol::NonTerminal(grammar.find_symbol_by_name("Tail").unwrap());
        let root = grammar.start_symbol().unwrap();
        let rules = &grammar.rules[&root];
        assert_eq!(rules[0].rhs, [word.clone(), indent.clone(), tail.clone()]);
        assert_eq!(rules[1].rhs, [indent, word, tail]);
    }
}

#[test]
fn test_token_single_slash_is_a_literal_delimited_patterns_stay_regexes() {
    use adze_ir::TokenPattern;

    let g = GrammarBuilder::new("punctuation")
        .token("DIV", "/")
        .token("integer", "/[0-9]+/")
        .rule("ratio", vec!["integer", "DIV", "integer"])
        .build();
    let mut tokens = g.tokens.values();
    assert_eq!(
        tokens.next().unwrap().pattern,
        TokenPattern::String("/".into())
    );
    assert_eq!(
        tokens.next().unwrap().pattern,
        TokenPattern::Regex("[0-9]+".into())
    );
}
