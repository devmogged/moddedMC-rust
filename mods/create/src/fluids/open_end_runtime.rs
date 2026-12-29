//! Create 6.0.10 OpenEndedPipe's in-world transfer and per-face buffer.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, abi,
    content::{self, BlockUpdate, World},
    fluid_world::{
        self, FluidCell, FluidWorld, NativeFluidPlacementSource, NativeFluidPlacementStatus,
    },
    services::create_open_pipe_effects::Consume,
};

use super::{
    network::FluidHandler,
    network_graph::BlockFace,
    open_end::{self, DrainDecision, FillDecision, FluidKind},
    pipe_connection::FluidStack,
    smart_tank,
    tank::TankInventory,
    vanilla_targets::{self, Fluid, Target},
};
use crate::{CONTENT, DIRECTIONS, EFFECTS, ENTITIES, TAGS, belt_inventory::next_int};

const BUCKET: u32 = 1_000;
static FLUID_WORLD: OnceLock<FluidWorld> = OnceLock::new();
static SPECIAL: OnceLock<HashMap<u32, (Target, Option<u32>)>> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = FLUID_WORLD.set(fluid_world::require_tick_control()?);
    Ok(())
}

pub(super) fn fluids() -> Option<FluidWorld> {
    FLUID_WORLD.get().copied()
}

pub(super) fn inspect(world: World<'_>, pos: moddedmc_api::Pos) -> Option<FluidCell> {
    fluids()?.inspect(world, pos)
}

fn specials() -> Option<&'static HashMap<u32, (Target, Option<u32>)>> {
    let content = CONTENT.get()?;
    Some(SPECIAL.get_or_init(|| {
        let mut states = HashMap::new();
        let empty_cauldron = content.state("minecraft:cauldron");
        if let Some(id) = empty_cauldron {
            states.insert(id, (Target::EmptyCauldron, None));
        }
        if let Some(id) = content.state("minecraft:lava_cauldron") {
            states.insert(id, (Target::LavaCauldron, empty_cauldron));
        }
        for level in 1..=3 {
            if let Some(id) = content.state(&format!("minecraft:water_cauldron[level={level}]")) {
                states.insert(id, (Target::WaterCauldron { level }, empty_cauldron));
            }
        }
        for name in ["beehive", "bee_nest"] {
            for direction in &DIRECTIONS[2..] {
                let empty = content.state(&format!(
                    "minecraft:{name}[facing={direction},honey_level=0]"
                ));
                for level in 0..=5 {
                    if let Some(id) = content.state(&format!(
                        "minecraft:{name}[facing={direction},honey_level={level}]"
                    )) {
                        states.insert(id, (Target::Honey { level }, empty));
                    }
                }
            }
        }
        states
    }))
}

fn cell_plan(cell: &FluidCell) -> open_end::FluidCell<'_> {
    open_end::FluidCell {
        loaded: true,
        replaceable: cell.replaceable,
        has_waterlogged_property: cell.has_waterlogged_property,
        fluid: cell.fluid.as_deref(),
        source: cell.source,
    }
}

pub fn open_cell(world: World<'_>, face: BlockFace) -> Option<FluidCell> {
    let pos = face.connected_pos();
    let cell = FLUID_WORLD.get()?.inspect(world, pos)?;
    if specials()?.contains_key(&cell.state) {
        return Some(cell);
    }
    if world.face_sturdy(pos, face.side ^ 1) {
        let state = CONTENT.get()?.describe_state(cell.state)?;
        let id = state.split('[').next()?;
        if !TAGS.get()?.contains("block", "create:fan_transparent", id) {
            return None;
        }
    }
    (cell.has_waterlogged_property
        || (cell.replaceable && world.destroy_speed(pos).is_some_and(|speed| speed >= 0.0)))
    .then_some(cell)
}

#[derive(Clone, Copy)]
enum Change {
    Keep,
    Set(u32),
    Liquid(u32),
    Waterlog(u32),
    Evaporate,
}

pub(crate) fn waterlogged_state(cell: &FluidCell, wet: bool) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(cell.state)?;
    let selector = if wet {
        state.replace("waterlogged=false", "waterlogged=true")
    } else {
        state.replace("waterlogged=true", "waterlogged=false")
    };
    content.state(&selector)
}

