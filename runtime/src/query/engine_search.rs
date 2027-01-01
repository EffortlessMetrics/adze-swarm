//! Runs patterns with the query code of `adze-engine`.
//!
//! That code reads the engine's tree, which has no tables of records, and goes
//! through it once for all patterns. A pattern that Tree-sitter does not read
//! as Adze does is left to the matcher for tables.

use super::ast::{NodeTest, PatternChild, PatternNode, Quantifier, Query};
use super::matcher_v2::{has_capture, named_kinds};
use crate::document::{AdzeDocument, LanguageMetadata, NodeId};
use adze_engine::view::{self, Limits, Node, Passing, Shape, Tree};
use adze_ir::SymbolId;
use std::fmt::Write;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

/// Most matches that can be open at once. A query that needs more goes to the
/// other matcher, which has limits of its own.
const OPEN_MATCHES: u32 = 1 << 8;

/// Most captures that Tree-sitter keeps for one node of a pattern.
const MOST_CAPTURES: usize = 3;

/// How many queries a language remembers.
const REMEMBERED: usize = 8;

/// Patterns that the engine has read.
#[derive(Debug)]
struct Plan {
    query: view::Query,
    /// For each pattern of the engine, its number in the query.
    patterns: Vec<usize>,
    /// How each of them treats comments and other extras.
    passing: Vec<Passing>,
}

/// The last queries for a language, by their text.
#[derive(Debug, Default)]
pub(crate) struct Plans(Mutex<Vec<(String, Option<Arc<Plan>>)>>);

impl Plans {
    fn get(&self, query: &Query, document: &AdzeDocument, tree: &Tree) -> Option<Arc<Plan>> {
        let patterns: Vec<_> = (query.patterns.iter().enumerate())
            .filter_map(|(index, pattern)| {
                let mut text = Text {
                    language: document.language(),
                    written: format!(";{index}\n"),
                    lists: Lists::default(),
                };
                text.top(&pattern.root)?;
                let passing = match (text.lists, &pattern.root.test) {
                    (
                        Lists {
                            passing: true,
                            naming: true,
                        },
                        _,
                    ) => return None,
                    (Lists { passing: false, .. }, _) => Passing::Never,
                    (_, NodeTest::Siblings) => Passing::Always,
                    _ => Passing::Children,
                };
                Some((index, text.written, passing))
            })
            .collect();
        let key: String = patterns.iter().map(|(_, text, _)| text.as_str()).collect();
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = known.iter().position(|(text, _)| *text == key) {
            let plan = known.remove(index);
            known.push(plan);
            return known.last().and_then(|(_, plan)| plan.clone());
        }
        let plan = Plan::new(patterns, tree).map(Arc::new);
        if known.len() >= REMEMBERED {
            known.remove(0);
        }
        known.push((key, plan.clone()));
        plan
    }
}

impl Plan {
    /// Leave out the patterns that Tree-sitter refuses.
    fn new(mut patterns: Vec<(usize, String, Passing)>, tree: &Tree) -> Option<Self> {
        while !patterns.is_empty() {
            let text: String = patterns.iter().map(|(_, text, _)| text.as_str()).collect();
            match view::Query::new(tree.language(), &text) {
                Ok(query) => {
                    let (patterns, passing) =
                        (patterns.into_iter().map(|(index, _, how)| (index, how))).unzip();
                    return Some(Self {
                        query,
                        patterns,
                        passing,
                    });
                }
                Err(place) => {
                    let mut end = 0;
                    let refused = patterns.iter().position(|(_, text, _)| {
                        end += text.len();
                        place < end
                    })?;
                    patterns.remove(refused);
                }
            }
        }
        None
    }
}

/// What a capture of the engine stands for.
#[derive(Clone, Copy)]
enum Capture {
    /// The top node of a pattern.
    Top,
    /// One of the siblings at the top of a pattern.
    Sibling,
    /// The capture with this number.
    Own(u32),
}

impl Capture {
    fn named(name: &str) -> Option<Self> {
        match name {
            "top" => Some(Self::Top),
            "sibling" => Some(Self::Sibling),
            name => Some(Self::Own(name.strip_prefix('c')?.parse().ok()?)),
        }
    }
}

