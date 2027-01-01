# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

Changes for the release after 0.10.0.

### Added

- The new experimental crate `adze-engine` runs the parsers that Tree-sitter
  generates. It has the C functions of Tree-sitter 0.27.3 and can be linked in the
  place of `libtree-sitter` with `--cfg adze_engine_capi`. In this repository it is
  compared with the C library for JSON only. By default a tree after an edit is the
  one of a fresh parse; `ts_parser_set_exact_reuse` gives C's own. See its
  [README](./engine/README.md) (#876).
- `adze::parse_stop` ends a parse that takes too long or that nobody needs any
  more. `with_time_limit` sets a deadline, and `with_stop_flag` lets another
  thread stop the parse. All engines and the search for mistakes respect them.
  A stopped parse returns the one error `ParseErrorReason::Stopped` and no
  document, and parses after the closure are not affected. Nothing changes without a limit.
  `Driver::stop_when` in `adze-glr-core` does the same for direct users of the
  driver (#879).
- `adze::ambiguity_budget::with_ambiguity_limit` sets a lower limit on the
  ambiguity that a parse with the `glr` feature may keep, for text that you do
  not trust. Input over the limit returns `GlrStackLimit`. The default is
  unchanged, and a limit set inside another one can only lower it.
  `Driver::lower_shared_link_limit` in `adze-glr-core` does the same for direct
  users of the driver (#879).
- `ts_compat::Parser` can move to another thread, as Tree-sitter's parser can.
  `adze::parser_v4::Parser` can too. The new section [Parsing from several
  threads](./docs/reference/api.md#parsing-from-several-threads) says which
  values threads can share and what a scanner must do (#879).
- `build.rs` and `adze check` warn when an optional part or a `Vec` in front of
  a leaf with the same pattern makes the parser refuse valid input. The warning
  names both leaves and the optional part, and shows how to write the two forms
  as an enum. The parser itself is unchanged. See
  [Equal patterns after an optional part](./docs/reference/diagnostics-and-recovery.md#equal-patterns-after-an-optional-part)
  (#876).
- `compile_query_for_document` and `compile_query_validated` read the syntax that
  published highlight, tag and local query files use: siblings in a group such as
  `((comment)* @doc . (function))`, a quantifier at the start of a pattern,
  `!field`, several captures on a node, `(ERROR)`, `(supertype/kind)`, `?` on a
  required child, `#not-any-of?` and literals without quotes. Other predicates
  that end in `?` or `!`, such as `#lua-match?`, are kept with the pattern for the
  caller to apply. `#any-eq?`, `#any-not-eq?`, `#any-match?` and
  `#any-not-match?` are still refused (#876).

- `HighlightLanguage` in `adze::query` colors a document with the
  `highlights.scm`, `injections.scm` and `locals.scm` of a published grammar, for
  example the JavaScript in an HTML page or the code blocks of a Markdown file.
  Local names get the color of their definition. On real files without syntax
  errors the result equals that of the `tree-sitter-highlight` crate. See
  [Highlight a document](./docs/reference/query-compatibility.md#highlight-a-document)
  (#876).

- `adze::ts_compat` has the node methods that programs for the Tree-sitter Rust
  binding use most and that were missing: `Node::children`, `named_children`,
  `children_by_field_name`, `children_by_field_id`, `child_with_descendant`,
  `field_name_for_named_child` and `id`, and `Tree::walk`. Nodes can be compared
  and used as keys, and the names they return live as long as the tree (#878).
- `ts_compat::Tree::changed_ranges` gives the ranges where the syntax of a new
  tree differs from the old one, as in Tree-sitter. Call `edit` on the old tree
  first (#878).
- `ts_compat::Parser::parse` uses the old tree that a caller passes, for a grammar
  imported from Tree-sitter. Call `Tree::edit` for each change of the text first,
  as with Tree-sitter. The parser then reads only what changed, and the nodes of
  the old tree move with the text. The new tree is the one that a parse without an
  old tree gives. Other grammars still read the whole text, and their old nodes
  keep their positions (#876).

### Changed

- Parsing many short texts with an imported grammar and the `glr` feature takes
  less time, such as the lines of a Markdown file. What the parser needs to know
  about the grammar to decide as Tree-sitter does is found once, not for each
  text. The trees are unchanged (#876).
- Queries with many patterns run faster. A pattern that names the kind or text of
  its outermost node is tried only on such nodes, and only a pattern such as
  `(_)` still on every node. The matches and their order are unchanged.
  On real files in 15 languages, the slowest eight published highlight queries
  ran 3 to 8 times as fast, and coloring all the files with `HighlightLanguage`
  took about 10 seconds instead of 18 (#876).
- Error messages name more tokens. The usual patterns for quoted text, numbers
  with separators, fractions or exponents, and mixed-case names are listed as
  `string`, `number`, `decimal number` and `identifier` instead of the regular
  expression. `ParseError::expected` holds the same names. A list that contains
  `:` is quoted, so it no longer reads `expected one of: : at 1:14` (#875).
- The crates of this release do not build together with those of 0.10.0. Update
  `adze` and `adze-tool` in one step. The [upgrade
  guide](docs/how-to/upgrade-a-parser.md#behavior-changes-after-0100) lists what
  to check in an existing project (#1139).
- Parsers of imported grammars run on the new crate `adze-engine`, which takes
  the same steps as Tree-sitter with the same tables. `parse()`,
  `parse_document()` and `ts_compat` use it, with and without `glr`. A document
  keeps the engine's tree and builds its tables of records only for callers that
  ask for them. Text with mistakes gives Tree-sitter's tree with its `ERROR` and
  `MISSING` nodes, so such trees and their diagnostics can differ from before.
  `reparse` keeps what an edit leaves as it is, and says so in the metadata.
  A grammar that `tree-sitter generate` refuses, or for which Tree-sitter's
  parser would not end, still builds with a warning and runs on the previous
  engine (#876).
- Documents of imported grammars have fewer hidden nodes. There is no node for a
  repetition helper such as `_array_repeat1`, for white space, or for a hidden
  rule around a single node, which grammars with conflicts had with `glr`. Its
  field goes to the node inside, as in other parsers. So `child_count()`,
  `child(index)`, `node_count()`, node numbers and the JSON output differ from
  0.10.0, and a field gives a node and not a supertype around it. Other named
  nodes and fields stay, and `language().symbols()` has more entries at its end.
  The [upgrade guide](docs/how-to/upgrade-a-parser.md#imported-grammars) shows
  trees from before and after, and lists what else changes for an imported
  grammar (#876).
- In an imported grammar, `document.ambiguities()` for text with a mistake still
  lists the other readings, but its `selected` is `None`. In a grammar with
  conflicts, the message of a diagnostic at the end of the text now lists what was
  expected (#876).
- An imported grammar refuses a text of 4 GiB or more with the error `the text is
  longer than 4 GiB`, as the positions in Tree-sitter's trees have 32 bits (#876).
- The first call of `document.diagnostics()` searches for the mistakes of an
  imported grammar if the parse had no limit from `parse_stop`. A limit around
  that call ends the search, and then the only diagnostic says so (#876).
- `ts_compat::Point` has `usize` fields instead of `u32`, and `Point::new`, as in
  Tree-sitter. Remove the casts where you build one (#878).
- `ts_compat::Node::is_error()` is false for a missing node, as in Tree-sitter. Use
  `is_error() || is_missing()` to find both. Nodes of `adze::document` are
  unchanged (#878).
- `ts_compat::Parser::set_language` takes a `&Language`, and still an
  `Arc<Language>`. It returns a `LanguageError` instead of a `String`.
  `Parser::parse` takes text or bytes, also bytes that are not UTF-8.
  `Parser::language()` returns an `Option<&Language>`, and a clone of a `Language`
  shares its tables. The [upgrade
  guide](docs/how-to/upgrade-a-parser.md#tree-sitter-compatible-api) lists what to
  change for these three entries (#878).
- `{:?}` of a `ts_compat::Node` writes its kind and positions, as in Tree-sitter.
  It used to write the whole document (#878).
- With `glr`, empty text that an ambiguous grammar does not accept gives the
  outcome `Failed`, as without `glr`. It used to be `Recovered`, with a tree of
  missing tokens (#875).
- The parser of an imported grammar takes Tree-sitter's own steps on valid text
  instead of keeping every reading and choosing among them. In optimized builds,
  large files of Go, C++, Kotlin, Java and Python parse 2 to 13 times faster, and
  languages with little ambiguity as fast as before. `document.ambiguities()`
  lists the same readings as before. It now looks for them when it is first
  called, which takes about as long as the whole parse used to. Inside
  `with_ambiguity_limit` nothing changes. A few texts get another tree, the one
  that Tree-sitter has, because it drops the reading with the higher score: a Go
  parameter list with ten or more entries, and some nested C++ templates (#876).
- Parsing and `reparse` with an imported grammar take 60 to 80 % less time on
  large files of C++, Go, Java, JavaScript, Kotlin and Python in optimized builds,
  and need about half the memory on the way. A document takes a quarter less. Apart
  from the exceptions above, trees, messages and ambiguities are the same (#876).
- Parsers without `glr`, and imported grammars that do not need it, such as CSS,
  HTML, JSON, Lua and Ruby, take about 30 % less time in optimized builds and a
  fifth to a third less memory on the way. Trees and messages are the same (#876).
- Lua files with errors parse in about half the time. While a mistake is repaired,
  the parser remembers what an external scanner found when it read far ahead and
  does not ask it again for the same place. Results are the same (#876).
- Files with syntax errors in an ambiguous imported grammar parse faster. Large C
  files full of macros take less than half the time, some an eighth. Results are
  the same. Damaged Kotlin files take about a third of the time, because what an
  external scanner found far ahead is remembered here as well (#876).
- Projects with a large grammar build faster and with less memory. For the
  published Swift grammar, compiling the generated module takes 9 seconds and
  1.3 GB instead of 74 seconds and 4.9 GB, because the typed accessors share
  their lookup. Generating the SQL parser takes about half as long in an
  optimized build script. The parsers and the typed accessors are the same. The
  [import guide](docs/how-to/import-a-tree-sitter-grammar.md) now also optimizes
  the build script of release builds, which Cargo does not do by default (#876).
- With the `glr` feature, a generated parser keeps far less memory once its
  language is loaded, and loads in a quarter to half of the time: 31 MB instead
  of 440 for Haskell, 21 instead of 246 for C++, 16 instead of 305 for Ruby, and 8
  instead of 39 for Python. It keeps equal table cells and rows once. Results are
  the same. The rows of `ParseTable::action_table` from `decode_parse_table` now
  end with the last terminal, because a nonterminal never has an action (#876).
- `NODE_TYPES.json` lists the names that `alias` gives to nodes, as Tree-sitter's
  file does. An alias has its own row, parents name it among their types, and a
  rule or token that only appears under an alias is no longer listed under its
  grammar name. Grammars without aliases keep the same file.
  `ts_compat::Language::node_types_json()` still uses grammar names (#1827).
- `NODE_TYPES.json` treats supertypes as Tree-sitter's file does. A supertype
  lists its direct subtypes, not those of the supertypes inside it, and a field
  or child list that names a supertype no longer repeats its subtypes. A literal
  that a scanner offers too, such as `}`, is listed once as an anonymous node; it
  used to have a second, named row. Queries and typed values are unchanged, and
  `ts_compat::Language::node_types_json()` still lists every subtype (#876).
- Long, badly damaged input lists far fewer errors. Once the search for repairs
  has used up its limit, unusable tokens in a row give one error at the first
  of them, as they do before the limit. Each of them used to be its own error,
  so 100 KB could list tens of thousands. This applies with and without `glr`.
  Trees and valid input are unchanged.
- Errors for broken source files point at the mistake more often, in imported
  and in Rust grammars, with and without `glr` (#875):
  - A missing bracket, a stray comma or a quote without a partner gives one error
    instead of one on many later lines. The parser prefers a repair after which
    it can read 24 more tokens.
  - A stray `,` or `;` is marked alone. A token for the text of a macro or of an
    unquoted value no longer names it together with the rest of the line.
  - A list of more than 12 expected tokens shows the 8 that are most often
    missing and the number of the others. The `expected` field keeps them all.
  - The pattern of a line break is called `newline`.

  Of about 3,500 broken files in 15 languages, with one mistake each, 577 give
  fewer errors or keep more of the tree than before, and 70 give more errors or
  keep less. Heavily damaged files can take up to twice as long and list more
  errors, because fewer lines are skipped.
- The import accepts the published grammars of Swift, Kotlin, Haskell, Scala,
  OCaml, SQL, PowerShell, Fortran, D, Make, Objective-C, Julia, F#, INI and
  assembly, which it refused. For the eleven of them with real files at hand, all
  2,095 files that Tree-sitter accepts have an equal tree. The block grammar of
  Markdown is accepted too, with equal trees for 400 of 400 files. The Perl grammar
  of the crate `tree-sitter-perl` remains refused, with the reason. The [compatibility
  reference](docs/reference/tree-sitter-compatibility.md#importing-grammarjs)
  has the numbers (#876).
- The parser of an imported grammar no longer mixes up a named token of the
  external scanner with a keyword or literal of the same text. In the maintained
  Perl grammar (crate `ts-parser-perl`), the token `prototype` has the name of a Perl
  function, so the parser refused every expression in parentheses (#876).
- The import accepts the published grammar of Verilog. Where a token can match
  nothing, the generated parser reads the empty token before the tokens beside
  it, as Tree-sitter's lexer does. Of 469 real files that Tree-sitter accepts,
  468 have an equal tree. A grammar is refused only if both the lexer and an
  external scanner could find a token behind the empty one, as in the older Perl
  grammar (#876).
- Where a token of an imported grammar can match nothing, the parser asks the
  external scanner first only for tokens that fit in front of it, and for those
  behind it once the lexer has found no text, as Tree-sitter does. In the
  maintained Perl grammar, documentation behind `__END__` is now a `pod` node, and
  all of 1,487 real files have an equal tree (#876).
- With `glr`, valid text on a very long line of an imported grammar can take less
  time. Where nothing in a state fits, but the lexer finds a token of another
  state, the external scanner no longer reads to the end of the line. A line of
  56 KB in Scala takes 0.2 s instead of 1 s (#876).
- The import accepts the published grammar of SystemVerilog. The lexer merges
  equal states before it checks the size of a token, also in patterns with a
  loop. Of 1,970 real files that Tree-sitter accepts, 1,964 have an equal tree
  (#876).
- The import accepts the published inline grammar of Markdown, for emphasis,
  links and code spans. It leaves most decisions open, and Tree-sitter's tree
  depends on which readings it drops on the way, so the generated parser takes
  Tree-sitter's own steps. All 894 real files that Tree-sitter accepts have an
  equal tree. Such a parser needs the `glr` feature and reports no ambiguities
  (#876).
- `prec.dynamic` in an imported grammar has no effect where it has none in
  Tree-sitter. Tree-sitter leaves out a parser state that can only give a hidden
  name to what is before it, and with it the score of that rule. Ambiguous input
  can get another tree than before (#876).
- The parser of an imported grammar agrees with Tree-sitter in more places. The
  root starts at the first token or comment and no longer covers white space in
  front of it, so its byte range changes for such text. With `glr`, a reading
  asks the external scanner again after it reduces, which Bash needs for
  `f=$o\s=`. Ties between equal readings follow Tree-sitter below nodes that
  look alike, behind three equal repetitions in a row, for a hidden rule that is
  one repetition and in grammars whose comments have parts, such as Dart. In C,
  `a = (f(x)) + 5;` is an addition and no longer a cast. The two known Bash
  files with another tree now match, and the one that was refused is accepted
  (#876).
- With the `glr` feature, ambiguous input takes less time and memory. The time
  for nested optional parts, such as `if` with an optional `else` and no
  precedence, grew with the cube of the nesting depth and now grows with its
  square. `parse()` no longer lists alternative trees that it does not return.
  Trees, ambiguity summaries, errors and limits are unchanged (#879).
- With the `glr` feature, ambiguous input needs far less memory, because the
  parser's stacks and forest are stored more densely and subtrees that lose are
  dropped early. 1,000 nested `if`/`else` without precedence took 728 MB and
  now take about 90 MB and an eighth of the time on the same machine. Trees
  and ambiguity summaries are unchanged (#879).
- With `glr`, text with many mistakes parses faster. The search for a repair no
  longer tries equal stacks twice, and naming the unusable text for its
  message is done once. A 47 KB file in an imported SQL grammar that refuses most
  of it took 38 seconds and now takes about 2 on the same machine (#875).
- Three kinds of long input no longer take time by the square of their length.
  With `glr`, 64 KB of unusable tokens took 3 seconds and now take 0.3, and 32
  KB of open brackets in an imported C grammar took 18 seconds and now take 1.
  In some imported grammars, such as Bash, 32,000 blank lines at the end of the
  text took 7 seconds and now take about a millisecond. A run of white space
  inside damaged text is now one node of the tree instead of one for each
  character (#875).
- Damaged text parses in about half the time in large grammars, and generated
  lexers do less work for valid text too. A lexer only tries the tokens that can
  begin with the next byte, and the list of expected tokens takes less time. The
  slowest rejected files of an imported SQL and an imported Fortran grammar, of
  20 to 165 KB, took up to 1 second in an optimized build and now take up to
  half a second. Trees and errors are unchanged (#875).
- A build script that imports a `grammar.js` or `grammar.json` prints a warning if
  the grammar has conflicts and the crate does not enable `glr`, or if the grammar
  needs an external scanner and none is there. Such a parser refused valid text,
  and nothing said why. If the import cannot read a `grammar.js`, the error now
  begins with the cause, such as a module that is missing (#876).
- `build_parser_from_grammar_js` reads grammars that use `import` and `export`,
  `?.`, `Object.assign`, `String.raw` or a copy of a rule as an object. The
  published grammars of C++ and PHP now build from their JavaScript files, with the
  same parser as from `grammar.json` (#876).
- If a C scanner includes a file that is missing, the build error names both files
  and says to keep the folders of the grammar's repository. The import guide shows
  this for TypeScript, PHP, OCaml, C++ and Markdown (#876).
- `adze check`, `adze parse` and the other commands that read a grammar say what to
  do when they get a `grammar.js` or `grammar.json`. They used to report a Rust
  syntax error in it (#876).
- The text form of a document's errors reads the same with and without `glr`:
  `unexpected token "@", expected one of: number`. Without `glr` it was
  `@; expected one of: number`. The `message` field and the JSON are unchanged
  (#875).
- `adze doctor` names the project's versions of `adze` and `adze-tool` when
  they differ from the CLI's version. It used to point at the lockfile, which
  could be correct. The check stays incomplete, with exit code 2 (#1131).
- A grammar error with a position also shows its source line and a marker, in
  `adze check`, `adze build` and a build script that generates the Rust
  parser. Such a build script also names the file and position when the
  grammar file is not valid Rust (#1130).
- More grammar errors have a position and a source line: a field with a type
  that a grammar cannot read, such as `&Name`, `[Name; 2]` or `path::Name`,
  `Option<Option<_>>`, a precedence above 32767, a second `#[adze::word]`, two
  declarations that need one rule name, and an external token with a rule of
  the same name. A build script that generates the C parser shows the source
  line too (#1130).
- A `#[adze::word]` or `#[adze::extra]` that does not stand for one token has a
  position and a source line too. A very long source line is shown in part
  instead of not at all (#1130).
- A build script reports the end of an unfinished grammar file at its last text
  instead of at `1:1`, and names an unmatched bracket or quote, as `adze check`
  does. A build script that generates the C parser shows the source line for a
  file that is not valid Rust, and in the warning about a failed optional Rust
  parser (#1130).
- When a `try_transform` returns the standard integer overflow error, the
  parse error names the type and its limits, as in ``number too large for `u16`
  (0 to 65535)`` (#864).
- With `glr`, an ambiguous grammar's parse table is prepared once per program
  instead of on every parse. A small Go file parses in well under a millisecond
  instead of about 50 on the same machine (#879).
- Generating a parser from a large grammar with conflicts takes about a tenth
  less time, with the same output (#876).
- The README, the crate page, the front page on docs.rs and the first tutorials
  start from the packages on crates.io. They told readers to work from a source
  checkout. The README also says when another tool fits better, and that
  rust-sitter, which Adze grew out of, is a separate project. `adze-cli` links to
  its command reference, because docs.rs has no page for it (#873).
- `PropertySetting` and `PropertyPredicate` in `adze::query::ast` have a new
  field `pattern_index`. Before, a query with several patterns did not tell which
  one a `#set!` or `#is-not?` belongs to (#876).
- In checked queries `(ERROR)` no longer matches a missing node (#876).

### Fixed

- `parse_document` works for an imported Swift grammar. It refused every text with
  `invalid generated field projection`, as for any grammar with a field that holds
  a hidden rule whose parts include another hidden rule with several forms (#876).
- In queries for imported grammars, a pattern can name a comment that has parts
  inside any node, as in `(block (line_comment) @c)` for Rust, and a field that
  lies inside a supertype, as in `(chunk local_declaration: (_) @d)` for Lua.
  Both were refused. `_` no longer selects a token that has a field but no node
  in Tree-sitter (#876).
- A supertype in a query, such as `(expression) @e` or
  `(type/identifier) @t`, selects a node only where the grammar reads it as that
  supertype. It selected every node of the kinds that the supertype lists (#876).
- `adze::parser_v4::Parser` creates a registered scanner for each parse. It kept
  one for all its parses, so state from one text reached the next (#879).
- A query pattern with a field finds its nodes in imported grammars where
  several forms of a rule fit the same children, or where a field holds a
  supertype. Patterns such as `(assignment left: (identifier) @x)` for Ruby or
  `(invocation_expression function: (identifier) @f)` for C# matched nothing and
  gave no error. The same patterns also work in text with a syntax error, and a
  quoted token such as `"$"` is found under the name that an alias gives it
  everywhere (#876).
- With `glr`, damaged text in an imported grammar with an external scanner no
  longer fails without a document when the scanner gives a token without text that
  does not fit. Unfinished Python such as `def e):` with `assert` below it, and
  Haskell with a stray `|`, returned a `GlrRuntimeFailure` from `parse_document` and
  `reparse`. The mistake is now what follows that token, and the text around it stays
  in the tree (#875).
- `pure_incremental::IncrementalParser` no longer loses text that is typed in front
  of the blank lines at the start of a file, or misses a byte order mark that an
  edit adds or removes there, in imported grammars (#879).
- With `glr`, `validate_fields` and `validate_children` accept a valid document
  whose tree keeps the helper node of an optional part. They reported
  `FieldNotGranted` or `ChildNotGranted` for it. Typed values, spans and trees
  are unchanged (#863).
- `validate_fields` and `validate_children` accept valid documents of imported
  grammars with supertypes or renamed hidden rules. They reported a missing child
  or a wrong field for most Go and Rust files, and for some C, Lua and Ruby files
  (#863).
- Imported grammars follow their `reserved` word sets, as Tree-sitter does.
  Python no longer accepts `def False(): pass` or `x.if`, and the same holds for
  JavaScript, PHP, Go, Scala, OCaml, Dart and F#. Where a reserved word decides
  between two readings, valid input could give the wrong one, as for `c = new;`
  in SystemVerilog. A reserved word that is no token of the grammar is an error
  when the parser is built (#876).
- More real files parse in imported grammars as with Tree-sitter (#876):
  - A keyword that has no use once a rule before it has ended is read as a name.
    SQL refused `CREATE DATABASE t a DEFAULT b`.
  - A scanner token stays the same after a reduction, also without ambiguity. In
    reStructuredText, a line that begins with `.` or `-` had other nodes.
  - White space inside an interpolation no longer ends a comment or heredoc with
    parts. Ruby refused `#{f(a) do … end}` in a heredoc.
  - Where a repetition can be followed by a rule that begins with the same one,
    the level of that rule decides, as for definitions in jq.
  - No white space is skipped in front of a token that can match nothing, so
    BibTeX refuses `@article{ key}`.
- In imported grammars, `prec.dynamic` around the element of a repetition no
  longer counts for every element after the first. Tree-sitter's parser leaves
  that score out, so ambiguous input could get another tree than there (#876).
- The parser of an imported grammar no longer refuses valid input when one
  reading accepts it and another reads its end again without success. Most
  MATLAB files failed with "too many reductions without a token" after the change
  for `reserved` word sets above, and a few before it (#876).
- In imported grammars, a stray token can no longer hide the text behind it. Kotlin
  accepted `val x = 1 }` and everything that followed, without an error (#876).
- Imported grammars without ambiguity keep a token through the reductions in front
  of it. In Ruby, a word list that goes on after a backslash had an extra word
  (#876).
- Another comment can begin behind the blanks of the first one, as in a Lua line of
  `--  --`. Such a line was an error (#876).
- Imported grammars choose between equal readings as Tree-sitter does where
  repetitions meet, as in `static const a;` of a D-like grammar (#876).
- Errors in imported grammars show a pattern as the grammar has it, without the
  `(?-U)` that the generator adds, and the token `'\0'` as `end of input` instead of
  an empty name (#875).
- Generated parsers of large grammars compile without the warnings "unnecessary
  `unsafe` block" and "should have a snake case name" (#876).
- Errors in imported grammars list only the tokens that fit the parts that are
  still open. For `a[1)` in Go, the list no longer names `)` or `}` (#875).
- Unfinished text in imported Python and TypeScript grammars, such as
  `def f(a):` and a next line `g(a`, gives an error at its end and a tree. The
  parse failed with the internal error "too many zero-width tokens" and kept no
  tree (#875).
- A missing keyword gives one error where it gave one on each later line. If
  `match` is missing in front of `x { 1 => 2, 3 => 4 }`, the text reads like a
  record until the first arm. The parser now also looks for one missing token in
  front of the last 12 entries on its stack. In 566 files of 14 languages with one keyword removed,
  the errors fell from 1,431 to 727, and the files with more than five errors
  from 44 to 6. Heavily damaged files take about 6 % longer (#875).
- Broken input in an imported grammar with a scanner, such as Python text with
  two of the three quotes that start a string, no longer fails with the internal
  error "missing stack vertex" (#875).
- `adze-glr-core` keeps an alternative that is only `Symbol::Epsilon` apart from
  its siblings. The parser could refuse valid input when they were merged
  (#876).
- With `glr`, a mistake in the middle of the input no longer discards the
  whole tree of an ambiguous grammar. Each mistake is reported with every
  token that was valid there, and the text around it stays in the document.
  Direct users of `adze-glr-core` can call `Driver::parse_with_recovery` (#875).
- `display_with_source` no longer shows only an empty line when unfinished input
  ends in a line break. It shows the last text above that line (#875).
- With `glr`, a missing part gives a normal error and keeps the tree when an
  external scanner finds an empty token every time it is asked. The parse failed
  with "too many zero-width tokens" (#931).
- A build script that calls `build_parsers` prints the cause of a grammar error
  once. The panic that stops the build no longer repeats it (#1130).
- A comment that consists of several tokens, as in imported Rust, C# and PHP
  grammars, is an extra in trees and documents: `is_extra()` returned false (#876).
- Imported grammars accept a file whose last statement ends without a line
  break where the grammar has `'\0'` for that, as those of Go and Groovy do (#876).
- An imported external scanner is called again after an extra that a rule also
  requires. Elixir grammars refused `:"name"` at the start of a line (#876).
- In an imported grammar with a `word` token, a literal that Tree-sitter does not
  treat as a keyword can be followed directly by a name. Vim grammars refused
  `&t_Co`, and Common Lisp grammars some symbols behind `loop` (#876).
- An imported parser reads a file that begins with a comment of several tokens
  when the grammar has an external scanner that is not needed before it, and
  such a comment inside another one that can be empty. Imported Vim grammars
  read text behind white space as Tree-sitter does (#876).
- More ambiguous input gives the same tree as Tree-sitter in imported grammars,
  because hidden rules with one part and repetitions count as they do there (#876).
- A node that gets the name of a hidden rule from `alias` in an imported grammar
  is visible (#876).
- In an imported grammar, a string goes on behind a named line continuation, as
  in container files, and a precedence behind an alias inside `token(...)`
  counts, as for the `class` of PowerShell (#876).

## [0.10.0] - 2026-12-31

Changes for 0.10.0 include streaming GLR parsing, fallible token conversion,
document outcomes and diagnostics, and fixes to the CLI starter and runner.
[Support tiers](./docs/status/SUPPORT_TIERS.md) describes which paths are supported.
All 12 packages are on crates.io. The
[release record](./docs/release/release-handoff-0.10.0.md) has the install check and
the limits found after the freeze.

### Upgrading a parser

- Save your manifests and lockfile. Update `adze` and `adze-tool` together
  and regenerate the parser. Use separate Cargo build and target directories
  for each revision to avoid linking against a stale runtime.
  The [upgrade guide](./docs/how-to/upgrade-a-parser.md) shows how to compare
  results using a preserved 0.9.0 application (#1526, #1582).
- **Breaking change for direct users of generated metadata.** Between 0.10.0
  development revisions, `rhs` and `fields` moved from
  `GeneratedOwnerProjection` to `GeneratedOwnerAlternative`. Supply one
  alternative per prepared rule in producer order.
  Set `GeneratedFieldOccurrence.transparent` to `None` for direct fields.
  See the [migration guide](./docs/how-to/upgrade-a-parser.md#generated-projection-structs)
  for helper fields and projection revisions (#1498, #1586).
- If you still call `compressor.compress(&table)` in `adze-tablegen`, see the
  [compression example](./tablegen/MIGRATING.md) to supply token columns
  and the nullable start flag.
- **Breaking change for direct callers of `pure_parser`.**
  `set_cancellation_flag` takes `Option<Arc<AtomicBool>>` rather than a raw
  pointer. Pass `Some(Arc::clone(&flag))` and keep `flag` to cancel.
- **Internal modules are no longer in the generated documentation.** Parser
  engines, tree storage, backend reporting and build steps were listed beside
  the application API. Existing imports still compile, with no stability
  guarantee. The
  [upgrade guide](./docs/how-to/upgrade-a-parser.md#internal-modules-left-out-of-the-documentation)
  lists each module and what to use instead (#871).
- **Deprecated:** `adze::optimizations`. No Adze parser uses it. It will be
  removed in a later pre-1.0 release (#871).
- **Breaking change for direct readers of parsed query patterns.** An entry in
  `query::ast::PatternNode::fields` no longer lists the fields nested inside
  it, so `root.fields["left"].fields["name"]` is absent. Follow
  `PatternChild::Field` in `children`, which holds the complete pattern.
- **Breaking change for callers of the JSON tree helpers.** In
  `adze::serialization`, `tree_to_json`, `node_to_json` and
  `TreeSerializer::serialize_node` return `Result<_, serde_json::Error>`. Add
  `?` or handle the error, which reports a tree nested deeper than 1,024
  levels. Dropping such a value could overflow the stack. For deep trees, use
  `ParseDocument::to_json_string` or `SExpressionSerializer` (#1745).
- **Breaking change for exhaustive matches.** `SelectionReason` in
  `adze::glr_parser` and `ValidationWarning` in `adze-ir` are now
  `#[non_exhaustive]`, and `LexicalSelectionReason` in `adze-glr-core` has a new
  variant, `EarlierStart`. Add an arm for each (#871, #897, #1743).
- **Breaking change for direct users of `parser_v4::Tree`.** `root_node` and
  `get_node` return nodes that borrow the tree. Keep the tree in a variable
  while you use them. See
  [API stability](./docs/status/API_STABILITY.md#0100-migration-for-arena-nodes)
  (#1629).
- **Breaking change for direct users of `ForestNode`.**
  `adze::glr_incremental::ForestNode` implements `Drop`, so its fields can't be
  moved out of an owned node. Clone the field or use `std::mem::take` (#1787).

### Added
- **General regex tokens**: a leaf pattern with no specialized matcher, such
  as `-?\d+`, `[a-z]+(-[a-z]+)*` or `(?s)/\*.*?\*/`, now compiles to a byte
  automaton in the generated lexer and matches what the `regex` crate
  matches at the cursor, except that `\d`, `\w` and `\s` match ASCII only.
  Zero-width patterns, anchors, word boundaries and
  automata over 4,096 states are still refused during generation (#876).
- `adze_tool::try_build_parsers` returns a build failure as an error, so a
  build script can end with `?`. `build_parsers` still panics (#985).
- `ts_compat::Language::from_generated` gives the Tree-sitter-shaped view the
  same checked document that `parse_document` returns (#878).
- **Experimental:** `AdzeDocument::reparse` takes the new source and a list of
  `adze::document::SourceEdit`, and returns the next document. It parses the
  whole source for now and records that in the metadata. Documents from parsers
  that were generated earlier return an error, so generate them again.
- The [JavaScript example grammar](./grammars/javascript/README.md) parses
  everyday code: member assignment, arrow functions, classes, templates,
  regular expressions, modules, comments and JSX. Statements can end at a line
  break, which uses an experimental external scanner. Its typed nodes changed
  shape, for example
  `Program.statements` is now `Program.body`.
- Parser tables with more than 65,535 action or goto entries are reduced by
  merging compatible states before the build reports them as too large.
- `adze parse` keeps its compiled dependencies between runs. It still rebuilds
  the parser from the current grammar each time. See
  [static runner builds](./cli/README.md#static-runner-builds-and-cache-admission)
  for the location, the size limit and how to turn it off (#1067).
- The `pure_rust_parsers` feature of `adze-tool` provides `build_parsers` and
  `try_build_parsers` for Rust parsers without compiling the C generator, `cc`
  or the Tree-sitter C library. The first `adze parse` uses it and compiles
  about a third fewer packages (#1067).
- **Changed for `adze-tool` users without default features.** The `cli` module
  and the `adze-gen` command now need the `cli` feature, which is on by
  default (#1067).
- Parsers generated by the pure-Rust backend run external scanners. Use a
  Tree-sitter `src/scanner.c` unchanged, or name a Rust scanner with
  `#[adze::external_scanner]`. A parser can have more than 16 external tokens.
  External scanners remain experimental. An `#[adze::external]` token that a
  rule uses is no longer also an extra. See the
  [scanner guide](./book/src/advanced/external-scanners.md) (#931).
- `adze::errors::NativeIdentityError` and `adze::document::AmbiguitySummary`
  name types that public signatures already used (#871).
- `GrammarLexer::try_next_token` distinguishes end of input from a byte that
  matches no token. Use `LexError.position` to locate the error (#1511).
- The [configuration sample](./samples/config-dsl/README.md) walks through a
  grammar edit, a failed build and a repair. The [parser cookbook](./docs/reference/parser-cookbook.md)
  shows when to use a typed value or a syntax document. Run the recipes with
  `just cookbook` from the checkout (#1581, #1588).
- **Streaming GLR runtime**: generated internal lexers and external scanners adapted to the streaming driver, conflicted parses routed through it, and the fixed pretokenization bridge removed from the supported path (#889–#892, #921, #922, #932, #954–#962)
- `#[adze::prec_dynamic(n)]` scores a rule so the GLR parser can choose
  between complete readings of ambiguous input. See
  [Set and test operator precedence](./docs/how-to/handle-precedence.md#prefer-one-reading-of-ambiguous-input)
  (#876). Where the importer keeps `prec.dynamic`, it now scores the rule. It no longer
  resolves a conflict during generation, so such a grammar can need `glr`.
- **Explicit document outcome**: generated `parse_document` reports Complete/Recovered/Failed, with direct flat-record traversal, sibling access, and construction validation (#1036, #1094)
- **Fallible leaf transforms**: `try_transform` extraction with structured conversion diagnostics and invalid-leaf failures that never call the converter (#864, #1045, #1082, #1085)
- **Release graph authority**: explicit Cargo publish metadata, a package-policy checker, and the generated ledger-selected release crate graph consumed by release tooling (#855, #904–#908)
- **Local-registry testing**: tooling to exercise packaging, installation, and `adze init` against an isolated registry (#856, #909–#912)
- `build.rs` prints a Cargo warning when the next token cannot decide between
  two rules and the crate does not enable `glr`. Such a parser can reject
  valid input. `adze stats` now lists the rules and tokens of every conflict.
  `BuildStats` has a new `conflicts` field, so code that builds one by hand
  must supply it. See
  [Find conflicts](./docs/how-to/handle-precedence.md#find-conflicts) (#876).
- `build.rs` and `adze check` warn about a keyword or other literal that can
  never match because a pattern reads the same text and comes first. Such a
  parser read `true` as a name without an error. They also warn about a leaf
  that always loses to another leaf with an equal pattern. Which token wins has
  not changed. `BuildStats` has a new `shadowed_literals` field. See
  [Literals that can never match](./docs/reference/diagnostics-and-recovery.md#literals-that-can-never-match)
  (#876).
- **Conformance profile**: nullable/FIRST/FOLLOW spec, corpus, independent Python reference, and denominator-complete Rust/Python agreement receipt (#974–#977)
- **`Spanned` comparisons**: `adze::Spanned<T>` implements `PartialEq`, `Eq` and `Hash` when `T` does, comparing the value and the span, so grammar types with spanned fields can derive them (#871)
- **Root node path for handwritten `Extract`**: `adze::ParsedNode` and `adze::ParsedNodeBuilder` name the pure-Rust node type without importing `pure_parser`, and a checked manifest classifies every public `adze` item (#871, #1072)
- **Friendly ABI aliases** for TS-prefixed runtime types and node-types field cardinality derived from grammar structure (#871, #1055, #1032)
- **Upstream `grammar.js` files**: `build_parser_from_grammar_js` and
  `adze-gen generate` evaluate the JavaScript in the file, including
  constants, helper functions and array methods. A grammar can require other
  `.js` files and extend a base grammar. The JSON, Go, JavaScript, Python, Java,
  C, C++, C#, Rust, PHP, Ruby, Lua, YAML, CSS, HTML, TOML, Bash and TypeScript
  grammars published for Tree-sitter now generate parsers.
  `build_parser_from_grammar_json` accepts the `grammar.json` that
  `tree-sitter generate` writes. Tokens that match the same text follow
  Tree-sitter's order, and `token.immediate` allows no whitespace in front.
  Named precedences, `conflicts`, `prec.dynamic`, `inline` and supertypes
  follow Tree-sitter. A C scanner in `src/scanner.c` is built and called, which
  JavaScript and Python need. See
  [importing grammars](./docs/reference/tree-sitter-compatibility.md#importing-grammarjs)
  (#876).
- Imported grammars may have comments that consist of several tokens, as in Rust,
  PHP and C#. Their nodes have the children and fields that Tree-sitter gives
  them (#876).
- A [guide](./docs/how-to/import-a-tree-sitter-grammar.md) for building a parser
  from an existing Tree-sitter `grammar.js`.
- Queries accept wildcards (`_`, `(_)`), alternatives (`[ ... ]`), captures on
  quoted tokens and predicates inside a pattern. The published highlight files
  of JSON, Java properties, Python, Go and JavaScript load (#876).
- The [Go example grammar](./grammars/go/STATUS.md) parses everyday code:
  imports, functions, methods, generics, all types, and nearly all statements
  and expressions. It now enables `glr`, and its typed nodes changed shape.
  `adze_go::parse` returns the syntax tree without typed values (#876).
- The [Python example grammar](./grammars/python/README.md) parses Python 3
  source with real indentation. Its trees matched CPython's on 7,134 library
  files, and `1 + 2 + 3` now groups from the left. Its typed nodes changed
  shape and `register_scanner()` is gone, because the grammar names its
  scanner. The earlier small grammar moved to `adze-python-subset` (#879).
- `#[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]` accepts
  one separator after the last element of a list, as in `[a, b,]`. Any other
  option there is now a build error (#876).
- `adze::extract_budget::with_depth_limit` raises or lowers the depth limit of
  typed values while a closure runs, for input such as sums with thousands of
  terms. The caller provides the stack. The default stays 1,024 levels (#879).

### Changed
- `\d`, `\w` and `\s` in a token pattern match ASCII only, as in Tree-sitter.
  Before, `\d+` was ASCII but `-?\d+` also accepted digits such as `٣`, and
  `\s+` stopped at a vertical tab. Write `\p{Nd}` or `\p{L}` for Unicode.
  Under `(?i)`, a bracketed `[\w]` still matches `ſ` and the Kelvin sign (#876).
- A parser built from a Tree-sitter `grammar.js` or `grammar.json` breaks ties
  between equally ranked readings as Tree-sitter does, so `(a)(b)` in C is a
  call. Very ambiguous input can take longer to parse there. After error recovery,
  or past 4,096 steps for one token, Adze's own order decides. Grammars written
  in Rust keep their order. See
  [Ties in an imported grammar](./docs/reference/tree-sitter-compatibility.md#ties-in-an-imported-grammar)
  (#876).
- `adze parse` prints the outcome and each diagnostic with its position to
  standard error beside the default tree. Standard output is unchanged (#875).
- The label of a field such as `r#type` is `type` in trees, queries, node types
  and accessors. It was `r#type` (#864).
- **Experimental:** `pure_incremental::IncrementalParser` and the
  `parse_*_with_tree` methods now keep unchanged nodes from the previous
  tree, and `IncrementalGLRParser` resumes from before the first changed
  token. Both used to parse the whole input again after an ordinary edit.
  `full_reparse_fallback` is now true only when nothing was kept. Regenerate
  the parser to also keep nodes before the edit. See
  [incremental parsing](./docs/how-to/incremental-parsing.md#performance).
- `adze::Spanned<T>` now has its own `PartialEq`, `Eq` and `Hash`, so
  method calls that used to reach the value through `Deref` change.
  `spanned.eq(&value)` and `spanned.ne(&value)` no longer compile.
  `a.eq(&b)` and `a.ne(&b)` between two spanned values and
  `spanned.hash(..)` still compile but now include the span. Use
  `.value.eq(..)`, `.value.ne(..)` and `.value.hash(..)`. See the
  [upgrade guide](./docs/how-to/upgrade-a-parser.md#spanned-comparisons) (#871)
- Build scripts now write [diagnostic logs](./tool/README.md#inspect-a-build)
  only when `ADZE_DEBUG_FILE` is `1` or `true`. Look for `adze-debug-*.log`
  in Cargo's `OUT_DIR`. Scripts that read `adze_debug.txt` in the project
  or a grammar log in the system temp directory need to use the new path.
  `RUST_LOG=debug` still controls console diagnostics.
- [`cargo xtask lint --fast`](./QUICK_REFERENCE.md#while-editing) runs
  Clippy on the seven core crates. The default command still checks the
  workspace with all features. Both modes return an error if Clippy fails
  or cannot start (#1594).
- Build scripts generate parsers for large grammars in about half the time and
  with about 45% less memory. Large tables in the generated file are byte
  strings, which `rustc` compiles faster (#876).
- Imported grammars need about half the parser states or fewer. The tree does
  not change. The TypeScript, C++ and Bash grammars used to exceed the limit
  of a parse table (#876).
- `adze doctor` checks that `rustc` can link a program, and says what to install
  when the linker or the system libraries are missing. It doesn't check a linker
  that Cargo configuration selects, and says so (#1131).
- Generated parsers for large grammars are smaller and compile faster. The
  JavaScript example takes rustc about half as long in a development build.
  Lexer modes share one table of tokens and typed wrapper methods are inline
  (#876).
- `adze doc` names each type, variant and field it describes. It used to print
  the comments alone (#1130).
- Generated typed extraction now accepts up to 1,024 levels below the root.
  Deeper values return `ParseErrorReason::RecursionLimit` from `parse`,
  `try_extract` and document projections (#1474, #1480). Use the existing
  syntax document for deeper inputs. The legacy `Extract::extract` method
  still panics when conversion fails.
- `NODE_TYPES.json` now lists visible pattern tokens and external tokens, such
  as `number` or `indent`. Other rows already referred to them. Literals that
  share a spelling have one row (#863).
- A variant with one named field that refers to another rule, such as
  `Pair { inner: Pair }`, now has its own node in the document tree and
  `NODE_TYPES.json`. In an enum `Item` it is `Item_Pair`, and the
  `inner` field belongs to it. Typed conversion of such a variant used to
  fail. Regenerate parsers together with the updated macro, and update queries
  that expected the field directly on the enum (#864).
- **Diagnostics**: true EOF named as end of input, GLR cannot-lex errors point at the offending byte, and expected tokens use friendly names (#1007–#1021)
- **IR normalization**: total `RuleId`-to-`ProductionId` map, full-symbol-domain helper allocation, and field origins preserved when sequences flatten (#978–#981, #1044–#1054)
- **CLI project handling**: `adze init` refuses a non-empty destination and validates the project name; `adze test` uses the requested project path (#997, #1023, #1024, #1073, #1092)
- **Queries return more matches.** Each way to fit a pattern on the children of
  a node is now a separate match, as in Tree-sitter, and predicates test each
  one. Before, a query kept one match per node and pattern. A pattern that
  captures two children gives a match for each pair. If that is more than about
  4 million captured nodes, `matches_document` returns
  `QuerySchemaError::TooManyMatches`. Use an anchor or fields on such rows.
  Queries also accept Tree-sitter's grouped form,
  `((kind) @name (#eq? @name "text"))`. See
  [query compatibility](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/query-compatibility.md#how-many-matches-a-pattern-gives)
  for the cases that still differ (#870, #878).
- `#match?` and `#not-match?` look for the expression anywhere in the captured
  text, as in Tree-sitter. Use `^` and `$` to match the whole text. Queries match
  a renamed node by its alias, not by the rule behind it (#876).
- GLR parsers keep visible extras, such as comments, in the tree, and apply
  dynamic precedence when they choose between complete parses. A declared
  supertype is no longer visible in a tree. Its subtype is (#876).
- Enum variants with the same number of parts no longer need a token of their
  own. `Table(Name, Table)` and `Text(Name, Text)` in an enum `Call` used to
  fail with "Could not determine enum variant". Such variants now have their
  own nodes, `Call_Table` and `Call_Text`, in the document tree and
  `NODE_TYPES.json`. Two variants that accept exactly the same input stop the
  build with a message that names both (#864).
- `StaticLanguageGenerator::generate_language_code` and
  `LanguageGenerator::generate` in `adze-tablegen` now emit the module that
  adze's own build uses. The old output held a placeholder parse action and
  did not compile. A table that the generator refuses for its grammar gives a
  `compile_error!` with the reason. See the
  [migration notes](./tablegen/MIGRATING.md#regenerate-code-from-staticlanguagegenerator)
  (#876).
- `LanguageBuilder::generate_language` in `adze-tablegen` is deprecated and
  returns null parse tables, so `LanguageValidator` refuses the result. It used
  to return a table of errors that passed validation but could not parse. Use
  `generate_language_code`. See the
  [migration notes](./tablegen/MIGRATING.md#stop-reading-parse-tables-from-languagebuildergenerate_language)
  (#876).
- `adze_tablegen::LanguageValidator` reports a missing `parse_table`,
  `small_parse_table` or `small_parse_table_map` that some state needs, and a
  `large_state_count` above `state_count` (#876).
- `adze_ir::GrammarValidator` reports `CyclicRule` only for rules that derive
  nothing but themselves, `InvalidRegex` for malformed and unsupported regexes,
  and the new `UnreachableRule` for unreachable rules (#897).
- **Deprecated:** `adze::field_tree::ParsedNode::from_reduction`, which marks
  every node as named (#897).
- **Deprecated:** `adze_tablegen::parser`, which is also hidden from the
  documentation. Its `Parser` was never finished and can't parse real grammars.
  Call the generated `parse` or `parse_document`. The module will be removed in
  a later pre-1.0 release (#897).
- Building a parse table takes about a third of the time and half the memory.
  Imported grammars may have more than 65,535 LR(1) states before equivalent
  ones are merged. At most 32,768 may remain for a packed table. Grammars with
  8,000 chained references take 9 s instead of 39 s (#876).

### Fixed
- `parse` returns an error when other text follows a complete value. It could
  drop that text and return the value, so `1 2` gave `1`. See the
  [upgrade guide](./docs/how-to/upgrade-a-parser.md#text-after-a-complete-value).
- A grammar name that can't be an identifier, such as `retry-policy`, is reported
  at the name. The macro used to panic, and only the build named the cause (#879).
- **Experimental:** `IncrementalGLRParser` no longer overflows on an edit that
  shifts the text by an extreme amount (#879).
- Precedence levels apply where a rule has an optional or repeated part. With an
  optional `not` before `in`, `a | b in c` was read as `(a | b) in c` even though
  `in` had the higher level (#876).
- With `glr`, `#[adze::prec_right]` keeps an optional or repeated ending with the
  inner rule, so the `else` in `if a then if b then c else d` belongs to the
  second `if` (#876).
- With `glr`, an imported grammar whose scanner gives a token without text, such
  as Bash, no longer needs gigabytes of memory for some valid files. The search
  for Tree-sitter's order read that token again and again. A 243 KB `ltmain.sh`
  took 5 GB and 8 seconds, and now takes 0.4 GB and under a second (#876).
- With `glr`, each reading of an ambiguous input in an imported grammar takes its
  own token, as in Tree-sitter. All readings had to share one, so most C++ files
  with templates and Bash tests such as `[ $x -gt 0 ]` were refused or got a
  different tree. Grammars written in Rust keep the shared token. See
  [Tokens shared by stacks](./docs/reference/parser-engine-ownership.md#tokens-shared-by-stacks)
  (#876).
- Imported grammars skip a byte order mark at the start of the text, as
  Tree-sitter does. Most of them refused such a file (#876).
- A keyword written as a pattern no longer matches the start of a longer word:
  `INSERT` is not read as `IN` followed by `SERT`. In Rust grammars with
  `#[adze::word]` this covers patterns for any letter case, such as `(?i)in`. In
  imported grammars it covers the patterns that Tree-sitter takes as keywords
  (#876).
- `#[adze::word]` on the field of a tuple variant or tuple struct, or on such a
  variant, takes effect. It was ignored, so a keyword could match the start of a
  longer name: `1 orb` parsed as `1 or b` (#876).
- A named pattern rule accepts named groups such as `(?P<id>a)`, as an inline
  pattern already did (#876).
- A field whose type is not a struct or enum of the grammar module is reported at
  that type, and so is a second `#[adze::language]` at the attribute (#876, #1128).
- An anchor or a repeated capture in a document query no longer stops at
  punctuation or a comment (#1191).
- Checked queries on imported grammars no longer miss matches when a field
  stands beside a one-element list, inside a hidden rule with other parts, or
  names an aliased supertype. `_` and quoted text no longer match tokens that
  Tree-sitter leaves out of the tree (#876).
- A query can name a comment inside a node, as in `(array (comment) @c)`. It
  was refused, and below a wildcard or an alias it matched nothing (#876).
- In imported grammars, a rule with one token no longer shares the reduction of an
  empty rule, which put the wrong number of parts into a node (#876).
- In imported grammars without conflicts, a field on a hidden rule no longer
  replaces the field of that rule's only child (#876).
- `adze doctor` checks the toolchain that the project selects. It used to report
  the one it inherited from `cargo run` or rustup (#1131).
- Parsers run on `wasm32-unknown-unknown` without a timeout. They used to trap
  because they read a clock that doesn't exist there (#1634).
- One syntax mistake now gives one error in grammars without conflicts. The
  parser used to report each character of an unexpected word and often lost
  the text after it. It now reports the whole word, keeps the statements
  around it, and completes unfinished input with missing nodes, so `1 +`
  gives a `Recovered` document instead of a `Failed` one. A missing required
  statement gives one error, and so do several unusable tokens in a row. A
  missing quote no longer hides the lines up to the next quote. See
  [one mistake, one error](./docs/reference/diagnostics-and-recovery.md#one-mistake-one-error).
  **Code that matches on error names must change:** `expected` lists `+`
  instead of `"+"` and `end of input` instead of `end` (#875).
- In grammars with free text tokens, such as template text, one stray token no
  longer gives an error that covers the rest of the file, and one mistake is no
  longer reported hundreds of times (#875).
- In a variant with a precedence, an operator of one or two bytes keeps its
  value and span when the variant has named fields. `op: String` was empty
  before. Its field name is now in the tree too (#864).
- Two optional fields with the same label around such an operator no longer
  swap: an absent first field stays empty (#864).
- With `glr`, a token from an external scanner no longer hides or ends the
  other readings of an ambiguous input, and white space of one reading no
  longer hides the scanner's token (#928).
- With `glr`, an `Option<Vec<T>>` field keeps its elements. It used to be
  `None` for every input (#864).
- With `glr` and an ambiguous grammar, every element of a list such as
  `Vec<Option<Item>>` keeps its contents. Elements after the first used to lose
  them without an error (#864).
- **Experimental:** a generated syntax handle can be cast on a node whose variant
  holds a non-empty `Vec` without a field label, when another variant has
  labelled fields. `cast` used to return `None` (#1061).
- **Experimental:** a generated syntax handle can be cast on a node whose only
  part is optional, such as `struct Head { word: Option<String> }`, and on the
  nodes that hold it. `cast` used to return `None` for every input (#1061).
- **Experimental:** a generated syntax handle can be cast on a node whose only
  part can be absent, such as `Head { word: Option<String> }`, and on the nodes
  that hold it. `cast` used to return `None` (#1061).
- `parse_document` accepts grammars with a `non_empty` list in an `Option`
  (#864).
- An absent `Option<Vec<T>>` no longer makes the other fields of its node
  unavailable to accessors, field views and queries (#864).
- An absent `#[repeat(non_empty = true)] Option<Vec<T>>` stays `None` when a
  later field has the same label. It used to be an empty list (#864).
- `#not-eq?` and `#not-match?` in queries now need every node under the capture
  to differ. They used to accept a match when only one did (#878).
- A query with an optional child before a repeated capture, such as
  `(array (null)? (_)+ @c)`, no longer misses the run after that child (#878).
- The `query_highlighting` example runs again. It shows that a quoted literal in
  a query matches an anonymous token and not a named one (#882).
- `document.ast()` no longer counts the space after a one-element list in the
  range of a `Spanned<Vec<T>>` with `trailing = true`. The range includes the
  final separator, also when the last element ends in an absent optional part
  (#864).
- `adze parse` on Windows no longer fails occasionally while its helper processes
  are exiting (#1066).
- Enum variants with a one-token struct or an optional token no longer refuse
  valid input when a sibling of the same length has that token (#864).
- A tuple struct or tuple variant whose only field is a list or optional field of
  tokens, such as `Words(Vec<String>)`, reads all of its tokens. It used to accept
  one token and give an empty list, and an absent `Option` was refused. Such a
  variant now has its own node in the tree (#864).
- An enum variant whose only field is a named list with a separator type of its own
  or an optional separator, such as
  `Digits { #[adze::delimited(Comma)] digits: Vec<Digit> }`, can be read. Every
  input used to fail with "Could not determine enum variant from tree structure".
  The Tree-sitter C backends failed with any separator (#864).
- `document.ast()` no longer counts the space after a one-element list in the span
  of a value that ends with the list (#864).
- An enum variant that holds only a `Vec` or `Option` no longer stops the build
  (#864).
- An enum variant whose only field is named and optional, such as
  `Words { words: Option<Vec<String>> }`, is accepted when the field is absent.
  The same goes for a list with optional elements. Such a variant now has its
  own node in the tree (#864).
- C backends: fields with raw names compile, and a variant with one named
  one-token field is recognised (#864).
- With `glr`, comments that an external scanner reads are in the tree, and a
  comment after an empty scanner token comes after it (#931).
- Imported grammars match Tree-sitter for line breaks before empty lines,
  whitespace before scanner tokens, keywords ranked by `word`, named tokens that
  match nothing, and tokens that begin with whitespace (#876).
- Importing a `grammar.js` file that throws, or that uses up a limit of the
  evaluator, stops with that error instead of building a parser from part of it
  (#876).
- Two leaves with the same pattern can begin different variants or types, as in
  `Number(digits)` and `Range(digits, "..", digits)`. Before, the parser refused
  every form but one (#876).
- With `glr`, a comment in the tree of an imported grammar no longer shows an
  alias that another form of the same rule gives to the child at its place
  (#876).
- `adze check` refuses repeated or conflicting `#[adze::leaf]` parameters,
  `#[adze::skip]` without a value and generic grammar types. It used to call them
  valid, and `cargo build` failed (#1130).
- Two `#[adze::skip]` attributes on one field are refused at the second one. The
  field used to take the value of the first without an error (#1130).
- Queries find every element of a repetition. Before, `(array (number) @n)`
  could stop at the first element. Queries and the Tree-sitter-shaped view
  (`ts_compat`) leave out hidden rules such as repetition helpers, supertypes
  and names with a leading underscore. Their children take their place and
  their field (#876).
- Ambiguous grammars read `>>` as two closing brackets where only `>` fits, so
  `List<List<T>> x;` parses beside a `>>` operator. Only a shorter operator is
  split this way. Keywords and line ends are still read alike by every reading
  (#928).
- With the `glr` feature, long right-recursive lists parse in linear time, and
  comments that belong to different readings no longer overlap in one tree
  (#858).
- Grammar definitions with a misspelled `#[adze::...]` attribute, an unusable
  `repeat` or `delimited` setting, an empty enum or a root that can never
  finish now stop generation at that line. Several were accepted before, and
  the setting was silently ignored. Bad grammar names, structs without
  fields, and `()` fields or unit variants without a leaf also report their
  line. See
  [Rust grammar source errors](./docs/reference/diagnostics-and-recovery.md#rust-grammar-source-errors)
  (#875).
- A field label that repeats the name of another field in the same struct or
  variant no longer replaces that field's rule. Both fields now keep their own
  matcher and value. If two declarations still need the same generated rule
  name with different content, the build stops with an error (#864).
- A root type named `source_file` now gives the same value from
  `document.ast()` as from `parse()`. It used to give an empty value, and an
  enum with that name failed (#864).
- Queries on nodes with thousands of children no longer take quadratic or cubic
  time, and `#match?` compiles its pattern once. A search that visits too many
  children stops with `QuerySchemaError::TooManyMatches`. When one pattern
  reaches a limit, the calls that cannot return an error keep the matches of the
  other patterns (#878).
- Grammars whose hidden rules refer to each other no longer take exponential
  time to build, and fields that such rules can repeat are marked `multiple`
  (#1061).
- Reporting the conflicts of a grammar with many operators no longer uses
  gigabytes of memory (#876).
- Importing a `grammar.js` file that needs too many symbols, rules or fields
  names the limit, the grammar and both counts. The importer accepts a grammar
  with exactly 65,535 symbols. Building a parser supports symbol IDs up to
  65,533 and returns a typed error above that (#985).
- External scanners that ask for their column no longer make long lines slow to
  parse (#931).
- With the Tree-sitter C backends, an enum variant with several parts and no
  token of its own, such as `Two(Name, Pair)`, now converts. It used to fail
  with "Could not determine enum variant" (#864).
- Grammar fields may write container types with a raw name, such as
  `r#Vec<Item>` or `r#Option<End>` (#1128).
- `adze check`, `build`, `stats`, `doc` and `parse` report Rust source nested
  more than 4,096 levels deep as an error with its position. They used to abort
  with a stack overflow at about 1,000 levels (#1130).
- `BinarySerializer` writes the full child count for nodes with 65,535 children
  or more. The count used to wrap at 65,536, so such trees did not read back
  (#879).
- `GrammarStats::is_ll1` and `is_lr1` are computed from the grammar, and
  `SymbolMetadata::is_fragile` keeps the token's mark (#897).
- An enum variant holding one literal, such as `Comma(#[adze::leaf(text = ",")] ())`,
  can share that literal with a list separator or a struct field. Such input
  used to fail with "Could not determine enum variant from tree structure".
- Precedence attributes now apply to rules whose operator is not their last
  token, such as `a[i]`, `f(x)` and `a ? b : c`. Regenerated parsers can
  group these differently. Check grammars that worked around the old
  grouping (#876).
- A declared level also applies when the operator is inside its own struct or
  enum. `Binary(Expr, Operator, Expr)` with `prec_left` used to group
  `a - b - c` from the right (#876).
- Generated builds warn when no level decides which operator takes a shared
  operand, and when a level is on a rule that is only one token. See
  [Choose a grouping](./docs/how-to/handle-precedence.md#choose-a-grouping) (#876).
- A rule without a level no longer takes one from another rule that uses the
  same token. The borrowed level settled conflicts between unrelated rules
  without a warning, and the parser then rejected valid input. If your grammar
  relied on it, `adze stats` now lists the conflict. Give both rules a level
  (#876).
- A list separated by a grammar type, such as `#[adze::delimited(Comma)]`, no
  longer returns each separator as an extra element. `a,b` used to give three
  elements, or run the element's converter on the comma (#876).
- Grammars whose rules can start with an empty symbol and then themselves, such
  as `S -> S S b | b S | <empty>`, parse instead of failing with "reduction
  cycle". An input with infinitely many parses is still refused, but no longer
  when only an unused rule is infinitely ambiguous (#858).
- `IncrementalGLRParser` builds and frees its forest without recursion, so long
  input no longer overflows the stack (#879).
- Named pattern rules accept `(?x)` patterns whose comments contain text such
  as `(?=` or `\1` (#876).
- Long lines no longer exhaust memory, time or the call stack. Reparsing with
  a previous tree stopped copying the subtree of every node, tree walkers for
  the pure-Rust runtime no longer recurse, and documents with many errors relate them to nodes in one
  pass. Printing an error past column 65,535 no longer panics. Query patterns
  nest at most 128 levels, match any number of siblings, and no longer double
  in size for each nested field. `parse_sexpr` and the JSON tree serializers accept
  1,024 levels and return an error for deeper input.
- Conflicted grammars parse much longer ambiguous input. The streaming GLR
  driver kept a separate stack for every parse and refused at 1,024, so a sum
  of nine operands without precedence failed. Equal stacks are now shared, and
  that sum parses up to about 180 operands. A document lists at most 1,024
  alternatives. Direct users of `Forest` can see fewer roots; see
  [API stability](./docs/status/API_STABILITY.md) (#858).
- `adze init` accounts for `--output` in its next steps and handles
  mixed-case and hyphenated project names. [`adze doctor`](./cli/README.md#inspecting-a-project)
  explains what to do when a new project has no lockfile (#1532, #1544).
- `adze parse` works when the grammar is in `src/lib.rs` and other modules
  refer to it with `crate::` paths. It used to stop with an unresolved import.
- [`adze build --watch`](./cli/README.md#generating-parsers) picks up edits to
  sibling modules. After the first successful build, a grammar error leaves
  the previous parser in place and the watcher running. `adze doc` follows
  Rust modules from the crate root (#1535, #1580).
- A precedence level above 32767 is now an error in the native generator. It
  used to wrap to a negative level and could reverse the grouping (#876).
- `adze parse` shows the cause of grammar and offline dependency errors
  when Cargo reports them. The
  [`--verbose` flag](./cli/README.md#command-reference) sends debug logs to
  standard error, keeping logs out of JSON output. An explicit `RUST_LOG`
  filter takes precedence (#1570, #1589).
- `adze_glr_core::glr_trace!` now resolves its own `debug_trace!` helper.
  Remove the `debug_trace` import if you needed it only for this macro
  (#1576).
- Long native lists preserve element order and spans without recursively
  traversing repetition helpers (#1474).
- **Ambiguity retention**: reduce/reduce and shift/reduce ambiguity retained in the streaming driver with deterministic document-JSON summaries (#954, #955, #959, #1021, #1037)
- **Repetition traversal**: exact aux-tail selection and atomic `try_normalize` accounting for nested `RepeatOne` (#1059, #1062, #1089, #1093)
- **Macro hygiene**: scoped `WithLeaf` rewrite and hygienic fallible bindings (#1086, #1091)
- **Delimited repetitions**: multi-element separator lists (for example `alpha, beta, gamma`) generate tables and extract exact items instead of being rejected at the first delimiter (#1095)
- A field named like a typed handle's constructor (`cast` or `try_cast`) no
  longer breaks the build. Its generated accessor has a numbered name, such as
  `cast_1()`. The field name in trees and queries is unchanged. When two names
  give the same typed handle name, the choice no longer depends on the order in
  which a grammar was assembled (#1165).
- **Nested grammar semantics**: nested grammar.js constructs keep their admitted semantics in conversion, and constructs that a converter does not support are rejected explicitly instead of being silently dropped (#1076)
- **ABI safety**: generated ABI construction rejects right-hand sides longer than the child-count limit instead of silently truncating them (#1077)
- `glr_query` predicates compare source text. They used to compare symbol
  IDs, so `#eq?` held for any two nodes of the same kind. Call
  `QueryCursor::matches_with_source`. `matches` has no source and now finds
  nothing for a pattern with a predicate. The parser also accepts `#not-eq?`,
  `#not-match?` and `#any-of?`, and refuses an invalid regex. A regex
  matches anywhere in the text, as in document queries (#876, #897).
- The `glr_query` parser accepts non-ASCII text. Error positions are byte offsets.
- A `glr_query` match no longer includes captures from branches the matcher tried
  and gave up on (#897).
- `GLRNode::parent`, `GLRNode::field_name` and `GLRTreeCursor::field_name`
  return the parent and field instead of always `None` (#897).
- `ConflictAnalyzer::analyze_table` counts the conflicts in the table instead
  of always reporting zero (#897).
- `adze_tablegen::LanguageBuilder::generate_language_code` emits a
  `language()` that returns the language instead of a null pointer. A grammar or table
  it cannot use becomes a `compile_error!` with the reason (#897).
- `adze-gen info --node-types` prints the generated node types (#897).
- `GLRParser::expected_symbols` lists the symbols the parser can act on. It used
  to list every token, so error messages called the rejected token expected.
  `ErrorReporter` positions count whitespace between tokens (#897).
- `#match?` accepts a verbose regex that ends in a comment, such as
  `(?x)foo # word` (#897).
- `Highlighter::highlight` returns disjoint ranges in source order. Nested
  captures could color text that nothing matched or lose the inner range (#897).
- `TreeWalker` ends the walk at `VisitorAction::Stop`, as documented and as
  `BreadthFirstWalker` does. It used to visit the remaining siblings. Return
  `SkipChildren` to skip one subtree (#897).
- `ConflictResolver` no longer reports one shift shared by several rules as a
  conflict, and prefers the higher static precedence between two reductions (#897).
- `validate_parse_table` reports repeated actions and reductions to rules that
  the table does not have (#897).
- `.parsetable` files hash the whole grammar, not only rule shapes, and flag
  external scanners only when the grammar has some (#897).
- Grammar and conflict diagrams show rule names instead of `rule_N`, and the
  dependency graph follows nested symbols (#897).
- **Bool leaf variants**: variant-level `#[adze::leaf(text = "true")]` variants extract by token kind instead of panicking during enum-variant determination (#1107)
- **Parse-error diagnostics**: GLR CSV parse errors report expected tokens and distinct multi-error diagnostics, and a trailing list delimiter is reported at the delimiter itself (#1097)
- **CLI build/init**: `adze build` works outside a Cargo build script (no undocumented `OUT_DIR` requirement), `adze-gen init` is retired and points users to `adze init`, and `adze parse` failures surface the runner's root cause instead of an opaque exit code (#1079, #1080, #1099)
- **Release tooling**: the xtask release-install dry run no longer overflows the Windows main-thread stack (#1098), and the QUICK_START guide's examples compile and are compile-tested (#1100)
- A grammar field typed `Vec<>`, or another container without an inner type,
  is reported with its location. Builds and `adze check` used to panic.
- Generated lexers no longer contain constant conditions. One made
  `cargo clippy` fail in crates with a token such as `//[^\r\n]*`.
- When C parser generation fails in a crate without a `pure-rust` feature
  and the pure-Rust parser was generated successfully, the build error shows
  the `Cargo.toml` lines that select it.
- The [mini-language example](./examples/comprehensive/README.md) builds
  from the checkout and parses its sample program.
- `adze-tool` now requires `unicode-normalization` 0.1.2 or later. It accepted
  0.1.0 and 0.1.1, which lack a function it calls, so a project whose lockfile
  held one of them could not build.

### Known limitations
- `GrammarJsConverter` and `build_parser_from_json` reject `ALIAS`. They keep dynamic precedence (`PREC_DYNAMIC`) on a whole rule and on members of a nested choice, and drop it elsewhere (#1076). `build_parser_from_grammar_js` supports both.
- A delimited `Vec<Option<T>>` refuses input whose first element is absent, such
  as `,1`. Later elements can be absent.
- A `Vec` without a separator refuses its input when its elements can be empty, as
  in `Vec<Option<T>>`.
- Valid input can be refused when two leaves with the same pattern can both come
  next and the later one is declared first. See
  [the stable surface](./docs/reference/known-limitations.md#stable-product-surface)
  (#876).
- Check the [Linux and Windows installation results](https://github.com/EffortlessMetrics/adze-swarm/issues/880)
  for the exact candidate. A local registry rehearsal only covers the tested revision.
- `validate_fields()` and `validate_children()` can report errors for valid
  documents, with `glr` when an optional part is used and with imported grammars.
  Parsing, trees and values are right (#863).
- The install from crates.io was checked on Linux only.

---

## [0.9.0]

Added parser and grammar test infrastructure, expanded the documentation, and
introduced advisory platform checks.

### Added
- **BDD scenario tests** for runtime crate using declarative test patterns
- **Property-based testing** with `proptest` for grammar and parser invariants
- **Mutation testing** setup with `cargo-mutants` for test-quality verification
- **Feature combination checks** for selected feature sets
- **Benchmark baselines** with `criterion` for parser and table-generation performance
- **Fuzz targets** for parser inputs, grammar construction, serialization, external scanners, stack pool, and concurrency
- **Golden test expansion** — additional reference grammars and hash-verified parse trees
- **Cross-crate integration tests** validating the full IR → GLR → tablegen → runtime pipeline
- **Book** covering grammar design, GLR parsing, external scanners, and the API
- **Cross-platform CI advisory jobs** for macOS and Windows alongside Linux verification
- **Publish order documentation** for crates.io release sequence
- **`.editorconfig` and VS Code settings** for consistent contributor experience

### Fixed
- Fixed Clippy and rustdoc warnings
- **Runtime compilation errors** fixed for edge-case feature combinations
- Updated parser diagnostics
- **Snapshot test assertions corrected** to match current parser output

### Changed
- Added WASM build checks
- **Workspace dependencies centralized** — 9 common deps lifted to `[workspace.dependencies]`
- **`cargo-deny` configuration** updated with current advisory database
- **CI workflow enhanced** with feature matrix covering default, `glr-core`, `incremental`, and `all-features`
- **Concurrency caps** standardized across CI and local testing (RUST_TEST_THREADS=2, RAYON_NUM_THREADS=4)

### Security
- Added safety comments to `unsafe` blocks and dependency checks with `cargo-audit`.

---

## [0.8.0] - 2026-02-22

**Focus**: Publishable baseline, documentation sync, and governance-as-code.

### Added
- **Governance-as-Code**: Integrated policy enforcement for backend selection (Pure-Rust vs GLR) and progress tracking via 25+ micro-crates in `crates/`.
- **Table Compression**: Optimized parse tables using Tree-sitter's format, achieving >10x reduction in binary size for large grammars.
- **Improved Macro Extraction**: Enhanced `Extract` trait for more robust typed AST construction from both LR(1) and GLR trees.
- **Standardized CI Lane**: Defined the "Supported Lane" (`just ci-supported`) ensuring core reliability across platforms.
- **Comprehensive Documentation**: Complete overhaul of all guides and READMEs to reflect the transition from `rust-sitter` to Adze.

### Changed
- **Project Rename**: Formally transitioned from `rust-sitter` to **Adze**.
- **MSRV**: Updated Minimum Supported Rust Version to **1.92** (Rust 2024 edition).
- **Default Backend**: Pure-Rust LR(1) is now the default and primary recommended path.

### Fixed
- **Precedence Disambiguation**: Corrected operator precedence conflicts in the GLR runtime.
- **EOF Handling**: Fixed proper end-of-input processing in the pure-Rust parser.
- **FFI Hardening**: Eliminated potential segmentation faults in the legacy C bridge.

---

## [0.7.0] - 2025-12-20

**Focus**: GLR Engine Completion and Ambiguity Handling.

### Added
- **GLR Fork/Merge**: Implementation of stack forking and merging (SPPF) for ambiguous grammars.
- **External Scanners**: Support for custom lexing logic in Rust (implemented for Python indentation).
- **Initial Query Support**: Basic Tree-sitter query pattern matching (`.scm` files).

---

## [0.6.1-beta] - 2025-01-22

### Fixed
- Fixed Accept action encoding (0x7FFF to 0xFFFF).
- Corrected decoder check order.
- Fixed token_count calculation to include EOF symbol.
- Added missing GOTO table entries to compressed parse tables.
