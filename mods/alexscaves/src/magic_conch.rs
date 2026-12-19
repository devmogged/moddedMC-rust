//! The original 2.0.2 Magic Conch's charged, temporary Deep One escort.
use std::collections::HashMap;

use fastnbt::Value;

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
const ENSEMBLE: [&str; 3] = [deep_one_combat::ID, deep_one_knight::ID, deep_one_mage::ID];

#[derive(Default)]
struct ConchEnchantments {
    charting: u16,
    morale: u16,
    taxing: bool,
}

fn enchantments(stack: &HashMap<String, Value>) -> ConchEnchantments {
    let Some(Value::Compound(components)) = stack.get("components") else {
        return ConchEnchantments::default();
    };
    let Some(Value::Compound(levels)) = components.get("minecraft:enchantments") else {
        return ConchEnchantments::default();
    };
    let level = |id, max| match levels.get(id) {
        Some(Value::Int(level)) => u16::try_from(*level).unwrap_or(0).min(max),
        _ => 0,
    };
    ConchEnchantments {
        charting: level("alexscaves:charting_call", 4),
        morale: level("alexscaves:lasting_morale", 3),
        taxing: level("alexscaves:taxing_bellow", 1) != 0,
    }
}

fn duration(morale: u16) -> u16 {
    LIFE + 400 * morale
}

fn summon_counts(charting: u16, mut draw: impl FnMut(i32) -> Option<i32>) -> Option<[usize; 3]> {
    let mut counts = [3, 2, 1];
    if charting != 0 {
        let level = i32::from(charting);
        // A zero released bound means no optional escort for that rank.
        // Don't push an invalid bound into the native random stream.
        let bounds = [(level - 1).max(2), (level - 2).max(0), (level - 3).max(0)];
        for (count, bound) in counts.iter_mut().zip(bounds) {
            if bound > 0 {
                *count += usize::try_from(draw(bound)?).ok()?;
            }
        }
    }
    Some(counts)
}

fn clear_taxing_wear(stack: &mut HashMap<String, Value>) -> bool {
    let Some(Value::Compound(components)) = stack.get_mut("components") else {
        return false;
    };
    let Some(damage @ Value::Int(1..)) = components.get_mut("minecraft:damage") else {
        return false;
    };
    // Original min(0, maxDamage-1) clears positive wear on the physical Conch.
    *damage = Value::Int(0);
    true
}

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

fn call_escort(
    world: World<'_>,
    owner: Entity<'_>,
    life: u16,
    charting: u16,
) -> Option<([u8; 16], [f64; 3])> {
    let (Some(content), Ok(entities), Ok(mobs), Some(view)) = (
        crate::CONTENT.get().copied(),
        entities::require(),
        mobs::require(),
        owner.view(),
    ) else {
        return None;
    };
    let owner_uuid = mobs.uuid(owner)?;
    let [x, y, z] = view.position.map(|v| v.floor() as i32);
    let origin = [x, y.saturating_add(7), z];
    let target = target_to_copy(world, owner);
    let mut columns = HashMap::new();
    let mut last = None;
    let counts = summon_counts(charting, |bound| world.random_int(bound))?;
    for (kind, count) in ENSEMBLE.into_iter().zip(counts) {
        let mut spawned = 0;
        for _ in 0..99 {
            if spawned == count {
                break;
            }
            let (Some(dx), Some(dz)) = (world.random_int(20), world.random_int(20)) else {
                return last;
            };
            let column_key = [origin[0] + dx - 10, origin[1], origin[2] + dz - 10];
            let Some(at) = *columns
                .entry(column_key)
                .or_insert_with(|| column(world, content, column_key))
            else {
                continue;
            };
            let Some(yaw) = world.random_double().map(|random| random as f32 * 360.) else {
                return last;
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
                            life,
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
            if installed {
                spawned += 1;
                last = Some((owner_uuid, at));
            }
        }
    }
    last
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

    let Some(before) = click.stack.read() else {
        return ItemUseResult::Handled;
    };
    let Ok(mut stack) = fastnbt::from_bytes::<HashMap<String, Value>>(&before) else {
        return ItemUseResult::Handled;
    };
    let enchantments = enchantments(&stack);
    if !player.player_item_ready(ID, 0) {
        return ItemUseResult::Handled;
    }
    if enchantments.taxing {
        if clear_taxing_wear(&mut stack) {
            let Ok(repaired) = fastnbt::to_bytes(&stack) else {
                return ItemUseResult::Handled;
            };
            if !click.stack.write(&repaired) {
                return ItemUseResult::Handled;
            }
        }
    } else if !click.creative {
        let Some(worn) = stacks::require()
            .ok()
            .and_then(|stacks| stacks.damage(&before, 1))
        else {
            return ItemUseResult::Handled;
        };
        if !click.stack.write(&worn) {
            return ItemUseResult::Handled;
        }
    }

    let life = duration(enchantments.morale);
    if player.player_item_ready(ID, u32::from(life))
        && let Some((owner, position)) =
            call_escort(click.world, player, life, enchantments.charting)
        && enchantments.taxing
    {
        crate::deep_one_reputation::apply_delta(click.world, position, owner, -2);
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

#[cfg(test)]
mod enchantment_tests {
    use super::*;

    #[test]
    fn original_optional_escort_bounds_remain_exclusive() {
        let mut seen = vec![];
        for (level, maximum, expected) in [
            (0, [3, 2, 1], vec![]),
            (1, [4, 2, 1], vec![2]),
            (2, [4, 2, 1], vec![2]),
            (3, [4, 2, 1], vec![2, 1]),
            (4, [5, 3, 1], vec![3, 2, 1]),
        ] {
            let counts = summon_counts(level, |bound| {
                seen.push(bound);
                Some(bound - 1)
            });
            assert_eq!(counts, Some(maximum));
            assert_eq!(seen, expected);
            seen.clear();
        }
    }

    #[test]
    fn charged_enchantments_preserve_the_exact_marked_stack_and_extend_the_lease() {
        let data = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": ID, "count": 1,
            "components": {
                "minecraft:damage": 17,
                "minecraft:custom_data": {"Marked": 6201},
                "minecraft:enchantments": {"alexscaves:charting_call": 4,
                    "alexscaves:lasting_morale": 2, "alexscaves:taxing_bellow": 1}
            }
        }))
        .unwrap();
        let mut data: HashMap<String, Value> = fastnbt::from_bytes(&data).unwrap();
        let cfg = enchantments(&data);
        assert_eq!(cfg.charting, 4);
        assert!(cfg.taxing);
        assert_eq!(
            [0, 1, cfg.morale, 3].map(duration),
            [1200, 1600, 2000, 2400]
        );
        assert!(clear_taxing_wear(&mut data));
        assert!(!clear_taxing_wear(&mut data));
        let Some(Value::Compound(components)) = data.get("components") else {
            panic!("the physical component map should remain");
        };
        assert_eq!(components.get("minecraft:damage"), Some(&Value::Int(0)));
        assert_eq!(
            components["minecraft:custom_data"],
            fastnbt::nbt!({"Marked": 6201})
        );
        assert_eq!(enchantments(&data).morale, 2);
    }
}
