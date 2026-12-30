// A grammar without conflicts, so the LR engine reads it. Its alias and its
// field `note` each name a hidden rule that has one child.
module.exports = grammar({
  name: 'wrapped',
  rules: {
    source: $ => repeat($.entry),
    entry: $ => seq(alias($._key, $.label), '=', repeat1($._value), optional(seq(':', field('note', $._note))), ';'),
    _key: $ => $.word,
    _note: $ => field('text', $.word),
    _value: $ => choice($.word, $.group),
    group: $ => seq('(', repeat($._value), ')'),
    word: _ => /[a-z]+/,
  },
});
