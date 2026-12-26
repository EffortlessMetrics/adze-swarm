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
