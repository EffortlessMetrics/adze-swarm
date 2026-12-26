use adze_ir::{Grammar, GrammarError, Rule};

fn normalized_rules(grammar: &mut Grammar) -> Result<Vec<Rule>, GrammarError> {
    grammar.try_normalize()
}
