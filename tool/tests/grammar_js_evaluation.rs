//! Evaluate the JavaScript that real `grammar.js` files contain.
use adze_tool::grammar_js::{evaluate_grammar_js, evaluate_grammar_js_file};
use adze_tool::pure_rust_builder::{
    BuildOptions, build_parser_from_grammar_js, build_parser_from_grammar_json,
};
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
    // `flatMap` copies the items before the callback runs again.
    assert_eq!(
        rule(
            "const seen = [];",
            "choice(...['+', '-'].flatMap(op => { seen.push(op); return seen; }))"
        ),
        json!({"type": "CHOICE", "members": [string("+"), string("+"), string("-")]})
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
fn text_and_flags_follow_javascript() {
    assert_eq!(
        rule("", "['a', null, undefined, 'b'].join('-')"),
        string("a---b")
    );
    assert_eq!(rule("", "`a\rb\\r`"), string("a\nb\r"));
    for flags in ["/x/ui", "RegExp('x', 'ui')"] {
        assert_eq!(
            rule("", flags),
            json!({"type": "PATTERN", "value": "x", "flags": "iu"})
        );
    }
    for (body, expected) in [
        ("'\u{1f600}'.split('')", "cannot split"),
        ("/x/ii", "flags `ii`"),
        ("RegExp('x', 'uv')", "flags `uv`"),
        ("$ === $ ? 'a' : 'b'", "cannot compare the rule table"),
        ("r === r ? 'a' : 'b'", "cannot compare a regular expression"),
    ] {
        let error = refusal(&format!(
            "const r = /x/;\nmodule.exports = grammar({{ name: 't', rules: {{ a: $ => {body} }} }});"
        ));
        assert!(error.contains(expected), "{body}: {error}");
    }
}

#[test]
fn rules_share_one_long_string() {
    // Copying it for every rule would take 32 GiB.
    let doublings = "s = s + s;\n".repeat(15);
    let declarations = format!(
        "let s = 'xxxxxxxxxxxxxxxx';\n{doublings}let all = [s];\nfor (const _ of 'xxxxxxxxxxxxxxxx') {{ all = all.concat(all); }}\nconst unused = all.map(token);"
    );
    assert_eq!(rule(&declarations, "'a'"), string("a"));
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
        (
            "grammar({ name: 'u', rules: { b: $ => 'b' } })",
            "by a rule of another grammar",
        ),
        ("seq('a', undefined)", "undefined"),
    ] {
        let error = refusal(&format!(
            "module.exports = grammar({{ name: 't', rules: {{ a: $ => {body} }} }});"
        ));
        assert!(error.contains(expected), "{body}: {error}");
    }
    assert!(refusal("const a = 1;").contains("module.exports"));
}

/// The evaluator must agree with Tree-sitter's own `dsl.js`, which wrote the
/// JSON file.
#[test]
fn the_fixture_evaluates_as_tree_sitter_does() {
    let ours = evaluate_grammar_js(include_str!("fixtures/upstream_grammar_import/features.js"));
    let mut expected: Value = serde_json::from_str(include_str!(
        "fixtures/upstream_grammar_import/features.json"
    ))
    .unwrap();
    expected.as_object_mut().unwrap().remove("$schema");
    assert_eq!(ours.unwrap(), expected);
}

