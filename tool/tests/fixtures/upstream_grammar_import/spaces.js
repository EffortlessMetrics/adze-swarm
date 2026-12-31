// Text of low precedence can begin with a space, which is also an extra. The
// line break can be continued, so that a separator has several characters.
// The literal that ends a directive is a separator too. A joint has a name, so
// it separates nothing, and a string goes on right behind it. An alias inside a
// token has no meaning, but the precedence behind it does.
module.exports = grammar({
  name: 'spaces',
  extras: $ => [/\s/, /\\\r?\n/, $.joint],
  rules: {
    source: $ => repeat(choice($.directive, $.quote, $.string, $.class, $.word)),
    directive: $ => seq('#', $.word, '\n'),
    quote: $ => seq('"', repeat(choice($.text, $.hole)), '"'),
    text: _ => token(prec(-1, /([^"$\\\n]|\\(.|\n))+/)),
    hole: $ => seq('$', $.word),
    string: $ => seq("'", repeat(token.immediate(/[^'~]+/)), "'"),
    joint: _ => /~\n/,
    class: $ => seq(token(alias(prec(1, /[cC]lass/), 'kind')), $.word),
    word: _ => /[a-z]+/,
  },
});
