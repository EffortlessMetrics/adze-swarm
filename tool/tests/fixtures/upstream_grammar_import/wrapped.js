// A grammar without conflicts, so the LR engine reads it. Its alias names a
// hidden rule that has one child.
module.exports = grammar({
  name: 'wrapped',
  rules: {
    source: $ => repeat($.entry),
    entry: $ => seq(alias($._key, $.label), '=', repeat1($._value), ';'),
    _key: $ => $.word,
    _value: $ => choice($.word, $.group),
    group: $ => seq('(', repeat($._value), ')'),
    word: _ => /[a-z]+/,
  },
});
