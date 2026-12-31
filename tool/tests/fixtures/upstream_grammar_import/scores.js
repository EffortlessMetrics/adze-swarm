// Tree-sitter leaves out a state that can only give a hidden name to what is
// before it, together with the score of that rule. So `a b;` is a net and not
// data. After `(`, the name can also stand alone, and the score counts. In a
// series, neither the first entry nor a later one adds its score.
module.exports = grammar({
  name: 'scores',
  extras: _ => [/\s/],
  conflicts: $ => [[$.net, $.type], [$.first, $.second], [$._scored, $.list], [$.entry]],
  rules: {
    source: $ => repeat(choice($._item, $.group, $.series)),
    _item: $ => choice($.net, prec.dynamic(1, $.data)),
    net: $ => seq($.name, $.name, ';'),
    data: $ => seq($.type, $.name, ';'),
    type: $ => choice('int', $.name),
    group: $ => seq('(', choice($.list, $.pair), ')'),
    pair: $ => choice($.first, $._scored),
    _scored: $ => prec.dynamic(1, $.second),
    list: $ => seq($.second, repeat1(seq(',', $.second))),
    series: $ => seq('[', repeat(prec.dynamic(1, $.entry)), ']'),
    entry: $ => seq(optional($.name), $.name),
    first: $ => $.name,
    second: $ => $.name,
    name: _ => /[a-z]+/,
  },
});