fn source_plan(
    world: World<'_>,
    face: BlockFace,
    cell: &FluidCell,
) -> Option<(FluidStack, Change)> {
    if let Some(&(target, Some(state))) = specials()?.get(&cell.state)
        && let Some(drained) = vanilla_targets::drain_block(target, false)
    {
        let id = match drained.fluid {
            Fluid::Water => "minecraft:water",
            Fluid::Lava => "minecraft:lava",
            Fluid::Honey => "create:honey",
        };
        return Some((fluid_stack(id, drained.amount), Change::Set(state)));
    }
    let id = cell.fluid.as_deref()?;
    let change = match open_end::plan_source_drain(cell_plan(cell), false) {
        DrainDecision::RemoveWaterlogging => Change::Waterlog(waterlogged_state(cell, false)?),
        DrainDecision::ReplaceWithFlowing => {
            if FLUID_WORLD
                .get()?
                .would_regenerate_source(world, face.connected_pos(), id)?
            {
                Change::Keep
            } else {
                Change::Liquid(world_fluid_state(id, 14)?)
            }
        }
        _ => return None,
    };
    Some((fluid_stack(id, BUCKET), change))
}

fn fluid_stack(id: &str, amount: u32) -> FluidStack {
    FluidStack {
        id: id.to_owned(),
        amount,
        components: None,
    }
}

fn world_fluid_state(id: &str, level: u8) -> Option<u32> {
    let native;
    let block = if matches!(id, "minecraft:water" | "minecraft:lava") {
        id
    } else {
        if fluid_world::require_registration()
            .ok()?
            .by_fluid(id)?
            .source
            != id
        {
            return None;
        }
        native = fluid_world::require_placement().ok()?.definition(id)?;
        &native.block
    };
    CONTENT.get()?.state(&format!("{block}[level={level}]"))
}

fn registered_target(
    world: World<'_>,
    face: BlockFace,
    cell: &FluidCell,
    fluid: &FluidStack,
) -> Option<Change> {
    if fluid.components.is_some()
        || cell.source
        || cell.has_waterlogged_property
        || cell
            .fluid
            .as_ref()
            .is_some_and(|existing| existing != &fluid.id)
    {
        return None;
    }
    let state = world_fluid_state(&fluid.id, 0)?;
    let plan = fluid_world::require_placement().ok()?.place(
        world,
        &fluid.id,
        face.connected_pos(),
        BUCKET,
        NativeFluidPlacementSource::Api,
        true,
    )?;
    // The ordinary pipe world-source path handles only normal placement.
    // Existing open-pipe effect services continue to take precedence.
    (plan.status == NativeFluidPlacementStatus::Placed && plan.amount == BUCKET)
        .then_some(Change::Liquid(state))
}

fn target_plan(
    world: World<'_>,
    face: BlockFace,
    cell: &FluidCell,
    fluid: &FluidStack,
) -> Option<Change> {
    let id = fluid.id.as_str();
    let vanilla = matches!(id, "minecraft:water" | "minecraft:lava");
    let place = crate::server_settings::fluid_output().pipe_placement;
    let water_tag = id == "minecraft:water"
        || TAGS
            .get()
            .is_some_and(|tags| tags.contains("fluid", "minecraft:water", id));
    let kind = FluidKind {
        id,
        amount: fluid.amount,
        flowing: true,
        has_block_state: vanilla
            || (fluid.components.is_none() && world_fluid_state(id, 0).is_some()),
        water_tag,
    };
    let output_pos = face.connected_pos();
    let evaporates = FLUID_WORLD.get()?.water_evaporates(world, output_pos);
    match open_end::plan_fill(cell_plan(cell), kind, place, evaporates, false) {
        FillDecision::AcceptWithoutPlacing => {
            if !vanilla {
                registered_target(world, face, cell, fluid)?;
            }
            Some(Change::Keep)
        }
        FillDecision::PlaceSource if vanilla => Some(Change::Liquid(CONTENT.get()?.state(id)?)),
        FillDecision::PlaceSource => registered_target(world, face, cell, fluid),
        FillDecision::Waterlog => Some(Change::Waterlog(waterlogged_state(cell, true)?)),
        FillDecision::Evaporate => Some(Change::Evaporate),
        FillDecision::ReactWithExisting => {
            // A Spill event can change the world immediately without accepting,
            // charging, or blocking an unrelated destination's share of fluid.
            let existing = cell.fluid.as_deref()?;
            if let Some(state) = open_end::spill_product(id, water_tag, existing, cell.source)
                .and_then(|block| CONTENT.get()?.state(block))
            {
                apply(world, face, cell.state, Change::Set(state));
            }
            None
        }
        _ => None,
    }
}

