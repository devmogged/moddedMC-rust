//! Refined Storage v3.2.1 autocrafting engine (`refinedstorage-autocrafting-api`):
//! the recursive `CraftingTree` calculator, the `TaskPlan` it produces, and
//! `TaskImpl` with its internal and external task patterns. Resources are a
//! generic key so the engine stays free of world access.

use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ingredient<K> {
    pub amount: u64,
    pub inputs: Vec<K>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout<K> {
    pub ingredients: Vec<Ingredient<K>>,
    pub outputs: Vec<(K, u64)>,
    pub byproducts: Vec<(K, u64)>,
    pub external: bool,
}

impl<K: PartialEq> Layout<K> {
    fn output_per_iteration(&self, resource: &K) -> u64 {
        self.outputs
            .iter()
            .filter(|(key, _)| key == resource)
            .map(|(_, amount)| *amount)
            .sum()
    }
}

/// A physical PatternState UUID; old, recipe-only cards have no recorded ID.
pub type MappingId = [i32; 4];

/// `PatternRepository`: patterns by output, highest priority first.
pub trait Repository<K> {
    fn by_output(&self, resource: &K) -> Vec<usize>;
    fn layout(&self, pattern: usize) -> &Layout<K>;
    fn mapping(&self, _: usize) -> Option<MappingId> {
        None
    }
}

/// Order-preserving `MutableResourceList`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List<K>(Vec<(K, u64)>);

impl<K> Default for List<K> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: Clone + PartialEq> List<K> {
    pub fn get(&self, resource: &K) -> u64 {
        self.0
            .iter()
            .find(|(key, _)| key == resource)
            .map_or(0, |(_, amount)| *amount)
    }
    pub fn add(&mut self, resource: &K, amount: u64) {
        if amount == 0 {
            return;
        }
        match self.0.iter_mut().find(|(key, _)| key == resource) {
            Some((_, existing)) => *existing = existing.saturating_add(amount),
            None => self.0.push((resource.clone(), amount)),
        }
    }
    /// Removing at least the stored amount drops the entry, as the source does.
    pub fn remove(&mut self, resource: &K, amount: u64) {
        if let Some(index) = self.0.iter().position(|(key, _)| key == resource) {
            if self.0[index].1 > amount {
                self.0[index].1 -= amount;
            } else {
                self.0.remove(index);
            }
        }
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn entries(&self) -> &[(K, u64)] {
        &self.0
    }
}

impl<K: Clone + PartialEq> FromIterator<(K, u64)> for List<K> {
    fn from_iter<T: IntoIterator<Item = (K, u64)>>(iter: T) -> Self {
        let mut list = Self::default();
        for (key, amount) in iter {
            list.add(&key, amount);
        }
        list
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Amount {
    iterations: u64,
    per_iteration: u64,
}

impl Amount {
    fn of<K: PartialEq>(layout: &Layout<K>, resource: &K, requested: u64) -> Option<Self> {
        let per_iteration = layout.output_per_iteration(resource);
        (per_iteration > 0 && requested > 0).then(|| Self {
            iterations: (requested - 1) / per_iteration + 1,
            per_iteration,
        })
    }
    fn total(self) -> Option<u64> {
        self.iterations.checked_mul(self.per_iteration)
    }
}

#[derive(Debug)]
enum Abort {
    Overflow,
    Cycle(usize),
}

#[derive(Clone)]
struct CraftingState<K> {
    storage: List<K>,
    internal: List<K>,
}

#[derive(Clone)]
struct ResourceState<K> {
    resource: K,
    in_storage: u64,
    in_internal: u64,
}

impl<K: Clone + PartialEq> CraftingState<K> {
    fn resource(&self, resource: &K) -> ResourceState<K> {
        ResourceState {
            resource: resource.clone(),
            in_storage: self.storage.get(resource),
            in_internal: self.internal.get(resource),
        }
    }
    fn add_outputs(&mut self, layout: &Layout<K>, amount: Amount) -> Result<(), Abort> {
        for (output, per) in &layout.outputs {
            let total = per.checked_mul(amount.iterations).ok_or(Abort::Overflow)?;
            self.internal.add(output, total);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternPlan<K> {
    pub root: bool,
    pub iterations: u64,
    /// Ingredient index to the resources chosen for it, in use order.
    pub ingredients: BTreeMap<usize, List<K>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan<K> {
    pub resource: K,
    pub amount: u64,
    pub root_pattern: usize,
    pub patterns: Vec<(usize, PatternPlan<K>)>,
    pub initial_requirements: List<K>,
}

/// `PreviewType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewType {
    Success,
    MissingResources,
    CycleDetected,
    Overflow,
    NotAvailable,
}

/// `PreviewItem`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewItem<K> {
    pub resource: K,
    pub available: u64,
    pub missing: u64,
    pub to_craft: u64,
}

/// `Preview`: items in the order the calculation first met them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview<K> {
    pub kind: PreviewType,
    pub items: Vec<PreviewItem<K>>,
    pub outputs_of_pattern_with_cycle: Vec<(K, u64)>,
}

/// One released TreePreviewNode: the same component-bearing resource can have a
/// different requirement in each of its parent recipes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewNode<K> {
    pub item: PreviewItem<K>,
    pub needed: u64,
    pub children: Vec<Self>,
}

impl<K: Clone + PartialEq> PreviewNode<K> {
    fn new(resource: &K, needed: u64, to_craft: u64) -> Self {
        Self {
            item: PreviewItem {
                resource: resource.clone(),
                available: 0,
                missing: 0,
                to_craft,
            },
            needed,
            children: Vec::new(),
        }
    }

    fn child(&mut self, resource: &K) -> &mut Self {
        let index = self
            .children
            .iter()
            .position(|node| &node.item.resource == resource)
            .unwrap_or_else(|| {
                self.children.push(Self::new(resource, 0, 0));
                self.children.len() - 1
            });
        &mut self.children[index]
    }

    fn merge(&mut self, node: Self) {
        let child = self.child(&node.item.resource);
        child.needed = child.needed.saturating_add(node.needed);
        child.item.to_craft = child.item.to_craft.saturating_add(node.item.to_craft);
        child.item.available = child.item.available.saturating_add(node.item.available);
        child.item.missing = child.item.missing.saturating_add(node.item.missing);
        for grandchild in node.children {
            child.merge(grandchild);
        }
    }
}

/// `MutableTaskPlan` and `PreviewBuilder` in one: the calculation copies and
/// adopts both at the same points, so one builder carries both listeners' data.
#[derive(Clone)]
struct PlanBuilder<K> {
    root: Option<(usize, K, u64)>,
    patterns: Vec<(usize, PatternPlan<K>)>,
    initial: List<K>,
    missing: bool,
    preview: Vec<PreviewItem<K>>,
    tree: Option<PreviewNode<K>>,
}

impl<K: Clone + PartialEq> PlanBuilder<K> {
    fn item(&mut self, resource: &K) -> &mut PreviewItem<K> {
        let index = match self
            .preview
            .iter()
            .position(|item| item.resource == *resource)
        {
            Some(index) => index,
            None => {
                self.preview.push(PreviewItem {
                    resource: resource.clone(),
                    available: 0,
                    missing: 0,
                    to_craft: 0,
                });
                self.preview.len() - 1
            }
        };
        &mut self.preview[index]
    }
    fn child(&self, pattern: usize, resource: &K, total: u64, iterations: u64) -> Self {
        // Each attempted child has its own listener. Failed alternative recipes
        // must not leak their inputs into the parent, even when the key matches.
        let mut copy = Self {
            root: self.root.clone(),
            patterns: self.patterns.clone(),
            initial: self.initial.clone(),
            missing: self.missing,
            preview: self.preview.clone(),
            tree: self
                .tree
                .as_ref()
                .map(|_| PreviewNode::new(resource, 0, total)),
        };
        let item = copy.item(resource);
        item.to_craft = item.to_craft.saturating_add(total);
        copy.root
            .get_or_insert_with(|| (pattern, resource.clone(), total));
        let root = copy
            .root
            .as_ref()
            .is_some_and(|(root, _, _)| *root == pattern);
        match copy.patterns.iter_mut().find(|(id, _)| *id == pattern) {
            Some((_, plan)) => plan.iterations = plan.iterations.saturating_add(iterations),
            None => copy.patterns.push((
                pattern,
                PatternPlan {
                    root,
                    iterations,
                    ingredients: BTreeMap::new(),
                },
            )),
        }
        copy
    }
    fn used(&mut self, pattern: usize, index: usize, resource: &K, amount: u64) {
        if let Some(node) = &mut self.tree {
            let child = node.child(resource);
            child.needed = child.needed.saturating_add(amount);
        }
        if let Some((_, plan)) = self.patterns.iter_mut().find(|(id, _)| *id == pattern) {
            plan.ingredients
                .entry(index)
                .or_default()
                .add(resource, amount);
        }
    }
    fn adopt(&mut self, mut chosen: Self) {
        if let (Some(mut parent), Some(child)) = (self.tree.take(), chosen.tree.take()) {
            parent.merge(child);
            chosen.tree = Some(parent);
        }
        *self = chosen;
    }

    fn finish(self) -> Option<Plan<K>> {
        let (root_pattern, resource, amount) = self.root.filter(|_| !self.missing)?;
        Some(Plan {
            resource,
            amount,
            root_pattern,
            patterns: self.patterns,
            initial_requirements: self.initial,
        })
    }
}

struct Calculation<'r, K, R> {
    repository: &'r R,
    active: Vec<usize>,
    _key: std::marker::PhantomData<K>,
}

impl<K: Clone + PartialEq, R: Repository<K>> Calculation<'_, K, R> {
    /// `CraftingTree.calculate`; `Ok(false)` is MISSING_RESOURCES.
    fn tree(
        &mut self,
        pattern: usize,
        amount: Amount,
        state: &mut CraftingState<K>,
        plan: &mut PlanBuilder<K>,
    ) -> Result<bool, Abort> {
        if self.active.contains(&pattern) {
            return Err(Abort::Cycle(pattern));
        }
        self.active.push(pattern);
        let layout = self.repository.layout(pattern);
        let mut success = true;
        for (index, ingredient) in layout.ingredients.iter().enumerate() {
            if !self.ingredient(pattern, index, ingredient, amount, state, plan)? {
                success = false;
                break;
            }
        }
        state.add_outputs(layout, amount)?;
        self.active.retain(|active| *active != pattern);
        Ok(success)
    }

    fn ingredient(
        &mut self,
        pattern: usize,
        index: usize,
        ingredient: &Ingredient<K>,
        amount: Amount,
        state: &mut CraftingState<K>,
        plan: &mut PlanBuilder<K>,
    ) -> Result<bool, Abort> {
        // `IngredientState`: a stable sort taken once, most in storage first.
        let mut possibilities: Vec<_> = ingredient
            .inputs
            .iter()
            .map(|input| state.resource(input))
            .collect();
        possibilities.sort_by(|a, b| {
            b.in_storage
                .cmp(&a.in_storage)
                .then(b.in_internal.cmp(&a.in_internal))
        });
        let mut position = 0;
        let Some(mut current) = possibilities.first().cloned() else {
            return Ok(true);
        };
        let mut remaining = ingredient
            .amount
            .checked_mul(amount.iterations)
            .ok_or(Abort::Overflow)?;
        while remaining > 0 {
            if current.in_internal > 0 {
                let take = remaining.min(current.in_internal);
                state.internal.remove(&current.resource, take);
                plan.used(pattern, index, &current.resource, take);
                remaining -= take;
            }
            if remaining > 0 && current.in_storage > 0 {
                let take = remaining.min(current.in_storage);
                state.storage.remove(&current.resource, take);
                plan.initial.add(&current.resource, take);
                if let Some(node) = &mut plan.tree {
                    let child = node.child(&current.resource);
                    child.item.available = child.item.available.saturating_add(take);
                }
                let item = plan.item(&current.resource);
                item.available = item.available.saturating_add(take);
                plan.used(pattern, index, &current.resource, take);
                remaining -= take;
            }
            if remaining > 0 {
                let next = self.child(
                    &current.resource,
                    remaining,
                    &possibilities,
                    &mut position,
                    state,
                    plan,
                )?;
                match next {
                    Some(next) => current = next,
                    None => {
                        state.internal.remove(&current.resource, remaining);
                        plan.used(pattern, index, &current.resource, remaining);
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// `tryCalculateChild`: a sub-craft, the next possibility, or exhaustion.
    fn child(
        &mut self,
        resource: &K,
        remaining: u64,
        possibilities: &[ResourceState<K>],
        position: &mut usize,
        state: &mut CraftingState<K>,
        plan: &mut PlanBuilder<K>,
    ) -> Result<Option<ResourceState<K>>, Abort> {
        let mut cycle = || {
            *position += 1;
            possibilities.get(*position).cloned()
        };
        let children = self.repository.by_output(resource);
        if children.is_empty() {
            let next = cycle();
            if next.is_none() {
                // `ingredientsExhausted`.
                plan.missing = true;
                if let Some(node) = &mut plan.tree {
                    let child = node.child(resource);
                    child.item.missing = child.item.missing.saturating_add(remaining);
                }
                let item = plan.item(resource);
                item.missing = item.missing.saturating_add(remaining);
            }
            return Ok(next);
        }
        let mut last = None;
        for child in children {
            let Some(amount) = Amount::of(self.repository.layout(child), resource, remaining)
            else {
                continue;
            };
            let total = amount.total().ok_or(Abort::Overflow)?;
            let mut child_state = state.clone();
            let mut child_plan = plan.child(child, resource, total, amount.iterations);
            if self.tree(child, amount, &mut child_state, &mut child_plan)? {
                *state = child_state;
                plan.adopt(child_plan);
                return Ok(Some(state.resource(resource)));
            }
            last = Some((child_state, child_plan));
        }
        let next = cycle();
        if next.is_none()
            && let Some((child_state, child_plan)) = last
        {
            *state = child_state;
            plan.adopt(child_plan);
        }
        Ok(next)
    }
}

/// `CraftingCalculatorImpl.calculate`: the first root pattern that succeeds,
/// else the last one tried. `None` when no pattern makes the resource.
fn calculate<K: Clone + PartialEq, R: Repository<K>>(
    repository: &R,
    storage: &List<K>,
    resource: &K,
    amount: u64,
    record_tree: bool,
) -> Result<Option<PlanBuilder<K>>, Abort> {
    let mut calculation = Calculation {
        repository,
        active: Vec::new(),
        _key: std::marker::PhantomData,
    };
    let mut last = None;
    for pattern in repository.by_output(resource) {
        let Some(pattern_amount) = Amount::of(repository.layout(pattern), resource, amount) else {
            return Ok(None);
        };
        let total = pattern_amount.total().ok_or(Abort::Overflow)?;
        let mut plan = PlanBuilder::<K> {
            root: None,
            patterns: Vec::new(),
            initial: List::default(),
            missing: false,
            preview: Vec::new(),
            tree: None,
        }
        .child(pattern, resource, total, pattern_amount.iterations);
        if record_tree {
            plan.tree = Some(PreviewNode::new(resource, total, total));
        }
        let mut state = CraftingState {
            storage: storage.clone(),
            internal: List::default(),
        };
        if calculation.tree(pattern, pattern_amount, &mut state, &mut plan)? {
            return Ok(Some(plan));
        }
        last = Some(plan);
    }
    Ok(last)
}

/// `TaskPlanCraftingCalculatorListener.calculatePlan`.
pub fn calculate_plan<K: Clone + PartialEq, R: Repository<K>>(
    repository: &R,
    storage: &List<K>,
    resource: &K,
    amount: u64,
) -> Option<Plan<K>> {
    calculate(repository, storage, resource, amount, false)
        .ok()
        .flatten()?
        .finish()
}

/// `PreviewCraftingCalculatorListener.calculatePreview`.
pub fn calculate_preview<K: Clone + PartialEq, R: Repository<K>>(
    repository: &R,
    storage: &List<K>,
    resource: &K,
    amount: u64,
) -> Preview<K> {
    preview_with_tree(repository, storage, resource, amount, false).0
}

/// A tree is allocated only for an explicit tree preview, never for a task,
/// Max search or the ordinary flat list.
pub fn preview_with_tree<K: Clone + PartialEq, R: Repository<K>>(
    repository: &R,
    storage: &List<K>,
    resource: &K,
    amount: u64,
    record_tree: bool,
) -> (Preview<K>, Option<PreviewNode<K>>) {
    let empty = |kind| Preview {
        kind,
        items: Vec::new(),
        outputs_of_pattern_with_cycle: Vec::new(),
    };
    match calculate(repository, storage, resource, amount, record_tree) {
        Err(Abort::Cycle(pattern)) => (
            Preview {
                outputs_of_pattern_with_cycle: repository.layout(pattern).outputs.clone(),
                ..empty(PreviewType::CycleDetected)
            },
            None,
        ),
        Err(Abort::Overflow) => (empty(PreviewType::Overflow), None),
        Ok(None) => (empty(PreviewType::NotAvailable), None),
        Ok(Some(plan)) => (
            Preview {
                kind: if plan.missing {
                    PreviewType::MissingResources
                } else {
                    PreviewType::Success
                },
                items: plan.preview,
                outputs_of_pattern_with_cycle: Vec::new(),
            },
            plan.tree,
        ),
    }
}

/// `IsCraftableCraftingCalculatorListener.binarySearchMaxAmount`: 0 when not
/// even one can be made or a calculation fails.
pub fn max_amount<K: Clone + PartialEq, R: Repository<K>>(
    repository: &R,
    storage: &List<K>,
    resource: &K,
) -> u64 {
    let craftable = |amount| match calculate(repository, storage, resource, amount, false) {
        Ok(plan) => Some(plan.is_some_and(|plan| !plan.missing)),
        Err(_) => None,
    };
    let (mut low, mut high) = (1u64, 1u64);
    loop {
        match craftable(high) {
            None => return 0,
            Some(false) => break,
            Some(true) => {
                low = high;
                let Some(next) = high.checked_mul(2) else {
                    return 0;
                };
                high = next;
            }
        }
    }
    if low == high {
        return 0;
    }
    while low < high {
        let amount = low + (high - low).div_ceil(2);
        match craftable(amount) {
            None => return 0,
            Some(true) => low = amount,
            Some(false) => high = amount - 1,
        }
    }
    low
}

/// The network's root storage as a task sees it. Inserts made through it must
/// run the other tasks' interception, as `RootStorageImpl.insert` does.
pub trait Storage<K> {
    fn extract(&mut self, resource: &K, amount: u64) -> u64;
    fn insert(&mut self, resource: &K, amount: u64) -> u64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SinkResult {
    Accepted,
    Rejected,
    Skipped,
    Locked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SinkDetails<K> {
    pub name: String,
    pub stack: K,
}

/// `ExternalPatternSinkProvider`: the sinks (Autocrafters) holding a layout.
pub trait Sinks<K> {
    fn count(&mut self, layout: &Layout<K>) -> usize;
    fn insert(
        &mut self,
        layout: &Layout<K>,
        sink: usize,
        resources: &[(K, u64)],
        simulate: bool,
    ) -> SinkResult;
    fn id(&mut self, layout: &Layout<K>, sink: usize) -> u64;
    fn details(&mut self, _layout: &Layout<K>, _sink: usize) -> Option<SinkDetails<K>> {
        None
    }
    /// `TaskListener.receivedExternalIteration`.
    fn received(&mut self, layout: &Layout<K>, sink: u64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Completed,
    Running,
    Idle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct External<K> {
    pub expected_outputs: List<K>,
    pub original_iterations: u64,
    pub iterations_to_send: u64,
    pub iterations_received: u64,
    pub intercepted_anything: bool,
    pub intercepted_iteration: bool,
    pub last_sink_result: Option<SinkResult>,
    pub last_sink_details: Option<SinkDetails<K>>,
    pub pending_sinks: VecDeque<u64>,
    pub sink_index: usize,
    /// One iteration's inputs, fixed when the task starts, for its status.
    pub simulated_inputs: List<K>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress<K> {
    Internal { original: u64, remaining: u64 },
    External(External<K>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskPattern<K> {
    pub layout: Layout<K>,
    pub mapping: Option<MappingId>,
    pub root: bool,
    pub ingredients: BTreeMap<usize, List<K>>,
    pub progress: Progress<K>,
}

impl<K: Clone + PartialEq> TaskPattern<K> {
    fn new(layout: Layout<K>, mapping: Option<MappingId>, plan: PatternPlan<K>) -> Self {
        let progress = if layout.external {
            let mut expected_outputs = List::default();
            for (output, per) in &layout.outputs {
                expected_outputs.add(output, per.saturating_mul(plan.iterations));
            }
            Progress::External(External {
                expected_outputs,
                original_iterations: plan.iterations,
                iterations_to_send: plan.iterations,
                iterations_received: 0,
                intercepted_anything: false,
                intercepted_iteration: false,
                last_sink_result: None,
                last_sink_details: None,
                pending_sinks: VecDeque::new(),
                sink_index: 0,
                simulated_inputs: List::default(),
            })
        } else {
            Progress::Internal {
                original: plan.iterations,
                remaining: plan.iterations,
            }
        };
        let mut pattern = Self {
            layout,
            mapping,
            root: plan.root,
            ingredients: plan.ingredients,
            progress,
        };
        let simulated = pattern.iteration_inputs(false).unwrap_or_default();
        if let Progress::External(state) = &mut pattern.progress {
            state.simulated_inputs = simulated;
        }
        pattern
    }

    /// `appendStatus`.
    fn append_status(&self, status: &mut StatusBuilder<K>) {
        match &self.progress {
            Progress::Internal { remaining, .. } => {
                for (output, amount) in &self.layout.outputs {
                    if *remaining > 0 {
                        status.get(output).crafting += amount.saturating_mul(*remaining);
                    }
                }
            }
            Progress::External(state) => {
                for (output, amount) in &self.layout.outputs {
                    if state.iterations_to_send > 0 {
                        status.get(output).scheduled +=
                            amount.saturating_mul(state.iterations_to_send);
                    }
                }
                let sent = state
                    .original_iterations
                    .saturating_sub(state.iterations_to_send);
                let processing = sent.saturating_sub(state.iterations_received);
                if processing > 0 {
                    for (input, amount) in state.simulated_inputs.entries() {
                        let item = status.get(input);
                        item.processing += amount.saturating_mul(processing);
                        item.details = state.last_sink_details.clone();
                    }
                }
                let kind = match state.last_sink_result {
                    Some(SinkResult::Rejected) => ItemType::Rejected,
                    Some(SinkResult::Skipped) => ItemType::NoneFound,
                    Some(SinkResult::Locked) => ItemType::Locked,
                    Some(SinkResult::Accepted) | None => return,
                };
                for (output, _) in &self.layout.outputs {
                    status.get(output).kind = kind;
                }
            }
        }
    }

    /// `getWeight`: an external pattern weighs what it has left to send.
    fn weight(&self) -> u64 {
        match &self.progress {
            Progress::Internal { original, .. } => *original,
            Progress::External(state) => state.iterations_to_send,
        }
    }

    fn percentage_completed(&self) -> f64 {
        let (done, of) = match &self.progress {
            Progress::Internal {
                original,
                remaining,
            } => (original.saturating_sub(*remaining), *original),
            Progress::External(state) => (state.iterations_received, state.original_iterations),
        };
        if of == 0 {
            return 0.0;
        }
        done as f64 / of as f64
    }

    /// `AbstractTaskPattern.calculateIterationInputs`.
    pub(crate) fn iteration_inputs(&mut self, execute: bool) -> Option<List<K>> {
        let mut inputs = List::default();
        for (index, possibilities) in &mut self.ingredients {
            let mut needed = self.layout.ingredients.get(*index)?.amount;
            for (resource, left) in &mut possibilities.0 {
                let available = needed.min(*left);
                if available == 0 {
                    continue;
                }
                inputs.add(resource, available);
                if execute {
                    *left -= available;
                }
                needed -= available;
                if needed == 0 {
                    break;
                }
            }
            if needed != 0 {
                return None;
            }
        }
        Some(inputs)
    }

    fn has_all(inputs: &List<K>, internal: &List<K>) -> bool {
        inputs
            .entries()
            .iter()
            .all(|(resource, amount)| internal.get(resource) >= *amount)
    }

    fn take_all(inputs: &List<K>, internal: &mut List<K>) {
        for (resource, amount) in inputs.entries() {
            internal.remove(resource, *amount);
        }
    }

    fn step(
        &mut self,
        internal: &mut List<K>,
        storage: &mut dyn Storage<K>,
        sinks: &mut dyn Sinks<K>,
    ) -> Step {
        if matches!(self.progress, Progress::Internal { .. }) {
            return self.step_internal(internal, storage);
        }
        self.step_external(internal, sinks)
    }

    fn step_internal(&mut self, internal: &mut List<K>, storage: &mut dyn Storage<K>) -> Step {
        let Some(simulated) = self.iteration_inputs(false) else {
            return Step::Idle;
        };
        if !Self::has_all(&simulated, internal) {
            return Step::Idle;
        }
        let Some(inputs) = self.iteration_inputs(true) else {
            return Step::Idle;
        };
        Self::take_all(&inputs, internal);
        let returned: Vec<_> = self
            .layout
            .outputs
            .iter()
            .chain(&self.layout.byproducts)
            .cloned()
            .collect();
        for (output, amount) in returned {
            if self.root {
                let inserted = storage.insert(&output, amount);
                internal.add(&output, amount.saturating_sub(inserted));
            } else {
                internal.add(&output, amount);
            }
        }
        let Progress::Internal { remaining, .. } = &mut self.progress else {
            return Step::Idle;
        };
        *remaining = remaining.saturating_sub(1);
        if *remaining == 0 {
            Step::Completed
        } else {
            Step::Running
        }
    }

    fn step_external(&mut self, internal: &mut List<K>, sinks: &mut dyn Sinks<K>) -> Step {
        let Progress::External(state) = &mut self.progress else {
            return Step::Idle;
        };
        if state.intercepted_iteration {
            state.intercepted_iteration = false;
            if let Some(sink) = state.pending_sinks.pop_front() {
                sinks.received(&self.layout, sink);
            }
        }
        if state.expected_outputs.is_empty() {
            return Step::Completed;
        }
        let previous = state.last_sink_result;
        if state.iterations_to_send > 0 && self.send_iteration(internal, sinks) {
            let Progress::External(state) = &mut self.progress else {
                return Step::Idle;
            };
            state.iterations_to_send -= 1;
            state.intercepted_anything = false;
            return Step::Running;
        }
        let Progress::External(state) = &mut self.progress else {
            return Step::Idle;
        };
        if state.intercepted_anything {
            state.intercepted_anything = false;
            return Step::Running;
        }
        if previous != state.last_sink_result {
            return Step::Running;
        }
        Step::Idle
    }

    /// `acceptsIterationInputs`: the first sink, round robin, that accepts a
    /// simulated iteration gets the real one.
    fn send_iteration(&mut self, internal: &mut List<K>, sinks: &mut dyn Sinks<K>) -> bool {
        let Some(simulated) = self.iteration_inputs(false) else {
            return false;
        };
        if !Self::has_all(&simulated, internal) {
            return false;
        }
        let count = sinks.count(&self.layout);
        let Progress::External(state) = &mut self.progress else {
            return false;
        };
        if count == 0 {
            state.last_sink_result = Some(SinkResult::Skipped);
            return false;
        }
        if state.sink_index >= count {
            state.sink_index = 0;
        }
        let mut chosen = None;
        while state.sink_index < count {
            let result = sinks.insert(&self.layout, state.sink_index, simulated.entries(), true);
            state.last_sink_result = Some(result);
            state.last_sink_details = sinks.details(&self.layout, state.sink_index);
            let sink = state.sink_index;
            state.sink_index += 1;
            if result == SinkResult::Accepted {
                chosen = Some(sink);
                break;
            }
        }
        let Some(sink) = chosen else {
            return false;
        };
        let Some(inputs) = self.iteration_inputs(true) else {
            return false;
        };
        Self::take_all(&inputs, internal);
        // The source keeps going when the real insert falls short, so a partly
        // accepted iteration is never duplicated back into internal storage.
        if sinks.insert(&self.layout, sink, inputs.entries(), false) != SinkResult::Accepted {
            moddedmc_api::warn(
                "refinedstorage: Autocrafter did not accept all inputs it simulated",
            );
        }
        let id = sinks.id(&self.layout, sink);
        if let Progress::External(state) = &mut self.progress {
            state.pending_sinks.push_back(id);
        }
        true
    }

    /// Only dispatched iterations may claim a physical return. Keep both
    /// receipt admission and payment on the same released count.
    pub(crate) fn claimable_output(&self, resource: &K) -> u64 {
        let Progress::External(state) = &self.progress else {
            return 0;
        };
        let per_iteration = self.layout.output_per_iteration(resource);
        let pending = state.iterations_to_send.saturating_mul(per_iteration);
        state.expected_outputs.get(resource).saturating_sub(pending)
    }

    /// `ExternalTaskPattern.trySatisfy`.
    fn satisfy(&mut self, resource: &K, amount: u64) -> u64 {
        let taken = self.claimable_output(resource).min(amount);
        if taken == 0 {
            return 0;
        }
        let Progress::External(state) = &mut self.progress else {
            return 0;
        };
        state.expected_outputs.remove(resource, taken);
        let mut received = state.original_iterations;
        for (output, per) in &self.layout.outputs {
            let expected = per.saturating_mul(state.original_iterations);
            let got = expected.saturating_sub(state.expected_outputs.get(output));
            received = received.min(got / (*per).max(1));
        }
        if received > state.iterations_received {
            state.intercepted_iteration = true;
        }
        state.iterations_received = received;
        state.intercepted_anything = true;
        taken
    }

    fn before_insert(&mut self, resource: &K, amount: u64) -> u64 {
        if self.root {
            return 0;
        }
        self.satisfy(resource, amount)
    }

    fn after_insert(&mut self, resource: &K, amount: u64) -> u64 {
        if !self.root {
            return 0;
        }
        self.satisfy(resource, amount)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Ready,
    ExtractingInitialResources,
    Running,
    ReturningInternalStorage,
    Completed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task<K> {
    pub resource: K,
    pub amount: u64,
    pub patterns: Vec<TaskPattern<K>>,
    pub initial_requirements: List<K>,
    pub internal: List<K>,
    pub state: TaskState,
    pub cancelled: bool,
    /// This job combines ordinary recipes with measured external work. Retain
    /// the same settlement mode for its final item payout and surplus refund,
    /// even after the last external step has been retired from the saved plan.
    pub measured_chain: bool,
    /// A running ordinary item order has selected the exact staged machine
    /// executor. Keep its receipts, later machine dispatch and final refund
    /// on that executor even when a saved route is cut or the last pattern
    /// retires.
    pub guarded_items: bool,
    /// A newly admitted exact ordinary counted order, not the older grouped
    /// executor. Keep its first physical dispatch scoped after a saved wait.
    pub guarded_counted_items: bool,
    /// The source's `TaskId`.
    pub id: u64,
    /// Unix milliseconds, as `startTime`.
    pub started: u64,
    /// The summed weight of completed patterns, which the source keeps as
    /// `completedPatterns` for the percentage.
    pub completed_weight: u64,
}

/// `TaskStatus.ItemType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemType {
    Normal,
    Rejected,
    NoneFound,
    Locked,
}

/// `TaskStatus.Item`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusItem<K> {
    pub resource: K,
    pub kind: ItemType,
    pub details: Option<SinkDetails<K>>,
    pub stored: u64,
    pub extracting: u64,
    pub processing: u64,
    pub scheduled: u64,
    pub crafting: u64,
}

/// `TaskStatus`; items keep the order they were first reported in.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskStatus<K> {
    pub state: TaskState,
    pub percentage_completed: f64,
    pub items: Vec<StatusItem<K>>,
}

/// `TaskStatusBuilder`.
struct StatusBuilder<K>(Vec<StatusItem<K>>);

impl<K: Clone + PartialEq> StatusBuilder<K> {
    fn get(&mut self, resource: &K) -> &mut StatusItem<K> {
        let index = match self.0.iter().position(|item| item.resource == *resource) {
            Some(index) => index,
            None => {
                self.0.push(StatusItem {
                    resource: resource.clone(),
                    kind: ItemType::Normal,
                    details: None,
                    stored: 0,
                    extracting: 0,
                    processing: 0,
                    scheduled: 0,
                    crafting: 0,
                });
                self.0.len() - 1
            }
        };
        &mut self.0[index]
    }
}

impl<K: Clone + PartialEq> Task<K> {
    /// `TaskImpl.getStatus`.
    pub fn status(&self) -> TaskStatus<K> {
        let mut status = StatusBuilder(Vec::new());
        for (resource, amount) in self.initial_requirements.entries() {
            if *amount > 0 {
                status.get(resource).extracting += amount;
            }
        }
        let mut weighted = 0.0;
        let mut total = 0.0;
        for pattern in &self.patterns {
            pattern.append_status(&mut status);
            let weight = pattern.weight() as f64;
            weighted += pattern.percentage_completed() * weight;
            total += weight;
        }
        weighted += self.completed_weight as f64;
        total += self.completed_weight as f64;
        for (resource, amount) in self.internal.entries() {
            if *amount > 0 {
                status.get(resource).stored += amount;
            }
        }
        TaskStatus {
            state: self.state,
            percentage_completed: if total == 0.0 { 0.0 } else { weighted / total },
            items: status.0,
        }
    }

    pub fn new<R: Repository<K>>(repository: &R, plan: Plan<K>) -> Self {
        Self {
            resource: plan.resource,
            amount: plan.amount,
            patterns: plan
                .patterns
                .into_iter()
                .map(|(pattern, pattern_plan)| {
                    TaskPattern::new(
                        repository.layout(pattern).clone(),
                        repository.mapping(pattern),
                        pattern_plan,
                    )
                })
                .collect(),
            initial_requirements: plan.initial_requirements,
            internal: List::default(),
            state: TaskState::Ready,
            cancelled: false,
            measured_chain: false,
            guarded_items: false,
            guarded_counted_items: false,
            id: 0,
            started: 0,
            completed_weight: 0,
        }
    }

    /// `TaskImpl.step`; `steps` is the `StepBehavior` count for a layout, with
    /// zero meaning it cannot step. Returns whether anything changed.
    pub fn step(
        &mut self,
        storage: &mut dyn Storage<K>,
        sinks: &mut dyn Sinks<K>,
        steps: &mut dyn FnMut(&TaskPattern<K>) -> u32,
    ) -> bool {
        match self.state {
            TaskState::Ready => {
                self.state = TaskState::ExtractingInitialResources;
                self.extract_initial(storage)
            }
            TaskState::ExtractingInitialResources => self.extract_initial(storage),
            TaskState::Running => self.step_patterns(storage, sinks, steps),
            TaskState::ReturningInternalStorage => self.return_internal(storage),
            TaskState::Completed => false,
        }
    }

    pub fn cancel(&mut self) {
        self.state = TaskState::ReturningInternalStorage;
        self.cancelled = true;
    }

    fn extract_initial(&mut self, storage: &mut dyn Storage<K>) -> bool {
        let mut all = true;
        let mut any = false;
        for (resource, needed) in self.initial_requirements.entries().to_vec() {
            let extracted = storage.extract(&resource, needed);
            any |= extracted > 0;
            all &= extracted == needed;
            if extracted > 0 {
                self.initial_requirements.remove(&resource, extracted);
                self.internal.add(&resource, extracted);
            }
        }
        if all {
            self.state = TaskState::Running;
        }
        any
    }

    fn step_patterns(
        &mut self,
        storage: &mut dyn Storage<K>,
        sinks: &mut dyn Sinks<K>,
        steps: &mut dyn FnMut(&TaskPattern<K>) -> u32,
    ) -> bool {
        let mut changed = false;
        let mut index = 0;
        while index < self.patterns.len() {
            let count = steps(&self.patterns[index]);
            let mut removed = false;
            for _ in 0..count {
                match self.step_pattern(index, storage, sinks) {
                    Step::Completed => {
                        removed = true;
                        changed = true;
                        break;
                    }
                    Step::Running => changed = true,
                    Step::Idle => {}
                }
            }
            if !removed {
                index += 1;
            }
        }
        changed
    }

    /// One original pattern iteration, including its final weight and lifecycle.
    /// A physical measured sink must settle this iteration before attempting another.
    pub(crate) fn step_pattern(
        &mut self,
        index: usize,
        storage: &mut dyn Storage<K>,
        sinks: &mut dyn Sinks<K>,
    ) -> Step {
        let result = self.patterns[index].step(&mut self.internal, storage, sinks);
        if result != Step::Completed {
            return result;
        }
        let weight = self.patterns.remove(index).weight();
        self.completed_weight = self.completed_weight.saturating_add(weight);
        if self.patterns.is_empty() {
            self.state = if self.internal.is_empty() {
                TaskState::Completed
            } else {
                TaskState::ReturningInternalStorage
            };
        }
        result
    }

    fn return_internal(&mut self, storage: &mut dyn Storage<K>) -> bool {
        let mut all = true;
        let mut any = false;
        for (resource, amount) in self.internal.entries().to_vec() {
            let inserted = storage.insert(&resource, amount);
            any |= inserted > 0;
            all &= inserted == amount;
            if inserted > 0 {
                self.internal.remove(&resource, inserted);
            }
        }
        if all {
            self.state = TaskState::Completed;
        }
        any
    }

    /// `TaskImpl.beforeInsert`: claim outputs for non-root external patterns
    /// into internal storage before they reach the network.
    pub fn before_insert(&mut self, resource: &K, amount: u64) -> u64 {
        if self.cancelled {
            return 0;
        }
        let mut intercepted = 0;
        for pattern in &mut self.patterns {
            intercepted += pattern.before_insert(resource, amount - intercepted);
            if intercepted == amount {
                break;
            }
        }
        self.internal.add(resource, intercepted);
        intercepted
    }

    /// `TaskImpl.afterInsert`: count root outputs that reached the network.
    pub fn after_insert(&mut self, resource: &K, amount: u64) -> u64 {
        let mut reserved = 0;
        for pattern in &mut self.patterns {
            reserved += pattern.after_insert(resource, amount - reserved);
            if reserved == amount {
                break;
            }
        }
        reserved
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    struct Graph(Vec<Layout<&'static str>>);
    impl Repository<&'static str> for Graph {
        fn layout(&self, index: usize) -> &Layout<&'static str> {
            &self.0[index]
        }
        fn by_output(&self, key: &&'static str) -> Vec<usize> {
            self.0
                .iter()
                .enumerate()
                .filter_map(|(index, layout)| {
                    (layout.output_per_iteration(key) > 0).then_some(index)
                })
                .collect()
        }
    }

    fn recipe(
        out: &'static str,
        count: u64,
        inputs: &[(&'static str, u64)],
    ) -> Layout<&'static str> {
        Layout {
            ingredients: inputs
                .iter()
                .map(|(key, n)| Ingredient {
                    amount: *n,
                    inputs: vec![*key],
                })
                .collect(),
            outputs: vec![(out, count)],
            byproducts: vec![],
            external: false,
        }
    }

    #[test]
    fn receipt_admission_matches_only_the_paid_exact_output_prefix() {
        let mut layout = recipe("marked", 2, &[("input", 1)]);
        layout.external = true;
        let mut pattern = TaskPattern::new(
            layout,
            None,
            PatternPlan {
                root: false,
                iterations: 3,
                ingredients: BTreeMap::from([(0, [("input", 3)].into_iter().collect::<List<_>>())]),
            },
        );
        assert_eq!(pattern.claimable_output(&"marked"), 0);
        assert_eq!(pattern.satisfy(&"marked", 9), 0);
        let Progress::External(progress) = &mut pattern.progress else {
            unreachable!("external pattern");
        };
        progress.iterations_to_send = 2;
        assert_eq!(pattern.claimable_output(&"other"), 0);
        assert_eq!(pattern.claimable_output(&"marked"), 2);
        assert_eq!(pattern.satisfy(&"marked", 1), 1);
        assert_eq!(pattern.claimable_output(&"marked"), 1);
        let Progress::External(progress) = &mut pattern.progress else {
            unreachable!("external pattern");
        };
        progress.iterations_to_send = 1;
        assert_eq!(pattern.claimable_output(&"marked"), 3);
        assert_eq!(pattern.satisfy(&"marked", 99), 3);
        assert_eq!(pattern.claimable_output(&"marked"), 0);
    }

    #[test]
    fn chosen_tree_keeps_branch_amounts_separate_without_leaking_the_rejected_recipe()
    -> Result<(), &'static str> {
        let graph = Graph(vec![
            recipe("table", 1, &[("beam", 3), ("panel", 1)]),
            recipe("beam", 2, &[("absent", 3)]),
            recipe("beam", 2, &[("wood", 1)]),
            recipe("panel", 1, &[("wood", 2)]),
        ]);
        let mut stock = List::default();
        stock.add(&"wood", 4);
        let (preview, tree) = preview_with_tree(&graph, &stock, &"table", 1, true);
        assert_eq!(preview.kind, PreviewType::Success);
        let tree = tree.ok_or("missing root")?;
        assert_eq!(tree.needed, 1);
        let [beam, panel] = tree.children.as_slice() else {
            return Err("expected two recipe branches");
        };
        assert_eq!(
            (beam.item.resource, beam.needed, beam.item.to_craft),
            ("beam", 3, 4)
        );
        assert_eq!((panel.item.resource, panel.needed), ("panel", 1));
        for row in [beam, panel] {
            let [wood] = row.children.as_slice() else {
                return Err("unselected alternative escaped");
            };
            assert_eq!(
                (wood.item.resource, wood.needed, wood.item.available),
                ("wood", 2, 2)
            );
        }
        stock.remove(&"wood", 1);
        let (missing, tree) = preview_with_tree(&graph, &stock, &"table", 1, true);
        assert_eq!(missing.kind, PreviewType::MissingResources);
        let tree = tree.ok_or("missing partial tree")?;
        let leaf = tree
            .children
            .get(1)
            .and_then(|node| node.children.first())
            .ok_or("missing wood")?;
        assert_eq!(
            (leaf.needed, leaf.item.available, leaf.item.missing),
            (2, 1, 1)
        );
        assert!(
            preview_with_tree(&graph, &stock, &"table", 1, false)
                .1
                .is_none()
        );
        Ok(())
    }
}
