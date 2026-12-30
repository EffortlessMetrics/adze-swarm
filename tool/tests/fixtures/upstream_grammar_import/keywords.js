// Keywords written as patterns. No statement allows a name behind `x`, so only
// the word keeps `x INSERT` from being read as `x IN SERT`.
module.exports = grammar({
  name: 'keywords',
  word: $ => $.name,
  rules: {
    source: $ => repeat($._statement),
    _statement: $ => choice($.select, $.count, $.mark, $.option),
    select: $ => seq(/[sS][eE][lL][eE][cC][tT]/, $.name, optional(seq($.in, $.name)), ';'),
    in: _ => /[iI][nN]/,
    // `no` may end where the rival token goes on, and only a word can end
    // inside `X1`. Tree-sitter therefore reads it without the word.
    count: $ => seq('count', choice($.no, $.unit), $.name, ';'),
    no: _ => /no+/,
    unit: _ => /[a-z]+[0-9]+/,
    // Tree-sitter reads keywords without an end of their own, too.
    mark: $ => seq('mark', $.all, $.name, ';'),
    all: _ => /al+/,
    // A word can go on after `x`. Beside that pattern, `t_` is no keyword, so
    // a name can follow it directly.
    option: $ => seq('&', choice(/x[0-9]?/, seq('t_', /[a-zA-Z0-9]+/)), ';'),
    name: _ => /[a-zA-Z_]+/,
  },
});
