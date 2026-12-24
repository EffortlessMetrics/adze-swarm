//! A fixed-token GLR fixture with a full-input check before measurement.

use adze::{
    glr_lexer::{GLRLexer, TokenWithPosition},
    glr_parser::GLRParser,
    subtree::Subtree,
};
use adze_glr_core::{FirstFollowSets, ParseTable, build_lr1_automaton};
use adze_ir::Grammar;
use std::sync::Arc;

pub struct Fixture {
    pub grammar: Grammar,
    table: ParseTable,
}

impl Fixture {
    pub fn new(grammar: Grammar) -> Self {
        let sets = FirstFollowSets::compute(&grammar).expect("compute FIRST and FOLLOW");
        let table = build_lr1_automaton(&grammar, &sets).expect("build parse table");
        Self { grammar, table }
    }

    pub fn tokens(&self, source: &str) -> Vec<TokenWithPosition> {
        let mut lexer = GLRLexer::new(&self.grammar, source.to_owned()).expect("build lexer");
        let tokens = lexer.tokenize_all();
        assert_eq!(lexer.invalid_span(), None, "unrecognized fixture input");
        tokens
    }

    pub fn parser(&self) -> GLRParser {
        GLRParser::new(self.table.clone(), self.grammar.clone())
    }

    fn feed(&self, tokens: &[TokenWithPosition], len: usize) -> GLRParser {
        let mut parser = self.parser();
        for token in tokens {
            parser.process_token(token.symbol_id, &token.text, token.byte_offset);
        }
        parser.process_eof(len);
        parser
    }

    pub fn parse_tokens(&self, tokens: &[TokenWithPosition], len: usize) -> Arc<Subtree> {
        self.feed(tokens, len)
            .finish()
            .expect("accept the entire fixture")
    }

    pub fn parse(&self, source: &str) -> Arc<Subtree> {
        self.parse_tokens(&self.tokens(source), source.len())
    }

    // Check every terminal outside the timed loop. Long fixtures can contain
    // thousands of nested sums.
    pub fn check(&self, source: &str) {
        let tokens = self.tokens(source);
        let root = self.parse(source);
        check_tree(&root, &tokens, source.len());
    }
}

pub fn check_tree(root: &Subtree, tokens: &[TokenWithPosition], len: usize) {
    assert_eq!(root.node.byte_range, 0..len);
    let mut next = tokens.iter();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        assert!(!node.node.is_error);
        if node.children.is_empty() {
            let token = next.next().expect("unexpected extra terminal");
            assert_eq!(node.node.symbol_id, token.symbol_id);
            assert_eq!(
                node.node.byte_range,
                token.byte_offset..token.byte_offset + token.byte_length
            );
        } else {
            stack.extend(node.children.iter().rev().map(|edge| edge.subtree.as_ref()));
        }
    }
    assert!(next.next().is_none(), "incomplete terminal stream");
}
