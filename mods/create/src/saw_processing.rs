//! The upward Mechanical Saw's processing inventory.

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    entities::{ENTITY_ALIVE, ENTITY_ITEM, Entity},
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{
    STACKS,
    belt_inventory::{self, TransportedItemStack, count, with_count},
    belt_tunnel::shift,
    filtering::{self, Filter},
    kinetics::{FACES, Kind, Kinetics},
    processing_recipes::{self, RecipeBook},
    saw::SawBlock,
};

const UP: u8 = 1;
const OUTPUT_TICKS: f32 = 20.0;
const NO_RECIPE_TICKS: f32 = 10.0;
const INVENTORY_SLOTS: usize = 32;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct SawData {
    items: Vec<Value>,
    remaining: Option<f32>,
    duration: f32,
    applied: bool,
    recipe_index: usize,
    filter: Filter,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Processing {
    pub(crate) data: SawData,
    displays: Vec<Option<TransportedItemStack>>,
    filter_display: Option<TransportedItemStack>,
}

impl Processing {
    pub(crate) fn load(data: SawData) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    pub(crate) fn clear_displays(&mut self, world: World<'_>) {
        for item in self
            .displays
            .drain(..)
            .flatten()
            .chain(self.filter_display.take())
        {
            belt_inventory::remove_display(world, &item);
        }
    }

    pub(crate) fn drop_contents(&self, world: World<'_>, pos: Pos) {
        self.data.filter.drop_item(world, pos);
        let Some(&stacks) = STACKS.get() else {
            return;
        };
        let center = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5);
        for item in &self.data.items {
            if let Ok(bytes) = fastnbt::to_bytes(item) {
                stacks.spawn(world, center, [0.0; 3], &bytes);
            }
        }
    }

    fn reset_cycle(&mut self) {
        self.data.remaining = None;
        self.data.duration = 0.0;
        self.data.applied = false;
    }

    fn step(&mut self, speed: f32, recipes: &RecipeBook) {
        if speed == 0.0 || (self.data.items.is_empty() && !self.data.applied) {
            return;
        }
        if let Some(time) = self.data.remaining {
            let remaining = (time - (speed.abs() / 24.0).clamp(1.0, 128.0)).max(0.0);
            self.data.remaining = Some(remaining);
            if !self.data.applied && remaining < 5.0 {
                if recipes
                    .assembly_cut(&self.data.items[0], &self.data.filter)
                    .is_some()
                {
                    if let Some(items) = recipes.cut_assembly(
                        &self.data.items[0],
                        &self.data.filter,
                        INVENTORY_SLOTS - 1,
                    ) {
                        self.data.items = items;
                    }
                } else {
                    let recipes = recipes.saw_recipes(&self.data.items[0], &self.data.filter);
                    if !recipes.is_empty() {
                        if self.data.recipe_index >= recipes.len() {
                            self.data.recipe_index = 0;
                        }
                        if let Some(items) = recipes[self.data.recipe_index]
                            .roll_bounded(count(&self.data.items[0]), INVENTORY_SLOTS - 1)
                        {
                            self.data.items = items;
                        }
                    }
                }
                self.data.applied = true;
                self.data.duration = OUTPUT_TICKS;
                self.data.remaining = Some(OUTPUT_TICKS);
            }
        } else if !self.data.items.is_empty() {
            let duration = if let Some((duration, _)) =
                recipes.assembly_cut(&self.data.items[0], &self.data.filter)
            {
                (duration.max(1) * (count(&self.data.items[0]) / 5).max(1)) as f32
            } else {
                let recipes = recipes.saw_recipes(&self.data.items[0], &self.data.filter);
                if recipes.is_empty() {
                    NO_RECIPE_TICKS
                } else {
                    self.data.recipe_index = (self.data.recipe_index + 1) % recipes.len();
                    let recipe = recipes[self.data.recipe_index];
                    (recipe.duration.max(1) * (count(&self.data.items[0]) / 5).max(1)) as f32
                }
            };
            self.data.duration = duration;
            self.data.remaining = Some(duration);
        }
    }

    fn output(&mut self, world: World<'_>, kinetics: &mut Kinetics, pos: Pos, direction: u8) {
        if self.data.items.is_empty() {
            self.reset_cycle();
            return;
        }
        let Some(states) = crate::states() else {
            return;
        };
        let top = shift(pos, UP);
        let top_state = crate::belt_tunnel::read(world, top);
        if top_state == moddedmc_api::content::UNLOADED_STATE {
            return;
        }
        if states
            .funnels
            .get(&top_state)
            .is_some_and(|funnel| funnel.pulls_towards(direction ^ 1))
        {
            // A real matching overhead outlet has first refusal. Do not send
            // jobs past it while its runtime is resuming or it is blocked.
            let Some(item) = self.data.items.first_mut() else {
                return;
            };
            let amount = count(item);
            let stack = TransportedItemStack::new(item.clone());
            let inserted =
                crate::funnel::addon_output(world, kinetics, top, direction ^ 1, &stack, false)
                    .unwrap_or_default()
                    .clamp(0, amount);
            if inserted == amount {
                self.data.items.remove(0);
            } else if inserted > 0 {
                *item = with_count(item, amount - inserted);
            }
        } else {
            let target = shift(pos, direction);
            let physical = crate::belt_tunnel::read(world, target);
            if physical == moddedmc_api::content::UNLOADED_STATE {
                return;
            }
            let physical_kind = states.kind(physical);
            let actual = kinetics.kind(target);
            let physical_depot = states
                .by_id
                .get(&physical)
                .is_some_and(|entry| entry.block == crate::depot::ID);
            let physical_transport = matches!(physical_kind, Some(Kind::Belt(_)))
                || matches!(physical_kind, Some(Kind::Saw(saw)) if saw.facing == UP);
            if physical_depot || physical_transport {
                // Registered physical receivers never become a ground payout
                // fallback just because their native entity is absent.
                if (physical_depot && !kinetics.depots.contains_key(&target))
                    || (physical_transport && actual != physical_kind)
                {
                    return;
                }
                self.data.items.retain_mut(|item| {
                    let amount = count(item);
                    let stack = TransportedItemStack::new(item.clone());
                    let inserted = crate::funnel::insert(
                        world,
                        kinetics,
                        target,
                        direction ^ 1,
                        &stack,
                        false,
                    )
                    .clamp(0, amount);
                    if inserted > 0 && inserted < amount {
                        *item = with_count(item, amount - inserted);
                    }
                    inserted < amount
                });
            } else if let Some(&stacks) = STACKS.get() {
                let [dx, _, dz] = FACES[usize::from(direction)].map(f64::from);
                let center = [
                    f64::from(pos.x) + 0.5 + 0.5 * dx,
                    f64::from(pos.y) + 1.0,
                    f64::from(pos.z) + 0.5 + 0.5 * dz,
                ];
                // Keep an exact processed stack until the host accepts it;
                // no second recipe roll when a publication is refused.
                self.data.items.retain(|item| {
                    !fastnbt::to_bytes(item).is_ok_and(|bytes| {
                        stacks
                            .spawn(world, center, [dx * 0.0625, 0.125, dz * 0.0625], &bytes)
                            .is_some()
                    })
                });
            }
        }
        if self.data.items.is_empty() {
            self.reset_cycle();
        }
    }

    fn draw(&mut self, world: World<'_>, pos: Pos, block: SawBlock, direction: u8, speed: f32) {
        let [x, z] = block.filter_center();
        let center = [
            f64::from(pos.x) + x,
            f64::from(pos.y) + 0.79,
            f64::from(pos.z) + z,
        ];
        let mut shown = belt_inventory::item_display(center, 0, false);
        shown.scale = 0.19;
        filtering::render(
            world,
            self.data.filter.stack.as_ref(),
            &mut self.filter_display,
            shown,
        );

        while self.displays.len() > self.data.items.len() {
            if let Some(Some(shown)) = self.displays.pop() {
                belt_inventory::remove_display(world, &shown);
            }
        }
        self.displays.resize_with(self.data.items.len(), || None);
        let fraction = if speed != 0.0 && self.data.duration > 0.0 {
            let fraction =
                (self.data.remaining.unwrap_or_default() / self.data.duration).clamp(0.125, 1.0);
            if self.data.applied {
                fraction * 0.5
            } else {
                (1.0 + fraction) * 0.5
            }
        } else {
            0.5
        };
        let [dx, _, dz] = FACES[usize::from(direction)].map(f64::from);
        let offset = f64::from(0.5 - fraction);
        let count = self.data.items.len();
        for (i, (item, visible)) in self.data.items.iter().zip(&mut self.displays).enumerate() {
            let lane = if count > 1 {
                (i as f64 / (count - 1) as f64 - 0.5) * 0.5
            } else {
                0.0
            };
            let point = [
                f64::from(pos.x) + 0.5 + offset * dx + lane * dz,
                f64::from(pos.y) + 13.0 / 16.0,
                f64::from(pos.z) + 0.5 + offset * dz + lane * dx,
            ];
            filtering::render(
                world,
                Some(item),
                visible,
                belt_inventory::item_display(point, 0, false),
            );
        }
    }
}

