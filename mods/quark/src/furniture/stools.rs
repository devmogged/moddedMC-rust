//! Quark 4.1-490 StoolsModule, StoolBlock and the invisible Stool rider.
use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    block_physics::{self, BlockPhysics},
    block_ticks::{self, BlockTicks, ScheduledBlock},
    content::{self, Content, ContentEvent, SelectionShape, World, WorldExtension, placement},
    entities::{self, Entities, EntitiesExtension},
    hotbar_placement::{self, HotbarPlacement},
    interaction::{BlockUseResult, PreUseRay, UseBlock},
    mobs::{self, Mobs, MobsExtension},
};

const KEY: &str = "quark:stool";
const BIG: usize = 4;
const OCCUPIED: usize = 2;
const WET: usize = 1;

struct Host {
    ticks: BlockTicks,
    outline: SelectionShape,
    placement: HotbarPlacement,
    entities: Entities,
    mobs: Mobs,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(crate) fn enabled() -> bool {
    HOST.get().is_some()
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CompareState)?;
    content.require_extension(WorldExtension::ComparatorOutputUpdate)?;
    block_physics::require_state_landing()?;
    block_physics::require()?.require_landing_bounce()?;
    let ticks = block_ticks::require()?;
    ticks.require_neighbor()?;
    let entities = entities::require()?;
    for ext in [
        EntitiesExtension::Carriers,
        EntitiesExtension::Movement,
        EntitiesExtension::Data,
    ] {
        entities.require_extension(ext)?;
    }
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = HOST.set(Host {
        ticks,
        entities,
        mobs,
        outline: content::require_selection_shape()?,
        placement: hotbar_placement::require()?,
    });
    Ok(())
}

pub(super) fn properties(index: usize) -> String {
    format!(
        "big={},sat_in={},waterlogged={}",
        index & BIG != 0,
        index & OCCUPIED != 0,
        index & WET != 0
    )
}

pub(super) fn register(
    reg: &mut Registry<'_>,
    physics: BlockPhysics,
    id: &str,
    selectors: &[String; 8],
) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    host.ticks.register::<Stool>(reg, id)?;
    let rebound = f64::from(0.66_f32);
    physics.set_landing_bounce(reg, id, rebound, rebound * 0.8)?;
    let landing =
        block_physics::require_state_landing().map_err(|_| RegistrationError::InvalidDefinition)?;
    for props in selectors {
        landing.set(reg, &format!("{id}[{props}]"), 0.5, 1.0)?;
    }
    Ok(())
}

struct Stool {
    states: [u32; 8],
    index: usize,
}

fn stool(state: u32) -> Option<&'static Stool> {
    static STATES: OnceLock<HashMap<u32, Stool>> = OnceLock::new();
    HOST.get()?;
    let content = crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            let mut map = HashMap::new();
            for (color, _) in super::STOOLS {
                let mut states = [0; 8];
                for (index, id) in states.iter_mut().enumerate() {
                    *id = content
                        .state(&format!("quark:{color}_stool[{}]", properties(index)))
                        .unwrap_or(abi::UNLOADED_STATE);
                }
                if states.contains(&abi::UNLOADED_STATE) {
                    continue;
                }
                for (index, state) in states.into_iter().enumerate() {
                    map.insert(state, Stool { states, index });
                }
            }
            map
        })
        .get(&state)
}

fn big(world: World<'_>, pos: Pos) -> Option<bool> {
    let boxes = HOST.get()?.outline.read(world, pos.offset(0, 1, 0))?;
    Some(boxes.iter().map(|b| b.min[1]).reduce(f64::min) == Some(0.0))
}

pub(super) fn place(ctx: &placement::Context<'_>) -> Option<u32> {
    let stool = stool(ctx.hit.default_state)?;
    let index =
        usize::from(big(ctx.world, ctx.hit.position)?) * BIG + usize::from(ctx.hit.water_source);
    Some(stool.states[index])
}

// The Java actor's 0.5-high passenger attachment and its -0.5 offset cancel.
// An empty item display has a zero-height passenger attachment.
fn position(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.6,
        f64::from(pos.z) + 0.5,
    ]
}

