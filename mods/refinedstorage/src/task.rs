//! Refined Storage v3.2.1 autocrafting engine (`refinedstorage-autocrafting-api`):
//! the recursive `CraftingTree` calculator, the `TaskPlan` it produces, and
//! `TaskImpl` with its internal and external task patterns. Resources are a
//! generic key so the engine stays free of world access.

use std::collections::BTreeMap;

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

/// `PatternRepository`: patterns by output, highest priority first.
pub trait Repository<K> {
    fn by_output(&self, resource: &K) -> Vec<usize>;
    fn layout(&self, pattern: usize) -> &Layout<K>;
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

/// `MutableTaskPlan` and `PreviewBuilder` in one: the calculation copies and
/// adopts both at the same points, so one builder carries both listeners' data.
#[derive(Clone)]
struct PlanBuilder<K> {
    root: Option<(usize, K, u64)>,
    patterns: Vec<(usize, PatternPlan<K>)>,
    initial: List<K>,
    missing: bool,
    preview: Vec<PreviewItem<K>>,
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
        let mut copy = self.clone();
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
        if let Some((_, plan)) = self.patterns.iter_mut().find(|(id, _)| *id == pattern) {
            plan.ingredients
                .entry(index)
                .or_default()
                .add(resource, amount);
        }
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
                *plan = child_plan;
                return Ok(Some(state.resource(resource)));
            }
            last = Some((child_state, child_plan));
        }
        let next = cycle();
        if next.is_none()
            && let Some((child_state, child_plan)) = last
        {
            *state = child_state;
            *plan = child_plan;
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
        }
        .child(pattern, resource, total, pattern_amount.iterations);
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
    calculate(repository, storage, resource, amount)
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
    let empty = |kind| Preview {
        kind,
        items: Vec::new(),
        outputs_of_pattern_with_cycle: Vec::new(),
    };
    match calculate(repository, storage, resource, amount) {
        Err(Abort::Cycle(pattern)) => Preview {
            outputs_of_pattern_with_cycle: repository.layout(pattern).outputs.clone(),
            ..empty(PreviewType::CycleDetected)
        },
        Err(Abort::Overflow) => empty(PreviewType::Overflow),
        Ok(None) => empty(PreviewType::NotAvailable),
        Ok(Some(plan)) => Preview {
            kind: if plan.missing {
                PreviewType::MissingResources
            } else {
                PreviewType::Success
            },
            items: plan.preview,
            outputs_of_pattern_with_cycle: Vec::new(),
        },
    }
}

