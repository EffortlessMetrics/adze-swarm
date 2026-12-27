// A small language that uses the grammar.js features real grammars rely on.
/// <reference types="tree-sitter-cli/dsl" />
const PREC = { unary: 7, multiply: 5, add: 4, compare: 3 };
const multiplicative = ['*', '/', '%'];
const additive = ['+', '-'];
const operators = multiplicative.concat(additive);

const newline = /\n/;
const terminator = choice(newline, ';', '\0');

const digits = seq(/[0-9]/, repeat(seq(optional('_'), /[0-9]/)));
const number = choice(digits, seq('0', choice('x', 'X'), /[0-9a-fA-F]+/));

module.exports = grammar({
  name: 'features',

  extras: $ => [$.comment, /\s/, '~'],
  word: $ => $.identifier,
  inline: $ => [$._target, $._string_part],
  supertypes: $ => [$.expression, $._statement],

  precedences: $ => [
    ['member', 'call', $.unary_expression, 'compare'],
    [$.field_list, $.block],
  ],
  conflicts: $ => [
    [$.expression, $.type],
    [$.expression, $._name_list],
  ],

  rules: {
    source_file: $ => seq(
      repeat(seq($._statement, terminator)),
      optional($._statement),
    ),

    _statement: $ => choice(
      $.let_statement,
      $.assignment,
      $.if_statement,
      $.return_statement,
      $.block,
      $.expression,
    ),

    let_statement: $ => seq(
      'let',
      field('name', commaSep1($.identifier)),
      optional(seq(':', field('type', $.type))),
      optional(seq('=', field('value', $.expression))),
    ),
    assignment: $ => seq(
      field('left', $._name_list),
      field('operator', choice(...operators.map(op => op + '='), '=')),
      field('right', $.expression),
    ),
    _name_list: $ => commaSep1(alias($._target, $.target)),
    if_statement: $ => prec.right(seq(
      'if',
      field('condition', $.expression),
      field('then', $.block),
      optional(seq('else', field('else', choice($.if_statement, $.block)))),
    )),
    return_statement: $ => prec.right(seq('return', optional($.expression))),
    block: $ => seq(
      '{',
      repeat(seq($._statement, terminator)),
      optional($._statement),
      '}',
    ),

    expression: $ => choice(
      $.identifier,
      $.number,
      $.string,
      $.true,
      $.unary_expression,
      $.binary_expression,
      $.call_expression,
      $.conversion,
      $.selector,
      $.record,
      $.parenthesized,
      $.flag,
      $.tuple,
    ),
    // A string alias is anonymous, also where a node kind has the same name.
    flag: $ => seq('@', choice(
      alias('on', 'switch'),
      alias('off', $.switch),
      alias('return', 'true'),
      alias('else', $.true),
    )),
    // Of several annotations around one part, the outermost counts.
    tuple: $ => seq(
      '#',
      field('outer', field('inner', alias(alias($.number, $.inner), $.outer))),
      alias($._items, $.items),
      field('rest', $._rest),
    ),
    _items: $ => repeat1($.true),
    _rest: $ => field('inner', alias(/\r?\n/, $.line)),
    parenthesized: $ => seq('(', $.expression, ')'),
    unary_expression: $ => prec(PREC.unary, seq(
      field('operator', choice('-', '!')),
      field('operand', $.expression),
    )),
    binary_expression: $ => {
      const table = [
        [PREC.multiply, choice(...multiplicative)],
        [PREC.add, choice(...additive)],
        [PREC.compare, choice('==', '<', '<=')],
      ];
      return choice(...table.map(([precedence, operator]) =>
        // @ts-ignore
        prec(precedence, prec.left(seq(
          field('left', $.expression),
          field('operator', operator),
          field('right', $.expression),
        ))),
      ));
    },
    call_expression: $ => prec('call', seq(
      field('function', $.expression),
      field('arguments', $.arguments),
    )),
    arguments: $ => seq('(', optional(commaSep1($.expression)), ')'),
    // Reads like a call. The parser keeps both and picks one afterwards.
    conversion: $ => prec.dynamic(-1, seq(
      field('type', $.type),
      '(',
      field('operand', $.expression),
      ')',
    )),
    selector: $ => prec.left('member', seq(
      field('operand', $.expression),
      '.',
      field('name', alias($.identifier, $.field_name)),
    )),
    record: $ => seq('new', field('type', $.type), field('body', $.field_list)),
    field_list: $ => seq('{', optional(commaSep1($.keyed)), '}'),
    keyed: $ => seq($.identifier, ':', $.expression),

    type: $ => choice(
      alias($.identifier, $.type_name),
      seq('[', ']', $.type),
    ),

    _target: $ => choice($.identifier, $.selector),

    string: $ => seq('"', repeat($._string_part), token.immediate('"')),
    _string_part: $ => choice(
      alias(token.immediate(prec(1, /[^"\n\\]+/)), $.string_content),
      $.escape_sequence,
    ),
    escape_sequence: _ => token.immediate(seq(
      '\\',
      choice(/[^xu]/, /x[0-9a-fA-F]{2}/),
    )),

    true: _ => 'true',
    // Nothing uses this rule, so `{` keeps its own kind.
    unused: $ => seq('{', $.number, '@'),
    number: _ => token(number),
    identifier: _ => /[_\p{XID_Start}][_\p{XID_Continue}]*/,
    comment: _ => token(choice(
      seq('//', /.*/),
      seq('/*', /[^*]*\*+([^/*][^*]*\*+)*/, '/'),
    )),
  },
});

/** One or more rules with commas between them. */
function commaSep1(rule) {
  return seq(rule, repeat(seq(',', rule)));
}