/// Writes patterns as Tree-sitter reads them.
struct Text<'a> {
    language: &'a LanguageMetadata,
    written: String,
    lists: Lists,
}

/// What the lists of child patterns say about comments and other extras. Adze
/// passes over them, unless the list names one. Tree-sitter never does.
#[derive(Clone, Copy, Default)]
struct Lists {
    /// Whether a list passes over extras that it would notice otherwise.
    passing: bool,
    /// Whether a list names an extra.
    naming: bool,
}

impl Text<'_> {
    fn add(&mut self, text: &str) {
        self.written.push_str(text);
    }

    /// A pattern, or nothing if Tree-sitter might read it in another way.
    fn top(&mut self, node: &PatternNode) -> Option<()> {
        if node.quantifier != Quantifier::One || begins_inside(node, true) {
            return None;
        }
        if !matches!(node.test, NodeTest::Siblings) {
            self.node(node, 0, Some("@top"))?;
            self.add("\n");
            return Some(());
        }
        if node.capture.is_some() || !node.absent_fields.is_empty() || !node.fields.is_empty() {
            return None;
        }
        self.list(&node.children)?;
        if self.lists.passing && node.children.len() == 1 || !finds_all(&node.children) {
            return None;
        }
        // Mark one node, to find the parent of them all.
        let mut is_marked = false;
        self.add("(");
        for child in &node.children {
            let child = match child {
                PatternChild::Node(child) => child,
                PatternChild::Field { .. } => return None,
                child => {
                    self.child(child, 0)?;
                    continue;
                }
            };
            // The matchers do not agree on how often nodes match that need not
            // be there at all.
            if child.quantifier != Quantifier::One {
                return None;
            }
            self.node(child, 0, (!is_marked).then_some("@sibling"))?;
            is_marked = true;
        }
        self.add(")\n");
        is_marked.then_some(())
    }

    /// A node behind a space. `outer` is the number of captures that it gets
    /// from around it, and `mark` is one more of its own.
    fn node(&mut self, node: &PatternNode, outer: usize, mark: Option<&str>) -> Option<()> {
        let captures = node.capture.iter().chain(&node.more_captures);
        let count = outer + captures.clone().count() + usize::from(mark.is_some());
        if count > MOST_CAPTURES {
            return None;
        }
        self.add(" ");
        let is_plain = node.children.is_empty() && node.absent_fields.is_empty();
        match &node.test {
            NodeTest::Kind if node.is_named => {
                self.add("(");
                if let Some(supertype) = node.supertype {
                    self.name(supertype)?;
                    self.add("/");
                }
                self.name(node.symbol)?;
                self.inside(node)?;
            }
            // Tree-sitter begins with the child, and forgets the fields.
            NodeTest::AnyNamed if !node.absent_fields.is_empty() && !node.children.is_empty() => {
                return None;
            }
            NodeTest::AnyNamed => {
                self.add("(_");
                self.inside(node)?;
            }
            NodeTest::Error => {
                self.add("(ERROR");
                self.inside(node)?;
            }
            NodeTest::Any if is_plain => self.add("_"),
            NodeTest::Token(token) if is_plain => self.token(token),
            NodeTest::OneOf(branches) if is_plain => {
                self.add("[");
                for branch in branches {
                    if matches!(branch, PatternChild::Field { .. }) {
                        return None;
                    }
                    self.child(branch, count)?;
                }
                self.add("]");
            }
            _ => return None,
        }
        self.add(match node.quantifier {
            Quantifier::One => "",
            Quantifier::Optional => "?",
            Quantifier::Plus => "+",
            Quantifier::Star => "*",
        });
        for capture in captures {
            write!(self.written, " @c{capture}").ok()?;
        }
        if let Some(mark) = mark {
            self.add(" ");
            self.add(mark);
        }
        Some(())
    }

    /// What is in the brackets of a node behind its name, and the last one.
    fn inside(&mut self, node: &PatternNode) -> Option<()> {
        for field in &node.absent_fields {
            self.add(" !");
            self.field(field)?;
        }
        let has_place = |field: &String| {
            (node.children.iter())
                .any(|child| matches!(child, PatternChild::Field { name, .. } if name == field))
        };
        if !node.fields.keys().all(has_place) {
            return None;
        }
        if !node.children.is_empty() && !node.children.iter().any(is_needed) {
            return None;
        }
        self.list(&node.children)?;
        finds_all(&node.children).then_some(())?;
        for child in &node.children {
            if let PatternChild::Field { name, .. } = child {
                self.stands_once(node, name)?;
            }
            self.child(child, 0)?;
        }
        self.add(")");
        Some(())
    }

    /// Note what this list of siblings says about extras.
    fn list(&mut self, patterns: &[PatternChild]) -> Option<()> {
        let is_extra = |id: &SymbolId| self.language.symbol(*id).is_some_and(|it| it.is_extra());
        let named = named_kinds(patterns);
        self.lists.naming |= named.iter().any(is_extra);
        let extras = self
            .language
            .symbols()
            .iter()
            .filter(|kind| kind.is_extra());
        let mut others = extras.filter(|kind| !named.contains(&kind.symbol_id()));
        if others.next().is_some() && notices_extras(patterns) {
            // Tree-sitter asks whether the last child is the last of all.
            if matches!(patterns, [.., PatternChild::Anchor]) {
                return None;
            }
            self.lists.passing = true;
        }
        Some(())
    }

    /// Tree-sitter looks for further children with a field only among those
    /// that the rule itself lists, and not inside its helpers. So go on only if
    /// the field stands on one child at most.
    fn stands_once(&self, owner: &PatternNode, field: &str) -> Option<()> {
        let name = match owner.test {
            NodeTest::Kind => self.language.symbol_name(owner.symbol),
            _ => None,
        };
        let mut is_known = false;
        for kind in self.language.symbols() {
            let mut fields = self.language.query_owner_fields(kind.symbol_id());
            if name.is_none_or(|name| name == kind.name())
                && let Some((_, facts)) = fields.find(|(name, _)| *name == field)
            {
                if facts.multiple {
                    return None;
                }
                is_known = true;
            }
        }
        is_known.then_some(())
    }

    fn child(&mut self, child: &PatternChild, outer: usize) -> Option<()> {
        self.add(" ");
        match child {
            PatternChild::Node(node) => self.node(node, outer, None),
            PatternChild::Token(token) => {
                self.token(token);
                Some(())
            }
            PatternChild::Anchor => {
                self.add(".");
                Some(())
            }
            PatternChild::Field { name, node } => {
                self.field(name)?;
                self.add(":");
                self.node(node, outer, None)
            }
        }
    }

    fn token(&mut self, token: &str) {
        self.add("\"");
        for letter in token.chars() {
            match letter {
                '"' => self.add("\\\""),
                '\\' => self.add("\\\\"),
                '\n' => self.add("\\n"),
                '\r' => self.add("\\r"),
                '\t' => self.add("\\t"),
                '\0' => self.add("\\0"),
                letter => self.written.push(letter),
            }
        }
        self.add("\"");
    }

    fn name(&mut self, symbol: SymbolId) -> Option<()> {
        let name = self.language.symbol_name(symbol)?;
        let is_special = matches!(name, "_" | "ERROR" | "MISSING");
        (!is_special).then_some(())?;
        self.word(name)
    }

    fn field(&mut self, name: &str) -> Option<()> {
        self.word(name)
    }

    fn word(&mut self, word: &str) -> Option<()> {
        let is_letter = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
        if word.is_empty() || !word.chars().all(is_letter) {
            return None;
        }
        self.add(word);
        Some(())
    }
}

