use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, CollisionBox, UNLOADED_STATE, UPDATE_ALL},
    block_light::BlockLight,
    block_physics::BlockPhysics,
    block_ticks::{self, ScheduledBlock},
    content::{Content, NeighborShape, World, WorldExtension},
    worldgen_configured_features::{Context, Region},
};

use crate::galena::{Material, register_passive_block, whole_block};

pub(crate) const AMBERSOL: &str = "alexscaves:ambersol";
const AMBER: &str = "alexscaves:amber";
const LIGHT: &str = "alexscaves:ambersol_light";
const EMISSION: u8 = 15;
const REPAIR_DELAY: u32 = 3;

struct States {
    core: u32,
    amber: u32,
    lights: [u32; 2],
    air: [u32; 3],
}

fn states() -> Option<&'static States> {
    static STATES: OnceLock<Option<States>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            let content = crate::CONTENT.get()?;
            Some(States {
                core: content.state(AMBERSOL)?,
                amber: content.state(AMBER)?,
                lights: [
                    content.state("alexscaves:ambersol_light[waterlogged=false]")?,
                    content.state("alexscaves:ambersol_light[waterlogged=true]")?,
                ],
                air: [
                    content.state("minecraft:air")?,
                    content.state("minecraft:cave_air")?,
                    content.state("minecraft:void_air")?,
                ],
            })
        })
        .as_ref()
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::DimensionMinimumY)?;
    content.require_extension(WorldExtension::CompareTransition)?;
    block_ticks::require().map(|_| ())
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_passive_block(
        content,
        physics,
        registry,
        ("ambersol", "Ambersol"),
        &[whole_block("ambersol", "minecraft:stone")],
        None,
        Material {
            template: "minecraft:stone",
            hardness: 3.0,
            blast_resistance: 10.0,
            map_color: Some("color_yellow"),
            sound_from: "minecraft:amethyst_block",
            tool_required: true,
        },
    )?;
    content.set_block_entityless(registry, AMBERSOL)?;
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Core>(registry, AMBERSOL)?;
    light.set_emission(registry, AMBERSOL, EMISSION)?;

    let variants = [false, true].map(|waterlogged| {
        let properties = format!("waterlogged={waterlogged}");
        whole_block(
            "ambersol_light",
            &format!("minecraft:light[level={EMISSION},{properties}]"),
        )
        .with_properties(properties)
    });
    register_passive_block(
        content,
        physics,
        registry,
        ("ambersol_light", "Ambersol Light"),
        &variants,
        None,
        Material {
            template: "minecraft:light",
            hardness: -1.0,
            blast_resistance: 3_600_000.8,
            map_color: None,
            sound_from: "minecraft:stone",
            tool_required: false,
        },
    )?;
    content.set_block_itemless(registry, LIGHT, None)?;
    content.set_block_entityless(registry, LIGHT)?;
    for waterlogged in [false, true] {
        let selector = format!("{LIGHT}[waterlogged={waterlogged}]");
        content.set_state_shapes(registry, &selector, &[], &[], None)?;
        light.set_emission(registry, &selector, EMISSION)?;
    }
    Ok(())
}

struct Core;

impl ScheduledBlock for Core {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(fill_with_lights);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        fill_with_lights(world, pos, state);
    }
}

pub(crate) fn random_tick(world: World<'_>, pos: Pos, state: u32) -> bool {
    if states().is_some_and(|states| states.core == state) {
        fill_with_lights(world, pos, state);
        true
    } else {
        false
    }
}

fn read(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [UNLOADED_STATE];
    (world.read(&[pos], &mut state) && state[0] != UNLOADED_STATE).then_some(state[0])
}

fn passes_light(states: &States, state: u32) -> bool {
    states.air.contains(&state) || states.lights.contains(&state) || state == states.amber
}

