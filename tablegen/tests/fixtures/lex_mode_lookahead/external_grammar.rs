use adze_ir::{ExternalToken, Grammar, ProductionId, Rule, Symbol, SymbolId};

pub fn external_grammar() -> Grammar {
    // A different external token is valid at each step. Sparse symbol IDs
    // force the native scanner to use parse-table columns.
    let mut grammar = Grammar::new("shell".into());
    let start = SymbolId(5);
    let body = SymbolId(100);
    let template = SymbolId(101);
    for (symbol_id, name) in [(body, "HEREDOC_BODY"), (template, "TEMPLATE_STRING")] {
        grammar.externals.push(ExternalToken {
            name: name.into(),
            symbol_id,
        });
    }
    grammar.add_rule(Rule {
        lhs: start,
        rhs: vec![Symbol::External(body), Symbol::External(template)],
        production_id: ProductionId(0),
        precedence: None,
        associativity: None,
        fields: vec![],
    });
    grammar.rule_names.insert(start, "document".into());
    grammar.set_start_symbol(start);
    grammar
}
