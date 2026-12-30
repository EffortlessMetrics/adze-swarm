//! Build an upstream C parser from each shared grammar, and two Adze parsers:
//! one from Adze's own rules and one from a Tree-sitter `grammar.js`.
use adze_ir::{
    Associativity, FieldId, Grammar, PrecedenceKind, ProductionId, Rule, Symbol, SymbolId, Token,
    TokenPattern,
};
use adze_tool::pure_rust_builder::{build_parser_from_grammar_js, build_parser_from_grammar_json};
use grammars::{IMPORTED, SPECS, Spec};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

#[path = "src/grammars.rs"]
mod grammars;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo::rustc-cfg=adze_unsafe_attrs");
    let out = std::env::var("OUT_DIR").unwrap();
    let out = Path::new(&out);
    let headers = out.join("tree_sitter");
    std::fs::create_dir_all(&headers).unwrap();
    std::fs::write(headers.join("parser.h"), tree_sitter::PARSER_HEADER).unwrap();
    let mut compiler = cc::Build::new();
    compiler.std("c11").include(out);
    let (mut modules, mut entries, mut rows) = (String::new(), String::new(), String::new());
    let mut imported = String::new();
    for (spec, native_too) in SPECS
        .iter()
        .map(|spec| (spec, true))
        .chain(IMPORTED.iter().map(|spec| (spec, false)))
    {
        let name = spec.name;
        assert!(!spec.inputs.is_empty(), "{name} is never parsed");
        let source = out.join(format!("{name}.c"));
        let (c, conflicts) = upstream(spec);
        std::fs::write(&source, c).unwrap();
        compiler.file(source);
        writeln!(entries, "fn tree_sitter_{name}() -> *const ();").unwrap();

        // The imported parser has the same grammar name, so give it its own
        // directory.
        let directory = out.join("imported");
        std::fs::create_dir_all(&directory).unwrap();
        let grammar = directory.join(format!("{name}.js"));
        std::fs::write(&grammar, javascript(spec, &conflicts)).unwrap();
        let options = adze_tool::BuildOptions {
            out_dir: directory.to_str().unwrap().to_owned(),
            ..Default::default()
        };
        let parser = build_parser_from_grammar_js(&grammar, options).unwrap();
        let path = parser.parser_path;
        writeln!(modules, "pub mod imported_{name} {{ include!({path:?}); }}").unwrap();
        writeln!(
            imported,
            "(imported_{name}::parse_document, tree_sitter_{name}),"
        )
        .unwrap();
        if !native_too {
            continue;
        }

        let options = adze_tool::BuildOptions {
            out_dir: out.to_str().unwrap().to_owned(),
            ..Default::default()
        };
        let parser = adze_tool::build_parser(native(spec), options).unwrap();
        std::fs::write(
            out.join(format!("{name}.rs")),
            format!(
                "const GRAMMAR_NAME: &str = {name:?}; {}",
                parser.parser_code
            ),
        )
        .unwrap();
        writeln!(
            modules,
            "pub mod {name} {{ include!(concat!(env!(\"OUT_DIR\"), \"/{name}.rs\")); }}"
        )
        .unwrap();
        writeln!(
            rows,
            "Parsers {{ native: {name}::parse_document, upstream: tree_sitter_{name}, \
             compat: || Language::from_generated({name:?}, &{name}::LANGUAGE_DESCRIPTOR_V2, \
             &{name}::START_IDENTITY).unwrap() }},"
        )
        .unwrap();
    }
    for (name, grammar) in [("recovered", recovered()), ("cyclic", cyclic())] {
        let path = out.join(format!("{name}.json"));
        std::fs::write(&path, grammar.to_string()).unwrap();
        let options = adze_tool::BuildOptions {
            out_dir: out.to_str().unwrap().to_owned(),
            ..Default::default()
        };
        let parser = build_parser_from_grammar_json(&path, options).unwrap();
        let path = parser.parser_path;
        writeln!(modules, "pub mod {name} {{ include!({path:?}); }}").unwrap();
    }
    compiler.compile("ambiguous_reference");
    std::fs::write(
        out.join("parsers.rs"),
        format!(
            "{modules}\nunsafe extern \"C\" {{ {entries} }}\n\
             static PARSERS: &[Parsers] = &[{rows}];\n\
             static IMPORTED_PARSERS: &[(Native, Upstream)] = &[{imported}];"
        ),
    )
    .unwrap();
}