/// Whether another node between its own changes what a list of patterns finds.
fn notices_extras(patterns: &[PatternChild]) -> bool {
    patterns.iter().any(|child| {
        let node: &PatternNode = match child {
            PatternChild::Anchor => return true,
            PatternChild::Token(_) => return false,
            PatternChild::Node(node) => node,
            PatternChild::Field { node, .. } => node,
        };
        match &node.test {
            NodeTest::Kind | NodeTest::Token(_) | NodeTest::Error => false,
            NodeTest::OneOf(branches) => notices_extras(branches),
            NodeTest::AnyNamed | NodeTest::Any | NodeTest::Siblings => true,
        }
    })
}

/// Whether a node matches only if it has this child.
fn is_needed(child: &PatternChild) -> bool {
    let node: &PatternNode = match child {
        PatternChild::Anchor => return false,
        PatternChild::Token(_) => return true,
        PatternChild::Node(node) => node,
        PatternChild::Field { node, .. } => node,
    };
    matches!(node.quantifier, Quantifier::One | Quantifier::Plus)
}

/// Whether the places of the captures do not tell which of two matches with the
/// same top node comes first.
fn has_choices(node: &PatternNode) -> bool {
    let inside = |child: &PatternChild| match child {
        PatternChild::Node(node) => has_choices(node),
        PatternChild::Field { node, .. } => has_choices(node),
        PatternChild::Token(_) | PatternChild::Anchor => false,
    };
    let branches = match &node.test {
        NodeTest::OneOf(branches) => branches.as_slice(),
        _ => &[],
    };
    node.quantifier != Quantifier::One
        || branches.iter().any(has_capture)
        || branches.iter().chain(&node.children).any(inside)
}