#[test]
fn assignments_callbacks_and_declarations_follow_javascript() {
    let level = |declarations: &str| {
        rule(declarations, "prec(n, 'a')")["value"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(level("let n = 1; n += (n = 2);"), 3);
    assert_eq!(level("let n = 9; n -= (n = 2);"), 7);
    // `of` is a name here, so both slashes divide.
    assert_eq!(level("const of = 8, x = 2, y = 2;\nconst n = of\n/x/y;"), 2);
    // `var` belongs to the function and `let` to the block.
    assert_eq!(level("var n = 1; if (true) { var n = 2; }"), 2);
    assert_eq!(level("var n = 1; for (var n of [2, 3]) { var n; }"), 3);
    assert_eq!(level("let n = 1; if (true) { let n = 2; }"), 1);
    assert_eq!(
        level("var n = 1; function f() { if (true) { var n = 2; } return n; } f();"),
        1
    );
    assert!(refusal("let a = 1; var a = 2;").contains("declared twice"));

    for (expression, expected) in [
        ("Object.keys({ b: 1, 10: 2, a: 3, 9: 4 }).join('')", "910ba"),
        (
            "'' + 1 / 0 + -1 / 0 + 0 * -1 + 1.5",
            "Infinity-Infinity01.5",
        ),
        ("new RegExp('').source", "(?:)"),
        ("`a\r\nb`", "a\nb"),
        (
            r"String.raw`\u0080-\`${'\\' + 1}\n`.concat(`\\`)",
            r"\u0080-\`\1\n\",
        ),
    ] {
        assert_eq!(rule("", expression), string(expected), "{expression}");
    }
    for expression in ["'' + 1e21", "'' + 010", "'a,b'.split(',', 1)[0]"] {
        let source = format!("const a = {expression};");
        assert!(refusal(&source).contains("line 1"), "{expression}");
    }

    let kept = json!({"type": "SEQ", "members": [string("a")]});
    for call in [
        "map((x, i, all) => all ? x : 'b')",
        "filter((x, i, all) => all.length === 1)",
        "reduce((list, x, i, all) => list.concat(all), [])",
    ] {
        assert_eq!(rule("", &format!("seq(...['a'].{call})")), kept, "{call}");
    }
    assert_eq!(
        rule("", "seq(...['a'].map(token))"),
        json!({"type": "SEQ", "members": [{"type": "TOKEN", "content": string("a")}]})
    );
}

#[test]
fn optional_chains_follow_javascript() {
    let declarations = "
        const rule = { content: { name: 'x', list: ['a', 'b'] }, none: null };
        const call = { f: x => ({ got: x }) };
        let calls = 0;
        const count = () => { calls += 1; return 'n'; };";
    for (expression, expected) in [
        ("rule?.content?.name", "x"),
        ("rule.content?.list[1]", "b"),
        ("rule.content?.['name']", "x"),
        (
            "rule.content?.list?.map(x => rule?.content.name + x).join('')",
            "xaxb",
        ),
        ("call.f?.('y').got", "y"),
        ("call?.f(rule?.none?.name ?? 'z').got", "z"),
        // A missing object skips the whole chain, with its arguments.
        (
            "typeof rule.none?.a.b[count()].c(count()) + calls",
            "undefined0",
        ),
        ("typeof rule.absent?.(count()) + calls", "undefined0"),
        // Only null and undefined skip it.
        ("'' + ''?.length", "0"),
        ("'' + (true?.5:1)", "0.5"),
    ] {
        assert_eq!(
            rule(declarations, expression),
            string(expected),
            "{expression}"
        );
    }
    for (statement, expected) in [
        ("(rule.none?.a).b;", "cannot read `b` of undefined"),
        ("rule?.content = 1;", "unsupported assignment target"),
        ("rule?.;", "expected a property name, found `;`"),
        ("rule?..content;", "expected a property name, found `.`"),
    ] {
        let error = refusal(&format!("{declarations}\n{statement}"));
        assert!(
            error.contains(expected) && error.contains("line 6"),
            "{error}"
        );
    }
}

#[test]
fn modules_can_be_imported_and_exported_by_name() {
    let files = [
        (
            "grammar.js",
            "import make, { LEVEL, wrap as around } from './common/make.mjs';
             import * as words from './words.js';
             import legacy, { twice } from './legacy.js';
             import './empty.js';
             const base = make('base');
             export default grammar(base, { name: 't', rules: {
               a: $ => prec(LEVEL, around(words.first)),
               b: $ => choice(words.default, legacy.twice('b'), twice('c'), late()),
             } });
             export { base };
             function late() { return words.second; }",
        ),
        (
            "common/make.mjs",
            "export { LEVEL, wrap };
             export default function make(name) {
               return grammar({ name, rules: { a: $ => 'x', c: $ => 'y' } });
             }
             const LEVEL = 3;
             const wrap = rule => seq('(', rule, ')');",
        ),
        (
            "words.js",
            "export const first = 'one', unused = 1;
             export let second = 'two';
             second = 'three';
             export default ('zero')",
        ),
        ("legacy.js", "module.exports = { twice: x => seq(x, x) };"),
        ("empty.js", "const nothing = 0;"),
    ];
    let rules = &evaluate_project("grammar.js", &files).unwrap()["rules"];
    assert_eq!(rules["a"], rule("", "prec(3, seq('(', 'one', ')'))"));
    assert_eq!(
        rules["b"],
        rule("", "choice('zero', seq('b', 'b'), seq('c', 'c'), 'three')")
    );
    assert_eq!(rules["c"], string("y"));

    for (statement, expected) in [
        (
            "import { a } from './words.js';",
            "line 1: module `./words.js` does not export `a`",
        ),
        (
            "import a from './none.js';",
            "line 1: cannot find module `./none.js`",
        ),
        ("import a, b from './words.js';", "line 1: expected `{`"),
        ("import a './words.js';", "line 1: expected `from`"),
        (
            "import { default } from './words.js';",
            "line 1: expected a name, found `default`",
        ),
        (
            "import default from './words.js';",
            "line 1: expected a name, found `default`",
        ),
        (
            "import * as default from './words.js';",
            "line 1: expected a name, found `default`",
        ),
        ("import a from './words.js'; const a = 1;", "declared twice"),
        (
            "if (true) { import './words.js'; }",
            "`import` is not supported",
        ),
        (
            "import a from './legacy.js'; module.exports = a;",
            "`module` is not defined",
        ),
    ] {
        let entry = [("grammar.js", statement)];
        let error = project_refusal("grammar.js", &[&entry, &files[1..]].concat());
        assert!(error.contains(expected), "{statement}: {error}");
    }
}

/// The published C++ grammar extends the levels of its base this way.
#[test]
fn object_assign_changes_its_first_argument() {
    let declarations = "
        const base = { b: 1, 10: 2 }, other = base;
        const all = Object.assign(base, { a: 3, 9: base.b + 3 }, null, undefined, { b: 5 });
        const list = o => Object.entries(o).map(e => e.join('')).join();
        const self = {};";
    assert_eq!(rule(declarations, "list(all)"), string("94,102,b5,a3"));
    assert_eq!(rule(declarations, "list(other)"), string("94,102,b5,a3"));
    for (statement, expected) in [
        (
            "Object.assign('a', { b: 1 });",
            "the properties of a string",
        ),
        ("Object.assign({}, 1);", "the members of a number"),
        (
            "Object.assign(self, { self });",
            "that another value contains",
        ),
    ] {
        let error = refusal(&format!("{declarations}\n{statement}"));
        assert!(
            error.contains(expected) && error.contains("line 6"),
            "{error}"
        );
    }

    let base = "const PREC = { LOW: 1 };
        module.exports = grammar({ name: 'base', rules: { old: $ => prec(PREC.LOW, 'b') } });
        Object.assign(module.exports, { PREC });";
    let entry = "const base = require('./base');
        const PREC = Object.assign(base.PREC, { LOW: 2, HIGH: base.PREC.LOW + 2 });
        module.exports = grammar(base, { name: 't', rules: {
          new: $ => prec(base.PREC.HIGH, 'a'), low: $ => prec(PREC.LOW, 'c') } });";
    let document = evaluate_project("grammar.js", &[("grammar.js", entry), ("base.js", base)]);
    let rules = &document.unwrap()["rules"];
    let level = |name: &str| rules[name]["value"].as_i64();
    // The base was finished before the change.
    assert_eq!(
        [level("old"), level("new"), level("low")],
        [Some(1), Some(3), Some(2)]
    );

    // A rule may change the options of the call that evaluates it.
    let source = "const more = { b: $ => 'b' };
        const options = { name: 't', rules: { a: $ => {
          Object.assign(options.rules, more); return 'a'; } } };
        module.exports = grammar(options);";
    let document = evaluate_grammar_js(source).unwrap();
    assert_eq!(document["rules"], json!({ "a": string("a") }));
}

/// The published C++ grammar takes the rules of its base apart like this.
#[test]
fn an_extension_can_filter_the_members_of_its_base() {
    let base = "module.exports = grammar({ name: 'base', rules: {
        start: $ => choice($.old, alias($.old, $.new), 'a'), old: $ => 'b' } });";
    let entry = "module.exports = grammar(require('./base'), { name: 't', rules: {
        start: ($, original) => choice(
          ...original.members.filter((member) => member.content?.name != 'old')) } });";
    let files = [("grammar.js", entry), ("base.js", base)];
    let document = evaluate_project("grammar.js", &files).unwrap();
    let kept = json!([{"type": "SYMBOL", "name": "old"}, string("a")]);
    assert_eq!(document["rules"]["start"]["members"], kept);
}

