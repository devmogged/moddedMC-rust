//! Released 2.0.2 Geothermal Vent state and ordinary Radon bottle use.
//! Client-only smoke particles and original rendered artwork are not simulated.

use std::{borrow::Cow, collections::HashMap};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, SOUND_PLAYERS, UNLOADED_STATE},
    block_physics::{self, BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, NeighborShape, World, placement},
    effects,
    fluid_world::{self, FluidCell},
    interaction::{BlockUseResult, UseBlock},
    tags,
};

use crate::{
    CONTENT,
    galena::{Material, Variant, register_block, whole_block},
};

const ACID: &str = "alexscaves:acid";
const WATER: &str = "minecraft:water";
const LAVA: &str = "minecraft:lava";
const RADON: &str = "alexscaves:radon_bottle";
const GLASS: &str = "minecraft:glass_bottle";
const MATERIAL: Material = Material {
    template: "minecraft:tuff",
    hardness: 2.,
    blast_resistance: 5.,
    map_color: None,
    sound_from: "minecraft:tuff",
    tool_required: true,
};

struct Vent {
    id: &'static str,
    path: &'static str,
    name: &'static str,
    inset: u8,
}

impl Vent {
    fn thin(&self) -> bool {
        self.inset != 0
    }

    fn selector(&self, smoke: u8, emitting: bool, wet: Option<bool>) -> String {
        format!("{}[{}]", self.id, properties(smoke, emitting, wet))
    }

    fn variants(&self) -> Vec<Variant> {
        let mut variants = Vec::new();
        let wet_states: &[Option<bool>] = if self.thin() {
            &[Some(false), Some(true)]
        } else {
            &[None]
        };
        // First is exactly the released default: dry, type 0, emitting.
        for smoke in 0..=3 {
            for emitting in [true, false] {
                for &wet in wet_states {
                    let physical = match wet {
                        None => "minecraft:tuff",
                        Some(false) => {
                            "minecraft:cobblestone_wall[east=none,north=none,south=none,up=true,waterlogged=false,west=none]"
                        }
                        Some(true) => {
                            "minecraft:cobblestone_wall[east=none,north=none,south=none,up=true,waterlogged=true,west=none]"
                        }
                    };
                    variants.push(
                        whole_block(self.path, physical)
                            .with_properties(properties(smoke, emitting, wet)),
                    );
                }
            }
        }
        variants
    }
}

static VENTS: [Vent; 3] = [
    Vent {
        id: "alexscaves:geothermal_vent",
        path: "geothermal_vent",
        name: "Geothermal Vent",
        inset: 0,
    },
    Vent {
        id: "alexscaves:geothermal_vent_medium",
        path: "geothermal_vent_medium",
        name: "Medium Geothermal Vent",
        inset: 2,
    },
    Vent {
        id: "alexscaves:geothermal_vent_thin",
        path: "geothermal_vent_thin",
        name: "Thin Geothermal Vent",
        inset: 4,
    },
];

fn properties(smoke: u8, emitting: bool, wet: Option<bool>) -> String {
    let mut properties = format!("smoke_type={smoke},spawning_particles={emitting}");
    if let Some(wet) = wet {
        properties.push_str(if wet {
            ",waterlogged=true"
        } else {
            ",waterlogged=false"
        });
    }
    properties
}

fn parse(selector: &str) -> Option<(&'static Vent, u8, bool, Option<bool>)> {
    let (id, properties) = selector.split_once('[')?;
    let vent = VENTS.iter().find(|vent| vent.id == id)?;
    let mut smoke = None;
    let mut emitting = None;
    let mut wet = None;
    for property in properties.strip_suffix(']')?.split(',') {
        let (key, value) = property.split_once('=')?;
        match key {
            "smoke_type" if smoke.is_none() => smoke = value.parse::<u8>().ok().filter(|v| *v <= 3),
            "spawning_particles" if emitting.is_none() => emitting = value.parse().ok(),
            "waterlogged" if wet.is_none() && vent.thin() => wet = value.parse().ok(),
            _ => return None,
        }
    }
    if vent.thin() != wet.is_some() {
        return None;
    }
    Some((vent, smoke?, emitting?, wet))
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    fluid_world::require()?;
    fluid_world::require_registration()?;
    tags::require()?;
    effects::require()?.require_player_sound()?;
    block_physics::require()?.require_state_predicates()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for vent in &VENTS {
        let variants = vent.variants();
        register_block(
            content,
            physics,
            registry,
            (vent.path, vent.name),
            &variants,
            None,
            MATERIAL,
        )?;
        // The original block entity only ticks on the client for smoke.
        content.set_block_entityless(registry, vent.id)?;
        placement.set(
            registry,
            vent.id,
            crate::native_place,
            crate::can_replace,
            vent.thin(),
        )?;
        if vent.thin() {
            let lo = f64::from(vent.inset) / 16.;
            let hi = 1. - lo;
            let shape = [CollisionBox {
                min: [lo, 0., lo],
                max: [hi, 1., hi],
            }];
            for variant in &variants {
                let selector = format!("{}[{}]", vent.id, variant.properties);
                content.set_state_shapes(registry, &selector, &shape, &shape, None)?;
                placement.set_water_fill(registry, &selector, true)?;
                // 1.20.1 legacy solid is true for a nonempty shape with Y size
                // at least one; the thin shape is not a full render/conductor cube.
                physics.set_state_predicates(
                    registry,
                    &selector,
                    StatePredicates {
                        piston: Some(PistonReaction::Destroy),
                        solid: Some(true),
                        conductor: Some(false),
                        solid_render: Some(false),
                        can_occlude: Some(true),
                        ..StatePredicates::default()
                    },
                )?;
            }
        }
    }
    Ok(())
}

