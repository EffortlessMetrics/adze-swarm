# Upgrade an existing Adze parser

Keep your grammar, `build.rs`, application and tests. Change the **runtime and
build tool together**. This guide uses two source checkouts with Rust 1.95.0.
It makes no assumption about which versions are available on crates.io.

## 1. Save a working baseline

Keep the application's existing `Cargo.lock`. If you have no lockfile,
run `cargo generate-lockfile` first. Cargo may need registry access to
select versions missing from your local cache. To prepare for offline work,
run `cargo fetch --locked` while connected for each dependency graph.

Use a fresh output directory for each Adze version. Cargo can reuse a
different revision's `libadze.rlib` from a shared directory even when
`cargo tree` lists the right version. This can cause a missing
`START_IDENTITY` error in generated code or make a test exercise the
wrong runtime. The commands below separate both the final artifacts
(`--target-dir`) and intermediate files (`build.build-dir`).

From the application directory, run the baseline and keep its output.

```sh
cargo --config "build.build-dir='target/adze-before'" test --locked --target-dir target/adze-before
```

Save `Cargo.toml`, `Cargo.lock` and the Git revision of your current Adze
checkout. If you inherit dependencies, save the workspace `Cargo.toml` too.

Include a valid expression with a known result and a syntax error with a
known location. Also include a valid value followed by extra text, such as
`1 2`. 0.9.0 could
[drop that text without an error](#text-after-a-complete-value).
Check your hand-written `Extract` implementations too.

## 2. Change only the dependencies

For example, put your application next to two Adze checkouts named `adze-old`
and `adze-candidate`. In the application's manifest, change the path prefix
on **both** dependencies. Keep the features you already use.

```diff
 [dependencies]
-adze = { path = "../adze-old/runtime", default-features = false }
+adze = { path = "../adze-candidate/runtime", default-features = false }

 [build-dependencies]
-adze-tool = { path = "../adze-old/tool" }
+adze-tool = { path = "../adze-candidate/tool" }

 [features]
 default = ["pure-rust"]
 pure-rust = ["adze/pure-rust"]
```

If you also name `adze` in dev-dependencies, point that entry at the same
runtime. Update matching version requirements if you pin both paths and versions.
For inherited dependencies, edit the workspace declaration.

Run these commands in your application. The first run lets Cargo update the
lockfile for the new dependency graph. Review that diff before keeping it.

```sh
cargo --config "build.build-dir='target/adze-candidate'" test --target-dir target/adze-candidate
cargo tree --locked --depth 1
cargo --config "build.build-dir='target/adze-candidate'" test --locked --target-dir target/adze-candidate
```

Check the paths and versions for both `adze` and `adze-tool`. Compare the same
test names, values, byte ranges and error cases with the baseline. If a build
fails, keep its first error and check for mixed dependency sources before
changing your grammar. Generating a new starter would replace the code you
need to test.

### When the application is a workspace member

An application inside the old checkout's workspace, such as
`samples/downstream-demo`, reaches Adze through `../../runtime`. Work in a
copy of that checkout so the original stays as your rollback. Count the
extra directory levels when you point at the candidate. With the two
checkouts side by side, the three entries change like this.

```diff
 [dependencies]
-adze = { path = "../../runtime", default-features = false }
+adze = { path = "../../../adze-candidate/runtime", default-features = false }

 [dev-dependencies]
-adze = { path = "../../runtime", default-features = false, features = ["ts-compat"] }
+adze = { path = "../../../adze-candidate/runtime", default-features = false, features = ["ts-compat"] }

 [build-dependencies]
-adze-tool = { path = "../../tool" }
+adze-tool = { path = "../../../adze-candidate/tool" }
```

The application keeps the old workspace's manifest and lockfile. Entries
written as `{ workspace = true }` still take their versions from the old
workspace. The first run without `--locked` rewrites that workspace's
`Cargo.lock`. Expect both Adze versions there afterwards, because other
members still use the old sources. Cargo may also move shared dependencies
to satisfy the candidate. With the preserved example, `serde_json` moved
from `1.0.149` to `1.0.157`. Check with `cargo tree --locked --depth 1`
that the application itself lists only the candidate `adze` and `adze-tool`.

A relative `--target-dir` is resolved from the directory where you run
Cargo. Run from the application directory and the output lands in
`<application>/target/`, not in the workspace's `target/`.

Keep using the matching output directories when switching revisions.
To **roll back**, restore the saved manifests, lockfile and prior Adze
source revision. Repeat the baseline command with `target/adze-before` and
compare the results to the ones you saved.

### Generated projection structs

If you build your grammar with `adze-tool`, rebuild the generated parser with
the matching runtime and tool. Keep changes in the grammar or generator.
Hand edits to generated files will disappear on the next build.

Code that constructs `adze::generated_schema` structs directly may need
changes when moving between development revisions of 0.10.0.
[Field projection changed in #1498](https://github.com/EffortlessMetrics/adze-swarm/pull/1498).

- If `GeneratedOwnerProjection` has no field named `rhs` or `fields`, group
  those slices in a `GeneratedOwnerAlternative` for each prepared rule.
  Pass the alternatives in producer order. Read the fields from the
  selected alternative.
- If a `GeneratedFieldOccurrence` literal is missing `transparent`, use
  `None` for a direct field. For a hidden helper, use the transition
  supplied by the producer.
- If any owner has multiple alternatives or a field uses a transparent
  helper, set `GeneratedFieldProjectionV1.projection_revision` to `4`
  and keep `format_version` at `1`. Rebuild the metadata for the matching
  runtime.

For example, the direct field below still names the operand at position
zero with target 13. The numbers illustrate one rule. Use the identities
from your own grammar.

```rust
use adze::generated_schema::{
    GeneratedFieldOccurrence, GeneratedOwnerAlternative, GeneratedOwnerProjection,
};

const FIELD: GeneratedFieldOccurrence = GeneratedFieldOccurrence {
    name: "operand",
    position: 0,
    target: 13,
    optional: None,
    repeat: None,
    transparent: None,
};

const PROJECTION: GeneratedOwnerProjection = GeneratedOwnerProjection {
    owner: 29,
    alternatives: &[GeneratedOwnerAlternative {
        rhs: &[13],
        fields: &[FIELD],
    }],
};
```

The [API comparison](../status/api-snapshot/README.md#compare-the-six-profiles)
lists the source revisions. The preserved application below does not
construct these structs directly.

### Behavior changes in 0.10.0

A successful build doesn't show that results stayed the same. Check each
entry that applies to your grammar or tool. Regenerate the parser with the
matching runtime first.

#### Text after a complete value

`parse` now returns an error when other text follows a complete value. 0.9.0
could drop that text and return the value. With an arithmetic grammar, `1 2`
gave `Number(1)` and `1 + 2 3 + 4` gave the sum of 1 and 2. Both now report the
extra number. Add such inputs to your tests before you upgrade, because
tests with only valid input don't show the difference.

#### Grouping of `a[i]`, `f(x)` and `a ? b : c`

A precedence attribute now applies when the operator isn't the last token of
the variant. The old generator ignored it there. Compare the trees for
expressions that mix these forms with other operators, such as `-a[i]` and
`a + b ? c : d`. If you changed levels to work around the old grouping, undo
that. See [Set and test operator precedence](handle-precedence.md).

#### Queries on a variant with one named field

A variant such as `Pair { inner: Pair }` in an enum `Item` now has its own
node, `Item_Pair`, and the `inner` field belongs to that node. Change a query
like `(Item inner: (Pair) @p)` to `(Item_Pair inner: (Pair) @p)`. The typed
value keeps its shape. Converting it used to fail.

The same applies when that field is an optional token, an optional list of
tokens or a list with optional elements, as in
`Words { words: Option<Vec<String>> }`. Such a variant used to be refused when
the field was absent.

A tuple variant whose only field is a list or optional field of tokens, such as
`Words(Vec<String>)`, also has its own node now. It used to lose its list.

#### Queries on lists, renamed nodes and quoted tokens

Queries now see the same nodes as in Tree-sitter:

- A pattern finds every element of a repetition. It used to stop at a helper
  rule, so `(array (number) @n)` could return only the first number. Remove
  patterns that named a helper rule or matched the later elements separately.
- A node that the grammar renames with `alias` matches its new name and no
  longer the old one.
- A quoted token such as `"get"` matches only an anonymous token, not a name
  that is spelled the same.

`#match?` and `#not-match?` now look for the expression anywhere in the text. They
used to compare the whole text, so `(#match? @name "id")` selected only `id` and
now also selects `width`. Write `^` and `$` around an expression that has to
cover all of it, as in `"^(id|name)$"`.

When a capture holds several nodes, `#not-eq?` and `#not-match?` now need every
one of them to differ. They used to accept a match when only one did.

`adze::query::ast::PatternNode` has a new field, `test`. Build one with
`PatternNode::new` or `PatternNode::matching` instead of a struct literal.

#### Ranges in `Spanned<T>`

When the last part of a value is absent, its range now ends at its last
token. It used to include the whitespace or comments after it. Update saved
ranges that depended on this.

#### Cancellation flags

In `adze::pure_parser` and `adze::pure_incremental`, `set_cancellation_flag`
takes `Option<Arc<AtomicBool>>`. It used to take a raw pointer. Pass a clone
and keep the original to cancel from another thread:

```rust,ignore
let flag = Arc::new(AtomicBool::new(false));
parser.set_cancellation_flag(Some(Arc::clone(&flag)));
```

#### Fields of an incremental forest node

`adze::glr_incremental::ForestNode` now implements `Drop`. Code that moves a
field out of an owned node, such as `let alternatives = node.alternatives;`,
no longer compiles. Clone the field, or use `std::mem::take` on `alternatives`.

#### A new reason for choosing a token

`adze_glr_core::lexical_commitment::LexicalSelectionReason` has a new variant, `EarlierStart`.
Add an arm for it if you match every variant without a wildcard.

#### JSON tree helpers

In `adze::serialization`, `tree_to_json`, `node_to_json` and
`TreeSerializer::serialize_node` now return a `Result`. Add `?` or handle the
error, which reports a tree nested deeper than 1,024 levels. For deeper trees
use `ParseDocument::to_json_string` or `SExpressionSerializer`.

#### Fields of a parsed query pattern

In `adze::query::ast`, `PatternNode::fields` lists only the node's own fields.
A lookup such as `root.fields["left"].fields["name"]` finds nothing. Follow
`PatternChild::Field` in `children` instead.

#### Reasons for choosing a reading

`adze::glr_parser::SelectionReason` is now `#[non_exhaustive]`, so that later
releases can add a reason. Add a `_ =>` arm to a `match` on it. Comparing with
`==` works as before.

The first new reason is `TreeSitterOrder`. Only a parser built from a
Tree-sitter grammar reports it. See
[Ambiguous Input](../reference/tree-sitter-compatibility.md#ties-in-an-imported-grammar).

#### `adze-tool` without default features

The `cli` module and the `adze-gen` command need the `cli` feature. It is on
by default, so add it only when you set `default-features = false`. A build
that needs only Rust parsers can use
[`pure_rust_parsers`](../../tool/README.md#build-only-rust-parsers).

#### Precedence levels above 32767

The generator now reports an error for these. They used to wrap to a negative
level and could reverse a grouping. Only the order of levels matters, so
choose smaller numbers.

#### Imported `prec.dynamic`

It now scores complete trees at run time. It used to settle the conflict when
the parser was generated. Enable `glr` for such a grammar, or give the rule a
static level.

#### Operators in their own struct or enum

A level now also applies when the operator token is inside its own type, as in
`Binary(Expr, Operator, Expr)`. With `prec_left`, `a - b - c` used to group
from the right there. The build now warns when no level decides which operator
takes a shared operand. See
[Choose a grouping](handle-precedence.md#choose-a-grouping).

#### Levels beside optional parts

A level now also applies where a rule has an optional or repeated part, such as
an optional `not` before `in`. Input can group differently there, and input whose
only reading goes against the level is refused. Compare the trees of such rules.

#### Keywords and longer words

With `#[adze::word]`, two more kinds of keyword no longer match the start of a
longer word: patterns for any letter case, such as `(?i)in`, and keywords in a
grammar whose word token is a field of a tuple variant or tuple struct. Input such as
`1 orb`, which was read as `1 or b`, is now an error.

#### Predicates in `glr_query`

Predicates such as `#eq?` in the experimental `adze::glr_query` now compare
source text. They used to compare node kinds. Call
`QueryCursor::matches_with_source` and pass the parsed text. `matches` has no
text, so a pattern with a predicate finds nothing there.

#### `\d`, `\w` and `\s` in token patterns

These classes now match ASCII only in every pattern, as in Tree-sitter.
Before, `\d+` was ASCII but `-?\d+` also accepted digits such as `٣`. Write
`\p{Nd}` or `\p{L}` for Unicode. `\s` now includes the vertical tab.

#### External tokens

Parsers generated by the pure-Rust backend now call external scanners. They
used to ignore them. An `#[adze::external]` token that a rule uses is no
longer also an extra, so it appears only where a rule allows it. See
[Write an external scanner](external-scanners.md).

#### Counting GLR trees

Code that reads `adze_glr_core::Forest` directly can see one root where it
saw several. Trees that cover the same text are now alternatives inside that
root. Use `document.ambiguities()` to inspect the choices. It lists at most
1,024 alternatives.

#### Incremental parse status

`full_reparse_fallback` on the low-level incremental parsers is now true only
when nothing was reused. It used to be true after almost every edit. If your
tool treats `false` as "the tree didn't change", compare the results instead.
See [what each parser reuses](incremental-parsing.md#performance).

#### Fields added to `BuildStats`

`adze_tool::BuildStats` has new `conflicts` and `shadowed_literals` fields.
Code that builds one by hand must supply them. The first holds the
[conflict list](handle-precedence.md#find-conflicts), the second the
[literals that can never match](../reference/diagnostics-and-recovery.md#literals-that-can-never-match).

#### Rules without a level

A rule without a level no longer takes one from another rule that uses the
same token. If your grammar relied on that, `adze stats` now lists the
conflict. Give both rules a level. See
[Choose a grouping](handle-precedence.md#choose-a-grouping).

#### Lists separated by a grammar type

A list such as `#[adze::delimited(Comma)]` no longer returns each separator as
an extra element. Remove code that filtered those elements out.

#### Optional lists

With the `glr` feature, an `Option<Vec<T>>` field used to be `None` even when
the input had elements. It now holds them. An absent list is `None`, and a
present one has at least one element. `NODE_TYPES.json`, the generated
accessors and document fields now describe such a field as several `T` nodes,
like a plain `Vec<T>`. Before, they named one helper node that ends in
`_vec_contents`. Update code that looked for that node.

In an ambiguous grammar, elements after the first in a list such as
`Vec<Option<Item>>` used to lose their contents without an error. They now
keep them.

The helper node stays, as for a plain `Vec`, when the elements are `Option`s or
the separator is a grammar type, such as `#[adze::delimited(Comma)]`.

#### Stopping a `TreeWalker`

`VisitorAction::Stop` now ends the walk. It used to skip only the current
node. Return `VisitorAction::SkipChildren` to keep the old behavior.

#### Results of `GrammarValidator`

These changes affect code that calls `adze_ir::GrammarValidator` itself:

- `ValidationWarning` has a new variant, `UnreachableRule`, and is now
  `#[non_exhaustive]`. Add a `_ =>` arm to a `match` on it. Unreachable rules
  used to arrive as `UnusedToken`, which now names only tokens.
- `CyclicRule` is reported only when rules can derive themselves without any
  other input, such as `a: b` with `b: a`. Every recursive grammar used to get
  this error.
- `InvalidRegex` is reported for a malformed regex, and for one that uses
  lookaround, backreferences or anchors or can match empty text. Only an empty
  pattern used to be reported.
- Extras and the word token no longer count as unused.

#### Comments in GLR trees

A parser that uses GLR now keeps visible extras, such as comments, as nodes
in the tree, also when an external scanner reads them. The root's range also
covers extras at the start and end of the input. Check code that counts
children or takes them by position. An imported supertype no longer appears in
a tree, so query its subtypes.

#### Number of query matches

A query now returns every way to fit a pattern on the children of a node. It
used to return one match for each node and pattern. `(row (p) @x (p) @y)`
gives a match for each pair, so check code that expects one match for each
row. A pattern with too many matches returns
`QuerySchemaError::TooManyMatches`. The variant is new, so add an arm for it
if you match every variant without a wildcard. See
[how many matches a pattern gives](../reference/query-compatibility.md#how-many-matches-a-pattern-gives).

#### Enum variants of equal length

Variants with the same number of parts and no token of their own now have
their own nodes in the document tree and `NODE_TYPES.json`. In an enum
`Call`, the variants `Table(Name, Table)` and `Text(Name, Text)` are
`Call_Table` and `Call_Text`. Update queries that expected their parts
directly under `Call`. Two variants that accept exactly the same input now
stop the build.

A variant also has its own node when another part of it can be the token of a
sibling: an optional token, or a struct that holds one token. In an enum
`Item`, `Before("a", Mark)` is `Item_Before` beside `After(Side, "b")` if
`Mark` is the token `b`. Such input used to be refused.

#### Fields with raw names

A field declared as `r#type` now has the label `type` in trees, queries,
`NODE_TYPES.json` and generated accessors. It was `r#type`, which Tree-sitter
queries cannot spell and which broke the generated C. Its accessor is `type_`
(was `r_type`).

#### Generators in `adze-tablegen`

`StaticLanguageGenerator` and `LanguageGenerator` now emit the module that
Adze's own build uses. `LanguageBuilder::generate_language` is deprecated and
returns no parse tables. If you call them yourself, follow the
[generator migration notes](../../tablegen/MIGRATING.md#regenerate-code-from-staticlanguagegenerator).

#### Syntax errors and expected names

In a grammar without conflicts, one mistake usually gives one error. A missing
required statement is one mistake, and so are several unusable tokens in a row.
Unfinished input such as `1 +` gives a `Recovered` document instead of a `Failed` one.
`expected` lists `+` instead of `"+"` and `end of input` instead of `end`.
Update code that counts errors, checks for `Failed` or matches those names.

An error now covers the whole unexpected token. It used to cover the first
character only. `ParseResult::root` in `adze::pure_parser` now often holds the
tree around the mistake. Use `errors.is_empty()` to test for success, not
`root.is_some()`.
See [one mistake, one error](../reference/diagnostics-and-recovery.md#one-mistake-one-error).

#### Hidden rules in `ts_compat` trees

`ts_compat` trees leave out hidden rules, as queries do: repetition helpers,
supertypes and names with a leading underscore. Their children take their
place. Remove code that skipped the helper nodes.

#### Mistakes in grammar definitions

Generation now stops at a misspelled `#[adze::...]` attribute, at an unknown
`repeat` or `delimited` setting, and at one of these on a field that is not a
`Vec`. They used to be ignored. Correct or remove the attribute at the
reported line, then compare the trees, because the parser never applied it.
See [Rust grammar source errors](../reference/diagnostics-and-recovery.md#rust-grammar-source-errors).

#### Depth of typed values

`parse` returns `ParseErrorReason::RecursionLimit` for a value that nests more
than 1,024 levels. A chain of binary operators nests once for each operator,
so a sum of more than about 1,000 terms reaches the limit. Use
`parse_document` for deeper input, or raise the limit with
[`with_depth_limit`](../reference/api.md#depth-of-typed-values) on a thread
with enough stack.

#### Rows in `NODE_TYPES.json`

`NODE_TYPES.json` now lists visible pattern tokens and external tokens, such
as `number` or `indent`. Literals that share a spelling have one row. Update
tools that count the rows or expect only rules in them.

When two grammar names give the same typed handle name, the lower symbol ID
now always keeps it and the others get another name. Check your imports if
the build reports a missing type.

#### Second roots and list settings

The build now stops at a second `#[adze::language]` in one grammar, and at a
`#[adze::delimited]` that it can't read or that has an unknown option. Keep
one root, and correct the setting at the reported line.

#### Shorter operators in ambiguous input

With `glr`, readings of the same text can now take operators of different
length. `>>` can close two lists of type arguments where another reading
expects a shift. Input that failed there can now parse, and can be ambiguous.
`adze_glr_core::lexical_commitment::GLOBAL_LEXICAL_COMMITMENT_POLICY` is
deprecated.

#### Limits on ambiguous input

Equal parser stacks are now shared, so ambiguous input that used to stop with
`GlrStackLimit` can parse. The `limit` in that error can now be larger than
1,024, because it can name the bound on shared links. Don't compare it with a
fixed number.

#### Ranges from `Highlighter`

`Highlighter::highlight` in `adze::query` now returns ranges that don't
overlap, in source order. Where captures nest, the inner one wins. Remove code
that resolved overlaps itself.

#### Field names of short operators

In a variant with a precedence and named fields, an operator of one or two
bytes now has its field name in the tree, as longer operators already had.
`child_by_field_name("op")` finds it, and `NODE_TYPES.json` lists the field.
Remove code that worked around an empty `op: String`.

### Behavior changes after 0.10.0

These changes are on the development branch and come with the release after
0.10.0. Without the `glr` feature, values and trees of a grammar written in Rust
stay the same. Errors for text with a mistake can differ in number, place and
wording, as described below.

#### Update `adze` and `adze-tool` in one step

The internal crates that both use have changed. With one of the two still at
0.10.0, the build can stop with type errors inside `adze` or `adze-tool`. Move
both to the same version, then regenerate the parser. Run
`cargo update -p adze -p adze-tool` to update both. If `cargo tree -d` lists
`adze` twice, another dependency still needs the old version. Update that
dependency too.

#### Syntax errors with `glr`

This applies to grammars with conflicts. Valid text gives the same values and
trees as in 0.10.0. For text with a mistake, the parser now continues behind the
mistake, as it already did for other grammars:

- `parse` can return several errors. The first one is at the same place as
  before. Remove code that expects exactly one.
- `outcome()` is often `Recovered` where it was `Failed`, and the tree holds the
  text around the mistake. If you treat `Recovered` as usable, check the
  diagnostics too.
- Empty text that the grammar does not accept is now `Failed`. It used to be
  `Recovered`, with a tree that held only missing tokens.
- An error at the end of the input lists every token that fits there, not only
  the one that the repair added.

#### Fewer errors in long, damaged text

This applies with and without `glr`. After many mistakes, unusable tokens in a
row give one error, at the first of them. Each used to be its own error.

#### Number and wording of syntax errors

This applies with and without `glr`. A missing bracket or a stray separator more
often gives one error. In a grammar written in Rust, the tree then also keeps
more of the text after it. An imported grammar gives Tree-sitter's tree, which
can keep more or less. A test that counts errors or pins the recovered tree may
need an update.

- A document diagnostic is displayed as `unexpected token "@", expected one of:
  number`. It used to be `@; expected one of: number`. Its `message` field and
  the JSON keep that older form.
- A displayed list of more than 12 expected tokens shows 8 and the number of the
  others. The `expected` field holds all of them.
- Common patterns are called `string`, `number`, `decimal number`, `identifier`
  or `newline`, in the `expected` field too.

#### Message for integers that are too large

The text of `ConversionFailed` now names the type and its limits, as in
``number too large for `u8` (0 to 255)``. It used to be the text of the standard
library. Match the reason, not the text.

#### Tree-sitter compatible API

This applies only if you use `adze::ts_compat`. The changes make code for the
Tree-sitter Rust binding compile and behave alike.

- **Positions.** `Point::row` and `Point::column` are `usize`. They used to be
  `u32`. Remove casts such as `offset as u32` where you build a `Point`, and add
  one where you need a `u32`. The conversion from and to a tuple uses `usize`
  too. The positions of `adze::document` are still `u32`, and
  `Point::from(position)` converts them.
- **Missing nodes.** `Node::is_error()` is false for a missing node, such as the
  brace that the parser adds in `{"a": 1`. **This still compiles.** To find every
  mistake, ask for `node.is_error() || node.is_missing()`, or `node.has_error()`
  for a node with everything below it. `AdzeNode::is_error()` in
  `adze::document` is still true for both.
- **Language.** `Parser::set_language` also takes a `&Language`, so you no longer
  need an `Arc`. An `Arc<Language>` still works. Its error type is
  `LanguageError`, and `?` still converts that into a `String`. `Parser::language()`
  returns an `Option<&Language>`. A clone of a `Language` is now cheap.
- **Trees.** `Tree::from_document` takes the same kinds of language. Where you
  wrote `language.into()` to get an `Arc`, pass `language`.
- **Text.** `Parser::parse` takes text or bytes, so a call with `text.into()`
  has to name the type. A byte that is not UTF-8 counts as one unknown character.
- **Debug output.** `{:?}` of a `Node` writes its kind and positions. Update
  snapshots that hold the old text.

#### Imported grammars

A parser that `build.rs` makes from a `grammar.js` or `grammar.json` now runs on
the new crate `adze-engine` and builds Tree-sitter's trees. So some trees differ
from 0.10.0. Compare the trees of a few real files.

**Fewer nodes that the grammar hides.** Named nodes, tokens such as `,` and
fields are where they were, unless Tree-sitter's tree has them elsewhere. But a
tree of `adze::document` no longer has these nodes:

- Helpers of repetitions, such as `_array_repeat1`. Their children are now
  children of the node around them.
- A hidden rule that is only a repetition, such as `_string_content` in JSON.
  The same happens to its children.
- White space. It had a node without a name in front of many tokens.
- Supertypes and other hidden rules around a single node. With `glr`, grammars
  with conflicts had these nodes and others did not. Now none has them, except
  where the rule and the node in it have different fields.

These are the children of the array in `[1, true]` with the JSON grammar:

```text
0.10.0                          now

[                               [
number                          number
_array_repeat1                  ,
  ,                             true
  (white space)                 ]
  true
]
```

In a grammar with conflicts, a field that holds a supertype now gives the node
itself. This is `value` in `let a = b`, if `expression` is a supertype:

```text
0.10.0 with glr                 now

expression (hidden)             identifier
  identifier
```

Code that asks for named nodes and fields usually still works. Change code that:

- looks for a hidden name such as `expression` in `kind_name()`. Run a query
  for the supertype instead: `(expression) @e` finds the same places as before.
- counts on `child_count()`, `child(index)`, `node_count()`, a `NodeId` or the
  length of the list in the JSON output. All of them are smaller. Look for a
  child by its kind or field instead.
- steps into helpers of repetitions. Go through the children directly.

Also look for these:

- Text with a mistake gives Tree-sitter's `ERROR` nodes and missing tokens, at
  other places than before. If a line cannot end inside a bracket that is never
  closed, this can take in all lines behind it.
- Without `glr`, a grammar with conflicts is read as Tree-sitter reads it. It
  used to refuse valid text, for example in many JavaScript files. The trees are
  now the same with and without the feature. Only with `glr` does
  `ambiguities()` list other readings.
- In text with a mistake, a summary from `ambiguities()` has no `selected`
  reading, because Adze looks for the readings with another repair.
- In a grammar with conflicts, the `message` of an error at the end of the text
  is `end of input; expected one of: ...`, as in other grammars. It used to be
  `unexpected end of input`.
- `document.language().symbols()` has more entries. The kinds that only
  Tree-sitter's tables have come last, with numbers of their own.
- In `adze::ts_compat`, white space is no child any more, so `child_count()` can
  be smaller. Named children are the same.
- A text of 4 GiB or more is refused. Tree-sitter cannot read one either.
- The root starts behind white space at the beginning of the text.
- Words that the grammar reserves are refused as names, such as `def False()`
  in Python.
- `NODE_TYPES.json` lists aliases, and supertypes as Tree-sitter's file does.
  Update tools that read its rows.
- `is_extra()` is true for a comment that consists of several tokens.

The [changelog](../../CHANGELOG.md) has the whole list.

### Upgrading from 0.8.0

Before 0.10.0, the newest packages on crates.io were version 0.8.0. The other
notes in this guide compare 0.10.0 with the 0.9.0 source, which was not published
there. From 0.8.0, these changes apply too:

- `adze::errors::ParseError` has a new public field, `expected`. Add it where
  you build the struct yourself, or `..` where you destructure it.
- `ParseErrorReason` is `#[non_exhaustive]`. Add a `_ =>` arm to a `match`.
- The modules `unified_parser` and `pure_external_scanner` are gone. Call the
  generated `parse` or `parse_document`, and see
  [Write an external scanner](external-scanners.md).
- The `legacy-parsers` feature is gone, with the modules `glr`, `incremental`,
  `incremental_v2` and `incremental_v3`. Remove it from your manifest.

This list comes from comparing the public modules and error types of the
`adze` package. It is not complete, so let the compiler find the rest.

### `Spanned` comparisons

`adze::Spanned<T>` implements `PartialEq`, `Eq` and `Hash` in 0.10.0 when
`T` does. Equality and hashing include the span, so a type with a `Spanned`
field can derive all three. Method calls named `eq`, `ne` and `hash` that
used to reach the value through `Deref` now reach `Spanned` itself.

- `spanned.eq(&value)` and `spanned.ne(&value)` fail with E0308, expected
  `&Spanned<T>`. Compare the value field instead.
- `a.eq(&b)` and `a.ne(&b)` between two spanned values **still compile but
  now include the span**. Equal values at different positions used to give
  `(true, false)` and now give `(false, true)`. No compiler error points at
  these calls, so search for `.eq(` and `.ne(` on spanned values. Compare
  the value fields to keep the earlier result.
- `spanned.hash(&mut hasher)` hashes the value and then the span. This also
  still compiles. Hash the value field to keep the earlier result.

```rust
use adze::Spanned;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

let spanned = Spanned { value: 42_u32, span: (0, 2) };
let later = Spanned { value: 42_u32, span: (3, 5) };

// Before: spanned.eq(&42_u32), spanned.ne(&7_u32)
assert!(spanned.value.eq(&42_u32));
assert!(spanned.value.ne(&7_u32));

// Before: spanned.eq(&later) was true and spanned.ne(&later) was false.
// Both calls now compare the span too.
assert!(!spanned.eq(&later));
assert!(spanned.ne(&later));
assert!(spanned.value.eq(&later.value));
assert!(!spanned.value.ne(&later.value));

// Before: spanned.hash(&mut hasher)
let mut hasher = DefaultHasher::new();
spanned.value.hash(&mut hasher);

let mut bare = DefaultHasher::new();
42_u32.hash(&mut bare);
assert_eq!(hasher.finish(), bare.finish());
```

`spanned == other_spanned` is new and needs no change. `*spanned == value`
and `spanned.value == value` behave as before.

### Internal modules left out of the documentation

Before 0.10.0 the generated documentation listed parser engines, tree
storage and build steps next to the API meant for applications. 0.10.0
leaves these out of the documentation. **Existing imports still compile and
no source change is required.** They carry no stability guarantee, so move
off them when you can.

| Hidden in 0.10.0 | Use instead |
| --- | --- |
| `adze::{glr_parser, glr_lexer, lexer, lex, simd_lexer}`, `adze::{glr_tree_bridge, tree_bridge, glr_forest, glr_validation}` and the `glr_streaming_*` modules | The generated `parse` or `parse_document` |
| `adze::glr_query` | `adze::query` with a document |
| `adze::{error_recovery, error_reporting}`, which only work with `GLRParser` | `adze::errors` and the document diagnostics |
| `adze::{subtree, tree_node_data, field_tree, arena_allocator, pool, stack_pool}` | The nodes of `adze::document` |
| `adze::parser_selection` and its root names, such as `ParserBackend` and `current_backend_for` | Nothing. They report Cargo features. A generated parser picks its engine from its table |
| `adze::concurrency_caps` | Your own thread pool settings |
| `adze::{__private, generated_schema, generated_identity}` | Nothing. Generated code calls them |
| `adze_glr_core::lib_v2` | `adze_glr_core::Driver` |
| `adze_tablegen::{helpers, field_projection, field_schema, lexer_gen}` | `adze_tool::build_parsers` |
| `adze_tool::{cli, scanner_build}` | `adze_tool::build_parsers` or the `adze` command |

Two types that public signatures name have new paths. Import the payload of
`ParseErrorReason::InvalidLanguageIdentity` as
`adze::errors::NativeIdentityError`, and the items returned by
`AdzeDocument::ambiguities` as `adze::document::AmbiguitySummary`.

### Runtime optimization helpers

In 0.10.0, `adze::optimizations` is deprecated and hidden from the
documentation. No Adze parser uses it, and `optimize_for_workload` only sets
a timeout. Existing imports such as `adze::optimizations::PerfStats` compile
with a deprecation warning. The module will be removed in a later
pre-1.0 release. For application metrics, time the generated `parse` or
`parse_document` call and record the input length in your own application.
If your build denies warnings and you can't move yet, put
`#[allow(deprecated)]` on the code that uses it.

### Unfinished parser in adze-tablegen

In 0.10.0, `adze_tablegen::parser` is deprecated and hidden from the
documentation. Its `Parser` was never finished and can't parse real grammars.
No Adze parser uses it. Call the generated `parse` or `parse_document`
instead. Existing imports compile with a deprecation warning. The module will
be removed in a later pre-1.0 release.

## 3. Reproduce the checked example

The preserved
[0.9.0 consumer](https://github.com/EffortlessMetrics/adze-swarm/tree/174f9dfb646cafb8a3df901e0629089c12cc32a5/samples/downstream-demo)
and [manual extractor](https://github.com/EffortlessMetrics/adze-swarm/blob/174f9dfb646cafb8a3df901e0629089c12cc32a5/runtime/tests/extract_open_contract.rs)
needed **no source edits** with
[0.10.0 source `a14a0ec4`](https://github.com/EffortlessMetrics/adze-swarm/commit/a14a0ec4fbbd61a11254415579198c33326b83b6).
The same consumer passed on
[Linux x86_64 GNU](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/49643296953/job/152896171671)
and [Windows x86_64 MSVC](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/49643296953/job/152896171652)
with Rust 1.95.0. Both versions refer to source checkouts. The rollback
pin for this example is `174f9dfb646cafb8a3df901e0629089c12cc32a5`.
That result belongs to `a14a0ec4`. To check a later revision, repeat the
comparison below or follow [the workspace-member steps](#when-the-application-is-a-workspace-member)
by hand with the two checkouts.

The historical grammar unwraps its numeric conversion, so this example
says nothing about overflow. The application also ignores its arguments
and always parses `1 + 2 * 3`.

### Compare a branch on both native hosts

With Actions write access, open [Product Proof](https://github.com/EffortlessMetrics/adze-swarm/actions/workflows/product-proof.yml),
choose **Run workflow**, select the reviewed branch and choose
`stable-with-upgrade`. This runs the stable product checks and the same
source comparison on Linux and Windows. The default `stable` and the
`all` option skip this extra comparison.

Check the run's full commit SHA against your intended revision. A branch
can move between selection and dispatch. Confirm that both native jobs
and their **Replay preserved consumer** steps succeeded in the same
attempt. A failed test can still upload logs. If you need to retry, choose
**Re-run all jobs** so neither host reuses an earlier result.

Download the `consumer-upgrade-Linux-…` and `consumer-upgrade-Windows-…`
artifacts with the same run ID and attempt number. Keep the two directories
separate so you can compare each host's results.

### Compare a local checkout

Run the [upgrade test](../../xtask/tests/consumer_upgrade.rs) from the root
of a clean Adze checkout. It tests **committed HEAD**, so commit any changes
you want to evaluate first. A shallow clone may need
`git fetch --no-tags --depth=1 origin 174f9dfb646cafb8a3df901e0629089c12cc32a5`
to fetch the baseline. Cargo may download dependencies for both lockfiles.

Run this command in Bash or PowerShell. Keep `--ignored` and `--exact` so
Cargo actually runs the one opt-in comparison.

```sh
cargo test --locked -p xtask --test consumer_upgrade -- --ignored --exact preserved_consumer_upgrade --nocapture
```

The test checks that each temporary checkout has private Cargo output
directories. If it reports a shared directory, set `CARGO_TARGET_DIR` and
`CARGO_BUILD_BUILD_DIR` to the relative value `target` in a fresh shell
and repeat the command above. In Bash, run
`export CARGO_TARGET_DIR=target CARGO_BUILD_BUILD_DIR=target`. In PowerShell,
set both variables before running the test.

```powershell
$env:CARGO_TARGET_DIR = 'target'
$env:CARGO_BUILD_BUILD_DIR = 'target'
```

To check a specific revision in CI, set `ADZE_UPGRADE_HEAD` to the full
expected Git commit ID before running the command. A different checkout
stops the test before either copy builds. Set `ADZE_UPGRADE_OUT` to an
absolute directory to collect the logs outside the checkout. Each run
creates a separate `attempt-*` directory under it. The default parent is
`target/consumer-upgrade/`.

### Read the result

The test builds two private copies with the same consumer files and relative
paths. Each uses its own Adze sources, workspace manifest and lockfile, without
the checkout's local Cargo patch or warning suppression.

The unchanged consumer manifest inherits its `serde_json` dev-dependency from
the workspace. In the pinned example, `174f9dfb` declared `1.0` and locked
`1.0.149`. At `a14a0ec4`, the workspace declared `1.0.157` and locked
`1.0.157`. Both enabled `preserve_order`.

The pure-Rust application prints the following on both runs.

```text
input: 1 + 2 * 3
typed AST: Add(Number(1), (), Mul(Number(2), (), Number(3)))
```

Each copy must pass the same 25 library tests and three
[open-trait](../adr/ADZE-ADR-0008-extract-is-an-open-trait.md) tests. The
library tests also enable the consumer's original `ts-compat` dev-dependency.
They check, among other things, that `1 + @` reports `number` at bytes `4..5`.
Finally, the test deliberately changes an `Extract` default in the temporary
candidate. Look for `Observed the expected incompatible Extract default (2 passed, 1 failed).`
and an **outer result of 1 passed, 0 failed**. A skipped comparison, a
dependency error or another test failing does not count as a successful run.

In the directory printed after `Source upgrade on`, compare
`prior/source.txt` with `candidate/source.txt`. The `source` entries identify
the two commits. The `consumer` entries must match. Compare both `app.txt`
files and inspect `library/` and `manual/` for the executed test names and
counts. The expected failure is in `incompatible.log`. The temporary copies
include the historical consumer, so their proof receipts report a modified
tree. Each `fixture` entry records the prepared tree ID.

This checks one source upgrade. The historical grammar still unwraps its numeric
conversion and does not cover overflow. For user input, use the
[fallible conversion recipe](../reference/parser-cookbook.md#fallible-numeric-conversion).
Other profiles, registry installation and general compatibility need separate
[verification](../status/SUPPORT_TIERS.md).