/// The published C++ grammar changes one member of its base's functions and
/// keeps the rest.
#[test]
fn a_rule_can_be_copied_as_an_object() {
    let declarations = "const mark = (r, more) => ({ ...r, ...more });";
    for kept in [
        "seq('a', /b/i)",
        "optional('a')",
        "repeat1('a')",
        "prec.left('low', 'a')",
        "prec.dynamic(-2, 'a')",
        "field('f', 'a')",
        "alias('a', 'b')",
        "alias('a', $.a)",
        "token.immediate(/c/)",
        "reserved('set', $.other)",
        "$.other",
    ] {
        assert_eq!(
            rule(declarations, &format!("mark({kept})")),
            rule("", kept),
            "{kept}"
        );
    }
    assert_eq!(
        rule(
            declarations,
            "mark(prec(1, 'a'), { value: 2, content: mark($.other) })"
        ),
        rule("", "prec(2, $.other)")
    );
    let source = "
        const old = seq(field('type', 'a'), field('body', 'b'), 'c');
        const copy = { ...old, members: old.members.map(
          (e) => e.name !== 'body' ? e : field('body', choice(e.content, 'd'))) };";
    assert_eq!(
        rule(source, "optional(copy)"),
        rule(
            "",
            "optional(seq(field('type', 'a'), field('body', choice('b', 'd')), 'c'))"
        )
    );
    for (object, expected) in [
        ("{ a: 1 }", "has no `type`"),
        ("{ type: 'LOOP' }", "unknown rule type `LOOP`"),
        ("{ type: 'SEQ' }", "a SEQ object needs a valid `members`"),
        (
            "{ type: 'SEQ', members: ['a'] }",
            "contains a string, not a rule",
        ),
        (
            "{ type: 'SYMBOL', name: 1 }",
            "a SYMBOL object needs a valid `name`",
        ),
        ("{ type: 'BLANK', value: 1 }", "unknown member `value`"),
        (
            "mark(prec(1, 'a'), { value: 0.5 })",
            "invalid `value` in a PREC object",
        ),
    ] {
        let error = refusal(&format!(
            "{declarations}\nmodule.exports = grammar({{ name: 't', rules: {{ a: $ => ({object}) }} }});"
        ));
        assert!(error.contains(expected), "{object}: {error}");
    }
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
        format!("const a = 1{};\n{export}", "?.a".repeat(50_000)),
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
        format!(
            "const d = 'xxxxxxxxxx'.split('');\nconst k = d.flatMap(_ => d).flatMap(_ => d).flatMap(_ => d);\nconst big = k.flatMap(_ => d.concat(d, d, d, d));\nk.forEach(i => big.slice(0));\n{export}"
        ),
        // One large array or string passed many times to a single call.
        format!(
            "const d = 'xxxxxxxxxx'.split('');\nconst k = d.flatMap(_ => d).flatMap(_ => d).flatMap(_ => d).flatMap(_ => d);\nconst many = k.map(_ => k);\n[].concat(...many);\n{export}"
        ),
        format!(
            "let s = 'xxxxxxxxxxxxxxxx';\n{}const many = 'xxxxxxxxxx'.split('').flatMap(_ => [s, s, s, s, s, s, s, s, s, s]).flatMap(_ => [s, s, s, s, s, s, s, s, s, s]);\n''.concat(...many, ...many, ...many);\n{export}",
            "s = s + s;\n".repeat(15)
        ),
        format!(
            "const d = 'xxxxxxxxxx'.split('');\nconst k = d.flatMap(_ => d).flatMap(_ => d).flatMap(_ => d).flatMap(_ => d);\nconst big = Object.fromEntries(k.map((_, i) => [i, i]));\nk.map(_ => Object.assign(big, big, big));\n{export}"
        ),
        // A built-in callback that copies one large object for each element.
        format!(
            "const d = 'xxxxxxxxxx'.split('');\nconst k = d.flatMap(_ => d).flatMap(_ => d).flatMap(_ => d).flatMap(_ => d);\nconst big = Object.fromEntries(k.map((_, i) => [i, i]));\nk.map(_ => big).map(Object.values);\n{export}"
        ),
        // Large rules that nothing uses.
        format!(
            "const d = 'xxxxxxxxxx'.split('');\nconst k = d.flatMap(_ => d).flatMap(_ => d).flatMap(_ => d).flatMap(_ => d);\nk.map(_ => seq(...k));\n{export}"
        ),
        // Few nodes that hold much text, in a rule and across many strings.
        format!(
            "let s = 'xxxxxxxxxxxxxxxx';\n{}let r = s;\n{}module.exports = grammar({{ name: 't', rules: {{ a: $ => r }} }});",
            "s = s + s;\n".repeat(15),
            "r = seq(r, r);\n".repeat(12)
        ),
        format!(
            "let s = 'xxxxxxxxxxxxxxxx';\n{}function f(n) {{ const t = s + n; return n < 1 ? t : [f(n - 1), f(n - 1)]; }}\nf(12);\n{export}",
            "s = s + s;\n".repeat(15)
        ),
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
    // Only the order of such levels matters. The importer keeps the second
    // number for its own use, so it also has to work beside a named level.
    for level in ["70000", "1048576"] {
        import(&grammar(
            "precedences: $ => [['high', 'low']],",
            &format!(
                "a: $ => choice(prec({level}, same('a')), prec('high', 'b'), prec('low', 'c'))"
            ),
        ))
        .unwrap();
    }
    for (members, rules, expected) in [
        ("", "a: $ => repeat(optional(same('x')))", "can be empty"),
        (
            "inline: $ => [$.b],",
            "a: $ => same($.b), b: $ => seq('(', optional($.b), ')')",
            "inline",
        ),
        (
            "extras: $ => [$.b, $.c],",
            "a: $ => same('a'), b: $ => seq('x', 'y'), c: $ => seq('x', 'z')",
            "an extra begins with token",
        ),
        (
            "",
            "a: $ => choice(token(seq(prec(2, /[a-z]+/), '!')), token(prec(1, same('ab'))))",
            "which can end inside it",
        ),
        (
            "externals: $ => [$.end],",
            "a: $ => seq('x', choice(/[0-9]*/, seq(same('y'), 'z')), $.end)",
            "can match nothing",
        ),
        // The same where the lexer reads the scanner's token too.
        (
            "externals: $ => [$.end],",
            "a: $ => seq('x', choice(/[0-9]*/, seq(same('y'), 'z')), $.end), end: $ => '!'",
            "Adze would read some of them too early",
        ),
        (
            "externals: $ => [$.end],",
            "a: $ => seq('x', choice(/[0-9]*/, seq(same($.end), 'z'))), end: $ => '!'",
            "where the scanner can find token \"end\"",
        ),
        ("", r"a: $ => same(/a\b/)", "word boundaries"),
        (
            "inline: $ => [$.b, $.c, $.d],",
            "a: $ => seq($.b, $.b), b: $ => seq($.c, $.c, $.c, $.c, $.c, $.c, $.c), c: $ => seq($.d, $.d, $.d, $.d, $.d, $.d, $.d), d: $ => seq('x', 'x', 'x', 'x')",
            "more than 255 children",
        ),
        ("", "a: $ => prec.dynamic(70000, same('a'))", "out of range"),
        (
            "",
            "a: $ => ({ type: 'SYMBOL', name: same('gone') })",
            "gone",
        ),
        (
            "",
            "a: $ => same(choice())",
            "start rule 'a' matches nothing",
        ),
    ] {
        let result = import(&grammar(members, rules)).map(|_| ());
        let error = format!("{:#}", result.expect_err(rules));
        assert!(error.contains(expected), "{rules}: {error}");
    }
}

