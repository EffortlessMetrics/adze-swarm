use adze_tool::grammar_js::{GrammarJsConverter, GrammarJsParserV3};
use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_js};
use std::fs;
use tempfile::TempDir;

fn assert_external_order(source: &str, expected: &[&str]) {
    let parsed = GrammarJsParserV3::new(source.to_owned())
        .parse()
        .expect("import declared external names");
    assert_eq!(
        parsed
            .externals
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        expected
    );
    let grammar = GrammarJsConverter::new(parsed)
        .convert()
        .expect("convert without losing scanner ordinals");
    assert_eq!(
        grammar
            .externals
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        expected
    );
    let ids: std::collections::BTreeSet<_> = grammar
        .externals
        .iter()
        .map(|item| item.symbol_id)
        .collect();
    assert_eq!(ids.len(), expected.len());
    assert!(ids.iter().all(|id| id.0 != 0
        && !grammar.rules.contains_key(id)
        && !grammar.tokens.contains_key(id)));
}

#[test]
fn test_basic_externals() {
    // Test basic external scanner support
    let grammar_content = r#"
module.exports = grammar({
  name: 'test_externals',
  
  externals: $ => [
    $.string_content,
    $.comment
  ],
  
  rules: {
    program: $ => repeat($.statement),
    
    statement: $ => choice(
      $.string,
      $.comment,
      $.expression
    ),
    
    string: $ => seq(
      '"',
      optional($.string_content),
      '"'
    ),
    
    expression: $ => /[a-z]+/
  }
});
"#;

    assert_external_order(grammar_content, &["string_content", "comment"]);
}

#[test]
fn test_python_style_externals() {
    // Test Python-style externals (commonly used pattern)
    let grammar_content = r#"
module.exports = grammar({
  name: 'python_style',
  
  externals: $ => [
    $._newline,
    $._indent,
    $._dedent,
    $.string_content,
    $.comment
  ],
  
  extras: $ => [
    /\s/,
    $.comment
  ],
  
  rules: {
    module: $ => repeat($._statement),
    
    _statement: $ => choice(
      $.expression_statement,
      $.if_statement,
      $.function_definition
    ),
    
    expression_statement: $ => seq(
      $._expression,
      $._newline
    ),
    
    if_statement: $ => seq(
      'if',
      $._expression,
      ':',
      $._newline,
      $._indent,
      repeat1($._statement),
      $._dedent
    ),
    
    function_definition: $ => seq(
      'def',
      $.identifier,
      '(',
      ')',
      ':',
      $._newline,
      $._indent,
      repeat1($._statement),
      $._dedent
    ),
    
    _expression: $ => choice(
      $.identifier,
      $.string,
      $.number
    ),
    
    identifier: $ => /[a-zA-Z_]\w*/,
    
    string: $ => seq(
      choice('"', "'"),
      optional($.string_content),
      choice('"', "'")
    ),
    
    number: $ => /\d+/
  }
});
"#;

    assert_external_order(
        grammar_content,
        &[
            "_newline",
            "_indent",
            "_dedent",
            "string_content",
            "comment",
        ],
    );
}

#[test]
fn test_markdown_style_externals() {
    // Test Markdown-style externals (complex external scanner)
    let grammar_content = r#"
module.exports = grammar({
  name: 'markdown_style',
  
  externals: $ => [
    $._block_continuation,
    $._block_close,
    $._fenced_code_block_delimiter,
    $._html_block_end,
    $.line_break
  ],
  
  precedences: $ => [
    ['inline', 'block']
  ],
  
  rules: {
    document: $ => repeat($.block),
    
    block: $ => choice(
      $.paragraph,
      $.heading,
      $.code_block,
      $.list
    ),
    
    paragraph: $ => prec('block', seq(
      repeat1($.inline),
      $._block_close
    )),
    
    heading: $ => seq(
      /#{1,6}/,
      /\s+/,
      repeat($.inline),
      $._block_close
    ),
    
    code_block: $ => seq(
      $._fenced_code_block_delimiter,
      optional($.language),
      repeat($.code_line),
      $._fenced_code_block_delimiter,
      $._block_close
    ),
    
    language: $ => /\w+/,
    
    code_line: $ => /[^\n]+\n/,
    
    list: $ => repeat1($.list_item),
    
    list_item: $ => seq(
      choice('-', '*', '+'),
      /\s+/,
      repeat($.inline),
      $._block_close
    ),
    
    inline: $ => prec('inline', choice(
      $.text,
      $.emphasis,
      $.code_span
    )),
    
    text: $ => /[^\n*`]+/,
    
    emphasis: $ => seq(
      '*',
      repeat1(choice($.text, $.code_span)),
      '*'
    ),
    
    code_span: $ => seq(
      '`',
      /[^`\n]+/,
      '`'
    )
  }
});
"#;

    assert_external_order(
        grammar_content,
        &[
            "_block_continuation",
            "_block_close",
            "_fenced_code_block_delimiter",
            "_html_block_end",
            "line_break",
        ],
    );
    // The bounded `#{1,6}` heading marker compiles to an automaton, so the
    // whole grammar builds. An anchored marker is still a typed refusal.
    let temp_dir = TempDir::new().unwrap();
    let grammar_path = temp_dir.path().join("grammar.js");
    let options = || BuildOptions {
        out_dir: temp_dir.path().display().to_string(),
        emit_artifacts: false,
        compress_tables: true,
    };
    fs::write(&grammar_path, grammar_content).unwrap();
    let built = build_parser_from_grammar_js(&grammar_path, options()).unwrap();
    assert_eq!(built.grammar_name, "markdown_style");
    assert!(built.parser_code.contains("adze_regex_token_"));

    assert!(grammar_content.contains("/#{1,6}/"));
    let anchored = grammar_content.replace("/#{1,6}/", "/#{1,6}$/");
    fs::write(&grammar_path, anchored).unwrap();
    let Err(error) = build_parser_from_grammar_js(&grammar_path, options()) else {
        panic!("an anchored token must be refused")
    };
    let Some(adze_tablegen::TableGenError::UnsupportedLexerPattern { grammar, source }) =
        error.downcast_ref::<adze_tablegen::TableGenError>()
    else {
        panic!("{error:#}")
    };
    assert_eq!(grammar, "markdown_style");
    assert_eq!(source.pattern, "#{1,6}$");
}
