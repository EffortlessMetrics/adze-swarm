// After a name the scanner has nothing to give, because both of its tokens can
// follow. Behind `key` only one of them can, so that reading asks again.
// The input can end behind an open list. The reading of a closed list asks again
// there, and no repair of up to three tokens completes it.
module.exports = grammar({
  name: 'again',
  extras: _ => [/\s/],
  externals: $ => [$.join, $.sign],
  conflicts: $ => [[$.open], [$.open, $.head], [$.key, $.last], [$.key, $.word, $.last]],
  rules: {
    source: $ => repeat(choice(
      seq(choice($.entry, $.sum, $.final), ';'),
      $.open,
      $.closed,
    )),
    open: $ => seq('{', $.name, repeat1(choice($.step, $.join))),
    closed: $ => seq($.head, repeat1(choice($.step, $.join)), '}', '-', '-', '-'),
    head: $ => seq('{', $.name),
    step: $ => seq($.name, '.'),
    entry: $ => prec.dynamic(1, seq($.key, optional($.join), '-', $.name)),
    sum: $ => seq($.word, optional($.sign), '-', $.name, optional('!')),
    final: $ => prec.dynamic(2, seq($.last, optional($.join), '-', $.name, '?')),
    key: $ => $.name,
    word: $ => $.name,
    last: $ => $.name,
    name: _ => /[a-z]+/,
  },
});