/// For `0999 ab`, recovery inserts tokens without text at the end of the input.
fn recovered() -> Value {
    let text = |value: &str| json!({ "type": "STRING", "value": value });
    let number = json!({ "type": "PATTERN", "value": "[0-9]+" });
    let rule = |name: &str| json!({ "type": "SYMBOL", "name": name });
    let seq = |members: Value| json!({ "type": "SEQ", "members": members });
    let choice = |members: Value| json!({ "type": "CHOICE", "members": members });
    let some = |content: Value| json!({ "type": "REPEAT1", "content": content });
    let immediate = |content: Value| json!({ "type": "IMMEDIATE_TOKEN", "content": content });
    let list = choice(json!([number.clone(), text("if"), rule("_item")]));
    let rules = json!({
        "source": choice(json!([seq(json!([rule("_list"), rule("_item")])), { "type": "BLANK" }])),
        "_list": { "type": "PREC_DYNAMIC", "value": 2, "content": list },
        "_item": seq(json!([
            choice(json!([
                choice(json!([text("("), immediate(number), text("b")])),
                some(rule("_list")),
            ])),
            text("ab"),
        ])),
    });
    json!({
        "name": "recovered", "rules": rules,
        "conflicts": [["source", "_item"], ["_item"]],
        "extras": [{ "type": "PATTERN", "value": "\\s" }],
        "precedences": [], "externals": [], "inline": [], "supertypes": [],
    })
}

/// An `a` alone has infinitely many parses, because `_item` can hold itself.
fn cyclic() -> Value {
    let text = |value: &str| json!({ "type": "STRING", "value": value });
    let item = json!({ "type": "SYMBOL", "name": "_item" });
    let seq = |members: Value| json!({ "type": "SEQ", "members": members });
    let choice = |members: Value| json!({ "type": "CHOICE", "members": members });
    let prefix = choice(json!([text("b"), { "type": "BLANK" }]));
    let rules = json!({
        "source": choice(json!([seq(json!([text("a"), text("c")])), item.clone()])),
        "_item": choice(json!([seq(json!([prefix, item])), text("a")])),
    });
    json!({
        "name": "cyclic", "rules": rules, "conflicts": [["source", "_item"], ["_item"]],
        "extras": [{ "type": "PATTERN", "value": "\\s" }],
        "precedences": [], "externals": [], "inline": [], "supertypes": [],
    })
}

/// Write the grammar as an author of a Tree-sitter grammar would.
fn javascript(spec: &Spec, conflicts: &[Value]) -> String {
    let symbol = |name: &str| match spec.productions(name) {
        Some(_) => format!("$.{name}"),
        None => format!("{name:?}"),
    };
    let mut rules = String::new();
    for (owner, productions) in spec.rules {
        writeln!(rules, "{owner}: $ => choice(").unwrap();
        for production in *productions {
            let members: Vec<_> = production
                .rhs
                .iter()
                .map(|(name, field)| {
                    let content = symbol(name);
                    match (field.and_then(|field| field.strip_prefix('=')), field) {
                        (Some(alias), _) => format!("alias({content}, $.{alias})"),
                        (None, Some(field)) => format!("field({field:?}, {content})"),
                        (None, None) => content,
                    }
                })
                .collect();
            let sequence = format!("seq({})", members.join(", "));
            let body = match (production.level, production.score) {
                (Some(level), _) => format!("prec.left({level}, {sequence})"),
                (None, Some(score)) => format!("prec.dynamic({score}, {sequence})"),
                (None, None) => sequence,
            };
            writeln!(rules, "  {body},").unwrap();
        }
        writeln!(rules, "),").unwrap();
    }
    if spec.has_comments() {
        writeln!(rules, "comment: $ => '#',").unwrap();
    }
    let conflicts: Vec<_> = conflicts
        .iter()
        .map(|conflict| {
            let names = conflict.as_array().unwrap().iter();
            let names: Vec<_> = names.map(|name| symbol(name.as_str().unwrap())).collect();
            format!("[{}]", names.join(", "))
        })
        .collect();
    format!(
        "module.exports = grammar({{ name: {:?}, extras: $ => [{}], \
         conflicts: $ => [{}], rules: {{\n{rules}}} }});",
        spec.name,
        if spec.has_comments() { "$.comment" } else { "" },
        conflicts.join(", "),
    )
}

