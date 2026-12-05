//! Processing cable: queue recipe inputs into an adjacent machine and return
//! its real output to linked storage. Its optional 3x3 Crafter mode fills exact
//! shaped-grid slots; vanilla recipe matching and redstone still perform craft.

use crate::{
    filter::{Filter, ProcessPhase},
    inventory::{self, Store},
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

/// Actual units atomically moved in the current processing stage.
pub fn step(store: &mut impl Store, net: &Network, cable: Endpoint, policy: &Filter) -> u32 {
    if cable.role != Role::Process
        || !policy.process.active()
        || policy.patterns.is_empty()
        || policy.process.outputs.is_empty()
    {
        return 0;
    }
    match policy.process.phase {
        ProcessPhase::Exporting => {
            let Some(pattern) = policy.patterns.get(policy.process.index) else {
                return 0;
            };
            export_input(store, net, cable, policy, pattern)
        }
        ProcessPhase::Importing => {
            let Some(output) = policy.process.outputs.get(policy.process.index) else {
                return 0;
            };
            import_output(store, net, cable, policy, output)
        }
    }
}

fn export_input(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    requested: &Stack,
) -> u32 {
    let machine = Endpoint {
        face: policy.process.input_face,
        ..cable
    };
    let Some(entries) = inventory::list(store, net) else {
        return 0;
    };
    for entry in entries {
        if !policy.matches(&entry.item, requested) {
            continue;
        }
        let remaining = requested.count.saturating_sub(policy.process.progress);
        let moved = inventory::move_slots(
            store,
            entry.endpoint,
            entry.slot,
            &entry.item,
            machine,
            remaining.min(entry.item.count),
        );
        if moved > 0 {
            return moved;
        }
    }
    0
}

fn import_output(
    store: &mut impl Store,
    net: &Network,
    cable: Endpoint,
    policy: &Filter,
    output: &Stack,
) -> u32 {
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
        let moved = inventory::move_into_links(
            store,
            net,
            machine,
            slot,
            &stack,
            remaining.min(stack.count),
        );
        if moved > 0 {
            return moved;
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

    #[derive(Default)]
    struct Machine {
        bins: HashMap<(Pos, u8), Vec<Option<Vec<u8>>>>,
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
        policy.process.advanced(policy.patterns.len(), 1, 1);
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
        policy.process.advanced(policy.patterns.len(), 1, 1);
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
