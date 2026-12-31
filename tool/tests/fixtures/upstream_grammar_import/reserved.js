// Words that are never names, not even where the grammar has no use for them.
// `reserved` changes the set for the words inside it.
module.exports = grammar({
  name: 'reserved',
  word: $ => $.name,
  reserved: {
    global: $ => ['if', 'new', 'end', 'other', $.nil],
    labels: _ => ['end'],
    any: _ => [],
  },
  conflicts: $ => [[$.target, $.place]],
  rules: {
    source: $ => repeat($._statement),
    _statement: $ => choice(
      $.let, $.member, $.label, $.pair, $.when, $.create, $.assign, $.block, $.mix,
      $.fn, $.group,
    ),
    let: $ => seq('let', $.name, ';'),
    member: $ => seq('.', reserved('any', $.name), ';'),
    label: $ => seq('@', reserved('labels', alias($.name, $.mark)), ';'),
    // The word stands behind a finished rule, and the inner set holds.
    pair: $ => seq(
      '<', optional($.sign),
      reserved('labels', seq($.name, optional(seq(':', reserved('any', prec(1, $.name)))))),
      '>',
    ),
    sign: _ => choice('+', seq('-', optional('!'))),
    when: $ => seq(choice('if', 'other', $.nil), $.name, ';'),
    // Only the reserved word rules out the reading of the higher rank.
    create: $ => seq($.place, '=', 'new', optional($.name), ';'),
    assign: $ => prec.dynamic(1, seq($.target, '=', $.name, ';')),
    target: $ => $.name,
    place: $ => $.name,
    block: $ => seq('{', repeat($._statement), 'end'),
    // An inlined rule keeps the set of its own place.
    mix: $ => seq('~', reserved('any', $._inner), $.name, ';'),
    _inner: $ => seq('(', $.name, ')'),
    // Any statement can follow the first body, and any name the second one.
    // `[a = b;]` and `[],` have one reduction. `let all` goes on where the word
    // before it could end, so Tree-sitter keeps the two bodies apart.
    fn: $ => seq('fn', $.name, $.body),
    group: $ => seq('(', repeat($.method), ')'),
    method: $ => seq(choice(reserved('any', $.name), $.both), $.body),
    both: _ => token(seq('let', / +/, 'all')),
    body: $ => seq('[', repeat($._statement), ']', optional(',')),
    nil: _ => /nil+/,
    name: _ => /[a-z]+/,
  },
  inline: $ => [$._inner],
});