pub(crate) fn tick(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    block: SawBlock,
    speed: f32,
) {
    if block.facing != UP {
        return;
    }
    let Some(mut processing) = kinetics
        .get_mut(pos)
        .and_then(|be| be.saw_processing.take())
    else {
        return;
    };
    let direction = block.output_direction(speed);
    let active = speed != 0.0
        && (!processing.data.items.is_empty()
            || (processing.data.applied && processing.data.remaining.is_some()));
    if active {
        if let Some(recipes) = processing_recipes::current() {
            processing.step(speed, &recipes);
        }
        if processing.data.applied && processing.data.remaining == Some(0.0) {
            processing.output(world, kinetics, pos, direction);
        }
    }
    processing.draw(world, pos, block, direction, speed);
    if let Some(be) = kinetics.get_mut(pos) {
        be.dirty |= active;
        be.saw_processing = Some(processing);
    }
}

pub(crate) fn insert(
    kinetics: &mut Kinetics,
    pos: Pos,
    face: u8,
    item: &Value,
    simulate: bool,
) -> Option<i32> {
    let be = kinetics.get_mut(pos)?;
    let Kind::Saw(block) = be.kind else {
        return None;
    };
    if block.facing != UP
        || face == 0
        || count(item) <= 0
        || be
            .saw_processing
            .as_ref()
            .is_some_and(|processing| !processing.data.items.is_empty())
    {
        return Some(0);
    }
    let taken = admission_count(item);
    if taken == 0 {
        return Some(0);
    }
    if !simulate {
        let saw = be.saw_processing.get_or_insert_with(Default::default);
        saw.reset_cycle();
        saw.data.items.push(with_count(item, taken));
        be.dirty = true;
    }
    Some(taken)
}