/// Whether Tree-sitter finds the same matches for a list of siblings.
///
/// Which runs of a repeated node count has changed between its versions. Since
/// 0.27, `(array (number)+ @n)` also finds those behind the first. So such a
/// node may have no captures, and no anchor beside it.
///
/// For `(parameters (identifier) . ")" @end)` Tree-sitter looks no further than
/// the first identifier, because no capture tells it from the others.
fn finds_all(children: &[PatternChild]) -> bool {
    // Of several choices Tree-sitter finds fewer combinations.
    let choices = children.iter().filter(|child| match child {
        PatternChild::Node(node) => has_choices(node),
        PatternChild::Field { node, .. } => has_choices(node),
        PatternChild::Token(_) | PatternChild::Anchor => false,
    });
    if choices.clone().count() > 1 && choices.clone().any(has_capture) {
        return false;
    }
    let mut is_behind_anchor = false;
    let mut children = children.iter().peekable();
    while let Some(child) = children.next() {
        let quantifier = match child {
            PatternChild::Anchor => {
                is_behind_anchor = true;
                continue;
            }
            PatternChild::Token(_) => Quantifier::One,
            PatternChild::Node(node) => node.quantifier,
            PatternChild::Field { node, .. } => node.quantifier,
        };
        let is_before_anchor = matches!(children.peek(), Some(PatternChild::Anchor));
        let repeats = matches!(quantifier, Quantifier::Plus | Quantifier::Star);
        let is_at_anchor = is_behind_anchor || is_before_anchor;
        if repeats && has_capture(child) || is_at_anchor && quantifier != Quantifier::One {
            return false;
        }
        is_behind_anchor = false;
        if is_before_anchor && !is_told_apart(child) {
            // Only an anchor at the end allows that.
            let mut behind = children.clone();
            behind.next();
            if behind.next().is_some() {
                return false;
            }
        }
    }
    true
}

/// Whether every match of this child holds its node itself under a name.
///
/// What Tree-sitter finds for `([(number) _] @a . (_) @b)` depends on the order
/// of the branches, so a wildcard beside other branches does not count.
fn is_told_apart(child: &PatternChild) -> bool {
    let node: &PatternNode = match child {
        PatternChild::Anchor | PatternChild::Token(_) => return false,
        PatternChild::Node(node) => node,
        PatternChild::Field { node, .. } => node,
    };
    if node.quantifier != Quantifier::One || node.children.last().is_some_and(ends_in_any) {
        return false;
    }
    let is_captured = node.capture.is_some();
    match &node.test {
        NodeTest::OneOf(branches) => branches.iter().all(|branch| {
            (is_captured || is_told_apart(branch))
                && !matches!(branch, PatternChild::Node(branch)
                    if !matches!(branch.test, NodeTest::Kind | NodeTest::Token(_)))
        }),
        _ => is_captured,
    }
}

/// Whether the last wildcard in this child also takes nodes without a name.
/// Tree-sitter lets an anchor behind the parent count such nodes then.
fn ends_in_any(child: &PatternChild) -> bool {
    let node: &PatternNode = match child {
        PatternChild::Anchor | PatternChild::Token(_) => return false,
        PatternChild::Node(node) => node,
        PatternChild::Field { node, .. } => node,
    };
    match &node.test {
        NodeTest::Any => true,
        NodeTest::OneOf(branches) => branches.iter().any(ends_in_any),
        _ => node.children.last().is_some_and(ends_in_any),
    }
}

