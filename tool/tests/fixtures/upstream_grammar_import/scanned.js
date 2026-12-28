// A grammar whose C scanner reads the text of a tag. Two rules compete for a
// word, so the GLR driver runs the scanner between comments.
module.exports = grammar({
  name: 'scanned',
  extras: $ => [/\s/, $.comment],
  externals: $ => [$.text],
  conflicts: $ => [[$.name, $.label]],
  rules: {
    source: $ => repeat(choice($.tag, $.call, $.mark, $.pair, $.glued, $.loose, $.link)),
    tag: $ => seq('<', $.text, '>', optional($.suffix)),
    suffix: _ => token.immediate(/[a-z]+/),
    call: $ => seq($.name, '(', repeat($.tag), ')'),
    mark: $ => seq($.label, ':'),
    // Only the token after the second word tells a pair from a mark and a call.
    pair: $ => seq($.name, ':', $.name),
    // One rule reads the space as a token that the other one skips.
    glued: $ => seq($.name, '=', token.immediate(' '), token.immediate('!')),
    loose: $ => seq($.label, '=', '?'),
    // With a comment, the first form has as many children as the second.
    link: $ => choice(seq('@', $.name), seq('@', alias($.tag, $.target), $.name)),
    name: $ => $._word,
    label: $ => $._word,
    _word: _ => /[a-z]+/,
    comment: _ => token(seq('#', /[^\n]*/)),
  },
});
