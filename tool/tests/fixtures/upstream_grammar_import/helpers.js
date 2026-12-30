// Parts that a generated parser keeps in hidden rules, beside fields.
module.exports = grammar({
  name: 'helpers',
  supertypes: $ => [$._type],
  rules: {
    source: $ => repeat(choice($.open, $.both, $.cast, $.raw)),
    // The repetition has no field of its own.
    open: _ => seq('open', field('mark', '='), repeat1('('), ';'),
    // The hidden rule holds the fields and parts without one.
    both: $ => seq('both', $._pair, '%'),
    _pair: $ => seq(field('left', $.word), repeat1('!'), field('right', $.number)),
    // The alias names a supertype.
    cast: $ => seq('as', field('type', alias($._type, $.type)), ';'),
    _type: $ => choice($.word, $.group),
    group: $ => seq('(', $.word, ')'),
    // Tree-sitter leaves the pattern's text out of the tree.
    raw: _ => seq('raw', repeat1(choice(',', /[0-9]+/)), '.'),
    word: _ => /[A-Z]+/,
    number: _ => /[0-9]+x/,
  },
});
