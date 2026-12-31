// A comment is an extra, and also ends an item, as in Swift. It is no extra
// where a rule can end in front of it. The scanner only finds a mark where it
// is also asked for text, or where Tree-sitter asks for everything because
// nothing else fits.
module.exports = grammar({
  name: 'breaks',
  extras: $ => [/\s/, $.comment],
  externals: $ => [$.mark, $.text],
  rules: {
    source: $ => repeat(choice($.item, $.word, $.mark, $.group)),
    item: $ => seq('let', $.pair, choice(';', $.comment)),
    pair: $ => seq($.word, optional(seq('=', $.word))),
    group: $ => seq('(', repeat(choice($.mark, $.text)), ')'),
    word: _ => /[a-z]+/,
    comment: _ => /#[^#]*#/,
  },
});
