# Generated canonical field metadata

The native `TSLanguage` parsing ABI does not contain enough information to
recover canonical field targets or cardinality. Alias sequences and decoded
production placeholders are not substitutes for the complete grammar.

The pure Rust generator emits `LANGUAGE_DESCRIPTOR` beside `LANGUAGE`. Its
`GeneratedFieldSchemaV1` contains the owner, field name, required/multiple facts
and public grammar target IDs produced by
`adze_tablegen::field_schema::field_semantics_for_grammar` while the prepared
complete grammar is available. This is a transport projection of that authority,
not another field analysis. The native ABI layout is unchanged.

The descriptor carries its own format version and canonical semantic revision.
Neither number is the native ABI version or a whole-grammar fingerprint. Before
parsing, the descriptor-aware entry checks that the schema belongs to the exact
native language object, that public-symbol and field-name table snapshots agree,
and that facts reference known owners, fields and targets without duplicate
owner/field entries. As with parsing itself, native pointers must obey the
existing immutable static `TSLanguage` table contract. Validation is metadata
pairing, not validation of pointers fabricated by unsafe code.

The same sidecar also transports canonical non-field child facts
(`GeneratedChildFact`: owner, required/multiple, leaf targets from
`child_semantics_for_grammar`) and resolved supertype facts
(`GeneratedSubtypeFact`: supertype and its subtype targets from
`subtype_semantics_for_grammar`). `GeneratedLanguageDescriptor::validate`
rejects unknown, empty, duplicate, or self-referential child/subtype facts.
`LanguageMetadata::checked_child_semantics`, `subtypes`, and `is_subtype_of`
expose them, and `AdzeDocument::validate_children()` validates every
unfielded, non-extra child edge against them. Generated and explicit
complete-IR construction agree because both project the same tablegen
authority; only ABI-only documents (no sidecar) return
`ChildValidationError::SchemaUnavailable` from `validate_children`.

With `glr`, a tree can keep a hidden rule as a node, such as the helper of an
optional part. The schema has no entry for such a helper. Its children, and the
fields on them, count for the node around it, in `validate_fields` as well.
The same holds for a supertype, with or without `glr`: its subtypes and fields
count for the node that holds the supertype. A supertype can also be an anonymous
token. A node that needs one then passes without a named child. A hidden rule that
an alias shows counts as one child, whose kind is not checked.

Generated `parse_document` binds its descriptor automatically. Both deterministic
LR and GLR document construction receive the same validated schema source,
including documents containing diagnostics or synthetic failure roots. Consumers
can inspect `LanguageMetadata::field_schema_availability()` and use
`checked_field_semantics(owner, field)` to distinguish an absent grant from
unavailable canonical metadata. The compatibility `field_semantics` accessor
returns `None` for either case.

Callers that supply only a native language through `__private::parse_document`
or the raw streaming materialization helper get `Unavailable` schema metadata.
Their field-name table remains usable for traversal. `validate_fields` returns
`FieldValidationError::SchemaUnavailable`, even if the selected tree has no
field-bearing edges. It must not infer a negative field grant or successful
validation from absent canonical facts. Explicit complete-IR document
construction continues to obtain facts from the canonical authority; callers
supplying IR are responsible for its completeness.

This first transport slice proves the actual generated Pair grammar's owner 4,
left target 5 and right target 6, both required and singular, and a generated
conflicted grammar dispatched through streaming GLR. It also checks descriptor
identity, table mismatch rejection, and available/unavailable metadata on clean
and error documents. It does not change the canonical analyzer's treatment of
optional/repeated/mixed alternatives or aliases, add target/cardinality checking
to the owner-grant validator, or qualify the remaining #1165 feature matrix.
The `ts_compat` adapter gets the canonical schema from
`Language::from_generated`. A language built from a raw `TSLanguage` with
`Language::from_ts_language` still has none.

`GeneratedLanguageDescriptor::validate` exposes structured
`GeneratedSchemaError` failures. The current private document entry retains its
existing `Result<AdzeDocument, Vec<ParseError>>` compatibility signature and
encodes descriptor rejection as `UnexpectedToken` at 0..0. That error describes
metadata setup, not an offending input token; callers needing the exact failure
class should validate the descriptor directly. A dedicated parser setup error
channel remains diagnostic-class work under #875/#1165.

## Bounded node-scoped strict validation

`AdzeDocument::validate_fields_strict_at(owner)` validates one selected owner
through the same producer program and runtime observation index used by checked
typed-CST handles. It does not recursively validate every field-owning descendant
or change the legacy grant-only `validate_fields()` operation.

