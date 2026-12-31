// White space separates the parts of a list, and a backslash in front of a line
// break is white space that only the lexer can skip. After a part, an escape
// could follow, so there the lexer goes on behind the backslash. The rest of a
// comment can be blanks, and another comment can begin right behind them.
module.exports = grammar({
  name: 'lists',
  extras: $ => [$.comment, /\s/, /\\\n/],
  rules: {
    source: $ => repeat(choice($.name, $.list)),
    list: $ => seq('w(', $.part, repeat(seq(/\s+/, $.part)), ')'),
    part: $ => repeat1(choice($.text, $.escape)),
    text: _ => token.immediate(/[a-z]+/),
    escape: _ => /\\[^a-z]/,
    comment: _ => seq('--', /[^\r\n]*/),
    name: _ => /[a-z]+/,
  },
});
