//! The original 2.0.2 Magic Conch's charged, temporary Deep One escort.
use std::collections::HashMap;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_YAW, vanilla_spawn_reason},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE, SOUND_RECORDS},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    interaction::{self, ItemUse, ItemUseResult, ItemUseStagePhase},
    mob_ai, mobs, stacks,
};

use crate::{abyssal_waves, deep_one_combat, deep_one_knight, deep_one_mage};

pub(crate) const ID: &str = "alexscaves:magic_conch";
const SAVE: &str = "alexscaves:conch";
const DRAW: u16 = 1200;
const LIFE: u16 = 1200;
const FADE: u16 = 20;
const ENSEMBLE: [(&str, usize); 3] = [
    (deep_one_combat::ID, 3),
    (deep_one_knight::ID, 2),
    (deep_one_mage::ID, 1),
];

#[derive(serde::Serialize, serde::Deserialize)]
struct Summon {
    #[serde(rename = "ConchUUID")]
    owner: fastnbt::IntArray,
    #[serde(rename = "ConchTime")]
    life: u16,
    fade: u16,
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for capability in [
        WorldExtension::Random,
        WorldExtension::DimensionMinimumY,
        WorldExtension::FluidId,
        WorldExtension::FaceSturdy,
        WorldExtension::DescribeState,
    ] {
        content.require_extension(capability)?;
    }
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    mobs::require_lifecycle()?;
    stacks::require()?.require_damage()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    interaction::require()
        .map_err(missing)?
        .item_use_animation(reg, ID, DRAW)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        deep_one_combat::ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )
}

fn stored(mob: Entity<'_>) -> Option<Summon> {
    fastnbt::from_bytes(&mob.data(SAVE)?).ok()
}

fn store(mob: Entity<'_>, state: &Summon) -> bool {
    fastnbt::to_bytes(state).is_ok_and(|bytes| mob.set_data(SAVE, &bytes))
}

pub(crate) fn rejects_escort_target(world: World<'_>, escort: Entity<'_>, target: i32) -> bool {
    let Some(summon) = stored(escort) else {
        return false;
    };
    if summon.life == 0 {
        return true;
    }
    let (Ok(mobs), Ok(entities), Some(owner)) = (
        mobs::require(),
        entities::require(),
        abyssal_waves::read_uuid(&summon.owner),
    ) else {
        return true;
    };
    entities
        .with_entity(world, target, |target| {
            mobs.uuid(target) == Some(owner) || abyssal_waves::is_deep_one(target)
        })
        .unwrap_or(true)
}

pub(crate) fn called_by(escort: Entity<'_>, player_uuid: [u8; 16]) -> bool {
    stored(escort)
        .is_some_and(|summon| abyssal_waves::read_uuid(&summon.owner) == Some(player_uuid))
}

fn column(world: World<'_>, content: Content, start: [i32; 3]) -> Option<[f64; 3]> {
    let min = world.min_y()?;
    let [x, mut y, z] = start;
    while y > min {
        let pos = Pos { x, y, z };
        let state = world.block_state(pos)?;
        let fluid = world.fluid_id(pos)?;
        let dry_air = matches!(
            content.describe_state(state)?.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        );
        if !dry_air
            && !matches!(
                fluid.as_str(),
                "minecraft:water" | "minecraft:flowing_water"
            )
        {
            break;
        }
        y -= 1;
    }
    let base = Pos { x, y, z };
    if !world.is_water(base) && !world.face_sturdy(base, 1) {
        return None;
    }
    Some([f64::from(x) + 0.5, f64::from(y) + 1., f64::from(z) + 0.5])
}

fn target_to_copy(world: World<'_>, owner: Entity<'_>) -> Option<i32> {
    let entities = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let (id, _) = mobs
        .last_hurt_mob(owner)
        .or_else(|| mobs.last_hurt_by_mob(owner))?;
    entities
        .with_entity(world, id, |target| {
            target.flags() & ENTITY_ALIVE != 0
                && target.id() != owner.id()
                && !mobs.allied(target, owner)
                && !abyssal_waves::is_deep_one(target)
        })
        .unwrap_or(false)
        .then_some(id)
}

