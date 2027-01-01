//! Independent grammars for the checked-in Rust producer fixtures.
//! Feed the upstream generator ordered JSON rather than a decoded Adze tree.
use std::path::Path;

// Same two-token language as the grammar.js import in build.rs. The
// immediate repeat is one lexical token, with no intervening extra.
const MARKED: &str = r#"{
    "name":"reference_marked",
    "rules":{"entry":{"type":"SEQ","members":[
        {"type":"STRING","value":"!"},
        {"type":"IMMEDIATE_TOKEN","content":{"type":"REPEAT1",
            "content":{"type":"STRING","value":"x"}}}
    ]}}
}"#;

// Same productions as build_branch. The terminals have names independent
// of their visible aliases. Keep the conflict so both runtimes choose a
// tree for x+y+x without a precedence annotation forcing the result.
const SUM: &str = r#"{
    "name":"reference_sum",
    "rules":{
        "source_file":{"type":"FIELD","name":"value","content":{"type":"SYMBOL","name":"sum"}},
        "sum":{"type":"CHOICE","members":[
            {"type":"FIELD","name":"char_x","content":{"type":"ALIAS","named":true,
                "value":"sum","content":{"type":"SYMBOL","name":"letter_x"}}},
            {"type":"FIELD","name":"char_y","content":{"type":"ALIAS","named":true,
                "value":"source_file","content":{"type":"SYMBOL","name":"letter_y"}}},
            {"type":"SEQ","members":[
                {"type":"FIELD","name":"left","content":{"type":"SYMBOL","name":"sum"}},
                {"type":"STRING","value":"+"},
                {"type":"FIELD","name":"right","content":{"type":"SYMBOL","name":"sum"}}
            ]}
        ]},
        "letter_x":{"type":"STRING","value":"x"},
        "letter_y":{"type":"STRING","value":"y"}
    },
    "conflicts":[["sum"]],
    "extras":[]
}"#;

/// The keyword grammars of build.rs, each with its token and further rules.
const KEYWORDS: [(&str, &str, &str); 5] = [
    (
        "one_kw",
        r#"{"type":"TOKEN","content":{"type":"CHOICE","members":[{"type":"STRING","value":"if"}]}}"#,
        "",
    ),
    (
        "many_kw",
        r#"{"type":"TOKEN","content":{"type":"CHOICE","members":[{"type":"STRING","value":"i"},{"type":"STRING","value":"if"},{"type":"STRING","value":"for"}]}}"#,
        "",
    ),
    (
        "seq_kw",
        r#"{"type":"TOKEN","content":{"type":"SEQ","members":[{"type":"STRING","value":"i"},{"type":"STRING","value":"f"}]}}"#,
        "",
    ),
    (
        "regex_kw",
        r#"{"type":"TOKEN","content":{"type":"PATTERN","value":"if|for"}}"#,
        "",
    ),
    (
        "named_kw",
        r#"{"type":"SYMBOL","name":"keyword"}"#,
        r#","keyword":{"type":"TOKEN","content":{"type":"CHOICE","members":[{"type":"STRING","value":"if"},{"type":"STRING","value":"for"}]}}"#,
    ),
];

fn keyword_grammar((name, token, rules): (&str, &str, &str)) -> String {
    format!(
        r#"{{"name":"reference_{name}","word":"id","extras":[{{"type":"PATTERN","value":"\\s+"}}],"rules":{{
            "entry":{{"type":"SEQ","members":[{token},{{"type":"SYMBOL","name":"id"}}]}},
            "id":{{"type":"PATTERN","value":"[a-z]+"}}{rules}}}}}"#
    )
}

pub fn compile(out: &Path) {
    let headers = out.join("tree_sitter");
    std::fs::create_dir_all(&headers).unwrap();
    std::fs::write(headers.join("parser.h"), tree_sitter::PARSER_HEADER).unwrap();
    let mut compiler = cc::Build::new();
    compiler.std("c11").include(out);
    let keywords = KEYWORDS.map(keyword_grammar);
    for grammar in [MARKED, SUM]
        .into_iter()
        .chain(keywords.iter().map(String::as_str))
    {
        let (name, c) =
            tree_sitter_generate::generate_parser_for_grammar(grammar, Some((0, 25, 10))).unwrap();
        let source = out.join(format!("{name}.c"));
        std::fs::write(&source, c).unwrap();
        compiler.file(source);
    }
    compiler.compile("selected_reference");
}
