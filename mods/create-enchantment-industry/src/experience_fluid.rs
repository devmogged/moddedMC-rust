//! Fabric CEI 2.5.4 Liquid Experience and its filled bucket.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    entities::{self, Entities},
    fluid_world::{self, NativeFluidDefinitionV2, NativeFluidPlacementFn, NativeFluidPropertiesV2},
    interaction::{self, PlayerExperienceAward},
    items::{Item, ItemDefaults},
    services::create_open_pipe_effects::{self, OpenPipeEffect},
};

const EXPERIENCE: &str = "create_enchantment_industry:experience";
const BUCKET: &str = "create_enchantment_industry:experience_bucket";
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static XP_AWARD: OnceLock<PlayerExperienceAward> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    fluid_world::require_placement()?;
    content.require_extension(WorldExtension::Random)?;
    let _ = ENTITIES.set(entities::require()?);
    let _ = XP_AWARD.set(interaction::require_player_experience_award()?);
    if let Ok(effects) = create_open_pipe_effects::require()
        && !effects.declare::<ExperienceShower>(EXPERIENCE)
    {
        return Err(InterfaceUnavailable {
            name: create_open_pipe_effects::NAME,
            version: create_open_pipe_effects::VERSION,
        });
    }
    Ok(())
}

pub(crate) fn register(
    registry: &mut Registry<'_>,
    items: ItemDefaults,
) -> Result<(), RegistrationError> {
    let stack = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:water_bucket",
        "components": {
            "minecraft:rarity": "rare",
            "minecraft:enchantment_glint_override": 1_i8,
        },
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items.add_item(
        registry,
        &Item {
            id: BUCKET,
            display_name: "Bucket o' Enchanting",
            carrier: "minecraft:water_bucket",
            model: "create_enchantment_industry:item/experience_bucket",
        },
        &stack,
    )?;
    let fluids =
        fluid_world::require_placement().map_err(|_| RegistrationError::InvalidDefinition)?;
    let vaporize = crate::fluid_config::get().experience_vaporize_on_placement;
    fluids.register(
        registry,
        NativeFluidDefinitionV2 {
            source: EXPERIENCE,
            flowing: "create_enchantment_industry:flowing_experience",
            block: EXPERIENCE,
            bucket: BUCKET,
            still_texture: "create_enchantment_industry:fluid/experience_still",
            flow_texture: "create_enchantment_industry:fluid/experience_flow",
            properties: NativeFluidPropertiesV2 {
                light_level: 15,
                fall_distance_modifier: 0.0,
                can_push_entity: false,
                can_swim: false,
                can_drown: false,
                experience_vaporize_on_placement: vaporize,
                ..Default::default()
            },
            placement: vaporize.then_some(vaporize_experience as NativeFluidPlacementFn),
        },
    )
}

struct ExperienceShower;

impl OpenPipeEffect for ExperienceShower {
    fn consume(world: World<'_>, area: abi::CollisionBox, amount: u32) -> bool {
        let Some(entities) = ENTITIES.get() else {
            return false;
        };
        let players: Vec<_> = entities
            .players(world)
            .into_iter()
            .filter(|&id| {
                entities
                    .with_entity(world, id, |entity| {
                        entity.body().is_some_and(|b| {
                            b.max[0] > area.min[0]
                                && b.min[0] < area.max[0]
                                && b.max[1] > area.min[1]
                                && b.min[1] < area.max[1]
                                && b.max[2] > area.min[2]
                                && b.min[2] < area.max[2]
                        })
                    })
                    .unwrap_or(false)
            })
            .collect();
        let Some(mobs) = crate::content::MOBS.get() else {
            return false;
        };
        if players.is_empty() {
            let center = std::array::from_fn(|axis| (area.min[axis] + area.max[axis]) * 0.5);
            return mobs.award_experience(world, center, amount) == Some(true);
        }
        let Some(index) = world.random_int(players.len() as i32) else {
            return false;
        };
        let (Ok(points), Some(award)) = (i32::try_from(amount), XP_AWARD.get()) else {
            return false;
        };
        let Some(&player) = players.get(index as usize) else {
            return false;
        };
        entities.with_entity(world, player, |entity| {
            if !entity
                .as_player()
                .is_some_and(|player| award.award(&player, points))
            {
                return false;
            }
            mobs.fire_criterion_trigger(entity, crate::content::XP_SHOWER, "{}");
            true
        }) == Some(true)
    }
}

unsafe extern "C" fn vaporize_experience(
    _pos: Pos,
    _fluid: abi::Str,
    amount: u32,
    _source: u8,
    _player: abi::PlayerRef,
    out: *mut abi::NativeFluidPlacementPlan,
) -> bool {
    // SAFETY: the host lends an exclusive plan during the placement callback.
    let Some(out) = (unsafe { out.as_mut() }) else {
        return false;
    };
    *out = abi::NativeFluidPlacementPlan {
        action: abi::NATIVE_FLUID_PLACE_HANDLED,
        accepted: amount,
        experience: amount,
        sound: "minecraft:entity.player.levelup".into(),
        volume: 0.5,
        pitch: 1.0,
    };
    true
}
