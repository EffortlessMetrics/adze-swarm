// `f(x)` calls `f`, and `f (x)` applies `f` to a group. The rules have no
// conflicts, so the LR engine reads them.
module.exports = grammar({
  name: 'joined',
  rules: {
    source: $ => repeat(seq($._item, ';')),
    _item: $ => choice($.word, $.call, $.apply, $.group),
    call: $ => seq($.word, token.immediate('('), optional($.word), ')'),
    apply: $ => seq($.word, $.group),
    group: $ => seq('(', $.word, ')'),
    word: _ => /[a-z]+/,
  },
});
