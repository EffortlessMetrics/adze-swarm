// Where an extra has parts, as in Dart, Tree-sitter has a state for each
// hidden name. The scanner can give all of such an extra. It also reads the
// bracket of a type, which is another token for a stack that expects a call.
module.exports = grammar({
  name: 'twigs',
  extras: $ => [/\s/, $.note],
  externals: $ => [$._remark, $._open],
  conflicts: $ => [[$.twig], [$.source], [$._type, $._callee]],
  rules: {
    source: $ => repeat(choice(repeat1(prec(1, $.twig)), seq($._statement, ';'))),
    twig: $ => seq('x', repeat($.twig)),
    _statement: $ => choice($.made, $.call),
    made: $ => seq($._type, '.', $.name, $._open, ')'),
    call: $ => seq($._callee, '.', $.name, '(', ')'),
    _type: $ => $.name,
    _callee: $ => $.name,
    note: $ => choice($._remark, seq('/*', repeat(/[a-z]/), '*/')),
    name: _ => /[a-w]+/,
  },
});
