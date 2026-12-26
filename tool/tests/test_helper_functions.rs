//! Assert the admitted inline-helper expansions before conversion. A
//! nonempty IR alone cannot distinguish a list from its first item.
use adze_tool::grammar_js::{GrammarJsConverter, GrammarJsParserV3};
use serde_json::{Value, json};

fn symbol(name: &str) -> Value {
    json!({ "type": "SYMBOL", "name": name })
}

fn literal(value: &str) -> Value {
    json!({ "type": "STRING", "value": value })
}

fn comma_list(name: &str) -> Value {
    json!({ "type": "SEQ", "members": [
        symbol(name),
        { "type": "REPEAT", "content": {
            "type": "SEQ", "members": [literal(","), symbol(name)],
        } },
    ] })
}

fn delimited(left: &str, content: Value, right: &str) -> Value {
    json!({ "type": "SEQ", "members": [literal(left), content, literal(right)] })
}

fn check_expansion(grammar: &str, start: &str, expected: Value) {
    let parsed = GrammarJsParserV3::new(grammar.to_owned()).parse().unwrap();
    assert_eq!(
        serde_json::to_value(&parsed.rules[start]).unwrap(),
        expected
    );
    let converted = GrammarJsConverter::new(parsed).convert().unwrap();
    converted.validate().unwrap();
    let id = converted.find_symbol_by_name(start).unwrap();
    assert_eq!(converted.start_symbol(), Some(id));
    assert!(!converted.rules[&id].is_empty());
    assert!(converted.rules.len() >= 2);
}

#[test]
fn test_comma_sep_helper() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',

    rules: {
        list: $ => {
            const commaSep = (rule) => optional(seq(rule, repeat(seq(',', rule))));
            return commaSep($.expression);
        },

        expression: $ => /[a-z]+/
    }
});
"#;
    check_expansion(
        grammar,
        "list",
        json!({ "type": "OPTIONAL", "value": comma_list("expression") }),
    );
}

#[test]
fn test_comma_sep1_helper() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',

    rules: {
        list: $ => {
            const commaSep1 = (rule) => seq(rule, repeat(seq(',', rule)));
            return commaSep1($.item);
        },

        item: $ => /\w+/
    }
});
"#;
    check_expansion(grammar, "list", comma_list("item"));
}

#[test]
fn test_parens_helper() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',

    rules: {
        expression: $ => {
            const parens = (rule) => seq('(', rule, ')');
            return choice(
                $.number,
                parens($.expression)
            );
        },

        number: $ => /\d+/
    }
});
"#;
    check_expansion(
        grammar,
        "expression",
        json!({
            "type": "CHOICE",
            "members": [symbol("number"), delimited("(",symbol("expression"),")")],
        }),
    );
}

#[test]
fn custom_local_and_shadowed_builtin_use_the_authored_expressions() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',
    rules: {
        program: $ => {
            const commaSep = (rule) => seq(rule, repeat(seq(';', rule)));
            const angleWrap = (rule) => seq('<', rule, '>');
            return angleWrap(commaSep($.statement));
        },
        statement: $ => /[a-z]+/
    }
});
"#;
    let list = json!({ "type": "SEQ", "members": [
        symbol("statement"),
        { "type": "REPEAT", "content": {
            "type": "SEQ", "members": [literal(";"), symbol("statement")],
        } },
    ] });
    check_expansion(grammar, "program", delimited("<", list, ">"));
    // Without the local declaration the built-in is optional and uses
    // commas. A local helper cannot be mistaken for that default.
    let builtin = grammar.replace("const commaSep =", "const unused =");
    let default_list = json!({ "type": "OPTIONAL", "value": comma_list("statement") });
    check_expansion(&builtin, "program", delimited("<", default_list, ">"));

    let undeclared = grammar.replace("const angleWrap =", "const unused =");
    let error = GrammarJsParserV3::new(undeclared).parse().unwrap_err();
    assert!(format!("{error:#}").contains("angleWrap"), "{error:#}");
}

