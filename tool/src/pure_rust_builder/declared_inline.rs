//! Substitute only explicitly declared syntax rules. This runs before
//! FIRST/FOLLOW and schema generation, with the same prepared rule order
//! and public identities for every downstream consumer.
use super::vector_fields::VectorOrigins;
use adze_ir::{
    AliasSequence, FieldId, Grammar, GrammarError, ProductionId, Rule, Symbol, SymbolId,
};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn label(grammar: &Grammar, id: SymbolId) -> String {
    grammar
        .rule_names
        .get(&id)
        .cloned()
        .or_else(|| grammar.tokens.get(&id).map(|token| token.name.clone()))
        .unwrap_or_else(|| id.to_string())
}

/// Record dependency edges only between declared inline rules. Ordinary
/// recursion through a retained nonterminal need not be unfolded.
fn dependencies(
    grammar: &Grammar,
    rule: &Rule,
    declared: &BTreeSet<SymbolId>,
) -> Result<BTreeSet<SymbolId>> {
    let mut edges = BTreeSet::new();
    let mut pending: Vec<_> = rule.rhs.iter().map(|item| (item, false)).collect();
    while let Some((item, nested)) = pending.pop() {
        match item {
            Symbol::NonTerminal(id) if declared.contains(id) => {
                ensure!(
                    !nested,
                    "normalize composite symbols before substituting {id}"
                );
                edges.insert(*id);
            }
            Symbol::Terminal(id) | Symbol::External(id) if declared.contains(id) => {
                let error = if matches!(item, Symbol::Terminal(_))
                    && !grammar.tokens.contains_key(id)
                {
                    adze_glr_core::GLRError::from(GrammarError::SymbolCategoryMismatch {
                        symbol: *id,
                        referencing_rule: rule.lhs,
                        referenced_as: "terminal",
                        defined_as: "rule",
                    })
                } else {
                    adze_glr_core::GLRError::InvalidSymbolState {
                        operation: format!(
                            "grammar '{}' rule {} uses syntax symbol {} in a terminal or scanner slot",
                            grammar.name, rule.lhs.0, id.0
                        ),
                    }
                };
                return Err(error.into());
            }
            Symbol::Optional(child) | Symbol::Repeat(child) | Symbol::RepeatOne(child) => {
                pending.push((child, true))
            }
            Symbol::Sequence(items) | Symbol::Choice(items) => {
                pending.extend(items.iter().map(|child| (child, true)))
            }
            _ => {}
        }
    }
    Ok(edges)
}

/// An orphaned positional record must not attach to a wrapper created
/// later. Verify original owners, including buckets with no inline edge.
pub(super) fn validate_source(grammar: &Grammar) -> Result<()> {
    if grammar.inline_rules.is_empty() {
        return Ok(());
    }
    let mut unclaimed: BTreeSet<_> = grammar.alias_sequences.keys().copied().collect();
    for (&owner, rules) in &grammar.rules {
        for rule in rules {
            ensure!(
                rule.lhs == owner,
                "inline input stores rule '{}' under '{}'",
                label(grammar, rule.lhs),
                label(grammar, owner)
            );
            unclaimed.remove(&rule.production_id);
        }
    }
    if let Some(id) = unclaimed.first() {
        bail!(
            "inline input has alias data for missing production {}",
            id.0
        );
    }
    Ok(())
}

