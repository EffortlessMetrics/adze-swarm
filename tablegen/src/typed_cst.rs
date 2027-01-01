#![cfg_attr(feature = "strict_docs", allow(missing_docs))]
//! Typed CST wrapper code generation.
//!
//! This module is an alpha generator target for Rust-native typed CST handles.
//! It emits wrappers over `AdzeDocument` node IDs and checked canonical field
//! projection. The syntax module is co-generated next to its native `LANGUAGE`
//! object; casts validate that immutable language binding before local IDs.

use adze_ir::{Grammar, Symbol, SymbolId, TokenPattern};
use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;
use std::collections::{BTreeMap, BTreeSet};

/// Generate typed CST wrapper code from grammar metadata.
pub struct TypedCstGenerator<'a> {
    grammar: &'a Grammar,
}

#[derive(Clone, Debug)]
struct WrapperSpec {
    declared_external: bool,
    ident: Ident,
    kind_name: String,
}

#[derive(Clone, Debug)]
struct FieldAccessor {
    method_ident: Ident,
    field_name: String,
    target_ident: Ident,
    target_id: SymbolId,
    multiple: bool,
}

impl<'a> TypedCstGenerator<'a> {
    /// Create a typed CST generator for one grammar.
    pub fn new(grammar: &'a Grammar) -> Self {
        Self { grammar }
    }

