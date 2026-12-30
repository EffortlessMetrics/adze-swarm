// The forms of a pair differ only in the name of their first word.
module.exports = grammar({
  name: 'renamed',
  conflicts: $ => [[$.pair]],
  rules: {
    source: $ => repeat($.pair),
    pair: $ => seq(
      choice($.word, alias($.word, $.name), alias($.word, $.key)),
      '=',
      field('value', $.word),
      ';',
    ),
    word: _ => /[a-z]+/,
  },
});
