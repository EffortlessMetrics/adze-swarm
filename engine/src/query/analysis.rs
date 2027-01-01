//! Finds out which patterns can match at all, and from which step on a pattern
//! is sure to match.

use super::tables::{
    Lookahead, for_each_alias, for_each_lookahead, insert_sorted, search_sorted, subtypes,
};
use super::*;
use std::cmp::Ordering;

const MAX_PREDECESSORS: usize = 256;
const MAX_DEPTH: usize = 8;
const MAX_ITERATIONS: u32 = 256;
/// No subgraph.
const NO_GRAPH: u16 = u16::MAX;

/// `AnalysisStateEntry`.
#[derive(Clone, Copy)]
struct StackEntry {
    parse_state: TSStateId,
    parent_symbol: TSSymbol,
    child_index: u16,
    field: TSFieldId,
    done: bool,
}

impl StackEntry {
    const EMPTY: Self = Self {
        parse_state: 0,
        parent_symbol: 0,
        child_index: 0,
        field: 0,
        done: false,
    };

    /// For the comparison of [`AnalysisState`].
    fn key(self) -> u64 {
        u64::from(self.child_index) << 48
            | u64::from(self.parent_symbol) << 32
            | u64::from(self.parse_state) << 16
            | u64::from(self.field)
    }
}

/// `AnalysisState`: a place in a node that the grammar could make.
#[derive(Clone, Copy)]
struct AnalysisState {
    stack: [StackEntry; MAX_DEPTH],
    depth: u16,
    step_index: u16,
    root_symbol: TSSymbol,
}

impl AnalysisState {
    const EMPTY: Self = Self {
        stack: [StackEntry::EMPTY; MAX_DEPTH],
        depth: 0,
        step_index: 0,
        root_symbol: 0,
    };

    fn new(step_index: u16, parse_state: TSStateId, symbol: TSSymbol) -> Self {
        let mut state = Self {
            depth: 1,
            step_index,
            root_symbol: symbol,
            ..Self::EMPTY
        };
        let top = state.top_mut();
        top.parse_state = parse_state;
        top.parent_symbol = symbol;
        state
    }

    #[inline]
    fn entries(&self) -> &[StackEntry] {
        (self.stack.get(..usize::from(self.depth))).unwrap_or(&self.stack)
    }

    /// `analysis_state__top`. The first entry if there is none.
    #[inline]
    fn top(&self) -> &StackEntry {
        let [first, others @ ..] = &self.stack;
        let index = usize::from(self.depth).checked_sub(2);
        index.and_then(|index| others.get(index)).unwrap_or(first)
    }

    /// [`Self::top`], to change it.
    #[inline]
    fn top_mut(&mut self) -> &mut StackEntry {
        let [first, others @ ..] = &mut self.stack;
        let index = usize::from(self.depth).checked_sub(2);
        (index.and_then(|index| others.get_mut(index))).unwrap_or(first)
    }

    /// `analysis_state__recursion_depth`.
    fn recursion_depth(&self) -> u32 {
        let entries = self.entries();
        let is_repeated = |(index, entry): &(usize, &StackEntry)| {
            (entries.iter().take(*index)).any(|other| other.parent_symbol == entry.parent_symbol)
        };
        entries.iter().enumerate().filter(is_repeated).count() as u32
    }

    /// `analysis_state__compare`.
    fn compare(&self, other: &Self) -> Ordering {
        if self.depth < other.depth {
            return Ordering::Greater;
        }
        let entries = self.stack.iter().zip(&other.stack);
        for (entry, other) in entries.take(other.depth.into()) {
            match entry.key().cmp(&other.key()) {
                Ordering::Equal => {}
                different => return different,
            }
        }
        if self.depth > other.depth {
            return Ordering::Less;
        }
        self.step_index.cmp(&other.step_index)
    }
}

/// `AnalysisStateSet`: sorted places of states in a [`Pool`].
type StateSet = Vec<u32>;