The bounded strict operation reports `WrongTarget` with the actual offending
document-local NodeId and grammar identity, `MissingRequired`, or `TooMany` with
all actual occurrence NodeIds in source order. Correct grants alone do not certify
a positional path: mismatched unfielded slots or field tags remain incomplete.
Recovered owners remain incomplete. Explicit producer Optional transitions retain
present/absent meaning without descendant search or helper-name inference.

Generated Rust constructors also account for a retained optional helper
on a named field. In the streaming Python fixture, `def hello(): pass;`
followed by a newline selects the semicolon at bytes 17..18. The helper
occupies the second slot of `InlineSuite` and its child carries the
`_trailing_semicolon` field. Direct parsing and document extraction both
return `Some(())`. Without the semicolon they return `None`. This selection
requires the matching generated language, owner, slot, helper, target and
inner field edge. It leaves the physical tree intact.

Decimal labels on named fields follow this rule even when the number
matches the semantic position. Tuple constructors still select siblings by
position. For a named vector the field edge instead belongs to the outer
carrier. A present carrier must point to the single unfielded entry
declared by the revision 5 vector program. The entry supplies the list
elements and their individual byte spans. This keeps a list such as
`a,b` from becoming a single string and confines a conversion error
in `1,256` to the bytes of `256`. An empty list retains its original span.

## How the selected alternative determines field values

The field schema describes all alternatives. The generated projection
describes how to find the actual values on the selected tree. For example,
if both a number and a word can supply `Payload.value`, the schema lists both
targets. For the input `42`, the projection must return only the selected
number. When an admitted alternative omits an optional field, the result
is an empty collection.

`LANGUAGE_DESCRIPTOR_V2` pairs the schema with the projection. The projection
uses format version 1 and a separate interpretation revision.

| Revision | What the program can describe |
| --- | --- |
| 1 | Positional optional fields |
| 2 | Direct field observations on admitted owners without optional transitions |
| 3 | Repeated fields with zero, one or several targets in source order |
| 4 | Separate right-hand sides and bindings per alternative, explicit hidden-helper steps and optimized repeat entries |
| 5 | Generated vector fields, including the nonempty base, recursive tail, token separator and optional entry |

For a multi-alternative owner, the runtime matches prepared symbol identities
against the selected children. Exactly one alternative must match, where
alternatives with the same symbols and fields, such as two that differ only in
an alias, count as one. A missing or ambiguous match gives `Incomplete`. An owner without a usable program gives
`Unavailable`, even when field facts exist. Hidden steps must identify the
helper and slot explicitly. An arbitrary search through descendants could
select a sibling with the same field name.

A slot without a field can hold an optional helper, for example the list in
the tuple variant `Items((), Vec<Word>, ())`. The projection then also lists the
helper's own two rules, one empty and one with the present symbol. The
tree can hold that symbol in place of the helper. The same holds for any hidden
rule with an alternative of one symbol without a field, such as a repetition
with one element, and for a chain of such rules. The runtime accepts this only
when no alternative matches the children exactly.

A type whose only part can be absent has an alternative without slots. The
projection lists it with an empty `rhs`, and a node without children selects
it. A rule that puts an empty symbol beside other symbols stays unsupported.

## Fields declared through hidden supertypes

For a field such as `part: _value` with `_value → number | name`, the
node-types field and `checked_field_semantics` retain the declared target
`_value`. Use `language.subtypes` to enumerate its kinds. Regenerate the
Rust bindings to obtain `part_number()` and `part_name()`. On input
`123!` only the first accessor returns a node. Its ID is the same one
captured by both `(source_file part: (number @v))` and
`(source_file part: (_value @v))`. On a repeated field the accessors
return vectors filtered by kind. Use `field_projection_view` for all
occurrences in source order. Existing accessor names are assigned first.
A colliding new name receives a numeric suffix. A scanner declaration
such as `INDENT` contributes a `part_indent()` accessor, even when it has
no independent grammar rule. Accessing the numeric sibling does not
invoke a scanner. This shape check provides no scanner callback support.

The [generated consumer](../../tool/tests/fixtures/native_dense_actions/visibility.rs)
checks two ways the engines represent the same value. LR can omit the
hidden node. Streaming GLR can retain both the declared wrapper and its
supertype. The raw tree preserves those differences. Selecting a concrete
child requires one unfielded, visible child per supertype alternative
and the exact set of recorded subtypes. The field projection follows only
recorded slots. If a unary alternative is missing or disagrees with the
declared subtypes, a checked cast can fail even when the parser
consumed the entire input. Use `try_cast` to distinguish this condition
from a different root kind. This contract uses the alternative identities
in projection revision four or later. It provides no general traversal
through arbitrary nested supertypes or compound productions. For a
compound declaration such as `_value → number name`, the original
field refers to that whole node. Fields on its siblings remain usable
whether or not the selected alternative contains `_value`. The query
examples above use named alternatives.

