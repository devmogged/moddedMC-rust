//! Create 6.0.10 DropperMovementBehaviour and default mounted dispensing.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    containers::NO_FACE,
    content::{self, BlockUpdate, World},
    effects::SOUND_BLOCKS,
    fluid_world::{self, NativeFluidPlacementSource, NativeFluidPlacementStatus},
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTAINERS, CONTENT, DIRECTIONS, EFFECTS, STACKS, TAGS,
    belt_inventory::{count, with_count},
    collider::Frame,
    contraption::{Blocks, PaletteEntry},
    filtering::same_item,
    fluids::{open_end_runtime::waterlogged_state, pipe_connection::FluidStack, potion_container},
    kinetics::{FACES, offset},
    portable_storage,
    processing_recipes::item_id,
};

type Tag = HashMap<String, Value>;

pub(crate) fn is_dispensing_storage(id: &str) -> bool {
    matches!(id, "minecraft:dispenser" | "minecraft:dropper")
}

/// The nine private slots are not part of GetAllItems. The scheduled native
/// pulse belongs to the old world cell; the carried machine only responds to
/// its movement visits, even if the last stationary blockstate was triggered.
pub(crate) fn capture(world: World<'_>, pos: Pos, entry: &PaletteEntry) -> Option<Tag> {
    if !matches!(
        entry.properties.get("triggered").map(String::as_str),
        Some("false" | "true")
    ) {
        return None;
    }
    let mut tag: Tag = fastnbt::from_bytes(&world.block_entity(pos)?).ok()?;
    valid_private_inventory(&entry.name, &tag)?;
    for key in ["x", "y", "z"] {
        tag.remove(key);
    }
    Some(tag)
}

pub(crate) fn native_cart_inventory(id: &str, tag: &Tag) -> bool {
    is_dispensing_storage(id)
        && !tag.contains_key("lock")
        && valid_private_inventory(id, tag).is_some()
}

