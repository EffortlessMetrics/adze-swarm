// Several readings stay possible while the scanner decides on line ends, a
// sign after a space and raw text. Keywords and `>>` are read beside them. The
// scanner also reads one kind of comment and an empty token.
module.exports = grammar({
  name: 'readings',
  extras: $ => [/\s/, $.comment, $.block],
  externals: $ => [$._line_end, $.sign, $.raw, $.block, $.mark],
  word: $ => $.name,
  conflicts: $ => [[$._expr, $.type], [$._expr, $.key], [$._expr, $.key, $.type]],
  rules: {
    source: $ => repeat(choice($._statement, $._end)),
    _statement: $ => choice($.declaration, $.expression, $.note, $.entry, $.fallback, $.pipe, $.tag),
    _end: $ => choice(';', $._line_end),
    declaration: $ => prec.dynamic(1, seq($.type, $.name, $._end)),
    expression: $ => seq($._expr, $._end),
    note: $ => seq($.key, ':', $.raw, $._end),
    entry: $ => prec.dynamic(1, seq($._expr, ':', $._expr, $._end)),
    fallback: $ => seq('default', ':', $.name, $._end),
    // The scanner's line end comes right before this token. White space that
    // another reading skips there does not count.
    pipe: $ => seq($._expr, $._line_end, token.immediate('|'), $.name, $._end),
    tag: $ => seq('@', $.name, $.mark, optional($.name), ';'),
    key: $ => $.name,
    type: $ => choice($.name, seq($.name, '<', $.type, '>')),
    _expr: $ => choice($.name, $.binary, $.call),
    binary: $ => choice(
      prec.left(1, seq($._expr, choice('<', '>', 'in'), $._expr)),
      prec.left(2, seq($._expr, '>>', $._expr)),
      prec.left(3, seq($._expr, '-', $._expr)),
    ),
    call: $ => seq($.name, $.sign, $.name),
    name: _ => /[a-z]+/,
    comment: _ => token(seq('#', /[^\n]*/)),
  },
});
