// Tokens behind white space that a one-character pattern also matches. Tree-
// sitter goes on over the white space if what follows wins against it.
module.exports = grammar({
  name: 'behind',
  extras: _ => [/[ \t]/, /\\\n/, /#[^\n]*/],
  rules: {
    source: $ => repeat(seq(choice($.text, $.line, $.block), '\n')),
    // A word of higher precedence, or a longer one, ends the text.
    text: $ => seq('t', ':', repeat(alias(/[^\n]/, 'char')), optional($.stop)),
    stop: _ => token(prec(1, 'end')),
    line: $ => seq('l', ':', repeat(choice(alias(/[^\n;]/, 'char'), $.word)), optional(';')),
    word: _ => /[a-z][a-z]+/,
    // The precedence inside a token counts for the part it is given to.
    block: $ => seq('b', ':', repeat(choice($.open, $.raw)), '}'),
    open: _ => token(seq(prec(2, '{'), /[a-z]*/)),
    raw: _ => token(prec(-1, /[^\n}]+/)),
  },
});
