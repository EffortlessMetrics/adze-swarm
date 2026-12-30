// Two stacks can read one text as different tokens. In `[ a -b c ]` the
// bracket ends a test, or it is one more word of a command, which then needs
// a file. A command outside of a test only knows the word.
//
// Three repetitions of one mark share the marks between them, and each needs
// at least one.
module.exports = grammar({
  name: 'stacks',
  extras: _ => [/\s/],
  conflicts: $ => [[$._expression, $.command], [$.triple], [$.parted]],
  rules: {
    source: $ => repeat(seq(choice($.test, $.command, $.triple, $.parted), ';')),
    test: $ => seq('[', choice($._expression, $.redirected), ']'),
    _expression: $ => choice($.name, $.compared),
    compared: $ => prec.left(seq($._expression, $.operator, $._expression)),
    redirected: $ => seq($.command, '<', $.name),
    command: $ => prec.left(seq($.name, repeat(choice($.name, $.operator, $.word)))),
    triple: $ => seq('3', repeat1('x'), repeat1('x'), repeat1('x'), '-'),
    parted: $ => seq(
      '%', repeat1($.mark), optional('='), repeat1($.mark), optional(':'), repeat1($.mark), '-',
    ),
    mark: _ => '~',
    name: _ => /[a-z]+/,
    operator: _ => /-[a-z]+/,
    word: _ => token(prec(-1, /[\[\]]/)),
  },
});
