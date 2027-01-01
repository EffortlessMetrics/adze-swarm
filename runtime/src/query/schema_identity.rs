//! Execution-time schema binding for compiled queries (#1464).
//!
//! A query is compiled against one grammar, but until #1464 nothing recorded
//! that binding. Executing a query against a different schema could miss
//! matches or select unrelated nodes with the same numeric IDs.
//!
//! [`QuerySchemaIdentity`] is the recorded binding. The query compiler
//! attaches the identity of its source schema (and the kind name
//! of every symbol its patterns reference), and the document-backed checked
//! entries on [`QueryMatcher`](super::matcher_v2::QueryMatcher) compare that
//! binding with the identity a document's language reports before matching.
//!
//! Both sides project the same canonical, *name-keyed* schema surface, so a
//! renumbered but otherwise identical schema stays comparable: the digest is
//! over kind and field names, never over raw symbol ids. The per-pattern kind
//! binding then catches the id-space change on its own, with a named error.
//!
//! Covered by the identity:
//!
//! - the grammar/language name;
//! - the declared field-name table;
//! - canonical field facts (owner, field, required, multiple, target kinds);
//! - canonical unfielded child facts (owner, required, multiple, targets);
//! - resolved subtype targets.
//!
//! Not covered (and therefore not claimed): per-kind flags such as
//! named/visible/extra/terminal, token patterns, precedence, and parser
//! tables. Those are not part of the query-visible schema surface this binding
//! verifies.

use super::ast::{NodeTest, PatternChild, PatternNode, Query};
use crate::document::LanguageMetadata;
use adze_ir::{Grammar, Symbol, SymbolId};
use std::collections::BTreeMap;

/// Opaque identity of the language schema a query was compiled against.
///
/// The identity compares a language name with a digest of the canonical
/// query-visible schema facts. Both halves must agree before a document-backed
/// checked match will run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuerySchemaIdentity {
    language: String,
    digest: u64,
}

impl QuerySchemaIdentity {
    /// Return the language name recorded from the source schema.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// Return the opaque digest of the canonical schema facts.
    ///
    /// This is a comparison token, not a stable wire format. Compare two
    /// identities instead of persisting or interpreting the value.
    pub fn digest(&self) -> u64 {
        self.digest
    }

    /// Compute the identity of a grammar's canonical query-visible schema.
    ///
    /// [`super::compile_query`] calls this on every compiled query. Callers
    /// that build a query through [`QueryParser`](super::parser::QueryParser)
    /// directly can record the same binding themselves.
    pub fn of_grammar(grammar: &Grammar) -> Self {
        let facts = CanonicalFacts::of_grammar(grammar);
        let digest = facts.digest();
        Self {
            language: facts.language,
            digest,
        }
    }

    /// Compute the identity a document's language reports.
    ///
    /// Returns `None` when the language transports no canonical facts
    /// (`crate::document::FieldSchemaAvailability::Unavailable`). Absence is not
    /// evidence that the schema differs, so a schema-bound entry refuses
    /// instead of guessing.
    pub fn of_language(language: &LanguageMetadata) -> Option<Self> {
        let facts = CanonicalFacts::of_language(language)?;
        let digest = facts.digest();
        Some(Self {
            language: facts.language,
            digest,
        })
    }
}

/// Structured refusal from schema-bound document matching.
///
/// No variant means "the pattern did not match". All but
/// [`TooManyMatches`](Self::TooManyMatches) mean "this query/document pair was
/// not verified". A caller can therefore separate a refusal from a
/// genuine empty result without inspecting capture lists.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum QuerySchemaError {
    /// The query carries no schema identity, so the binding cannot be checked.
    #[error(
        "query has no recorded schema identity; compile it with `compile_query` before schema-bound matching"
    )]
    UnboundQuery,
    /// The document's language transports no canonical facts to verify against.
    #[error(
        "canonical schema facts are unavailable for document language {language:?}, so schema-bound matching cannot be verified"
    )]
    SchemaUnavailable {
        /// Language name recorded on the document.
        language: String,
    },
    /// The query was compiled against a different language.
    #[error(
        "query was compiled against language {query:?} but the document's language is {document:?}"
    )]
    LanguageMismatch {
        /// Language name recorded on the query.
        query: String,
        /// Language name recorded on the document.
        document: String,
    },
    /// Same language name, different canonical schema facts.
    #[error("query and document language {language:?} disagree on canonical schema facts")]
    SchemaMismatch {
        /// Language name shared by the query and the document.
        language: String,
    },
    /// A pattern symbol the document's language does not declare at all.
    #[error(
        "query pattern references node kind {name:?}, which the document's language does not declare"
    )]
    UnknownKind {
        /// Kind name recorded at compile time.
        name: String,
    },
    /// The document's language binds the pattern symbol to another kind.
    #[error(
        "query pattern binds symbol {symbol:?} to node kind {expected:?}, but the document's language binds it to {actual:?}"
    )]
    KindMismatch {
        /// Symbol id recorded in the pattern.
        symbol: SymbolId,
        /// Kind name recorded at compile time.
        expected: String,
        /// Kind name the document's language reports for the same symbol id.
        actual: String,
    },
    /// The pair was verified, but the pattern fits in too many ways to list.
    ///
    /// A pattern that captures several children matches every combination of
    /// them. Use fields or anchors, or capture fewer children.
    #[error(
        "query pattern has too many ways to match (stopped after {limit} captured or visited nodes); use fields, anchors or fewer children"
    )]
    TooManyMatches {
        /// The limit that was reached: captured nodes in the matches after the
        /// first one of each pattern and node, captured nodes in dropped
        /// shorter forms, or visits to child nodes.
        limit: usize,
    },
}

