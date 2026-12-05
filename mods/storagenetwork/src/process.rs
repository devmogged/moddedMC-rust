//! Processing cable: queue recipe inputs into an adjacent machine and return
//! its real output to linked storage. Its optional 3x3 Crafter mode fills exact
//! shaped-grid slots; vanilla recipe matching and redstone still perform craft.

use crate::{
    filter::{Filter, ProcessPhase},
    inventory::{self, SlotCheckpoint, Store},
    stack::Stack,
    topology::{Endpoint, Network, Role},
};
use moddedmc_api::{content::World, crafting::Crafting};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrafterGridPlan {
    Blocked,
    Ready,
    Fill { slot: u32, count: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrafterStep {
    pub moved: u32,
    /// A changed persisted in-flight marker; not atomic with machine slot writes.
    pub loaded: Option<bool>,
    /// The previously loaded grid has been emptied by crafting or manual clearing.
    pub finished: bool,
}

/// Convert the persisted nine-cell row-major pattern to the exact input shape
/// expected by Minecraft's own datapack recipe matcher.
pub fn recipe_grid(pattern: &[Option<Stack>]) -> Option<Vec<Vec<u8>>> {
    if pattern.len() != 9 || pattern.iter().all(Option::is_none) {
        return None;
    }
    pattern
        .iter()
        .map(|cell| match cell {
            Some(item) if item.count == 1 => item.with_count(1),
            Some(_) => None,
            None => Some(Vec::new()),
        })
        .collect()
}

/// Plan the next exact Crafter slot fill without mutating either inventory.
/// Any unexpected item or overfilled slot blocks the entire pattern; shaped
/// positions and empty cells are never compacted or shifted.
pub fn crafter_grid_plan(pattern: &[Option<Stack>], actual: &[Option<Stack>]) -> CrafterGridPlan {
    if pattern.len() != 9 || actual.len() != 9 || pattern.iter().all(Option::is_none) {
        return CrafterGridPlan::Blocked;
    }
    for (slot, (expected, current)) in pattern.iter().zip(actual).enumerate() {
        match (expected, current) {
            (None, None) => {}
            (None, Some(_)) => return CrafterGridPlan::Blocked,
            (Some(_), None) => {
                return CrafterGridPlan::Fill {
                    slot: slot as u32,
                    count: 1,
                };
            }
            (Some(expected), Some(current)) => {
                if !current.same_item(expected) || current.count > expected.count {
                    return CrafterGridPlan::Blocked;
                }
                if current.count < expected.count {
                    return CrafterGridPlan::Fill {
                        slot: slot as u32,
                        count: expected.count - current.count,
                    };
                }
            }
        }
    }
    CrafterGridPlan::Ready
}

/// Fill one configured 3x3 pattern into a vanilla Crafter. The recipe matcher
/// is the world's real built-in/datapack matcher; this code only supplies the
/// ingredients. Vanilla redstone still triggers crafting and ejects the result.
pub fn feed_crafter(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    crafting: Crafting,
    world: World<'_>,
) -> CrafterStep {
    if cable.role != Role::Process {
        return CrafterStep::default();
    }
    let pattern = &policy.process.crafting_grid;
    let Some(grid) = recipe_grid(pattern) else {
        return CrafterStep::default();
    };
    let machine = Endpoint {
        face: policy.process.input_face,
        ..cable
    };
    let Some(slots) = store.slots(machine) else {
        return CrafterStep::default();
    };
    if slots != 9 {
        return CrafterStep::default();
    }
    let mut actual = Vec::with_capacity(9);
    for slot in 0..9 {
        match store.stack(machine, slot) {
            None => actual.push(None),
            Some(raw) => {
                let Some(item) = Stack::parse(&raw) else {
                    return CrafterStep::default();
                };
                actual.push(Some(item));
            }
        }
    }
    let empty = actual.iter().all(Option::is_none);
    if empty && policy.process.crafting_loaded {
        return CrafterStep {
            finished: true,
            ..CrafterStep::default()
        };
    }
    let plan = crafter_grid_plan(pattern, &actual);
    if plan == CrafterGridPlan::Blocked {
        return CrafterStep::default();
    }
    // A partial grid on restart may predate the persisted marker. Infer it from
    // the Crafter's actual slots so a crash after a successful transfer cannot
    // leave the recipe editable while ingredients remain staged.
    let mut loaded = (!empty && !policy.process.crafting_loaded).then_some(true);
    if !policy.process.active() {
        return CrafterStep {
            loaded,
            ..CrafterStep::default()
        };
    }
    let Some(recipe) = crafting.match_recipe(world, 3, 3, &grid) else {
        return CrafterStep {
            loaded,
            ..CrafterStep::default()
        };
    };
    if Stack::parse(&recipe.result).is_none() {
        return CrafterStep {
            loaded,
            ..CrafterStep::default()
        };
    }
    let Some(entries) = inventory::list(store, net) else {
        return CrafterStep {
            loaded,
            ..CrafterStep::default()
        };
    };
    let mut moved = 0u32;
    for (slot, expected) in pattern.iter().enumerate() {
        let Some(expected) = expected else {
            continue;
        };
        let have = actual[slot].as_ref().map_or(0, |item| item.count);
        if have >= expected.count {
            continue;
        }
        let needed = expected.count - have;
        let accepted = inventory::fill_slot_from_entries(
            store,
            &entries,
            machine,
            slot as u32,
            expected,
            needed,
        );
        moved = moved.saturating_add(accepted);
        if accepted == needed {
            // Avoid a second transfer to this cell during the same tick. The
            // next tick always reconstructs its view from the live inventory.
            actual[slot] = Some(expected.clone());
        }
    }
    if moved > 0 && !policy.process.crafting_loaded {
        loaded = Some(true);
    }
    CrafterStep {
        moved,
        loaded,
        finished: false,
    }
}

/// Move one processing stack through the persisted cable escrow. The source
/// debit and escrow write share one journal transaction; destination insertion,
/// escrow clearing and stage progress share the next one.
pub fn step(store: &mut impl Store, net: &Network, cable: Endpoint, policy: &Filter) -> u32 {
    if cable.role != Role::Process
        || policy.patterns.is_empty()
        || policy.process.outputs.is_empty()
    {
        return 0;
    }
    if let Some(escrow) = &policy.process.escrow {
        return deliver_escrow(store, net, cable, policy, escrow);
    }
    if !policy.process.active() {
        return 0;
    }
    match policy.process.phase {
        ProcessPhase::Exporting => {
            let Some(pattern) = policy.patterns.get(policy.process.index) else {
                return 0;
            };
            escrow_input(store, net, cable, policy, pattern)
        }
        ProcessPhase::Importing => {
            let Some(output) = policy.process.outputs.get(policy.process.index) else {
                return 0;
            };
            escrow_output(store, cable, policy, output)
        }
    }
}

fn escrow_input(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    requested: &Stack,
) -> u32 {
    let Some(entries) = inventory::list(store, net) else {
        return 0;
    };
    for entry in entries {
        if !policy.matches(&entry.item, requested) {
            continue;
        }
        let remaining = requested.count.saturating_sub(policy.process.progress);
        let amount = remaining.min(entry.item.count);
        let Some(moved) = entry.item.with_count(amount) else {
            continue;
        };
        let Some(escrow) = Stack::parse(&moved) else {
            continue;
        };
        let mut replacement = policy.clone();
        replacement.process.escrow = Some(escrow);
        replacement.process.escrow_source = Some((entry.endpoint.target, entry.endpoint.face));
        if store.checkpoint_slot(SlotCheckpoint {
            cable: cable.cable,
            expected_filter: policy,
            replacement_filter: &replacement,
            endpoint: entry.endpoint,
            slot: entry.slot,
            expected: &entry.item.raw,
            moved: &moved,
            insert: false,
        }) {
            return amount;
        }
    }
    0
}

fn escrow_output(store: &mut impl Store, cable: Endpoint, policy: &Filter, output: &Stack) -> u32 {
    let machine = Endpoint {
        face: policy.process.output_face,
        ..cable
    };
    let Some(slots) = store.slots(machine) else {
        return 0;
    };
    for slot in 0..slots.min(256) {
        let Some(raw) = store.stack(machine, slot) else {
            continue;
        };
        let Some(stack) = Stack::parse(&raw) else {
            continue;
        };
        if !policy.matches(&stack, output) {
            continue;
        }
        let remaining = output.count.saturating_sub(policy.process.progress);
        let amount = remaining.min(stack.count);
        let Some(moved) = stack.with_count(amount) else {
            continue;
        };
        let Some(escrow) = Stack::parse(&moved) else {
            continue;
        };
        let mut replacement = policy.clone();
        replacement.process.escrow = Some(escrow);
        replacement.process.escrow_source = Some((machine.target, machine.face));
        if store.checkpoint_slot(SlotCheckpoint {
            cable: cable.cable,
            expected_filter: policy,
            replacement_filter: &replacement,
            endpoint: machine,
            slot,
            expected: &stack.raw,
            moved: &moved,
            insert: false,
        }) {
            return amount;
        }
    }
    0
}

fn deliver_escrow(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    escrow: &Stack,
) -> u32 {
    let Some((source, _)) = policy.process.escrow_source else {
        return 0;
    };
    let targets: Vec<Endpoint> = match policy.process.phase {
        ProcessPhase::Exporting => {
            let target = Endpoint {
                face: policy.process.input_face,
                ..cable
            };
            if target.target == source {
                Vec::new()
            } else {
                vec![target]
            }
        }
        ProcessPhase::Importing => net
            .endpoints
            .iter()
            .copied()
            .filter(|endpoint| endpoint.role == Role::Link && endpoint.target != source)
            .filter(|endpoint| {
                net.filters
                    .get(&endpoint.cable)
                    .is_none_or(|filter| filter.allows(escrow))
            })
            .collect(),
    };
    let Some(required) = (match policy.process.phase {
        ProcessPhase::Exporting => policy.patterns.get(policy.process.index),
        ProcessPhase::Importing => policy.process.outputs.get(policy.process.index),
    }) else {
        return 0;
    };
    for target in targets {
        let Some(slots) = store.slots(target) else {
            continue;
        };
        for slot in 0..slots.min(inventory::MAX_SLOTS as u32) {
            let expected = store.stack(target, slot).unwrap_or_default();
            let Some(remainder) = store.insert_slot(target, slot, &escrow.raw, true) else {
                continue;
            };
            let accepted = if remainder.is_empty() {
                escrow.count
            } else {
                let Some(rest) = Stack::parse(&remainder) else {
                    continue;
                };
                if !rest.same_item(escrow) || rest.count >= escrow.count {
                    continue;
                }
                escrow.count - rest.count
            };
            if accepted == 0 || accepted > required.count.saturating_sub(policy.process.progress) {
                continue;
            }
            let Some(moved) = escrow.with_count(accepted) else {
                continue;
            };
            let leftover = (accepted < escrow.count)
                .then(|| escrow.with_count(escrow.count - accepted))
                .flatten()
                .and_then(|raw| Stack::parse(&raw));
            let mut replacement = policy.clone();
            replacement.process.escrow = leftover;
            if replacement.process.escrow.is_none() {
                replacement.process.escrow_source = None;
            }
            replacement
                .process
                .advanced(policy.patterns.len(), required.count, accepted);
            if store.checkpoint_slot(SlotCheckpoint {
                cable: cable.cable,
                expected_filter: policy,
                replacement_filter: &replacement,
                endpoint: target,
                slot,
                expected: &expected,
                moved: &moved,
                insert: true,
            }) {
                return accepted;
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        filter::ProcessPhase,
        topology::{Node, discover},
    };
    use fastnbt::Value;
    use moddedmc_api::Pos;
    use std::collections::HashMap;

    fn p(x: i32, z: i32) -> Pos {
        Pos { x, y: 64, z }
    }
    fn item(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&HashMap::from([
            ("id".to_owned(), Value::String(id.into())),
            ("count".to_owned(), Value::Int(count)),
        ]))
        .unwrap()
    }

    fn item_with_marker(id: &str, count: i32, marker: i32) -> Vec<u8> {
        let components = HashMap::from([(
            "minecraft:custom_data".to_owned(),
            Value::Compound(HashMap::from([("Marker".to_owned(), Value::Int(marker))])),
        )]);
        fastnbt::to_bytes(&HashMap::from([
            ("id".to_owned(), Value::String(id.into())),
            ("count".to_owned(), Value::Int(count)),
            ("components".to_owned(), Value::Compound(components)),
        ]))
        .unwrap()
    }

    #[derive(Default)]
    struct Machine {
        bins: HashMap<(Pos, u8), Vec<Option<Vec<u8>>>>,
        checkpoints: HashMap<Pos, Filter>,
    }
    impl Store for Machine {
        fn slots(&mut self, ep: Endpoint) -> Option<u32> {
            Some(self.bins.get(&(ep.target, ep.face))?.len() as u32)
        }
        fn stack(&mut self, ep: Endpoint, slot: u32) -> Option<Vec<u8>> {
            self.bins
                .get(&(ep.target, ep.face))?
                .get(slot as usize)?
                .clone()
        }
        fn insert(&mut self, ep: Endpoint, data: &[u8], simulate: bool) -> Option<Vec<u8>> {
            let _ = Stack::parse(data)?;
            let slot = self
                .bins
                .get_mut(&(ep.target, ep.face))?
                .iter_mut()
                .find(|s| s.is_none())?;
            if !simulate {
                *slot = Some(data.to_vec());
            }
            Some(Vec::new())
        }
        fn transfer(
            &mut self,
            source: Endpoint,
            slot: u32,
            expected: &[u8],
            target: Endpoint,
            target_slot: u32,
            amount: u32,
        ) -> u32 {
            if source.target == target.target || amount == 0 {
                return 0;
            }
            let Some(raw) = self.stack(source, slot) else {
                return 0;
            };
            if raw != expected {
                return 0;
            }
            let Some(src) = Stack::parse(&raw) else {
                return 0;
            };
            let Some(dest_bin) = self.bins.get(&(target.target, target.face)) else {
                return 0;
            };
            let Some(destination) = dest_bin.get(target_slot as usize) else {
                return 0;
            };
            let space = if let Some(raw) = destination {
                let Some(dest) = Stack::parse(raw) else {
                    return 0;
                };
                if !dest.same_item(&src) {
                    return 0;
                }
                64u32.saturating_sub(dest.count)
            } else {
                64
            };
            let moved = amount.min(src.count).min(space);
            if moved == 0 {
                return 0;
            }
            let Some(source_bin) = self.bins.get_mut(&(source.target, source.face)) else {
                return 0;
            };
            source_bin[slot as usize] = (src.count > moved)
                .then(|| src.with_count(src.count - moved))
                .flatten();
            let Some(target_bin) = self.bins.get_mut(&(target.target, target.face)) else {
                return 0;
            };
            let current = target_bin[target_slot as usize]
                .as_ref()
                .and_then(|bytes| Stack::parse(bytes))
                .map_or(0, |stack| stack.count);
            target_bin[target_slot as usize] = src.with_count(current + moved);
            moved
        }

        fn insert_slot(
            &mut self,
            endpoint: Endpoint,
            slot: u32,
            offered: &[u8],
            simulate: bool,
        ) -> Option<Vec<u8>> {
            let item = Stack::parse(offered)?;
            let current = self.stack(endpoint, slot);
            let count = if let Some(raw) = current {
                let present = Stack::parse(&raw)?;
                if !present.same_item(&item) {
                    return Some(offered.to_vec());
                }
                present.count
            } else {
                0
            };
            let accepted = item.count.min(64u32.saturating_sub(count));
            if accepted == 0 {
                return Some(offered.to_vec());
            }
            if !simulate {
                let bins = self.bins.get_mut(&(endpoint.target, endpoint.face))?;
                let destination = bins.get_mut(slot as usize)?;
                *destination = item.with_count(count + accepted);
            }
            if accepted == item.count {
                Some(Vec::new())
            } else {
                item.with_count(item.count - accepted)
            }
        }

        fn checkpoint_slot(&mut self, checkpoint: SlotCheckpoint<'_>) -> bool {
            let SlotCheckpoint {
                cable,
                replacement_filter,
                endpoint,
                slot,
                expected,
                moved,
                insert,
                ..
            } = checkpoint;
            let Some(bin) = self.bins.get_mut(&(endpoint.target, endpoint.face)) else {
                return false;
            };
            let Some(current) = bin.get_mut(slot as usize) else {
                return false;
            };
            if current.as_deref().unwrap_or_default() != expected {
                return false;
            }
            let Some(moved_item) = Stack::parse(moved) else {
                return false;
            };
            if insert {
                let count = if let Some(raw) = current {
                    let Some(existing) = Stack::parse(raw) else {
                        return false;
                    };
                    if !existing.same_item(&moved_item) {
                        return false;
                    }
                    existing.count
                } else {
                    0
                };
                if count + moved_item.count > 64 {
                    return false;
                }
                *current = moved_item.with_count(count + moved_item.count);
            } else {
                let Some(existing) = current.as_ref().and_then(|raw| Stack::parse(raw)) else {
                    return false;
                };
                if !existing.same_item(&moved_item) || moved_item.count > existing.count {
                    return false;
                }
                *current = existing.with_count(existing.count - moved_item.count);
            }
            self.checkpoints.insert(cable, replacement_filter.clone());
            true
        }
    }

    #[test]
    fn machine_does_real_work_between_persisted_export_and_import_phases() {
        let map = HashMap::from([
            (
                p(0, 0),
                Node {
                    role: Role::Root,
                    face: 1,
                },
            ),
            (
                p(1, 0),
                Node {
                    role: Role::Link,
                    face: 5,
                },
            ),
            (
                p(0, 1),
                Node {
                    role: Role::Process,
                    face: 3,
                },
            ),
        ]);
        let mut net = discover(|pos| map.get(&pos).copied(), p(0, 0)).unwrap();
        let link = net
            .endpoints
            .iter()
            .find(|e| e.role == Role::Link)
            .copied()
            .unwrap();
        let process = net
            .endpoints
            .iter()
            .find(|e| e.role == Role::Process)
            .copied()
            .unwrap();
        // Side-specific furnace-like machine: input is up, output is down.
        let mut machine = Machine::default();
        machine.bins.insert(
            (link.target, link.face),
            vec![Some(item("minecraft:iron_ore", 3)), None],
        );
        machine.bins.insert((process.target, 1), vec![None]);
        machine.bins.insert((process.target, 0), vec![None]);
        let mut policy = Filter::defaults("storagenetwork:process_kabel");
        assert!(policy.add(&Stack::parse(&item("minecraft:iron_ore", 1)).unwrap()));
        policy
            .process
            .outputs
            .push(Stack::parse(&item("minecraft:iron_ingot", 1)).unwrap());
        assert_eq!(step(&mut machine, &net, process, &policy), 0); // not queued
        policy.process.pending = 1;
        assert_eq!(step(&mut machine, &net, process, &policy), 1);
        policy = machine.checkpoints.remove(&process.cable).unwrap();
        assert_eq!(
            policy.process.escrow.as_ref().unwrap().id,
            "minecraft:iron_ore"
        );
        assert_eq!(step(&mut machine, &net, process, &policy), 1);
        policy = machine.checkpoints.remove(&process.cable).unwrap();
        assert_eq!(policy.process.phase, ProcessPhase::Importing);
        assert_eq!(machine.slots(process), None); // default cable face is not machine input
        assert_eq!(
            Stack::parse(machine.bins[&(process.target, 1)][0].as_ref().unwrap())
                .unwrap()
                .id,
            "minecraft:iron_ore"
        );
        assert_eq!(step(&mut machine, &net, process, &policy), 0); // output not ready
        machine.bins.get_mut(&(process.target, 1)).unwrap()[0] = None;
        machine.bins.get_mut(&(process.target, 0)).unwrap()[0] =
            Some(item("minecraft:iron_ingot", 1));
        assert_eq!(step(&mut machine, &net, process, &policy), 1);
        policy = machine.checkpoints.remove(&process.cable).unwrap();
        assert_eq!(step(&mut machine, &net, process, &policy), 1);
        policy = machine.checkpoints.remove(&process.cable).unwrap();
        assert_eq!(policy.process.phase, ProcessPhase::Exporting);
        assert_eq!(policy.process.pending, 0);
        assert_eq!(step(&mut machine, &net, process, &policy), 0);
        assert_eq!(
            Stack::parse(machine.bins[&(link.target, link.face)][1].as_ref().unwrap())
                .unwrap()
                .id,
            "minecraft:iron_ingot"
        );
        net.order_endpoints();
    }

    #[test]
    fn partial_escrow_delivery_preserves_components_and_advances_only_accepted_count() {
        let map = HashMap::from([
            (
                p(0, 0),
                Node {
                    role: Role::Root,
                    face: 1,
                },
            ),
            (
                p(1, 0),
                Node {
                    role: Role::Link,
                    face: 5,
                },
            ),
            (
                p(0, 1),
                Node {
                    role: Role::Process,
                    face: 3,
                },
            ),
        ]);
        let net = discover(|pos| map.get(&pos).copied(), p(0, 0)).unwrap();
        let process = net
            .endpoints
            .iter()
            .find(|endpoint| endpoint.role == Role::Process)
            .copied()
            .unwrap();
        let link = net
            .endpoints
            .iter()
            .find(|endpoint| endpoint.role == Role::Link)
            .copied()
            .unwrap();
        let mut machine = Machine::default();
        machine.bins.insert(
            (process.target, 1),
            vec![Some(item_with_marker("minecraft:iron_ore", 63, 47)), None],
        );
        let configured = Stack::parse(&item_with_marker("minecraft:iron_ore", 2, 47)).unwrap();
        let escrow = configured.with_count(2).unwrap();
        let mut policy = Filter::defaults("storagenetwork:process_kabel");
        policy.patterns.push(configured);
        policy
            .process
            .outputs
            .push(Stack::parse(&item("minecraft:iron_ingot", 1)).unwrap());
        policy.process.pending = 1;
        policy.process.escrow = Some(Stack::parse(&escrow).unwrap());
        policy.process.escrow_source = Some((link.target, link.face));

        // The first slot accepts one of two escrowed items; no stage progress
        // may be recorded for the still-unaccepted item.
        assert_eq!(step(&mut machine, &net, process, &policy), 1);
        policy = machine.checkpoints.remove(&process.cable).unwrap();
        assert_eq!(policy.process.progress, 1);
        let remaining = policy.process.escrow.as_ref().unwrap();
        assert_eq!(remaining.count, 1);
        assert!(remaining.same_item(&policy.patterns[0]));

        // Recovery delivers the last item into the next slot exactly once.
        assert_eq!(step(&mut machine, &net, process, &policy), 1);
        policy = machine.checkpoints.remove(&process.cable).unwrap();
        assert!(policy.process.escrow.is_none());
        assert_eq!(policy.process.phase, ProcessPhase::Importing);
        assert_eq!(policy.process.pending, 1);
        for (slot, saved) in machine.bins[&(process.target, 1)]
            .iter()
            .take(2)
            .enumerate()
        {
            let saved = saved
                .as_ref()
                .and_then(|bytes| Stack::parse(bytes))
                .unwrap();
            assert_eq!(saved.count, if slot == 0 { 64 } else { 1 });
            assert!(saved.same_item(&policy.patterns[0]));
        }
    }

    #[test]
    fn shaped_pattern_conversion_preserves_empty_cells_and_row_major_positions() {
        let oak = Stack::parse(&item("minecraft:oak_planks", 1)).unwrap();
        let stick = Stack::parse(&item("minecraft:stick", 1)).unwrap();
        let mut pattern = vec![None; 9];
        pattern[0] = Some(oak);
        pattern[4] = Some(stick);
        pattern[8] = Some(Stack::parse(&item("minecraft:oak_planks", 1)).unwrap());

        let grid = recipe_grid(&pattern).unwrap();
        assert_eq!(grid.len(), 9);
        assert_eq!(Stack::parse(&grid[0]).unwrap().id, "minecraft:oak_planks");
        assert!(grid[1].is_empty());
        assert!(grid[2].is_empty());
        assert!(grid[3].is_empty());
        assert_eq!(Stack::parse(&grid[4]).unwrap().id, "minecraft:stick");
        assert!(grid[5].is_empty());
        assert!(grid[6].is_empty());
        assert!(grid[7].is_empty());
        assert_eq!(Stack::parse(&grid[8]).unwrap().id, "minecraft:oak_planks");

        let mut invalid = pattern;
        invalid[4] = Some(Stack::parse(&item("minecraft:stick", 2)).unwrap());
        assert!(recipe_grid(&invalid).is_none());
    }

    #[test]
    fn crafter_plan_fills_the_exact_missing_cell_and_never_compacts_shapes() {
        let oak = Stack::parse(&item("minecraft:oak_planks", 1)).unwrap();
        let stick = Stack::parse(&item("minecraft:stick", 1)).unwrap();
        let mut pattern = vec![None; 9];
        pattern[0] = Some(oak.clone());
        pattern[4] = Some(stick.clone());
        pattern[8] = Some(oak.clone());
        let mut actual = vec![None; 9];
        actual[0] = Some(oak.clone());

        assert_eq!(
            crafter_grid_plan(&pattern, &actual),
            CrafterGridPlan::Fill { slot: 4, count: 1 }
        );
        actual[4] = Some(stick);
        assert_eq!(
            crafter_grid_plan(&pattern, &actual),
            CrafterGridPlan::Fill { slot: 8, count: 1 }
        );
        actual[8] = Some(oak);
        assert_eq!(crafter_grid_plan(&pattern, &actual), CrafterGridPlan::Ready);
    }

    #[test]
    fn crafter_plan_fails_closed_on_wrong_items_extra_cells_and_overfill() {
        let oak = Stack::parse(&item("minecraft:oak_planks", 1)).unwrap();
        let stick = Stack::parse(&item("minecraft:stick", 1)).unwrap();
        let mut pattern = vec![None; 9];
        pattern[0] = Some(oak.clone());
        pattern[4] = Some(stick.clone());
        let mut actual = vec![None; 9];
        actual[0] = Some(stick.clone());
        assert_eq!(
            crafter_grid_plan(&pattern, &actual),
            CrafterGridPlan::Blocked
        );
        actual[0] = Some(oak.clone());
        actual[1] = Some(stick.clone());
        assert_eq!(
            crafter_grid_plan(&pattern, &actual),
            CrafterGridPlan::Blocked
        );
        actual[1] = None;
        actual[4] = Some(Stack::parse(&item("minecraft:stick", 2)).unwrap());
        assert_eq!(
            crafter_grid_plan(&pattern, &actual),
            CrafterGridPlan::Blocked
        );
        assert!(recipe_grid(&vec![None; 9]).is_none());
        assert!(recipe_grid(&pattern[..8]).is_none());
    }
}
