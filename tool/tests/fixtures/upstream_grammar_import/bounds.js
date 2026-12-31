// Separators made of letters. A keyword must not end inside a longer word,
// although the separators could go on there.
module.exports = grammar({
  name: 'bounds',
  extras: _ => [/[a-z ]+/],
  word: $ => $.name,
  rules: {
    source: $ => choice(seq('a', 'bc'), seq('@', $.name)),
    name: _ => /[a-z]+/,
  },
});
