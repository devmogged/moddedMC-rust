//! Tesla Bulb placement and ticking from Alex's Caves 2.0.2.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, UNLOADED_STATE, UPDATE_ALL},
    block_light::BlockLight,
    block_physics::BlockPhysics,
    block_ticks::{self, ScheduledBlock},
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, NeighborShape, Placement, ShapeBox,
        State, World, WorldExtension,
    },
    effects,
    entities::{self, EntitiesExtension},
    interaction::{self, BlockAttackStart, InteractionExtension},
    mobs::{self, MobsExtension, ProjectileImpact},
};
use serde::Deserialize;

pub(crate) const ID: &str = "alexscaves:tesla_bulb";
const SHAPE: [ShapeBox; 1] = [ShapeBox {
    min: [3, 1, 3],
    max: [11, 15, 11],
}];
const CHARGE_TICKS: u8 = 20;
const STRIKE_INTERVAL: i8 = 15;
const STRIKE_DELAY: i8 = -5;
const STRIKE_RADIUS: i32 = 5;
const EXPLOSION_POWER: f32 = 7.0;

static STATES: OnceLock<[[Option<u32>; 2]; 2]> = OnceLock::new();
static BULBS: Mutex<Option<HashMap<BulbLocation, Bulb>>> = Mutex::new(None);
type BulbLocation = (&'static str, Pos);

#[derive(Deserialize)]
struct SavedBulb {
    #[serde(rename = "Exploding", default)]
    exploding: bool,
}

#[derive(Default)]
struct Bulb {
    charge: u8,
    strike_time: i8,
    strike_offset: [i32; 3],
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::RandomDistributions)?;
    content.require_extension(WorldExtension::CompareTransition)?;
    block_ticks::require()?;
    effects::require()?.require_block_explosion()?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    mobs::require()?.require_extension(MobsExtension::ProjectileImpacts)?;
    interaction::require()?.require_extension(InteractionExtension::BlockAttackStart)
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let descriptors =
        [(false, false), (false, true), (true, false), (true, true)].map(|(down, wet)| {
            (
                down,
                properties(down, wet),
                format!("minecraft:iron_chain[axis=y,waterlogged={wet}]"),
            )
        });
    let states = descriptors
        .each_ref()
        .map(|(down, properties, physical)| State {
            properties,
            physical,
            model: "alexscaves:block/galena_spire_3",
            rotating_model: "",
            x: if *down { 180 } else { 0 },
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &SHAPE,
        });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Tesla Bulb",
            entity: ID,
            item_model: "alexscaves:item/tesla_bulb",
            states: &states,
        },
        Some(crate::place),
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:white_wool",
            hardness: None,
            map_color: None,
        },
    )?;
    physics.set(registry, ID, 3.0, 10.0, false, "minecraft:glass")?;
    for (_, properties, _) in &descriptors {
        light.set_emission(registry, &format!("{ID}[{properties}]"), 15)?;
    }
    block_ticks::require()
        .map_err(missing)?
        .register::<Bulb>(registry, ID)?;
    interaction::require()
        .map_err(missing)?
        .on_block_attack_start(registry, attacked)?;
    mobs::require()
        .map_err(missing)?
        .on_projectile_impact(registry, impact)
}

fn properties(down: bool, wet: bool) -> String {
    format!("down={down},waterlogged={wet}")
}

fn states() -> Option<&'static [[Option<u32>; 2]; 2]> {
    let content = crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        [false, true].map(|down| {
            [false, true].map(|wet| content.state(&format!("{ID}[{}]", properties(down, wet))))
        })
    }))
}

fn decode(state: u32) -> Option<(bool, bool)> {
    let index = states()?
        .iter()
        .flatten()
        .position(|&id| id == Some(state))?;
    Some((index >= 2, index % 2 == 1))
}

pub(crate) fn state(down: bool, wet: bool) -> Option<u32> {
    states()?[usize::from(down)][usize::from(wet)]
}

pub(crate) fn handles_state(state: u32) -> bool {
    decode(state).is_some()
}

pub(crate) fn place(placement: Placement<'_>) -> Option<u32> {
    state(
        placement.face == 1,
        placement.world.fluid_id(placement.position)?.as_str() == crate::WATER,
    )
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let (down, _) = decode(state)?;
    let support = Pos {
        y: pos.y + if down { 1 } else { -1 },
        ..pos
    };
    let mut backing = [UNLOADED_STATE];
    world.read(&[support], &mut backing);
    Some(crate::spire::has_support(world, support, backing[0], down))
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    let (_, wet) = decode(update.state)?;
    if wet {
        crate::FLUIDS
            .get()?
            .schedule_default_tick(update.world, update.position, crate::WATER);
    }
    match survives(update.world, update.position, update.state) {
        Some(false) => crate::CONTENT.get()?.state("minecraft:air"),
        _ => None,
    }
}

