use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, BlockUpdate, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment::{self, Slot},
    interaction::{self, Interaction, InteractionExtension, UseMob, UseOnBlock, UseResult},
    mob_ai,
    mobs::{self, Mob, MobsExtension, carrier_behavior},
};
use serde::{Deserialize, Serialize};

pub(super) const KIND: &str = "railways:conductor";
const CASING: &str = "create:andesite_casing";
const BLUE: i8 = 11;

#[derive(Deserialize)]
struct ItemId {
    id: String,
}

#[derive(Deserialize, Serialize)]
struct State {
    color: i8,
}

impl Default for State {
    fn default() -> Self {
        Self { color: BLUE }
    }
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::CompareTransition)?;
    entities::require()?.require_extension(EntitiesExtension::MobGeometry)?;
    equipment::require()?.require_living_actions()?;
    interaction::require()?.require_extension(InteractionExtension::MobUse)?;
    mobs::require()?.require_extension(MobsExtension::ConversionSpawn)?;
    mobs::require_health()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}

pub(super) fn register(
    registry: &mut Registry<'_>,
    interaction: Interaction,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mobs::require().map_err(missing)?.add_mob(
        registry,
        &Mob {
            id: KIND,
            carrier: "minecraft:iron_golem",
            attributes: &[
                ("minecraft:max_health", 20.0),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:knockback_resistance", 1.0),
                ("minecraft:armor", 8.0),
                ("minecraft:armor_toughness", 8.0),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        registry,
        KIND,
        [0.6, 1.5, 1.5 * 0.76],
        false,
        "",
    )?;
    mob_ai::require()
        .map_err(missing)?
        .replace_goals(registry, KIND)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        registry,
        KIND,
        carrier_behavior::ALL,
        Some(tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        registry,
        KIND,
        "",
        "minecraft:block.netherite_block.break",
        "minecraft:block.netherite_block.break",
        "",
    )?;
    mobs::require()
        .map_err(missing)?
        .on_death(registry, KIND, drop_schedules)?;
    interaction.on_use_mob(registry, KIND, use_mob)
}

pub(super) fn use_cap(context: &mut UseOnBlock<'_>) -> Option<UseResult> {
    let color = context
        .item
        .strip_prefix("railways:")?
        .strip_suffix("_conductor_cap")?;
    let index = color_index(color)?;
    let content = content::require().ok()?;
    let mut state = [content::UNLOADED_STATE];
    let world = context.world;
    let pos = context.position;
    if !world.read(&[pos], &mut state)
        || content.describe_state(state[0])?.split('[').next()? != CASING
    {
        return None;
    }
    if !context.player.is_some_and(Entity::may_build) {
        return Some(UseResult::Fail);
    }
    let (Ok(mobs), Ok(entities), Ok(equipment), Some(cap)) = (
        mobs::require(),
        entities::require(),
        equipment::require(),
        context.stack.read(),
    ) else {
        return Some(UseResult::Fail);
    };
    let air = content.state("minecraft:air")?;
    let update = BlockUpdate {
        position: pos,
        state: air,
        flags: content::UPDATE_ALL,
    };
    if !world.compare_transition(update, state[0], None) {
        return Some(UseResult::Fail);
    }
    let id = mobs.spawn_conversion(
        world,
        KIND,
        [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ],
    );
    let initialized = id
        .and_then(|id| {
            entities.with_entity(world, id, |mob| {
                let valid = save_color(mob, index)
                    && equipment.set_living_equipment(mob, Slot::Head, Some(&cap), true);
                if !valid {
                    mob.discard();
                }
                valid
            })
        })
        .unwrap_or(false);
    if !initialized {
        world.compare_transition(
            BlockUpdate {
                state: state[0],
                ..update
            },
            air,
            None,
        );
        return Some(UseResult::Fail);
    }
    if context.creative {
        Some(UseResult::Success)
    } else {
        context.stack.shrink(1);
        Some(UseResult::Consume)
    }
}

fn color_index(key: &str) -> Option<i8> {
    super::caps::COLORS
        .iter()
        .position(|&(id, _)| id == key)
        .and_then(|index| i8::try_from(index).ok())
}

fn save_color(mob: Entity<'_>, color: i8) -> bool {
    let (Ok(mobs), Ok(state)) = (mobs::require(), fastnbt::to_bytes(&State { color })) else {
        return false;
    };
    mobs.set_state(mob, &state)
}

pub(super) fn color(mob: Entity<'_>) -> i8 {
    mobs::require()
        .ok()
        .and_then(|mobs| mobs.state(mob))
        .and_then(|bytes| fastnbt::from_bytes::<State>(&bytes).ok())
        .unwrap_or_default()
        .color
}

fn tick(world: World<'_>, mob: Entity<'_>) {
    let Ok(presentation) = mobs::require_presentation() else {
        return;
    };
    let variant = usize::try_from(color(mob))
        .ok()
        .and_then(|index| super::caps::COLORS.get(index))
        .map_or("blue", |&(id, _)| id);
    presentation.set(world, mob, "", variant);
}

fn use_mob(context: &mut UseMob<'_>) -> UseResult {
    let Some(mob) = context.mob else {
        return UseResult::Pass;
    };
    let Some(raw_item) = context.stack.read() else {
        return collect_schedules(context, mob);
    };
    let Ok(item) = fastnbt::from_bytes::<ItemId>(&raw_item) else {
        return UseResult::Pass;
    };
    if item.id == super::whistle::ID {
        return super::whistle::bind(context, mob);
    }
    let changed = if item.id == CASING {
        mobs::require()
            .ok()
            .and_then(|mobs| mobs.health(mob))
            .filter(|&(health, maximum)| health < maximum)
            .is_some_and(|(_, maximum)| {
                mobs::require_health().is_ok_and(|health| health.set(mob, maximum))
            })
    } else {
        item.id
            .strip_prefix("minecraft:")
            .and_then(|id| id.strip_suffix("_dye"))
            .and_then(color_index)
            .is_some_and(|color| save_color(mob, color))
    };
    if !changed {
        return UseResult::Pass;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    UseResult::Success
}

fn collect_schedules(context: &UseMob<'_>, conductor: Entity<'_>) -> UseResult {
    let recipient = context
        .player
        .and_then(|player| mobs::require().ok()?.uuid(player));
    if let (Some(tracks), Some(recipient)) = (super::TRACKS.get(), recipient)
        && tracks.collect_operator_schedules(context.world, conductor, recipient)
    {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

fn drop_schedules(world: World<'_>, conductor: Entity<'_>) {
    if let Some(tracks) = super::TRACKS.get() {
        tracks.drop_operator_schedules(world, conductor);
    }
}