fn apply(world: World<'_>, face: BlockFace, expected: u32, change: Change) -> bool {
    let position = face.connected_pos();
    if !matches_state(world, position, expected) {
        return false;
    }
    let state = match change {
        Change::Keep => return true,
        Change::Set(state) | Change::Liquid(state) | Change::Waterlog(state) => state,
        Change::Evaporate => {
            if let Some(effects) = EFFECTS.get() {
                effects.play_sound(
                    world,
                    [
                        f64::from(position.x),
                        f64::from(position.y),
                        f64::from(position.z),
                    ],
                    "minecraft:block.fire.extinguish",
                    moddedmc_api::effects::SOUND_BLOCKS,
                    0.5,
                    2.6 + (next_int(1_000) - next_int(1_000)) as f32 * 0.0008,
                );
            }
            return true;
        }
    };
    if world.write(&[BlockUpdate {
        position,
        state,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return false;
    }
    if let Some(fluids) = FLUID_WORLD.get() {
        match change {
            Change::Waterlog(_) => {
                fluids.schedule_tick(world, position, "minecraft:water", 1);
            }
            Change::Liquid(_) => {
                if let Some(fluid) = fluids.inspect(world, position).and_then(|cell| cell.fluid) {
                    fluids.schedule_default_tick(world, position, &fluid);
                }
            }
            _ => {}
        }
    }
    true
}

fn matches_state(world: World<'_>, pos: moddedmc_api::Pos, expected: u32) -> bool {
    let mut states = [content::UNLOADED_STATE];
    world.read(&[pos], &mut states) && states[0] == expected
}

fn read_buffer(world: World<'_>, face: BlockFace) -> Option<TankInventory> {
    let data = smart_tank::read(world, face.pos)?;
    let mut tank = TankInventory::new(BUCKET, 1).ok()?;
    if let Some(Value::Compound(side)) = data.get(DIRECTIONS[usize::from(face.side)])
        && let Some(tag) = side.get("OpenEnd")
    {
        tank.read_content_nbt(tag).ok()?;
    }
    Some(tank)
}

fn write_buffer(world: World<'_>, face: BlockFace, tank: &TankInventory) -> bool {
    let Some(mut data) = smart_tank::read(world, face.pos) else {
        return false;
    };
    let side = data
        .entry(DIRECTIONS[usize::from(face.side)].to_owned())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    let Value::Compound(side) = side else {
        return false;
    };
    if tank.amount() == 0 {
        side.remove("OpenEnd");
    } else {
        side.insert("OpenEnd".to_owned(), tank.content_nbt());
    }
    smart_tank::write(world, face.pos, &data)
}

pub struct OpenEnd {
    face: BlockFace,
    expected: u32,
    before: TankInventory,
    change: Change,
    pulling: bool,
    source_advancement: Option<&'static str>,
    effect: Option<OutletEffect>,
}

#[derive(Clone, Copy)]
enum OutletEffect {
    Tea,
    Addon(Consume),
}

fn tea_effect(world: World<'_>, area: abi::CollisionBox) -> bool {
    let (Some(time), Some(entities), Some(effects)) =
        (world.game_time(), ENTITIES.get(), EFFECTS.get())
    else {
        return false;
    };
    if time % 5 == 0 {
        for id in entities.entities_matching(world, area.min, area.max, -1, abi::ENTITY_NON_LIVING)
        {
            entities.with_entity(world, id, |entity| {
                if entity
                    .view()
                    .is_some_and(|view| view.kind & (abi::ENTITY_PLAYER | abi::ENTITY_LIVING) != 0)
                {
                    effects.add_effect_with_flags(
                        entity,
                        "minecraft:haste",
                        21,
                        0,
                        false,
                        false,
                        false,
                    );
                }
            });
        }
    }
    true
}

impl OpenEnd {
    pub fn source(
        world: World<'_>,
        face: BlockFace,
        cell: &FluidCell,
    ) -> Option<(Self, TankInventory)> {
        let before = read_buffer(world, face)?;
        let mut available = before.clone();
        let (change, source_advancement) = if before.amount() == 0 {
            let (fluid, change) = source_plan(world, face, cell)?;
            available.fill(&fluid, false);
            let special = specials()?.get(&cell.state).map(|(target, _)| target);
            let credit = match (fluid.id.as_str(), special) {
                ("minecraft:water", None) => Some("create:water_supply"),
                ("create:honey", Some(Target::Honey { .. })) => Some("create:honey_drain"),
                _ => None,
            };
            (change, credit)
        } else {
            (Change::Keep, None)
        };
        Some((
            Self {
                face,
                expected: cell.state,
                before,
                change,
                pulling: true,
                source_advancement,
                effect: None,
            },
            available,
        ))
    }

    pub fn target(
        world: World<'_>,
        face: BlockFace,
        cell: &FluidCell,
        fluid: &FluidStack,
    ) -> Option<(Self, TankInventory)> {
        let effect = if fluid.id == "create:tea" {
            EFFECTS.get()?.require_effect_flags().ok()?;
            Some(OutletEffect::Tea)
        } else {
            super::addon_open_pipe::effect(&fluid.id).map(OutletEffect::Addon)
        };
        let change = if effect.is_some() {
            Change::Keep
        } else {
            target_plan(world, face, cell, fluid)?
        };
        let before = read_buffer(world, face)?;
        let available = if matches!(effect, Some(OutletEffect::Tea)) {
            // Create caps accepted non-placeable effect fluid to one mB per fill.
            TankInventory::new(1, 1).ok()?
        } else {
            before.clone()
        };
        Some((
            Self {
                face,
                expected: cell.state,
                before,
                change,
                pulling: false,
                source_advancement: None,
                effect,
            },
            available,
        ))
    }

    pub fn save(&self, world: World<'_>, tank: &TankInventory) -> bool {
        if let Some(effect) = self.effect {
            return self.consume(world, tank, effect);
        }
        let flush = !self.pulling && tank.amount() == BUCKET;
        let stored = if flush {
            let Ok(empty) = TankInventory::new(BUCKET, 1) else {
                return false;
            };
            empty
        } else {
            tank.clone()
        };
        if !write_buffer(world, self.face, &stored) {
            return false;
        }
        let change = if self.pulling || flush {
            self.change
        } else {
            Change::Keep
        };
        if apply(world, self.face, self.expected, change) {
            if let Some(advancement) = self.source_advancement {
                crate::advancements::award_machine(world, self.face.pos, advancement);
            }
            return true;
        }
        write_buffer(world, self.face, &self.before);
        false
    }

    fn consume(&self, world: World<'_>, tank: &TankInventory, effect: OutletEffect) -> bool {
        let pos = self.face.connected_pos();
        if !matches_state(world, pos, self.expected) {
            return false;
        }
        // Older transfers may leave part of a bucket in this open end.
        let had_buffer = self.before.amount() > 0;
        if had_buffer {
            let Ok(empty) = TankInventory::new(BUCKET, 1) else {
                return false;
            };
            if !write_buffer(world, self.face, &empty) {
                return false;
            }
        }
        let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
        let down = if self.face.side == 0 { 2.0 } else { 1.0 };
        let area = abi::CollisionBox {
            min: [x, y - down, z],
            max: [x + 1., y + 1., z + 1.],
        };
        let consumed = match effect {
            OutletEffect::Tea => tea_effect(world, area),
            // SAFETY: registered for the process lifetime, with the world borrowed.
            OutletEffect::Addon(run) => unsafe { run(world.as_raw(), area, tank.amount()) },
        };
        if consumed {
            return true;
        }
        if had_buffer {
            write_buffer(world, self.face, &self.before);
        }
        false
    }

    pub fn refund(&self, world: World<'_>, tank: &TankInventory) -> bool {
        write_buffer(world, self.face, tank)
    }
}
