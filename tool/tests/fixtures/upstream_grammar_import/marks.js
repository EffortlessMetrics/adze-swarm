// The scanner gives an empty mark twice after `$`. Its state tells it when to
// stop, because the parser would take any number of marks there.
module.exports = grammar({
  name: 'marks',
  extras: _ => [/\s/],
  externals: $ => [$.mark],
  conflicts: $ => [[$.sum]],
  rules: {
    source: $ => repeat(seq($._expression, ';')),
    _expression: $ => choice($.name, $.sum, $.marked),
    sum: $ => seq($._expression, '+', $._expression),
    marked: $ => seq('$', repeat($.mark), $.name),
    name: _ => /[a-z]+/,
  },
});