/// `IsCraftableCraftingCalculatorListener.binarySearchMaxAmount`: 0 when not
/// even one can be made or a calculation fails.
pub fn max_amount<K: Clone + PartialEq, R: Repository<K>>(
    repository: &R,
    storage: &List<K>,
    resource: &K,
) -> u64 {
    let craftable = |amount| match calculate(repository, storage, resource, amount) {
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
enum Step {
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
    pub pending_sinks: Vec<u64>,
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
    pub root: bool,
    pub ingredients: BTreeMap<usize, List<K>>,
    pub progress: Progress<K>,
}

impl<K: Clone + PartialEq> TaskPattern<K> {
    fn new(layout: Layout<K>, plan: PatternPlan<K>) -> Self {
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
                pending_sinks: Vec::new(),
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
            if !state.pending_sinks.is_empty() {
                let sink = state.pending_sinks.remove(0);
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
            state.pending_sinks.push(id);
        }
        true
    }

    /// `ExternalTaskPattern.trySatisfy`.
    fn satisfy(&mut self, resource: &K, amount: u64) -> u64 {
        let per_iteration = self.layout.output_per_iteration(resource);
        let Progress::External(state) = &mut self.progress else {
            return 0;
        };
        let needed = state.expected_outputs.get(resource);
        if needed == 0 {
            return 0;
        }
        // Only claim what this task has sent, so tasks sharing a pattern do not
        // eat each other's outputs.
        let pending = state.iterations_to_send.saturating_mul(per_iteration);
        let claimable = needed.saturating_sub(pending);
        let taken = claimable.min(amount);
        if taken == 0 {
            return 0;
        }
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
                    TaskPattern::new(repository.layout(pattern).clone(), pattern_plan)
                })
                .collect(),
            initial_requirements: plan.initial_requirements,
            internal: List::default(),
            state: TaskState::Ready,
            cancelled: false,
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
        steps: &mut dyn FnMut(&Layout<K>) -> u32,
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
        steps: &mut dyn FnMut(&Layout<K>) -> u32,
    ) -> bool {
        let mut changed = false;
        let mut index = 0;
        while index < self.patterns.len() {
            let count = steps(&self.patterns[index].layout);
            let mut result = Step::Idle;
            for _ in 0..count {
                match self.patterns[index].step(&mut self.internal, storage, sinks) {
                    Step::Completed => {
                        result = Step::Completed;
                        break;
                    }
                    Step::Running => result = Step::Running,
                    Step::Idle => {}
                }
            }
            changed |= result != Step::Idle;
            if result == Step::Completed {
                let weight = self.patterns.remove(index).weight();
                self.completed_weight = self.completed_weight.saturating_add(weight);
            } else {
                index += 1;
            }
        }
        if self.patterns.is_empty() {
            self.state = if self.internal.is_empty() {
                TaskState::Completed
            } else {
                TaskState::ReturningInternalStorage
            };
        }
        changed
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
mod tests {
    use super::*;

    #[test]
    fn preview_counts_available_missing_and_crafted_in_calculation_order() {
        let repository = Patterns(vec![
            layout(&[("ingot", 9)], &[("block", 1)], false),
            layout(&[("nugget", 9)], &[("ingot", 1)], false),
        ]);
        let storage: List<_> = [("ingot", 9), ("nugget", 18)].into_iter().collect();
        let preview = calculate_preview(&repository, &storage, &"block", 2);
        assert_eq!(preview.kind, PreviewType::MissingResources);
        let item = |resource, available, missing, to_craft| PreviewItem {
            resource,
            available,
            missing,
            to_craft,
        };
        assert_eq!(
            preview.items,
            [
                item("block", 0, 0, 2),
                item("ingot", 9, 0, 9),
                item("nugget", 18, 63, 0),
            ]
        );
        // 9 stored ingots and 2 more from the nuggets make one block, not two.
        assert_eq!(max_amount(&repository, &storage, &"block"), 1);
        let cyclic = Patterns(vec![layout(&[("block", 1)], &[("block", 2)], false)]);
        let preview = calculate_preview(&cyclic, &List::default(), &"block", 1);
        assert_eq!(preview.kind, PreviewType::CycleDetected);
        assert_eq!(preview.outputs_of_pattern_with_cycle, [("block", 2)]);
    }

    struct Patterns(Vec<Layout<&'static str>>);

    impl Repository<&'static str> for Patterns {
        fn by_output(&self, resource: &&'static str) -> Vec<usize> {
            (0..self.0.len())
                .filter(|&i| self.0[i].output_per_iteration(resource) > 0)
                .collect()
        }
        fn layout(&self, pattern: usize) -> &Layout<&'static str> {
            &self.0[pattern]
        }
    }

    fn layout(
        inputs: &[(&'static str, u64)],
        outputs: &[(&'static str, u64)],
        external: bool,
    ) -> Layout<&'static str> {
        Layout {
            ingredients: inputs
                .iter()
                .map(|&(input, amount)| Ingredient {
                    amount,
                    inputs: vec![input],
                })
                .collect(),
            outputs: outputs.to_vec(),
            byproducts: Vec::new(),
            external,
        }
    }

    struct Network {
        stored: List<&'static str>,
    }

    impl Storage<&'static str> for Network {
        fn extract(&mut self, resource: &&'static str, amount: u64) -> u64 {
            let taken = self.stored.get(resource).min(amount);
            self.stored.remove(resource, taken);
            taken
        }
        fn insert(&mut self, resource: &&'static str, amount: u64) -> u64 {
            self.stored.add(resource, amount);
            amount
        }
    }

    #[derive(Default)]
    struct Furnace {
        accepts: bool,
        inside: List<&'static str>,
        received: u32,
    }

    impl Sinks<&'static str> for Furnace {
        fn count(&mut self, _: &Layout<&'static str>) -> usize {
            1
        }
        fn insert(
            &mut self,
            _: &Layout<&'static str>,
            _: usize,
            resources: &[(&'static str, u64)],
            simulate: bool,
        ) -> SinkResult {
            if !self.accepts {
                return SinkResult::Rejected;
            }
            if !simulate {
                for (resource, amount) in resources {
                    self.inside.add(resource, *amount);
                }
            }
            SinkResult::Accepted
        }
        fn id(&mut self, _: &Layout<&'static str>, _: usize) -> u64 {
            7
        }
        fn details(
            &mut self,
            _: &Layout<&'static str>,
            _: usize,
        ) -> Option<SinkDetails<&'static str>> {
            Some(SinkDetails {
                name: "Smelter".into(),
                stack: "furnace",
            })
        }
        fn received(&mut self, _: &Layout<&'static str>, sink: u64) {
            assert_eq!(sink, 7);
            self.received += 1;
        }
    }

    #[test]
    fn plan_crafts_missing_ingredients_recursively() {
        // 4 planks per log, 4 sticks per 2 planks; ask for 6 sticks with one log stored.
        let patterns = Patterns(vec![
            layout(&[("log", 1)], &[("planks", 4)], false),
            layout(&[("planks", 2)], &[("stick", 4)], false),
        ]);
        let stored = List::from_iter([("log", 1)]);
        let plan = calculate_plan(&patterns, &stored, &"stick", 6).unwrap();
        assert_eq!(plan.root_pattern, 1);
        assert_eq!(plan.amount, 8);
        assert_eq!(plan.initial_requirements, List::from_iter([("log", 1)]));
        let sticks = &plan.patterns.iter().find(|(id, _)| *id == 1).unwrap().1;
        assert!(sticks.root);
        assert_eq!(sticks.iterations, 2);
        assert!(calculate_plan(&patterns, &List::default(), &"stick", 6).is_none());
    }

    #[test]
    fn cyclic_patterns_give_no_plan() {
        let patterns = Patterns(vec![
            layout(&[("ingot", 9)], &[("block", 1)], false),
            layout(&[("block", 1)], &[("ingot", 9)], false),
        ]);
        assert!(calculate_plan(&patterns, &List::default(), &"block", 1).is_none());
    }

    #[test]
    fn external_task_sends_iterations_and_waits_for_outputs() {
        let patterns = Patterns(vec![layout(&[("ore", 1)], &[("ingot", 1)], true)]);
        let mut network = Network {
            stored: List::from_iter([("ore", 2)]),
        };
        let plan = calculate_plan(&patterns, &network.stored, &"ingot", 2).unwrap();
        let mut task = Task::new(&patterns, plan);
        let mut furnace = Furnace::default();
        let mut one = |_: &Layout<&'static str>| 1;
        assert!(task.step(&mut network, &mut furnace, &mut one));
        assert_eq!(task.state, TaskState::Running);
        assert_eq!(network.stored.get(&"ore"), 0);
        // A rejecting sink keeps the inputs in the task.
        assert!(task.step(&mut network, &mut furnace, &mut one));
        assert_eq!(task.internal.get(&"ore"), 2);
        furnace.accepts = true;
        assert!(task.step(&mut network, &mut furnace, &mut one));
        assert!(task.step(&mut network, &mut furnace, &mut one));
        assert_eq!(furnace.inside.get(&"ore"), 2);
        assert!(!task.step(&mut network, &mut furnace, &mut one));
        // Root outputs reach storage and are only reserved by the task.
        assert_eq!(task.before_insert(&"ingot", 3), 0);
        network.stored.add(&"ingot", 3);
        assert_eq!(task.after_insert(&"ingot", 3), 2);
        assert!(task.step(&mut network, &mut furnace, &mut one));
        assert_eq!(furnace.received, 1);
        assert_eq!(task.state, TaskState::Completed);
    }

    #[test]
    fn child_external_outputs_are_intercepted_into_the_task() {
        let patterns = Patterns(vec![
            layout(&[("ore", 1)], &[("ingot", 1)], true),
            layout(&[("ingot", 2)], &[("plate", 1)], false),
        ]);
        let mut network = Network {
            stored: List::from_iter([("ore", 2)]),
        };
        let plan = calculate_plan(&patterns, &network.stored, &"plate", 1).unwrap();
        let mut task = Task::new(&patterns, plan);
        let mut furnace = Furnace {
            accepts: true,
            ..Furnace::default()
        };
        let mut one = |_: &Layout<&'static str>| 1;
        task.step(&mut network, &mut furnace, &mut one);
        task.step(&mut network, &mut furnace, &mut one);
        task.step(&mut network, &mut furnace, &mut one);
        assert_eq!(task.before_insert(&"ingot", 2), 2);
        assert_eq!(task.internal.get(&"ingot"), 2);
        for _ in 0..3 {
            task.step(&mut network, &mut furnace, &mut one);
        }
        assert_eq!(task.state, TaskState::Completed);
        assert_eq!(network.stored.get(&"plate"), 1);
        assert!(task.internal.is_empty());
    }

    #[test]
    fn status_reports_each_stage_and_keeps_completed_pattern_weight() {
        let patterns = Patterns(vec![
            layout(&[("ore", 1)], &[("ingot", 1)], true),
            layout(&[("ingot", 2)], &[("plate", 1)], false),
        ]);
        let mut network = Network {
            stored: List::from_iter([("ore", 2)]),
        };
        let plan = calculate_plan(&patterns, &network.stored, &"plate", 1).unwrap();
        let mut task = Task::new(&patterns, plan);
        let item = |status: &TaskStatus<&'static str>, resource: &str| {
            status
                .items
                .iter()
                .find(|item| item.resource == resource)
                .cloned()
                .unwrap()
        };
        let status = task.status();
        assert_eq!(item(&status, "ore").extracting, 2);
        assert_eq!(item(&status, "ingot").scheduled, 2);
        assert_eq!(item(&status, "plate").crafting, 1);
        let mut furnace = Furnace::default();
        let mut one = |_: &Layout<&'static str>| 1;
        task.step(&mut network, &mut furnace, &mut one);
        task.step(&mut network, &mut furnace, &mut one);
        let status = task.status();
        assert_eq!(item(&status, "ore").stored, 2);
        assert_eq!(item(&status, "ingot").kind, ItemType::Rejected);
        furnace.accepts = true;
        task.step(&mut network, &mut furnace, &mut one);
        task.step(&mut network, &mut furnace, &mut one);
        let status = task.status();
        assert_eq!(item(&status, "ore").processing, 2);
        assert_eq!(
            item(&status, "ore").details,
            Some(SinkDetails {
                name: "Smelter".into(),
                stack: "furnace"
            })
        );
        assert!(status.items.iter().all(|item| item.resource != "ingot"));
        // An external pattern weighs what it has left to send, so only the plate counts.
        assert_eq!(status.percentage_completed, 0.0);
        assert_eq!(task.before_insert(&"ingot", 2), 2);
        task.step(&mut network, &mut furnace, &mut one);
        assert!(task.patterns.is_empty());
        assert_eq!(task.completed_weight, 1);
        assert_eq!(task.status().percentage_completed, 1.0);
    }
}