#[test]
fn a_grammar_with_most_decisions_open_takes_the_steps_of_tree_sitter() {
    // Every operator can follow or end every other operation. The mark on its
    // first rule matters if the scanner finds one of them.
    let rules = |externals: &str, sum: &str| {
        format!(
            "module.exports = grammar({{
                name: 't',
                {externals}
                conflicts: $ => [[$.a]],
                rules: {{
                    a: $ => choice('x', ...[{sum}, ...'-*/%&|^+=!?~:'.split('')]
                        .map(operator => seq($.a, operator, $.a))),
                }},
            }});"
        )
    };
    let followed = |externals, sum| {
        let module = import(&rules(externals, sum)).unwrap();
        let module: String = module.split_whitespace().collect();
        let rules = module.split_once("TSRule{").unwrap().1;
        rules.split_once('}').unwrap().0.contains("_pad:25")
    };
    assert!(followed("externals: $ => [$.sum],", "$.sum"));
    assert!(!followed("", "'#'"));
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

#[test]
fn default_exports_computed_members_and_typeof_follow_javascript() {
    let document = evaluate_grammar_js(
        "export default grammar({ name: 't', rules: { start: $ => 'a' } });\nfunction late() {}",
    );
    assert_eq!(document.unwrap()["rules"]["start"], string("a"));
    for (source, expected) in [
        (
            "export class A {}",
            "line 1: expected `default`, a declaration",
        ),
        (
            "export * from './a';",
            "line 1: expected `default`, a declaration",
        ),
        ("export { a } from './a';", "line 1: `export ... from`"),
        ("export { a };", "line 1: `a` is not declared"),
        (
            "export const a = 1;\nexport { a };",
            "line 2: `a` is exported twice",
        ),
        (
            "export default 1;\nexport default 2;",
            "line 2: `default` is exported twice",
        ),
        ("export const a = 1;", "module.exports must be"),
        ("if (true) { export default 1; }", "line 1: `export`"),
        (
            "module.exports = 1;\nexports.a = 2;",
            "line 2: `exports` is no longer",
        ),
        (
            "export default 1;\nmodule.exports = 2;",
            "line 2: `module` is not defined",
        ),
        (
            "module.exports.a = 1;\nexport default 2;",
            "line 1: `module` is not defined",
        ),
    ] {
        let error = refusal(source);
        assert!(error.contains(expected), "{source}: {error}");
    }

    let side = |operator: &str| {
        rule(
            &format!("const op = '{operator}';"),
            "prec[op === '**' ? 'right' : 'left'](2, 'a')",
        )["type"]
            .clone()
    };
    assert_eq!(side("**"), "PREC_RIGHT");
    assert_eq!(side("+"), "PREC_LEFT");
    assert_eq!(
        rule("", "token['immediate']('a')")["type"],
        "IMMEDIATE_TOKEN"
    );
    let error = refusal(
        "module.exports = grammar({ name: 't', rules: { a: $ =>\n prec['up'](1, 'a') } });",
    );
    assert!(
        error.contains("line 2") && error.contains("prec.up"),
        "{error}"
    );

    for (value, expected) in [
        ("'x'", "string"),
        ("1", "number"),
        ("!0", "boolean"),
        ("undefined", "undefined"),
        ("missing", "undefined"),
        ("null", "object"),
        ("[]", "object"),
        ("/x/", "object"),
        ("$.other", "object"),
        ("$.absent", "object"),
        ("seq", "function"),
        ("(() => 1)", "function"),
    ] {
        assert_eq!(rule("", &format!("typeof {value}")), string(expected));
    }
}