fn attacked(event: &BlockAttackStart<'_>) -> bool {
    if handles_state(event.state) {
        ignite(event.world, event.position);
    }
    false
}

fn impact(event: ProjectileImpact<'_>) -> bool {
    if let Some(pos) = event.block {
        let mut current = [UNLOADED_STATE];
        if event.world.read(&[pos], &mut current) && handles_state(current[0]) {
            ignite(event.world, pos);
        }
    }
    false
}

fn saved_bulb(world: World<'_>, pos: Pos) -> Option<SavedBulb> {
    fastnbt::from_bytes(&world.entity(pos)?).ok()
}

fn ignite(world: World<'_>, pos: Pos) {
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|entry| handles_state(entry.state))
    else {
        return;
    };
    let Ok(mut nbt) = fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(&snapshot.nbt) else {
        return;
    };
    if nbt.get("Exploding") != Some(&fastnbt::Value::Byte(1)) {
        nbt.insert("Exploding".into(), fastnbt::Value::Byte(1));
        if let Ok(bytes) = fastnbt::to_bytes(&nbt) {
            world.compare_entity(pos, &snapshot, &bytes);
        }
    }
}

pub(crate) fn on_changes(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    for event in events {
        let was_bulb = handles_state(event.previous);
        let is_bulb = handles_state(event.state);
        if was_bulb && !is_bulb {
            if let Some(bulbs) = BULBS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_mut()
            {
                bulbs.remove(&(dimension, event.position));
            }
        } else if is_bulb && (event.reason == content::LOADED || !was_bulb) {
            schedule(world, event.position);
        }
    }
}

fn schedule(world: World<'_>, pos: Pos) {
    if let Ok(ticks) = block_ticks::require() {
        ticks.schedule(world, pos, 1);
    }
}

impl ScheduledBlock for Bulb {
    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let (Some(dimension), Some(saved)) = (world.dimension_id(), saved_bulb(world, pos)) else {
            return;
        };
        let key = (dimension, pos);
        let mut bulb = BULBS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .remove(&key)
            .unwrap_or_default();
        if saved.exploding {
            bulb.charge += 1;
            if bulb.charge == CHARGE_TICKS {
                detonate(world, pos, state);
                return;
            }
            if bulb.charge.is_multiple_of(2) {
                shock(world, block_corner(pos), [0; 3], STRIKE_RADIUS);
            }
        } else {
            bulb.charge = bulb.charge.saturating_sub(1);
        }
        bulb.tick_strike(world, pos);
        BULBS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert(key, bulb);
        schedule(world, pos);
    }
}

impl Bulb {
    fn tick_strike(&mut self, world: World<'_>, pos: Pos) {
        match self.strike_time {
            1.. => self.strike_time -= 1,
            ..=-1 => {
                self.strike_time += 1;
                if self.strike_time == -1 {
                    shock(world, block_center(pos), self.strike_offset, 1);
                }
            }
            0 => {
                self.strike_time = STRIKE_INTERVAL;
                if world.random_float().is_some_and(|roll| roll < 0.4) {
                    self.strike_time = STRIKE_DELAY;
                    self.strike_offset =
                        [0; 3].map(|_| STRIKE_RADIUS - world.random_int(10).unwrap_or_default());
                }
            }
        }
    }
}

fn block_corner(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(f64::from)
}

fn block_center(pos: Pos) -> [f64; 3] {
    block_corner(pos).map(|axis| axis + 0.5)
}

fn shock(world: World<'_>, center: [f64; 3], offset: [i32; 3], radius: i32) {
    let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return;
    };
    let low = std::array::from_fn(|i| center[i] + f64::from(offset[i] - radius));
    let high = std::array::from_fn(|i| center[i] + f64::from(offset[i] + radius));
    for id in entities.entities_matching(world, low, high, -1, moddedmc_api::abi::ENTITY_NON_LIVING)
    {
        entities.with_entity(world, id, |entity| {
            if entity
                .view()
                .is_some_and(|view| view.kind & moddedmc_api::abi::ENTITY_LIVING != 0)
            {
                entity.hurt("minecraft:lightning_bolt", 1.0);
                mobs.set_on_fire(entity, 0);
            }
        });
    }
}

fn detonate(world: World<'_>, pos: Pos, state: u32) {
    let (Some(air), Ok(effects)) = (
        crate::CONTENT
            .get()
            .and_then(|content| content.state("minecraft:air")),
        effects::require(),
    ) else {
        return;
    };
    let update = BlockUpdate {
        position: pos,
        state: air,
        flags: UPDATE_ALL,
    };
    if world.compare_transition(update, state, None) {
        effects.block_explosion(
            world,
            block_center(pos),
            EXPLOSION_POWER,
            false,
            "minecraft:explosion",
        );
    }
}