fn valid_private_inventory(id: &str, tag: &Tag) -> Option<()> {
    if !matches!(tag.get("id"), Some(Value::String(actual)) if actual == id)
        || [
            "LootTable",
            "LootTableSeed",
            "PumpkinCustomData",
            "BukkitValues",
        ]
        .into_iter()
        .any(|key| tag.contains_key(key))
    {
        return None;
    }
    if let Some(value) = tag.get("Items") {
        let Value::List(items) = value else {
            return None;
        };
        let mut occupied = [false; 9];
        for item in items {
            let seen = occupied.get_mut(slot(item)?)?;
            if std::mem::replace(seen, true) || item_id(item).is_none() || count(item) <= 0 {
                return None;
            }
        }
    }
    Some(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Actor {
    index: u32,
    first_movement: bool,
}

impl Actor {
    pub(crate) fn new(index: u32) -> Self {
        Self {
            index,
            first_movement: true,
        }
    }

    pub(crate) fn block_index(&self) -> usize {
        self.index as usize
    }

    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        body: &mut Blocks,
        before: Frame,
        after: Frame,
    ) -> bool {
        let Some((index, dropper, outlet)) = self.arrival(body, before, after) else {
            return false;
        };
        let mut changed = self.first_movement;
        self.first_movement = false;
        let _ = visit(world, body, index, dropper, outlet, &mut changed);
        changed
    }

    fn arrival(&self, body: &Blocks, before: Frame, after: Frame) -> Option<(usize, bool, Outlet)> {
        let index = self.index as usize;
        let block = body.block_list.get(index)?;
        let entry = body.palette.get(block.palette_index())?;
        if !is_dispensing_storage(&entry.name) || body.disabled_actors.disables(&entry.name) {
            return None;
        }
        let facing = entry.properties.get("facing")?;
        let face = DIRECTIONS
            .iter()
            .position(|direction| *direction == facing)?;
        let local = block.local_pos().map(|n| f64::from(n) + 0.5);
        let old = before.to_world(local);
        let new = after.to_world(local);
        let motion = std::array::from_fn(|i| new[i] - old[i]);
        let at = new.map(|n| n.floor() as i32);
        if old.map(|n| n.floor() as i32) == at
            && !(self.first_movement && motion.iter().any(|n| n.abs() > 1.0e-9))
        {
            return None;
        }
        let [x, y, z] = at;
        let normal = after.to_world_direction(FACES[face].map(f64::from));
        Some((
            index,
            entry.name == "minecraft:dropper",
            Outlet {
                origin: Pos { x, y, z },
                normal,
                motion,
            },
        ))
    }
}

fn slot(item: &Value) -> Option<usize> {
    let Value::Compound(fields) = item else {
        return None;
    };
    let Value::Byte(n) = fields.get("Slot")? else {
        return None;
    };
    usize::try_from(*n).ok().filter(|&n| n < 9)
}

fn private_items(body: &Blocks, index: usize) -> Option<&Vec<Value>> {
    match body.block_list.get(index)?.nbt.as_ref()?.get("Items")? {
        Value::List(items) => Some(items),
        _ => None,
    }
}

fn private_items_mut(body: &mut Blocks, index: usize) -> Option<&mut Vec<Value>> {
    match body
        .block_list
        .get_mut(index)?
        .nbt
        .as_mut()?
        .get_mut("Items")?
    {
        Value::List(items) => Some(items),
        _ => None,
    }
}

fn stack_without_slot(item: &Value, amount: i32) -> Value {
    let mut item = with_count(item, amount);
    if let Value::Compound(tag) = &mut item {
        tag.remove("Slot");
    }
    item
}

fn closest_face(normal: [f64; 3]) -> usize {
    let mut face = 0;
    let mut largest = f64::NEG_INFINITY;
    for (i, direction) in FACES.iter().enumerate() {
        let dot = (0..3)
            .map(|axis| f64::from(direction[axis]) * normal[axis])
            .sum();
        if dot > largest {
            largest = dot;
            face = i;
        }
    }
    face
}

enum Action {
    Ordinary,
    Firework,
    NativeDispense,
    SpawnEgg,
    EmptyBucket,
    Bottle,
    FilledBucket(String),
}

impl Action {
    fn for_stack(item: &Value, dropper: bool, archive_outputs: bool) -> Option<Self> {
        if dropper {
            Some(Self::Ordinary)
        } else {
            Self::dispenser(item, archive_outputs)
        }
    }

    fn dispenser(item: &Value, archive_outputs: bool) -> Option<Self> {
        let id = item_id(item)?;
        Some(match id {
            "minecraft:firework_rocket" => Self::Firework,
            // Only the rail/cart owner has the real archive payment boundary.
            // Leave non-rail behavior unchanged until its settlement is available.
            "minecraft:snowball" if archive_outputs => Self::NativeDispense,
            "minecraft:splash_potion"
            | "minecraft:lingering_potion"
            | "minecraft:fire_charge"
            | "minecraft:tnt" => Self::NativeDispense,
            "minecraft:bucket" => Self::EmptyBucket,
            "minecraft:glass_bottle" => Self::Bottle,
            "minecraft:water_bucket" => Self::FilledBucket("minecraft:water".into()),
            "minecraft:lava_bucket" => Self::FilledBucket("minecraft:lava".into()),
            _ => {
                if moddedmc_api::projectile_world::require_mounted_spawn_eggs()
                    .is_ok_and(|eggs| eggs.recognizes(id))
                {
                    return Some(Self::SpawnEgg);
                }
                if let Some(identity) = fluid_world::require_registration()
                    .ok()
                    .and_then(|api| api.by_bucket(id))
                    && fluid_world::require_native()
                        .ok()
                        .and_then(|api| api.definition(&identity.source))
                        .is_some()
                {
                    return Some(Self::FilledBucket(identity.source));
                }
                // DispenserMovementBehaviour uses the same default as a
                // mounted Dropper for vanilla items without a registered mounted
                // action. Keep the remaining typed families out of loose output;
                // an external mod may also contribute its own mounted behavior.
                if !id
                    .strip_prefix("minecraft:")
                    .is_some_and(|path| !path.ends_with("_spawn_egg") && !path.ends_with("_bucket"))
                {
                    return None;
                }
                Self::Ordinary
            }
        })
    }
}

fn plain_stack(id: &str) -> Value {
    fastnbt::nbt!({"id": id, "count": 1i32})
}

fn with_slot(mut item: Value, position: usize) -> Value {
    if let Value::Compound(fields) = &mut item {
        fields.insert("Slot".into(), Value::Byte(position as i8));
    }
    item
}

#[derive(Clone, Copy)]
struct Outlet {
    origin: Pos,
    normal: [f64; 3],
    motion: [f64; 3],
}

impl Outlet {
    fn target(self) -> Pos {
        offset(self.origin, FACES[closest_face(self.normal)])
    }

    fn eject(self, world: World<'_>, item: &Value) -> Option<()> {
        world.block_state(self.target())?;
        let bytes = fastnbt::to_bytes(item).ok()?;
        eject(world, self.origin, self.normal, self.motion, &bytes).then_some(())
    }
}

/// Create's explicit empty-bucket/bottle actions return to the private
/// inventory first, then to carried storage, then eject from the mouth.
fn return_container(
    world: World<'_>,
    body: &mut Blocks,
    index: usize,
    outlet: Outlet,
    item: Value,
) -> Option<()> {
    if keep_container(body, index, &item)? {
        return Some(());
    }
    outlet.eject(world, &item)
}

fn keep_container(body: &mut Blocks, index: usize, item: &Value) -> Option<bool> {
    let max = STACKS
        .get()?
        .info(&fastnbt::to_bytes(item).ok()?)?
        .max_count as i32;
    let private = private_items_mut(body, index)?;
    for position in 0..9 {
        match private
            .iter_mut()
            .find(|stack| slot(stack) == Some(position))
        {
            Some(stack) if same_item(stack, item, true) && count(stack) < max => {
                *stack = with_count(stack, count(stack) + 1);
                return Some(true);
            }
            None => {
                private.push(with_slot(item.clone(), position));
                return Some(true);
            }
            _ => {}
        }
    }
    Some(body.insert_mounted_items(item, max, false) == 0)
}

fn pickup_bucket(
    world: World<'_>,
    body: &mut Blocks,
    index: usize,
    outlet: Outlet,
    empty: &Value,
) -> Option<()> {
    let target = outlet.target();
    let cell = fluid_world::require().ok()?.inspect(world, target)?;
    let content = CONTENT.get()?;
    let air = content.state("minecraft:air")?;
    let (state, filled) = if content.state("minecraft:powder_snow") == Some(cell.state) {
        (air, "minecraft:powder_snow_bucket".to_owned())
    } else if cell.source && (cell.liquid_block || cell.waterlogged) {
        let fluid = cell.fluid.as_deref()?;
        let filled = match fluid {
            "minecraft:water" => "minecraft:water_bucket".to_owned(),
            "minecraft:lava" => "minecraft:lava_bucket".to_owned(),
            id => {
                fluid_world::require_registration()
                    .ok()?
                    .by_fluid(id)?
                    .bucket
            }
        };
        (
            if cell.waterlogged {
                waterlogged_state(&cell, false)?
            } else {
                air
            },
            filled,
        )
    } else if cell.liquid_block {
        // BucketPickup exists on a flowing LiquidBlock but returns empty.
        // The released mounted action still shrinks the selected bucket.
        return Some(());
    } else {
        return outlet.eject(world, empty);
    };
    let transition = |expected, next| {
        world.compare_transition(
            BlockUpdate {
                position: target,
                state: next,
                flags: content::UPDATE_ALL,
            },
            expected,
            None,
        )
    };
    if !transition(cell.state, state) {
        return None;
    }
    if return_container(world, body, index, outlet, plain_stack(&filled)).is_none() {
        // Output may be refused if the destination disappears at the edge
        // of loaded chunks. Never resurrect a separately changed cell.
        let _ = transition(state, cell.state);
        return None;
    }
    dispense_cue(world, outlet.origin, outlet.normal);
    Some(())
}

fn bottle_water(world: World<'_>, body: &mut Blocks, index: usize, outlet: Outlet) -> Option<()> {
    return_container(world, body, index, outlet, water_potion(world, outlet)?)
}

fn full_hive(world: World<'_>, outlet: Outlet) -> Option<(Pos, u32)> {
    let target = outlet.target();
    let expected = world.block_state(target)?;
    let state = PaletteEntry::parse(&CONTENT.get()?.describe_state(expected)?);
    (matches!(
        state.name.as_str(),
        "minecraft:beehive" | "minecraft:bee_nest"
    ) && state
        .properties
        .get("honey_level")
        .is_some_and(|level| level == "5"))
    .then_some((target, expected))
}

fn bottle_hive(
    world: World<'_>,
    body: &mut Blocks,
    index: usize,
    outlet: Outlet,
    selection: (usize, &Value),
    target: (Pos, u32),
) -> bool {
    let (position, expected) = target;
    let (slot, raw) = selection;
    // Work on a staged cargo image. An unavailable outlet, return or stale hive
    // must leave the paid bottle in the live contraption and its occupants untouched.
    world.bottle_full_beehive(position, expected, || {
        let mut staged = body.clone();
        let result = plain_stack("minecraft:honey_bottle");
        let Some(retained) = keep_container(&mut staged, index, &result) else {
            return false;
        };
        if debit(&mut staged, index, slot, raw).is_none()
            || (!retained && outlet.eject(world, &result).is_none())
        {
            return false;
        }
        *body = staged;
        true
    })
}

fn water_potion(world: World<'_>, outlet: Outlet) -> Option<Value> {
    let cell = fluid_world::require()
        .ok()?
        .inspect(world, outlet.target())?;
    let fluid = cell.fluid.as_deref()?;
    if !matches!(fluid, "minecraft:water" | "minecraft:flowing_water")
        && !TAGS.get()?.contains("fluid", "minecraft:water", fluid)
    {
        return None;
    }
    potion_container::brewing_input(&FluidStack {
        id: "minecraft:water".into(),
        amount: 250,
        components: None,
    })
}

// FluidWorld's appended placement call is intentionally for registered
// fluid IDs only. The vanilla bucket block path uses an exact loaded
// transition so a concurrent block or incompatible liquid wins the cell.
fn place_vanilla_bucket(world: World<'_>, outlet: Outlet, fluid: &str) -> Option<bool> {
    let target = outlet.target();
    let content = CONTENT.get()?;
    let fluids = fluid_world::require().ok()?;
    let cell = fluids.inspect(world, target)?;
    let water = fluid == "minecraft:water";
    let same_liquid = cell.liquid_block
        && match cell.fluid.as_deref() {
            Some("minecraft:water" | "minecraft:flowing_water") => water,
            Some("minecraft:lava" | "minecraft:flowing_lava") => !water,
            _ => false,
        };
    let description = content.describe_state(cell.state)?;
    let waterlog = water && cell.has_waterlogged_property && !description.contains("type=double");
    let next = if waterlog {
        let wet = waterlogged_state(&cell, true)?;
        let selector = content.describe_state(wet)?;
        content.state(&selector.replace("lit=true", "lit=false"))?
    } else if same_liquid || content.state("minecraft:air") == Some(cell.state) {
        content.state(&format!("{fluid}[level=0]"))?
    } else {
        return Some(false);
    };
    if water && fluids.water_evaporates(world, target) {
        sound(world, target, "minecraft:block.fire.extinguish");
        return Some(true);
    }
    // Native BucketItem can accept an already matching source.
    if cell.state != next
        && !world.compare_transition(
            BlockUpdate {
                position: target,
                state: next,
                flags: content::UPDATE_ALL,
            },
            cell.state,
            None,
        )
    {
        return None;
    }
    fluids.schedule_default_tick(world, target, fluid);
    sound(
        world,
        target,
        if water {
            "minecraft:item.bucket.empty"
        } else {
            "minecraft:item.bucket.empty_lava"
        },
    );
    Some(true)
}

fn place_registered_bucket(world: World<'_>, outlet: Outlet, fluid: &str) -> Option<bool> {
    let placement = fluid_world::require_placement().ok()?;
    let place = |simulate| {
        placement.place(
            world,
            fluid,
            outlet.target(),
            1000,
            NativeFluidPlacementSource::Dispenser,
            simulate,
        )
    };
    let plan = place(true)?;
    if plan.amount != 1000 {
        return (plan.status == NativeFluidPlacementStatus::Refused && plan.amount == 0)
            .then_some(false);
    }
    let outcome = place(false)?;
    if outcome.amount > 0
        && matches!(
            outcome.status,
            NativeFluidPlacementStatus::Placed | NativeFluidPlacementStatus::Handled
        )
    {
        return Some(true);
    }
    (outcome.status == NativeFluidPlacementStatus::Refused && outcome.amount == 0).then_some(false)
}

fn visit(
    world: World<'_>,
    body: &mut Blocks,
    index: usize,
    dropper: bool,
    outlet: Outlet,
    changed: &mut bool,
) -> Option<()> {
    let Outlet {
        origin,
        normal,
        motion,
    } = outlet;
    let Some((slot_id, raw, action)) = select_stack(world, body, index, dropper, false, changed)
    else {
        sound(world, origin, "minecraft:block.dispenser.fail");
        return Some(());
    };
    let paid = stack_without_slot(&raw, 1);
    match action {
        // Non-rail actors do not yet have native projectile settlement. They
        // must not turn fireworks into loose items or debit an unpaid slot.
        Action::Firework | Action::NativeDispense | Action::SpawnEgg => return Some(()),
        Action::Ordinary => {
            let item = fastnbt::to_bytes(&paid).ok()?;
            if !deliver(world, origin, normal, motion, &item) {
                return Some(());
            }
        }
        Action::EmptyBucket => {
            pickup_bucket(world, body, index, outlet, &paid)?;
        }
        Action::Bottle => {
            if let Some(target) = full_hive(world, outlet) {
                if bottle_hive(world, body, index, outlet, (slot_id, &raw), target) {
                    *changed = true;
                    dispense_cue(world, origin, normal);
                } else {
                    sound(world, origin, "minecraft:block.dispenser.fail");
                }
                return Some(());
            }
            if bottle_water(world, body, index, outlet).is_none() {
                sound(world, origin, "minecraft:block.dispenser.fail");
                return Some(());
            }
            dispense_cue(world, origin, normal);
        }
        Action::FilledBucket(fluid) => {
            // The wrapped vanilla unload action returns the surviving bucket
            // directly to the selected slot, unlike explicit BucketPickup.
            let placed = if matches!(fluid.as_str(), "minecraft:water" | "minecraft:lava") {
                place_vanilla_bucket(world, outlet, &fluid)?
            } else {
                place_registered_bucket(world, outlet, &fluid)?
            };
            if placed {
                let selected = private_items_mut(body, index)?
                    .iter_mut()
                    .find(|item| slot(item) == Some(slot_id))?;
                *selected = with_slot(plain_stack("minecraft:bucket"), slot_id);
                *changed = true;
                dispense_cue(world, origin, normal);
                return Some(());
            }
            outlet.eject(world, &paid)?;
        }
    }
    debit(body, index, slot_id, &raw)?;
    *changed = true;
    Some(())
}

fn debit(body: &mut Blocks, index: usize, slot_id: usize, raw: &Value) -> Option<()> {
    let private = private_items_mut(body, index)?;
    let i = private
        .iter()
        .position(|item| slot(item) == Some(slot_id))?;
    let remaining = count(raw) - 1;
    if remaining == 0 {
        private.remove(i);
    } else {
        private[i] = with_count(raw, remaining);
    }
    Some(())
}

fn select_stack(
    world: World<'_>,
    body: &mut Blocks,
    index: usize,
    dropper: bool,
    archive_outputs: bool,
    changed: &mut bool,
) -> Option<(usize, Value, Action)> {
    let stacks = STACKS.get()?;
    let mut private: Vec<(usize, Value)> = private_items(body, index)
        .into_iter()
        .flatten()
        .filter_map(|item| Some((slot(item)?, item.clone())))
        .collect();
    private.sort_unstable_by_key(|(slot, _)| *slot);
    let mut candidates = Vec::with_capacity(private.len());
    for (slot_id, mut raw) in private {
        let amount = count(&raw);
        let sample = stack_without_slot(&raw, 1);
        let Some(action) = Action::for_stack(&sample, dropper, archive_outputs) else {
            continue;
        };
        if amount <= 0
            || (!archive_outputs
                && matches!(
                    action,
                    Action::Firework | Action::NativeDispense | Action::SpawnEgg
                ))
            || (matches!(action, Action::FilledBucket(_)) && amount != 1)
        {
            continue;
        }
        let info = stacks.info(&fastnbt::to_bytes(&sample).ok()?)?;
        if amount == 1 && info.max_count > 1 {
            // The last stackable item is a filter/exemplar. Top up with only
            // precisely matching components, from real accessible body cargo.
            let Some(refill) = portable_storage::extract_mounted(
                body,
                info.max_count as i32 - 1,
                false,
                Some(&|item: &Value| same_item(&sample, item, true)),
            ) else {
                continue;
            };
            *changed = true;
            raw = with_count(&raw, 1 + count(&refill));
            let items = private_items_mut(body, index)?;
            let item = items.iter_mut().find(|item| slot(item) == Some(slot_id))?;
            *item = raw.clone();
        }
        candidates.push((slot_id, raw, action));
    }
    match candidates.len() {
        0 => None,
        1 => candidates.pop(),
        n => Some(candidates.swap_remove(usize::try_from(world.random_int(n as i32)?).ok()?)),
    }
}

fn deliver(world: World<'_>, pos: Pos, normal: [f64; 3], motion: [f64; 3], stack: &[u8]) -> bool {
    let Some(containers) = CONTAINERS.get() else {
        return false;
    };
    let face = closest_face(normal);
    let receiver = offset(pos, FACES[face]);
    if world.block_state(receiver).is_none() {
        return false;
    }
    if containers.at(world, receiver, NO_FACE).is_some() {
        // A present-but-full/side-blocked container never falls back to
        // spawning the item (and only a completed insert pays the source).
        return containers
            .at(world, receiver, face as u8 ^ 1)
            .and_then(|container| container.insert_stacked(stack, false))
            .is_some_and(|remainder| remainder.is_empty());
    }

    eject(world, pos, normal, motion, stack)
}

fn eject(world: World<'_>, pos: Pos, normal: [f64; 3], motion: [f64; 3], stack: &[u8]) -> bool {
    let (at, velocity) = ejection(world, pos, normal, motion);
    if !STACKS
        .get()
        .is_some_and(|api| api.spawn(world, at, velocity, stack).is_some())
    {
        return false;
    }
    dispense_cue(world, pos, normal);
    true
}

fn ejection(
    world: World<'_>,
    pos: Pos,
    normal: [f64; 3],
    motion: [f64; 3],
) -> ([f64; 3], [f64; 3]) {
    let face = closest_face(normal);
    let center = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
    let mouth = std::array::from_fn(|i| center[i] + normal[i]);
    let mut at = mouth;
    at[1] -= if face < 2 { 0.125 } else { 0.15625 };
    let speed = 0.2 + 0.1 * world.random_double().unwrap_or(0.5);
    let velocity = std::array::from_fn(|i| {
        normal[i] * speed + motion[i] + 0.045 * world.random_gaussian().unwrap_or(0.0)
    });
    (at, velocity)
}

fn dispense_cue(world: World<'_>, pos: Pos, normal: [f64; 3]) {
    sound(world, pos, "minecraft:block.dispenser.dispense");
    dispense_particles(world, pos, normal);
}

fn dispense_particles(world: World<'_>, pos: Pos, normal: [f64; 3]) {
    if let Some(effects) = EFFECTS.get() {
        let center = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
        let mouth = std::array::from_fn(|i| center[i] + normal[i]);
        effects.particles(world, "minecraft:smoke", mouth, [0.10; 3], 0.04, 10);
    }
}

fn sound(world: World<'_>, pos: Pos, sound: &str) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
            sound,
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
}

mod carriage;
pub(crate) use carriage::Visit;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_dispenser_snowball_uses_only_the_archive_backed_native_route() {
        let snowball = plain_stack("minecraft:snowball");
        assert!(matches!(
            Action::for_stack(&snowball, false, true),
            Some(Action::NativeDispense)
        ));
        assert!(matches!(
            Action::for_stack(&snowball, false, false),
            Some(Action::Ordinary)
        ));
        for archive_outputs in [false, true] {
            assert!(matches!(
                Action::for_stack(&snowball, true, archive_outputs),
                Some(Action::Ordinary)
            ));
        }
    }
}