#[test]
fn pushed_items_are_visible_through_every_name_of_an_array() {
    let members = |declarations: &str| rule(declarations, "seq(...list)")["members"].clone();
    let expected = json!([string("a"), string("b"), string("c")]);
    for declarations in [
        "const list = ['a']; list.push('b', 'c');",
        "const list = ['a']; const same = list; same.push(...['b', 'c']);",
        "const table = { list: ['a'] }; const { list } = table; table.list.push('b'); list.push('c');",
        "const list = ['a']; ['b', 'c'].forEach(x => list.push(x));",
        "const list = ['a']; ['b', 'c'].map((x, i, all) => { list.push(all[i]); });",
        // A loop reaches the items that its own body appends.
        "const list = []; const from = ['a']; for (const x of from) { list.push(x); if (x === 'a') { from.push('b', 'c'); } }",
        // A callback method stops at the original length.
        "const list = ['a', 'b']; list.forEach(x => { if (x === 'a') { list.push('c'); } });",
    ] {
        assert_eq!(members(declarations), expected, "{declarations}");
    }
    assert_eq!(
        rule("const list = ['a'];", "prec(list.push('b', 'c'), 'x')")["value"],
        3
    );

    let grammar = "\nmodule.exports = grammar({ name: 't', rules: { a: $ => 'a' } });";
    for (declarations, expected) in [
        // Values stay acyclic, and nesting stays bounded.
        ("const a = [];\na.push(a);", "line 2: cannot push"),
        (
            "const a = []; const b = [a];\na.push(b);",
            "line 2: cannot push",
        ),
        (
            "const a = []; const b = { a };\na.push([b]);",
            "line 2: cannot push",
        ),
        (
            "const a = [1]; for (const x of a) { a.push(x); }",
            "more than",
        ),
        (
            "const a = [1]; for (const x of a) { a.push(...a); }",
            "more than",
        ),
        (
            "seq('a').members.push('b');",
            "line 1: cannot push to the members of a rule",
        ),
    ] {
        let error = refusal(&format!("{declarations}{grammar}"));
        assert!(error.contains(expected), "{declarations}: {error}");
    }
}