fn admission_count(item: &Value) -> i32 {
    if processing_recipes::bulk_cutting() {
        count(item)
            .min(crate::millstone::max_count(item))
            .clamp(0, 99)
    } else {
        count(item).clamp(0, 1)
    }
}

fn packed_data(data: &SawData) -> Option<Value> {
    // Match the ordinary kinetic save writer. FastNBT's direct Value
    // serializer does not support the idle timer's None.
    fastnbt::from_bytes(&fastnbt::to_bytes(data).ok()?).ok()
}

pub(crate) fn prepare_basin_arrival(
    live: Option<&Processing>,
    before: &EntitySnapshot,
    item: &Value,
) -> Option<(i32, Vec<u8>, Processing)> {
    let mut fields =
        fastnbt::from_bytes::<std::collections::HashMap<String, Value>>(&before.nbt).ok()?;
    let saved = fields.get("SawProcessing").map_or_else(
        || Some(SawData::default()),
        |value| fastnbt::from_value::<SawData>(value).ok(),
    )?;
    let taken = admission_count(item);
    if taken == 0 || !saved.items.is_empty() {
        return None;
    }
    let mut next = if let Some(live) = live {
        // A player or another transport can have modified the slot or filter
        // before the next kinetic save. Never overwrite that live change.
        if !live.data.items.is_empty() || packed_data(&live.data)? != packed_data(&saved)? {
            return None;
        }
        live.clone()
    } else {
        Processing::load(saved)
    };
    next.reset_cycle();
    next.data.items.push(with_count(item, taken));
    fields.insert("SawProcessing".into(), packed_data(&next.data)?);
    Some((taken, fastnbt::to_bytes(&fields).ok()?, next))
}

