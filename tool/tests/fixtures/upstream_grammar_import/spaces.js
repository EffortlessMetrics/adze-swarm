// Text of low precedence can begin with a space, which is also an extra. The
// line break can be continued, so that a separator has several characters.
module.exports = grammar({
  name: 'spaces',
  extras: _ => [/\s/, /\\\r?\n/],
  rules: {
    source: $ => repeat(choice($.quote, $.word)),
    quote: $ => seq('"', repeat(choice($.text, $.hole)), '"'),
    text: _ => token(prec(-1, /([^"$\\\n]|\\(.|\n))+/)),
    hole: $ => seq('$', $.word),
    word: _ => /[a-z]+/,
  },
});