/// The states of all sets.
#[derive(Default)]
struct Pool {
    states: Vec<AnalysisState>,
    free: Vec<u32>,
}

impl Pool {
    fn get(&self, id: u32) -> &AnalysisState {
        let state = self.states.get(id as usize);
        debug_assert!(state.is_some(), "no such state");
        state.unwrap_or(&AnalysisState::EMPTY)
    }

    fn store(&mut self, state: &AnalysisState) -> u32 {
        if let Some(id) = self.free.pop()
            && let Some(place) = self.states.get_mut(id as usize)
        {
            *place = *state;
            return id;
        }
        self.states.push(*state);
        (self.states.len() - 1) as u32
    }

    /// `analysis_state_set__insert_sorted`.
    fn insert(&mut self, set: &mut StateSet, state: &AnalysisState) {
        if let Err(index) = search_sorted(set, |id| self.get(*id).compare(state)) {
            let id = self.store(state);
            set.insert(index, id);
        }
    }

    /// `analysis_state_set__clear`.
    fn clear(&mut self, set: &mut StateSet) {
        self.free.append(set);
    }
}

/// `QueryAnalysis`.
#[derive(Default)]
struct Analysis {
    states: StateSet,
    next_states: StateSet,
    deeper_states: StateSet,
    pool: Pool,
    /// Steps where a match can come to an end.
    final_steps: Vec<u16>,
    /// Symbols of nodes in which the whole pattern can match.
    finished_symbols: Vec<TSSymbol>,
    did_abort: bool,
}

/// `AnalysisSubgraphNode`. The order is that of Tree-sitter.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct GraphNode {
    state: TSStateId,
    /// Seven bits, as in Tree-sitter.
    child_index: u8,
    done: bool,
    production: u16,
}

/// `AnalysisSubgraph`: the parse states inside the nodes of one symbol.
struct Graph {
    symbol: TSSymbol,
    start_states: Vec<TSStateId>,
    nodes: Vec<GraphNode>,
}

/// `StatePredecessorMap`: for each state, a count and that many states.
struct Predecessors(Vec<[TSStateId; MAX_PREDECESSORS + 1]>);

impl Predecessors {
    fn new(state_count: u16) -> Self {
        Self(vec![[0; MAX_PREDECESSORS + 1]; usize::from(state_count)])
    }

    fn add(&mut self, state: TSStateId, predecessor: TSStateId) {
        let Some([count, states @ ..]) = self.0.get_mut(usize::from(state)) else {
            return;
        };
        let size = usize::from(*count);
        let last = size.checked_sub(1).and_then(|last| states.get(last));
        if last != Some(&predecessor)
            && let Some(place) = states.get_mut(size)
        {
            *place = predecessor;
            *count += 1;
        }
    }

    fn get(&self, state: TSStateId) -> &[TSStateId] {
        let Some([count, states @ ..]) = self.0.get(usize::from(state)) else {
            return &[];
        };
        states.get(..usize::from(*count)).unwrap_or(states)
    }
}

/// All subgraphs of a query.
struct Graphs {
    /// Sorted by symbol.
    graphs: Vec<Graph>,
    /// For each symbol of the grammar, the place of its graph, or
    /// [`NO_GRAPH`]. The last one is for an error.
    places: Vec<u16>,
}

impl Graphs {
    fn place(places: &[u16], symbol: TSSymbol) -> Option<usize> {
        let place = *places.get(usize::from(symbol)).or(places.last())?;
        (place != NO_GRAPH).then(|| place.into())
    }

    fn get(&self, symbol: TSSymbol) -> Option<&Graph> {
        self.graphs.get(Self::place(&self.places, symbol)?)
    }

