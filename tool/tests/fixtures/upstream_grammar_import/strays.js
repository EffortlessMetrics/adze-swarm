// The scanner ends a statement at a line break. Asked for every token at once, it
// takes in the rest of the text instead.
module.exports = grammar({
  name: 'strays',
  extras: _ => [/ /],
  externals: $ => [$._end, $._never],
  word: $ => $.name,
  conflicts: $ => [[$.word, $.call], [$.word, $.call, $.key]],
  rules: {
    source: $ => repeat(choice(seq($._value, $._end), seq($.typed, $._end), $.marked, $.never)),
    never: $ => seq('?', $._never),
    _value: $ => choice($.word, $.call, $.group),
    // In `! a (b) : c`, the reading as a marked call has no use for the colon. It
    // has none for the name in `! a (b) c`, where a keyword could follow.
    marked: $ => seq('!', $._value, optional('as'), $._end),
    typed: $ => seq('!', $.name, '(', $.key, ')', optional(':'), $.name),
    key: $ => $.name,
    word: $ => $.name,
    call: $ => seq($.name, optional($.group)),
    group: $ => seq('(', $._value, ')'),
    name: _ => /[a-z]+/,
  },
});
