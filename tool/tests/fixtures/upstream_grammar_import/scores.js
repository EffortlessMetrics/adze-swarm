// Tree-sitter leaves out a state that can only give a hidden name to what is
// before it, together with the score of that rule. So `a b;` is a net and not
// data. After `(`, the name can also stand alone, and the score counts.
module.exports = grammar({
  name: 'scores',
  extras: _ => [/\s/],
  conflicts: $ => [[$.net, $.type], [$.first, $.second], [$._scored, $.list]],
  rules: {
    source: $ => repeat(choice($._item, $.group)),
    _item: $ => choice($.net, prec.dynamic(1, $.data)),
    net: $ => seq($.name, $.name, ';'),
    data: $ => seq($.type, $.name, ';'),
    type: $ => choice('int', $.name),
    group: $ => seq('(', choice($.list, $.pair), ')'),
    pair: $ => choice($.first, $._scored),
    _scored: $ => prec.dynamic(1, $.second),
    list: $ => seq($.second, repeat1(seq(',', $.second))),
    first: $ => $.name,
    second: $ => $.name,
    name: _ => /[a-z]+/,
  },
});
