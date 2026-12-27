//! Create 6.0.10 SpoutBlockEntity's timed container filling.

use rustc_hash::FxHashMap;
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, EntitySnapshot, ShapeBox, State, World},
    multi_entity_cas::Participant,
};

use super::{network::FluidHandler, pipe_connection::FluidStack, smart_tank, tank::TankInventory};
use crate::{
    belt_inventory::TransportedItemStack,
    processing_recipes::{FillingResult, ProcessingResult, RecipeBook, item_id},
};

pub const ID: &str = "create:spout";
pub(super) const TANK_CAPACITY: u32 = 1_000;
const FILLING_TIME: i32 = 20;
const FILL_TICK: i32 = 5;
const IDLE: i32 = -1;
const PROCESSING_TICKS: &str = "ProcessingTicks";
const FOOD_MARKERS: [(&str, &str); 3] = [
    ("create:chocolate_glazed_berries", "ChocolateBerries"),
    ("create:honeyed_apple", "HoneyApple"),
    ("create:sweet_roll", "SweetRoll"),
];

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Spout",
            entity: ID,
            item_model: "create:item/spout",
            states: &[State {
                properties: "",
                physical: "minecraft:copper_block",
                model: "create:block/spout/block",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[
                    ShapeBox {
                        min: [1, 2, 1],
                        max: [15, 14, 15],
                    },
                    ShapeBox {
                        min: [2, 0, 2],
                        max: [14, 16, 14],
                    },
                ],
            }],
        },
        None,
    )
}

pub fn load_tank(world: World<'_>, pos: Pos) -> Option<TankInventory> {
    smart_tank::load(&smart_tank::read(world, pos)?, TANK_CAPACITY)
}

struct ProcessImage {
    snapshot: Option<EntitySnapshot>,
    data: HashMap<String, Value>,
}

impl ProcessImage {
    fn read(world: World<'_>, pos: Pos) -> Option<Self> {
        if let Some(snapshot) = world.entity_snapshot(pos)
            && let Ok(data) = fastnbt::from_bytes(&snapshot.nbt)
        {
            return Some(Self {
                snapshot: Some(snapshot),
                data,
            });
        }
        // Keep the old read path for the existing stochastic assembly result.
        // An ordinary deterministic conversion requires the exact snapshot.
        Some(Self {
            snapshot: None,
            data: smart_tank::read(world, pos)?,
        })
    }
}

fn filling<'a>(
    recipes: Option<&'a RecipeBook>,
    item: &Value,
    id: &str,
    fluid: &FluidStack,
) -> Option<(u32, FillingResult<'a>)> {
    super::item_fluid::fill(item, fluid)
        .map(|(amount, output)| (amount, FillingResult::Item(output)))
        .or_else(|| recipes.and_then(|recipes| recipes.fill(item, fluid)))
        .or_else(|| {
            filled_container(id, fluid).map(|(amount, output)| (amount, FillingResult::Item(output)))
        })
}

fn saved_ticks_match(data: &HashMap<String, Value>, ticks: i32) -> bool {
    match data.get(PROCESSING_TICKS) {
        None => ticks == IDLE,
        Some(Value::Int(saved)) => *saved == ticks,
        _ => false,
    }
}

fn start_timer(
    world: World<'_>,
    pos: Pos,
    snapshot: Option<&EntitySnapshot>,
    data: &mut HashMap<String, Value>,
) -> bool {
    data.insert(PROCESSING_TICKS.to_owned(), Value::Int(FILLING_TIME));
    if let Some(snapshot) = snapshot {
        fastnbt::to_bytes(data).is_ok_and(|bytes| world.compare_entity(pos, snapshot, &bytes))
    } else {
        smart_tank::write(world, pos, data)
    }
}

