// Two keywords can match one text, and a keyword can match the text of a token
// that is no keyword. The declared preference then decides what a keyword is.
module.exports = grammar({
  name: 'overlap',
  word: $ => $.name,
  rules: {
    source: $ => repeat($._statement),
    _statement: $ => choice($.run, $.pair, $.within, $.pick, $.call),
    // Both read `x`. `run` comes first, so `xa` is a word and not `x` and `a`.
    run: $ => seq('run', field('xs', $.xs), $.letter, ';'),
    xs: _ => /x+/,
    letter: _ => /[a-z]/,
    // Both read `in`. The text is preferred, so the pattern needs no boundary.
    pair: $ => seq('pair', $.vowel, $._any, ';'),
    vowel: _ => /i[a-z]/,
    within: $ => seq('within', 'in', $._any, ';'),
    _any: _ => /[0-9a-z]/,
    // `o` is `os`, because `os` is not read as a word beside `unit`.
    pick: $ => seq('pick', choice($.os, $.unit), ';'),
    os: _ => /o+/,
    unit: _ => /[a-z][0-9]?/,
    call: $ => seq('call', $.name, ';'),
    name: _ => /[a-z]+/,
  },
});