    /// Generate a `syntax` module containing typed CST wrappers.
    #[must_use]
    pub fn generate(&self) -> TokenStream {
        // Single derivation: field facts come from the canonical schema, and
        // wrapper retention follows the same facts (no locally re-derived
        // cardinality or target walk).
        let schema = crate::field_schema::field_semantics_for_grammar(self.grammar);
        let subtypes = self.concrete_subtypes(&schema);
        let specs = self.wrapper_specs(&schema, &subtypes);
        let accessors = self.field_accessors(&specs, &schema, &subtypes);
        let root_fn = self.root_constructor(&specs);

        // A getter constructs a handle directly from a projected target.
        // Check the producer's concrete requirements transitively on the
        // initial cast, including descendants whose getters never call cast.
        let concrete_guard = (!subtypes.is_empty() && !accessors.is_empty()).then(|| {
            let nominal = subtypes.keys().map(|symbol|symbol.0);
            let owners = schema.iter().map(|(id, fields)| {
                let id = id.0;
                let names = fields.keys();
                quote! { #id => &[#(#names),*], }
            });
            quote! {
                fn check_concrete_targets(root: NodeId, kind: u16, view: ::adze::document::FieldProjectionView<'_>) -> Result<(),FieldProjectionError> {
                    let mut checked = ::std::collections::BTreeSet::new();
                    let mut pending = vec![(root,kind,view)];
                    while let Some((node, kind, view)) = pending.pop() {
                        if !checked.insert(node) { continue; }
                        let fields: &[&str] = match kind {
                            #(#owners)*
                            _ => continue,
                        };
                        for name in fields {
                            for target in view.nodes(name) {
                                let kind = target.grammar_id()
                                    .ok_or(FieldProjectionError::Incomplete { node })?.0;
                                if matches!(kind, #(#nominal)|*) {
                                    return Err(FieldProjectionError::Incomplete { node });
                                }
                                pending.push((target.node_id(), kind, target.view()));
                            }
                        }
                    }
                    Ok(())
                }
            }
        });

        // Accessors are small and most callers use few of them. Inline functions
        // are compiled where they are used, so the rest cost no code
        // generation. rustc still checks every one, and a large grammar has
        // tens of thousands, so each only calls a shared lookup. No wrapper
        // can have a name with a leading underscore.
        let used = |multiple| {
            accessors
                .values()
                .flatten()
                .any(|accessor| accessor.multiple == multiple)
        };
        let field_handle = used(false).then(|| {
            quote! {
                fn field_handle<'doc, T: __FromTarget<'doc>>(
                    document: &'doc AdzeDocument,
                    view: &::adze::document::FieldProjectionView<'doc>,
                    field: &str,
                    kind: u16,
                ) -> Option<T> {
                    view.nodes(field)
                        .find(|target| target.grammar_id().map(|id| id.0) == Some(kind))
                        .map(|target| T::from_target(document, target))
                }
            }
        });
        let field_handles = used(true).then(|| {
            quote! {
                fn field_handles<'doc, T: __FromTarget<'doc>>(
                    document: &'doc AdzeDocument,
                    view: &::adze::document::FieldProjectionView<'doc>,
                    field: &str,
                    kind: u16,
                ) -> Vec<T> {
                    view.nodes(field)
                        .filter(|target| target.grammar_id().map(|id| id.0) == Some(kind))
                        .map(|target| T::from_target(document, target))
                        .collect()
                }
            }
        });
        let from_target = (used(false) || used(true)).then(|| {
            quote! {
                /// A handle for a field target whose kind was checked.
                trait __FromTarget<'doc>: ::core::marker::Sized {
                    fn from_target(
                        document: &'doc AdzeDocument,
                        target: ::adze::document::ProjectedTarget<'doc>,
                    ) -> Self;
                }
            }
        });
        let targets: BTreeSet<_> = accessors
            .values()
            .flatten()
            .map(|accessor| accessor.target_id)
            .collect();

        let wrappers = specs.iter().map(|(symbol_id, spec)| {
            let kind = symbol_id.0;
            let check_targets = concrete_guard.as_ref().map(|_| quote! {
                check_concrete_targets(id, #kind, projection)?;
            });
            let ident = &spec.ident;
            let required_fields: BTreeSet<_> = accessors.get(&spec.ident.to_string())
                .into_iter().flatten().map(|accessor| accessor.field_name.as_str()).collect();
            // Leaf handles still validate the checked view on cast, but
            // only owners with generated accessors need to retain it.
            let retains_projection = !required_fields.is_empty();
            let projection_field = retains_projection.then(|| quote! {
                projection: ::adze::document::FieldProjectionView<'doc>,
            });
            let checked_projection = if retains_projection {
                quote! {
                    let projection = document.field_projection_view(id, &[#(#required_fields),*])?;
                    #check_targets
                }
            } else {
                quote! { let _ = document.field_projection_view(id, &[])?; }
            };
            let cast_fields = if retains_projection {
                quote! { document, id, projection }
            } else {
                quote! { document, id }
            };
            let wrapper_accessors = accessors
                .get(&spec.ident.to_string())
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|accessor| {
                    let method_ident = accessor.method_ident;
                    let field_name = accessor.field_name;
                    let target_ident = accessor.target_ident;
                    let target_id = accessor.target_id.0;
                    // The name comes from the grammar, not from a constructor.
                    let lint = (method_ident == "new")
                        .then(|| quote! { #[allow(clippy::new_ret_no_self)] });
                    let (result, lookup) = if accessor.multiple {
                        (quote! { Vec }, quote! { field_handles })
                    } else {
                        (quote! { Option }, quote! { field_handle })
                    };
                    quote! {
                        #lint
                        #[inline]
                        pub fn #method_ident(&self) -> #result<#target_ident<'doc>> {
                            #lookup(self.document, &self.projection, #field_name, #target_id)
                        }
                    }
                });
            let from_target = targets.contains(symbol_id).then(|| {
                let projection = retains_projection.then(|| quote! { projection: target.view(), });
                quote! {
                    impl<'doc> __FromTarget<'doc> for #ident<'doc> {
                        #[inline]
                        fn from_target(
                            document: &'doc AdzeDocument,
                            target: ::adze::document::ProjectedTarget<'doc>,
                        ) -> Self {
                            Self { document, id: target.node_id(), #projection }
                        }
                    }
                }
            });

            quote! {
                #[derive(Clone, Copy, Debug)]
                pub struct #ident<'doc> {
                    document: &'doc AdzeDocument,
                    id: NodeId,
                    #projection_field
                }

                impl<'doc> #ident<'doc> {
                    #[inline]
                    pub fn cast(document: &'doc AdzeDocument, id: NodeId) -> Option<Self> {
                        Self::try_cast(document, id).ok().flatten()
                    }

                    #[inline]
                    pub fn try_cast(document: &'doc AdzeDocument, id: NodeId) -> Result<Option<Self>, FieldProjectionError> {
                        if !node_has_kind(document, id, #kind) { return Ok(None); }
                        #checked_projection
                        Ok(Some(Self { #cast_fields }))
                    }

                    #(#wrapper_accessors)*
                }

                impl<'doc> SyntaxNode<'doc> for #ident<'doc> {
                    #[inline]
                    fn document(&self) -> &'doc AdzeDocument {
                        self.document
                    }

                    #[inline]
                    fn node_id(&self) -> NodeId {
                        self.id
                    }
                }

                #from_target
            }
        });

        quote! {
            // Two underscores can meet in an accessor name, as after the field
            // `continue_`.
            #[allow(non_snake_case)]
            pub mod syntax {
                use ::adze::document::{AdzeDocument, NodeId, SyntaxNode, FieldProjectionError};

                #root_fn
                #concrete_guard

                #(#wrappers)*

                #from_target
                #field_handle
                #field_handles

                fn node_has_kind(document: &AdzeDocument, id: NodeId, expected: u16) -> bool {
                    ::adze::__private::document_matches_language(document, &super::LANGUAGE)
                        && document.tree().node(id).is_some_and(|node| node.grammar_id().0 == expected)
                }
            }
        }
    }

    fn root_constructor(&self, specs: &BTreeMap<SymbolId, WrapperSpec>) -> TokenStream {
        // A scanner ID may carry an unrelated rule label in handwritten IR.
        // Only a rule with this name can own the root constructor.
        let Some(spec) = self
            .grammar
            .all_rules()
            .filter_map(|rule| specs.get(&rule.lhs))
            .find(|spec| spec.kind_name == "source_file")
        else {
            return quote! {};
        };

        let root_ident = &spec.ident;
        quote! {
            pub fn source_file(document: &AdzeDocument) -> Option<#root_ident<'_>> {
                #root_ident::cast(document, document.tree().root_id())
            }
        }
    }

    /// Keep the nominal field types in the schema. A transitive subtype
    /// fact alone cannot establish which syntax node to expose. A complete
    /// set of one-child visible alternatives can, subject to the runtime's
    /// proof of each selected edge.
    fn concrete_subtypes(
        &self,
        schema: &BTreeMap<SymbolId, BTreeMap<String, crate::field_schema::FieldSemantics>>,
    ) -> BTreeMap<SymbolId, Vec<SymbolId>> {
        let referenced: BTreeSet<_> = schema
            .values()
            .flat_map(|fields| fields.values())
            .flat_map(|field| &field.targets)
            .filter_map(|target| match target {
                Symbol::NonTerminal(id) => Some(*id),
                _ => None,
            })
            .collect();
        let mut result = BTreeMap::new();
        for (id, children) in crate::field_schema::subtype_semantics_for_grammar(self.grammar) {
            if !referenced.contains(&id)
                || self
                    .grammar
                    .rule_names
                    .get(&id)
                    .is_none_or(|name| !name.starts_with('_'))
            {
                continue;
            }
            let Some(rules) = self.grammar.rules.get(&id) else {
                continue;
            };
            let mut direct = BTreeSet::new();
            if rules.len() == children.len()
                && rules.iter().all(|rule| {
                    let [child] = rule.rhs.as_slice() else {
                        return false;
                    };
                    // A hidden terminal can have a wrapper because another
                    // field targets it directly. That does not make it visible.
                    let (child_id, name) = match child {
                        Symbol::NonTerminal(id) => {
                            (*id, self.grammar.rule_names.get(id).map(String::as_str))
                        }
                        Symbol::Terminal(id) => {
                            (*id, self.grammar.tokens.get(id).map(|t| t.name.as_str()))
                        }
                        Symbol::External(id) => (
                            *id,
                            self.grammar
                                .externals
                                .iter()
                                .find(|external| external.symbol_id == *id)
                                .map(|external| external.kind_name(self.grammar)),
                        ),
                        _ => return false,
                    };
                    rule.fields.is_empty()
                        && children.contains(child)
                        && name.is_some_and(|n| !n.starts_with('_'))
                        && !self.grammar.supertypes.contains(&child_id)
                        && direct.insert(child_id)
                })
            {
                result.insert(id, direct.into_iter().collect());
            }
        }
        result
    }

    fn wrapper_specs(
        &self,
        schema: &BTreeMap<SymbolId, BTreeMap<String, crate::field_schema::FieldSemantics>>,
        subtypes: &BTreeMap<SymbolId, Vec<SymbolId>>,
    ) -> BTreeMap<SymbolId, WrapperSpec> {
        let mut specs = BTreeMap::new();
        // The module imports these names or takes them from the prelude.
        let mut used_idents: BTreeSet<String> = [
            "AdzeDocument",
            "FieldProjectionError",
            "NodeId",
            "Option",
            "Result",
            "SyntaxNode",
            "Vec",
        ]
        .map(str::to_owned)
        .into();
        let field_target_terminals = schema_field_terminals(schema);

        let scanner_kinds: BTreeMap<_, _> = self
            .grammar
            .externals
            .iter()
            .map(|external| (external.symbol_id, external.kind_name(self.grammar)))
            .collect();
        // When two names give one Rust identifier, the lowest symbol ID keeps
        // it, whatever order the grammar was assembled in.
        let labels: BTreeMap<_, _> = self.grammar.rule_names.iter().collect();
        for (symbol_id, label) in labels {
            let scanner = scanner_kinds.get(symbol_id).copied();
            let name = scanner.unwrap_or(label);
            if name.starts_with('_')
                || (scanner.is_none()
                    && self.grammar.rules.get(symbol_id).is_some_and(Vec::is_empty))
            {
                continue;
            }

            specs.insert(
                *symbol_id,
                WrapperSpec {
                    declared_external: false,
                    ident: unique_type_ident(name, "SyntaxNode", *symbol_id, &mut used_idents),
                    kind_name: name.to_owned(),
                },
            );
        }

        let tokens: BTreeMap<_, _> = self.grammar.tokens.iter().collect();
        for (symbol_id, token) in tokens {
            if token.name.starts_with('_') && !field_target_terminals.contains(symbol_id) {
                continue;
            }

            let kind_name = match &token.pattern {
                TokenPattern::String(text) if token.name == format!("\"{text}\"") => {
                    token.name.clone()
                }
                TokenPattern::String(text) => text.clone(),
                TokenPattern::Regex(_) => token.name.clone(),
            };

            specs.insert(
                *symbol_id,
                WrapperSpec {
                    declared_external: false,
                    ident: unique_type_ident(
                        &format!("{}_token", token.name),
                        "Token",
                        *symbol_id,
                        &mut used_idents,
                    ),
                    kind_name,
                },
            );
        }

        // External tokens can be declared without an entry in the ordinary
        // token table. Retain the ones needed by typed field accessors.
        let external_targets: BTreeSet<_> = schema
            .values()
            .flat_map(|fields| fields.values())
            .flat_map(|field| &field.targets)
            .filter_map(|symbol| match symbol {
                Symbol::External(id) => Some(*id),
                _ => None,
            })
            .collect();
        let subtype_ids: BTreeSet<_> = subtypes.values().flatten().copied().collect();
        let mut externals: Vec<_> = self
            .grammar
            .externals
            .iter()
            .filter(|external| {
                external_targets.contains(&external.symbol_id)
                    || subtype_ids.contains(&external.symbol_id)
            })
            .collect();
        // Preserve existing identities before assigning wrappers to
        // uppercase scanner-only declarations reached via a supertype.
        externals.sort_by_key(|external| {
            (
                !external_targets.contains(&external.symbol_id),
                external.symbol_id,
            )
        });
        for external in externals {
            let name = external.kind_name(self.grammar);
            specs
                .entry(external.symbol_id)
                .or_insert_with(|| WrapperSpec {
                    declared_external: true,
                    ident: unique_type_ident(
                        &format!("{name}_token"),
                        "Token",
                        external.symbol_id,
                        &mut used_idents,
                    ),
                    kind_name: name.to_owned(),
                });
        }

        specs
    }

    fn field_accessors(
        &self,
        specs: &BTreeMap<SymbolId, WrapperSpec>,
        schema: &BTreeMap<SymbolId, BTreeMap<String, crate::field_schema::FieldSemantics>>,
        subtypes: &BTreeMap<SymbolId, Vec<SymbolId>>,
    ) -> BTreeMap<String, Vec<FieldAccessor>> {
        let mut by_wrapper: BTreeMap<String, Vec<FieldAccessor>> = BTreeMap::new();
        let mut used_method_names: BTreeSet<(String, String)> = BTreeSet::new();

        let mut additions = Vec::new();
        let mut concrete = Vec::new();
        for (owner, fields) in schema {
            let Some(owner_spec) = specs.get(owner) else {
                continue;
            };
            let owner_name = owner_spec.ident.to_string();
            // A field cannot take a constructor's name.
            for name in CONSTRUCTORS {
                used_method_names.insert((owner_name.clone(), name.to_owned()));
            }
            // A name that needs a number must not take one that another field
            // already has, so `cast_1` is allocated before `cast`.
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(name, _)| {
                let base = snake_case_ident(name, "field");
                CONSTRUCTORS.contains(&base.as_str()) || is_unsanitized_keyword(&base)
            });
            for (field_name, semantics) in fields {
                let targets: Vec<_> = semantics
                    .targets
                    .iter()
                    .filter_map(|symbol| {
                        let id = match symbol {
                            Symbol::Terminal(id)
                            | Symbol::NonTerminal(id)
                            | Symbol::External(id) => *id,
                            _ => return None,
                        };
                        Some((id, specs.get(&id)?))
                    })
                    .collect();
                let previous_count = targets
                    .iter()
                    .filter(|(_, spec)| !spec.declared_external)
                    .count();
                for &(target_id, spec) in &targets {
                    let accessor = |method_ident| FieldAccessor {
                        method_ident,
                        field_name: field_name.clone(),
                        target_ident: spec.ident.clone(),
                        target_id,
                        multiple: semantics.multiple,
                    };
                    let qualified = format!("{field_name}_{}", spec.kind_name);
                    if !spec.declared_external {
                        let name = if previous_count == 1 {
                            field_name
                        } else {
                            &qualified
                        };
                        let base = snake_case_ident(name, "field");
                        // This name was never valid Rust, so no caller uses it.
                        if is_unsanitized_keyword(&base) {
                            used_method_names.insert((owner_name.clone(), base.clone()));
                        }
                        let method = unique_method_name(&owner_name, &base, &mut used_method_names);
                        by_wrapper
                            .entry(owner_name.clone())
                            .or_default()
                            .push(accessor(method));
                    }
                    if spec.declared_external || (previous_count == 1 && targets.len() > 1) {
                        let name = if targets.len() == 1 {
                            field_name
                        } else {
                            &qualified
                        };
                        additions.push((owner_name.clone(), accessor(method_ident(name, "field"))));
                    }
                }

                // A hidden supertype has no wrapper of its own. Provide a
                // typed view of each concrete alternative while keeping
                // the nominal supertype in the field schema. Projection
                // validates the selected path before any handle is built.
                let mut emitted: BTreeSet<_> = targets.iter().map(|(id, _)| *id).collect();
                for target in &semantics.targets {
                    let Symbol::NonTerminal(id) = target else {
                        continue;
                    };
                    if specs.contains_key(id) {
                        continue;
                    }
                    let Some(children) = subtypes.get(id) else {
                        continue;
                    };
                    for id in children {
                        let Some(spec) = specs.get(id) else { continue };
                        if !emitted.insert(*id) {
                            continue;
                        }
                        // Keep all-caps scanner declarations readable in
                        // these new accessors (INDENT becomes part_indent).
                        let name = if spec.declared_external
                            && !spec.kind_name.bytes().any(|c| c.is_ascii_lowercase())
                        {
                            format!("{field_name}_{}", spec.kind_name.to_ascii_lowercase())
                        } else {
                            format!("{field_name}_{}", spec.kind_name)
                        };
                        concrete.push((
                            owner_name.clone(),
                            FieldAccessor {
                                method_ident: method_ident(&name, "field"),
                                field_name: field_name.clone(),
                                target_ident: spec.ident.clone(),
                                target_id: *id,
                                multiple: semantics.multiple,
                            },
                        ));
                    }
                }
            }
        }

        // Allocate additions last so a new kind-qualified name cannot rename an
        // existing accessor on this owner, including after sanitization.
        for (owner, mut accessor) in additions.into_iter().chain(concrete) {
            let base = accessor.method_ident.to_string();
            if reserved_for_new_accessor(&base) {
                used_method_names.insert((owner.clone(), base.clone()));
            }
            accessor.method_ident = unique_method_name(&owner, &base, &mut used_method_names);
            by_wrapper.entry(owner).or_default().push(accessor);
        }
        by_wrapper
    }
}

/// Associated functions that every typed handle defines.
const CONSTRUCTORS: [&str; 2] = ["cast", "try_cast"];

/// Preserve method-call resolution on existing handles. Only newly emitted
/// accessors use this reservation; historical names have already been allocated.
fn reserved_for_new_accessor(name: &str) -> bool {
    matches!(
        name,
        // Inherent methods, derived traits and standard blanket implementations.
        "cast" | "try_cast" | "clone" | "clone_from" | "fmt" | "to_owned" | "clone_into"
        | "borrow" | "borrow_mut" | "from" | "into" | "try_from" | "try_into" | "type_id"
        // SyntaxNode methods (runtime/src/document.rs).
        | "document" | "node_id" | "node" | "kind_name" | "byte_range" | "point_range"
        | "text" | "child" | "child_edge" | "edge_by_field_name" | "child_by_field_name"
        | "parent_id" | "parent" | "child_count" | "child_index" | "next_sibling"
        | "prev_sibling" | "is_error" | "is_missing" | "has_error" | "ast"
    ) || is_unsanitized_keyword(name)
}

/// Strict and reserved Rust 2024 keywords beyond the legacy sanitizer.
fn is_unsanitized_keyword(name: &str) -> bool {
    matches!(
        name,
        "abstract"
            | "async"
            | "await"
            | "become"
            | "box"
            | "do"
            | "dyn"
            | "final"
            | "gen"
            | "macro"
            | "override"
            | "priv"
            | "try"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
    )
}

/// Claim a method name for one wrapper, disambiguating sanitization
/// collisions deterministically.
fn unique_method_name(owner: &str, base: &str, used: &mut BTreeSet<(String, String)>) -> Ident {
    if used.insert((owner.to_string(), base.to_string())) {
        return Ident::new(base, Span::call_site());
    }
    let mut counter = 0u32;
    loop {
        counter += 1;
        let candidate = format!("{base}_{counter}");
        if used.insert((owner.to_string(), candidate.clone())) {
            return Ident::new(&candidate, Span::call_site());
        }
    }
}

/// Terminal symbols admitted as field targets by the canonical schema.
///
/// Single derivation for hidden-token wrapper retention: a `_`-hidden token
/// keeps its wrapper exactly when the schema names it as a field target, so
/// retention agrees with node-types and accessor generation even after
/// normalization replaces wrappers with helper non-terminals.
fn schema_field_terminals(
    schema: &BTreeMap<SymbolId, BTreeMap<String, crate::field_schema::FieldSemantics>>,
) -> BTreeSet<SymbolId> {
    let mut terminals = BTreeSet::new();
    for fields in schema.values() {
        for semantics in fields.values() {
            for target in &semantics.targets {
                if let Symbol::Terminal(id) = target {
                    terminals.insert(*id);
                }
            }
        }
    }
    terminals
}

fn unique_type_ident(
    name: &str,
    fallback: &str,
    symbol_id: SymbolId,
    used: &mut BTreeSet<String>,
) -> Ident {
    let base = pascal_case_ident(name, fallback);
    let mut candidate = base.clone();
    if !used.insert(candidate.clone()) {
        candidate = format!("{base}Symbol{}", symbol_id.0);
        let mut collision = 1usize;
        while !used.insert(candidate.clone()) {
            candidate = format!("{base}Symbol{}_{collision}", symbol_id.0);
            collision += 1;
        }
    }

    Ident::new(&candidate, Span::call_site())
}

fn method_ident(name: &str, fallback: &str) -> Ident {
    Ident::new(&snake_case_ident(name, fallback), Span::call_site())
}

fn pascal_case_ident(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut at_word_start = true;

    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if at_word_start {
                out.push(ch.to_ascii_uppercase());
                at_word_start = false;
            } else {
                out.push(ch);
            }
        } else {
            at_word_start = true;
        }
    }

