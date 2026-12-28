//! Quark 4.1-490 RopeBlock and RopeModule.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, BlockUpdate, UPDATE_ALL},
    block_output::CellEdit,
    block_ticks::{self, ScheduledBlock},
    content::{Content, Placement, World, WorldExtension},
    effects::{self, SOUND_BLOCKS, SOUND_NEUTRAL},
    entities::{self, EntitiesExtension},
    fluid_world::{self, FluidCell},
    interaction::{BlockUseResult, UseBlock},
    mobs, multi_entity_cas,
    projectile_world::{self, DispenseBehaviour},
    stacks::{self, StacksExtension},
};

use crate::{
    CONTENT,
    exchange::{cell, with_water},
    item_id,
};

pub(crate) const ID: &str = "quark:rope";
const WATER: &str = "minecraft:water";
const PLACE: &str = "minecraft:block.wool.place";
const BREAK: &str = "minecraft:block.wool.break";
static STATES: OnceLock<[u32; 2]> = OnceLock::new();
static ENABLED: OnceLock<()> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if crate::module_enabled("rope.json") {
        content.require_block_entityless()?;
        content.require_extension(WorldExtension::MovementProperties)?;
        content.require_extension(WorldExtension::Survival)?;
        content.require_extension(WorldExtension::FaceSturdy)?;
        content.require_extension(WorldExtension::CompareTransition)?;
        block_ticks::require()?.require_neighbor()?;
        fluid_world::require_tick_control()?;
        fluid_world::require_registration()?;
        multi_entity_cas::require_player_cells()?;
        projectile_world::require()?;
        entities::require()?.require_extension(EntitiesExtension::Carriers)?;
        entities::require()?.require_extension(EntitiesExtension::MountedTeleport)?;
        entities::require()?.require_extension(EntitiesExtension::PlayerFlight)?;
        stacks::require()?.require_extension(StacksExtension::Match)?;
        mobs::require()?;
    }
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let _ = ENABLED.set(());
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Rope>(reg, ID)?;
    let dispense = std::fs::read_to_string(moddedmc_api::data_dir().join("rope.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|config| config.get("enableDispenserBehavior")?.as_bool())
        .unwrap_or(true);
    if dispense {
        projectile_world::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register_dispense::<Rope>(reg, ID)?;
    }
    Ok(())
}

fn states() -> Option<&'static [u32; 2]> {
    ENABLED.get()?;
    if STATES.get().is_none() {
        let content = CONTENT.get()?;
        let _ = STATES.set([
            content.state("quark:rope[waterlogged=false]")?,
            content.state("quark:rope[waterlogged=true]")?,
        ]);
    }
    STATES.get()
}

pub(crate) fn is_rope(state: u32) -> bool {
    states().is_some_and(|ids| ids.contains(&state))
}

fn supported(world: World<'_>, pos: Pos) -> Option<bool> {
    let above = pos.offset(0, 1, 0);
    Some(is_rope(world.block_state(above)?) || world.face_sturdy(above, 0))
}

pub(crate) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    !is_rope(state) || supported(world, pos) == Some(true)
}

pub(crate) fn place(context: &Placement<'_>) -> Option<u32> {
    if !is_rope(context.state) || !supported(context.world, context.position)? {
        return None;
    }
    Some(states()?[usize::from(context.world.is_water(context.position))])
}

struct Rope;

impl ScheduledBlock for Rope {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(Self::tick);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        if is_rope(state) && supported(world, pos) == Some(false) {
            world.destroy(pos, true);
        }
    }
}

fn bottom(world: World<'_>, mut pos: Pos) -> Option<Pos> {
    loop {
        pos.y = pos.y.checked_sub(1)?;
        if !is_rope(world.block_state(pos)?) {
            return Some(pos);
        }
    }
}

fn movable(world: World<'_>, from: Pos, to: Pos, src: &FluidCell) -> Option<bool> {
    if crate::is_air(src.state) || src.liquid_block || world.destroy_speed(from)? < 0.0 {
        return Some(false);
    }
    let props = world.block_movement_properties(from)?;
    // Do not separate a block from its inventory. The player cell transaction
    // cannot move native block entity records.
    if props.has_block_entity || props.piston_reaction != abi::PISTON_REACTION_NORMAL {
        return Some(false);
    }
    let state = CONTENT.get()?.describe_state(src.state)?;
    if matches!(
        state.split('[').next()?,
        "minecraft:obsidian" | "minecraft:crying_obsidian" | "minecraft:respawn_anchor"
    ) {
        return Some(false);
    }
    world.can_survive(to, src.state)
}