fn settle_item_conversion(
    position: Pos,
    snapshot: &EntitySnapshot,
    data: &HashMap<String, Value>,
    result: &ProcessingResult,
    settle: impl FnOnce(Participant<'_>, &ProcessingResult) -> bool,
) -> bool {
    let Ok(replacement) = fastnbt::to_bytes(data) else {
        return false;
    };
    settle(
        Participant {
            position,
            expected: snapshot,
            replacement: &replacement,
        },
        result,
    )
}

pub struct Spout {
    ticks: i32,
    filled_this_tick: bool,
    visual: super::spout_visual::Visual,
}

impl Spout {
    fn load(world: World<'_>, pos: Pos) -> Self {
        let ticks = smart_tank::read(world, pos)
            .and_then(|data| match data.get(PROCESSING_TICKS) {
                Some(Value::Int(ticks)) => Some((*ticks).clamp(IDLE, FILLING_TIME)),
                _ => None,
            })
            .unwrap_or(IDLE);
        Self {
            ticks,
            filled_this_tick: false,
            visual: super::spout_visual::Visual::default(),
        }
    }

    pub fn process(
        &mut self,
        world: World<'_>,
        pos: Pos,
        item: &TransportedItemStack,
        settle: impl FnOnce(Participant<'_>, &ProcessingResult) -> bool,
    ) -> ProcessingResult {
        use ProcessingResult::{Convert, Hold, Pass};
        if item.locked && (self.filled_this_tick || !matches!(self.ticks, IDLE | FILL_TICK)) {
            return Hold;
        }
        let Some(id) = item_id(&item.item) else {
            return Pass;
        };
        let recipes = crate::processing_recipes::current();
        if !matches!(id, "minecraft:bucket" | "minecraft:glass_bottle")
            && !super::item_fluid::supported(&item.item)
            && !recipes
                .as_ref()
                .is_some_and(|recipes| recipes.can_fill(&item.item))
        {
            return Pass;
        }
        let Some(ProcessImage { snapshot, mut data }) = ProcessImage::read(world, pos) else {
            return Pass;
        };
        let Some(mut tank) = smart_tank::load(&data, TANK_CAPACITY) else {
            return Pass;
        };
        let Some(fluid) = tank.fluid() else {
            return Hold;
        };
        let Some((amount, output)) = filling(recipes.as_deref(), &item.item, id, fluid) else {
            return Pass;
        };
        if !item.locked || fluid.amount < amount {
            return Hold;
        }
        let deterministic = if matches!(&output, FillingResult::Item(_)) {
            let Some(snapshot) = snapshot.as_ref().filter(|snapshot| {
                super::runtime::is_spout(snapshot.state) && saved_ticks_match(&data, self.ticks)
            }) else {
                return Hold;
            };
            Some(snapshot)
        } else {
            None
        };
        if self.ticks == IDLE {
            if start_timer(world, pos, deterministic, &mut data) {
                self.ticks = FILLING_TIME;
            }
            return Hold;
        }
        let mut request = fluid.clone();
        request.amount = amount;
        if tank.drain(&request, false).is_none() || !smart_tank::store(&mut data, &tank) {
            return Hold;
        }
        let output = output.finish();
        let placer = crate::advancements::owner(&data);
        if let Some(id) = placer.and_then(|_| output.as_ref().and_then(item_id))
            && let Some((_, marker)) = FOOD_MARKERS.iter().find(|(food, _)| *food == id)
        {
            data.insert((*marker).to_owned(), Value::Byte(1));
        }
        let result = Convert {
            consumed: 1,
            outputs: output.into_iter().collect(),
            lock_belt_outputs: false,
            hold_remainder: false,
        };
        // The ordinary output and its fluid charge are one native checkpoint
        // with the exact saved Depot or Belt. Only a successful callback may
        // publish the live conversion, advancement or one-fill-per-tick flag.
        let committed = if let Some(snapshot) = deterministic {
            settle_item_conversion(pos, snapshot, &data, &result, settle)
        } else {
            // Existing random assembly outcome and its old save path are held.
            smart_tank::write(world, pos, &data)
        };
        if !committed {
            return Hold;
        }
        if let Some(placer) = placer {
            crate::advancements::award(world, placer, "create:spout");
            if FOOD_MARKERS
                .iter()
                .all(|(_, marker)| data.contains_key(*marker))
            {
                crate::advancements::award(world, placer, "create:foods");
            }
        }
        self.filled_this_tick = true;
        result
    }
}

pub fn event(world: World<'_>, spouts: &mut FxHashMap<Pos, Spout>, event: &ContentEvent) {
    let pos = event.position;
    if event.reason == content::UNLOADED || !super::runtime::is_spout(event.state) {
        if let Some(mut spout) = spouts.remove(&pos) {
            spout.visual.clear(world);
        }
    } else if event.reason != content::NEIGHBOR_CHANGED {
        spouts.entry(pos).or_insert_with(|| Spout::load(world, pos));
    }
}

pub fn tick(world: World<'_>, spouts: &mut FxHashMap<Pos, Spout>, time: u64) {
    let show_tanks = crate::DISPLAYS.get().is_some();
    for (&pos, spout) in spouts {
        spout.filled_this_tick = false;
        let active = spout.ticks >= 0;
        if active || spout.visual.needs_tank(pos, time) {
            let mut data = smart_tank::read(world, pos);
            if show_tanks {
                let fluid = data
                    .as_ref()
                    .and_then(|data| smart_tank::load(data, TANK_CAPACITY))
                    .and_then(|tank| tank.fluid().cloned());
                spout.visual.set_fluid(fluid);
            }
            if active && let Some(data) = &mut data {
                let next = spout.ticks - 1;
                data.insert(PROCESSING_TICKS.to_owned(), Value::Int(next));
                if smart_tank::write(world, pos, data) {
                    spout.ticks = next;
                }
            }
        }
        spout.visual.render(world, pos, spout.ticks);
    }
}

pub(super) fn filled_container(id: &str, fluid: &FluidStack) -> Option<(u32, Value)> {
    if let Some(result) = super::potion_container::fill(id, fluid) {
        return Some(result);
    }
    let registered;
    let (amount, output_id) = match (id, fluid.id.as_str()) {
        ("minecraft:bucket", "minecraft:water") => (1_000, "minecraft:water_bucket"),
        ("minecraft:bucket", "minecraft:lava") => (1_000, "minecraft:lava_bucket"),
        ("minecraft:bucket", "minecraft:milk") => (1_000, "minecraft:milk_bucket"),
        ("minecraft:glass_bottle", "minecraft:water") => (250, "minecraft:potion"),
        ("minecraft:bucket", source) if fluid.components.is_none() => {
            registered = moddedmc_api::fluid_world::require_registration()
                .ok()?
                .by_fluid(source)?;
            (1_000, registered.bucket.as_str())
        }
        _ => return None,
    };
    let mut stack = HashMap::from([
        ("id".to_owned(), Value::String(output_id.to_owned())),
        ("count".to_owned(), Value::Int(1)),
    ]);
    if output_id == "minecraft:potion" {
        stack.insert(
            "components".to_owned(),
            Value::Compound(HashMap::from([(
                "minecraft:potion_contents".to_owned(),
                Value::Compound(HashMap::from([(
                    "potion".to_owned(),
                    Value::String("minecraft:water".to_owned()),
                )])),
            )])),
        );
    }
    Some((amount, Value::Compound(stack)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_conversion_offers_exact_tank_and_item_together() {
        let pos = Pos { x: 4, y: 70, z: 6 };
        let before = fastnbt::nbt!({
            "id": ID, "x": 4i32, "y": 70i32, "z": 6i32,
            "ProcessingTicks": 5i32, "Unrelated": 99i32,
            "Tanks": [{"TankContent": {"Fluid": {"id":"minecraft:water", "amount":500i32}}}]
        });
        let snapshot = EntitySnapshot {
            state: 77,
            incarnation: 11,
            nbt: fastnbt::to_bytes(&before).unwrap(),
        };
        let mut data: HashMap<String, Value> = fastnbt::from_bytes(&snapshot.nbt).unwrap();
        assert!(saved_ticks_match(&data, FILL_TICK));
        assert!(!saved_ticks_match(&data, IDLE));
        let mut tank = smart_tank::load(&data, TANK_CAPACITY).unwrap();
        let mut fluid = tank.fluid().unwrap().clone();
        fluid.amount = 250;
        assert!(tank.drain(&fluid, false).is_some());
        assert!(smart_tank::store(&mut data, &tank));
        let product = fastnbt::nbt!({"id":"minecraft:potion","count":1i32,
            "components":{"minecraft:potion_contents":{"potion":"minecraft:water"}}});
        let result = ProcessingResult::Convert {
            consumed: 1,
            outputs: vec![product.clone()],
            lock_belt_outputs: false,
            hold_remainder: false,
        };

        for accepted in [false, true] {
            let mut called = 0;
            let committed = settle_item_conversion(pos, &snapshot, &data, &result, |cell, reply| {
                called += 1;
                assert_eq!(cell.position, pos);
                assert_eq!(cell.expected.state, 77);
                assert_eq!(cell.expected.incarnation, 11);
                assert_eq!(
                    fastnbt::from_bytes::<Value>(&cell.expected.nbt).unwrap(),
                    before
                );
                let after: HashMap<String, Value> =
                    fastnbt::from_bytes(cell.replacement).unwrap();
                assert_eq!(after.get("Unrelated"), Some(&Value::Int(99)));
                assert_eq!(after.get(PROCESSING_TICKS), Some(&Value::Int(FILL_TICK)));
                assert_eq!(
                    smart_tank::load(&after, TANK_CAPACITY)
                        .unwrap()
                        .fluid()
                        .unwrap()
                        .amount,
                    250
                );
                assert!(matches!(reply, ProcessingResult::Convert { consumed: 1, outputs, .. }
                    if outputs.as_slice() == std::slice::from_ref(&product)));
                accepted
            });
            assert_eq!(called, 1);
            assert_eq!(committed, accepted);
            // In particular a rejected callback does not mutate either input.
            assert_eq!(fastnbt::from_bytes::<Value>(&snapshot.nbt).unwrap(), before);
            assert_eq!(smart_tank::load(&data, TANK_CAPACITY).unwrap().fluid().unwrap().amount, 250);
        }
    }
}
