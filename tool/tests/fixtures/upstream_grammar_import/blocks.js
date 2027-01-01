// Blocks by indentation, as in Python. A line ends only outside brackets, so
// the scanner is told when a bracket could close. It then offers the end of a
// block although no rule asks for one.
module.exports = grammar({
  name: 'blocks',
  extras: _ => [/\s/],
  externals: $ => [$._newline, $._indent, $._dedent, ')'],
  conflicts: $ => [[$.name, $.callee]],
  rules: {
    source: $ => repeat($._statement),
    _statement: $ => choice($.function, $.line),
    function: $ => seq('def', $.name, '(', optional($.name), ')', ':', $.block),
    block: $ => seq($._indent, repeat1($._statement), $._dedent),
    line: $ => seq($._value, $._newline),
    _value: $ => choice($.name, $.call),
    call: $ => seq(
      $.callee, '(', optional(seq($._value, repeat(seq(',', $._value)))), ')',
    ),
    name: $ => $._word,
    callee: $ => $._word,
    _word: _ => /[a-z]+/,
  },
});