fn order(
    grammar: &Grammar,
    declared: &BTreeSet<SymbolId>,
    vectors: &VectorOrigins,
) -> Result<Vec<SymbolId>> {
    let mut roles: BTreeSet<_> = grammar
        .extras
        .iter()
        .chain(&grammar.supertypes)
        .chain(grammar.conflicts.iter().flat_map(|group| &group.symbols))
        .chain(grammar.precedences.iter().flat_map(|group| &group.symbols))
        .chain(grammar.wrapper_token_relations.values())
        .copied()
        .collect();
    roles.extend(grammar.word_token);
    roles.extend(grammar.tokens.keys());
    roles.extend(grammar.externals.iter().map(|scanner| scanner.symbol_id));
    roles.extend(grammar.lexical_metadata.keys());
    let alias_targets: BTreeSet<_> = grammar
        .alias_sequences
        .values()
        .flat_map(|row| row.aliases.iter().flatten())
        .collect();
    let scanners: BTreeSet<_> = grammar
        .externals
        .iter()
        .map(|external| &external.name)
        .collect();
    // Match the table builder's legacy start only when the declaration
    // was absent. Empty reserved buckets have no production to select.
    let start = grammar
        .explicit_start_symbol()
        .or_else(|| grammar.all_rules().next().map(|rule| rule.lhs));
    let scanner_ids: BTreeSet<_> = grammar.externals.iter().map(|e| e.symbol_id).collect();
    let owners: BTreeSet<_> = grammar.all_rules().map(|rule| rule.lhs).collect();
    for &id in declared {
        let name = label(grammar, id);
        ensure!(
            start != Some(id) && grammar.document_start_symbol != Some(id),
            "cannot inline start rule '{name}'"
        );
        ensure!(
            !roles.contains(&id),
            "cannot inline '{name}' with a lexical, extra, supertype, conflict or precedence role"
        );
        ensure!(
            !alias_targets.contains(&name),
            "cannot inline '{name}' because an alias refers to that rule"
        );
        ensure!(
            !scanners.contains(&name),
            "cannot inline '{name}' because it shadows a scanner token"
        );
        let rules = grammar
            .rules
            .get(&id)
            .filter(|rules| !rules.is_empty())
            .with_context(|| format!("inline rule '{name}' has no production"))?;
        ensure!(
            rules
                .iter()
                .all(|rule| rule.precedence.is_none() && rule.associativity.is_none()),
            "cannot inline '{name}' without losing its precedence or associativity"
        );
        // This includes declarations without consumers. These slots
        // disappear before the executable table validates symbol roles.
        for symbol in rules.iter().flat_map(|rule| &rule.rhs) {
            let (child, role) = match *symbol {
                Symbol::NonTerminal(child) if !owners.contains(&child) => (child, "nonterminal"),
                Symbol::External(child) if !scanner_ids.contains(&child) => {
                    (child, "external scanner slot")
                }
                Symbol::Terminal(child) if owners.contains(&child) => (child, "terminal"),
                Symbol::Terminal(child)
                    if !grammar.tokens.contains_key(&child) && !scanner_ids.contains(&child) =>
                {
                    if child.0 != 0 {
                        // FIRST admits RHS-only terminals but the native
                        // language requires a lexical or scanner declaration.
                        return Err(adze_tablegen::TableGenError::InvalidTable(format!(
                            "grammar '{}' inline rule '{name}' has no terminal declaration for symbol {}",grammar.name,child.0
                        )).into());
                    }
                    (child, "terminal")
                }
                // Substitution rejects unnormalized composites below.
                _ => continue,
            };
            let operation = format!(
                "grammar '{}' inline rule '{name}' uses symbol {} as an invalid {role}",
                grammar.name, child.0
            );
            let error = if matches!(symbol, Symbol::NonTerminal(_))
                && (grammar.tokens.contains_key(&child) || scanner_ids.contains(&child))
            {
                adze_glr_core::GLRError::from(GrammarError::SymbolCategoryMismatch {
                    symbol: child,
                    referencing_rule: id,
                    referenced_as: "nonterminal",
                    defined_as: if grammar.tokens.contains_key(&child) {
                        "token"
                    } else {
                        "external token"
                    },
                })
            } else if matches!(symbol, Symbol::Terminal(_))
                && owners.contains(&child)
                && !grammar.tokens.contains_key(&child)
            {
                adze_glr_core::GLRError::from(GrammarError::SymbolCategoryMismatch {
                    symbol: child,
                    referencing_rule: id,
                    referenced_as: "terminal",
                    defined_as: "rule",
                })
            } else {
                adze_glr_core::GLRError::InvalidSymbolState { operation }
            };
            return Err(error).with_context(|| format!("invalid inline rule '{name}'"));
        }
    }

    let mut fixed: BTreeSet<_> = grammar.optional_origins.keys().copied().collect();
    fixed.extend(
        grammar
            .optional_field_origins
            .iter()
            .map(|o| o.source_rule.owner),
    );
    fixed.extend(
        grammar
            .repeat_field_origins
            .iter()
            .flat_map(|o| [o.source_rule().owner, o.helper(), o.entry_helper()]),
    );
    vectors.protect_inline(grammar, &mut fixed);

    let mut required = BTreeMap::new();
    let mut consumers: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let mut ready = BTreeSet::new();
    let mut retained = Vec::new();
    for (&owner, rules) in &grammar.rules {
        let mut edges = BTreeSet::new();
        for rule in rules {
            edges.extend(dependencies(grammar, rule, declared).with_context(|| {
                format!("invalid inline occurrence in '{}'", label(grammar, owner))
            })?);
        }
        if !declared.contains(&owner) && edges.is_empty() {
            continue;
        }
        ensure!(
            !fixed.contains(&owner),
            "cannot inline through retained field origins on '{}'",
            label(grammar, owner)
        );
        if !declared.contains(&owner) {
            retained.push(owner);
        } else if edges.is_empty() {
            ready.insert(owner);
        } else {
            for &child in &edges {
                consumers.entry(child).or_default().push(owner);
            }
            required.insert(owner, edges);
        }
    }
    let mut sorted = Vec::new();
    while let Some(child) = ready.pop_first() {
        sorted.push(child);
        for &parent in consumers.get(&child).into_iter().flatten() {
            if let Some(edges) = required.get_mut(&parent) {
                edges.remove(&child);
                if edges.is_empty() {
                    ready.insert(parent);
                }
            }
        }
    }
    if let Some((owner, _)) = required.iter().find(|(_, edges)| !edges.is_empty()) {
        bail!(
            "recursive inline declaration involving '{}'",
            label(grammar, *owner)
        );
    }
    sorted.extend(retained);
    Ok(sorted)
}

