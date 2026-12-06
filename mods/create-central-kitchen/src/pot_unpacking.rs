//! Adapts the cooking-pot snapshot and package order to the release's unpacking planner.

use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    services::{
        create_package_unpack::{self, Unpackers},
        farmersdelight_pot_unpack::{self, PotUnpack, SLOTS},
    },
    stacks::{self, ItemStacks},
};
use serde::Deserialize;

use crate::recipe_unpacking::{
    self, Accepted, Candidate, ContextEntry, Device, Ingredient, ItemHandler, Stack,
};

static HOST: OnceLock<(Unpackers, PotUnpack, ItemStacks)> = OnceLock::new();

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set((
        create_package_unpack::require()?,
        farmersdelight_pot_unpack::require()?,
        stacks::require()?,
    ));
    Ok(())
}

pub(crate) fn register() -> bool {
    HOST.get()
        .is_some_and(|(unpackers, _, _)| unpackers.declare(crate::POT, plan, refresh))
}

#[derive(Deserialize)]
struct Requested {
    item_stack: Value,
    count: i32,
}

#[derive(Deserialize)]
struct Package {
    items: Vec<Value>,
    pattern: Vec<Requested>,
}

fn plan(_: World<'_>, _: Pos, before: &[u8], payload: &[u8]) -> Option<Vec<u8>> {
    let &(_, pot, stacks) = HOST.get()?;
    let package: Package = fastnbt::from_bytes(payload).ok()?;
    if !(1..=9).contains(&package.items.len()) || package.pattern.len() > 9 {
        return None;
    }
    let mut identities = Vec::new();
    let items = package
        .items
        .into_iter()
        .map(|value| read_stack(stacks, &mut identities, value))
        .collect::<Option<Vec<_>>>()?;
    let requests = package
        .pattern
        .into_iter()
        .map(|request| {
            Some(ContextEntry {
                stack: read_stack(stacks, &mut identities, request.item_stack)?,
                count: request.count,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let mut inventory = Inventory(std::array::from_fn(|_| Stack::empty()));
    for (slot, saved) in inventory.0.iter_mut().zip(pot.read(before)?) {
        if !saved.is_empty() {
            *slot = read_stack(stacks, &mut identities, fastnbt::from_bytes(&saved).ok()?)?;
        }
    }

    // Ingredient acceptance depends on item ID. Components still distinguish
    // stacks when grouping servings and checking existing slot capacity.
    let mut samples: Vec<&str> = items
        .iter()
        .chain(requests.iter().map(|r| &r.stack))
        .chain(inventory.0.iter())
        .filter(|s| !s.is_empty())
        .map(|s| s.item.as_str())
        .collect();
    samples.sort_unstable();
    samples.dedup();
    let recipes = pot
        .recipes(&samples)?
        .iter()
        .map(|bytes| candidate(bytes, &samples))
        .collect::<Option<Vec<_>>>()?;
    let device = Device {
        inventory: &inventory,
        slot_start: 0,
        slot_count: SLOTS as i32,
        recipes: &recipes,
    };
    let plan = recipe_unpacking::plan(&device, &items, Some(&requests), |_| true)?;
    if !plan.apply(&mut inventory, true) {
        return None;
    }
    let mut additions = std::array::from_fn(|_| Vec::new());
    for (bytes, stack) in additions.iter_mut().zip(plan.additions()) {
        if !stack.is_empty() {
            let index = usize::from(*stack.components.first()?);
            let saved = identities.get(index)?.clone();
            let Value::Compound(mut fields) = saved else {
                return None;
            };
            fields.insert("count".into(), Value::Int(stack.count));
            *bytes = fastnbt::to_bytes(&fields).ok()?;
        }
    }
    // The pot composes and validates the full edit against the same preimage.
    pot.compose(before, &additions)
}

fn candidate(bytes: &[u8], samples: &[&str]) -> Option<Candidate> {
    let (id, masks): (String, Vec<u32>) = serde_json::from_slice(bytes).ok()?;
    let ingredients = masks
        .into_iter()
        .map(|mask| Ingredient {
            accepted: samples
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, sample)| Accepted::item(sample))
                .collect(),
        })
        .collect();
    Some(Candidate::new(&id, ingredients))
}

fn read_stack(stacks: ItemStacks, identities: &mut Vec<Value>, mut value: Value) -> Option<Stack> {
    let Value::Compound(fields) = &mut value else {
        return None;
    };
    let Value::String(id) = fields.get("id")? else {
        return None;
    };
    if id == "minecraft:air" {
        return Some(Stack::empty());
    }
    let item = id.clone();
    let info = stacks.info(&fastnbt::to_bytes(&*fields).ok()?)?;
    let count = i32::try_from(info.count).ok()?;
    let max_stack = i32::try_from(info.max_count).ok()?;
    fields.remove("count");
    if matches!(fields.get("components"), Some(Value::Compound(parts)) if parts.is_empty()) {
        fields.remove("components");
    }
    // Compare parsed NBT values so map iteration order never affects equality.
    let index = identities
        .iter()
        .position(|sample| *sample == value)
        .unwrap_or(identities.len());
    if index == identities.len() {
        identities.push(value);
    }
    Some(Stack {
        item,
        components: vec![u8::try_from(index).ok()?],
        count,
        max_stack,
    })
}

struct Inventory([Stack; SLOTS]);

impl ItemHandler for Inventory {
    fn slots(&self) -> usize {
        self.0.len()
    }

    fn stack_in_slot(&self, slot: usize) -> Stack {
        self.0[slot].clone()
    }

    fn slot_limit(&self, _: usize) -> i32 {
        64
    }

    fn is_item_valid(&self, _: usize, _: &Stack) -> bool {
        true
    }

    fn insert_item(&mut self, slot: usize, stack: &Stack, simulate: bool) -> i32 {
        let current = &mut self.0[slot];
        if !current.is_empty()
            && (current.item != stack.item || current.components != stack.components)
        {
            return stack.count;
        }
        let room = (64.min(stack.max_stack) - current.count).max(0);
        let inserted = room.min(stack.count);
        if !simulate && inserted > 0 {
            let total = current.count + inserted;
            *current = stack.clone();
            current.count = total;
        }
        stack.count - inserted
    }
}

fn refresh(world: World<'_>, pos: Pos) {
    if let Some((_, pot, _)) = HOST.get() {
        pot.refresh(world, pos);
    }
}
