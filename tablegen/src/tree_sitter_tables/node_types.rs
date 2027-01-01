use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;

use thiserror::Error;

use crate::tree_sitter_tables::strpool::StrPool;

use super::{
    grammars::{LexicalGrammar, SyntaxGrammar, VariableType},
    lookup::{InternalError, InternalResult, Lookup, try_retain},
    rules::{Alias, AliasMap, Symbol, SymbolType},
    strpool::StrId,
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ChildType {
    Normal(Symbol),
    Aliased(Alias),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FieldInfo {
    pub(crate) quantity: ChildQuantity,
    pub(crate) types: Vec<ChildType>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct VariableInfo {
    pub(crate) fields: FxHashMap<StrId, FieldInfo>,
    pub(crate) children: FieldInfo,
    pub(crate) children_without_fields: FieldInfo,
    pub(crate) has_multi_step_production: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChildQuantity {
    exists: bool,
    required: bool,
    multiple: bool,
}

impl Default for ChildQuantity {
    fn default() -> Self {
        Self::one()
    }
}

impl ChildQuantity {
    #[must_use]
    const fn zero() -> Self {
        Self {
            exists: false,
            required: false,
            multiple: false,
        }
    }

    #[must_use]
    const fn one() -> Self {
        Self {
            exists: true,
            required: true,
            multiple: false,
        }
    }

    const fn append(&mut self, other: Self) {
        if other.exists {
            if self.exists || other.multiple {
                self.multiple = true;
            }
            if other.required {
                self.required = true;
            }
            self.exists = true;
        }
    }

    const fn union(&mut self, other: Self) -> bool {
        let mut result = false;
        if !self.exists && other.exists {
            result = true;
            self.exists = true;
        }
        if self.required && !other.required {
            result = true;
            self.required = false;
        }
        if !self.multiple && other.multiple {
            result = true;
            self.multiple = true;
        }
        result
    }
}

pub(crate) type VariableInfoResult<T> = Result<T, VariableInfoError>;

#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum VariableInfoError {
    #[error(transparent)]
    InvalidSupertype(InvalidSupertypeError),
    #[error("Named alias `{0}` conflicts with a supertype of the same name.")]
    SupertypeAliasCollision(String),
    #[error(transparent)]
    Internal(#[from] InternalError),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) struct InvalidSupertypeError {
    supertype: String,
    child: Option<String>,
}

impl std::fmt::Display for InvalidSupertypeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let supertype = &self.supertype;
        write!(
            f,
            "Supertypes must have a single visible child, but `{supertype}` can have multiple."
        )?;

        if let Some(child) = &self.child {
            write!(
                f,
                " The hidden child `{child}` can expand into multiple nodes. Consider making `{child}` visible."
            )?;
        }

        Ok(())
    }
}

/// Compute a summary of the public-facing structure of each variable in the
/// grammar. Each variable in the grammar corresponds to a distinct public-facing
/// node type.
///
/// The information collected about each node type `N` is:
/// 1. `child_types` - The types of visible children that can appear within `N`.
/// 2. `fields` - The fields that `N` can have. Data regarding each field:
///    * `types` - The types of visible children the field can contain.
///    * `optional` - Do `N` nodes always have this field?
///    * `multiple` - Can `N` nodes have multiple children for this field?
/// 3. `children_without_fields` - The *other* named children of `N` that are not associated with
///    fields. Data regarding these children:
///    * `types` - The types of named children with no field.
///    * `optional` - Do `N` nodes always have at least one named child with no field?
///    * `multiple` - Can `N` nodes have multiple named children with no field?
///
/// Each summary must account for some indirect factors:
/// 1. hidden nodes. When a parent node `N` has a hidden child `C`, the visible children of `C`
///    *appear* to be direct children of `N`.
/// 2. aliases. If a parent node type `M` is aliased as some other type `N`, then nodes which
///    *appear* to have type `N` may have internal structure based on `M`.
pub(crate) fn get_variable_info(
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
    default_aliases: &AliasMap,
    str_pool: &StrPool,
) -> VariableInfoResult<Vec<VariableInfo>> {
    validate_supertype_aliases(syntax_grammar, default_aliases, str_pool)?;
    let mut result =
        compute_variable_info_fixed_point(syntax_grammar, lexical_grammar, default_aliases)?;
    validate_supertype_structure(
        &result,
        syntax_grammar,
        lexical_grammar,
        default_aliases,
        str_pool,
    )?;
    strip_hidden_child_types(&mut result, syntax_grammar, lexical_grammar)?;
    Ok(result)
}

/// Reject aliases that have the same public identity as a canonical supertype.
/// The node-types schema cannot represent one identity as both an abstract supertype
/// and a concrete aliased node.
fn validate_supertype_aliases(
    syntax_grammar: &SyntaxGrammar,
    default_aliases: &AliasMap,
    str_pool: &StrPool,
) -> VariableInfoResult<()> {
    let aliases_by_symbol = get_aliases_by_symbol(syntax_grammar, default_aliases)?;
    for supertype_symbol in &syntax_grammar.supertype_symbols {
        let supertype = syntax_grammar.variable(supertype_symbol.index)?;
        let collision = Alias {
            value: supertype.name,
            is_named: true,
        };
        if aliases_by_symbol
            .values()
            .any(|aliases| aliases.contains(&Some(collision)))
        {
            return Err(VariableInfoError::SupertypeAliasCollision(
                str_pool.resolve(supertype.name).to_string(),
            ));
        }
    }

    Ok(())
}

/// Iteratively compute variable info for every syntax variable until a fixed
/// point is reached. Each variable's summary can depend on the summaries of
/// other hidden variables, and variables can have mutually recursive structure,
/// so we loop until no more changes occur.
fn compute_variable_info_fixed_point(
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
    default_aliases: &AliasMap,
) -> InternalResult<Vec<VariableInfo>> {
    let mut did_change = true;
    let mut all_initialized = false;
    let mut result = vec![VariableInfo::default(); syntax_grammar.variables.len()];
    while did_change {
        did_change = false;

        for i in 0..syntax_grammar.variables.len() {
            let mut variable_info = result.at(i, "rule")?.clone();

            // Examine each of the variable's productions. The variable's child types can be
            // immediately combined across all productions, but the child quantities must be
            // recorded separately for each production.
            for production in syntax_grammar.variable_productions(i)? {
                let production = production?;
                let mut production_field_quantities = FxHashMap::default();
                let mut production_children_quantity = ChildQuantity::zero();
                let mut production_children_without_fields_quantity = ChildQuantity::zero();
                let mut production_has_uninitialized_invisible_children = false;

                if production.steps.len() > 1 {
                    variable_info.has_multi_step_production = true;
                }

                for step in production.steps {
                    let child_symbol = step.symbol();
                    let child_type = step.child_type(default_aliases);
                    let child_variable_type =
                        variable_type_for_child_type(&child_type, syntax_grammar, lexical_grammar)?;

                    let child_is_hidden = child_variable_type < VariableType::Anonymous
                        && !syntax_grammar.supertype_symbols.contains(&child_symbol);

                    // Maintain the set of all child types for this variable, and the quantity of
                    // visible children in this production.
                    did_change |=
                        extend_sorted(&mut variable_info.children.types, Some(&child_type));
                    if !child_is_hidden {
                        production_children_quantity.append(ChildQuantity::one());
                    }

                    // Maintain the set of child types associated with each field, and the quantity
                    // of children associated with each field in this production.
                    if let Some(field_name) = step.field() {
                        let field_info = variable_info.fields.entry(field_name).or_default();
                        did_change |= extend_sorted(&mut field_info.types, Some(&child_type));

                        let production_field_quantity = production_field_quantities
                            .entry(field_name)
                            .or_insert_with(ChildQuantity::zero);

                        // Inherit the types and quantities of hidden children associated with
                        // fields.
                        if child_is_hidden && child_symbol.is_non_terminal() {
                            let child_variable_info = result.at(child_symbol.index, "rule")?;
                            did_change |= extend_sorted(
                                &mut field_info.types,
                                &child_variable_info.children.types,
                            );
                            production_field_quantity.append(child_variable_info.children.quantity);
                        } else {
                            production_field_quantity.append(ChildQuantity::one());
                        }
                    }
                    // Maintain the set of named children without fields within this variable.
                    else if child_variable_type == VariableType::Named {
                        production_children_without_fields_quantity.append(ChildQuantity::one());
                        did_change |= extend_sorted(
                            &mut variable_info.children_without_fields.types,
                            Some(&child_type),
                        );
                    }

                    // Inherit all child information from hidden children.
                    if child_is_hidden && child_symbol.is_non_terminal() {
                        did_change |= inherit_hidden_child_info(
                            result.at(child_symbol.index, "rule")?,
                            step.field().is_none(),
                            &mut variable_info,
                            &mut production_field_quantities,
                            &mut production_children_quantity,
                            &mut production_children_without_fields_quantity,
                        );
                    }

                    // Note whether or not this production contains children whose summaries
                    // have not yet been computed.
                    if child_symbol.index as usize >= i && !all_initialized {
                        production_has_uninitialized_invisible_children = true;
                    }
                }

                // If this production's children all have had their summaries initialized,
                // then expand the quantity information with all of the possibilities introduced
                // by this production.
                if !production_has_uninitialized_invisible_children {
                    did_change |= variable_info
                        .children
                        .quantity
                        .union(production_children_quantity);

                    did_change |= variable_info
                        .children_without_fields
                        .quantity
                        .union(production_children_without_fields_quantity);

                    for (field_name, info) in &mut variable_info.fields {
                        did_change |= info.quantity.union(
                            production_field_quantities
                                .get(field_name)
                                .copied()
                                .unwrap_or_else(ChildQuantity::zero),
                        );
                    }
                }
            }

            *result.at_mut(i, "rule")? = variable_info;
        }

        all_initialized = true;
    }

    Ok(result)
}

/// Propagate fields, children, and children-without-fields from a hidden
/// child variable into the parent variable info. This returns whether
/// anything changed.
fn inherit_hidden_child_info(
    child_variable_info: &VariableInfo,
    step_has_no_field: bool,
    variable_info: &mut VariableInfo,
    production_field_quantities: &mut FxHashMap<StrId, ChildQuantity>,
    production_children_quantity: &mut ChildQuantity,
    production_children_without_fields_quantity: &mut ChildQuantity,
) -> bool {
    let mut did_change = false;

    // If a hidden child can have multiple children, then its parent node can
    // appear to have multiple children.
    if child_variable_info.has_multi_step_production {
        variable_info.has_multi_step_production = true;
    }

    // If a hidden child has fields, then the parent node can appear to have
    // those same fields.
    for (&field_name, child_field_info) in &child_variable_info.fields {
        production_field_quantities
            .entry(field_name)
            .or_insert_with(ChildQuantity::zero)
            .append(child_field_info.quantity);
        did_change |= extend_sorted(
            &mut variable_info.fields.entry(field_name).or_default().types,
            &child_field_info.types,
        );
    }

    // If a hidden child has children, then the parent node can appear to have
    // those same children.
    production_children_quantity.append(child_variable_info.children.quantity);
    did_change |= extend_sorted(
        &mut variable_info.children.types,
        &child_variable_info.children.types,
    );

    // If a hidden child can have named children without fields, then the parent
    // node can appear to have those same children.
    if step_has_no_field {
        let grandchildren_info = &child_variable_info.children_without_fields;
        if !grandchildren_info.types.is_empty() {
            production_children_without_fields_quantity
                .append(child_variable_info.children_without_fields.quantity);
            did_change |= extend_sorted(
                &mut variable_info.children_without_fields.types,
                &child_variable_info.children_without_fields.types,
            );
        }
    }

    did_change
}

/// Verify that no supertype symbol has multi-step productions, which would
/// mean it can have more than one visible child.
fn validate_supertype_structure(
    result: &[VariableInfo],
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
    default_aliases: &AliasMap,
    str_pool: &StrPool,
) -> VariableInfoResult<()> {
    for supertype_symbol in &syntax_grammar.supertype_symbols {
        if result
            .at(supertype_symbol.index, "rule")?
            .has_multi_step_production
        {
            let variable = syntax_grammar.variable(supertype_symbol.index)?;
            // A symbol can have a multi-step production either directly or via an inlined
            // anonymous child. In the latter case, we can report a more specific error.
            let mut hidden_child_name = None;
            for production in
                syntax_grammar.variable_productions(supertype_symbol.index as usize)?
            {
                let [step] = production?.steps else {
                    continue;
                };
                let child_symbol = step.symbol();
                let child_type = step.child_type(default_aliases);
                let child_is_hidden =
                    !child_type_is_visible(&child_type, syntax_grammar, lexical_grammar)?
                        && !syntax_grammar.supertype_symbols.contains(&child_symbol);
                if child_is_hidden
                    && child_symbol.is_non_terminal()
                    && result
                        .at(child_symbol.index, "rule")?
                        .has_multi_step_production
                {
                    let child = syntax_grammar.variable(child_symbol.index)?;
                    hidden_child_name = Some(str_pool.resolve(child.name).to_string());
                    break;
                }
            }

            Err(VariableInfoError::InvalidSupertype(InvalidSupertypeError {
                supertype: str_pool.resolve(variable.name).to_string(),
                child: hidden_child_name,
            }))?;
        }
    }
    Ok(())
}

/// Remove hidden child types from supertype children lists, field type lists,
/// and children-without-fields lists, and drop fields that become empty.
fn strip_hidden_child_types(
    result: &mut [VariableInfo],
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
) -> InternalResult<()> {
    let retain_visible = |types: &mut Vec<ChildType>| {
        try_retain(types, |t| {
            child_type_is_visible(t, syntax_grammar, lexical_grammar)
        })
    };

    for supertype_symbol in &syntax_grammar.supertype_symbols {
        let info = result.at_mut(supertype_symbol.index, "rule")?;
        retain_visible(&mut info.children.types)?;
    }
    for variable_info in result.iter_mut() {
        for field_info in variable_info.fields.values_mut() {
            retain_visible(&mut field_info.types)?;
        }
        variable_info.fields.retain(|_, v| !v.types.is_empty());
        retain_visible(&mut variable_info.children_without_fields.types)?;
    }
    Ok(())
}

fn get_aliases_by_symbol(
    syntax_grammar: &SyntaxGrammar,
    default_aliases: &AliasMap,
) -> InternalResult<FxHashMap<Symbol, BTreeSet<Option<Alias>>>> {
    let mut aliases_by_symbol = FxHashMap::default();
    for (symbol, &alias) in default_aliases {
        aliases_by_symbol.insert(*symbol, {
            let mut aliases = BTreeSet::new();
            aliases.insert(Some(alias));
            aliases
        });
    }
    for extra_symbol in &syntax_grammar.extra_symbols {
        if !default_aliases.contains_key(extra_symbol) {
            aliases_by_symbol
                .entry(*extra_symbol)
                .or_insert_with(BTreeSet::new)
                .insert(None);
        }
    }
    for i in 0..syntax_grammar.variables.len() {
        for production in syntax_grammar.variable_productions(i)? {
            for step in production?.steps {
                aliases_by_symbol
                    .entry(step.symbol())
                    .or_insert_with(BTreeSet::new)
                    .insert(
                        step.alias()
                            .as_ref()
                            .or_else(|| default_aliases.get(&step.symbol()))
                            .copied(),
                    );
            }
        }
    }
    aliases_by_symbol.insert(
        Symbol::non_terminal(0),
        std::iter::once(&None).copied().collect(),
    );
    Ok(aliases_by_symbol)
}

pub(crate) fn get_supertype_symbol_map(
    syntax_grammar: &SyntaxGrammar,
    default_aliases: &AliasMap,
    variable_info: &[VariableInfo],
) -> InternalResult<BTreeMap<Symbol, Vec<ChildType>>> {
    let aliases_by_symbol = get_aliases_by_symbol(syntax_grammar, default_aliases)?;
    let mut supertype_symbol_map = BTreeMap::new();

    let mut symbols_by_alias = FxHashMap::default();
    for (symbol, aliases) in &aliases_by_symbol {
        for alias in aliases.iter().flatten() {
            symbols_by_alias
                .entry(alias)
                .or_insert_with(Vec::new)
                .push(*symbol);
        }
    }

    for (i, info) in variable_info.iter().enumerate() {
        let symbol = Symbol::non_terminal(i);
        if syntax_grammar.supertype_symbols.contains(&symbol) {
            let subtypes = info.children.types.clone();
            supertype_symbol_map.insert(symbol, subtypes);
        }
    }
    Ok(supertype_symbol_map)
}

fn child_type_is_visible(
    child_type: &ChildType,
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
) -> InternalResult<bool> {
    let variable_type = variable_type_for_child_type(child_type, syntax_grammar, lexical_grammar)?;
    Ok(variable_type >= VariableType::Anonymous)
}

/// Determine the visibility of a child type in the node-types output.
///
/// Priority chain: aliases override everything, then supertypes are always
/// `Named`, inlined rules are always `Hidden`, and everything else falls
/// back to the variable's declared kind. A symbol is never both a supertype
/// and inlined, since `intern_symbols` drops the supertype of such rules.
fn variable_type_for_child_type(
    child_type: &ChildType,
    syntax_grammar: &SyntaxGrammar,
    lexical_grammar: &LexicalGrammar,
) -> InternalResult<VariableType> {
    Ok(match child_type {
        ChildType::Aliased(alias) => alias.kind(),
        ChildType::Normal(symbol) => {
            let is_supertype = syntax_grammar.supertype_symbols.contains(symbol);
            let is_inline = syntax_grammar.variables_to_inline.contains(symbol);
            debug_assert!(
                !(is_supertype && is_inline),
                "symbol {} is both a supertype and inlined",
                symbol.index
            );
            if is_supertype {
                VariableType::Named
            } else if is_inline {
                VariableType::Hidden
            } else {
                match symbol.kind {
                    SymbolType::NonTerminal => syntax_grammar.variable(symbol.index)?.kind,
                    SymbolType::Terminal => lexical_grammar.variable(symbol.index)?.kind,
                    SymbolType::External => {
                        let externals = &syntax_grammar.external_tokens;
                        externals.at(symbol.index, "external token")?.kind
                    }
                    _ => VariableType::Hidden,
                }
            }
        }
    })
}

fn extend_sorted<'a, T>(vec: &mut Vec<T>, values: impl IntoIterator<Item = &'a T>) -> bool
where
    T: 'a + Clone + Eq + Ord,
{
    values.into_iter().fold(false, |acc, value| {
        if let Err(i) = vec.binary_search(value) {
            vec.insert(i, value.clone());
            true
        } else {
            acc
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree_sitter_tables::{
        grammars::{LexicalVariable, Production, ProductionStep, SyntaxVariable},
        rules::{Alias, Precedence},
        strpool::StrPool,
    };

    #[test]
    fn test_get_variable_info() {
        let mut interner = StrPool::default();
        let field1 = interner.intern("field1");
        let field2 = interner.intern("field2");
        let lexical_grammar = build_lexical_grammar(&mut interner);
        let grammar = build_syntax_grammar(
            &mut interner,
            vec![
                // Required field `field1` has only one node type.
                (
                    "rule0",
                    VariableType::Named,
                    vec![vec![
                        step(Symbol::terminal(0), None),
                        step(Symbol::non_terminal(1), Some(field1)),
                    ]],
                ),
                // Hidden node
                (
                    "_rule1",
                    VariableType::Hidden,
                    vec![vec![step(Symbol::terminal(1), None)]],
                ),
                // Optional field `field2` can have two possible node types.
                (
                    "rule2",
                    VariableType::Named,
                    vec![
                        vec![step(Symbol::terminal(0), None)],
                        vec![
                            step(Symbol::terminal(0), None),
                            step(Symbol::terminal(2), Some(field2)),
                        ],
                        vec![
                            step(Symbol::terminal(0), None),
                            step(Symbol::terminal(3), Some(field2)),
                        ],
                    ],
                ),
            ],
            vec![],
        );
        let variable_info =
            get_variable_info(&grammar, &lexical_grammar, &AliasMap::new(), &interner).unwrap();

        assert_eq!(
            variable_info[0].fields,
            vec![(
                field1,
                FieldInfo {
                    quantity: ChildQuantity {
                        exists: true,
                        required: true,
                        multiple: false
                    },
                    types: vec![ChildType::Normal(Symbol::terminal(1))]
                }
            )]
            .into_iter()
            .collect()
        );
        assert_eq!(
            variable_info[2].fields,
            vec![(
                field2,
                FieldInfo {
                    quantity: ChildQuantity {
                        exists: true,
                        required: false,
                        multiple: false
                    },
                    types: vec![
                        ChildType::Normal(Symbol::terminal(2)),
                        ChildType::Normal(Symbol::terminal(3))
                    ]
                }
            )]
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn test_get_variable_info_with_repetitions_inside_fields() {
        let mut interner = StrPool::default();
        let field1 = interner.intern("field1");
        let lexical_grammar = build_lexical_grammar(&mut interner);
        let grammar = build_syntax_grammar(
            &mut interner,
            vec![
                // Field associated with a repetiation.
                (
                    "rule0",
                    VariableType::Named,
                    vec![vec![step(Symbol::non_terminal(1), Some(field1))], vec![]],
                ),
                (
                    "_rule0_repeat",
                    VariableType::Hidden,
                    vec![
                        vec![step(Symbol::terminal(1), None)],
                        vec![
                            step(Symbol::non_terminal(1), None),
                            step(Symbol::non_terminal(1), None),
                        ],
                    ],
                ),
            ],
            vec![],
        );
        let variable_info =
            get_variable_info(&grammar, &lexical_grammar, &AliasMap::new(), &interner).unwrap();

        assert_eq!(
            variable_info[0].fields,
            vec![(
                field1,
                FieldInfo {
                    quantity: ChildQuantity {
                        exists: true,
                        required: false,
                        multiple: true
                    },
                    types: vec![ChildType::Normal(Symbol::terminal(1))],
                }
            )]
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn test_get_variable_info_with_inherited_fields() {
        let mut interner = StrPool::default();
        let field1 = interner.intern("field1");
        let dot = interner.intern(".");
        let lexical_grammar = build_lexical_grammar(&mut interner);
        let grammar = build_syntax_grammar(
            &mut interner,
            vec![
                (
                    "rule0",
                    VariableType::Named,
                    vec![
                        vec![
                            step(Symbol::terminal(0), None),
                            step(Symbol::non_terminal(1), None),
                            step(Symbol::terminal(1), None),
                        ],
                        vec![step(Symbol::non_terminal(1), None)],
                    ],
                ),
                // Hidden node with fields
                (
                    "_rule1",
                    VariableType::Hidden,
                    vec![vec![
                        ProductionStep::pack(
                            Symbol::terminal(2),
                            Precedence::None,
                            None,
                            Some(Alias {
                                value: dot,
                                is_named: false,
                            }),
                            None,
                            ProductionStep::NO_RESERVED_WORDS,
                        ),
                        step(Symbol::terminal(3), Some(field1)),
                    ]],
                ),
            ],
            vec![],
        );
        let variable_info =
            get_variable_info(&grammar, &lexical_grammar, &AliasMap::new(), &interner).unwrap();

        assert_eq!(
            variable_info[0].fields,
            vec![(
                field1,
                FieldInfo {
                    quantity: ChildQuantity {
                        exists: true,
                        required: true,
                        multiple: false
                    },
                    types: vec![ChildType::Normal(Symbol::terminal(3))]
                }
            )]
            .into_iter()
            .collect()
        );
        assert_eq!(
            variable_info[0].children_without_fields,
            FieldInfo {
                quantity: ChildQuantity {
                    exists: true,
                    required: false,
                    multiple: true
                },
                types: vec![
                    ChildType::Normal(Symbol::terminal(0)),
                    ChildType::Normal(Symbol::terminal(1))
                ]
            }
        );
    }

    #[test]
    fn test_get_variable_info_with_supertypes() {
        let mut interner = StrPool::default();
        let field1 = interner.intern("field1");
        let lexical_grammar = build_lexical_grammar(&mut interner);
        let grammar = build_syntax_grammar(
            &mut interner,
            vec![
                (
                    "rule0",
                    VariableType::Named,
                    vec![vec![
                        step(Symbol::terminal(0), None),
                        step(Symbol::non_terminal(1), Some(field1)),
                        step(Symbol::terminal(1), None),
                    ]],
                ),
                (
                    "_rule1",
                    VariableType::Hidden,
                    vec![
                        vec![step(Symbol::terminal(2), None)],
                        vec![step(Symbol::terminal(3), None)],
                    ],
                ),
            ],
            // _rule1 is a supertype
            vec![Symbol::non_terminal(1)],
        );
        let variable_info =
            get_variable_info(&grammar, &lexical_grammar, &AliasMap::new(), &interner).unwrap();

        assert_eq!(
            variable_info[0].fields,
            vec![(
                field1,
                FieldInfo {
                    quantity: ChildQuantity {
                        exists: true,
                        required: true,
                        multiple: false
                    },
                    types: vec![ChildType::Normal(Symbol::non_terminal(1))]
                }
            )]
            .into_iter()
            .collect()
        );
    }

    fn build_syntax_grammar(
        interner: &mut StrPool,
        variables: Vec<(&str, VariableType, Vec<Vec<ProductionStep>>)>,
        supertype_symbols: Vec<Symbol>,
    ) -> SyntaxGrammar {
        let (mut steps, mut productions, mut var_prods, mut vars) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (name, kind, prods) in variables {
            let prod_start = productions.len() as u32;
            for prod_steps in prods {
                let steps_start = steps.len() as u32;
                steps.extend(prod_steps);
                productions.push(Production {
                    steps_start,
                    steps_len: steps.len() as u32 - steps_start,
                    dynamic_precedence: 0,
                    requires_eof_lookahead: false,
                });
            }
            var_prods.push((prod_start, productions.len() as u32));
            vars.push(SyntaxVariable {
                name: interner.intern(name),
                kind,
            });
        }
        SyntaxGrammar {
            variables: vars,
            supertype_symbols,
            steps,
            productions,
            var_prods,
            ..Default::default()
        }
    }

    fn build_lexical_grammar(interner: &mut StrPool) -> LexicalGrammar {
        let mut lexical_grammar = LexicalGrammar::default();
        for i in 0..10 {
            lexical_grammar.variables.push(LexicalVariable {
                name: interner.intern(&format!("token_{i}")),
                kind: VariableType::Named,
                implicit_precedence: 0,
                start_state: 0,
            });
        }
        lexical_grammar
    }

    fn step(symbol: Symbol, field: Option<StrId>) -> ProductionStep {
        ProductionStep::pack(
            symbol,
            Precedence::None,
            None,
            None,
            field,
            ProductionStep::NO_RESERVED_WORDS,
        )
    }
}
