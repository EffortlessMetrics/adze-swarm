// The grammar that `dialect.js` extends. It sets every role.
const LEVEL = { add: 1, call: 2 };

module.exports = grammar({
  name: 'base',
  word: $ => $.word,
  externals: $ => [$.newline, $.unused],
  extras: $ => [/\s/, $.note],
  inline: $ => [$._value, $._item, $._item],
  supertypes: $ => [$.expression],
  conflicts: $ => [[$.expression, $._value]],
  precedences: $ => [['call', 'add'], [$.sum, 'low']],
  reserved: {
    global: $ => ['if', 'else'],
    other: $ => [$.word],
  },
  rules: {
    start: $ => repeat($.expression),
    expression: $ => choice($.sum, $._value, 'skipped'),
    sum: $ => prec.left(LEVEL.add, seq($.expression, '+', $.expression)),
    _value: $ => choice($.word, $.number),
    _item: $ => field('item', $._value),
    word: _ => /[a-z]+/,
    number: _ => token(prec(1, /[0-9]+/i)),
    note: _ => token(seq('#', /.*/)),
  },
});

module.exports.LEVEL = LEVEL;