#[test]
fn repeated_local_calls_keep_the_shadowed_separator() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',
    rules: {
        program: $ => {
            const commaSep = (rule) => seq(rule, repeat(seq(';', rule)));
            return seq(commaSep($.item), ':', commaSep($.word));
        },
        item: $ => /[0-9]+/,
        word: $ => /[a-z]+/
    }
});
"#;
    let semicolon_list = |name| {
        json!({ "type": "SEQ", "members": [
        symbol(name),
        { "type": "REPEAT", "content": {
            "type": "SEQ", "members": [literal(";"), symbol(name)],
        } },
    ] })
    };
    check_expansion(
        grammar,
        "program",
        json!({ "type": "SEQ", "members": [
        semicolon_list("item"), literal(":"), semicolon_list("word")
    ] }),
    );
}

#[test]
fn parameter_substitution_preserves_literals_patterns_and_properties() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',
    rules: {
        program: $ => {
            const wrap = (item) => seq('item', /item/, $.item, item);
            return wrap('x');
        },
        item: $ => 'i'
    }
});
"#;
    check_expansion(
        grammar,
        "program",
        json!({ "type": "SEQ", "members": [
        literal("item"), { "type": "PATTERN", "value": "item" },
        symbol("item"), literal("x")
    ] }),
    );
}

#[test]
fn helper_names_are_not_matched_inside_literal_calls_or_identifier_suffixes() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',
    rules: {
        program: $ => {
            const Wrap = (a) => seq('<', a, '>');
            const innerWrap = (a) => seq('(', a, ')');
            return seq('Wrap($.item)', innerWrap(Wrap(seq(')', /[)]/, $.item))));
        },
        item: $ => 'i'
    }
});
"#;
    let nested = json!({ "type": "SEQ", "members": [
        literal(")"), { "type": "PATTERN", "value": "[)]" }, symbol("item")
    ] });
    check_expansion(
        grammar,
        "program",
        json!({ "type": "SEQ", "members": [
        literal("Wrap($.item)"), delimited("(", delimited("<", nested, ">"), ")")
    ] }),
    );
}

#[test]
fn local_helpers_use_the_definition_scope_and_the_complete_return_statement() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',
    rules: {
        program: $ => {
            const outer = word =>
                seq('return ;', inner(word), /[;)]/);
            const inner = (word) => seq('é', word, $.word);
            return outer /* ';' */ (seq('const table = [', $.word))
        },
        word: $ => 'i'
    }
});
"#;
    let argument = json!({ "type": "SEQ", "members": [
        literal("const table = ["), symbol("word")
    ] });
    check_expansion(
        grammar,
        "program",
        json!({ "type": "SEQ", "members": [
        literal("return ;"),
        { "type": "SEQ", "members": [literal("é"), argument, symbol("word")] },
        { "type": "PATTERN", "value": "[;)]" }
    ] }),
    );
}

#[test]
fn discarding_a_static_argument_does_not_change_the_call_signature() {
    let source = r#"
const PREC = { high: 3 };
module.exports = grammar({
    name: 'demo',
    rules: {
        root: $ => {
            const mark = level => prec(level, $.item);
            return mark(2);
        },
        item: $ => 'x'
    }
});
"#;
    let expected = |level| json!({"type":"PREC","value":level,"content":symbol("item")});
    check_expansion(source, "root", expected(2));
    let fixed = source.replace("prec(level,", "prec(1,");
    for arg in [
        "2",
        "-1",
        "PREC.high",
        "true",
        "false",
        "$.item",
        "seq('x', 'y')",
    ] {
        check_expansion(
            &fixed.replace("mark(2)", &format!("mark({arg})")),
            "root",
            expected(1),
        );
    }
    for arg in [
        "1 + 2",
        "2147483648",
        "PREC.unknown",
        "missing()",
        "false || other",
    ] {
        let text = fixed.replace("mark(2)", &format!("mark({arg})"));
        let err = GrammarJsParserV3::new(text).parse().unwrap_err();
        assert!(
            format!("{err:#}").contains("Invalid unused argument to inline helper mark"),
            "{arg}: {err:#}"
        );
    }
}