#[derive(Clone)]
struct Slot {
    symbol: Symbol,
    field: Option<FieldId>,
    alias: Option<String>,
}

type Body = Vec<Slot>;
type Templates = BTreeMap<SymbolId, Vec<Body>>;

// Bound the intermediate product as well as the resulting RuleId space.
// Empty alternatives consume work even when they copy no RHS symbols.
struct Budget {
    variants: usize,
    work: usize,
}

impl Budget {
    fn consume(&mut self, count: usize) -> Result<()> {
        self.work = self
            .work
            .checked_sub(count)
            .context("inline expansion exceeds the work limit (1048576)")?;
        Ok(())
    }

    fn push(&mut self, body: &mut Body, slot: &Slot) -> Result<()> {
        self.consume(1 + slot.alias.as_ref().map_or(0, String::len))?;
        body.push(slot.clone());
        Ok(())
    }
}

fn expand(
    grammar: &Grammar,
    rule: &Rule,
    templates: &Templates,
    budget: &mut Budget,
    output: &mut Vec<Body>,
) -> Result<()> {
    let mut fields = BTreeMap::new();
    for &(id, position) in &rule.fields {
        ensure!(
            grammar.fields.contains_key(&id)
                && position < rule.rhs.len()
                && fields.insert(position, id).is_none(),
            "invalid or overlapping field at slot {position}"
        );
    }
    let aliases = grammar.alias_sequences.get(&rule.production_id);
    ensure!(
        aliases.is_none_or(|row| row.aliases.len() == rule.rhs.len()),
        "stale alias width"
    );
    let mut slots = Vec::new();
    let mut count = 1usize;
    for (index, item) in rule.rhs.iter().enumerate() {
        let field = fields.get(&index).copied();
        let alias = aliases
            .and_then(|row| row.aliases.get(index))
            .cloned()
            .flatten();
        let choices = match item {
            Symbol::NonTerminal(id) => templates.get(id),
            Symbol::Terminal(_) | Symbol::External(_) => None,
            Symbol::Epsilon if rule.rhs.len() == 1 && field.is_none() && alias.is_none() => {
                continue;
            }
            _ => bail!("normalize composite or empty slots before inline substitution"),
        };
        if let Some(choices) = choices {
            ensure!(!choices.is_empty(), "inline rule has no substitution");
            count = count
                .checked_mul(choices.len())
                .filter(|n| *n <= budget.variants)
                .context("inline expansion exceeds 65536 alternatives")?;
        }
        slots.push((
            Slot {
                symbol: item.clone(),
                field,
                alias,
            },
            choices,
        ));
    }
    budget.variants = budget
        .variants
        .checked_sub(count)
        .context("inline expansion exceeds 65536 alternatives")?;
    // Mixed-radix indices keep the leftmost choice outermost. Do not
    // repeatedly clone a partially built prefix for a long sequence.
    for index in 0..count {
        budget.consume(slots.len())?;
        let mut stride = count;
        let mut body = Vec::new();
        for (slot, choices) in &slots {
            let Some(choices) = choices else {
                budget.push(&mut body, slot)?;
                continue;
            };
            stride /= choices.len();
            let choice = choices
                .get((index / stride) % choices.len())
                .context("invalid inline choice")?;
            let Symbol::NonTerminal(id) = slot.symbol else {
                bail!("inline substitution requires a syntax symbol")
            };
            if let Some(field) = slot.field {
                ensure!(
                    matches!(choice.as_slice(),[inner] if inner.field.is_none()),
                    "inline rule '{}' cannot retain field '{}' on one unlabelled child",
                    label(grammar, id),
                    grammar.fields.get(&field).context("missing inline field")?
                );
            }
            if slot.alias.is_some() {
                ensure!(
                    matches!(choice.as_slice(),[inner] if inner.alias.is_none()),
                    "inline rule '{}' cannot retain an alias on one unaliased child",
                    label(grammar, id)
                );
            }
            for inner in choice {
                budget.push(&mut body, inner)?;
                if let Some(last) = body.last_mut() {
                    last.field = last.field.or(slot.field);
                    if let Some(alias) = &slot.alias {
                        budget.consume(alias.len())?;
                        last.alias = Some(alias.clone());
                    }
                }
            }
        }
        output.push(body);
    }
    Ok(())
}

