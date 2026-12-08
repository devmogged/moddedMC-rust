//! Fabric CEI 2.5.4 Liquid Experience and its filled bucket.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, block_light,
    content::{Content, World, WorldExtension},
    effects::{self, Effects, SOUND_BLOCKS},
    entities::{self, Entities},
    fluid_world::{self, NativeFluidDefinition, NativeFluidProperties, VaporizeBucket},
    interaction::{self, PlayerExperienceAward},
    items::{Item, ItemDefaults},
    services::create_open_pipe_effects::{self, OpenPipeEffect},
};

const EXPERIENCE: &str = "create_enchantment_industry:experience";
const BUCKET: &str = "create_enchantment_industry:experience_bucket";
const BUCKET_EXPERIENCE: u32 = 1_000;
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static XP_AWARD: OnceLock<PlayerExperienceAward> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    fluid_world::require_native()?;
    fluid_world::require_bucket_vaporize()?;
    block_light::require()?;
    content.require_extension(WorldExtension::Random)?;
    let _ = EFFECTS.set(effects::require()?);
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
    let fluids = fluid_world::require_native().map_err(|_| RegistrationError::InvalidDefinition)?;
    fluids.register(
        registry,
        NativeFluidDefinition {
            source: EXPERIENCE,
            flowing: "create_enchantment_industry:flowing_experience",
            block: EXPERIENCE,
            bucket: BUCKET,
            still_texture: "create_enchantment_industry:fluid/experience_still",
            flow_texture: "create_enchantment_industry:fluid/experience_flow",
            properties: NativeFluidProperties::default(),
        },
    )?;
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for level in 0..16 {
        light.set_emission(registry, &format!("{EXPERIENCE}[level={level}]"), 15)?;
    }
    if crate::printer_config::get().experience_vaporize_on_placement {
        fluid_world::require_bucket_vaporize()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register::<ExperienceBucket>(registry, BUCKET)?;
    }
    Ok(())
}

struct ExperienceBucket;

struct ExperienceShower;

impl OpenPipeEffect for ExperienceShower {
    fn consume(world: World<'_>, area: abi::CollisionBox, amount: u32) -> bool {
        let Some(entities) = ENTITIES.get() else {
            return false;
        };
        let players: Vec<_> = entities
            .entities_in(world, area.min, area.max, -1)
            .into_iter()
            .filter(|&id| {
                entities.with_entity(world, id, |entity| entity.as_player().is_some()) == Some(true)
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

impl VaporizeBucket for ExperienceBucket {
    fn vaporize(world: World<'_>, pos: Pos) -> bool {
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        let Some(mobs) = crate::content::MOBS.get() else {
            return false;
        };
        if mobs.award_experience(world, center, BUCKET_EXPERIENCE) != Some(true) {
            return false;
        }
        if let Some(effects) = EFFECTS.get() {
            effects.play_sound(
                world,
                center,
                "minecraft:entity.player.levelup",
                SOUND_BLOCKS,
                0.5,
                1.0,
            );
        }
        true
    }
}
