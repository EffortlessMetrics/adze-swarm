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
ABI-only compatibility adapters need a future explicit descriptor-aware entry
before they can claim canonical schema availability.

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

For a multi-alternative owner, the runtime matches prepared symbol identities
against the selected children. Exactly one alternative must match. A missing
or ambiguous match gives `Incomplete`. An owner without a usable program gives
`Unavailable`, even when field facts exist. Hidden steps must identify the
helper and slot explicitly. An arbitrary search through descendants could
select a sibling with the same field name.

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
  --test generated_repeat_carrier_entry
cargo test --locked -p adze-tablegen --test typed_cst_schema_consumer
```

Strict validation is node-scoped. Some annotated enum fields and list
wrappers still lack the complete source-to-selected-edge mapping. The
explicit controls in `fielded_cardinality_generated` track those cases
under #1467 and #1061. Alias and whole-document strict validation remain
separate questions.
