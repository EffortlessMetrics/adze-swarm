// Extras that rules also require, and an extra with several spellings.
module.exports = grammar({
  name: 'trivia',
  extras: $ => [/\s/, choice('~', seq('^', '^')), $.comment],
  rules: {
    source: $ => repeat(choice($.gap, $.note, $.word)),
    gap: _ => seq('(', /\s/, ')'),
    note: $ => seq('!', $.comment),
    word: _ => /[a-z]+/,
    comment: _ => token(seq('#', /[^\n]*/)),
  },
});