    /// Scan the parse table for the states where nodes of these symbols and of
    /// all hidden ones begin, go on and end.
    fn new(language: Lang, mut symbols: Vec<TSSymbol>) -> Self {
        let hidden = language.token_count() as u16..language.symbol_count() as u16;
        symbols.extend(hidden.filter(|symbol| !language.symbol_metadata(*symbol).visible));
        symbols.sort_unstable();
        symbols.dedup();
        let count = tables::symbol_count(language) as usize;
        let mut places = vec![NO_GRAPH; count + 1];
        let set_places = |places: &mut [u16], graphs: &mut dyn Iterator<Item = TSSymbol>| {
            places.fill(NO_GRAPH);
            for (place, symbol) in graphs.enumerate() {
                if let Some(own) = places.get_mut(usize::from(symbol).min(count)) {
                    *own = place as u16;
                }
            }
        };
        set_places(&mut places, &mut symbols.iter().copied());
        let mut graphs: Vec<Graph> = (symbols.into_iter())
            .map(|symbol| Graph {
                symbol,
                start_states: Vec::new(),
                nodes: Vec::new(),
            })
            .collect();

        // For each symbol of the grammar, the graphs of its names in the tree.
        let mut targets = vec![Vec::new(); language.symbol_count() as usize];
        for_each_alias(language, |symbol, alias| {
            if let Some(targets) = targets.get_mut(usize::from(symbol)) {
                targets.extend(Self::place(&places, alias));
            }
        });

        let state_count = language.state_count() as u16;
        let mut predecessors = Predecessors::new(state_count);
        for state in 1..state_count {
            let is_primary = language.state_is_primary(state);
            for_each_lookahead(language, state, |symbol, lookahead| match lookahead {
                Lookahead::Actions(actions) => {
                    for action in actions {
                        // SAFETY: each action begins with its kind.
                        let kind = unsafe { action.kind };
                        if kind == ACTION_REDUCE {
                            // SAFETY: the kind says so.
                            let reduce = unsafe { action.reduce };
                            let targets = targets.get(usize::from(reduce.symbol));
                            for target in targets.into_iter().flatten() {
                                if let Some(Graph { nodes, .. }) = graphs.get_mut(*target)
                                    && nodes.last().is_none_or(|node| node.state != state)
                                {
                                    nodes.push(GraphNode {
                                        state,
                                        child_index: reduce.child_count & 0x7f,
                                        done: true,
                                        production: reduce.production_id,
                                    });
                                }
                            }
                        } else if kind == ACTION_SHIFT {
                            // SAFETY: the kind says so.
                            let shift = unsafe { action.shift };
                            if !shift.extra {
                                predecessors.add(shift.state, state);
                            }
                        }
                    }
                }
                Lookahead::Next(next) => {
                    if next != state {
                        predecessors.add(next, state);
                    }
                    if is_primary {
                        for target in targets.get(usize::from(symbol)).into_iter().flatten() {
                            if let Some(Graph { start_states, .. }) = graphs.get_mut(*target)
                                && start_states.last() != Some(&state)
                            {
                                start_states.push(state);
                            }
                        }
                    }
                }
            });
        }

        graphs.retain(|graph| !graph.nodes.is_empty());
        set_places(&mut places, &mut graphs.iter().map(|graph| graph.symbol));
        // From the last states, go back to all others.
        let mut seen = std::collections::HashSet::new();
        for graph in &mut graphs {
            seen.clear();
            seen.extend(graph.nodes.iter().copied());
            let mut next = 0;
            while let Some(&node) = graph.nodes.get(next) {
                next += 1;
                if node.child_index <= 1 {
                    continue;
                }
                for &state in predecessors.get(node.state) {
                    let predecessor = GraphNode {
                        state,
                        child_index: node.child_index - 1,
                        done: false,
                        production: node.production,
                    };
                    if seen.insert(predecessor) {
                        graph.nodes.push(predecessor);
                    }
                }
            }
            graph.nodes.sort_unstable();
        }
        Self { graphs, places }
    }
}