    if out.is_empty() {
        out.push_str(fallback);
    }

    if out
        .chars()
        .next()
        .map(|ch| ch.is_ascii_digit())
        .unwrap_or(true)
    {
        out.insert(0, 'N');
    }

    if is_reserved_ident(&out) {
        out.push_str("Node");
    }

    out
}

fn snake_case_ident(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut previous_was_separator = true;

    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && !previous_was_separator && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            previous_was_separator = false;
        } else if !previous_was_separator && !out.is_empty() {
            out.push('_');
            previous_was_separator = true;
        }
    }

    while out.ends_with('_') {
        out.pop();
    }

    if out.is_empty() {
        out.push_str(fallback);
    }

    if out
        .chars()
        .next()
        .map(|ch| ch.is_ascii_digit())
        .unwrap_or(true)
    {
        out.insert(0, '_');
    }

    if is_reserved_ident(&out) {
        out.push('_');
    }

    out
}

fn is_reserved_ident(ident: &str) -> bool {
    matches!(
        ident,
        "as" | "break"
            | "const"
            | "continue"
            | "crate"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{FieldId, ProductionId, Rule, Token};

    #[test]
    fn test_typed_cst_generator_emits_valid_arithmetic_wrapper_module() {
        let grammar = arithmetic_grammar();
        let generated = TypedCstGenerator::new(&grammar).generate();

        syn::parse2::<syn::File>(generated.clone())
            .expect("typed CST generator should emit valid Rust syntax");

        let code = generated.to_string();
        assert!(code.contains("pub mod syntax"));
        assert!(code.contains("pub struct SourceFile"));
        assert!(code.contains("pub struct Expression"));
        assert!(code.contains("pub struct MinusToken"));
        assert!(code.contains("pub struct NumberToken"));
        assert!(code.contains("pub fn source_file"));
    }

    #[test]
    fn test_typed_cst_generator_uniquifies_colliding_wrapper_names() {
        let grammar = duplicate_punctuation_token_grammar();
        let generated = TypedCstGenerator::new(&grammar).generate();

        syn::parse2::<syn::File>(generated.clone())
            .expect("duplicate token wrapper names should still emit valid Rust syntax");

        let code = generated.to_string();
        assert_eq!(code.matches("pub struct Token <").count(), 1);
        assert!(code.contains("pub struct TokenSymbol1"));
        assert!(code.contains("node_has_kind (document , id , 0u16)"));
        assert!(code.contains("node_has_kind (document , id , 1u16)"));
    }

    #[test]
    fn test_typed_cst_generator_projects_fields_through_checked_view() {
        let grammar = arithmetic_grammar();
        let generated = TypedCstGenerator::new(&grammar).generate().to_string();

        assert!(generated.contains("pub fn left"));
        assert!(generated.contains("pub fn operator"));
        assert!(generated.contains("pub fn right"));
        assert!(
            generated.contains("field_handle (self . document , & self . projection , \"left\" ,")
        );
        assert!(
            generated
                .contains("field_handle (self . document , & self . projection , \"operator\" ,")
        );
        assert!(
            generated.contains("field_handle (self . document , & self . projection , \"right\" ,")
        );
        assert!(generated.contains("-> Option < Expression <"));
        assert!(generated.contains("-> Option < MinusToken <"));
    }

    #[test]
    fn test_typed_cst_generator_keeps_hidden_tokens_when_they_are_field_targets() {
        let grammar = hidden_field_token_grammar();
        let generated = TypedCstGenerator::new(&grammar).generate().to_string();

        assert!(generated.contains("pub struct NumberToken"));
        assert!(generated.contains("pub fn left"));
        assert!(
            generated.contains("field_handle (self . document , & self . projection , \"left\" ,")
        );
        assert!(generated.contains("-> Option < NumberToken <"));
    }

    #[test]
    fn test_typed_cst_generator_casts_quoted_inline_string_field_targets() {
        let grammar = quoted_inline_string_field_grammar();
        let generated = TypedCstGenerator::new(&grammar).generate().to_string();

        assert!(generated.contains("pub fn operator"));
        assert!(
            generated
                .contains("field_handle (self . document , & self . projection , \"operator\" ,")
        );
        assert!(generated.contains("-> Option < Token <"));
        assert!(generated.contains("node_has_kind (document , id , 0u16)"));
    }

    /// One rule with a singular field of each given name.
    fn grammar_with_fields(names: &[&str]) -> Grammar {
        let mut grammar = Grammar::new("named_fields".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            Token {
                name: "number".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );
        grammar
            .rule_names
            .insert(SymbolId(2), "source_file".to_string());
        for (index, name) in (0u16..).zip(names) {
            grammar.fields.insert(FieldId(index), (*name).to_string());
        }
        grammar.add_rule(Rule {
            lhs: SymbolId(2),
            rhs: vec![Symbol::Terminal(SymbolId(1)); names.len()],
            precedence: None,
            associativity: None,
            fields: (0u16..)
                .zip(names)
                .map(|(index, _)| (FieldId(index), usize::from(index)))
                .collect(),
            production_id: ProductionId(0),
        });
        grammar
    }

    #[test]
    fn keyword_and_constructor_field_names_become_valid_accessors() {
        let numbered = ["async", "await", "box", "gen", "macro", "try"]
            .map(|word| (word, format!("{word}_1")));
        let suffixed =
            ["as", "for", "self", "type", "where"].map(|word| (word, format!("{word}_")));
        for (field, method) in numbered.into_iter().chain(suffixed) {
            let generated = TypedCstGenerator::new(&grammar_with_fields(&[field])).generate();
            let code = generated.to_string();
            assert!(
                code.contains(&format!("pub fn {method} (& self)")),
                "{code}"
            );
            syn::parse_str::<syn::File>(&code).unwrap_or_else(|error| panic!("{field}: {error}"));
        }
        // A wrapper already has constructors with these two names.
        let code = TypedCstGenerator::new(&grammar_with_fields(&["cast", "try_cast"]))
            .generate()
            .to_string();
        for name in ["cast", "try_cast"] {
            assert!(
                code.contains(&format!("pub fn {name}_1 (& self)")),
                "{code}"
            );
            assert!(!code.contains(&format!("pub fn {name} (& self)")), "{code}");
        }
    }

    #[test]
    fn a_numbered_accessor_leaves_existing_names_alone() {
        for name in ["cast", "try_cast", "async"] {
            let taken = format!("{name}_1");
            let code = TypedCstGenerator::new(&grammar_with_fields(&[name, &taken]))
                .generate()
                .to_string();
            for (method, field) in [(taken.clone(), taken.as_str()), (format!("{name}_2"), name)] {
                let (_, body) = code
                    .split_once(&format!("pub fn {method} (& self)"))
                    .unwrap_or_else(|| panic!("{method}: {code}"));
                // The first string in the body names the field it reads.
                assert_eq!(body.split('"').nth(1), Some(field), "{method}: {body}");
            }
        }
    }

    #[test]
    fn colliding_wrapper_names_do_not_depend_on_insertion_order() {
        let names = [(10, "foo_bar"), (11, "fooBar"), (12, "FooBar")];
        let generate = |order: [usize; 3]| {
            let mut grammar = Grammar::new("collision".to_string());
            for index in order {
                let (id, name) = names[index];
                grammar.rule_names.insert(SymbolId(id), name.to_string());
                grammar.tokens.insert(
                    SymbolId(id + 10),
                    Token {
                        name: name.to_string(),
                        pattern: TokenPattern::String(id.to_string()),
                        fragile: false,
                    },
                );
            }
            TypedCstGenerator::new(&grammar).generate().to_string()
        };
        let expected = generate([0, 1, 2]);
        for name in ["FooBar", "FooBarSymbol11", "FooBarSymbol12"] {
            assert!(expected.contains(&format!("pub struct {name} <")), "{name}");
        }
        assert_eq!(generate([2, 1, 0]), expected);
        assert_eq!(generate([1, 2, 0]), expected);
    }

    fn arithmetic_grammar() -> Grammar {
        let mut grammar = Grammar::new("arithmetic".to_string());

        let number = SymbolId(0);
        let minus = SymbolId(1);
        let source_file = SymbolId(2);
        let expression = SymbolId(3);

        grammar.tokens.insert(
            number,
            Token {
                name: "number".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            minus,
            Token {
                name: "minus".to_string(),
                pattern: TokenPattern::String("-".to_string()),
                fragile: false,
            },
        );

        grammar
            .rule_names
            .insert(source_file, "source_file".to_string());
        grammar
            .rule_names
            .insert(expression, "expression".to_string());

        grammar.fields.insert(FieldId(0), "left".to_string());
        grammar.fields.insert(FieldId(1), "operator".to_string());
        grammar.fields.insert(FieldId(2), "right".to_string());

        grammar.add_rule(Rule {
            lhs: source_file,
            rhs: vec![Symbol::NonTerminal(expression)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: expression,
            rhs: vec![
                Symbol::NonTerminal(expression),
                Symbol::Terminal(minus),
                Symbol::NonTerminal(expression),
            ],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0), (FieldId(1), 1), (FieldId(2), 2)],
            production_id: ProductionId(1),
        });
        grammar.add_rule(Rule {
            lhs: expression,
            rhs: vec![Symbol::Terminal(number)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(2),
        });

        grammar
    }

    fn repeat_grammar() -> Grammar {
        let mut grammar = Grammar::new("repeat_fixture".to_string());

        let number = SymbolId(1);
        let list = SymbolId(2);
        let source_file = SymbolId(3);

        grammar.tokens.insert(
            number,
            Token {
                name: "number".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );

        grammar
            .rule_names
            .insert(source_file, "source_file".to_string());
        grammar.rule_names.insert(list, "list".to_string());

        grammar.fields.insert(FieldId(0), "items".to_string());

        grammar.add_rule(Rule {
            lhs: source_file,
            rhs: vec![Symbol::NonTerminal(list)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: list,
            rhs: vec![Symbol::Repeat(Box::new(Symbol::Terminal(number)))],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(1),
        });

        grammar
    }

    fn choice_field_grammar() -> Grammar {
        let mut grammar = Grammar::new("choice_fixture".to_string());

        let num = SymbolId(1);
        let word = SymbolId(2);
        let pick = SymbolId(3);
        let source_file = SymbolId(4);

        for (id, name, pattern) in [
            (num, "num", TokenPattern::Regex(r"\d+".to_string())),
            (word, "word", TokenPattern::Regex(r"[a-z]+".to_string())),
        ] {
            grammar.tokens.insert(
                id,
                Token {
                    name: name.to_string(),
                    pattern,
                    fragile: false,
                },
            );
        }

        grammar
            .rule_names
            .insert(source_file, "source_file".to_string());
        grammar.rule_names.insert(pick, "pick".to_string());

        grammar.fields.insert(FieldId(0), "value".to_string());

        grammar.add_rule(Rule {
            lhs: source_file,
            rhs: vec![Symbol::NonTerminal(pick)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: pick,
            rhs: vec![Symbol::Choice(vec![
                Symbol::Terminal(num),
                Symbol::Terminal(word),
            ])],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(1),
        });

        grammar
    }

    #[test]
    fn test_typed_cst_repeated_field_generates_vec_accessor() {
        let grammar = repeat_grammar();
        let generated = TypedCstGenerator::new(&grammar).generate().to_string();

        // A repeated single-target field collects every child in order:
        // one Vec accessor, no single-child shortcut.
        assert!(
            generated.contains("pub fn items"),
            "items accessor must exist"
        );
        assert!(
            generated.contains("-> Vec <"),
            "repeated field must return a vector, not a single Option"
        );
        assert!(
            generated
                .contains("field_handles (self . document , & self . projection , \"items\" ,"),
            "repeated accessor must consume the shared checked projection"
        );
    }

    #[test]
    fn test_field_named_after_a_keyword_generates_a_valid_accessor() {
        for keyword in ["do", "try", "async", "yield", "while"] {
            let mut grammar = repeat_grammar();
            for name in grammar.fields.values_mut() {
                *name = keyword.into();
            }
            let generated = TypedCstGenerator::new(&grammar).generate();
            syn::parse2::<syn::File>(generated)
                .unwrap_or_else(|error| panic!("field `{keyword}`: {error}"));
        }
    }

    #[test]
    fn test_typed_cst_multi_target_field_generates_per_target_accessors() {
        let grammar = choice_field_grammar();
        let generated = TypedCstGenerator::new(&grammar).generate().to_string();

        // Every admitted target kind gets its own accessor.
        assert!(
            generated.contains("pub fn value_num"),
            "num accessor must exist"
        );
        assert!(
            generated.contains("pub fn value_word"),
            "word accessor must exist"
        );
        assert!(
            !generated.contains("pub fn value("),
            "no bare first-type accessor may remain for a multi-target field"
        );
    }

    #[test]
    fn subtype_additions_cannot_rename_existing_field_accessors() {
        let mut grammar = choice_field_grammar();
        let pick = SymbolId(3);
        grammar.rule_names.insert(pick, "_pick".into());
        grammar.supertypes.push(pick);
        grammar.fields.insert(FieldId(1), "value_num".into());
        let owner = &mut grammar.rules.get_mut(&SymbolId(4)).unwrap()[0];
        owner.rhs.push(Symbol::Terminal(SymbolId(2)));
        owner.fields.extend([(FieldId(0), 0), (FieldId(1), 1)]);
        let number = &mut grammar.rules.get_mut(&pick).unwrap()[0];
        number.fields.clear();
        number.rhs = vec![Symbol::Terminal(SymbolId(1))];
        let mut word = number.clone();
        word.rhs = vec![Symbol::Terminal(SymbolId(2))];
        word.production_id = ProductionId(2);
        grammar.add_rule(word);

        let generated = TypedCstGenerator::new(&grammar).generate().to_string();
        assert!(generated.contains("pub fn value_num (& self) -> Option < WordToken"));
        assert!(generated.contains("pub fn value_num_1 (& self) -> Option < NumToken"));
        assert!(generated.contains("pub fn value_word (& self) -> Option < WordToken"));

        // The same subtype set under a compound rule cannot establish
        // which child the syntax handle should identify.
        grammar.rules.get_mut(&pick).unwrap()[0]
            .rhs
            .push(Symbol::Terminal(SymbolId(2)));
        let generated = TypedCstGenerator::new(&grammar).generate().to_string();
        assert!(generated.contains("pub fn value_num (& self) -> Option < WordToken"));
        assert!(!generated.contains("pub fn value_num_1"));
        assert!(!generated.contains("pub fn value_word"));
    }

    #[test]
    fn a_wrapper_kept_for_another_field_does_not_make_a_terminal_visible() {
        let mut grammar = choice_field_grammar();
        let pick = SymbolId(3);
        grammar.rule_names.insert(pick, "_pick".into());
        grammar.supertypes.push(pick);
        grammar.tokens.get_mut(&SymbolId(2)).unwrap().name = "_private".into();
        grammar.fields.insert(FieldId(1), "tail".into());
        let source = &mut grammar.rules.get_mut(&SymbolId(4)).unwrap()[0];
        source.rhs.push(Symbol::Terminal(SymbolId(2)));
        source.fields.extend([(FieldId(0), 0), (FieldId(1), 1)]);
        let number = &mut grammar.rules.get_mut(&pick).unwrap()[0];
        number.fields.clear();
        number.rhs = vec![Symbol::Terminal(SymbolId(1))];
        let mut hidden = number.clone();
        hidden.rhs = vec![Symbol::Terminal(SymbolId(2))];
        hidden.production_id = ProductionId(2);
        grammar.add_rule(hidden);

        let generated = TypedCstGenerator::new(&grammar).generate().to_string();
        assert!(generated.contains("pub fn tail"));
        assert!(!generated.contains("pub fn value_num"));
        assert!(!generated.contains("pub fn value_private"));
    }

    #[test]
    fn test_typed_cst_keeps_declared_external_field_targets() {
        let mut grammar = repeat_grammar();
        let indent = SymbolId(4);
        grammar.externals.push(adze_ir::ExternalToken {
            name: "indent".into(),
            symbol_id: indent,
        });
        let list_rule = &mut grammar.rules.get_mut(&SymbolId(2)).unwrap()[0];
        list_rule.rhs.push(Symbol::External(indent));
        list_rule.fields.push((FieldId(0), 1));

        let generated = TypedCstGenerator::new(&grammar).generate().to_string();
        assert!(generated.contains("pub fn items (& self) -> Vec < NumberToken"));
        assert!(generated.contains("pub fn items_number (& self) -> Vec < NumberToken"));
        assert!(generated.contains("pub fn items_indent (& self) -> Vec < IndentToken"));
        assert!(generated.contains("node_has_kind (document , id , 4u16)"));
    }

    #[test]
    fn new_external_accessor_respects_existing_field_names() {
        let mut grammar = repeat_grammar();
        let indent = SymbolId(4);
        grammar.externals.push(adze_ir::ExternalToken {
            name: "indent".into(),
            symbol_id: indent,
        });
        grammar.fields.insert(FieldId(1), "items_indent".into());
        let rule = &mut grammar.rules.get_mut(&SymbolId(2)).unwrap()[0];
        rule.rhs
            .extend([Symbol::External(indent), Symbol::Terminal(SymbolId(1))]);
        rule.fields.extend([(FieldId(0), 1), (FieldId(1), 2)]);
        let generated = TypedCstGenerator::new(&grammar).generate().to_string();
        assert!(generated.contains("pub fn items_indent (& self) -> Option < NumberToken"));
        assert!(generated.contains("pub fn items_indent_1 (& self) -> Vec < IndentToken"));
    }

    fn duplicate_punctuation_token_grammar() -> Grammar {
        let mut grammar = Grammar::new("duplicate_punctuation_tokens".to_string());

        let plus = SymbolId(0);
        let minus = SymbolId(1);
        let source_file = SymbolId(2);

        grammar.tokens.insert(
            plus,
            Token {
                name: "+".to_string(),
                pattern: TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );
        grammar.tokens.insert(
            minus,
            Token {
                name: "-".to_string(),
                pattern: TokenPattern::String("-".to_string()),
                fragile: false,
            },
        );
        grammar
            .rule_names
            .insert(source_file, "source_file".to_string());

        grammar.add_rule(Rule {
            lhs: source_file,
            rhs: vec![Symbol::Terminal(plus)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });

        grammar
    }

    fn hidden_field_token_grammar() -> Grammar {
        let mut grammar = Grammar::new("hidden_field_token".to_string());

        let number = SymbolId(0);
        let source_file = SymbolId(1);
        let pair = SymbolId(2);

        grammar.tokens.insert(
            number,
            Token {
                name: "_number".to_string(),
                pattern: TokenPattern::Regex(r"\d+".to_string()),
                fragile: false,
            },
        );

        grammar
            .rule_names
            .insert(source_file, "source_file".to_string());
        grammar.rule_names.insert(pair, "pair".to_string());
        grammar.fields.insert(FieldId(0), "left".to_string());

        grammar.add_rule(Rule {
            lhs: source_file,
            rhs: vec![Symbol::NonTerminal(pair)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: pair,
            rhs: vec![Symbol::Terminal(number)],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(1),
        });

        grammar
    }

    fn quoted_inline_string_field_grammar() -> Grammar {
        let mut grammar = Grammar::new("quoted_inline_string_field".to_string());

        let plus = SymbolId(0);
        let source_file = SymbolId(1);
        let expression = SymbolId(2);

        grammar.tokens.insert(
            plus,
            Token {
                name: "\"+\"".to_string(),
                pattern: TokenPattern::String("+".to_string()),
                fragile: false,
            },
        );

        grammar
            .rule_names
            .insert(source_file, "source_file".to_string());
        grammar
            .rule_names
            .insert(expression, "expression".to_string());
        grammar.fields.insert(FieldId(0), "operator".to_string());

        grammar.add_rule(Rule {
            lhs: source_file,
            rhs: vec![Symbol::NonTerminal(expression)],
            precedence: None,
            associativity: None,
            fields: vec![],
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: expression,
            rhs: vec![Symbol::Terminal(plus)],
            precedence: None,
            associativity: None,
            fields: vec![(FieldId(0), 0)],
            production_id: ProductionId(1),
        });

        grammar
    }
}