#[test]
fn expressions_built_from_text_are_escaped_as_javascript_does() {
    for (text, expected) in [
        (r"'a/b'", r"a\/b"),
        (r"'[/]/'", r"[/]\/"),
        (r"'a\\/b'", r"a\/b"),
        (r"'[\\]/]/'", r"[\]/]\/"),
        (r"'x\ny\\\nz'", r"x\ny\nz"),
        ("''", "(?:)"),
    ] {
        let pattern = rule("", &format!("new RegExp({text})"));
        assert_eq!(pattern["value"], expected, "{text}");
    }
}

/// Files of one test, written below a temporary directory.
fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = directory.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    directory
}

fn evaluate_project(entry: &str, files: &[(&str, &str)]) -> anyhow::Result<Value> {
    let directory = project(files);
    evaluate_grammar_js_file(&directory.path().join(entry)).map(|grammar| grammar.document)
}

fn project_refusal(entry: &str, files: &[(&str, &str)]) -> String {
    format!("{:#}", evaluate_project(entry, files).unwrap_err())
}

const DIALECTS: &str = "module.exports = function define(dialect) {
    if (dialect !== 'big' && dialect !== 'small') {
        throw new Error(`no ${dialect}`);
    }
    return grammar({ name: dialect, rules: { start: $ => dialect } });
};";

#[test]
fn a_required_module_can_define_the_grammar() {
    for (specifier, module) in [
        ("../common/define.js", "common/define.js"),
        ("../common/define", "common/define.js"),
        ("../common/define", "common/define/index.js"),
        ("./define", "big/define.js"),
        (".", "big/index.js"),
        ("shared/define", "node_modules/shared/define.js"),
        ("@scope/shared", "node_modules/@scope/shared/index.js"),
    ] {
        let entry = format!("module.exports = require('{specifier}')('big');");
        let document = evaluate_project(
            "big/grammar.js",
            &[("big/grammar.js", &entry), (module, DIALECTS)],
        )
        .unwrap_or_else(|error| panic!("{specifier}: {error:#}"));
        assert_eq!(document["rules"]["start"], string("big"), "{specifier}");
    }
    let entry = "const define = require('./define');\nmodule.exports = define('huge');";
    let error = project_refusal(
        "grammar.js",
        &[("grammar.js", entry), ("define.js", DIALECTS)],
    );
    assert!(error.contains("line 3 of "), "{error}");
    assert!(
        error.contains("define.js: grammar.js threw: no huge"),
        "{error}"
    );
}

