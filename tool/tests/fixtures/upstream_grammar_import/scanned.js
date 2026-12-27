// A grammar whose C scanner reads the text of a tag. Two rules compete for a
// word, so the GLR driver runs the scanner between comments.
module.exports = grammar({
  name: 'scanned',
  extras: $ => [/\s/, $.comment],
  externals: $ => [$.text],
  conflicts: $ => [[$.name, $.label]],
  rules: {
    source: $ => repeat(choice($.tag, $.call, $.mark)),
    tag: $ => seq('<', $.text, '>'),
    call: $ => seq($.name, '(', repeat($.tag), ')'),
    mark: $ => seq($.label, ':'),
    name: $ => $._word,
    label: $ => $._word,
    _word: _ => /[a-z]+/,
    comment: _ => token(seq('#', /[^\n]*/)),
  },
});