With an additional hidden rule such as `_value → _inner` and
`_inner → number name`, the LR tree can keep only the `_inner` node.
There is no `_value` handle to return and the two children do not
denote a single concrete subtype. Strict projection returns `Incomplete`
for that selection. Streaming GLR retains the nominal edge in this
fixture. Both engines accept the alternative that omits the field.
The consumer exercises named and literal pairs. Only the declared
production identities include both, since child metadata excludes
anonymous literals.

An unrelated hidden helper can have the same leaves as the original
alternative. If the selected edge and all document facts agree, a
document can retain its nominal projection. A generated cast that
promises concrete accessors also checks that the projection delivered
concrete nodes, including fields reached through other handles. When
direct and elided alternatives overlap in LR, complete field labels
can distinguish them. Ambiguous unlabelled choices remain incomplete.
Regenerate the descriptor and bindings together.

## Reading generated list and enum fields

A `Vec<Payload>` annotated with `#[adze::field("item")]` generates a
`List::item()` accessor returning `Vec<Payload<'doc>>` in source order.
Update callers that expected an optional `ListItemVecContents` wrapper
to iterate over the returned vector. The accessor returns an empty
vector for an absent field. Use `#[adze::repeat(non_empty = true)]`
to require at least one element.

An accessor has the name of its field in snake case. Some names are not
available: `type` and other keywords the generator always renamed end in an
underscore (`type_()`). Later keywords such as `async`, `gen` or `try` and the
constructor names `cast` and `try_cast` are numbered (`async_1()`). The field
name in the tree and in queries never changes.

The `NODE_TYPES.json` file that a build writes is the canonical inventory. It
lists every rule, every visible pattern or external token and every literal
once. `StaticLanguageGenerator::generate_node_types()` has the same named rows
in declaration order and leaves the literals out.

The same field facts drive node-types, generated accessors and document
metadata.

This example uses the annotated grammar in
`example/src/fielded_cardinality_contract.rs`.

```rust
use adze::document::SyntaxNode;
use adze_example::fielded_cardinality_contract::grammar;

let document = grammar::parse_document("(1)[7]{8,x}").unwrap();
let root = grammar::syntax::source_file(&document).unwrap();
let body = grammar::syntax::Document::try_cast(
    &document,
    root.child(0).unwrap().node_id(),
).unwrap().unwrap();
let items = body.list().unwrap().item();
assert_eq!(items[0].value_d().unwrap().text(), Some("8"));
assert_eq!(items[1].value_a_z().unwrap().text(), Some("x"));
assert_eq!(items[1].byte_range(), Some(9..10));
```

A single inlined enum field keeps its declared label, including a name such
as `V_1`. When alternatives bind the same label to different kinds, the
generated accessors return a value only for the selected kind.

Two named alternatives can bind `value` to the same regex and use different
Rust conversions. In that case the field targets the selected declaration's
wrapper. Its child is the matched token. Both `parse` and `document.ast()`
use the wrapper identity, so an overflow in a selected `u8` conversion
remains an error even if a sibling's string conversion would succeed.
The same rule applies when a literal such as `_/[0-9]+/` has the same
displayed kind as a regex token. Distinct token IDs alone cannot tell
the generated single-field extractor which conversion to call.

A named list variant extracts the list from its generated container
and projects the individual elements in source order. Before stripping any
optional wrapper, the extractor checks the selected owner, field and
container against the co-generated projection program. An empty list uses
the optional identity recorded for that declaration. Importing a blank
rule with a similar name grants no typed list conversion. Keep the parser
and its generated extraction code together when regenerating a grammar.

Revision 5 applies to generated programs with a recorded vector declaration.
The generator records the element field and item and delimiter identities
in `adze_vector` on the container rule. It verifies that declaration against
the prepared grammar before restoring the repeat for schema analysis.
A repeat paired with a transparent transition identifies the element site
in the nonempty base or delimiter pair. An optional transition may surround
that entry. The interpreter validates each step against the selected nodes
before exposing concrete elements as direct field edges. It retains
delimiters and whitespace as unfielded children. The AST extractor uses
the recorded groups to supply one constructor slot per Rust field.

When storing an expanded grammar as JSON, keep the `adze_vector` metadata
and use `adze_tool::pure_rust_builder::build_parser_from_json` to regenerate
the parser. Reconstructing the physical IR alone loses that declaration.
An imported rule with the same spelling or shape has no implicit grant.
Only mandatory token separators are admitted. A list with
`trailing = true` records that too. Its container then has a second form
that ends in the separator, which stays an unfielded child. A grammar type
used as a separator keeps its original container.
Nullable elements such as `Vec<Option<T>>` retain their separate physical
representation, including zero-width `None` occurrences. Bare native
tables and facts-only descriptors keep the physical container. Programs
without a vector transition use their existing revision. Use
`try_cast` or `field_projection_view` to distinguish a valid empty list
from an unavailable or incomplete projection.

