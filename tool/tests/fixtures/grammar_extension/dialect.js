// Extends `base.js`. Regenerate `dialect.json` with Tree-sitter's `dsl.js`:
// place `base.js` at `node_modules/base-grammar/grammar.js`.
const base = require('base-grammar/grammar');
const { LEVEL } = require('base-grammar/grammar');

module.exports = grammar(base, {
  name: 'dialect',
  externals: ($, previous) => previous.concat([$.indent, ';']),
  extras: ($, previous) => [...previous, $.indent],
  inline: ($, previous) => previous
    .filter(rule => !['_value'].includes(rule.name))
    .concat([$._extra, $._missing]),
  supertypes: ($, previous) => previous.concat([$._extra]),
  conflicts: ($, previous) => previous.concat([[$.call, $.sum]]),
  precedences: ($, previous) => previous.concat([['high', $.call]]),
  reserved: {
    global: ($, previous) => previous.concat(['call']),
    third: _ => ['third'],
  },
  rules: {
    call: $ => prec(LEVEL.call, seq($.word, '(', ')')),
    expression: ($, previous) => {
      const members = [$.call];
      members.push(...previous.members.filter(member => member.value !== 'skipped'));
      return choice(...members);
    },
    word: ($, previous) => token(choice(previous, /[A-Z]+/)),
    sum: ($, previous) => prec.right(previous.value + 4, previous.content),
    number: ($, previous) => previous.type === 'TOKEN' ? alias(previous, $.digits) : 'never',
    _extra: $ => seq($.indent, ';', optional($.unused)),
  },
});
