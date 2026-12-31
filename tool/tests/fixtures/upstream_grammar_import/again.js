// After a name the scanner has nothing to give, because both of its tokens can
// follow. Behind `key` only one of them can, so that reading asks again.
module.exports = grammar({
  name: 'again',
  extras: _ => [/\s/],
  externals: $ => [$.join, $.sign],
  conflicts: $ => [[$.key, $.last], [$.key, $.word, $.last]],
  rules: {
    source: $ => repeat(seq(choice($.entry, $.sum, $.final), ';')),
    entry: $ => prec.dynamic(1, seq($.key, optional($.join), '-', $.name)),
    sum: $ => seq($.word, optional($.sign), '-', $.name, optional('!')),
    final: $ => prec.dynamic(2, seq($.last, optional($.join), '-', $.name, '?')),
    key: $ => $.name,
    word: $ => $.name,
    last: $ => $.name,
    name: _ => /[a-z]+/,
  },
});
