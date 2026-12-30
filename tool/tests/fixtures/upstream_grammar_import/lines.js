// A statement ends at a line break, a semicolon or the end of the file, as in
// Go. The line break is an extra too, and the scanner only steps over spaces.
const NEWLINE = /\n/;
const end = choice(NEWLINE, ';', '\0');

module.exports = grammar({
  name: 'lines',
  extras: $ => [NEWLINE, /[ \t]|\n/, $.comment],
  externals: $ => [$._quoted_start],
  rules: {
    source: $ => seq(
      repeat(choice(seq($.assignment, end), seq($.block, end), $.exit)),
      optional($.block),
    ),
    assignment: $ => seq($.name, '=', $._value, optional($.unit)),
    exit: $ => seq('!', choice(seq($.unit, end), $.stop)),
    block: $ => seq('{', repeat(seq($.assignment, end)), '}'),
    _value: $ => choice($.name, $.atom, $.list, $.record),
    list: $ => seq('[', optional(seq($._value, repeat(seq(',', $._value)))), ']'),
    // A block could begin at the brace if a statement needed no end.
    record: $ => prec(-1, seq($.name, '{', optional($.name), '}')),
    atom: $ => choice(
      token(seq(':', /[a-z]+/)),
      seq(alias($._quoted_start, ':'), '"', $.name, '"'),
    ),
    // The lexer of Tree-sitter takes the end of the file for a NUL character
    // only in a state with eight or more single characters and without the end
    // itself. The last alternative clashes with a name, which adds a state.
    unit: _ => choice('%', '?', '$', '&', '*', '+', /[0-9a-z]+/),
    stop: _ => '\0',
    name: _ => /[a-z]+/,
    comment: _ => token(seq('#', /[^\n]*/)),
  },
});