/// Generate the C parser. Tree-sitter needs each conflict declared, and its
/// error names the rules to declare. Return those too.
fn upstream(spec: &Spec) -> (String, Vec<Value>) {
    let mut rules: serde_json::Map<_, _> = spec
        .rules
        .iter()
        .map(|(owner, productions)| {
            let members: Vec<_> = productions
                .iter()
                .map(|production| {
                    let members: Vec<_> = production
                        .rhs
                        .iter()
                        .map(|(symbol, field)| {
                            let content = if spec.productions(symbol).is_some() {
                                json!({"type": "SYMBOL", "name": symbol})
                            } else {
                                json!({"type": "STRING", "value": symbol})
                            };
                            match (field.and_then(|field| field.strip_prefix('=')), field) {
                                (Some(alias), _) => json!({
                                    "type": "ALIAS", "value": alias, "named": true,
                                    "content": content
                                }),
                                (None, Some(name)) => {
                                    json!({"type": "FIELD", "name": name, "content": content})
                                }
                                (None, None) => content,
                            }
                        })
                        .collect();
                    let sequence = json!({"type": "SEQ", "members": members});
                    let (kind, value) = match (production.level, production.score) {
                        (Some(level), None) => ("PREC_LEFT", level),
                        (None, Some(score)) => ("PREC_DYNAMIC", score),
                        (None, None) => return sequence,
                        (Some(_), Some(_)) => panic!("{owner}: a level and a score"),
                    };
                    json!({"type": kind, "value": value, "content": sequence})
                })
                .collect();
            let choice = json!({"type": "CHOICE", "members": members});
            ((*owner).to_owned(), choice)
        })
        .collect();
    let mut extras = Vec::new();
    if spec.has_comments() {
        rules.insert("comment".into(), json!({"type": "STRING", "value": "#"}));
        extras.push(json!({"type": "SYMBOL", "name": "comment"}));
    }
    let mut conflicts: Vec<Value> = Vec::new();
    loop {
        let grammar = json!({
            "name": spec.name, "rules": rules, "conflicts": conflicts, "extras": extras
        });
        let error = match tree_sitter_generate::generate_parser_for_grammar(
            &grammar.to_string(),
            Some((0, 25, 10)),
        ) {
            Ok((_, source)) => return (source, conflicts),
            Err(error) => error.to_string(),
        };
        let marker = "Add a conflict for these rules: ";
        let (_, names) = error
            .split_once(marker)
            .unwrap_or_else(|| panic!("{}: {error}", spec.name));
        let names = names.lines().next().unwrap();
        let conflict = names
            .split(", ")
            .map(|name| name.trim_matches('`'))
            .collect();
        assert!(!conflicts.contains(&conflict), "{}: {error}", spec.name);
        conflicts.push(conflict);
    }
}

fn native(spec: &Spec) -> Grammar {
    let mut grammar = Grammar::new(spec.name.into());
    let productions = || spec.rules.iter().flat_map(|(_, productions)| *productions);
    let mut ids = BTreeMap::new();
    let mut fields = BTreeMap::new();
    for (symbol, field) in productions().flat_map(|production| production.rhs) {
        if spec.productions(symbol).is_none() && !ids.contains_key(symbol) {
            let id = SymbolId(u16::try_from(ids.len() + 1).unwrap());
            ids.insert(*symbol, id);
            grammar.tokens.insert(
                id,
                Token {
                    name: (*symbol).into(),
                    pattern: TokenPattern::String((*symbol).into()),
                    fragile: false,
                },
            );
        }
        if let Some(name) = field {
            fields.insert(*name, FieldId(0));
        }
    }
    for (owner, _) in spec.rules {
        let id = SymbolId(u16::try_from(ids.len() + 1).unwrap());
        ids.insert(*owner, id);
        grammar.rule_names.insert(id, (*owner).into());
    }
    for (index, (name, id)) in fields.iter_mut().enumerate() {
        *id = FieldId(u16::try_from(index + 1).unwrap());
        grammar.fields.insert(*id, (*name).into());
    }
    grammar.set_start_symbol(ids["source_file"]);
    let owned = spec
        .rules
        .iter()
        .flat_map(|(owner, productions)| productions.iter().map(move |rule| (owner, rule)));
    for (index, (owner, production)) in owned.enumerate() {
        grammar.add_rule(Rule {
            lhs: ids[owner],
            rhs: production
                .rhs
                .iter()
                .map(|(symbol, _)| match spec.productions(symbol) {
                    Some(_) => Symbol::NonTerminal(ids[symbol]),
                    None => Symbol::Terminal(ids[symbol]),
                })
                .collect(),
            precedence: production
                .level
                .map(PrecedenceKind::Static)
                .or(production.score.map(PrecedenceKind::Dynamic)),
            associativity: production.level.map(|_| Associativity::Left),
            fields: production
                .rhs
                .iter()
                .enumerate()
                .filter_map(|(position, (_, field))| field.map(|name| (fields[name], position)))
                .collect(),
            production_id: ProductionId(u16::try_from(index).unwrap()),
        });
    }
    grammar.refresh_production_ids().unwrap();
    grammar.validate().unwrap();
    grammar
}
