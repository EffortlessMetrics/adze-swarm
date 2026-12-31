// Nested supertypes, a hidden rule among them, and a scanner that shares
// tokens with the rules.
module.exports = grammar({
  name: 'node_types_supertypes',
  externals: $ => ['}', $.name, $.newline],
  supertypes: $ => [$._expression, $._primary, $._statement],
  rules: {
    program: $ => repeat($._statement),
    _statement: $ => choice($.block, $.assignment, $.print),
    block: $ => seq('{', repeat($._statement), '}'),
    assignment: $ => seq(field('left', $.name), '=', field('right', $._expression), $.newline),
    print: $ => seq('print', choice($._expression, seq('raw', $.name), seq('sum', $.binary)), $.newline),
    _expression: $ => choice($._primary, $._operation),
    _operation: $ => choice($.binary, $.negation),
    _primary: $ => choice($.name, $.number, $.group),
    group: $ => seq('(', choice(
      field('inner', $._primary),
      seq('raw', field('inner', $.number)),
      seq('sum', field('inner', $.binary)),
    ), ')'),
    binary: $ => prec.left(1, seq($._expression, field('operator', choice('+', '}')), $._expression)),
    negation: $ => prec(2, seq('-', $._expression)),
    name: $ => /[a-z]+/,
    number: $ => /[0-9]+/,
  },
});
