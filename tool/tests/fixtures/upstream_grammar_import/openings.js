// Tokens that can match nothing. Tree-sitter's lexer returns the empty token at
// once where the text does not begin with it, so a state never reads another
// token beside it. After `mark:`, a name is there even when it is empty. A line
// break begins like space and is read, so `define x` has no empty body.
module.exports = grammar({
  name: 'openings',
  extras: _ => [/\s/],
  rules: {
    source: $ => repeat(choice($.define, $.mark, $.compare, $.call)),
    define: $ => seq('define', $.word, optional($.body), '\n'),
    mark: $ => seq('mark:', optional($.name), ';'),
    name: _ => /[^\s;]*/,
    body: _ => /[^\n]*/,
    compare: $ => seq($._value, choice('<', '<<', '='), $._value, ';'),
    call: $ => seq('call', $._value, ';'),
    _value: $ => choice($.word, $.escaped),
    escaped: _ => seq('\\', /[^\s;]*/),
    word: _ => /[a-z]+/,
  },
});
