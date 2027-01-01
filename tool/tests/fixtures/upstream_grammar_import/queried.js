// What highlight and tag queries of published grammars ask for. An entry has
// forms with other fields, and a value is a supertype that stands in several
// places, so no single form explains the children of every node. The
// `$$` in front of a call always goes by the name `$`.
module.exports = grammar({
  name: 'queried',
  extras: $ => [/\s/, $.comment],
  word: $ => $.name,
  supertypes: $ => [$.value, $.target, $.part],
  rules: {
    source: $ => repeat(choice($.define, $.entry, $.call, $.loop, $.step, $.unit, $.pick)),
    define: $ => seq('def', field('name', $.name), optional(field('kind', $.name)), ';'),
    entry: $ => choice(
      seq('[', field('name', $.value), ']', '=', field('value', $.value), ';'),
      seq(field('name', $.name), '=', field('value', optional($.value)), ';'),
      seq(':', field('value', $.value), ';'),
    ),
    call: $ => seq(alias($._dollars, '$'), field('function', $.target), $.list, ';'),
    loop: $ => seq('for', field('name', $.target), 'in', field('range', $.value), ';'),
    // A rule with one form. An alias shows the hidden rule in the field.
    step: $ => seq('>', field('from', alias($._pair, $.pair)), field('to', $.name), field('end', $._stop)),
    _stop: _ => /;/,
    // The fields stand inside a supertype.
    unit: $ => seq('unit', $.part, ';'),
    part: $ => choice(field('size', $.number), field('label', $.name)),
    // The forms differ only in the field and the supertype behind it.
    pick: $ => choice(
      prec(1, seq('pick', field('key', $.name), ';')),
      seq('pick', field('value', $.value), ';'),
    ),
    _pair: $ => seq($._sign, $.list),
    _sign: _ => choice('<', '>'),
    list: $ => seq('(', optional(seq($.value, repeat(seq(',', $.value)))), ')'),
    value: $ => choice($.target, $.number, $.sum, $.list),
    target: $ => choice($.name, $.member),
    member: $ => seq($.target, '.', field('member', $.name)),
    sum: $ => prec.left(seq(field('left', $.value), field('operator', choice('+', '-')), field('right', $.value))),
    _dollars: _ => /\$+/,
    comment: _ => /#[^\n]*/,
    number: _ => /\d+/,
    name: _ => /[a-z]+/,
  },
});
