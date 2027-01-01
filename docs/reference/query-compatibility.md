# Query Compatibility

Adze query compatibility is a documented subset of Tree-sitter query behavior.
It is useful for editor and tooling experiments, but it is not a full parity
claim yet.

The core rule is the same as the rest of Adze's compatibility story:

```text
AdzeDocument is the native parse truth.
Tree-sitter compatibility exposes the selected tree.
Queries match the selected tree and language metadata.
```

GLR ambiguity summaries stay native to `AdzeDocument`; query matching does not
iterate every GLR forest alternative by default.

## Start with a generated parser

Enable `pure-rust` and `query` on `adze`. Use
`compile_query_for_document(pattern, &document)` on the result of
`grammar::parse_document`, then call `query.matches_document(&document)`.
This path validates named kinds, fields, child kinds and quantifiers
against the document's schema. The matcher reads the document's own text
and checks the schema again on every run. The [CSV example](parser-cookbook.md#query-captures)
shows how to turn captured node IDs into byte ranges.

## Current Status

| Feature | Status | Notes |
| --- | --- | --- |
| Named node patterns | Supported subset | Unknown node kinds should fail during compilation. |
| Captures | Supported subset | Captures are returned by capture index. |
| Child sequences | Supported subset | Ordered child patterns are matched. |
| Match enumeration | Supported subset | Every way to fit the pattern gives a match, as in Tree-sitter. See [how many matches](#how-many-matches-a-pattern-gives). |
| Grouped patterns | Supported subset | `((kind) @name (#eq? @name "x"))` holds a pattern and its predicates, `((comment)* @doc . (function))` holds siblings. See [groups](#groups). |
| Wildcards | Supported subset | `(_)` matches any named node and `_` any node. See [wildcards and alternatives](#wildcards-and-alternatives). |
| `ERROR` and `MISSING` patterns | `ERROR` only | In checked compilation, `(ERROR)` matches an error node, but not a missing one. `(MISSING)` is looked up as an ordinary node kind and rejected if the schema has none. |
| Supertypes | Supported subset | `(expression)` matches each node that stands for the supertype in its place, and `(expression/identifier)` those of one kind. |
| Quantifiers | Supported subset | `?`, `*`, and `+` have targeted backtracking canaries. |
| Anonymous token patterns | Source-aware only | `"text"` matches an anonymous token, also at the start of a pattern and with a capture or quantifier. Missing source or terminal metadata yields no match. |
| Field constraints | Supported subset | Covered by matcher canaries for matching and missing/wrong-field rejection. `!name` asks for a node without the field. |
| Anchors | Supported subset | Covered for first-child, last-child, and adjacent sibling constraints. |
| Alternatives | Supported subset | `[ ... ]` matches what any of its branches matches. |
| Predicates | Source-aware subset | Text predicates need source text. A predicate can stand anywhere in its pattern after the captures it names. |
| Directives | Parsed/advisory | `#set!` and other names are kept for the caller, with the number of their pattern. `HighlightLanguage` applies those for highlighting. |
| Highlighting | Advisory | `HighlightLanguage` colors a document with its `highlights.scm`, `injections.scm` and `locals.scm`. See [highlight a document](#highlight-a-document). |
| Byte-range filtering | Supported subset | Cursor filtering is covered by canaries. |
| Root-only matching | Supported subset | Cursor root-only matching is covered by canaries. |
| Execution-time schema binding | Supported subset | `compile_query` records the compiled schema; `matches_document_checked` refuses a mismatch instead of returning empty. |

## Supported Subset

### Named node captures

```scheme
(expression) @expr
```

Both `compile_query_for_document` and `compile_query_validated` reject
unknown node kinds. A node can have several captures, as in `(identifier) @a @b`.
To collect both operands under one name, put `@side` on each child, as in
`(Expr_Add (Expr) @side (Expr) @side)`. Each match retains both occurrences.

On `1+2`, the single-child pattern `(Expr_Add (Expr) @side)` gives two
matches, one for `1` and one for `2`. A following `(#eq? @side "2")` keeps
the second. Use `(Expr_Add right: (Expr) @side)` to select the right operand
whatever its text is. The two operands are separate fields, so checked
compilation rejects `(Expr_Add (Expr)+ @side)`.

### Helper rules are looked through

A generated parser nests helper rules for repetitions, and a rule can be hidden
by a leading underscore or by being a supertype. As in Tree-sitter, a pattern
does not see such a rule. Its children count as children of the nearest shown
ancestor. Those without a field of their own take over its field, except
comments and other extras. So `(array (number) @n)` on `[1, 2, 3]` gives
three matches, although the document nests the last two. A captured node keeps
its own place in the document.

A pattern or token function written inside a larger rule has no name, and
Tree-sitter leaves its text out of the tree. The document keeps such a token,
but a query does not see it. `_` and quoted text don't match it, and it doesn't
come between two siblings. In a grammar written in Rust, such a token is still
seen if it has a field. In an imported grammar it is not, as in Tree-sitter.

### Supertypes

A name can be an expression in one place and a type in another. As in
Tree-sitter, `(expression) @e` and `(expression/identifier) @e` select it only
where the grammar reads it as an expression. The fields inside a supertype belong
to the node around it, so `(chunk local_declaration: (_) @d)` works for Lua. In a grammar without conflicts the
document does not keep the supertype, and Adze reads it from the rules of the
parent. Where those rules don't decide, every node of a kind that the supertype
lists matches.

### Groups

```scheme
((comment)* @doc . (function name: (_) @name) @def)
```

A group in checked compilation holds one pattern or several siblings, with their
anchors and predicates. At the start of a pattern it matches children of any
node, and a quantifier on such a pattern, as in `(comment)+ @doc`, matches a run
of siblings. A pattern can also start with a field, as in `name: (_) @n`, for
every node with that field. An anchor cannot open or close it there. A capture behind a group of
siblings belongs to the first of them, as in Tree-sitter. A quantifier needs a
single pattern in the group. An anchor at the end of a group below a node has no
effect, as in Tree-sitter: put it behind the group. So `(list ((_) @x .))` finds
every child, and `(list ("," (_) @x)*)` is rejected.

### Wildcards and alternatives

```scheme
(pair key: (_) @key)
[(true) (false) (null)] @constant.builtin
["(" ")" "," (operator)] @punctuation
```

`(_)` matches any named node. `_` also matches anonymous tokens, but not skipped
white space. As a child pattern, neither matches a comment or another extra, so
`(array (_) @c)` skips a comment in the array. Tree-sitter returns it. Name the
comment to select it, as in `(comment) @c` or `(array (comment) @c)`. This also
holds for a comment that is a rule with parts, such as those of Rust. Beside a
pattern that names it, a comment counts like any other child, also for
wildcards, anchors and runs. Neither matches an error node. Without source text and metadata,
`query::matcher::QueryMatcher` can't tell the two apart, so there `(_)` matches
nothing.

Each branch of `[ ... ]` is a node, a quoted token, a wildcard, another list or
a `field: pattern`. A branch can have its own captures. A capture or quantifier
after the closing bracket applies to whichever branch matches. Sequences,
anchors and quantifiers inside a branch are rejected. Checked compilation
accepts a list when at least one branch can occur in its place. The children of
each accepted branch are checked as usual, so one impossible pattern inside a
branch rejects the query, as in Tree-sitter.

The highlight, tag, local and other query files that more than 70 published
grammars ship were compared with Tree-sitter, on up to 40 real files for each
language. Of 256 files, 254 load. A quantifier on one branch of a list (Swift
folds) and one on a group of siblings (MATLAB locals) are refused. Of about 4,600
patterns, 8 select other nodes. They have an anchor beside a comment (Ada,
Haskell), an anchor at the end of a list with several names (Protocol Buffers),
or a field that holds a hidden list (Scala).

A few rare patterns give other matches than Tree-sitter 0.25:

| Pattern | Adze | Tree-sitter |
| --- | --- | --- |
| `[(p) @x (q)]` where both occur | only the match with a capture | also an empty match |
| `[[(p) (q)] "a"] @x`, a list in a list | captures every branch | captures only some branches |
| `[(p) @x (p) @y]+`, two branches for one node in a repetition | takes the first branch | lists every combination |
| `(p f: (_) @x)` where a repeated supertype holds the field, as `(chunk local_declaration: (_) @x)` for Lua | every node with the field | only the first one |
| `[(p) (q)] (p)+ @x`, a repetition after a list without captures | the first run after the first node that fits the list | also the first run after each other branch |
| `(target name: (_) @n)` where `target` is an alias for a hidden rule | captures the field | can refuse the query as impossible |
| `(assignment left: (target) @t)` where the field holds a hidden list | every target | only the first |

### Renamed nodes

A grammar can show a node under another name with `alias`. A pattern sees that
name, as in Tree-sitter: `(type_identifier)` finds an `identifier` that the
grammar shows as `type_identifier`, and `(identifier)` does not. A token shown
under an alias no longer matches its own quoted text. Checked compilation does
not check which children a renamed node can have, only that the field names exist.

### How many matches a pattern gives

Each set of children that fits a pattern gives a separate match. Predicates
then test each match on its own.

- `(row (p) @x)` gives one match for each `p` child.
- `(row (p) @x (p) @y)` gives one match for each pair in source order, so
  1,000 children give 499,500 matches.
- One run lists at most 4,194,304 captured nodes beyond the first match of each
  pattern and node. That is every pair of about 2,000 children. Past the limit,
  the checked calls return `QuerySchemaError::TooManyMatches`. The unchecked
  calls and the `ParseNode` matchers cannot return an error. They log a warning
  and leave out matches of the pattern that passed the limit, from the node
  where it did so on. The other patterns keep theirs, but share what is left of
  the limit. On long rows, write an anchor
  (`(p) @x . (p) @y`), use fields, or capture one child and compare in your own
  code. A predicate does not help, because it runs on the listed matches.
- The same error ends a search that drops far too many shorter forms of its
  matches, more than 16,777,216 captured nodes on one run beyond a small
  allowance for each child. `(row (p)+ @x (p) @x)` reaches it between 5,000
  and 6,000 children, although it has one match. Write `(p)+ @x` instead.
  `(row (p)* . (p)* @x)` does the same.
- A search also ends with this error after 67,108,864 visits to child nodes,
  beyond eight for each child and pattern child. Common patterns stay far below
  that on rows of 100,000 children. `(row (p) @x . (p)* .)` reaches it between
  10,000 and 20,000, because each `@x` starts a run of its own up to the end.
- The first match of each pattern and node is always listed. Memory for the
  result therefore grows with the number of nodes times the number of patterns:
  about 250 bytes for each match with one capture.
- `ParseNode` matchers return each captured node as a copy with everything below
  it. `(row (p) @x) @y` on a row of 6,000 children copies the row 6,000 times
  and needs gigabytes. The document calls return node IDs instead.
- A child without a capture adds no match of its own. It can only move the
  start of a later run: `(row (q)? (p)+ @x)` on `p q p` gives one match for
  each `p`, because the second run is the first one after `q`.
  A required child without a capture keeps its first place, as in Tree-sitter:
  `(row (q) (p)+ @x)` on `q p q p` gives only the first `p`. Capture `q` to
  get both.
- An optional or repeated child can be left out. A match whose captures all
  appear in another match of the same node is dropped, so the longest one
  remains. Tree-sitter does the same, but can keep a shorter match that it
  finds after a longer one. For `(row (q (p)? @inner)) @row`, a second `q`
  without a `p` gives it an extra match with only `@row`.
- When a repeated child has captures below it that fit in several ways, each
  repetition keeps the first way.

### Child sequences and quantifiers

```scheme
(call_expression
  (identifier) @callee
  (argument)* @arg)
```

The covered quantifiers are:

- no suffix: exactly one;
- `?`: zero or one;
- `*`: zero or more;
- `+`: one or more.

Checked compilation allows a single quantifier on a child or field when the
schema admits it. Two suffixes such as `+*` raise a syntax error at the
offending byte. Quantified
children can backtrack to leave input for later siblings. Checked
compilation requires a repeated child or field for `+` and `*`, and accepts `?`
on a child that is always there.
The matcher uses the earliest nonempty run that satisfies the remaining
pattern. It does not go on to later runs, and neither does Tree-sitter. The
run gives back its last children when the next pattern can take them, and
each such choice is a match. For `*`, it tries an empty run at the original position only after
the nonempty choices fail. Extras do not interrupt a run, unless a pattern
beside it names them. An intervening
non-extra child that does not match ends the run, even if it is punctuation.
For example, on a two-entry JSON-like object, `(Object entries: (Entry @e)*)`
captures the first entry after the opening brace. The comma ends the run.
To select both entries, write
`(Object . entries: (Entry @e) . entries: (Entry @e) .)`.

### Cursor filtering

`QueryCursor` supports:

- byte-range filtering;
- clearing a byte range;
- root-only matching.

Byte ranges are half-open. A match must share at least one byte with the
requested range. For a match with captures, both the candidate node and at
least one capture must overlap. The result keeps all captures in the match.
For example, in `12-34`, selecting `2..3` covers only the minus sign. Neither
number overlaps that range. Empty or reversed ranges select nothing. Pass
`None` or call `clear_byte_range()` to remove the restriction.

The checked document entry applies these rules within the selected root.
With `root_only` enabled it tests just that node and can still match a pattern
against the node's children.

Use cursor filtering for structural matches that do not need source text. If a
pattern relies on text-sensitive predicates or anonymous token literals, use the
source-aware matcher instead.

## Source-Aware Behavior

Text-sensitive features require source text:

```scheme
((identifier) @name
  (#eq? @name "main"))
```

Adze also accepts the predicate after the pattern without the outer group.
Tree-sitter reads that form as two patterns and leaves the first unfiltered,
so use the group in queries that both run.

Covered source-aware predicates:

| Predicate | Behavior |
| --- | --- |
| `#eq?` | capture text equals literal or another capture's text |
| `#not-eq?` | capture text differs from the literal or from another capture's text; missing captures fail closed |
| `#match?` | regex matches anywhere in the captured text; write `^` and `$` to compare all of it |
| `#not-match?` | regex matches nowhere in the captured text; missing captures fail closed |
| `#any-of?` | capture text equals one listed literal |
| `#not-any-of?` | capture text equals none of the listed literals; missing captures fail closed |

A literal can stand without quotes, as in `(#eq? @name main)`.

Adze does not evaluate any other predicate. Checked compilation keeps each name
that ends in `?` or `!`, such as `#lua-match?`, in the predicates of the pattern,
and the match is listed. Tree-sitter's own library does the same. A program that
runs editor queries has to apply them itself. `#any-eq?`, `#any-not-eq?`,
`#any-match?` and `#any-not-match?`, which that library does evaluate, are
rejected.

A capture can hold several nodes. Each predicate, negated or not, must then hold
for every one of them, as in Tree-sitter. With two captures, `#eq?` needs the same
text everywhere, and `#not-eq?` needs every node of one to differ from every node
of the other. Tree-sitter compares the first node with the first, the second with
the second, and so on.

When source text is unavailable, text predicates and literal token patterns must
fail closed. Missing captures, invalid regexes, and invalid source ranges also
fail closed.

For existing callers that have a `ParseNode`, IR grammar and symbol metadata,
the source-aware adapter takes all three inputs.

```rust
let query = adze::query::compile_query(
    "(root (identifier @name))\n(#match? @name \"^[a-z]+$\")",
    &grammar,
)?;
let matches =
    adze::query::matcher_v2::QueryMatcher::new(&query, source, &metadata)
        .matches(&tree);
```

## Execution-Time Schema Binding

A compiled query can outlive the grammar revision used to compile it.
Checking the schema before execution keeps raw symbol IDs from silently
referring to a different kind on a later parse.

Each compiler records the schema it used on the returned
`Query` (`Query::schema_identity`: the language name plus a digest of the
canonical, name-keyed field/child/subtype facts) and the kind name of every
symbol its patterns reference (`Query::kind_names`). The document-backed checked
entry verifies that binding before matching:

```rust
let query = adze::query::compile_query("(source_file (expression @side))", &grammar)?;
let matches = adze::query::matcher_v2::QueryMatcher::new(&query, source, &[])
    .matches_document_checked(&document)?;
```

| Call | On a schema mismatch |
| --- | --- |
| `Query::matches_document`, `QueryMatcher::matches_document_checked`, `QueryMatcher::matches_document_with_options_checked` | `Err(QuerySchemaError)`: structured refusal |
| `verify_document_schema` | the same refusal, without matching |
| `QueryMatcher::matches_document`, `QueryMatcher::matches_document_with_options` | Unchecked. IDs alone can miss matches or select unrelated nodes. |

A verified query that genuinely does not match still returns `Ok(vec![])`, so a
caller can tell a refusal from "nothing matched".

`QuerySchemaError` variants:

| Variant | Meaning |
| --- | --- |
| `UnboundQuery` | the query carries no identity (parsed outside `compile_query`, or hand-built) |
| `SchemaUnavailable` | the document's language transports no canonical facts to verify against |
| `LanguageMismatch` | the query and the document name different languages |
| `SchemaMismatch` | same language name, different canonical field/child/subtype facts |
| `UnknownKind` | a pattern symbol the document's language does not declare |
| `KindMismatch` | the symbol id denotes another kind in the document |
| `TooManyMatches` | the schema fits, but the pattern matches in [too many ways](#how-many-matches-a-pattern-gives) to list |

Verification runs from the most specific check to the broadest: the language
name, then each pattern's id-to-kind binding, then the canonical-facts digest.
The digest is name-keyed, so the per-pattern binding is what catches a
renumbered schema that keeps every name.

The identity does **not** cover per-kind flags (named/visible/extra/terminal),
token patterns, precedence, or parser tables. Each checked call recomputes
the document's canonical projection. Use the checked API whenever you
switch documents.

## Field Constraints And Anchors

Field constraints and anchors are part of the covered subset:

```scheme
(binary_expression
  left: (expression) @lhs
  right: (expression) @rhs)
```

```scheme
(argument_list
  . (identifier) @first)
```

The dot constrains the first, last or consecutive **named** children.
It ignores extras and anonymous punctuation, so the opening brace in a
JSON-like object does not prevent a leading anchor from finding its first
entry. A pattern may still match the brace explicitly as a quoted token.
On the recursive compatibility path, a metadata row belongs to its symbol
ID even if the automaton emitted the rows in declaration order. A named
alias counts as a named sibling. If an alias has no metadata row, both
matchers use the grammar symbol's named and extra flags. When neither
row is available, anchors keep strict adjacency.

Adze applies an anchor in three places where Tree-sitter 0.25 gives another
answer. The [ambiguity comparison](tree-sitter-compatibility.md#ambiguous-input)
runs one input for each.

| Pattern | Adze | Tree-sitter |
| --- | --- | --- |
| `(row . (q)? (p) @y)` without a leading `q` | `p` must be the first named child | the anchor goes away with `q`, so any `p` matches |
| `(row (p) . (q) @y)`, first `p` uncaptured | tries every `p` | tries only the first `p` |
| `(row (p)+ . (q) @y)` | tries a later run when the first one fails | tries only the first run |

After `_`, an anchor allows no sibling in between, not even punctuation.

A parenthesized kind pattern uses the kind that the tree shows, so an
[alias](#renamed-nodes) counts and the name under it does not. A quoted token
matches an anonymous terminal by its name or source text, or an anonymous alias
by its name. A named token that is spelled the same does not match.

The independent JSON matrix compares punctuation, anchors and quantified
captures with Tree-sitter. The [generated sum comparison](tree-sitter-compatibility.md)
checks two aliases that reuse real rule names. Both engines capture the
aliased child directly. Both can capture the named operands of the outer
sum, but choose different groupings for `x+y+x`.

### Fields behind generated helper nodes

For a complete document, a checked field pattern can select the same
occurrences as a typed CST accessor even when a generated helper holds
the elements. For example, the optimized list fixture parses `[abc!?]`.
The following pattern captures the three existing `letter` nodes in order
and the existing `note` at bytes `4..6`.

```scheme
(source_file items: (letter @item)+ note: (note @suffix)?)
```

Only fields named in this parent pattern use their verified occurrences.
For example, when two fields are hoisted from one hidden helper, a
pattern that requests both sees their targets in inner slot order. A
pattern that requests one still sees the helper's other parts as siblings. A
verified absent occurrence contributes no child.
The physical parent of each capture stays unchanged. Unchecked matching
and patterns that name no fields on that parent only
[look through hidden rules](#helper-rules-are-looked-through). A query for `(letter @item)` still visits each letter once.

In a parser built by this version, a node keeps the field labels that its
parser wrote when no single form of its rule explains the children, and also
in text with an error. Queries then use these labels, as Tree-sitter does. The
rules below remain for a field behind a helper that the tree shows and for
documents from older descriptors or a complete IR.

On a complete document a failed projection cannot authorize a field
match, even with `?` or `*`. A recovered document still exposes its
direct physical fields. A repeated, optional or hidden-helper transition
stays unavailable during recovery, including when only an unselected
alternative declares that transition. A direct target with the same
field name is still visible at the selected rule's tagged slot. Neither case
searches descendants to guess a missing binding. Facts-only owners keep
their physical field behavior.

For older generated descriptors, the declared slot order determines the
order of captures and typed targets. Revision 1 positions can supply a
field even without a numeric tag. A tag on an unrelated sibling cannot
override those positions. Before revision 4, two names cannot own the
same slot. Newer programs can share a hidden wrapper when they identify
distinct inner edges.

Field validation and schema comparison use the canonical facts for the
owner. A complete IR document can use the selected rule's positions when
its LR analysis table retains the same grammar and has neither a field name
table nor a field map. A partial table cannot use that fallback. The
physical tree stays untagged, and a field omitted by the selected alternative
stays absent. The table remains a separate part of the schema
comparison. Inspect the [generated field contract](generated-field-schema-transport.md)
for the supported production shapes.

## Highlight a document

`adze::query::HighlightLanguage` combines a parser with the three query files of
a published grammar. It can color JavaScript in HTML, or the code blocks of a
Markdown file:

```rust,ignore
let javascript = HighlightLanguage::new(
    "javascript",
    javascript::parse_document,
    include_str!("../javascript/highlights.scm"),
    include_str!("../javascript/injections.scm"),
    include_str!("../javascript/locals.scm"),
)?;
let html = HighlightLanguage::new(
    "html",
    html::parse_document,
    include_str!("../html/highlights.scm"),
    include_str!("../html/injections.scm"),
    "",
)?;

let document = html::parse_document(source)?;
let events = html.highlight(&document, |name| match name {
    "javascript" | "js" => Some(&javascript),
    _ => None,
})?;
```

The events are parts of the text in order, and the start and end of each
highlight. Their names are the captures of `highlights.scm`. With
`recognize(&["function", "string"])` you get the names of your theme instead:
`@string.special` then counts as `string`. The API documentation of
`HighlightLanguage` has a complete example that writes HTML.

The query files mean the same as in the `tree-sitter-highlight` crate:

| In the query | Meaning |
| --- | --- |
| several patterns for one node | The last one wins. |
| `@injection.content` | The text of this node is in another language. The text of its children is left out, unless the pattern has `(#set! injection.include-children)`. |
| `@injection.language` or `(#set! injection.language "css")` | The name of that language. `injection.self` stands for the same language and `injection.parent` for the one around it. |
| `(#set! injection.combined)` | All matches of the pattern are read as one text. |
| `@local.scope`, `@local.definition`, `@local.reference` | A reference gets the highlight of its definition. |
| `(#is-not? local)` | Skips the pattern for a name that has a definition. |

Text in a language that your function does not return, or that its parser
refuses, keeps the highlights around it. An inner `injection.parent` names the
language directly around it, where the crate always names the outermost one.
Two highlights that start at the same place can be nested the other way around if
a pattern names a token that the grammar makes optional.

Both were run on up to 100 real files in each of 15 languages, with 19 grammars
for the languages inside them. Every file without a syntax error got the same
highlights, also in the code inside it. In a file with syntax errors the two
parsers can recover differently, and then the highlights near the error differ.
Adze needs several times as long as the crate. Most of that time goes into
parsing the text in other languages, such as the code in Rust documentation.

## Runnable Cookbook Example

Start with [the generated CSV example](parser-cookbook.md#query-captures).
The separate `query_highlighting` example demonstrates the current useful subset in one
small hand-built parse tree:

- capture-based highlight ranges;
- field constraints;
- first/adjacent/last anchor behavior;
- source-aware `#match?` predicates and anonymous token literals;
- source-free fail-closed behavior for text-sensitive patterns;
- byte-range filtering;
- root-only matching.

```bash
cargo run -p adze --features query --example query_highlighting
cargo test -p adze --features query --example query_highlighting -- --nocapture
```

## Advisory Or Future

These features are not product claims yet:

- full Tree-sitter query parity;
- `MISSING` node patterns;
- a quantifier on a group of siblings, such as `("," (_) @x)*`;
- editor directives such as `#offset!` and `#lua-match?`;
- query matching over every GLR forest alternative;
- query JSON schema stability;
- broad imported grammar corpus compatibility.

## Proof Commands

Representative local proof:

```bash
cargo run -p adze --features query --example query_highlighting
cargo test -p adze --features query --lib query -- --nocapture
cargo test -p adze --features query --lib query::matcher_v2 -- --nocapture
cargo test -p adze --features query --example query_highlighting -- --nocapture
```

Current supported-subset fixture canary:

```bash
cargo test -p adze --features "pure-rust,ts-compat,query" --test query_differential -- --nocapture
```

Despite the test target name, this is a local fixture canary over
Tree-sitter-shaped `ParseNode` fixtures. To exercise independent parses,
the following matrix runs Adze's generated `json_like` grammar and
upstream `tree-sitter-json` on the same inputs. It compares the names,
byte ranges and text of captures for the covered queries. The shared
subset includes flat objects with integer values. Nested objects have
separate expected outcomes.

```bash
cargo test --locked -p adze --features "pure-rust,query,with-grammars" --test upstream_query_independent_matrix
```

Execution-time schema binding:

```bash
cargo test -p adze --features "pure-rust,ts-compat,query" --test query_schema_binding -- --nocapture
```

See [`ADZE-SPEC-0013`](../specs/ADZE-SPEC-0013-query-compatibility.md) for the
behavior contract and promotion rule.