impl Host {
    fn carrier(&self, world: World<'_>, pos: Pos) -> Option<i32> {
        let center = position(pos);
        self.entities
            .entities_matching(
                world,
                center.map(|n| n - 0.4),
                center.map(|n| n + 0.4),
                -1,
                abi::ENTITY_PASSENGER,
            )
            .into_iter()
            .find(|&id| {
                self.entities.with_entity(world, id, |actor| {
                    actor.type_id() == "item_display"
                        && actor.data(KEY).is_some()
                        && actor
                            .view()
                            .is_some_and(|v| Pos::from_coords(v.position) == pos)
                }) == Some(true)
            })
    }

    fn remove(&self, world: World<'_>, id: i32) {
        self.entities
            .with_entity(world, id, |actor| actor.discard());
    }
}

impl Stool {
    fn change(&self, world: World<'_>, pos: Pos, next: usize) -> bool {
        if next == self.index {
            return true;
        }
        if !world.compare_state(pos, self.states[self.index], self.states[next]) {
            return false;
        }
        if (next ^ self.index) & OCCUPIED != 0 {
            world.update_comparator_output(pos);
        }
        true
    }

    fn refresh(world: World<'_>, pos: Pos, state: u32) {
        let Some((host, stool)) = HOST.get().zip(stool(state)) else {
            return;
        };
        let mut next = stool.index & WET;
        if big(world, pos).unwrap_or(stool.index & BIG != 0) {
            next |= BIG;
        }
        if let Some(id) = host.carrier(world, pos) {
            if host
                .entities
                .with_entity(world, id, |actor| !host.mobs.passengers(actor).is_empty())
                == Some(true)
            {
                next |= OCCUPIED;
                host.ticks.schedule(world, pos, 1);
            } else {
                host.remove(world, id);
            }
        }
        stool.change(world, pos, next);
    }
}

impl ScheduledBlock for Stool {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(Self::refresh);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        Self::refresh(world, pos, state);
    }
}

pub(crate) fn events(world: World<'_>, events: &[ContentEvent]) {
    let Some(host) = HOST.get() else { return };
    for event in events {
        let pos = event.position;
        if !matches!(
            event.reason,
            abi::STATE_CHANGED | abi::MOVED_STATE_CHANGED | abi::LOADED
        ) {
            continue;
        }
        if let Some(next) = stool(event.state) {
            if next.index & OCCUPIED != 0 {
                host.ticks.schedule(world, pos, 1);
            }
        } else if stool(event.previous).is_some_and(|s| s.index & OCCUPIED != 0)
            && let Some(id) = host.carrier(world, pos)
        {
            host.remove(world, id);
        }
    }
}

/// Temporarily expand the support, then let the normal hand attempt placement.
pub(crate) fn click(ray: &PreUseRay<'_>) {
    if !ray.sneaking || !ray.may_build {
        return;
    }
    if let Some((pos, 1)) = ray.block
        && let Some(host) = HOST.get()
        && let Some(stool) = ray.world.block_state(pos).and_then(stool)
        && stool.index & BIG == 0
        && let Some(item) = crate::item_id(ray.stack_nbt)
        && host.placement.is_block_item(&item)
        && host.ticks.schedule(ray.world, pos, 1)
    {
        stool.change(ray.world, pos, stool.index | BIG);
    }
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    let stool = stool(event.state)?;
    if event.with_item {
        return Some(BlockUseResult::TryEmptyHand);
    }
    let host = HOST.get()?;
    let player = event.player?;
    let (world, pos) = (event.world, event.position);
    if stool.index & OCCUPIED != 0
        || player.vehicle().is_some()
        || !world
            .block_state(pos.offset(0, 1, 0))
            .is_some_and(crate::is_air)
        || host.carrier(world, pos).is_some()
    {
        return Some(BlockUseResult::Pass);
    }
    let Some(id) =
        host.entities
            .spawn_carrier(world, abi::CARRIER_SEAT, position(pos), KEY, &[10, 0, 0, 0])
    else {
        return Some(BlockUseResult::Fail);
    };
    if player.start_riding(id, false)
        && host.ticks.schedule(world, pos, 1)
        && stool.change(world, pos, stool.index | OCCUPIED)
    {
        Some(BlockUseResult::Success)
    } else {
        host.remove(world, id);
        Some(BlockUseResult::Fail)
    }
}