pub(crate) fn entity_inside(world: World<'_>, pos: Pos, block: SawBlock, entity: Entity<'_>) {
    let Some(view) = entity.view() else { return };
    if view.kind & ENTITY_ITEM == 0 {
        crate::drill::entity_inside(world, pos, entity, crate::release_damage_keys::SAW);
        return;
    }
    if block.facing != UP
        || entity.flags() & ENTITY_ALIVE == 0
        || !view.on_ground
        || view.motion[1] > 0.0
        || (view.position[1] - f64::from(pos.y) - 0.75).abs() > 1e-5
        || view.position[0].floor() != f64::from(pos.x)
        || view.position[2].floor() != f64::from(pos.z)
    {
        return;
    }
    let Some(&stacks) = STACKS.get() else { return };
    let Some(item) = stacks
        .entity_stack(entity)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
    else {
        return;
    };
    crate::with_world(world, |kinetics| {
        if !kinetics.get(pos).is_some_and(|be| be.get_speed() != 0.0) {
            return;
        }
        let Some(taken) = insert(kinetics, pos, UP, &item, true).filter(|taken| *taken > 0) else {
            return;
        };
        let remainder = if count(&item) <= taken {
            Vec::new()
        } else if let Ok(bytes) = fastnbt::to_bytes(&with_count(&item, count(&item) - taken)) {
            bytes
        } else {
            return;
        };
        if stacks.set_entity_stack(entity, &remainder) {
            insert(kinetics, pos, UP, &item, false);
        }
    });
}

fn manual_image(
    bytes: &[u8],
    live: Option<&Processing>,
) -> Option<Option<(Value, Vec<u8>)>> {
    use crate::manual_machine_pickup::stack_shape;
    let mut saved: std::collections::HashMap<String, Value> =
        fastnbt::from_bytes(bytes).ok()?;
    let raw = saved.get("SawProcessing")?;
    let decoded = fastnbt::from_value::<SawData>(raw).ok()?;
    if decoded.items.len() > INVENTORY_SLOTS || !decoded.items.iter().all(stack_shape) {
        return None;
    }
    if let Some(live) = live
        && packed_data(&live.data)? != packed_data(&decoded)?
    {
        return None;
    }
    let Some(item) = decoded.items.first().cloned() else {
        return Some(None);
    };
    let Value::Compound(data) = saved.get_mut("SawProcessing")? else {
        return None;
    };
    let Value::List(items) = data.get_mut("Items")? else {
        return None;
    };
    if items.first() != Some(&item) {
        return None;
    }
    items.remove(0);
    if items.is_empty() {
        // Preserve Filter and RecipeIndex. Use the existing serialized
        // reset-cycle defaults without re-encoding unrelated raw fields.
        let Value::Compound(mut defaults) = packed_data(&SawData::default())? else {
            return None;
        };
        for key in ["Remaining", "Duration", "Applied"] {
            if let Some(value) = defaults.remove(key) {
                data.insert(key.to_owned(), value);
            } else {
                data.remove(key);
            }
        }
    }
    Some(Some((item, fastnbt::to_bytes(&saved).ok()?)))
}

pub(crate) fn pickup_without_item(
    kinetics: &mut Kinetics,
    context: &UseBlock<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    block: SawBlock,
) -> BlockUseResult {
    use crate::manual_machine_pickup::{give, next_snapshot};
    let (world, pos) = (context.world, context.position);
    let Some(mut expected) = world.entity_snapshot(pos) else {
        return BlockUseResult::Consume;
    };
    if expected.state != context.state
        || crate::states().and_then(|states| states.kind(expected.state)) != Some(Kind::Saw(block))
    {
        return BlockUseResult::Consume;
    }
    let mut live = match kinetics.get_mut(pos) {
        None => None,
        Some(be) if be.kind == Kind::Saw(block) && !be.dirty => {
            let Some(saw) = be.saw_processing.as_deref_mut() else {
                return BlockUseResult::Consume;
            };
            Some(saw)
        }
        _ => return BlockUseResult::Consume,
    };
    let mut given = false;
    for _ in 0..INVENTORY_SLOTS {
        let Some(next) = manual_image(&expected.nbt, live.as_deref()) else {
            return if given { BlockUseResult::Success } else { BlockUseResult::Consume };
        };
        let Some((item, replacement)) = next else {
            break;
        };
        if !give(world, pos, player, &expected, &replacement, &item) {
            return if given { BlockUseResult::Success } else { BlockUseResult::Consume };
        }
        given = true;
        if let Some(live) = live.as_deref_mut() {
            live.data.items.remove(0);
            if !live.displays.is_empty()
                && let Some(display) = live.displays.remove(0)
            {
                belt_inventory::remove_display(world, &display);
            }
            if live.data.items.is_empty() {
                live.reset_cycle();
            }
        }
        let Some(current) = next_snapshot(world, pos, &expected, &replacement) else {
            break;
        };
        expected = current;
    }
    BlockUseResult::Success
}