/// The older readers skip statements that they don't know. A grammar that
/// stops itself must not reach them.
#[test]
fn a_grammar_that_stops_itself_builds_no_parser() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("grammar.js");
    for (statement, reason) in [
        (
            "if (true) throw new Error('unsupported version');",
            "grammar.js threw: unsupported version",
        ),
        ("const f = () => f(); f();", "nest more than"),
        (
            "const f = n => n === 0 ? 0 : [f(n - 1), f(n - 1)]; f(40);",
            "evaluates more than",
        ),
    ] {
        let source = format!(
            "{statement}\nmodule.exports = grammar({{ name: 'stopped', rules: {{ start: $ => 'a' }} }});"
        );
        std::fs::write(&path, source).unwrap();
        let options = BuildOptions {
            out_dir: directory.path().display().to_string(),
            emit_artifacts: false,
            compress_tables: true,
        };
        let error = match build_parser_from_grammar_js(&path, options) {
            Ok(_) => panic!("`{statement}` was skipped"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn modules_run_once_and_are_reported() {
    let directory = project(&[
        (
            "grammar.js",
            "const { list } = require('./list'); require('./left'); require('./right.js');
            module.exports = grammar({ name: 't', rules: { start: $ => seq(...list) } });",
        ),
        ("left.js", "require('./list').list.push('left');"),
        ("right.js", "require('./list.js').list.push('right');"),
        (
            "list.js",
            "exports.list = ['first'];\nmodule.exports.other = 1;",
        ),
        ("unused.js", "while (true) {}"),
    ]);
    let grammar = evaluate_grammar_js_file(&directory.path().join("grammar.js")).unwrap();
    assert_eq!(
        grammar.document["rules"]["start"]["members"],
        json!([string("first"), string("left"), string("right")])
    );
    let root = directory.path().canonicalize().unwrap();
    let files: Vec<_> = grammar
        .files
        .iter()
        .map(|path| path.strip_prefix(&root).unwrap().to_str().unwrap())
        .collect();
    assert_eq!(files, ["grammar.js", "list.js", "left.js", "right.js"]);
}

#[test]
fn a_grammar_can_export_its_helpers() {
    let base = "module.exports = grammar({ name: 'base', rules: { start: $ => 'a' } });
        module.exports.LEVEL = { add: 3 };
        module.exports.twice = x => seq(x, x);";
    for (import, level, twice) in [
        (
            "const base = require('./base');",
            "base.LEVEL",
            "base.twice",
        ),
        (
            "const { LEVEL, twice } = require('./base');",
            "LEVEL",
            "twice",
        ),
    ] {
        let entry = format!(
            "{import}\nmodule.exports = grammar(require('./base'), {{ name: 't', rules: {{ more: $ => prec({level}.add, {twice}('b')) }} }});"
        );
        let document =
            evaluate_project("grammar.js", &[("grammar.js", &entry), ("base.js", base)]).unwrap();
        assert_eq!(
            document["rules"]["more"],
            json!({"type": "PREC", "value": 3, "content": {
                "type": "SEQ", "members": [string("b"), string("b")]
            }})
        );
        assert_eq!(document["rules"]["start"], string("a"));
    }
}

/// The expected document was written by Tree-sitter's `dsl.js` from the same
/// two files.
#[test]
fn an_extension_evaluates_as_tree_sitter_does() {
    let document = evaluate_project(
        "dialect/grammar.js",
        &[
            (
                "dialect/grammar.js",
                include_str!("fixtures/grammar_extension/dialect.js"),
            ),
            (
                "node_modules/base-grammar/grammar.js",
                include_str!("fixtures/grammar_extension/base.js"),
            ),
        ],
    )
    .unwrap();
    let mut expected: Value =
        serde_json::from_str(include_str!("fixtures/grammar_extension/dialect.json")).unwrap();
    expected.as_object_mut().unwrap().remove("$schema");
    assert_eq!(document, expected);
    let order = |document: &Value| {
        let rules = document["rules"].as_object().unwrap();
        rules.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(order(&document), order(&expected));
}

#[test]
fn a_package_beside_the_grammar_supplies_its_base() {
    let entry = "const base = require('tree-sitter-base/grammar');
        module.exports = grammar(base, { name: 't', rules: {} });";
    let base = "module.exports = grammar({ name: 'base', rules: { start: $ => 'a' } });";
    let other = "module.exports = grammar({ name: 'other', rules: { start: $ => 'b' } });";
    let sibling = ("tree-sitter-base/grammar.js", base);
    let files = [
        ("tree-sitter-t/dialect/grammar.js", entry),
        ("tree-sitter-t/package.json", "{}"),
        sibling,
    ];
    let document = evaluate_project(files[0].0, &files).unwrap();
    assert_eq!(document["inherits"], "base");
    // An installed package wins over a sibling.
    let installed = ("node_modules/tree-sitter-base/grammar.js", other);
    let document = evaluate_project(files[0].0, &[files[0], files[1], sibling, installed]).unwrap();
    assert_eq!(document["inherits"], "other");
    // A sibling of an inner directory is not a sibling of the package.
    let inner = ("tree-sitter-t/tree-sitter-base/grammar.js", base);
    let error = project_refusal(files[0].0, &[files[0], files[1], inner]);
    assert!(error.contains("cannot find module"), "{error}");
}

#[test]
fn a_module_that_cannot_load_says_why() {
    let error = project_refusal(
        "a/grammar.js",
        &[(
            "a/grammar.js",
            "\nconst x = require('tree-sitter-none/grammar');",
        )],
    );
    for expected in [
        "line 2: cannot find module `tree-sitter-none/grammar`",
        "node_modules",
    ] {
        assert!(error.contains(expected), "{error}");
    }
    let error = project_refusal("grammar.js", &[("grammar.js", "require('./none');")]);
    assert!(
        error.contains("cannot find module `./none`") && error.contains("/index.js"),
        "{error}"
    );

    let error = project_refusal(
        "grammar.js",
        &[
            ("grammar.js", "require('./one');"),
            ("one.js", "require('./two');"),
            ("two.js", "\nrequire('./one');"),
        ],
    );
    assert!(error.contains("line 2 of "), "{error}");
    assert!(error.contains("requires itself"), "{error}");
    assert!(error.contains("one.js -> "), "{error}");
    let own = project_refusal("grammar.js", &[("grammar.js", "require('./grammar');")]);
    assert!(own.contains("requires itself"), "{own}");

    for (specifier, expected) in [
        ("''", "module specifier"),
        ("'/etc/passwd'", "module specifier"),
        ("'C:\\\\x'", "module specifier"),
        ("'.\\\\x'", "module specifier"),
        ("'x\\0y'", "module specifier"),
        ("'file:///x.js'", "module specifier"),
        ("'x/../../../etc/passwd'", "module specifier"),
        ("'x/./y'", "module specifier"),
        ("'...'", "cannot find module"),
        ("'./data.json'", "only `.js` and `.mjs` files"),
        ("'./folder.js'", "cannot find module"),
        ("1", "needs a string"),
        ("", "needs a string"),
        ("'./bytes'", "UTF-8"),
        ("'./broken'", "broken.js: line 2: "),
    ] {
        let directory = project(&[
            ("grammar.js", &format!("require({specifier});")),
            ("data.json", "{}"),
            ("folder.js/inner.js", ""),
            ("broken.js", "\nconst = 1;"),
        ]);
        std::fs::write(directory.path().join("bytes.js"), b"\xff\xfe").unwrap();
        let error = evaluate_grammar_js_file(&directory.path().join("grammar.js")).unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains(expected), "{specifier}: {error}");
        assert!(error.starts_with("line 1: "), "{specifier}: {error}");
    }

    // Source text alone has no place to look from.
    assert!(refusal("require('./x');").contains("evaluate_grammar_js_file"));
    assert!(evaluate_grammar_js_file(std::path::Path::new("no/such/grammar.js")).is_err());
}

#[test]
fn an_extension_names_what_its_base_lacks() {
    let base = "module.exports = grammar({ name: 'base', rules: { start: $ => 'a' } });";
    let refuse = |base: &str, options: &str| {
        let entry = format!("\nmodule.exports = grammar(require('./base'), {{ {options} }});");
        project_refusal("grammar.js", &[("grammar.js", &entry), ("base.js", base)])
    };
    for (base, options, expected) in [
        (base, "name: 't'", "`rules`"),
        (base, "rules: {}", "`name`"),
        (
            base,
            "name: 't', rules: { more: ($, previous) => choice(previous, 'b') }",
            "undefined",
        ),
        (base, "name: 't', rules: { more: $ => $.absent }", "absent"),
        (
            base,
            "name: 't', rules: {}, precedences: ($, previous) => previous.concat([[$.absent]])",
            "absent",
        ),
        (
            "exports.a = 1;",
            "name: 't', rules: {}",
            "extends an object",
        ),
        ("", "name: 't', rules: {}", "extends an object"),
        (
            "module.exports = () => 1;",
            "name: 't', rules: {}",
            "extends a function",
        ),
        (
            "export default grammar({ name: 'base', rules: { a: $ => 'a' } });",
            "name: 't', rules: {}",
            "extends an object",
        ),
    ] {
        let error = refuse(base, options);
        assert!(error.contains(expected), "{options}: {error}");
        assert!(error.contains("line 2"), "{options}: {error}");
    }
}

/// Requires nest, and each one parses a file, inside the same stack bound.
#[test]
fn module_loading_is_bounded() {
    let directory = project(&[("wide.js", "")]);
    let write = |name: &str, text: &str| {
        std::fs::write(directory.path().join(name), text).unwrap();
        directory.path().join(name)
    };
    let nested = format!("const a = {}1{};", "(".repeat(90), ")".repeat(90));
    let mut entries = Vec::new();
    // A long chain of modules that each require the next while they load.
    for index in 0..200 {
        let next = index + 1;
        write(&format!("m{index}.js"), &format!("require('./m{next}');"));
    }
    write("m200.js", &nested);
    entries.push(directory.path().join("m0.js"));
    // Many modules side by side.
    for index in 0..200 {
        write(&format!("w{index}.js"), "");
    }
    let wide: String = (0..200).map(|i| format!("require('./w{i}');\n")).collect();
    entries.push(write("wide.js", &wide));
    // One large file.
    write("large.js", &" ".repeat((4 << 20) + 1));
    entries.push(write("reads_large.js", "require('./large');"));
    entries.push(directory.path().join("large.js"));
    // One module, looked up again and again.
    entries.push(write(
        "again.js",
        "const all = [1]; for (const x of all) { all.push(x); require('./w0'); }",
    ));
    // Every call depth, each ending in a file that nests as far as it can.
    write("deep.js", &nested);
    for depth in 0..70 {
        entries.push(write(
            &format!("d{depth}.js"),
            &format!(
                "function f(n) {{ return n < 1 ? require('./deep') : f(n - 1); }}\nf({depth});"
            ),
        ));
    }
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            for (index, entry) in entries.iter().enumerate() {
                let error = format!("{:#}", evaluate_grammar_js_file(entry).unwrap_err());
                let bounded = ["more than", "larger than", "too long"];
                let bounded = bounded.iter().any(|text| error.contains(text));
                let finished = index >= 5 && error.contains("does not assign");
                assert!(bounded || finished, "{}: {error}", entry.display());
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_grammar_document_with_a_malformed_member_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("grammar.json");
    let build = |document: &Value| {
        std::fs::write(&path, document.to_string()).unwrap();
        build_parser_from_grammar_json(
            &path,
            BuildOptions {
                out_dir: directory.path().display().to_string(),
                emit_artifacts: false,
                compress_tables: true,
            },
        )
    };
    let mut valid = json!({"name": "t", "rules": {"start": string("a")}});
    build(&valid).unwrap();
    for (member, value) in [
        ("extras", json!("\\s")),
        ("externals", json!({})),
        ("precedences", json!(["a"])),
        ("conflicts", json!(["start"])),
        ("inline", json!([1])),
        ("supertypes", json!("start")),
        ("rules", json!([])),
    ] {
        let kept = valid.clone();
        valid[member] = value;
        let error = format!("{:#}", build(&valid).unwrap_err());
        assert!(error.contains(&format!("`{member}` must be")), "{error}");
        valid = kept;
    }
}

#[test]
fn a_parser_can_be_built_from_a_grammar_with_modules() {
    let directory = project(&[
        (
            "t/grammar.js",
            "module.exports = grammar(require('../base'), { name: 't', rules: { word: $ => /[a-z]+/ } });",
        ),
        (
            "base.js",
            "module.exports = grammar({ name: 'base', rules: { start: $ => repeat1($.word), word: $ => /[0-9]+/ } });",
        ),
    ]);
    let build = |entry: &str| {
        build_parser_from_grammar_js(
            &directory.path().join(entry),
            BuildOptions {
                out_dir: directory.path().display().to_string(),
                emit_artifacts: false,
                compress_tables: true,
            },
        )
    };
    let result = build("t/grammar.js").unwrap();
    assert_eq!(result.grammar_name, "t");
    std::fs::remove_file(directory.path().join("base.js")).unwrap();
    let error = format!("{:#}", build("t/grammar.js").unwrap_err());
    assert!(error.contains("cannot find module `../base`"), "{error}");
}