impl TSQuery {
    /// The steps below a step.
    fn child_steps(&self, index: usize) -> std::ops::Range<usize> {
        let depth = step_at(&self.steps, index).depth;
        let start = index + 1;
        let count = (self.steps.get(start..).unwrap_or_default().iter())
            .take_while(|step| step.depth != PATTERN_DONE && step.depth > depth)
            .count();
        start..start + count
    }

    /// The place in the text of this step or of the next one that has one.
    fn offset_of_step(&self, step: u16) -> u32 {
        let index = search_sorted(&self.step_offsets, |offset| offset.step_index.cmp(&step));
        let index = index.unwrap_or_else(|index| index);
        (self.step_offsets.get(index).or(self.step_offsets.last()))
            .map_or(0, |offset| offset.byte_offset)
    }

    /// `ts_query__analyze_patterns`. On an error, the place of the step that
    /// cannot match.
    pub(super) fn analyze_patterns(&mut self) -> Result<(), u32> {
        let parents = self.mark_steps()?;
        let language = self.language;
        let symbols = (parents.iter())
            .map(|parent| step_at(&self.steps, *parent).symbol)
            .collect();
        let graphs = Graphs::new(language, symbols);
        let mut analysis = Analysis::default();
        for &parent in &parents {
            self.analyze_parent(&graphs, &mut analysis, parent)?;
        }
        self.mark_predicate_captures();
        self.propagate_fallibility();
        self.find_rootless_patterns(&graphs, &mut analysis);
        Ok(())
    }

    /// Set what the steps say about themselves, and return those with children.
    fn mark_steps(&mut self) -> Result<Vec<usize>, u32> {
        let mut parents = Vec::new();
        for index in 0..self.steps.len() {
            let step = *step_at(&self.steps, index);
            let guaranteed = flag::ROOT_GUARANTEED | flag::PARENT_GUARANTEED;
            if step.depth == PATTERN_DONE {
                self.edit_step(index, |step| step.flags |= guaranteed);
                continue;
            }
            let is_wildcard = step.symbol == WILDCARD;
            let mut has_captures = step.is_captured();
            let children = self.child_steps(index);
            for child in self.steps.get_mut(children.clone()).unwrap_or_default() {
                has_captures |= child.is_captured();
                if !is_wildcard {
                    child.flags |= guaranteed;
                }
            }
            let captures = flag::CONTAINS_CAPTURES * u16::from(has_captures);
            self.edit_step(index, |step| {
                step.flags = step.flags & !flag::CONTAINS_CAPTURES | captures;
            });
            if children.is_empty() {
                continue;
            }
            if !is_wildcard {
                parents.push(index);
            } else if step.supertype != 0
                && self.language.abi_version() >= LANGUAGE_VERSION_WITH_RESERVED_WORDS
            {
                // All children have to be subtypes.
                let subtypes = subtypes(self.language, step.supertype);
                for child in children {
                    let Step { symbol, depth, .. } = *step_at(&self.steps, child);
                    if depth == step.depth + 1
                        && symbol != WILDCARD
                        && !subtypes.contains(&symbol)
                        && let Some(offset) = (self.step_offsets.iter())
                            .find(|offset| usize::from(offset.step_index) >= child)
                    {
                        return Err(offset.byte_offset);
                    }
                }
            }
        }
        Ok(parents)
    }

