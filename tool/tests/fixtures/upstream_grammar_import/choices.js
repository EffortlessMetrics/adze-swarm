// What a supertype can be besides a named node: an anonymous token, a hidden
// rule that an alias shows, or a part with a field. The `#!` of a `lit` holds
// no named node.
module.exports = grammar({
  name: 'choices',
  supertypes: $ => [$._value],
  rules: {
    source: $ => repeat(choice($.one, $.two, $.renamed, $._value)),
    one: $ => seq('[', $._value, ']'),
    two: $ => seq('(', $._value, ';', $.word, ')'),
    renamed: $ => seq('<', alias($._lit, $.lit), $.word, '>'),
    _value: $ => choice(
      $.word,
      '_',
      alias($._lit, $.lit),
      alias($._pair, $.pair),
      field('number', $.number),
    ),
    _lit: _ => seq('#', '!'),
    _pair: $ => seq('{', $.word, $.word, '}'),
    number: _ => /\d+/,
    word: _ => /[a-z]+/,
  },
});