pub(crate) fn use_block(
    kinetics: &mut Kinetics,
    context: &mut UseBlock<'_>,
    block: SawBlock,
) -> BlockUseResult {
    if block.facing != UP
        || context.face != UP
        || !context.main_hand
        || !context.player.is_some_and(|player| player.may_build())
    {
        return BlockUseResult::TryEmptyHand;
    }
    let Some(be) = kinetics.get_mut(context.position) else {
        return BlockUseResult::TryEmptyHand;
    };
    let processing = be.saw_processing.get_or_insert_with(Default::default);
    let sample = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    let [x, z] = block.filter_center().map(|coord| coord as f32);
    if (context.hit[0] - x).abs() < 0.125
        && (context.hit[2] - z).abs() < 0.125
        && (sample.is_some() || context.sneaking)
        && processing
            .data
            .filter
            .configure(context, sample.as_ref(), 0.0, false)
    {
        be.dirty = true;
        return BlockUseResult::Success;
    }
    if sample.is_some() || processing.data.items.is_empty() {
        return BlockUseResult::TryEmptyHand;
    }
    processing
        .data
        .items
        .retain(|item| !fastnbt::to_bytes(item).is_ok_and(|bytes| context.give(&bytes)));
    if processing.data.items.is_empty() {
        processing.reset_cycle();
    }
    be.dirty = true;
    BlockUseResult::Success
}

#[cfg(test)]
mod manual_pickup_tests {
    use super::*;

    #[test]
    fn manual_saw_resets_only_the_final_cycle_and_retains_filter() {
        let data = SawData {
            items: vec![
                fastnbt::nbt!({"id": "minecraft:paper", "count": 1_i32}),
                fastnbt::nbt!({"id": "minecraft:brick", "count": 2_i32}),
            ],
            remaining: Some(9.0),
            duration: 20.0,
            applied: true,
            recipe_index: 3,
            ..SawData::default()
        };
        let Value::Compound(mut saved) = packed_data(&data).unwrap() else {
            panic!("saved saw data is a compound");
        };
        saved.insert("Unrelated".into(), Value::Int(7));
        let raw = std::collections::HashMap::from([
            ("SawProcessing".to_owned(), Value::Compound(saved)),
            ("Speed".to_owned(), Value::Float(0.0)),
        ]);
        let bytes = fastnbt::to_bytes(&raw).unwrap();
        let live = Processing::load(data);
        let (_, first) = manual_image(&bytes, Some(&live)).unwrap().unwrap();
        let first_saved: std::collections::HashMap<String, Value> =
            fastnbt::from_bytes(&first).unwrap();
        let first_data: SawData = fastnbt::from_value(&first_saved["SawProcessing"]).unwrap();
        assert_eq!(first_data.remaining, Some(9.0));
        assert!(first_data.applied);
        assert!(manual_image(&first, Some(&live)).is_none());
        let (_, second) = manual_image(&first, None).unwrap().unwrap();
        let after: std::collections::HashMap<String, Value> = fastnbt::from_bytes(&second).unwrap();
        let Value::Compound(fields) = &after["SawProcessing"] else {
            panic!("saved saw data is a compound");
        };
        let final_data: SawData = fastnbt::from_value(&after["SawProcessing"]).unwrap();
        assert!(final_data.items.is_empty());
        assert_eq!(final_data.remaining, None);
        assert_eq!(final_data.duration, 0.0);
        assert!(!final_data.applied);
        assert_eq!(final_data.recipe_index, 3);
        assert_eq!(fields.get("Unrelated"), Some(&Value::Int(7)));
        assert_eq!(after.get("Speed"), Some(&Value::Float(0.0)));
        let Value::Compound(original) = &raw["SawProcessing"] else {
            panic!("saved saw data is a compound");
        };
        assert_eq!(fields.get("Filter"), original.get("Filter"));
    }
}