    /// Find out whether the children of a step can match, and which of them can
    /// fail.
    fn analyze_parent(
        &mut self,
        graphs: &Graphs,
        analysis: &mut Analysis,
        parent: usize,
    ) -> Result<(), u32> {
        let Step { symbol, depth, .. } = *step_at(&self.steps, parent);
        if symbol == SYM_ERROR {
            return Ok(());
        }
        let first_child = (parent + 1) as u16;
        // A token has no children.
        let graph = (graphs.get(symbol)).ok_or_else(|| self.offset_of_step(first_child))?;
        let Analysis { pool, states, .. } = analysis;
        pool.clear(states);
        pool.clear(&mut analysis.deeper_states);
        for state in &graph.start_states {
            states.push(pool.store(&AnalysisState::new(first_child, *state, symbol)));
        }
        analysis.did_abort = false;
        self.perform_analysis(graphs, analysis, true);

        let guaranteed = flag::ROOT_GUARANTEED | flag::PARENT_GUARANTEED;
        let children = self.child_steps(parent);
        if analysis.did_abort {
            for step in self.steps.get_mut(children).unwrap_or_default() {
                if !step.has(flag::DEAD_END) {
                    step.flags &= !guaranteed;
                }
            }
            return Ok(());
        }
        if analysis.finished_symbols.is_empty() {
            let step = analysis.final_steps.last().copied();
            return Err(self.offset_of_step(step.unwrap_or(parent as u16)));
        }
        for index in &analysis.final_steps {
            self.edit_step((*index).into(), |step| {
                if step.depth != PATTERN_DONE && step.depth > depth && !step.has(flag::DEAD_END) {
                    step.flags &= !guaranteed;
                }
            });
        }
        Ok(())
    }

    /// `ts_query__perform_analysis`: follow all ways through the nodes that the
    /// grammar can make. `can_stop` says that an aborted analysis has no use.
    fn perform_analysis(&self, graphs: &Graphs, analysis: &mut Analysis, can_stop: bool) {
        let mut recursion_limit = 0;
        let mut last_final_step_count = 0;
        analysis.final_steps.clear();
        analysis.finished_symbols.clear();
        let mut iteration = 0;
        loop {
            if iteration == MAX_ITERATIONS {
                analysis.did_abort = true;
                break;
            }
            iteration += 1;
            if analysis.states.is_empty() {
                // Allow more recursion if the last limit led to anything new.
                if !analysis.deeper_states.is_empty()
                    && analysis.final_steps.len() > last_final_step_count
                {
                    last_final_step_count = analysis.final_steps.len();
                    recursion_limit += 1;
                    std::mem::swap(&mut analysis.states, &mut analysis.deeper_states);
                    continue;
                }
                break;
            }
            analysis.pool.clear(&mut analysis.next_states);
            let mut index = 0;
            while let Some(&id) = analysis.states.get(index) {
                let state = *analysis.pool.get(id);
                index += 1;
                // Advance only those states that are behind the others.
                if let Some(last) = analysis.next_states.last() {
                    match state.compare(analysis.pool.get(*last)) {
                        Ordering::Equal => {
                            // It is there, but the order of the states has
                            // cycles, so that the search can miss it. Then
                            // Tree-sitter has it twice.
                            analysis.pool.insert(&mut analysis.next_states, &state);
                            continue;
                        }
                        Ordering::Greater => {
                            // This one and those behind it.
                            for id in analysis.states.iter().skip(index - 1) {
                                let state = *analysis.pool.get(*id);
                                let id = analysis.pool.store(&state);
                                analysis.next_states.push(id);
                            }
                            break;
                        }
                        Ordering::Less => {}
                    }
                }
                self.advance_analysis(graphs, analysis, &state, recursion_limit);
                if analysis.did_abort && can_stop {
                    return;
                }
            }
            std::mem::swap(&mut analysis.states, &mut analysis.next_states);
        }
    }

