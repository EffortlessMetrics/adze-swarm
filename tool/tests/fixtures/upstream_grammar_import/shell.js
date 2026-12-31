// Statements as in Bash. A hidden rule that is one repetition has its own
// place in the order of the grammar, listed as inline or not. Two readings
// can also differ only below a node that both have. Three repetitions of one
// token leave the choice to the states behind each. The scanner's sign makes
// stacks read on their own.
module.exports = grammar({
  name: 'shell',
  extras: _ => [/\s/],
  externals: $ => [$.sign],
  inline: $ => [$._terminated, $._statement],
  conflicts: $ => [[$.pipeline], [$.rule]],
  rules: {
    source: $ => optional($._statements),
    _statements: $ => prec(1, seq(repeat(seq($._statement, $._end)), $._statement, optional($._end))),
    _terminated: $ => repeat1(seq($._statement, $._end)),
    _statement: $ => choice($._simple, $.pipeline, $.list),
    _simple: $ => prec(1, choice($.redirected, $.command, $.group, $.block, $.rule)),
    redirected: $ => prec.dynamic(-1, prec.right(-1, seq(optional($._statement), repeat1($.redirect)))),
    redirect: $ => prec.left(seq(choice('<', '>'), repeat1($.word))),
    pipeline: $ => prec.right(seq($._simple, repeat1(seq('|', $._simple)))),
    list: $ => prec.left(-1, seq($._statement, '||', $._statement)),
    command: $ => prec.left(repeat1(choice($.word, $.sign))),
    group: $ => seq('(', $._statements, ')'),
    block: $ => seq('{', optional($._terminated), '}'),
    rule: $ => seq('#', field('left', repeat('=')), repeat('='), repeat('=')),
    word: _ => /[a-z]+/,
    _end: _ => choice('\n', ';'),
  },
});
