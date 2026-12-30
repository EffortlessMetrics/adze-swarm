// Two stacks can read one text as different tokens. In `[ a -b c ]` the
// bracket ends a test, or it is one more word of a command, which then needs
// a file. A command outside of a test only knows the word.
module.exports = grammar({
  name: 'stacks',
  extras: _ => [/\s/],
  conflicts: $ => [[$._expression, $.command]],
  rules: {
    source: $ => repeat(seq(choice($.test, $.command), ';')),
    test: $ => seq('[', choice($._expression, $.redirected), ']'),
    _expression: $ => choice($.name, $.compared),
    compared: $ => prec.left(seq($._expression, $.operator, $._expression)),
    redirected: $ => seq($.command, '<', $.name),
    command: $ => prec.left(seq($.name, repeat(choice($.name, $.operator, $.word)))),
    name: _ => /[a-z]+/,
    operator: _ => /-[a-z]+/,
    word: _ => token(prec(-1, /[\[\]]/)),
  },
});
