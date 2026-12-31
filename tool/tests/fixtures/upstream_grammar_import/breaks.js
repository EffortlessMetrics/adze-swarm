// A comment is an extra, and also ends an item, as in Swift. It is no extra
// where a rule can end in front of it. The scanner only finds a mark where it
// is also asked for text, or where Tree-sitter asks for everything because
// nothing else fits. A string goes on right behind a
// joint, although that ends with a line break.
module.exports = grammar({
  name: 'breaks',
  extras: $ => [/\s/, $.comment, $.joint],
  externals: $ => [$.mark, $.text],
  conflicts: $ => [[$.left, $.right]],
  rules: {
    source: $ => repeat(choice($.item, $.word, $.mark, $.group, $.string, $.angle)),
    item: $ => seq('let', $.pair, choice(';', $.comment)),
    pair: $ => seq($.word, optional(seq('=', $.word))),
    group: $ => seq('(', repeat(choice($.mark, $.text)), ')'),
    string: $ => seq('"', repeat(token.immediate(/[^"~]+/)), '"'),
    joint: _ => /~\n/,
    angle: $ => seq('<', choice(seq($.left, '>'), seq($.right, ':', '>'))),
    left: $ => $.word,
    right: $ => $.word,
    word: _ => /[a-z]+/,
    comment: _ => /#[^#]*#/,
  },
});
