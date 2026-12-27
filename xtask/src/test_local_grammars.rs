use anyhow::{Result, ensure};

use crate::test_grammars::check_grammar_js;

pub fn test_local_grammars() -> Result<()> {
    println!("Testing local grammar files...\n");
    let mut failed = vec![];

    // Test 1: Simple arithmetic grammar
    let arithmetic_grammar = r#"
module.exports = grammar({
  name: 'arithmetic',
  
  rules: {
    expression: $ => choice(
      $.number,
      $.binary_expression
    ),
    
    binary_expression: $ => choice(
      prec.left(1, seq($.expression, '+', $.expression)),
      prec.left(1, seq($.expression, '-', $.expression)),
      prec.left(2, seq($.expression, '*', $.expression)),
      prec.left(2, seq($.expression, '/', $.expression))
    ),
    
    number: $ => /\d+/
  }
});
"#;

    if !test_grammar_string("arithmetic", arithmetic_grammar)? {
        failed.push("arithmetic");
    }

    // Test 2: C-style grammar with precedence
    let c_style_grammar = r#"
module.exports = grammar({
  name: 'c_style',
  
  word: $ => $.identifier,
  
  rules: {
    translation_unit: $ => repeat($._external_declaration),
    
    _external_declaration: $ => choice(
      $.function_definition,
      $.declaration
    ),
    
    declaration: $ => seq(
      $._declaration_specifiers,
      optional($.init_declarator_list),
      ';'
    ),
    
    _declaration_specifiers: $ => repeat1(
      choice(
        $.type_specifier,
        $.storage_class_specifier
      )
    ),
    
    init_declarator_list: $ => commaSep1($.init_declarator),
    
    init_declarator: $ => seq(
      $.declarator,
      optional(seq('=', $.initializer))
    ),
    
    declarator: $ => choice(
      $.identifier,
      seq('*', $.declarator),
      seq($.declarator, '[', optional($.expression), ']'),
      seq($.declarator, '(', optional($.parameter_list), ')')
    ),
    
    function_definition: $ => seq(
      optional($._declaration_specifiers),
      $.declarator,
      $.compound_statement
    ),
    
    compound_statement: $ => seq(
      '{',
      repeat($._block_item),
      '}'
    ),
    
    _block_item: $ => choice(
      $.declaration,
      $.statement
    ),
    
    statement: $ => choice(
      $.expression_statement,
      $.compound_statement,
      $.if_statement
    ),
    
    expression_statement: $ => seq(
      optional($.expression),
      ';'
    ),
    
    if_statement: $ => seq(
      'if',
      '(',
      $.expression,
      ')',
      $.statement,
      optional(seq('else', $.statement))
    ),
    
    expression: $ => choice(
      $.identifier,
      $.number,
      $.binary_expression,
      $.assignment_expression
    ),
    
    binary_expression: $ => choice(
      prec.left(1, seq($.expression, '||', $.expression)),
      prec.left(2, seq($.expression, '&&', $.expression)),
      prec.left(3, seq($.expression, '==', $.expression)),
      prec.left(3, seq($.expression, '!=', $.expression)),
      prec.left(4, seq($.expression, '<', $.expression)),
      prec.left(4, seq($.expression, '>', $.expression)),
      prec.left(5, seq($.expression, '+', $.expression)),
      prec.left(5, seq($.expression, '-', $.expression)),
      prec.left(6, seq($.expression, '*', $.expression)),
      prec.left(6, seq($.expression, '/', $.expression))
    ),
    
    assignment_expression: $ => prec.right(seq(
      $.expression,
      '=',
      $.expression
    )),
    
    type_specifier: $ => choice(
      'void',
      'char',
      'int',
      'float',
      'double'
    ),
    
    storage_class_specifier: $ => choice(
      'static',
      'extern',
      'auto',
      'register'
    ),
    
    parameter_list: $ => commaSep1($.parameter_declaration),
    
    parameter_declaration: $ => seq(
      $._declaration_specifiers,
      optional($.declarator)
    ),
    
    initializer: $ => choice(
      $.expression,
      seq('{', commaSep($.initializer), optional(','), '}')
    ),
    
    identifier: $ => /[a-zA-Z_]\w*/,
    
    number: $ => /\d+/
  }
});

function commaSep1(rule) {
  return seq(rule, repeat(seq(',', rule)));
}

function commaSep(rule) {
  return optional(commaSep1(rule));
}
"#;

    if !test_grammar_string("c_style", c_style_grammar)? {
        failed.push("c_style");
    }

    // Test 3: Grammar with externals
    let python_style_grammar = r#"
module.exports = grammar({
  name: 'python_style',
  
  externals: $ => [
    $._newline,
    $._indent,
    $._dedent
  ],
  
  rules: {
    module: $ => repeat($.statement),
    
    statement: $ => choice(
      $.expression_statement,
      $.if_statement
    ),
    
    expression_statement: $ => seq(
      $.expression,
      $._newline
    ),
    
    if_statement: $ => seq(
      'if',
      $.expression,
      ':',
      $._newline,
      $._indent,
      repeat1($.statement),
      $._dedent
    ),
    
    expression: $ => choice(
      $.identifier,
      $.number
    ),
    
    identifier: $ => /[a-zA-Z_]\w*/,
    
    number: $ => /\d+/
  }
});
"#;

    if !test_grammar_string("python_style", python_style_grammar)? {
        failed.push("python_style");
    }

    ensure!(
        failed.is_empty(),
        "No parser built for: {}",
        failed.join(", ")
    );
    println!("A parser was built from every local grammar.");
    Ok(())
}

/// Build a parser from the grammar text. Returns whether every step passed.
fn test_grammar_string(name: &str, content: &str) -> Result<bool> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("grammar.js");
    std::fs::write(&path, content)?;

    let check = check_grammar_js(&path);
    match &check.error {
        None => println!("✅ {name}: parser built"),
        Some(error) => println!("❌ {name}: {error}"),
    }
    Ok(check.build_success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_grammars::fixtures::{BUILDS, UNREADABLE};

    #[test]
    fn failed_grammar_is_reported() {
        assert!(test_grammar_string("good", BUILDS).unwrap());
        assert!(!test_grammar_string("bad", UNREADABLE).unwrap());
    }

    #[test]
    fn local_grammars_build() {
        test_local_grammars().unwrap();
    }
}
