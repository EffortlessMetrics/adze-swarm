// Comments that consist of several tokens. The lexer finds the first token of
// two of them, and the scanner that of the third. `build.rs` makes a second
// grammar from this one, in which a pair needs the GLR driver.
module.exports = grammar({
  name: 'comments',
  extras: $ => [/\s/, $.line, $.block, $.long, $.switch],
  externals: $ => [$._inside, $._open, $._body, $._close, $._join, $._turn],
  word: $ => $.name,
  conflicts: $ => [[$.item, $.label]],
  rules: {
    source: $ => repeat(choice($.call, $.mark, $.pair, $.quote, $.joined)),
    call: $ => seq($.item, '(', repeat(choice($.item, $.flag, $.only)), ')'),
    mark: $ => seq($.label, ':'),
    pair: $ => seq($.item, '=', $.item),
    item: $ => $.name,
    label: $ => $.name,
    // The pattern comes first, so it also wins against the keyword.
    flag: _ => /true|false/,
    only: _ => choice('true', 'on'),
    // The text has a node even if it is empty.
    quote: $ => seq('"', $.words, token.immediate('"')),
    // Only quotes with no space between them are joined.
    joined: $ => seq($.quote, repeat1(seq($._join, $.quote))),
    words: _ => token.immediate(/[^"]*/),
    name: _ => /[a-z]+/,
    line: $ => seq(
      '#',
      optional(seq(token.immediate('!'), field('tag', $.name))),
      field('text', alias($._rest, $.text)),
    ),
    _rest: _ => token.immediate(prec(-1, /[^\n]*/)),
    block: $ => seq('/*', optional(alias($._inside, $.text)), '*/'),
    long: $ => seq(
      field('open', alias($._open, '[[')),
      optional(field('text', alias($._body, $.text))),
      field('close', alias($._close, ']]')),
    ),
    // `%-` stops the joining of quotes, and `%+` allows it again. The lexer
    // finds the first token, but the rest changes the state of the scanner.
    switch: $ => seq('%', $._turn),
  },
});