fn smoke_type(inherited: Option<u8>, acid: bool, water: bool, lava: bool) -> u8 {
    inherited.unwrap_or(if acid {
        3
    } else if water {
        1
    } else if lava {
        2
    } else {
        0
    })
}

// The host exposes a still-fluid family id and whether the actual cell is a
// source. Resolve flowing membership back to the live exact registry id.
fn actual_fluid(cell: &FluidCell) -> Option<Cow<'_, str>> {
    let fluid = cell.fluid.as_deref()?;
    if cell.source {
        return Some(Cow::Borrowed(fluid));
    }
    match fluid {
        WATER => Some(Cow::Borrowed("minecraft:flowing_water")),
        LAVA => Some(Cow::Borrowed("minecraft:flowing_lava")),
        _ => Some(
            fluid_world::require_registration()
                .ok()?
                .by_fluid(fluid)
                .map_or(Cow::Borrowed(fluid), |identity| {
                    Cow::Owned(identity.flowing)
                }),
        ),
    }
}

fn derived(world: World<'_>, position: Pos) -> Option<(u8, bool)> {
    let below = Pos {
        y: position.y.checked_sub(1)?,
        ..position
    };
    let above = Pos {
        y: position.y.checked_add(1)?,
        ..position
    };
    let fluids = fluid_world::require().ok()?;
    let below = fluids.inspect(world, below)?;
    let above = fluids.inspect(world, above)?;
    let description = CONTENT.get()?.describe_state(below.state)?;
    let inherited = parse(&description).map(|(_, smoke, _, _)| smoke);
    let acid = below.fluid.as_deref() == Some(ACID);
    let (water, lava) = if inherited.is_some() || acid {
        (false, false)
    } else if let Some(fluid) = actual_fluid(&below) {
        let tags = tags::require().ok()?;
        (
            tags.contains("fluid", WATER, &fluid),
            tags.contains("fluid", LAVA, &fluid),
        )
    } else {
        (false, false)
    };
    let smoke = smoke_type(inherited, acid, water, lava);
    // Native FluidCell exposes the actual loaded blocksMotion classifier,
    // not a collision-box approximation. Air has no movement blocking.
    Some((smoke, !above.blocks_motion))
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(context.hit.default_state)?;
    let (vent, _, _, _) = parse(&state)?;
    let Some((smoke, emitting)) = derived(context.world, context.hit.position) else {
        return Some(UNLOADED_STATE);
    };
    let wet = vent.thin().then_some(context.hit.water_source);
    content.state(&vent.selector(smoke, emitting, wet))
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let content = CONTENT.get()?;
    let state = content.describe_state(query.state)?;
    let (vent, _, _, wet) = parse(&state)?;
    if wet == Some(true) {
        fluid_world::require()
            .ok()?
            .schedule_default_tick(query.world, query.position, WATER);
    }
    let (smoke, emitting) = derived(query.world, query.position)?;
    let changed = content.state(&vent.selector(smoke, emitting, wet))?;
    (changed != query.state).then_some(changed)
}

pub(crate) fn use_block(args: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let state = CONTENT.get()?.describe_state(args.state)?;
    let (_, smoke, emitting, _) = parse(&state)?;
    if !args.with_item || smoke != 3 || !emitting || args.stack.count() == 0 {
        return None;
    }
    let stack = fastnbt::from_bytes::<HashMap<String, Value>>(&args.stack.read()?).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == GLASS) {
        return None;
    }
    let player = args.player?;
    let position = player.view()?.position;
    let product = fastnbt::to_bytes(&fastnbt::nbt!({"id": RADON, "count": 1i32})).ok()?;
    // Release adds the new bottle first (or drops it if there is no room),
    // then spends one physical glass bottle unless creative. Host give
    // refreshes the callback hand after insertion/drop; never write a stale copy.
    if !args.give(&product) {
        return Some(BlockUseResult::Fail);
    }
    if !args.creative {
        args.stack.shrink(1);
    }
    if let Ok(effects) = effects::require() {
        effects.play_player_sound(
            player,
            position,
            "minecraft:item.bottle.fill",
            SOUND_PLAYERS,
            1.,
            1.,
        );
    }
    Some(BlockUseResult::Success)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_default_and_complete_vent_state_domains() {
        for (index, vent) in VENTS.iter().enumerate() {
            let states = vent.variants();
            assert_eq!(states.len(), if index == 0 { 8 } else { 16 });
            assert_eq!(
                states[0].properties,
                properties(0, true, (index != 0).then_some(false))
            );
            for state in states {
                let selector = format!("{}[{}]", vent.id, state.properties);
                let (parsed, smoke, emitting, wet) = parse(&selector).unwrap();
                assert_eq!(parsed.id, vent.id);
                assert_eq!(parsed.selector(smoke, emitting, wet), selector);
            }
        }
    }

    #[test]
    fn vent_below_precedes_native_acid_and_fluid_tags() {
        for inherited in 0..=3 {
            assert_eq!(smoke_type(Some(inherited), true, true, true), inherited);
        }
        assert_eq!(smoke_type(None, true, true, true), 3);
        assert_eq!(smoke_type(None, false, true, true), 1);
        assert_eq!(smoke_type(None, false, false, true), 2);
        assert_eq!(smoke_type(None, false, false, false), 0);
    }
}
