//! 2.0.2 Totem of Possession: a paid hand weapon aims a bound living mob.
use std::{collections::HashMap, num::NonZeroU32, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    abi::{ENTITY_ALIVE, ENTITY_IS_PLAYER, ENTITY_NON_LIVING},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_PLAYERS},
    entities::{self, EntitiesExtension, Entity},
    equipment,
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    mob_ai, mobs,
    player_transactions::{self, SlotEdit},
    stacks, tags,
};

use crate::{
    abyssal_waves::{read_uuid, uuid_words},
    discovery, mob_catalog, release_settings,
    weapon_enchantments::Levels,
};

pub(crate) const ID: &str = "alexscaves:totem_of_possession";
const RESISTS: &str = "alexscaves:resists_totem_of_possession";
const UUID_KEY: &str = "BoundEntityUUID";
const KIND_KEY: &str = "BoundEntityTag";
const CUE: &str = "alexscaves:totem_of_possession_use";
const SIGHTLESS: &str = "alexscaves:sightless";
const RAPID: &str = "alexscaves:rapid_possession";
const DURATION: NonZeroU32 = NonZeroU32::new(72_000).unwrap();
type Nbt = HashMap<String, Value>;
type Point = [f64; 3];

static ALLOW_PLAYERS: OnceLock<bool> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let _ = ALLOW_PLAYERS
        .get_or_init(|| discovery::startup_setting(release_settings::TOTEM_OF_POSSESSION_PLAYERS));
    content.require_extension(WorldExtension::ClipColliders)?;
    let entities = entities::require()?;
    for capability in [EntitiesExtension::Movement, EntitiesExtension::Carriers] {
        entities.require_extension(capability)?;
    }
    equipment::require()?.require_living_hands()?;
    equipment::require()?.require_successful_weapon_hit()?;
    player_transactions::require()?;
    mob_ai::require()?;
    mobs::require()?;
    stacks::require()?.require_damage()?;
    tags::require()?;
    effects::require()?.require_entity_sound()
}

fn players_enabled() -> bool {
    ALLOW_PLAYERS
        .get()
        .copied()
        .unwrap_or(release_settings::TOTEM_OF_POSSESSION_PLAYERS.default)
}

fn compound(value: &Value) -> Option<&Nbt> {
    if let Value::Compound(fields) = value {
        Some(fields)
    } else {
        None
    }
}

fn compound_mut<'a>(fields: &'a mut Nbt, key: &str) -> Option<&'a mut Nbt> {
    if let Value::Compound(nbt) = fields
        .entry(key.to_owned())
        .or_insert_with(|| Value::Compound(Nbt::new()))
    {
        Some(nbt)
    } else {
        None
    }
}

fn is_totem(archive: &Nbt) -> bool {
    matches!(archive.get("id"), Some(Value::String(id)) if id == ID)
}

fn bound(archive: &Nbt) -> Option<[u8; 16]> {
    let fields = compound(compound(archive.get("components")?)?.get("minecraft:custom_data")?)?;
    if let Some(Value::IntArray(words)) = fields.get(UUID_KEY) {
        read_uuid(words)
    } else {
        None
    }
}

fn bind(archive: &mut Nbt, target: Option<([u8; 16], &str)>) -> Option<()> {
    let fields = compound_mut(
        compound_mut(archive, "components")?,
        "minecraft:custom_data",
    )?;
    // Entity numeric IDs are not portable. The bound type is sufficient for
    // display identity; never put another player's inventory or NBT in an item.
    fields.remove("ControllingEntityID");
    if let Some((uuid, kind)) = target {
        fields.insert(UUID_KEY.into(), Value::IntArray(uuid_words(uuid)));
        fields.insert(KIND_KEY.into(), fastnbt::nbt!({"id": kind}));
    } else {
        fields.remove(UUID_KEY);
        fields.remove(KIND_KEY);
    }
    Some(())
}

fn eligible(mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_NON_LIVING == 0
        && (players_enabled() || mob.flags() & ENTITY_IS_PLAYER == 0)
        && tags::require().is_ok_and(|tags| {
            !tags.contains("entity_type", RESISTS, mob_catalog::logical_entity_id(mob))
        })
}

fn cue(world: World<'_>, player: Entity<'_>) {
    if let Ok(audio) = effects::require() {
        audio.play_entity_sound(world, player.id(), CUE, SOUND_PLAYERS, 1., 1.);
    }
}