struct Pull {
    cells: Vec<CellEdit<'static>>,
    moved: Option<(Pos, i32)>,
}

impl Pull {
    fn plan(world: World<'_>, anchor: Pos, end: Pos, down: bool) -> Option<Self> {
        let fluids = fluid_world::require_tick_control().ok()?;
        let src = fluids.inspect(world, end)?;
        let delta = if down { -1 } else { 1 };
        let dest = end.offset(0, delta, 0);
        if !down && dest == anchor {
            return None;
        }
        let dst = fluids.inspect(world, dest)?;
        if !down && !is_rope(dst.state) {
            return None;
        }
        let mut cells = Vec::with_capacity(2);
        let mut moved = None;
        let has_room = !down || crate::is_air(dst.state) || dst.replaceable;
        if down && !has_room && !crate::is_air(src.state) && !src.liquid_block {
            return None;
        }
        if has_room && movable(world, end, dest, &src)? {
            let next = with_water(src.state, dst.fluid.as_deref() == Some(WATER))?;
            cells.push(cell(dest, dst.state, next));
            moved = Some((end, delta));
        } else if down && !crate::is_air(src.state) && !src.replaceable {
            return None;
        }
        if down {
            let wet = src.fluid.as_deref() == Some(WATER);
            cells.push(cell(end, src.state, states()?[usize::from(wet)]));
        } else {
            let vacated = if moved.is_some() { &src } else { &dst };
            let fluid = if vacated.waterlogged {
                WATER
            } else {
                "minecraft:air"
            };
            let (pos, old) = if moved.is_some() {
                (end, src.state)
            } else {
                (dest, dst.state)
            };
            cells.push(cell(pos, old, CONTENT.get()?.state(fluid)?));
        }
        Some(Self { cells, moved })
    }

    fn carry(&self, world: World<'_>) {
        let (Some((from, dy)), Ok(entities)) = (self.moved, entities::require()) else {
            return;
        };
        let candidates = carry_candidates(from, |min, max, exclude| {
            entities.entities_matching(world, min, max, -1, exclude)
        });
        for id in candidates {
            entities.with_entity(world, id, |actor| {
                if actor.vehicle().is_none()
                    && let Some(view) = actor.view()
                {
                    let [x, y, z] = view.position;
                    actor.teleport_with_passengers([x, y + f64::from(dy), z], 0, |_| {});
                }
            });
        }
    }
}

/// A committed rope move enumerates the entire source-above cell. Keep all
/// candidate types here; the existing vehicle/passenger guard owns grouping.
fn carry_candidates(
    from: Pos,
    query: impl FnOnce([f64; 3], [f64; 3], u32) -> Vec<i32>,
) -> Vec<i32> {
    let low = [from.x, from.y + 1, from.z].map(f64::from);
    query(low, low.map(|n| n + 1.0), 0)
}

pub(crate) fn use_block(event: &mut UseBlock<'_>) -> BlockUseResult {
    if !event.main_hand {
        return BlockUseResult::Pass;
    }
    match interact(event) {
        Some(true) => BlockUseResult::Success,
        Some(false) => BlockUseResult::Fail,
        None => BlockUseResult::Pass,
    }
}