## Importing a field declaration

In a plain `grammar.js` rule, `prec.left(1, field("item", $.word))`
binds `item` to the physical child at position zero. A surrounding
sequence can place that child at a later position. A repeat can contribute
more than one occurrence. Two direct labels on one child, such as
`field("outer", field("inner", $.word))`, are unsupported. A precedence
annotation, choice, repetition, optional wrapper or single-child sequence
between the two labels does not introduce a separate owner. Give the
inner binding its own named rule if the tree needs both owners.

For multi-child sequences the importer retains distinct explicit
wrappers only when their terminal is used exclusively at the same
position in otherwise identical alternatives. It counts uses across
the grammar, including nested and named rules. Another use, field
binding or precedence keeps the shared terminal inline. For example, two ranked
alternatives for `x:a` and a third for `x:b` all shift the colon before
the parser decides between them. The completed rules carry the field
and precedence. The shared `x` has no extra wrapper node in that case.
This also applies to static precedence on a single child. For example,
if two `v` arms bind the same literal at ranks 2 and 3 and an `other`
arm binds it at rank 1, the completed rule at rank 3 selects `v`.
An early wrapper reduction would lose that decision. The rightmost
terminal of a longer ranked sequence can participate in the same decision.

For unranked generated single-field variants, the Rust producer compares
the field label and displayed token kind within the enum. If both match,
it normally emits each variant's lexical wrapper as a one-child syntax
sequence. A designated word stays lexical in the emitted grammar. The pure
Rust converter retains its wrapper at the choice. For C generation, arms
that reduce the same terminal directly share a conflict declaration,
including any competing direct tuple or referenced leaf. Distinct
matchers can have the same displayed name without a conflict.
This preserves the wrapper as the discriminant for typed extraction even
when other fields elsewhere use the same literal at different ranks.
The selected wrapper covers the token's bytes and contains the token.
Retaining two alternatives does not resolve a genuinely ambiguous input.
A plain repetition of a fielded item contributes the named field without
also granting unfielded children for the same positions.

For generated lists without a delimiter, revision 5 records the element
name on the first item. The recursive alternative appends the next item
without another physical label. The builder checks the declared container,
element name and item symbol against the original `REPEAT1` and its
prepared rules. A plain imported repetition keeps its own field bindings.
It cannot claim the generated vector projection by matching a rule name.

Field names iterate in lexical order. Look up a field by its ID instead
of using the iteration position. Distinct syntax rules can share one
production record when their ordered field IDs and child positions agree.
For exhaustion, the Rust converter returns a downcastable
`adze_tool::grammar_js::converter::FieldSpaceExhausted` for field names
or `adze_ir::GrammarError` for symbols, rule IDs and metadata slots.
The importer reserves symbol zero for EOF. Downstream tables and scanners
also have their own limits.

## Upgrading generated parsers

Update `adze` and the build dependency `adze-tool` together. Rebuild the
consumer so its `adze_tool::build_parsers` invocation regenerates the parser
and descriptor from the same grammar. If you check generated Rust into source
control, regenerate and replace both artifacts together. Keep the previous
pair together if you roll back.

The native parsing ABI is unchanged. The Rust struct literals in older
generated source must be regenerated. For manually constructed test fixtures,
move the old `rhs` and `fields` into a `GeneratedOwnerAlternative` in
`GeneratedOwnerProjection.alternatives`. Set
`GeneratedFieldOccurrence.transparent` to `None` for a direct binding.
Previously valid revision numbers remain accepted for programs representable
in their revision. Changing the number alone cannot restore lost metadata.

Run these checks from the repository root to verify the transport, selection
and generated accessors.

```sh
cargo test --locked -p adze --features pure-rust \
  --test generated_schema_transport --test field_projection_multi_alternative \
  --test generated_repeat_carrier_entry --test fielded_cardinality_generated
cargo test --locked -p adze-tool --lib -- pure_rust_builder::vector_fields::
cargo test --locked -p adze-macro --test pattern_leaf_native -- --nocapture
cargo test --locked -p adze-tablegen --test typed_cst_schema_consumer
```

Strict validation is node-scoped. The generated cardinality fixture checks
the original field labels, element identities and source spans as well as
typed extraction. Broader alias support, nested nullable occurrences and
whole-document strict validation remain separate questions.