    /// Advance one state by each child that the grammar allows there.
    fn advance_analysis(
        &self,
        graphs: &Graphs,
        analysis: &mut Analysis,
        state: &AnalysisState,
        recursion_limit: u32,
    ) {
        let language = self.language;
        let top = state.top();
        let Some(graph) = graphs.get(top.parent_symbol) else {
            return;
        };
        let parse_state = top.parse_state;
        let child_index = (top.child_index & 0x7f) as u8;
        let next_child_index = (child_index + 1) & 0x7f;
        for_each_lookahead(language, parse_state, |symbol, lookahead| {
            let (next_state, next_index) = match lookahead {
                Lookahead::Actions(actions) => {
                    let Some(action) = actions.last() else { return };
                    // SAFETY: each action begins with its kind, which says what
                    // else there is.
                    unsafe {
                        if action.kind != ACTION_SHIFT {
                            return;
                        }
                        if action.shift.extra {
                            (parse_state, child_index)
                        } else {
                            (action.shift.state, next_child_index)
                        }
                    }
                }
                Lookahead::Next(next) => (next, next_child_index),
            };
            let start = (graph.nodes)
                .partition_point(|node| (node.state, node.child_index) < (next_state, next_index));
            for node in graph.nodes.get(start..).unwrap_or_default() {
                if (node.state, node.child_index) != (next_state, next_index) {
                    break;
                }
                self.advance_into_child(
                    analysis,
                    state,
                    symbol,
                    *node,
                    parse_state,
                    recursion_limit,
                );
            }
        });
    }

    fn advance_into_child(
        &self,
        analysis: &mut Analysis,
        state: &AnalysisState,
        symbol: TSSymbol,
        node: GraphNode,
        parse_state: TSStateId,
        recursion_limit: u32,
    ) {
        let language = self.language;
        let step = step_at(&self.steps, state.step_index);
        let top = state.top();
        let child_index = top.child_index;
        let alias = language.alias_at(node.production, child_index.into());
        let visible_symbol = if alias != 0 {
            alias
        } else if language.symbol_metadata(symbol).visible {
            language.public_symbol(symbol)
        } else {
            0
        };
        let field = || match top.field {
            0 => (language.field_map(node.production).iter())
                .find(|entry| !entry.inherited && u16::from(entry.child_index) == child_index)
                .map_or(0, |entry| entry.field_id),
            field => field,
        };

        let mut does_match = false;
        let mut is_hidden = false;
        if step.symbol == SYM_ERROR {
            // An error can be anywhere.
            does_match = true;
        } else if visible_symbol != 0 {
            let has_symbol = if step.symbol == WILDCARD {
                !step.has(flag::NAMED) || language.symbol_metadata(visible_symbol).named
            } else {
                step.symbol == visible_symbol
            };
            let is_in_supertype =
                || (state.entries().iter()).any(|entry| entry.parent_symbol == step.supertype);
            does_match = has_symbol
                && (step.field == 0 || step.field == field())
                && (step.supertype == 0 || is_in_supertype());
        } else {
            is_hidden = u32::from(symbol) >= language.token_count();
        }
        if !does_match && !is_hidden && node.state == parse_state {
            return;
        }

        // A state behind this child.
        let mut next = *state;
        let next_top = next.top_mut();
        next_top.child_index = node.child_index.into();
        next_top.parse_state = node.state;
        next_top.done |= node.done;
        if is_hidden {
            // Go into a hidden child. Its parent needs no entry any more if this
            // is the last child.
            if !next.top().done {
                if usize::from(next.depth) + 1 >= MAX_DEPTH {
                    analysis.did_abort = true;
                    return;
                }
                next.depth += 1;
            }
            *next.top_mut() = StackEntry {
                parse_state,
                parent_symbol: symbol,
                child_index: 0,
                field: field(),
                done: false,
            };
            if next.recursion_depth() > recursion_limit {
                (analysis.pool).insert(&mut analysis.deeper_states, &next);
                return;
            }
        }
        while next.depth > 0 && next.top().done {
            next.depth -= 1;
        }

        if does_match {
            // Behind all steps below this one.
            loop {
                next.step_index = next.step_index.wrapping_add(1);
                let depth = step_at(&self.steps, next.step_index).depth;
                if depth == PATTERN_DONE || depth <= step.depth {
                    break;
                }
            }
        } else if node.state == parse_state {
            return;
        }
        while let Some(next_step) = self.steps.get(usize::from(next.step_index)) {
            // Repetitions make no difference here.
            if next_step.has(flag::PASS_THROUGH) {
                next.step_index = next.step_index.wrapping_add(1);
                continue;
            }
            if !next_step.has(flag::DEAD_END) {
                if next_step.depth != step.depth {
                    insert_sorted(&mut analysis.finished_symbols, state.root_symbol);
                } else if next.depth == 0 {
                    insert_sorted(&mut analysis.final_steps, next.step_index);
                } else {
                    analysis.pool.insert(&mut analysis.next_states, &next);
                }
            }
            if !does_match
                || next_step.alternative == NONE
                || next_step.alternative <= next.step_index
            {
                break;
            }
            next.step_index = next_step.alternative;
        }
    }

