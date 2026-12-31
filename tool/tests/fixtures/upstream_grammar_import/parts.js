// Comments with parts, as in Julia. The text of a line comment can be empty,
// so another comment can begin inside it. Nothing at the start of the file
// asks for a scanner token, although the rest of a block comment is one.
module.exports = grammar({
  name: 'parts',
  extras: $ => [/\s/, $.line, $.block],
  externals: $ => [$._rest, $._open],
  conflicts: $ => [[$.name, $.label]],
  rules: {
    source: $ => repeat(choice($.call, $.mark, $.pair)),
    call: $ => seq($.name, alias($._open, '('), optional($.name), ')'),
    mark: $ => seq($.label, ':'),
    pair: $ => seq($.name, ':', $.name),
    name: $ => $._word,
    label: $ => $._word,
    _word: _ => /[a-z]+/,
    block: $ => seq(/#=/, $._rest),
    line: _ => seq(/#/, /.*/),
  },
});
