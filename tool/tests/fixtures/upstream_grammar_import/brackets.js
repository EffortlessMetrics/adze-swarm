// Values share their states wherever they stand, so a state alone does not
// know which bracket is open.
module.exports = grammar({
  name: 'brackets',
  rules: {
    source: $ => seq($._value, ';'),
    _value: $ => choice($._long, $.word),
    _long: $ => choice(
      prec.left(seq($._value, '+', $._value)),
      seq('(', $._values, ')'),
      seq('[', $._values, ']'),
    ),
    _values: $ => seq($._value, repeat(seq(',', $._value))),
    word: _ => /[a-z]+/,
  },
});
