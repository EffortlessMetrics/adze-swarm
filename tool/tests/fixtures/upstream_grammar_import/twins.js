// Two forms of a call that end alike: both parts of the first one have the same
// alias everywhere, so Tree-sitter reduces both by one rule. A cast looks like a
// call for a while. A mark allows no white space in front of its `!`, but a test
// does, and one state can come before either.
module.exports = grammar({
  name: 'twins',
  extras: _ => [/\s/],
  conflicts: $ => [[$.type, $._value], [$.path, $._value]],
  rules: {
    source: $ => repeat(seq(choice($._value, $.test), choice('\n', ';'))),
    test: $ => seq('if', $._value, '!', $.name),
    _value: $ => choice($.name, $.call, $.cast, $.part, $.mark, $.group),
    call: $ => prec(7, choice(
      seq(alias('new', $.name), alias($.types, $.list)),
      seq($._value, $.list),
    )),
    types: $ => seq('(', optional($.type), ')'),
    list: $ => seq('(', optional(choice($._value, $.spread)), ')'),
    spread: $ => seq($._value, '...'),
    cast: $ => prec.dynamic(-1, seq($.type, '(', $._value, optional(','), ')')),
    part: $ => prec(7, seq($._value, '.', $.name)),
    mark: $ => prec(7, seq($._value, token.immediate('!'), $.name)),
    group: $ => seq('[', $._value, ']'),
    type: $ => choice($.name, $.path),
    path: $ => seq($.name, '.', $.name),
    name: _ => /[a-z]/,
  },
});
