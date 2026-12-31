// Readings that no precedence tells apart, as in C++ and Swift. The order in
// which Tree-sitter reduces, joins and drops its stacks decides. Some levels
// need more than 16 bits, which leaves only their order.
module.exports = grammar({
  name: 'ties',
  extras: _ => [/\s/],
  conflicts: $ => [
    [$._expression, $._type],
    [$._expression, $._declarator],
    [$._expression, $._type, $._declarator],
    [$.words, $._type],
    [$.template, $._expression],
    [$.template, $._expression, $._type],
    [$.words],
    [$.block, $.record],
  ],
  rules: {
    source: $ => repeat(choice(seq($._statement, ';'), $.block)),
    _statement: $ => choice($.declaration, $._expression, $.words),
    declaration: $ => seq(repeat('const'), $._type, commas($._declarator)),
    _type: $ => choice(alias($.name, $.type), $.template),
    template: $ => seq($.name, '<', commas(choice($._type, $._expression)), '>'),
    _declarator: $ => choice($.name, $.pointer, $.function, $._nested),
    _nested: $ => seq('(', $._declarator, ')'),
    pointer: $ => prec.right(seq('*', $._declarator)),
    function: $ => prec.left(seq($._declarator, '(', optional(commas(choice($.parameter, $._type))), ')')),
    parameter: $ => seq($._type, $._declarator),
    _expression: $ => choice($.name, $.product, $.call, $._group, $.record),
    _group: $ => seq('(', $._expression, ')'),
    product: $ => prec.left(40000, seq($._expression, choice('*', '<', '>'), $._expression)),
    call: $ => prec(80000, seq($._expression, '(', optional(commas($._expression)), ')')),
    words: $ => prec.dynamic(-300, seq($.name, repeat1($._word))),
    _word: $ => choice($.name, $._text),
    _text: _ => '.',
    block: $ => seq('{', repeat(seq($._statement, ';')), optional($._expression), '}'),
    record: $ => seq('{', optional(commas($._expression)), '}'),
    name: _ => /[a-z]+/,
  },
});

function commas(rule) {
  return seq(rule, repeat(seq(',', rule)));
}