/// Canonical kind name for a grammar symbol.
///
/// Rule names win over token names (mirroring compile-time diagnostics), and a
/// symbol with neither keeps its numeric identity so the projection stays
/// total. The document side uses the same fallback.
pub(crate) fn kind_name(grammar: &Grammar, symbol: SymbolId) -> String {
    grammar
        .rule_names
        .get(&symbol)
        .cloned()
        .or_else(|| grammar.tokens.get(&symbol).map(|token| token.name.clone()))
        .unwrap_or_else(|| format!("symbol_{}", symbol.0))
}

/// Record a query's schema binding after it has been parsed.
pub(super) fn bind_query(
    query: &mut Query,
    identity: QuerySchemaIdentity,
    name: impl Fn(SymbolId) -> String,
) {
    query.schema_identity = Some(identity);
    let mut kind_names = BTreeMap::new();
    let mut record = |id| {
        kind_names.entry(id).or_insert_with(|| name(id));
    };
    for pattern in &query.patterns {
        collect_kinds(&pattern.root, &mut record);
    }
    // Resolved subtypes are compared by symbol id during matching, so their
    // names are part of the id-space binding too.
    for (supertype, targets) in &query.subtype_targets {
        record(*supertype);
        for target in targets {
            record(*target);
        }
    }
    query.kind_names = kind_names;
}

fn collect_kinds(node: &PatternNode, record: &mut impl FnMut(SymbolId)) {
    let mut below = node.children.as_slice();
    match &node.test {
        NodeTest::Kind => record(node.symbol),
        NodeTest::OneOf(branches) => below = branches,
        NodeTest::AnyNamed
        | NodeTest::Any
        | NodeTest::Token(_)
        | NodeTest::Error
        | NodeTest::Siblings => {}
    }
    if let Some(supertype) = node.supertype {
        record(supertype);
    }
    for child in below {
        match child {
            PatternChild::Node(child) => collect_kinds(child, record),
            PatternChild::Field { node, .. } => collect_kinds(node, record),
            PatternChild::Token(_) | PatternChild::Anchor => {}
        }
    }
}

/// Name-keyed canonical schema projection shared by both sides.
struct CanonicalFacts {
    language: String,
    field_names: Vec<String>,
    fields: Vec<FieldFact>,
    children: Vec<ChildFact>,
    subtypes: Vec<SubtypeFact>,
}

struct FieldFact {
    owner: String,
    name: String,
    required: bool,
    multiple: bool,
    targets: Vec<String>,
}

struct ChildFact {
    owner: String,
    required: bool,
    multiple: bool,
    targets: Vec<String>,
}

struct SubtypeFact {
    supertype: String,
    targets: Vec<String>,
}

impl CanonicalFacts {
    fn of_grammar(grammar: &Grammar) -> Self {
        let mut field_names: Vec<String> = grammar.fields.values().cloned().collect();
        sorted_unique(&mut field_names);

        let mut fields = Vec::new();
        for (owner, owner_fields) in
            adze_tablegen::field_schema::field_semantics_for_grammar(grammar)
        {
            let owner_name = kind_name(grammar, owner);
            for (name, facts) in owner_fields {
                fields.push(FieldFact {
                    owner: owner_name.clone(),
                    name,
                    required: facts.required,
                    multiple: facts.multiple,
                    targets: grammar_target_names(grammar, &facts.targets),
                });
            }
        }

        let mut children = Vec::new();
        for (owner, facts) in adze_tablegen::field_schema::child_semantics_for_grammar(grammar) {
            children.push(ChildFact {
                owner: kind_name(grammar, owner),
                required: facts.required,
                multiple: facts.multiple,
                targets: grammar_target_names(grammar, &facts.targets),
            });
        }

        let mut subtypes = Vec::new();
        for (supertype, targets) in
            adze_tablegen::field_schema::subtype_semantics_for_grammar(grammar)
        {
            subtypes.push(SubtypeFact {
                supertype: kind_name(grammar, supertype),
                targets: grammar_target_names(grammar, &targets),
            });
        }

        Self::canonicalize(
            grammar.name.clone(),
            field_names,
            fields,
            children,
            subtypes,
        )
    }