fn propagates_skylight(world: World<'_>, pos: Pos, state: u32, states: &States) -> bool {
    if passes_light(states, state) {
        return true;
    }
    if state == states.core || world.fluid_id(pos).as_deref() != Some("minecraft:empty") {
        return false;
    }
    let full_cube = [CollisionBox {
        min: [0.0; 3],
        max: [1.0; 3],
    }];
    // shortcut: use available collision shapes and the glass overrides until the host exposes skylight propagation.
    world.collision_shape(pos).is_some_and(|shape| {
        shape != full_cube
            || crate::CONTENT
                .get()
                .and_then(|content| content.describe_state(state))
                .is_some_and(|id| id == "minecraft:glass" || id.ends_with("_stained_glass"))
    })
}

fn fill_with_lights(world: World<'_>, mut pos: Pos, _: u32) {
    let (Some(states), Some(bottom)) = (states(), world.min_y()) else {
        return;
    };
    pos.y -= 1;
    while pos.y > bottom {
        let Some(state) = read(world, pos) else { break };
        if !propagates_skylight(world, pos, state, states) {
            break;
        }
        if states.air.contains(&state) {
            world.compare_transition(
                BlockUpdate {
                    position: pos,
                    state: states.lights[0],
                    flags: UPDATE_ALL,
                },
                state,
                None,
            );
        }
        pos.y -= 1;
    }
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    let states = states()?;
    let world = update.world;
    let mut pos = update.position;
    if update.state == states.core {
        if !states.lights.contains(&update.neighbor_state) {
            block_ticks::require().ok()?.schedule(world, pos, 1);
        }
        return None;
    }
    if !states.lights.contains(&update.state) {
        return None;
    }
    if update.state == states.lights[1]
        && let Some(fluids) = crate::FLUIDS.get()
    {
        fluids.schedule_default_tick(world, pos, crate::WATER);
    }
    let below = Pos {
        y: pos.y - 1,
        ..pos
    };
    let at_bottom = read(world, below).is_none_or(|state| !states.lights.contains(&state));
    loop {
        pos.y += 1;
        let Some(state) = read(world, pos) else {
            return Some(states.air[0]);
        };
        if state == states.core {
            if at_bottom {
                block_ticks::require()
                    .ok()?
                    .schedule(world, pos, REPAIR_DELAY);
            }
            return None;
        }
        if !propagates_skylight(world, pos, state, states) {
            return Some(states.air[0]);
        }
    }
}

pub(crate) fn generate(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let Some(states) = states() else { return false };
    let origin = context.origin;
    if region
        .read(Pos {
            y: origin.y + 3,
            ..origin
        })
        .is_none()
    {
        return false;
    }
    for _ in 0..3 {
        let center = Pos {
            x: origin.x + roll(region, 4) - 2,
            y: origin.y + roll(region, 4) - 2,
            z: origin.z + roll(region, 4) - 2,
        };
        let radii = std::array::from_fn(|_| 2 + roll(region, 2));
        draw_orb(region, center, radii, states);
    }
    draw_orb(region, origin, [2; 3], states);
    let Some(old) = region.read(origin) else {
        return false;
    };
    if old != states.core && !region.replace(origin, old, states.core) {
        return false;
    }
    for y in (context.bottom_y + 1..origin.y).rev() {
        let pos = Pos { y, ..origin };
        let Some(state) = region.read(pos) else { break };
        if !passes_light(states, state) {
            break;
        }
        if states.air.contains(&state) {
            region.replace(pos, state, states.lights[0]);
        }
    }
    true
}

fn draw_orb(region: &mut Region<'_>, center: Pos, [rx, ry, rz]: [i32; 3], states: &States) {
    let radius = f64::from(rx + ry + rz) / 3.0;
    for x in -rx..=rx {
        for y in -ry..=ry {
            for z in -rz..=rz {
                if f64::from(x * x + y * y + z * z)
                    > radius * radius - f64::from(region.next_float() * 4.0)
                {
                    continue;
                }
                let pos = Pos {
                    x: center.x + x,
                    y: center.y + y,
                    z: center.z + z,
                };
                if let Some(old) = region.read(pos)
                    && (states.air.contains(&old)
                        || states.lights.contains(&old)
                        || region.replaceable(pos))
                {
                    region.replace(pos, old, states.amber);
                }
            }
        }
    }
}

fn roll(region: &mut Region<'_>, bound: i32) -> i32 {
    region.next_int(bound).unwrap_or_default()
}