#[test]
fn used_and_discarded_precedence_constants_require_real_declarations() {
    let source = r#"module.exports = grammar({
        name: 'demo',
        precedences: $ => [['missing()', 'high']],
        rules: {
            root: $ => {
                const mark = level => prec(level, $.item);
                return mark(PREC.high);
            },
            item: $ => 'x'
        }
    });"#;
    let fixed = source.replace("prec(level,", "prec(1,");
    for (body, expected) in [(source, -3), (fixed.as_str(), 1)] {
        for declaration in [
            "const PREC={high:-3};",
            "const other = {}; const PREC = { high: -3, };",
            "const /*é*/ PREC = /* } */ { /* high: 9 */ high: -3 };",
            "const other = 'const PREC = { high: 9 };'; const PREC = {high:-3};",
        ] {
            check_expansion(
                &format!("{declaration}\n{body}"),
                "root",
                json!({"type":"PREC","value":expected,"content":symbol("item")}),
            );
        }
        for preamble in [
            "// const PREC = { high: 3 };",
            "const PREC = { /* high: 3 */ low: 1 };",
            "const PREC = { high: 3 + missing() };",
            "const text = 'const PREC = { high: 3 };';",
            "function ignored() { const PREC = { high: 3 }; }",
            "const p = /const PREC = { high: 3 }/;",
            "const PREC = { high: 3 } || other;",
        ] {
            let err = GrammarJsParserV3::new(format!("{preamble}\n{body}"))
                .parse()
                .unwrap_err();
            assert!(format!("{err:#}").contains("PREC"), "{preamble}: {err:#}");
        }
        let call = body.replace("PREC.high", "PREC.missing()");
        let err = GrammarJsParserV3::new(call).parse().unwrap_err();
        assert!(format!("{err:#}").contains("PREC.missing()"), "{err:#}");
    }
    for call in [
        source.replace("PREC.high", "missing()"),
        fixed.replace("PREC.high", "prec(missing(), $.item)"),
    ] {
        let err = GrammarJsParserV3::new(call).parse().unwrap_err();
        assert!(format!("{err:#}").contains("missing()"), "{err:#}");
    }
    check_expansion(
        &source.replace("PREC.high", "'missing()'"),
        "root",
        json!({"type": "PREC", "value": 1, "content":symbol("item")}),
    );
}

#[test]
fn precedence_groups_respect_quoted_brackets_and_ignore_property_text_in_leaves() {
    let labels = r#"module.exports = grammar({
        name: 'demo', precedences: $ => [['call', 'postfix]', 'x,y']],
        rules: {root:$=>prec('call', $.item), item:$=>'x'}
    });"#;
    for name in ["call", "postfix]", "x,y"] {
        check_expansion(
            &labels.replace("prec('call',", &format!("prec('{name}',")),
            "root",
            json!({"type":"PREC","value":1,"content":symbol("item")}),
        );
    }
    let decoy = r#"module.exports = grammar({name:'demo',
        rules:{root:$=>{return "precedences: $ => [['a' + 'b']]";},item:$=>'x'}
    });"#;
    check_expansion(decoy, "root", literal("precedences: $ => [['a' + 'b']]"));
}

#[test]
fn unsupported_local_definitions_and_calls_are_named_errors() {
    for (block, expected) in [
        ("const h = x => h(x); return h('x');", "nested calls"),
        (
            "const h = x => g(x); const g = y => h(y); return h('x');",
            "nested calls",
        ),
        ("const h = x => x; return h();", "h expects one argument"),
        (
            "const h = x => x; return h('x', 'y');",
            "h expects one argument",
        ),
        (
            "const h = x => x; const h = y => y; return h('x');",
            "Duplicate inline helper h",
        ),
        (
            "const h = (x,y) => x; return h('x','y');",
            "unary const arrow",
        ),
        ("return 'a'; return 'b';", "after grammar return"),
        ("return\n'a';", "on the return line"),
        ("const $ = x => x; return $('x');", "shadow"),
        ("const h = x => x; return h('x') || 'y';", "Unexpected text"),
    ] {
        let grammar =
            format!("module.exports = grammar({{name:'demo', rules:{{root:$=>{{{block}}}}}}});");
        let err = GrammarJsParserV3::new(grammar).parse().unwrap_err();
        let message = format!("{err:#}");
        assert!(
            message.contains("root") && message.contains(expected),
            "{block} => {message}"
        );
    }
}

