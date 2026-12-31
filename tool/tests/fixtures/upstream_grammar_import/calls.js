// Repetitions that meet another one, a call that can end inside a comment, a
// token without text, and a scanner that depends on what it is asked for.
module.exports = grammar({
  name: 'calls',
  extras: $ => [/\s/, $.note],
  externals: $ => [$._dots, $.text],
  rules: {
    source: $ => choice(
      seq(repeat1($.def), optional($._value)),
      seq('all', repeat1($.bind), optional(choice($.deep, $.name))),
      seq($.start, repeat1($.text)),
    ),
    def: $ => seq('def', $.name, ':', $._value, ';'),
    _value: $ => choice($.nested, $.call, $.key),
    // Its low level leaves every definition to the source, as in jq. The high
    // level of `deep` leaves them all but one to that rule.
    nested: $ => prec.right(-2, seq(repeat1($.def), $._value)),
    bind: $ => seq('let', $.name, ';'),
    deep: $ => prec.right(2, seq(repeat1($.bind), $.name)),
    // The end of the file and that of a part can both follow a call.
    call: $ => prec.right(seq($.name, optional($.list), optional($.block))),
    list: $ => seq('(', optional($._value), ')'),
    block: $ => seq('do', optional($._value), 'end'),
    // White space in front of the digits is an error, since none are needed.
    key: $ => seq('@', $.digits, '!'),
    digits: _ => /[0-9]*/,
    // The scanner reads `.b` as one text, but not where `..` can come.
    start: $ => seq('?', optional($._dots)),
    note: $ => seq('<<', repeat(choice(/[^#>]+/, $.part)), '>>'),
    part: $ => seq('#{', $._value, '}'),
    name: _ => /[a-z]+/,
  },
});
