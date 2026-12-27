//! Versioned inputs shared by the manual runner and the receipt reader.
//! Each row times a single operation. The correctness checks live in the runner.

pub const SCHEMA: u32 = 2;
pub const GRAMMAR: &str =
    "arithmetic and selected product fixtures (pure-rust, GLR, query, ts-compat)";
pub const LR: &str = "deterministic-lr";
pub const GLR: &str = "streaming-glr";
pub const PATTERN: &str =
    "(List . item: (Payload @part) . item: (Payload @part) . item: (Payload @part) .)";

#[derive(Clone, Copy)]
pub struct Case {
    pub origin: &'static str,
    pub surface: &'static str,
    pub fixture: &'static str,
    pub source: &'static str,
    pub oracle: &'static str,
    pub boundary: &'static str,
}

impl Case {
    pub fn query(self) -> Option<&'static str> {
        [QUERY.surface, MATCH.surface]
            .contains(&self.surface)
            .then_some(PATTERN)
    }
}

pub const CST: Case = Case {
    origin: LR,
    surface: "typed_cst_projection",
    fixture: "fielded_cardinality/typed-list",
    source: "(17id)[5]{cat,12,cat}",
    oracle: "first 17, second id, list cat/12/cat on distinct ordered edges",
    boundary: "Checked wrapper cast and field traversal on a prepared document",
};
pub const TREE: Case = Case {
    surface: "tree_sitter_projection",
    oracle: "Document.list is List at 9..21 and its first item is Payload at 10..13",
    boundary: "Construct the compatibility view from a prepared document and walk its fields",
    ..CST
};
pub const QUERY: Case = Case {
    surface: "query_compile",
    oracle: "List accepts three Payload items and refuses Pair as an item",
    boundary: "Compile a field query against the document schema",
    ..CST
};
pub const MATCH: Case = Case {
    surface: "query_matching",
    oracle: "A single match with captures at 10..13, 14..16 and 17..20",
    boundary: "Run the compiled query on the selected document",
    ..CST
};
pub const WORD: Case = Case {
    origin: LR,
    surface: "typed_keyword_parse",
    fixture: "words/binding",
    source: "# café\r\nlet _key = 42 # done",
    oracle: "Binding name _key at 13..17 and value 42, glued keyword refused",
    boundary: "Generated typed parse with CRLF and a UTF-8 comment",
};
pub const OBJECT: Case = Case {
    surface: "typed_object_from_document",
    origin: LR,
    fixture: "object/key-number",
    source: "{k:4}",
    oracle: "The typed key k and value 4 agree with distinct fields at 1..2 and 3..4",
    boundary: "Project an object with a fallible numeric conversion from a prepared document",
};
pub const NEWLINE: Case = Case {
    surface: "glr_newline",
    origin: GLR,
    fixture: "streaming_lex_modes/line",
    source: "1+2\n",
    oracle: "The selected sum 1+2 ends at byte 3 and the newline occupies 3..4",
    boundary: "Generated streaming document retaining the required newline",
};
pub const RECOVERY: Case = Case {
    origin: GLR,
    surface: "recovered_document",
    fixture: "native_failure/missing-number",
    source: "7 +\r\n  ",
    oracle: "Recovered, one missing number at EOF 7..7, no typed value",
    boundary: "Streaming document construction including the recovery diagnostic",
};
pub const RENDER: Case = Case {
    origin: GLR,
    surface: "diagnostics_rendering",
    fixture: "native_failure/multibyte",
    source: "7 +\r\n λ",
    oracle: "Unexpected λ at 6..8 on the second line, number expected, single caret",
    boundary: "Render an existing diagnostic with its source excerpt",
};
pub const SHIFT: Case = Case {
    origin: GLR,
    surface: "glr_selected_parse_and_ambiguity",
    fixture: "ambiguous_expr/shift-reduce",
    source: "1 + 2 + 3",
    oracle: "1 + (2 + 3), two tied alternatives over 0..9 with ten nodes each",
    boundary: "Generated streaming parse including the selected document and ambiguity summary",
};
pub const REDUCE: Case = Case {
    fixture: "reduce_reduce/choice",
    source: "x",
    oracle: "FromA selected, two tied alternatives over 0..1 with three nodes each",
    ..SHIFT
};
pub const TABLE: Case = Case {
    origin: "grammar-builder",
    surface: "parse_table_generation",
    fixture: "tablegen/pair",
    source: "a plus b",
    oracle: "Three shifts, reduction of pair and EOF acceptance",
    boundary: "FIRST/FOLLOW and LR construction from an existing grammar",
};
pub const COMPRESS: Case = Case {
    surface: "parse_table_compression",
    oracle: "Compressed rows validate against the original action and GOTO table",
    boundary: "Compress a built table with prepared token indices",
    ..TABLE
};
pub const ENCODE: Case = Case {
    surface: "tslanguage_abi_encode",
    oracle: "Generated Rust contains the language and its real tables for the pair grammar",
    boundary: "Emit Rust ABI tokens from prepared tables, excluding compilation",
    ..TABLE
};
pub const DECODE: Case = Case {
    origin: "generated-abi",
    surface: "tslanguage_abi_decode",
    oracle: "Checked analysis start, document start and a live reduce/reduce cell in the decoded table",
    boundary: "Decode the existing compiled language with its generated identity",
    ..REDUCE
};

pub const CASES: &[Case] = &[
    CST, TREE, QUERY, MATCH, WORD, OBJECT, NEWLINE, RECOVERY, RENDER, SHIFT, REDUCE, TABLE,
    COMPRESS, ENCODE, DECODE,
];