    fn of_language(language: &LanguageMetadata) -> Option<Self> {
        if language.field_schema_availability()
            == crate::document::FieldSchemaAvailability::Unavailable
        {
            return None;
        }

        let mut field_names: Vec<String> = language.fields().to_vec();
        sorted_unique(&mut field_names);

        // Compare the physical field table above independently of the
        // canonical owner grants. Complete IR can preserve the latter
        // when the analysis table has no field slots at all.
        let mut fields = Vec::new();
        for kind in language.symbols() {
            let owner = kind.symbol_id();
            for (name, facts) in language.query_owner_fields(owner) {
                fields.push(FieldFact {
                    owner: kind.name().to_string(),
                    name: name.to_owned(),
                    required: facts.required,
                    multiple: facts.multiple,
                    targets: document_target_names(language, &facts.target_kinds),
                });
            }
        }

        let mut children = Vec::new();
        let mut subtypes = Vec::new();
        for kind in language.symbols() {
            let owner = kind.symbol_id();
            if let Some(facts) = language.child_semantics(owner) {
                children.push(ChildFact {
                    owner: kind.name().to_string(),
                    required: facts.required,
                    multiple: facts.multiple,
                    targets: document_target_names(language, &facts.target_kinds),
                });
            }
            let targets = language.subtypes(owner);
            if !targets.is_empty() {
                subtypes.push(SubtypeFact {
                    supertype: kind.name().to_string(),
                    targets: document_target_names(language, targets),
                });
            }
        }

        Some(Self::canonicalize(
            language.name().to_string(),
            field_names,
            fields,
            children,
            subtypes,
        ))
    }

    /// Sort every vector so both projections produce identical bytes.
    fn canonicalize(
        language: String,
        field_names: Vec<String>,
        mut fields: Vec<FieldFact>,
        mut children: Vec<ChildFact>,
        mut subtypes: Vec<SubtypeFact>,
    ) -> Self {
        fields.sort_by(|left, right| {
            (left.owner.as_str(), left.name.as_str())
                .cmp(&(right.owner.as_str(), right.name.as_str()))
        });
        children.sort_by(|left, right| left.owner.cmp(&right.owner));
        subtypes.sort_by(|left, right| left.supertype.cmp(&right.supertype));
        Self {
            language,
            field_names,
            fields,
            children,
            subtypes,
        }
    }

    fn digest(&self) -> u64 {
        let mut digest = Fnv1a::new();
        digest.tag(0);
        digest.str(&self.language);
        for name in &self.field_names {
            digest.tag(1);
            digest.str(name);
        }
        for fact in &self.fields {
            digest.tag(2);
            digest.str(&fact.owner);
            digest.str(&fact.name);
            digest.flag(fact.required);
            digest.flag(fact.multiple);
            digest.count(fact.targets.len());
            for target in &fact.targets {
                digest.str(target);
            }
        }
        for fact in &self.children {
            digest.tag(3);
            digest.str(&fact.owner);
            digest.flag(fact.required);
            digest.flag(fact.multiple);
            digest.count(fact.targets.len());
            for target in &fact.targets {
                digest.str(target);
            }
        }
        for fact in &self.subtypes {
            digest.tag(4);
            digest.str(&fact.supertype);
            digest.count(fact.targets.len());
            for target in &fact.targets {
                digest.str(target);
            }
        }
        digest.finish()
    }
}

fn sorted_unique(values: &mut Vec<String>) {
    values.sort();
    values.dedup();
}

fn grammar_target_names(grammar: &Grammar, targets: &[Symbol]) -> Vec<String> {
    let mut names: Vec<String> = targets
        .iter()
        .filter_map(|target| match target {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
                Some(kind_name(grammar, *id))
            }
            _ => None,
        })
        .collect();
    sorted_unique(&mut names);
    names
}

fn document_target_names(language: &LanguageMetadata, targets: &[SymbolId]) -> Vec<String> {
    let mut names: Vec<String> = targets
        .iter()
        .map(|target| {
            language
                .symbol_name(*target)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("symbol_{}", target.0))
        })
        .collect();
    sorted_unique(&mut names);
    names
}

/// Deterministic 64-bit FNV-1a over a length-prefixed canonical encoding.
struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn tag(&mut self, tag: u8) {
        self.bytes(&[tag]);
    }

    fn flag(&mut self, flag: bool) {
        self.bytes(&[u8::from(flag)]);
    }

    fn count(&mut self, count: usize) {
        self.bytes(&(count as u64).to_le_bytes());
    }

    fn str(&mut self, value: &str) {
        self.count(value.len());
        self.bytes(value.as_bytes());
    }

    fn finish(self) -> u64 {
        self.0
    }
}
