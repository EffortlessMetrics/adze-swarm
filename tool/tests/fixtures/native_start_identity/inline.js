module.exports = grammar({
  name: 'inline_file',
  inline: $ => [$.bridge, $.prefix],
  rules: {
    source_file: $ => seq($.prefix, $.bridge, '!'),
    prefix: $ => seq('(', ')'),
    bridge: $ => choice($.number, $.word),
    number: $ => /[0-9]+/,
    word: $ => /[a-z]+/,
  },
});
