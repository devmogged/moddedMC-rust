//! Frostmint slab scheduling and native in-flight contact from Caves 2.0.2.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ENTITY_PLAYER,
    block_physics::{
        self, BlockPhysics, StatelessFallPlacement, StatelessFallingBlock, StatelessFlight,
    },
    block_ticks::{self, ScheduledBlock},
    content::World,
    effects,
    entities::{self, EntitiesExtension},
    mobs::{self, MobsExtension, ProjectileImpact},
};

const ID: &str = "alexscaves:frostmint";
const DELAY: u32 = 2;
const BOTTOM: usize = 0;
const TOP: usize = 1;
const DOUBLE: usize = 2;
static MINT: OnceLock<[[Option<u32>; 2]; 3]> = OnceLock::new();
static SODA: OnceLock<[Option<u32>; 16]> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    block_physics::require()?.require_stateless_falling()?;
    block_ticks::require()?.require_neighbor()?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    effects::require_world_explosion()?.require_fluid_transparent_terrain()?;
    mobs::require()?.require_extension(MobsExtension::CriterionTriggers)
}

pub(crate) fn register(
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    physics.set_stateless_falling::<Frostmint>(reg, ID)?;
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Frostmint>(reg, ID)
}

pub(crate) fn is_mint(state: u32) -> bool {
    profile(state).is_some()
}

fn states() -> Option<&'static [[Option<u32>; 2]; 3]> {
    let content = crate::CONTENT.get()?;
    Some(MINT.get_or_init(|| {
        ["bottom", "top", "double"].map(|kind| {
            [false, true].map(|wet| content.state(&format!("{ID}[type={kind},waterlogged={wet}]")))
        })
    }))
}

fn profile(state: u32) -> Option<(usize, usize)> {
    states()?.iter().enumerate().find_map(|(kind, wet)| {
        wet.iter()
            .position(|entry| *entry == Some(state))
            .map(|wet| (kind, wet))
    })
}

pub(crate) fn is_soda(state: u32) -> bool {
    crate::CONTENT.get().is_some_and(|content| {
        SODA.get_or_init(|| {
            std::array::from_fn(|level| {
                content.state(&format!("alexscaves:purple_soda[level={level}]"))
            })
        })
        .contains(&Some(state))
    })
}

fn below(pos: Pos) -> Option<Pos> {
    Some(Pos {
        y: pos.y.checked_sub(1)?,
        ..pos
    })
}

fn schedule(world: World<'_>, pos: Pos, _: u32) {
    if let Ok(ticks) = block_ticks::require() {
        ticks.schedule(world, pos, DELAY);
    }
}

pub(crate) fn projectile_hit(event: &ProjectileImpact<'_>) {
    let Some(mut pos) = event.block else { return };
    if !event.world.block_state(pos).is_some_and(is_mint) {
        return;
    }
    while let Some(next) = below(pos) {
        if !event.world.block_state(next).is_some_and(is_mint) {
            break;
        }
        pos = next;
    }
    schedule(event.world, pos, 0);
}

struct Frostmint;

impl ScheduledBlock for Frostmint {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(schedule);
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(schedule);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let (Some((kind, _)), Some(support), Ok(physics)) = (
            profile(state),
            below(pos).and_then(|below| world.block_state(below)),
            block_physics::require(),
        ) else {
            return;
        };
        if kind == TOP
            || profile(support).is_some_and(|(kind, _)| kind == BOTTOM)
            || physics.can_fall_through(support)
        {
            physics.start_stateless_fall(world, pos, state, support);
        }
    }
}

impl StatelessFallingBlock for Frostmint {
    fn placement(
        _: World<'_>,
        _: Pos,
        carried: u32,
        resident: u32,
    ) -> Option<StatelessFallPlacement> {
        let (kind, wet) = profile(carried)?;
        let settled = if kind == TOP { BOTTOM } else { kind };
        let (kind, wet, stack_above) = match profile(resident) {
            Some((DOUBLE, _)) => (settled, 0, true),
            Some((_, wet)) => (DOUBLE, wet, false),
            None => (settled, wet, false),
        };
        Some(StatelessFallPlacement {
            state: states()?[kind][wet]?,
            stack_above,
        })
    }

    fn contact(flight: StatelessFlight<'_>) -> bool {
        if !is_soda(flight.resident) {
            return false;
        }
        let [x, y, z] = [flight.pos.x, flight.pos.y, flight.pos.z].map(f64::from);
        let (center, bounds) = if flight.landed {
            (
                [x + 0.5, y + 0.5, z + 0.5],
                ([x - 32., y - 16., z - 32.], [x + 32., y + 16., z + 32.]),
            )
        } else {
            let (Some(view), Some(body)) = (flight.actor.view(), flight.actor.body()) else {
                return false;
            };
            let [x, y, z] = view.position;
            (
                [x, y + 0.5, z],
                (body.min.map(|v| v - 32.), body.max.map(|v| v + 32.)),
            )
        };
        crate::frostmint_spear::soda_burst(flight.world, Some(flight.actor.id()), center);
        if let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) {
            for id in entities.entities_matching(flight.world, bounds.0, bounds.1, -1, 0) {
                entities.with_entity(flight.world, id, |player| {
                    if player
                        .view()
                        .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
                    {
                        mobs.fire_criterion_trigger(
                            player,
                            crate::release_triggers::FROSTMINT_EXPLOSION,
                            "{}",
                        );
                    }
                });
            }
        }
        !flight.landed
    }
}