// A ProductionId describes positional metadata, not a syntax branch.
// Leave shared records untouched and intern changed positions separately.
#[derive(Default)]
struct Productions {
    occupied: BTreeSet<ProductionId>,
    next: u32,
    relocated: HashMap<Metadata, ProductionId>,
    aliases: BTreeMap<ProductionId, AliasSequence>,
}

#[derive(Hash, PartialEq, Eq)]
struct Metadata {
    original: ProductionId,
    fields: Vec<(FieldId, usize)>,
    aliases: Option<Vec<Option<String>>>,
}

impl Productions {
    // Check incoming sharing before a substitution can remove one of
    // the owners and hide a conflict. Do not impose field-name ordering
    // or inspect unrelated grammar roles during positional validation.
    fn from_source(grammar: &Grammar) -> Result<Self> {
        let mut positions = BTreeMap::new();
        for rule in grammar.all_rules() {
            let id = rule.production_id;
            if let Some(fields) = positions.insert(id, &rule.fields) {
                ensure!(
                    fields == &rule.fields,
                    "inline input has conflicting fields for production {}",
                    id.0
                );
            }
            if let Some(row) = grammar.alias_sequences.get(&id) {
                ensure!(
                    row.aliases.len() == rule.rhs.len(),
                    "inline input has stale alias width for production {}",
                    id.0
                );
            }
        }
        Ok(Self {
            occupied: positions.into_keys().collect(),
            ..Self::default()
        })
    }

