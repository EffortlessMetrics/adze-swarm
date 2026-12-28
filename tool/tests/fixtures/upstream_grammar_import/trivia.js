// Extras that rules also require, an extra with several spellings, and
// literals that their name or their rule could hide.
module.exports = grammar({
  name: 'trivia',
  extras: $ => [/\s/, choice('~', seq('^', '^')), $.comment],
  word: $ => $.word,
  rules: {
    source: $ => repeat(choice($.gap, $.note, $.word, $.any, $.set)),
    gap: _ => seq('(', /\s/, ')'),
    note: $ => seq('!', $.comment),
    any: $ => choice('_', alias($._star, $.star)),
    _star: _ => '*',
    // The word token also matches the operator and the text after it.
    set: $ => seq('[', '=', $.word, 'end'),
    word: _ => /[a-z=]+/,
    comment: _ => token(seq('#', /[^\n]*/)),
  },
});