    /// The captures in predicates can make a match fail.
    fn mark_predicate_captures(&mut self) {
        for pattern in &self.patterns {
            let range = |slice: Slice| {
                let start = slice.offset as usize;
                start..start + slice.length as usize
            };
            let predicates = self.predicate_steps.get(range(pattern.predicate_steps));
            let captures: Vec<u32> = (predicates.unwrap_or_default().iter())
                .filter(|step| step.kind == PREDICATE_STEP_CAPTURE)
                .map(|step| step.value_id)
                .collect();
            let steps = self.steps.get_mut(range(pattern.steps));
            for step in steps.unwrap_or_default() {
                let mut own = step.captures.iter().take_while(|capture| **capture != NONE);
                if own.any(|capture| captures.contains(&u32::from(*capture))) {
                    step.flags &= !flag::ROOT_GUARANTEED;
                }
            }
        }
    }

    /// If a step can fail, the match is not sure at the steps before it.
    fn propagate_fallibility(&mut self) {
        let mut done = self.steps.is_empty();
        while !done {
            done = true;
            for index in (1..self.steps.len()).rev() {
                let mut step = step_at(&self.steps, index);
                if step.depth == PATTERN_DONE {
                    continue;
                }
                let mut count = 0;
                let is_sure = loop {
                    if step.has(flag::ROOT_GUARANTEED) {
                        break true;
                    }
                    count += 1;
                    if step.alternative == NONE
                        || usize::from(step.alternative) < index
                        || count > self.steps.len()
                    {
                        break false;
                    }
                    step = step_at(&self.steps, step.alternative);
                };
                if !is_sure
                    && let Some(previous) = self.steps.get_mut(index - 1)
                    && !previous.has(flag::DEAD_END)
                    && previous.depth != PATTERN_DONE
                    && previous.has(flag::ROOT_GUARANTEED)
                {
                    previous.flags &= !flag::ROOT_GUARANTEED;
                    done = false;
                }
            }
        }
    }

    /// Find the repetitions in which a pattern with several roots can match. The
    /// cursor must not skip them.
    fn find_rootless_patterns(&mut self, graphs: &Graphs, analysis: &mut Analysis) {
        analysis.did_abort = false;
        let mut index = 0;
        while let Some(&entry) = self.pattern_map.get(index) {
            index += 1;
            let symbol = self.first_step(&entry).symbol;
            if entry.is_rooted || symbol == WILDCARD {
                continue;
            }
            let Analysis { pool, states, .. } = analysis;
            pool.clear(states);
            pool.clear(&mut analysis.deeper_states);
            for graph in &graphs.graphs {
                let metadata = self.language.symbol_metadata(graph.symbol);
                if metadata.visible || metadata.named {
                    continue;
                }
                for state in &graph.start_states {
                    let state = AnalysisState::new(entry.step_index, *state, graph.symbol);
                    states.push(pool.store(&state));
                }
            }
            self.perform_analysis(graphs, analysis, false);
            if !analysis.finished_symbols.is_empty()
                && let Some(pattern) = self.patterns.get_mut(usize::from(entry.pattern_index))
            {
                pattern.is_non_local = true;
            }
            for symbol in &analysis.finished_symbols {
                insert_sorted(&mut self.repeat_symbols_with_rootless_patterns, *symbol);
            }
        }
    }
}