fn call_escort(world: World<'_>, owner: Entity<'_>) {
    let (Some(content), Ok(entities), Ok(mobs), Some(view)) = (
        crate::CONTENT.get().copied(),
        entities::require(),
        mobs::require(),
        owner.view(),
    ) else {
        return;
    };
    let Some(owner_uuid) = mobs.uuid(owner) else {
        return;
    };
    let [x, y, z] = view.position.map(|v| v.floor() as i32);
    let origin = [x, y.saturating_add(7), z];
    let target = target_to_copy(world, owner);
    let mut columns = HashMap::new();
    for (kind, count) in ENSEMBLE {
        let mut spawned = 0;
        for _ in 0..99 {
            if spawned == count {
                break;
            }
            let (Some(dx), Some(dz)) = (world.random_int(20), world.random_int(20)) else {
                return;
            };
            let column_key = [origin[0] + dx - 10, origin[1], origin[2] + dz - 10];
            let Some(at) = *columns
                .entry(column_key)
                .or_insert_with(|| column(world, content, column_key))
            else {
                continue;
            };
            let Some(yaw) = world.random_double().map(|random| random as f32 * 360.) else {
                return;
            };
            if !entities.mob_spawn_clear(world, kind, at) {
                continue;
            }
            let Some(id) = mobs.spawn_with_reason(world, kind, at, vanilla_spawn_reason::TRIGGERED)
            else {
                continue;
            };
            let installed = entities
                .with_entity(world, id, |mob| {
                    if !store(
                        mob,
                        &Summon {
                            owner: abyssal_waves::uuid_words(owner_uuid),
                            life: LIFE,
                            fade: FADE,
                        },
                    ) {
                        mob.discard();
                        return false;
                    }
                    mob.change(&EntityChange {
                        mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                        yaw,
                        body_yaw: yaw,
                        head_yaw: yaw,
                        ..Default::default()
                    });
                    if let (Ok(ai), Some(target)) = (mob_ai::require(), target) {
                        ai.set_target(world, mob, Some(target));
                    }
                    if let Ok(effects) = effects::require() {
                        effects.play_entity_sound(
                            world,
                            id,
                            "alexscaves:magic_conch_summon",
                            SOUND_HOSTILE,
                            1.,
                            1.,
                        );
                    }
                    true
                })
                .unwrap_or(false);
            spawned += usize::from(installed);
        }
    }
}

pub(crate) fn use_conch(click: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    let Some(player) = click.player else {
        return ItemUseResult::Pass;
    };
    match click.phase {
        ItemUseStagePhase::Start if player.player_item_ready(ID, 0) => {
            return ItemUseResult::Start(DRAW);
        }
        ItemUseStagePhase::Release => {}
        _ => return ItemUseResult::Handled,
    }
    if let Ok(effects) = effects::require() {
        effects.play_entity_sound(
            click.world,
            player.id(),
            "alexscaves:magic_conch_cast",
            SOUND_RECORDS,
            16.,
            1.,
        );
    }
    if elapsed <= 25 {
        return ItemUseResult::Handled;
    }
    if !click.creative {
        let Some(worn) = click
            .stack
            .read()
            .and_then(|bytes| stacks::require().ok()?.damage(&bytes, 1))
        else {
            return ItemUseResult::Handled;
        };
        if !click.stack.write(&worn) {
            return ItemUseResult::Handled;
        }
    }
    if player.player_item_ready(ID, u32::from(LIFE)) {
        call_escort(click.world, player);
    }
    ItemUseResult::Handled
}

pub(crate) fn tick(world: World<'_>, escort: Entity<'_>) -> bool {
    let Some(mut summon) = stored(escort) else {
        return false;
    };
    if summon.life != 0 {
        summon.life -= 1;
        if summon.life == 0 {
            if let Ok(ai) = mob_ai::require() {
                ai.set_target(world, escort, None);
                ai.stop(escort);
            }
            if let Ok(effects) = effects::require() {
                effects.play_entity_sound(
                    world,
                    escort.id(),
                    "alexscaves:magic_conch_summon",
                    SOUND_HOSTILE,
                    1.,
                    1.,
                );
            }
        }
    } else {
        summon.fade = summon.fade.saturating_sub(1);
        if summon.fade == 0 {
            escort.discard();
            return true;
        }
    }
    store(escort, &summon);
    false
}
