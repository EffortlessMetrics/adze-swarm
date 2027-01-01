// The rest of a line can be empty. The scanner would then give everything
// behind it as one token, but Tree-sitter asks for that only after the empty
// token. Before it, the scanner gives a note, as in Perl behind `__END__`.
module.exports = grammar({
  name: 'tails',
  extras: $ => [/\s/, $.note, $.comment],
  externals: $ => [$.note, $._rest],
  conflicts: $ => [[$.left, $.right]],
  rules: {
    source: $ => seq(repeat(choice($.pair, $.arrow)), optional($.tail)),
    pair: $ => seq($.left, ':', $.word, ';'),
    arrow: $ => seq($.right, '>', $.word, ';'),
    left: $ => $.word,
    right: $ => $.word,
    tail: $ => seq('END', /.*/, alias($._rest, $.rest)),
    word: _ => /[a-z]+/,
    comment: _ => /#[^\n]*/,
  },
});