#[test]
fn v3_enforces_the_direct_helper_depths_used_by_the_file_builder() {
    for (name, count) in [("optional", 64), ("commaSep1", 12)] {
        for depth in [count, count + 1, 2048] {
            let grammar = format!(
                "module.exports = grammar({{name:'demo',rules:{{root:$=>{}'x'{}}}}});",
                format!("{name}(").repeat(depth),
                ")".repeat(depth)
            );
            let result = GrammarJsParserV3::new(grammar).parse();
            if depth == count {
                result.unwrap();
            } else {
                let err = result.unwrap_err();
                assert!(
                    format!("{err:#}").contains(&format!("{count} nested")),
                    "{err:#}"
                );
            }
        }
    }
    let many = format!(
        "module.exports = grammar({{name:'demo',rules:{{root:$=>choice({})}}}});",
        "'雪',".repeat(2048)
    );
    let parsed = GrammarJsParserV3::new(many).parse().unwrap();
    assert!(
        matches!(&parsed.rules["root"], adze_tool::grammar_js::Rule::Choice { members } if members.len() == 2048)
    );
}

#[test]
fn direct_and_block_arms_agree_on_zero_argument_leaves_at_the_limit() {
    use adze_tool::grammar_js::parse_grammar_js_v2;
    for leaf in ["blank()", "seq()", "choice()", "'x'", "/[()]/"] {
        for depth in [64, 65] {
            let body = format!("{}{leaf}{}", "optional(".repeat(depth), ")".repeat(depth));
            let wrap = |body: &str| {
                format!("module.exports = grammar({{name:'demo',rules:{{root:$=>{body}}}}});")
            };
            let direct = wrap(&body);
            let block = wrap(&format!("{{ return {body}; }}"));
            for (path, parsed) in [
                ("v2", parse_grammar_js_v2(&direct)),
                ("v3", GrammarJsParserV3::new(direct.clone()).parse()),
                ("block", GrammarJsParserV3::new(block).parse()),
            ] {
                if depth == 64 {
                    parsed.unwrap_or_else(|error| panic!("{path} {leaf}: {error:#}"));
                } else {
                    let error = parsed.unwrap_err();
                    assert!(
                        format!("{error:#}").contains("64 nested"),
                        "{path} {leaf}: {error:#}"
                    );
                }
            }
        }
    }
}

#[test]
fn implicit_alias_flags_follow_the_target_kind_in_both_importers() {
    use adze_tool::grammar_js::{Rule, parse_grammar_js_v2};
    let grammar = "module.exports = grammar({name:'demo',rules:{root:$=>seq(alias('a','tag'),alias('b',$._tag)),_tag:$=>'t'}});";
    for parsed in [
        parse_grammar_js_v2(grammar),
        GrammarJsParserV3::new(grammar.into()).parse(),
    ] {
        let parsed = parsed.unwrap();
        let Rule::Seq { members } = &parsed.rules["root"] else {
            panic!("expected sequence")
        };
        assert_eq!(members.len(), 2);
        for (entry, (target, flag)) in members.iter().zip([("tag", false), ("_tag", true)]) {
            assert!(
                matches!(entry, Rule::Alias { value, named, .. } if value == target && *named == flag),
                "{entry:?}"
            );
        }
    }
}

#[test]
fn aliases_in_helper_bodies_keep_their_target_and_boolean_flag() {
    use adze_tool::grammar_js::Rule;
    let js = r#"module.exports = grammar({name:'demo',rules:{
        root:$=>{
            const label = x => alias(x, 'tag', false);
            return seq(label('a'), alias('b', $.tag, true));
        },
        tag:$=>'t'
    }});"#;
    let parsed = GrammarJsParserV3::new(js.to_owned()).parse().unwrap();
    let Rule::Seq { members } = &parsed.rules["root"] else {
        panic!("expected sequence")
    };
    assert_eq!(members.len(), 2);
    for (entry, (literal, flag)) in members.iter().zip([("a", false), ("b", true)]) {
        assert!(matches!(entry, Rule::Alias { content, value, named }
            if value == "tag" && *named == flag
                && matches!(&**content, Rule::String {value} if value == literal)));
    }
}

#[test]
fn test_multiple_helpers() {
    let grammar = r#"
module.exports = grammar({
    name: 'test',

    rules: {
        program: $ => {
            const commaSep = (rule) => optional(seq(rule, repeat(seq(',', rule))));
            const braces = (rule) => seq('{', rule, '}');

            return braces(commaSep($.statement));
        },

        statement: $ => /[a-z]+/
    }
});
"#;
    check_expansion(
        grammar,
        "program",
        delimited(
            "{",
            json!({ "type": "OPTIONAL", "value": comma_list("statement") }),
            "}",
        ),
    );
}
