# Tree-sitter Compatibility Reference

This reference defines Adze's current Tree-sitter compatibility contract. It
covers three related but separate surfaces:

- generated `TSLanguage` table-format and decode invariants;
- the `ts_compat` selected-tree adapter that projects from native Adze document
  facts;
- the [C functions of `adze-engine`](#the-c-functions-of-adze-engine), an
  experimental crate on which the parsers of imported grammars run.

Tree-sitter compatibility is an adapter surface. It does not define Adze's
native parse truth. `AdzeDocument` remains the canonical parse product, and
`ts_compat` exposes the selected tree for ecosystem interop.

Do not read this page as a full Tree-sitter parity claim. The supported subset
below is the current product contract; broader query, node-types, corpus, and
error-recovery parity remain explicitly tiered in
[`SUPPORT_TIERS.md`](../status/SUPPORT_TIERS.md).

Query compatibility has its own subset reference:
[`query-compatibility.md`](query-compatibility.md).

## How To Use The Adapter

Use the compatibility adapter when existing tooling expects Tree-sitter-shaped
`Tree` and `Node` traversal. Native Adze code should prefer
`grammar::parse()` for typed Rust values or `grammar::parse_document()` for
document facts.

Enable `ts-compat` for the generated-language examples below. It includes
`pure-rust`. Use the descriptor and start identity from the same generated
module. The constructor checks the versions, language pairing, field
metadata and start symbols before it returns a language.

```rust
let language = adze::ts_compat::Language::from_generated(
    grammar::GRAMMAR_NAME,
    &grammar::LANGUAGE_DESCRIPTOR_V2,
    &grammar::START_IDENTITY,
)?;
```

Use `ts_compat::Parser` to parse source directly into a Tree-sitter-shaped
selected tree:

```rust
let mut parser = adze::ts_compat::Parser::new();
parser.set_language(&language)?;
if let Some(tree) = parser.parse(source, None) {
    let root = tree.root_node();
    // Traverse the selected tree from root.
}
```

Passing an old tree to `Parser::parse` starts a fresh parse. A returned tree
can contain errors. Inspect `tree.has_errors()` before treating it as clean.

`Language::from_ts_language` remains available for older modules that
expose only a raw table. That table supports native lexing but lacks the
generated start identity and field projection. For example, a repeated
`entries` field may expose an internal list helper in a direct parse.
The raw table can also produce placeholder names in `node_types_json()`.
Regenerate the grammar and use `from_generated` for projected fields.

Use `Tree::from_document` when the application already has the native document
and wants a compatibility view over the same parse truth:

```rust
let document = grammar::parse_document(source)?;
let tree = adze::ts_compat::Tree::from_document(&language, &document);
let root = tree.root_node();
```

The second shape is the preferred product model for Adze-native tooling:
parse once into `AdzeDocument`, then project the selected Tree-sitter-shaped
view from that document.

The view leaves out hidden rules: repetition helpers, supertypes and rules
whose name starts with an underscore. Their children take their place, and
their field unless they have one or are extras, as in Tree-sitter. The document keeps all of them, so
`document.tree()` can show helper nodes such as `_object_repeat1`. Skip a node
there when `is_visible()` is false. One difference remains: hidden tokens and
skipped whitespace stay in the view as anonymous children. Named children are
the same in both, so prefer `named_child` to a child's position.

Keep the native document when the workflow needs diagnostics, ambiguity
summaries, JSON projection, typed CST, or typed AST extraction. The
Tree-sitter-shaped `Tree` is a view over one selected document tree; it is not a
replacement owner for every Adze parse fact.

Use this decision rule:

| If the caller needs... | Prefer... |
| --- | --- |
| Typed Rust values only | `grammar::parse(source)` |
| Diagnostics, ambiguity summaries, JSON, or multiple projections | `grammar::parse_document(source)` |
| Tree-sitter-shaped traversal from an existing document | `Tree::from_document(&language, &document)` |
| Parse source directly for Tree-sitter-shaped traversal | `ts_compat::Parser` |

## Concept Map

| Tree-sitter concept | Adze source |
| --- | --- |
| `Tree` | selected tree projected from `AdzeDocument` or parsed by `ts_compat::Parser` |
| `Node` | selected document node facts exposed through `ts_compat::Node` |
| `kind()` / `kind_id()` | alias-visible document identity |
| `grammar_name()` / `grammar_id()` | raw grammar identity |
| Fields | document edges plus generated language field metadata |
| Byte and point ranges | document node ranges |
| `ERROR`, missing, extra, aggregate error state | document flags and diagnostics where facts exist |
| S-expression | selected document tree |
| `node-types.json` | the file that a build writes lists alias names and collapses supertypes; `Language::node_types_json()` is an advisory projection with grammar names |
| Queries | documented subset in [`query-compatibility.md`](query-compatibility.md) |

Use the native APIs for typed Rust AST values, GLR ambiguity summaries,
user-facing diagnostics, and JSON projections. Check the support tiers for
each surface; switching APIs does not provide full query parity or make the
JSON and CLI schemas stable.

## Selected-tree Compatibility Subset

The compatibility adapter exposes one selected tree. Native GLR ambiguity
summaries stay on `AdzeDocument`; `ts_compat` does not expose raw forest data or
multiple parse alternatives.

### Covered Method Families

Current canaries cover these method families in the Stabilizing selected-tree
subset:

| Area | Supported surface |
| --- | --- |
| Tree entry | `Tree::root_node()`, `Tree::language()`, document-backed tree creation |
| Child traversal | `child(i)`, `named_child(i)`, `children(cursor)`, `named_children(cursor)`, `child_count()`, `named_child_count()` |
| Sibling and parent traversal | `parent()`, `next_sibling()`, `prev_sibling()`, named sibling filtering |
| Cursor traversal | forward, reverse/end, reset/reuse, depth, descendant indexing |
| Ranges | `start_byte()`, `end_byte()`, `start_position()`, `end_position()` |
| Descendant lookup | byte-range and point-range descendant lookup |
| Field lookup | `child_by_field_name()`, public field IDs, child field-name lookup |
| Identity | alias-visible `kind()` / `kind_id()`, raw `grammar_name()` / `grammar_id()` |
| Node flags | `is_named()`, `is_extra()`, `is_error()`, `has_error()`, `is_missing()` where facts exist |
| S-expression | named-node S-expression output using alias-visible identity |
| Language metadata | field-name/id lookup and node-kind metadata lookup |

### Every method

`ts_compat` has the methods below, with the names of the Tree-sitter Rust
binding. [A test](../../runtime/tests/ts_compat_method_table.rs) fails when this
table and the source differ.

| Type | Methods |
| --- | --- |
| `Point` | `new` |
| `Language` | `from_generated`, `from_ts_language`, `new`, `node_kind_count`, `node_kind_for_id`, `id_for_node_kind`, `node_kind_is_named`, `node_kind_is_visible`, `node_kind_is_supertype`, `field_count`, `field_name_for_id`, `field_id_for_name`, `node_types_json` |
| `Parser` | `new`, `set_language`, `language`, `parse` |
| `Tree` | `from_document`, `language`, `root_node`, `walk`, `root_kind`, `edit`, `changed_ranges`, `error_count`, `has_errors` |
| `Node` | `id`, `language`, `kind`, `kind_id`, `grammar_id`, `grammar_name`, `start_byte`, `end_byte`, `start_position`, `end_position`, `range`, `byte_range`, `child_count`, `named_child_count`, `descendant_count`, `child`, `named_child`, `children`, `named_children`, `children_by_field_name`, `children_by_field_id`, `child_with_descendant`, `first_child_for_byte`, `first_named_child_for_byte`, `parent`, `next_sibling`, `prev_sibling`, `next_named_sibling`, `prev_named_sibling`, `descendant_for_byte_range`, `named_descendant_for_byte_range`, `descendant_for_point_range`, `named_descendant_for_point_range`, `child_by_field_name`, `child_by_field_id`, `field_name`, `field_name_for_child`, `field_name_for_named_child`, `field_id_for_child`, `is_named`, `is_extra`, `is_error`, `is_missing`, `has_error`, `to_sexp`, `walk`, `utf8_text`, `text` |
| `TreeCursor` | `node`, `depth`, `descendant_index`, `goto_descendant`, `goto_first_child`, `goto_last_child`, `goto_first_child_for_byte`, `goto_first_child_for_point`, `goto_next_sibling`, `goto_previous_sibling`, `goto_parent`, `field_name`, `field_id`, `reset`, `reset_to` |

`from_generated`, `from_ts_language`, `Language::new`, `node_types_json`,
`from_document`, `root_kind`, `error_count`, `has_errors`, `text`,
`Node::field_name` and `Node::field_id_for_child` are Adze additions.

A `Node` is a small copy that can be compared with `==` and kept in a `HashSet`
or a `HashMap`. Two nodes are equal only if they are the same node of the same
document. `is_error` is false for a missing node, unlike `AdzeNode::is_error` in
`adze::document`. `{:?}` writes the kind and the positions, as in Tree-sitter.
Clippy's `mutable_key_type` warns about such keys, because a node refers to its
tree. You can allow it there: the hash and `==` use only the node's
number, which does not change.

These methods exist but behave differently:

- `child`, `named_child` and the counts use `usize`, as in version 0.25 of the
  binding. Versions from 0.26 take a `u32` index. `field_name_for_child` takes a
  `usize` here and a `u32` there.
- `child_with_descendant` returns `None` for a node that is not below this one.
  Tree-sitter can return an unrelated child.
- The root node of a cloned tree equals the root of the original. In
  Tree-sitter only the nodes below it do.
- With a grammar imported from Tree-sitter, `Tree::edit` moves the nodes of the
  tree, and `parse` with that tree reads only what changed. If the recorded edits
  do not lead to the new text, `parse` notices that and reads the whole text,
  where Tree-sitter would return old nodes. With all other grammars, `edit` only
  records the change: the nodes keep their old positions, and `parse` reads the
  whole text.
- `Tree::changed_ranges` uses the recorded edits, so call `edit` on the old tree
  first, as with Tree-sitter. For an imported grammar the ranges hold those that
  Tree-sitter finds between the trees of two fresh parses. A range can also hold
  a change that Tree-sitter does not report, such as a node with another field.
  The call passes over the parts that both trees share, so a small edit takes
  little time.
- For other grammars and text without errors the ranges equal those of a
  Tree-sitter parser for the same grammar, with one exception: a hidden token
  that becomes another hidden token is in a range here, because these tokens stay
  as nodes. Where the two parsers repair damaged text in different ways, the
  ranges differ too. The call applies each recorded edit and then reads both
  trees in full, so even a small edit takes time that grows with the size of the
  file.
- `to_sexp` writes `(ERROR)` for an error leaf and `(MISSING)` for a missing
  one, without the token's name. Tree-sitter writes `(MISSING "}")`. Both
  parsers give the same text each time for the same input.

These methods of the Tree-sitter Rust binding 0.25 do not exist here, so code
that calls them does not compile:

| Area | Missing methods |
| --- | --- |
| Parse states and lookahead | `parse_state`, `next_parse_state`, `next_state`, `parse_state_count`, `lookahead_iterator` |
| Changes after an edit | `has_changes`, `Node::edit` |
| Partial and other input | `included_ranges`, `set_included_ranges`, `parse_with_options`, `parse_custom_encoding`, the UTF-16 functions, `root_node_with_offset` |
| Time limits and cancellation | `set_timeout_micros`, `timeout_micros`, `set_cancellation_flag`, `cancellation_flag`, `Parser::reset` |
| Logging and graphs | `set_logger`, `logger`, `print_dot_graph`, `print_dot_graphs`, `stop_printing_dot_graphs` |
| Language details | `abi_version`, `metadata`, `name`, `supertypes`, `subtypes_for_supertype` |

To limit the time of a parse or to cancel it, call `parse` inside a closure of
[`adze::parse_stop`](api.md#limit-the-time-of-a-parse). A stopped parse returns `None`.

### Generated compatibility matrix

[`ts_compat_upstream_differential`](../../runtime/tests/ts_compat_upstream_differential.rs)
compares three ways to inspect the same source. It creates a view over a
native document, parses directly with a generated language and parses again
with an old tree. It compares the selected nodes and edges recursively,
including parent and sibling navigation, field IDs, cursor order, flags
and UTF-8 byte columns. The JSON cases also run the installed
`tree-sitter-json` grammar independently on the original input.

| Input or capability | Checked behavior | Difference or limit |
| --- | --- | --- |
| Empty object, equal entries and multiline Unicode keys | Entry order, key/value ranges, fields, punctuation, named descendants, navigation and typed values | Adze retains whitespace extras and anonymous key/value leaves. Upstream uses named string and number nodes. Each grammar has its own expected S-expression. |
| Missing brace and invalid value | Diagnostic spans, missing/error flags and the corresponding upstream position | Adze's failed tree exposes its first diagnostic as a child. Upstream keeps more of the object. |
| A block comment after a number | Upstream reports a named comment extra. Adze reports recovery and refuses typed extraction. | The example Adze grammar does not admit JSON comments. |
| Arithmetic and a reduce/reduce ambiguity | Native typed precedence and the selected GLR alternative agree with the adapter. | These are Adze comparisons. The compatibility view exposes one winner. |
| Generated node types | `Object.entries` is optional and repeated. `Entry` targets and unfielded children use the generated schema. | Metadata is advisory. In `Language::node_types_json()`, aliases can affect selected nodes without creating new node-type rows. |

### Comparing independent generated parsers

From the workspace root, use a C11 compiler and fetch the locked dependencies
for the host before the first run. The downstream Cargo commands run offline.

```sh
cargo fetch --locked --target host-tuple
cargo test --locked -p adze-tool --test native_start_identity -- --nocapture
```

The downstream crate first runs its ordinary and GLR tests.
The `selected-trees` configuration also builds two upstream C parsers from
independent grammar definitions. Each receives the same input bytes as Adze.
For each Adze result, the test checks the document, its projected tree and a
fresh direct compatibility parse. No parser consumes the other parser's tree.

| Inputs | Agreement | Observed differences |
| --- | --- | --- |
| `x`, `y`, `x+y`, `y+x` | Both Adze declaration orders and upstream agree on the named S-expression, field labels, ranges and visible aliases `sum` and `source_file`. | Adze keeps the grammar names `letter_x` and `letter_y`. The upstream generator uses the visible names for these single-use aliases. Both distinguish the original IDs from the visible IDs. The anonymous operator is called `plus` in Adze and `+` upstream. |
| `x+y+x`, `y+x+y` | Both parsers accept each ambiguous sum. Adze reports one ambiguity. | Adze groups the right pair in either declaration order. Upstream groups the left pair. |
| Imported `!x` and `!xxx` | Both yield `(entry)`. | Adze exposes the immediate run of `x` as one anonymous child. Upstream hides it. |
| `!xxxλ`, `! x`, `!` | Both signal errors. The first two faults span bytes `4..6` and `1..2`. | Upstream nests an unexpected character in the first two error nodes. At end of input Adze marks a missing child at `1..1` and upstream marks the whole input as an error. |

The two query engines select the same letters with the same patterns.
For `x+y+x`, `(sum char_x: (sum) @part)` captures the displayed child and
selects bytes `0..1` and `4..5`. The test also checks `char_y`, reversed
inputs and a missing letter.

Both query engines can capture the named `left` and `right` operands of
the outer sum directly. The ranges reflect the chosen grouping. For
`x+y+x` the left operand spans `0..1` in Adze and `0..3` upstream.

The sum grammar uses the Adze IR directly. Only the immediate-token grammar
uses the JavaScript importer. These cases do not establish general support for
importing aliases.

### Ambiguous Input

Another downstream crate builds ten small grammars for both parsers. It also
lists every derivation of each input straight from the rules, and builds these
grammars and five more from a `grammar.js`.

```bash
cargo test --locked -p adze-tool --test ambiguous_equivalence
```

On every input:

- both parsers accept, and each returns one of the listed derivations;
- Adze reports as many alternatives as there are derivations, and none when
  there is only one;
- the projected and the direct compatibility trees equal the document's tree;
- operators with declared levels give the same tree in both parsers;
- when rules have a score (`prec_dynamic`), both parsers choose a tree with the
  highest total, and Adze names the score as the reason if only one tree has it;
- where the trees are equal, both query engines return the same matches,
  apart from the [listed anchor cases](query-compatibility.md#field-constraints-and-anchors)
  and [one kind of shorter match](query-compatibility.md#how-many-matches-a-pattern-gives).

A tie in a grammar written in Rust is broken differently, on purpose. Adze
compares the trees and takes the one with the smallest structure in source
order, so the choice depends only on the grammar and the text. Tree-sitter compares scores and then symbols. When
those are equal it keeps the subtree that reached the shared stack first.

| Input without levels | Adze | Tree-sitter |
| --- | --- | --- |
| `n+n+n` | `n+(n+n)` | `(n+n)+n` |
| `n+n*n` | `n+(n*n)` | `(n+n)*n` |
| `n*n+n` | `n*(n+n)` | `(n*n)+n` |
| `-n-n-n` | `-(n-(n-n))` | `-((n-n)-n)` |
| `-n-n`, `n--n` | same tree | same tree |
| `if if x else x` and longer forms | `else` joins the nearest `if` | same tree |
| two rules for one token | the rule with the lower symbol | same rule |

The [test](../../tool/tests/fixtures/ambiguous_equivalence/src/lib.rs) records
each difference. Other grammars can differ elsewhere. With another
rule order, for example, Tree-sitter can give the `else` to an outer `if`.
Declare a level when the grouping matters.

#### Ties in an imported grammar

A parser built from a `grammar.js` or `grammar.json` takes the steps of
Tree-sitter's parser, with the same limits. Its authors tested the grammar
against the choices that come out of them. In C, for example, `(a)(b)` is a call
and not a cast. The parser follows at most 6 readings and stores 8 ways down from
one stack entry, so it needs far less time and memory than one that keeps every
reading.

`document.ambiguities()` still lists the other readings, with `TreeSitterOrder`
as the reason for a choice between equal ones. The first call parses the text
again and keeps every reading this time, so it can take longer than the parse
did. The JSON form of a document lists them too, so writing it makes that call.
The list is empty if the text has more readings than the
[built-in limit](api.md#limit-for-ambiguous-input) allows.

Inside `adze::ambiguity_budget::with_ambiguity_limit`, the parser keeps every
reading from the start, because the limit counts them. It then finds
Tree-sitter's choice by repeating the steps on the finished parse. The same
happens to text with a mistake, and if a text takes too many steps. If that
search gives up too, Adze's own order decides.

Some grammars leave most decisions open and ask their scanner for a different
token in each reading, as the inline grammar of Markdown does. There, no choice
among finished trees repeats what Tree-sitter's limits drop on the way. Such a
parser only takes Tree-sitter's steps, so it reports no ambiguities and has no
use for a limit. The import chooses this for a grammar with more conflicts than
states if more than one state of 200 has several ways to go on with two or more
scanner tokens, and for one with twice as many conflicts if any is over a scanner
token. If a text takes too many steps, the parse ends with an error, because
Adze's own order would give another tree.

A score from `prec.dynamic` counts only where Tree-sitter counts it. If a
hidden rule has one part and the parser has no other choice behind that part,
Tree-sitter leaves out the rule and its score.

Where it follows every reading, Adze keeps the one with the highest total score.
Tree-sitter can lose that reading to its limits, so a lower ambiguity limit can
change the tree of such a text. In Go this happens in a parameter list with ten
or more entries.

In a comparison of random imported grammars without scores, the trees matched
on 950 of 954 ambiguous inputs. With scores, 427 of 431 matched. In the other
four, Tree-sitter's reading has a lower score.

A comment counts as a child there, so it can change the choice: `n+n+n` groups
left without levels, and `n+n/*c*/+n` groups right. Two rules over the same
children can differ in a field or an alias only. Tree-sitter takes the one that
sorts first by those names, and one without a name before one with it. Random
grammars with comments, fields and aliases matched on 4,726 of 4,741 ambiguous
inputs.

Repetitions that meet or nest are the hardest case, because Tree-sitter joins
their parts in an order that Adze has to repeat. Random grammars full of them
matched on 2,491 of 2,683 valid inputs. In most others, each parser returned
a valid tree or, in a few cases, only one of them accepted the input.

A document keeps at most 1,024 alternatives, so a longer input can have more
derivations than it lists.

### Importing grammar.js

[Import a Tree-sitter grammar](../how-to/import-a-tree-sitter-grammar.md) shows
the steps. `adze_tool::pure_rust_builder::build_parser_from_grammar_js` and
`adze-gen generate --grammar grammar.js` evaluate the file and build a parser
from the result. Published grammars were compared with their own C parsers on
complete source files. A file counts as equal when every node kind, field, byte
range and anonymous token agrees.

| Grammar | Generates | Equal trees | What differs |
| --- | --- | --- | --- |
| JSON | yes | 242 of 242 valid files | Nothing in this sample. |
| Go | yes | 400 of 400 valid files | Nothing in this sample. |
| JavaScript | yes | 399 of 399 valid files | Nothing in this sample. |
| Python | yes | 120 of 120 files | Nothing in this sample. |
| PHP | yes | 109 of 109 files | Nothing in this sample. |
| YAML | yes | 119 of 119 valid files | Nothing in this sample. |
| Lua | yes | 496 of 496 valid files | Nothing in this sample. |
| Java | yes | 120 of 120 files | Nothing in this sample. |
| Rust | yes | 117 of 117 files | Nothing in this sample. |
| C | yes | 383 of 383 valid files | Nothing in this sample. |
| TOML | yes | 119 of 119 valid files | Nothing in this sample. |
| CSS | yes | 229 of 229 valid files | Nothing in this sample. |
| HTML | yes | 208 of 208 valid files | Nothing in this sample. |
| TypeScript | yes | 117 of 117 valid files | Nothing in this sample. |
| Ruby | yes | 39 of 39 files | Nothing in this sample. |
| C# | yes | 316 of 316 valid files | Nothing in this sample. |
| Bash | yes | 860 of 860 valid files | Tree-sitter refuses a file that ends with a line continuation. Adze accepts it. |
| C++ | yes | 652 of 652 valid files | Nothing in this sample. |
| Kotlin | yes | 194 of 194 valid files | Nothing in this sample. |
| Swift | yes | 85 of 85 valid files | Nothing in this sample. |
| Haskell | yes | 239 of 239 valid files | Nothing in this sample. |
| Scala | yes | 196 of 196 valid files | Nothing in this sample. |
| OCaml | yes | 197 of 197 valid files | Nothing in this sample. |
| SQL | yes | 219 of 219 valid files | Nothing in this sample. |
| PowerShell | yes | 172 of 172 valid files | Nothing in this sample. |
| Fortran | yes | 104 of 104 valid files | Nothing in this sample. |
| D | yes | 50 of 50 valid files | Nothing in this sample. |
| Objective-C | yes | 196 of 196 valid files | Nothing in this sample. |
| Make | yes | 443 of 443 valid files | Nothing in this sample. |
| Verilog | yes | 468 of 469 valid files | After a `define` without a body, Tree-sitter can read an indented next line as the body. |
| SystemVerilog | yes | 1,964 of 1,970 valid files | The other six have another tree. None is refused. |
| Markdown, blocks | yes | 400 of 400 files | Nothing in this sample. |
| Markdown, inline text | yes | 894 of 894 valid files | Nothing in this sample. Its parser takes [Tree-sitter's own steps](#ties-in-an-imported-grammar). |
| reStructuredText | yes | 484 of 484 valid files | Accepts text such as `}` in a line before `{::`, which Tree-sitter refuses. |

The Go, JavaScript, Lua, C, C++, C# and Bash rows, and those from Kotlin on, were
counted with `glr` on source packages of a Linux distribution. Few or no files were at
hand for Ada, Cap'n Proto, F#, GDScript, INI, Julia, KDL, MATLAB, Odin, Squirrel
and Thrift. Their grammars generate, and short samples gave equal trees.

Of 102 published grammars that were tried, 101 import. The exception is the older
of two Perl grammars.

Of the two published Perl grammars, the maintained one is accepted (crate
`ts-parser-perl` 2.1.4). All of 1,487 files that Tree-sitter accepts have an equal
tree. The import refuses the older one (crate `tree-sitter-perl` 1.1.2), with an
error that names the reason.

Both have tokens that can match nothing. Tree-sitter's lexer returns such a token
empty where nothing else fits, and only then asks the scanner for the tokens that
follow. Adze's lexer returns no empty tokens. The generated parser asks the
scanner for those tokens in a second step instead, once the lexer has found no
text. Tokens of the lexer that Tree-sitter would not read beside the empty one are
left out. Where both kinds follow, as in the older Perl grammar, the order can
differ, so the import refuses the grammar.

A byte order mark at the start of the text is not part of it. The root node
starts after the mark, as in Tree-sitter, and byte positions still count it. A
grammar written in Rust has to accept the mark itself.

The generated parsers of large languages, such as C++ and Perl, are large.
`rustc` takes 10 to 40 seconds for each on a machine with four cores.

Parsers of imported grammars now run on `adze-engine`, which takes Tree-sitter's
own steps with its tables. So the differences in trees and tokens that are named
above and below hold only for the grammars that keep Adze's engines. The
[ownership guide](parser-engine-ownership.md#imported-grammars) lists those. The
counts above are from before that change and were not taken again.

`cargo test --locked -p adze-tool --test upstream_grammar_import` repeats the
comparison for JSON and for grammars that combine the features below. Add
`-- --ignored` to compare Go, which downloads the published grammar.

- The evaluator covers the subset of JavaScript that grammars use: constants,
  functions, `if`, `for…of`, spread, destructuring, template strings, `RegExp`,
  optional chaining and common array, string and `Object` methods. After its
  construction, an array can change through `push`, an object through
  `Object.assign`, and `module.exports` also through an assignment to one of its
  properties. Anything else is an error that names the line. The finished `grammar.json` avoids such errors.
- `require` and `import` load other `.js` and `.mjs` files, and
  `grammar(base, { ... })` extends the grammar that one of them exports. A relative
  name starts at the file that loads it. Any other name is looked up in
  `node_modules` of each parent directory and then beside the grammar's package.
  `export ... from` and JSON files are not supported.
- A build script should watch every file that the grammar reads. The function
  `adze_tool::grammar_js::evaluate_grammar_js_file` returns the list.
- Precedence follows Tree-sitter, including named levels, `precedences` lists
  and levels below the production. A conflict that remains is kept for the
  GLR driver even if `conflicts` does not list it. Tree-sitter reports it.
- Enable the `glr` feature for a grammar with remaining conflicts.
- A C scanner beside the grammar file or in its `src` is called. A Cargo build
  script that uses the `build_parsers` feature also compiles and links it. After
  `adze-gen generate`, compile and link the scanner yourself. JavaScript and Python
  need theirs. External scanners remain
  [Experimental](https://github.com/EffortlessMetrics/adze-swarm/issues/931).
- `token.immediate` allows no whitespace and no line continuation in front.
  In a grammar with a `word` token, Tree-sitter ignores it for keywords and for a
  pattern that matches exactly what `word` matches. Adze does not. Where
  whitespace stands before such a token, it reports an error, or reads a keyword
  as a `word` if the grammar allows one there.
- A word in a `reserved` set is never read as the `word` token where that set
  holds, as in Tree-sitter: `def f(False): pass` is an error in Python. Every
  reserved word must be a token of the grammar. If several readings are open,
  Tree-sitter can use a token for one of them that it read for another, and so
  accept a reserved word. Adze reads the token again.
- Of two tokens that match the same text, the one with the higher precedence
  wins, then a string, then an immediate token, then the token that the grammar
  uses first. Whitespace yields to tokens, except those below precedence zero.
  Where a pattern such as `[^\n]` also matches the whitespace, the lexer goes on
  behind it, and a token there wins with a higher precedence, or with an equal
  one if it ends later. At `prec(-1)` the longer of a token and whitespace wins, as in Tree-sitter.
  Below that, adze skips the whitespace first even if the token is longer.
  A token that wins against the `word` token also wins against keywords.
- A token below precedence zero may begin with whitespace, such as the text of a
  string. If a token of higher precedence follows that whitespace, it wins and
  its node includes the whitespace, as in Tree-sitter.
- A rule in `extras` may consist of several tokens. Its node has the children and
  fields that Tree-sitter gives it. The GLR driver reads such a comment as one
  token and builds its node afterwards. Another rule can use the token that it
  begins with.
- A rule can also require an extra that the external scanner returns, such as
  the comments of KDL.
- A node that gets the name of a hidden rule from `alias` is visible.
- Static precedence levels, from `prec`, `prec.left` and `prec.right`, can be any
  numbers. Only their order matters, so a grammar whose levels exceed 16 bits
  gets new numbers in the same order. `prec.dynamic` adds up, so its scores have
  to fit in 16 bits.
- A named token that can match nothing has a node also when it is empty. If
  white space follows, that node stands behind it, and in Tree-sitter before it.
  No whitespace is skipped in front of its text, so BibTeX refuses
  `@article{ key}`.
- The external scanner is not called again after text that a pattern in `extras`
  matched, such as whitespace. It is called again after a named comment, and
  after a pattern that a rule also requires, such as Elixir's line break.
- A `'\0'` in a rule also matches the end of the input and leaves an empty node,
  so the last statement of a Go file needs no line break. `tree-sitter generate`
  supports this only for some lexer states.
- `build_parser_from_grammar_json` builds the same parser from the
  `grammar.json` that `tree-sitter generate` writes.
- A newline written as the string `'\n'` ends at the first line break. The
  pattern `/\n/` also takes the empty lines after it when `extras` contains
  `/\s/` and the token is not immediate, as in Tree-sitter.
- Rules that nothing refers to are left out, as in Tree-sitter.
- Large grammars build much faster when Cargo optimizes the build script:
  set `opt-level = 2` under `[profile.dev.build-override]`, and under
  `[profile.release.build-override]` for release builds.

### Where Broader Coverage Is Needed

These surfaces have targeted tests, but still need broader
fixture and imported-grammar proof before promotion:

- alias-visible identity across all generated parser paths;
- selected-tree error and missing-node projection for recovered generated input;
- node-types metadata for additional generated and imported grammars;
- GLR selected-tree determinism for a broader conflict matrix;
- parity against imported grammar fixtures beyond the current smoke/canary set.

### Advisory or future

These are not product claims yet:

- full Tree-sitter query parity;
- alias-visible names in `Language::node_types_json()`;
- parse-state metadata;
- incremental edit parity;
- C ABI stability of generated languages and `ts_compat` for arbitrary external
  consumers;
- full imported grammar corpus compatibility;
- raw GLR forest exposure through `ts_compat`.

### Known gaps and not-planned boundaries

The selected-tree adapter is not a promise that every Tree-sitter consumer can
switch without inspection. Before adopting it, check these boundaries:

- query behavior is a documented subset, not full Tree-sitter query parity;
- alias names are in the `NODE_TYPES.json` of a build, not in
  `Language::node_types_json()`;
- imported grammar corpus parity is not promoted yet;
- parse-state metadata and incremental changed-range parity are not promoted;
- raw GLR forest data is native Adze data and is not exposed through
  `ts_compat`;
- diagnostics remain native `AdzeDocument` facts even when error and missing
  flags are projected onto compatibility nodes.

### The C functions of `adze-engine`

The crate [`adze-engine`](../../engine/README.md) exports the functions of
`tree_sitter/api.h` from Tree-sitter 0.27.3 and can take the place of
`libtree-sitter` in a program. It is **experimental**. Parsers that Adze builds
from a `grammar.js` or `grammar.json` [run on the same
crate](parser-engine-ownership.md#imported-grammars), but not through these
functions. `ts_compat` reads their trees and has an interface of its own.

[`engine/parity`](../../engine/parity/tests/same_results.rs) compares it with the C
library 0.27.3 for the JSON grammar: each node, its state and its flags, the
neighbours of a node, changed ranges after edits, and the matches and mistakes of
queries. By default a tree after an edit equals C's tree for the new text alone.
With `ts_parser_set_exact_reuse` it equals the one that C makes from the edited
tree, which can differ. Both are compared. Grammars with a scanner, keywords or conflicts are not covered there. The
functions for Wasm and for dot graphs do nothing.

```bash
cargo test --locked --manifest-path engine/parity/Cargo.toml
```

### Proof commands

Representative selected-tree proof is tracked in
[`SUPPORT_TIERS.md`](../status/SUPPORT_TIERS.md). The main local canaries are:

```bash
bash scripts/check-selected-trees.sh
cargo test -p adze --features "pure-rust,glr,ts-compat" --test ts_compat_selected_tree -- --nocapture
cargo test -p adze --features "pure-rust,ts-compat" --test ts_compat_tree_children -- --nocapture
cargo test -p adze --features "pure-rust,ts-compat" --test ts_compat_tree_cursor -- --nocapture
cargo test -p adze --features "pure-rust,ts-compat" --test ts_compat_language_fields -- --nocapture
cargo test -p adze --features "pure-rust,ts-compat" --test ts_compat_node_metadata -- --nocapture
cargo test -p adze --features "pure-rust,ts-compat" --test ts_compat_node_error -- --nocapture
cargo test -p adze --features "pure-rust,ts-compat" --test ts_compat_to_sexp -- --nocapture
```

Promotion of this subset should use the consolidated `ts_compat_selected_tree`
matrix plus targeted method-family canaries rather than relying only on
scattered tests.

Do not promote this page, README wording, or support-tier rows to a Stable
Tree-sitter compatibility claim unless the relevant method family has a proof
command, CI lane, known-gap statement, and rollback path.

## Critical ABI Contract

**DO NOT CHANGE WITHOUT UPDATING BOTH ENCODER AND DECODER**

This document defines the exact binary format and invariants that must be maintained for Tree-sitter compatibility.

### Action Tag Constants
- `Error = 0` - Error action
- `Shift = 1` - Shift to state
- `Reduce = 3` - Reduce by rule (Note: 2 is Recover in Tree-sitter)
- `Accept = 4` - Accept the input

### Column Layout
- **Dense mapping**: Columns are 0..N-1 with no gaps
- **Token-first ordering**: 
  - Tokens occupy columns `[0..tcols)` where `tcols = token_count + external_token_count`
  - Non-terminals occupy columns `[tcols..N)`
- **External tokens**: Must be within the token band

### Action Encoding
- **Shift**: Encodes target state ID
- **Reduce**: Encodes rule ID (child_count derived from `rules[id].rhs_len`)
- **NT GOTO**: Represented as `Shift(next_state)` in NT columns
- **Accept**: Located at `GOTO(I0, start_symbol)` on EOF

### Table Structure
- **Action table**: 2D array `[state][symbol] -> Vec<Action>`
- **Symbol mapping**: `symbol_to_index` provides column for each symbol
- **Rules**: Each rule has `lhs` symbol and `rhs_len` 
- **Production LHS**: `production_lhs_index[i]` gives column index of rule i's LHS

### Decoder Requirements
- Must iterate **all** columns (not just token columns)
- Must handle multi-action cells (GLR)
- Must respect precedence/associativity ordering
- No sentinels (65535) in dense band

### External Scanner Integration
- `lex_modes`: Array of size `state_count`
- `external_token_count`: Number of external tokens
- External scanner results map to columns `[token_count..token_count+external_token_count)`

### Compression
- Small-table uses index pairs for state/symbol lookup
- Large states use full row encoding
- Actions compressed with variable-length encoding

### Invariants Enforced by Tests
1. Tag constants verified at compile time
2. Accept = GOTO(I0, start) shape preserved
3. No sentinel values in symbol tables
4. EOF within token band (typical case)
5. LHS/production agreement
6. External tokens in correct band
7. Normalization performance bounded

## Format Versions
- Current: Tree-sitter Language Version 15
- Minimum Compatible: Version 13

## ABI Stability
The table ABI targets Tree-sitter language version 15 for the covered table
formats and action encodings. Compatibility claims are proof-driven: do not
claim full Tree-sitter runtime parity until the relevant method family, query
behavior, node-types metadata, and imported grammar corpus proof exist.

## Runtime Node Identity

This file covers generated `TSLanguage` table format and decode invariants.
The `ts_compat::Node` runtime identity APIs have a separate contract in
[`ts-compat-node-identity.md`](ts-compat-node-identity.md).
Current alias-aware semantics and remaining parity gaps are documented in
[`ts-compat-alias-semantics.md`](ts-compat-alias-semantics.md).

Current `ts_compat` nodes expose alias-visible identity for known production
alias sequence entries while preserving raw grammar identity:

- `kind()` and `kind_id()` use the alias-visible symbol when a production alias
  applies, otherwise the parsed node symbol,
- `grammar_name()` and `grammar_id()` remain the raw parsed grammar symbol,
  ignoring aliases,
- alias metadata is preserved in generated tables and decode output and is now
  projected into parsed node identity for the covered node-identity/S-expression
  canaries.

Do not change alias-visible node identity, S-expression alias behavior, or
node-types alias behavior without updating that contract and its canaries.

## Runtime Node-Types Metadata

`ts_compat::Language::node_types_json()` exposes an advisory Tree-sitter-style
`node-types.json` projection generated from the language grammar metadata. The
current projection covers generated node kinds and field metadata, but it is not
full Tree-sitter parity.

`Language::from_generated` takes field cardinality, child and subtype facts
from the same descriptor as the document parser. Target names come from
the generated language's symbol table. For example, an anonymous terminal
called `minus` that matches `-` appears as `minus` in this view. The build-time
file can instead use the literal `-` because the generator has the original
token patterns. The raw ABI alone cannot recover that spelling.

The `NODE_TYPES.json` that a build writes lists the names that trees show. An
alias has its own row, with the fields and children of every rule shown under
it, and parents list it among their types. The grammar name stays beside it only
where a node also appears without the alias. For a small grammar with aliases of
tokens, rules and literals the file has the same rows, fields, children and
cardinalities as tree-sitter 0.25.10. The same holds for a grammar with nested
supertypes: a supertype lists its direct subtypes, and a field or child list that
names a supertype does not repeat them. Some published grammars still differ in
other ways. Adze lists hidden tokens in fields, because its trees keep them, and
tokens that a scanner declares but no rule uses. It does not list a supertype
that is also in `inline`.

`Language::node_types_json()` still reports the grammar's own names, because a
decoded language does not say which children of a hidden rule have an alias.
