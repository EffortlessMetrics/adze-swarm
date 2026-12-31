module.exports = grammar({
  name: 'shown',
  extras: $ => [/\s/],
  rules: {
    program: $ => repeat($._item),
    _item: $ => choice($.type, $.call, $.flag, $.pair, $.quoted),
    // Only ever shown under the alias.
    type: $ => seq('type', field('name', alias($.identifier, $.type_name)), ';'),
    // The same token with and without the alias in one field.
    call: $ => seq('call', field('target', choice($.identifier, seq('@', alias($.identifier, $.type_name)))), ';'),
    // A literal with a named kind, and one with another text.
    flag: $ => seq(alias('on', $.switch), alias('off', 'no'), ';'),
    pair: $ => seq('pair', alias($.short, $.entry), alias($.long, $.entry), $.long, ';'),
    // Rules shown as literals keep their fields.
    quoted: $ => seq('quoted', alias($.short, 'half'), alias($.long, 'half'), alias($.long, 'whole'), ';'),
    short: $ => field('key', $.number),
    long: $ => seq(field('key', $.number), ',', field('value', $.number)),
    identifier: $ => /[a-z]+/,
    number: $ => /[0-9]+/,
  },
});
