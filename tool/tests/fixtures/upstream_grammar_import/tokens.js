// Tokens that compete for the same text. The rules have no conflicts, so the
// parser runs without forking.
/// <reference types="tree-sitter-cli/dsl" />
module.exports = grammar({
  name: 'tokens',

  extras: _ => [/\s|\\\r?\n/],
  word: $ => $.name,

  rules: {
    source_file: $ => repeat(choice(
      $.include,
      $.define,
      $.directive,
      $.call,
      $.group,
      $.name,
      $.size,
      $.quoted,
    )),

    // Both patterns match `#include`. The one that is used first wins.
    include: $ => seq(alias(/#[ \t]*include/, '#include'), $.name),
    directive: $ => seq(alias($.any_directive, $.kind), ';'),
    any_directive: _ => /#[ \t]*[a-z]+/,

    // Only `(` right behind the name opens the parameters. The text may
    // start with anything, but yields to every other token.
    define: $ => seq(
      '#define',
      field('name', $.name),
      optional(field('parameters', $.parameters)),
      optional(field('value', $.text)),
      token.immediate(/\r?\n/),
    ),
    parameters: $ => seq(token.immediate('('), optional($.name), ')'),
    text: _ => token(prec(-1, /\S([^\n\\]|\\\r?\n)*/)),

    call: $ => prec(1, seq($.name, token.immediate('('), optional($.name), ')')),
    group: $ => seq('(', $.name, ')'),
    // The unit must not match exactly what `name` does. Tree-sitter would read
    // it as a keyword then, and allow whitespace in front.
    size: $ => seq(/[0-9]+/, optional(alias(token.immediate(/[a-z%]+/), $.unit))),
    quoted: $ => seq(
      '"',
      repeat(choice(
        alias(token.immediate(/[^"$]+/), $.content),
        alias(token.immediate('$'), $.dollar),
        seq(token.immediate('${'), $.name, '}'),
      )),
      token.immediate('"'),
    ),

    name: _ => /[a-z]+/,
  },
});