/// Whether the pattern begins with a wildcard that has children. Tree-sitter
/// looks for the first child then, and takes its parent.
///
/// That parent may be one without a name, which is right only for the top node:
/// [`find`] checks it. So `is_top` leaves that one out.
fn begins_inside(node: &PatternNode, is_top: bool) -> bool {
    let inner = |child: &PatternChild| matches!(child, PatternChild::Node(node) if begins_inside(node, false));
    match &node.test {
        NodeTest::AnyNamed => !is_top && !node.children.is_empty(),
        NodeTest::Siblings => node.children.first().is_some_and(inner),
        NodeTest::OneOf(branches) => branches.iter().any(inner),
        _ => false,
    }
}

/// A match of one pattern. There can be one for each word of a text, so this is
/// small.
#[derive(Clone, Copy)]
struct Hit {
    /// The top node, or the parent of the siblings at the top.
    top: u32,
    /// The place of its captures.
    start: u32,
    count: u16,
    /// Not set if the document has no parent of the siblings.
    has_top: bool,
    /// Whether the predicates hold for it.
    holds: bool,
}

/// The matches of one pattern.
#[derive(Default)]
pub(super) struct Hits {
    hits: Vec<Hit>,
    /// Those of all matches, each in the order of the text.
    captures: Vec<(u32, u32)>,
}

/// The captures of a match by their names, in the order of the text. The second
/// number is that of the node.
pub(super) type Captures<'a> = &'a [(u32, u32)];

impl Hits {
    fn captures(&self, hit: Hit) -> Captures<'_> {
        let start = hit.start as usize;
        let captures = self.captures.get(start..start + usize::from(hit.count));
        captures.unwrap_or_default()
    }

    pub(super) fn len(&self) -> usize {
        self.hits.len()
    }

    /// The matches by their top nodes, and whether the predicates hold for each.
    pub(super) fn groups(
        &self,
    ) -> impl Iterator<Item = (NodeId, impl Iterator<Item = (Captures<'_>, bool)>)> {
        self.hits.chunk_by(|a, b| a.top == b.top).map(|hits| {
            let top = hits.first().map_or(0, |hit| hit.top);
            let hits = hits.iter().map(|hit| (self.captures(*hit), hit.holds));
            (NodeId::new(top as usize), hits)
        })
    }

    /// Bring them into the order of their top nodes, and those of one node into
    /// the order of their captures. Returns whether that order is certain.
    fn sort(&mut self, has_choices: bool) -> bool {
        let mut hits = std::mem::take(&mut self.hits);
        hits.sort_by(|a, b| {
            let (top, other) = ((a.top, a.has_top), (b.top, b.has_top));
            (top.cmp(&other)).then_with(|| order(self.captures(*a), self.captures(*b)))
        });
        let is_same_top =
            |hits: &[Hit]| matches!(hits, [a, b] if a.top == b.top && a.has_top == b.has_top);
        let is_certain = !has_choices || !hits.windows(2).any(is_same_top);
        self.hits = hits;
        is_certain
    }
}

