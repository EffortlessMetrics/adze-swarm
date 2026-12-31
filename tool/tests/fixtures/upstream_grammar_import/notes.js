// A comment from the scanner is an extra, and rules also read it as white
// space, as in KDL. The file itself can begin with one.
module.exports = grammar({
  name: 'notes',
  extras: $ => [$.note],
  externals: $ => [$.note],
  rules: {
    source: $ => seq(repeat($._blank), repeat($.item)),
    item: $ => seq($.name, repeat(seq(repeat1($._blank), $.value)), repeat($._blank), '\n'),
    // The alias shows a node under the name of a hidden rule.
    value: $ => seq(alias(/[0-9]+/, $._digits), optional(seq('.', $._digits))),
    name: _ => /[a-z]+/,
    _digits: _ => /[0-9a-f]+/,
    _blank: $ => choice(/[ \t]/, $.note),
  },
});