fn interact(event: &mut UseBlock<'_>) -> Option<bool> {
    let player = event.player?;
    let hand = player.player_selected_slot()?;
    let held = player.player_inventory_stack(hand).unwrap_or_default();
    let id = item_id(&held);
    let world = event.world;
    let end = bottom(world, event.position)?;
    if event.with_item {
        match id.as_deref() {
            Some("minecraft:glass_bottle") if world.is_water(end) => {
                let potion = fastnbt::to_bytes(&fastnbt::nbt!({
                    "id":"minecraft:potion","count":1i32,
                    "components":{"minecraft:potion_contents":{"potion":"minecraft:water"}}
                }))
                .ok()?;
                if event.stack.count() == 1 {
                    if !event.stack.write(&potion) {
                        return Some(false);
                    }
                } else if event.give(&potion) {
                    event.stack.shrink(1);
                } else {
                    return Some(false);
                }
                if let Ok(effects) = effects::require()
                    && let Some(view) = player.view()
                {
                    effects.play_sound(
                        world,
                        view.position,
                        "minecraft:item.bottle.fill",
                        SOUND_NEUTRAL,
                        1.0,
                        1.0,
                    );
                }
                if let Ok(mobs) = mobs::require() {
                    mobs.award_stat(player, "minecraft:used", "minecraft:glass_bottle", 1);
                }
                return Some(true);
            }
            Some("minecraft:bucket") => {
                if let Some((edit, bucket)) = fill_bucket(world, end) {
                    return crate::exchange::settle(event, &[edit], true, Some(&bucket));
                }
            }
            _ => {}
        }
    }
    let down = id.as_deref() == Some(ID);
    if down && (!event.with_item || event.sneaking) {
        return None;
    }
    let pull = Pull::plan(world, event.position, end, down)?;
    let give = (!down && !event.creative).then_some(ID);
    if !crate::exchange::settle(event, &pull.cells, down && !event.creative, give)? {
        return Some(false);
    }
    pull.carry(world);
    if let Ok(effects) = effects::require() {
        effects.play_sound(
            world,
            event.position.center(),
            if down { PLACE } else { BREAK },
            SOUND_BLOCKS,
            0.5,
            1.0,
        );
    }
    Some(true)
}

fn fill_bucket(world: World<'_>, end: Pos) -> Option<(CellEdit<'static>, String)> {
    let src = fluid_world::require_tick_control()
        .ok()?
        .inspect(world, end)?;
    if !src.source || !(src.liquid_block || src.waterlogged) {
        return None;
    }
    let bucket = match src.fluid.as_deref()? {
        WATER => "minecraft:water_bucket".to_owned(),
        "minecraft:lava" => "minecraft:lava_bucket".to_owned(),
        id => {
            fluid_world::require_registration()
                .ok()?
                .by_fluid(id)?
                .bucket
        }
    };
    let next = if src.waterlogged {
        with_water(src.state, false)?
    } else {
        CONTENT.get()?.state("minecraft:air")?
    };
    Some((cell(end, src.state, next), bucket))
}

impl DispenseBehaviour for Rope {
    fn dispense(world: World<'_>, pos: Pos, face: u8, _: &[u8]) -> u8 {
        u8::from(dispense(world, pos, face).unwrap_or(false))
    }
}

fn dispense(world: World<'_>, pos: Pos, face: u8) -> Option<bool> {
    let target = crate::adjacent(pos, face)?;
    let current = world.block_state(target)?;
    if is_rope(current) {
        let pull = Pull::plan(world, target, bottom(world, target)?, true)?;
        let changes: Vec<_> = pull
            .cells
            .iter()
            .map(|cell| BlockUpdate {
                position: cell.position,
                state: cell.replacement_state,
                flags: UPDATE_ALL,
            })
            .collect();
        if world.write(&changes) != changes.len() {
            return Some(false);
        }
        pull.carry(world);
        return Some(true);
    }
    if !crate::is_air(current) || !supported(world, target)? {
        return None;
    }
    let placed = world.compare_transition(
        BlockUpdate {
            position: target,
            state: states()?[0],
            flags: UPDATE_ALL,
        },
        current,
        None,
    );
    if placed && let Ok(effects) = effects::require() {
        effects.play_sound(world, target.center(), PLACE, SOUND_BLOCKS, 1.0, 0.8);
    }
    Some(placed)
}

#[test]
fn rope_committed_carry_keeps_the_full_source_above_cell_and_late_actor() {
    let from = Pos { x: -8, y: 60, z: 4 };
    let candidates = carry_candidates(from, |min, max, exclude| {
        assert_eq!(min, [-8., 61., 4.]);
        assert_eq!(max, [-7., 62., 5.]);
        assert_eq!(exclude, 0);
        (0..300).collect()
    });
    assert_eq!(candidates.len(), 300);
    assert_eq!(candidates[299], 299);
}