/// Whether the predicates of the pattern with this number hold for these
/// captures.
pub(super) type Holds<'a> = &'a dyn Fn(usize, &[(u32, Node<'_>)]) -> bool;

/// The matches of each pattern that the engine can run, in the order of their
/// top nodes. None stands for a pattern that it can't run.
///
/// This asks about the predicates at once, as Tree-sitter does, when the node
/// and its text are close at hand.
pub(super) fn find(
    query: &Query,
    holds: Holds<'_>,
    document: &AdzeDocument,
    root: NodeId,
    range: Option<&Range<usize>>,
    root_only: bool,
) -> Vec<Option<Hits>> {
    find_all(query, holds, document, root, range, root_only).unwrap_or_default()
}

fn find_all(
    query: &Query,
    holds: Holds<'_>,
    document: &AdzeDocument,
    root: NodeId,
    range: Option<&Range<usize>>,
    root_only: bool,
) -> Option<Vec<Option<Hits>>> {
    let (tree, plans) = document.engine_search()?;
    let start_node = tree.node_at(Shape::Rules, root.as_usize())?;
    if !start_node.is_visible() {
        return None;
    }
    let plan = plans.get(query, document, tree)?;
    let extras = document.engine_extras();
    // For these, Tree-sitter asks whether the first child or sibling is in the
    // range, and not the top node. The caller leaves out the others.
    let begins_lower = |index: &usize| {
        (query.patterns.get(*index)).is_some_and(|pattern| match pattern.root.test {
            NodeTest::AnyNamed => !pattern.root.children.is_empty(),
            NodeTest::Siblings => true,
            _ => false,
        })
    };
    let range = range.filter(|_| !plan.patterns.iter().any(begins_lower));
    let limits = Limits {
        range: match range {
            Some(range) => {
                Some(u32::try_from(range.start).ok()?..range.end.min(u32::MAX as usize) as u32)
            }
            None => None,
        },
        only_root: root_only,
        open_matches: OPEN_MATCHES,
        passed: (&extras, &plan.passing),
    };
    let mut hits: Vec<Option<Hits>> = Vec::new();
    hits.resize_with(query.patterns.len(), || None);
    for index in &plan.patterns {
        *hits.get_mut(*index)? = Some(Hits::default());
    }
    let mut names = Vec::new();
    while let Some(name) = plan.query.capture_name(names.len() as u32) {
        names.push(Capture::named(name)?);
    }
    let mut numbers = tree.numbers(Shape::Rules);
    let mut number = |node: Node<'_>| u32::try_from(numbers.of(node)?).ok();
    let own_root = u32::try_from(root.as_usize()).ok()?;
    // For these, two matches never have the same top node.
    let finds_one: Vec<_> = (query.patterns.iter())
        .map(|pattern| {
            let is_simple = !matches!(pattern.root.test, NodeTest::Siblings | NodeTest::OneOf(_));
            is_simple && pattern.root.children.is_empty()
        })
        .collect();
    let mut own = Vec::new();
    let mut is_known = true;
    let is_complete = tree.search(&plan.query, start_node, &limits, |pattern, captures| {
        let read = || {
            let index = *plan.patterns.get(pattern)?;
            let hits = hits.get_mut(index)?.as_mut()?;
            let pattern = query.patterns.get(index)?;
            own.clear();
            let mut top = None;
            for (node, name) in captures {
                match *names.get(name as usize)? {
                    Capture::Own(id) => own.push((id, node)),
                    Capture::Top
                        if matches!(pattern.root.test, NodeTest::AnyNamed) && !node.is_named() =>
                    {
                        return Some(());
                    }
                    Capture::Top => top = Some(node),
                    Capture::Sibling if node == start_node => {}
                    Capture::Sibling => top = Some(node.parent(Shape::Visible)?),
                }
            }
            let holds = pattern.predicates.is_empty() || holds(index, &own);
            if !holds && *finds_one.get(index)? {
                return Some(());
            }
            let start = u32::try_from(hits.captures.len()).ok()?;
            for (id, node) in &own {
                hits.captures.push((*id, number(*node)?));
            }
            hits.hits.push(Hit {
                top: top.map_or(Some(own_root), &mut number)?,
                start,
                count: u16::try_from(own.len()).ok()?,
                has_top: top.is_some(),
                holds,
            });
            Some(())
        };
        is_known &= read().is_some();
    });
    if !is_complete || !is_known {
        return None;
    }
    for (pattern, found) in query.patterns.iter().zip(&mut hits) {
        if let Some(hits) = found
            && !hits.sort(has_choices(&pattern.root))
        {
            *found = None;
        }
    }
    if root_only {
        // Tree-sitter begins these below the root.
        for (index, hits) in hits.iter_mut().enumerate() {
            if begins_lower(&index) {
                *hits = None;
            }
        }
    }
    Some(hits)
}

/// The order of two matches with the same top node: first the one with the
/// earlier nodes, or the earlier names for them, and with more of both.
fn order(a: Captures<'_>, b: Captures<'_>) -> std::cmp::Ordering {
    let different = a.iter().zip(b).map(|(a, b)| (a.1, a.0).cmp(&(b.1, b.0)));
    (different.into_iter().find(|order| order.is_ne())).unwrap_or_else(|| b.len().cmp(&a.len()))
}
