//! Exercise Accept on the decoded table with an explicit EOF token.

#[cfg(feature = "pure-rust")]
mod support;

#[cfg(all(test, feature = "pure-rust"))]
mod tests {
    use super::support;
    use adze_glr_core::{Action, Driver, FirstFollowSets, ParseTable, build_lr1_automaton};

    fn decoded_json() -> ParseTable {
        let grammar = support::json_grammar::build_json_grammar();
        let first_follow = FirstFollowSets::compute(&grammar).unwrap();
        let mut table = build_lr1_automaton(&grammar, &first_follow).unwrap();
        support::language_builder::normalize_table_for_ts(&mut table);
        let lang = support::language_builder::build_json_ts_language(&grammar, &table);
        adze::decoder::decode_parse_table(Box::leak(Box::new(lang)))
    }

    #[test]
    fn test_accept_actually_executed() {
        let mut table = decoded_json();
        let kind = |name: &str| {
            let symbol = table
                .symbol_metadata
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("missing {name:?}"));
            u32::from(symbol.symbol_id.0)
        };
        // Supplying EOF in the stream forces the driver to execute its
        // accept action instead of finalizing a partial forest.
        let tokens = [
            (kind("{"), 0, 1),
            (kind("}"), 1, 2),
            (u32::from(table.eof().0), 2, 2),
        ];
        let forest = Driver::new(&table)
            .parse_tokens(tokens)
            .expect("accept {} at EOF");
        let view = forest.view();
        let [root] = view.roots() else {
            panic!("expected one accepted root")
        };
        assert_eq!(view.kind(*root), u32::from(table.start_symbol.0));
        assert_eq!(view.span(*root).start..view.span(*root).end, 0..2);
        let [object] = view.best_children(*root) else {
            panic!("expected one object")
        };
        let braces = view.best_children(*object);
        assert_eq!(braces.len(), 2);
        for (&id, (expected, start, end)) in braces.iter().zip(tokens) {
            assert_eq!(view.kind(id), expected);
            assert_eq!(view.span(id).start..view.span(id).end, start..end);
            assert!(!view.error_meta(id).missing);
        }

        // Removing the accepting cell must make the same input fail.
        let accept = table
            .goto(table.initial_state, table.start_symbol)
            .expect("start goto");
        let eof = table.symbol_to_index[&table.eof()];
        table.action_table[usize::from(accept.0)][eof].clear();
        assert!(Driver::new(&table).parse_tokens(tokens).is_err());
    }

    #[test]
    fn test_accept_on_eof() {
        let table = decoded_json();
        let state = table
            .goto(table.initial_state, table.start_symbol)
            .expect("start goto");
        assert_eq!(table.actions(state, table.eof()), &[Action::Accept]);
    }
}
