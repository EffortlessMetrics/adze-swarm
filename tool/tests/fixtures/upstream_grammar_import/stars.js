// Text whose every star and tilde may open a pair, close one or stand for
// itself, as in the inline grammar of Markdown.
module.exports = grammar({
  name: 'stars',
  extras: _ => ['\t'],
  externals: $ => [$._open_star, $._close_star, $._open_tilde, $._close_tilde],
  conflicts: $ => [
    [$.strong, $.mark],
    [$.struck, $.mark],
    [$.strong, $.struck, $.mark],
  ],
  rules: {
    source: $ => repeat1($._item),
    _item: $ => choice($.word, $.space, $.strong, $.struck, $.mark),
    strong: $ => prec.dynamic(1, seq($._open_star, repeat1($._item), $._close_star)),
    struck: $ => prec.dynamic(1, seq($._open_tilde, repeat1($._item), $._close_tilde)),
    // A lone one costs as much as a pair wins.
    mark: $ => prec.dynamic(-1, choice(
      $._open_star, $._close_star, $._open_tilde, $._close_tilde,
    )),
    word: _ => /[a-z]+/,
    space: _ => / +/,
  },
});