    fn materialize(&mut self, grammar: &Grammar, source: &Rule, body: Body) -> Result<Rule> {
        let fields: Vec<_> = body
            .iter()
            .enumerate()
            .filter_map(|(pos, slot)| slot.field.map(|field| (field, pos)))
            .collect();
        let old = grammar.alias_sequences.get(&source.production_id);
        let aliases: Option<Vec<_>> = (old.is_some()
            || body.iter().any(|slot| slot.alias.is_some()))
        .then(|| body.iter().map(|slot| slot.alias.clone()).collect());
        let production_id =
            if fields == source.fields && aliases.as_ref() == old.map(|row| &row.aliases) {
                source.production_id
            } else {
                let key = Metadata {
                    original: source.production_id,
                    fields: fields.clone(),
                    aliases,
                };
                if let Some(id) = self.relocated.get(&key) {
                    *id
                } else {
                    let id = loop {
                        let id = ProductionId(
                            u16::try_from(self.next)
                                .map_err(|_| GrammarError::ProductionSpaceExhausted)?,
                        );
                        self.next += 1;
                        if self.occupied.insert(id) {
                            break id;
                        }
                    };
                    if let Some(aliases) = &key.aliases {
                        self.aliases.insert(
                            id,
                            AliasSequence {
                                aliases: aliases.clone(),
                            },
                        );
                    }
                    self.relocated.insert(key, id);
                    id
                }
            };
        Ok(Rule {
            lhs: source.lhs,
            rhs: body.into_iter().map(|slot| slot.symbol).collect(),
            fields,
            production_id,
            precedence: source.precedence,
            associativity: source.associativity,
        })
    }
}

pub(super) fn lower(grammar: &mut Grammar, vectors: &VectorOrigins) -> Result<()> {
    if grammar.inline_rules.is_empty() {
        return Ok(());
    }
    let declared: BTreeSet<_> = grammar.inline_rules.iter().copied().collect();
    let ordered = order(grammar, &declared, vectors)?;
    let mut budget = Budget {
        variants: usize::from(u16::MAX) + 1,
        work: 1 << 20,
    };
    let mut templates = Templates::new();
    let mut replacements = BTreeMap::new();
    let mut ids = Productions::from_source(grammar)?;
    for owner in ordered {
        let mut variants = Vec::new();
        let mut rules = Vec::new();
        for rule in grammar
            .rules
            .get(&owner)
            .context("missing inline rule group")?
        {
            // Preserve untouched siblings verbatim, including productions
            // with their own metadata or composite symbols.
            if !declared.contains(&owner)
                && !rule
                    .rhs
                    .iter()
                    .any(|item| matches!(item, Symbol::NonTerminal(id) if declared.contains(id)))
            {
                rules.push(rule.clone());
                continue;
            }
            expand(grammar, rule, &templates, &mut budget, &mut variants)
                .with_context(|| format!("inline expansion of '{}'", label(grammar, owner)))?;
            if !declared.contains(&owner) {
                for body in variants.drain(..) {
                    // Reject wide nullable suffixes before FIRST/FOLLOW.
                    // Width is a property of the final rule, after expansion.
                    if body.len() > adze_tablegen::MAX_ABI_RHS_LENGTH {
                        return Err(adze_tablegen::TableGenError::RhsLengthExceedsAbiLimit {
                            grammar: grammar.name.clone(),
                            rule: label(grammar, owner),
                            production_id: rule.production_id.0,
                            observed: body.len(),
                            limit: adze_tablegen::MAX_ABI_RHS_LENGTH,
                        })
                        .context("inline expansion exceeded the native child count");
                    }
                    rules.push(ids.materialize(grammar, rule, body)?);
                }
            }
        }
        if declared.contains(&owner) {
            templates.insert(owner, variants);
        } else {
            replacements.insert(owner, rules);
        }
    }
    grammar.rules.retain(|id, _| !declared.contains(id));
    grammar.rule_names.retain(|id, _| !declared.contains(id));
    grammar
        .wrapper_token_relations
        .retain(|id, _| !declared.contains(id));
    for (id, rules) in replacements {
        *grammar
            .rules
            .get_mut(&id)
            .context("missing retained inline owner")? = rules;
    }
    let used: BTreeSet<_> = grammar.all_rules().map(|rule| rule.production_id).collect();
    grammar.alias_sequences.retain(|id, _| used.contains(id));
    grammar.alias_sequences.extend(ids.aliases);
    grammar.max_alias_sequence_length = grammar
        .alias_sequences
        .values()
        .map(|row| row.aliases.len())
        .max()
        .unwrap_or(0)
        .max(grammar.max_alias_sequence_length);
    grammar.inline_rules.clear();
    grammar.symbol_registry = Some(grammar.try_build_registry()?);
    Ok(())
}