pub(crate) fn bind_hit(world: World<'_>, player: Entity<'_>, target: Entity<'_>) {
    let (Ok(eq), Ok(mobs), Ok(inventory), Some(slot)) = (
        equipment::require(),
        mobs::require(),
        player_transactions::require(),
        player.player_selected_slot(),
    ) else {
        return;
    };
    if !eligible(target) {
        mobs.message(player, "This entity cannot be possessed.", true);
        return;
    }
    let (Some(before), Some(uuid)) = (eq.living_held_stack(player, true), mobs.uuid(target)) else {
        return;
    };
    let Ok(mut archive) = fastnbt::from_bytes::<Nbt>(&before) else {
        return;
    };
    if !is_totem(&archive)
        || bind(
            &mut archive,
            Some((uuid, mob_catalog::logical_entity_id(target))),
        )
        .is_none()
    {
        return;
    }
    let Ok(after) = fastnbt::to_bytes(&archive) else {
        return;
    };
    if inventory.compare(
        world,
        player,
        &[SlotEdit {
            slot,
            expected: &before,
            replacement: &after,
        }],
        None,
    ) {
        cue(world, player);
    }
}

fn looking(world: World<'_>, player: Entity<'_>, target: Entity<'_>) -> Option<(Point, Point)> {
    let pilot = player.view()?;
    let body = target.view()?;
    let origin = [
        pilot.position[0],
        pilot.position[1] + player.eye_height()?,
        pilot.position[2],
    ];
    let target_eye = [
        body.position[0],
        body.position[1] + target.eye_height()?,
        body.position[2],
    ];
    let (sy, cy) = f64::from(pilot.yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(pilot.pitch).to_radians().sin_cos();
    let aim = [-sy * cp, -sp, cy * cp];
    let offset: Point = std::array::from_fn(|i| target_eye[i] - origin[i]);
    let eye_dist = offset.iter().map(|x| x * x).sum::<f64>().sqrt();
    let distance = pilot
        .position
        .into_iter()
        .zip(body.position)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt();
    let dot = aim
        .into_iter()
        .zip(offset)
        .map(|(angle, axis)| angle * axis)
        .sum::<f64>();
    (dot > eye_dist - 5. * (1. + distance * 0.1)
        && world
            .clip_colliders(origin, target_eye)
            .is_some_and(|hit| !hit.hit))
    .then_some((origin, aim))
}

fn heading(player: Entity<'_>) -> Option<(Point, Point)> {
    let view = player.view()?;
    let [x, y, z] = view.position;
    let (sy, cy) = f64::from(view.yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(view.pitch).to_radians().sin_cos();
    Some(([x, y + player.eye_height()?, z], [-sy * cp, -sp, cy * cp]))
}

fn aim_at(
    world: World<'_>,
    player: Entity<'_>,
    target: Entity<'_>,
    origin: Point,
    direction: Point,
    range: f64,
) -> Option<Point> {
    let end = std::array::from_fn(|i| origin[i] + direction[i] * range);
    let stop = world.clip_colliders(origin, end)?.location.0;
    let hit = crate::dreadbow::nearest_projectile_target(
        world,
        player.id(),
        origin,
        stop,
        0.3,
        |other| other.id() != target.id() && other.is_pickable() == Some(true),
    );
    Some(hit.map_or(stop, |(fraction, _)| {
        std::array::from_fn(|i| origin[i] + (stop[i] - origin[i]) * fraction)
    }))
}

fn pursue_nearby(world: World<'_>, player: Entity<'_>, target: Entity<'_>) {
    let (Ok(es), Ok(mobs), Ok(ai), Some(body)) = (
        entities::require(),
        mobs::require(),
        mob_ai::require(),
        target.body(),
    ) else {
        return;
    };
    let min = body.min.map(|v| v - 3.);
    let max = body.max.map(|v| v + 3.);
    let vehicle = target.vehicle();
    for id in es.entities_in(world, min, max, target.id()) {
        if id == player.id() {
            continue;
        }
        es.with_entity(world, id, |other| {
            if other.flags() & (ENTITY_NON_LIVING | ENTITY_ALIVE) == ENTITY_ALIVE
                && other.is_pickable() == Some(true)
                && !mobs.allied(target, other)
                && !mobs.allied(other, target)
                && !(vehicle.is_some() && other.vehicle() == vehicle)
            {
                ai.set_target(world, target, Some(id));
            }
        });
    }
}

pub(crate) fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    let pass = if ctx.phase == ItemUseStagePhase::Tick {
        ItemUseControl::Stop
    } else {
        ItemUseControl::Pass
    };
    if matches!(
        ctx.phase,
        ItemUseStagePhase::Release | ItemUseStagePhase::Finish
    ) {
        return ItemUseControl::Handled;
    }
    let (Some(player), Some(before), Ok(mobs), Ok(es)) = (
        ctx.player,
        ctx.stack.read(),
        mobs::require(),
        entities::require(),
    ) else {
        return pass;
    };
    let Ok(mut archive) = fastnbt::from_bytes::<Nbt>(&before) else {
        return pass;
    };
    let Some(uuid) = bound(&archive) else {
        return pass;
    };
    let levels = Levels::from_stack(&archive);
    let sightless = levels.level(SIGHTLESS, 1) > 0;
    let speed = 1.25_f32 + 0.35_f32 * f32::from(levels.level(RAPID, u8::MAX));
    let world = ctx.world;
    let outcome = mobs
        .by_uuid(world, &uuid)
        .and_then(|id| {
            es.with_entity(world, id, |target| {
                if target.flags() & ENTITY_ALIVE == 0 {
                    return None;
                }
                // Player possession requires the original player-specific steering
                // and attack path; never substitute a Mob goal or charge for that case.
                if target.flags() & ENTITY_IS_PLAYER != 0 || !eligible(target) {
                    return Some(pass);
                }
                let Some((origin, direction)) = (if sightless {
                    heading(player)
                } else {
                    looking(world, player, target)
                }) else {
                    return Some(pass);
                };
                if ctx.phase == ItemUseStagePhase::Start {
                    cue(world, player);
                    return Some(ItemUseControl::Start(DURATION));
                }
                if !ctx.creative && elapsed.is_multiple_of(2) {
                    let worn = stacks::require()
                        .ok()
                        .and_then(|api| api.damage(&before, 1));
                    let Some(worn) = worn.filter(|worn| ctx.stack.write(worn)) else {
                        return Some(ItemUseControl::Stop);
                    };
                    if worn.is_empty() {
                        return Some(ItemUseControl::Stop);
                    }
                }
                let ramp = f32::from(elapsed.min(15) as u8) / 15.;
                if let (Ok(ai), Some(point)) = (
                    mob_ai::require(),
                    aim_at(
                        world,
                        player,
                        target,
                        origin,
                        direction,
                        32. * f64::from(ramp),
                    ),
                ) {
                    ai.walk_to(target, point, f64::from(speed * ramp));
                    pursue_nearby(world, player, target);
                }
                Some(ItemUseControl::Handled)
            })
        })
        .flatten();
    outcome.unwrap_or_else(|| {
        if bind(&mut archive, None).is_some()
            && let Ok(cleared) = fastnbt::to_bytes(&archive)
            && ctx.stack.write(&cleared)
            && ctx.phase == ItemUseStagePhase::Start
        {
            // A Pass discards local changes to the active hand. Clearing an
            // invalid binding consumes the interaction, never durability.
            ItemUseControl::Handled
        } else {
            pass
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_retains_the_exact_existing_item_and_clears_only_owned_fields() {
        let mut archive = fastnbt::from_bytes::<Nbt>(&fastnbt::to_bytes(&fastnbt::nbt!({
            "id": ID,
            "count": 1,
            "components": {"minecraft:damage": 7, "minecraft:custom_data":{"PaidTotem":81, "ControllingEntityID":34}}
        })).unwrap()).unwrap();
        let uuid = [44; 16];
        bind(&mut archive, Some((uuid, "minecraft:cow"))).unwrap();
        assert_eq!(bound(&archive), Some(uuid));
        assert_eq!(
            compound(&archive["components"]).unwrap()["minecraft:damage"],
            Value::Int(7)
        );
        bind(&mut archive, None).unwrap();
        assert!(bound(&archive).is_none());
        let fields =
            compound(&compound(&archive["components"]).unwrap()["minecraft:custom_data"]).unwrap();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields["PaidTotem"], Value::Int(81));
    }
}
