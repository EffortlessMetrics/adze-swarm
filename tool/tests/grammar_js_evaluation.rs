//! Evaluate the JavaScript that real `grammar.js` files contain.
use adze_tool::grammar_js::evaluate_grammar_js;
use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_js};
use serde_json::{Value, json};

fn rules(source: &str) -> Value {
    evaluate_grammar_js(source)
        .unwrap_or_else(|error| panic!("{error:#}\n{source}"))
        .get("rules")
        .cloned()
        .unwrap()
}

/// Evaluate one rule body with the given declarations before the grammar.
fn rule(declarations: &str, body: &str) -> Value {
    rules(&format!(
        "{declarations}\nmodule.exports = grammar({{ name: 't', rules: {{ start: $ => {body}, other: $ => 'o' }} }});"
    ))["start"]
        .clone()
}

fn refusal(source: &str) -> String {
    format!("{:#}", evaluate_grammar_js(source).unwrap_err())
}

fn string(value: &str) -> Value {
    json!({"type": "STRING", "value": value})
}

#[test]
fn rule_functions_produce_grammar_json() {
    assert_eq!(rule("", "'a'"), string("a"));
    assert_eq!(
        rule("", r"/[^\/\n]+/i"),
        json!({"type": "PATTERN", "value": r"[^\/\n]+", "flags": "i"})
    );
    assert_eq!(
        rule("", "optional($.other)"),
        json!({"type": "CHOICE", "members": [
            {"type": "SYMBOL", "name": "other"}, {"type": "BLANK"}
        ]})
    );
    assert_eq!(
        rule("", "field('f', alias($.other, $.renamed))"),
        json!({"type": "FIELD", "name": "f", "content": {
            "type": "ALIAS", "named": true, "value": "renamed",
            "content": {"type": "SYMBOL", "name": "other"}
        }})
    );
    assert_eq!(
        rule("", "token.immediate(prec.left('tight', 'a'))"),
        json!({"type": "IMMEDIATE_TOKEN", "content": {
            "type": "PREC_LEFT", "value": "tight", "content": {"type": "STRING", "value": "a"}
        }})
    );
}

#[test]
fn helpers_constants_and_array_methods_run() {
    let choice = json!({"type": "CHOICE", "members": [string("+="), string("-=")]});
    assert_eq!(
        rule(
            "const ops = ['+', '-'];",
            "choice(...ops.map(op => op + '='))"
        ),
        choice
    );
    assert_eq!(
        rule(
            "function join(...parts) { let out = []; for (const part of parts) { out = out.concat([`${part}=`]); } return choice(...out); }",
            "join('+', '-')"
        ),
        choice
    );
    assert_eq!(
        rule(
            "const table = { a: { '+': 1 }, b: { '-': 2 } };\nconst both = { ...table.a, ...table.b };",
            "choice(...Object.keys(both).map((op) => { return op.concat('='); }))"
        ),
        choice
    );
    // A function declaration is visible above its own text.
    assert_eq!(
        rule(
            "const text = late();\nfunction late() { return 'z'; }",
            "text"
        ),
        string("z")
    );
    assert_eq!(
        rule(
            "const LEVEL = { add: -1 };",
            "prec.right(LEVEL.add + 3, 'a')"
        ),
        json!({"type": "PREC_RIGHT", "value": 2, "content": string("a")})
    );
}

#[test]
fn grammar_members_keep_their_grammar_json_form() {
    let document = evaluate_grammar_js(
        "module.exports = grammar({
            name: 't',
            word: $ => $.word,
            externals: $ => [$.outside, ';'],
            extras: $ => [/\\s/, $.note],
            inline: $ => [$._inner],
            supertypes: $ => [$.start],
            conflicts: $ => [[$.start, $._inner]],
            precedences: $ => [['high', $.start]],
            rules: {
                start: $ => $._inner,
                _inner: $ => seq($.word, $.outside),
                word: $ => /[a-z]+/,
                note: $ => token(seq('#', /.*/)),
            },
        });",
    )
    .unwrap();
    let symbol = |name: &str| json!({"type": "SYMBOL", "name": name});
    assert_eq!(document["word"], "word");
    assert_eq!(
        document["externals"],
        json!([symbol("outside"), string(";")])
    );
    assert_eq!(document["extras"][1], symbol("note"));
    assert_eq!(document["inline"], json!(["_inner"]));
    assert_eq!(document["supertypes"], json!(["start"]));
    assert_eq!(document["conflicts"], json!([["start", "_inner"]]));
    assert_eq!(
        document["precedences"],
        json!([[string("high"), symbol("start")]])
    );
    let names: Vec<_> = document["rules"].as_object().unwrap().keys().collect();
    assert_eq!(names.first().unwrap().as_str(), "start");
}

#[test]
fn unsupported_source_names_its_line() {
    let grammar = "\nmodule.exports = grammar({ name: 't', rules: { a: $ => 'a' } });";
    for (declaration, expected) in [
        ("const fs = require('fs');", "line 1"),
        ("\nwhile (true) {}", "line 2"),
        ("const a = 1;\na = 2;", "constant"),
        ("const a = missing;", "missing"),
        ("const a = 'open;", "unterminated string"),
        ("throw new Error('stop here');", "stop here"),
        ("import x from 'x';", "line 1"),
        ("class A {}", "line 1"),
    ] {
        let error = refusal(&format!("{declaration}{grammar}"));
        assert!(error.contains(expected), "{declaration}: {error}");
    }
    for (body, expected) in [
        ("$.absent", "absent"),
        ("grammar(1)", "grammar"),
        ("seq('a', undefined)", "undefined"),
    ] {
        let error = refusal(&format!(
            "module.exports = grammar({{ name: 't', rules: {{ a: $ => {body} }} }});"
        ));
        assert!(error.contains(expected), "{body}: {error}");
    }
    assert!(refusal("const a = 1;").contains("module.exports"));
}

/// Hostile input must end in an error on an ordinary thread's stack.
#[test]
fn work_and_nesting_are_bounded() {
    let export = "module.exports = grammar({ name: 't', rules: { a: $ => 'a' } });";
    let sources = [
        format!("function f(x) {{ return f(x); }}\nf(1);\n{export}"),
        format!(
            "const a = {}1{};\n{export}",
            "(".repeat(50_000),
            ")".repeat(50_000)
        ),
        format!(
            "const a = {}1{};\n{export}",
            "[".repeat(50_000),
            "]".repeat(50_000)
        ),
        format!("const a = {}1;\n{export}", "!".repeat(50_000)),
        format!("const a = 1{};\n{export}", " + 1".repeat(50_000)),
        format!(
            "const a = {}'x'{};\n{export}",
            "`${".repeat(5_000),
            "}`".repeat(5_000)
        ),
        format!("function f(n) {{ return n < 1 ? 1 : f(n - 1) + f(n - 1); }}\nf(60);\n{export}"),
        // Twenty doublings of a million characters.
        format!(
            "let s = 'xxxxxxxxxxxxxxxx';\n{}{export}",
            "s = s + s;\n".repeat(40)
        ),
        format!(
            "let r = 'x';\n{}module.exports = grammar({{ name: 't', rules: {{ a: $ => r }} }});",
            "r = seq(r, r);\n".repeat(60)
        ),
        format!("let r = [];\n{}{export}", "r = [r];\n".repeat(5_000)),
    ];
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            for source in sources {
                let error = refusal(&source);
                assert!(
                    error.contains("more than")
                        || error.contains("longer than")
                        || error.contains("too long"),
                    "{error}"
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

fn import(source: &str) -> anyhow::Result<String> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("grammar.js");
    std::fs::write(&path, source)?;
    let result = build_parser_from_grammar_js(
        &path,
        BuildOptions {
            out_dir: directory.path().display().to_string(),
            emit_artifacts: false,
            compress_tables: true,
        },
    )?;
    Ok(std::fs::read_to_string(result.parser_path)?)
}

#[test]
fn an_import_reports_what_it_cannot_represent() {
    let grammar = |members: &str, rules: &str| {
        format!(
            "const same = x => x;\nmodule.exports = grammar({{ name: 't', {members} rules: {{ {rules} }} }});"
        )
    };
    import(&grammar("", "a: $ => repeat(same('a'))")).unwrap();
    for (members, rules, expected) in [
        ("", "a: $ => repeat(optional(same('x')))", "can be empty"),
        (
            "inline: $ => [$.b],",
            "a: $ => same($.b), b: $ => seq('(', optional($.b), ')')",
            "inline",
        ),
        (
            "extras: $ => [$.b],",
            "a: $ => same('a'), b: $ => seq('x', $.a)",
            "extra 'b' must be a token",
        ),
        ("", r"a: $ => same(/a\b/)", "word boundaries"),
        ("", "a: $ => prec(70000, same('a'))", "out of range"),
    ] {
        let error = format!("{:#}", import(&grammar(members, rules)).unwrap_err());
        assert!(error.contains(expected), "{rules}: {error}");
    }
}

#[test]
fn rule_names_cannot_shadow_module_imports() {
    let module = import(
        "const rest = $ => repeat($.syntax_node);
        module.exports = grammar({ name: 't', rules: {
            source: $ => rest($),
            syntax_node: $ => seq('<', $.vec, '>'),
            vec: $ => /[a-z]+/,
        } });",
    )
    .unwrap();
    assert!(module.contains("pub struct SyntaxNodeSymbol"));
    assert!(!module.contains("pub struct SyntaxNode<"));
    assert!(!module.contains("pub struct Vec<"));
}
