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
const ASTRAL: &str = "alexscaves:astral_transferring";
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
    player_transactions::require()?.require_item_use()?;
    mob_ai::require()?.require_idle_ticks()?;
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

// Share the ordinary pursuit eligibility with Astral's read-only candidate scan.
fn nearby_targets(
    world: World<'_>,
    player: Entity<'_>,
    target: Entity<'_>,
    mut visit: impl FnMut(Entity<'_>),
) {
    let (Ok(es), Ok(mobs), Some(body)) = (entities::require(), mobs::require(), target.body())
    else {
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
                visit(other);
            }
        });
    }
}

type Binding = ([u8; 16], &'static str);

#[derive(Default)]
struct Transfers {
    last: Option<Binding>,
    count: usize,
}

impl Transfers {
    fn record(&mut self, binding: Binding) {
        self.last = Some(binding);
        self.count += 1;
    }
}

fn astral_due(elapsed: u32, level: u8) -> bool {
    // Forge invokes onUseTick before decrementing the remaining duration.
    // The native Tick callback includes this tick in elapsed (Start is zero).
    level != 0
        && elapsed
            .checked_sub(1)
            .is_some_and(|used| used.is_multiple_of(4))
}

fn stronger(from: f32, other: f32) -> bool {
    from.is_finite() && other.is_finite() && from > 0. && other > from
}

fn find_transfers(
    world: World<'_>,
    player: Entity<'_>,
    target: Entity<'_>,
    current: [u8; 16],
) -> Transfers {
    let mut result = Transfers::default();
    let (Ok(ai), Ok(mobs)) = (mob_ai::require(), mobs::require()) else {
        return result;
    };
    // This existing read-only native accessor returns a value only for a Mob,
    // unlike a generic living target. Do not grant player steering.
    if ai.idle_ticks(target).is_none() {
        return result;
    }
    let Some((from, _)) = mobs.health(target) else {
        return result;
    };
    nearby_targets(world, player, target, |other| {
        if other.flags() & ENTITY_IS_PLAYER == 0
            && ai.idle_ticks(other).is_some()
            && eligible(other)
            && let Some((health, _)) = mobs.health(other)
            && stronger(from, health)
            && let Some(uuid) = mobs.uuid(other)
            && uuid != current
        {
            // The release visits the whole eligible list, rebinding to each
            // stronger target in turn. Keep the final target in native order.
            result.record((uuid, mob_catalog::logical_entity_id(other)));
        }
    });
    result
}

fn transferred_stack(stack: &[u8], current: [u8; 16], binding: Binding) -> Option<Vec<u8>> {
    let mut archive = fastnbt::from_bytes::<Nbt>(stack).ok()?;
    if !is_totem(&archive) || bound(&archive) != Some(current) || binding.0 == current {
        return None;
    }
    bind(&mut archive, Some(binding))?;
    fastnbt::to_bytes(&archive).ok()
}

struct Steering {
    origin: Point,
    direction: Point,
    speed: f32,
    astral: u8,
}

fn control_tick(
    ctx: &mut ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    target: Entity<'_>,
    before: &[u8],
    uuid: [u8; 16],
    elapsed: u32,
    steering: Steering,
) -> ItemUseControl {
    let mut worn = if !ctx.creative && elapsed.is_multiple_of(2) {
        let Some(worn) = stacks::require().ok().and_then(|api| api.damage(before, 1)) else {
            return ItemUseControl::Stop;
        };
        if worn.is_empty() {
            ctx.stack.write(&worn);
            return ItemUseControl::Stop;
        }
        Some(worn)
    } else {
        None
    };
    let transfer_due = astral_due(elapsed, steering.astral);
    // Keep ordinary wear before navigation. On an Astral window, defer only
    // the local hand write until the read-only observation selects a binding.
    if !transfer_due
        && let Some(paid) = worn.take()
        && !ctx.stack.write(&paid)
    {
        return ItemUseControl::Stop;
    }
    let ramp = f32::from(elapsed.min(15) as u8) / 15.;
    let world = ctx.world;
    let point = aim_at(
        world,
        player,
        target,
        steering.origin,
        steering.direction,
        32. * f64::from(ramp),
    );
    let transfers = if transfer_due && point.is_some() {
        find_transfers(world, player, target, uuid)
    } else {
        Transfers::default()
    };
    if let Some(binding) = transfers.last {
        let Some(replacement) = transferred_stack(worn.as_deref().unwrap_or(before), uuid, binding)
        else {
            return ItemUseControl::Stop;
        };
        let slot = if ctx.main_hand {
            player.player_selected_slot().filter(|slot| *slot < 9)
        } else {
            Some(40)
        };
        let (Some(slot), Ok(inventory)) = (slot, player_transactions::require()) else {
            return ItemUseControl::Stop;
        };
        // Commit the full original physical staged hand once, including any
        // ordinary wear, with no callback-stack mutation before the compare.
        // A refused compare neither rebinds the item nor plays a transfer cue.
        if !inventory.compare_item_use(
            world,
            player,
            &[SlotEdit {
                slot,
                expected: before,
                replacement: &replacement,
            }],
        ) {
            return ItemUseControl::Stop;
        }
    } else if let Some(paid) = worn
        && !ctx.stack.write(&paid)
    {
        return ItemUseControl::Stop;
    }
    if let (Ok(ai), Some(point)) = (mob_ai::require(), point) {
        ai.walk_to(target, point, f64::from(steering.speed * ramp));
        nearby_targets(world, player, target, |other| {
            ai.set_target(world, target, Some(other.id()));
        });
    }
    // All cues follow the single successful exact-hand commit. The old actor's
    // pursuit is unchanged for this callback; the next Tick reads the new UUID.
    for _ in 0..transfers.count {
        cue(world, player);
    }
    ItemUseControl::Handled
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
    let astral = levels.level(ASTRAL, 1);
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
                Some(control_tick(
                    ctx,
                    player,
                    target,
                    &before,
                    uuid,
                    elapsed,
                    Steering {
                        origin,
                        direction,
                        speed,
                        astral,
                    },
                ))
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
    fn astral_uses_released_pre_decrement_phase_and_strict_live_health() {
        let due: Vec<_> = (0..=13).filter(|&tick| astral_due(tick, 1)).collect();
        assert_eq!(due, vec![1, 5, 9, 13]);
        assert!((0..=13).all(|tick| !astral_due(tick, 0)));
        assert!(stronger(9., 10.));
        assert!(!stronger(10., 10.));
        assert!(!stronger(10., 9.));
        assert!(!stronger(0., 10.));
        assert!(!stronger(f32::NAN, 10.));
        assert!(!stronger(9., f32::INFINITY));
    }

    #[test]
    fn astral_rebind_preserves_paid_wear_and_other_components() {
        let current = [44; 16];
        let first = ([55; 16], "minecraft:pig");
        let last = ([66; 16], "minecraft:cow");
        let mut transfers = Transfers::default();
        transfers.record(first);
        transfers.record(last);
        assert_eq!(transfers.last, Some(last));
        assert_eq!(transfers.count, 2);
        let mut before = fastnbt::from_bytes::<Nbt>(
            &fastnbt::to_bytes(&fastnbt::nbt!({
                "id": ID, "count": 1,
                "components": {
                    "minecraft:damage": 8,
                    "minecraft:enchantments": {"alexscaves:astral_transferring": 1},
                    "minecraft:custom_data": {"PaidTotem": 81}
                }
            }))
            .unwrap(),
        )
        .unwrap();
        bind(&mut before, Some((current, "minecraft:sheep"))).unwrap();
        let data = compound_mut(
            compound_mut(&mut before, "components").unwrap(),
            "minecraft:custom_data",
        )
        .unwrap();
        data.insert("ControllingEntityID".into(), Value::Int(34));
        let raw = fastnbt::to_bytes(&before).unwrap();
        let updated = transferred_stack(&raw, current, last).unwrap();
        let after: Nbt = fastnbt::from_bytes(&updated).unwrap();
        let mut expected = before.clone();
        bind(&mut expected, Some(last)).unwrap();
        assert_eq!(after, expected);
        assert_eq!(bound(&after), Some(last.0));
        let components = compound(&after["components"]).unwrap();
        assert_eq!(components["minecraft:damage"], Value::Int(8));
        let data = compound(&components["minecraft:custom_data"]).unwrap();
        assert_eq!(data["PaidTotem"], Value::Int(81));
        assert_eq!(
            data["BoundEntityTag"],
            fastnbt::nbt!({"id": "minecraft:cow"})
        );
        assert!(!data.contains_key("ControllingEntityID"));
        assert_eq!(after["count"], Value::Int(1));
        assert_eq!(Levels::from_stack(&after).level(ASTRAL, 1), 1);
        assert!(transferred_stack(&raw, [99; 16], last).is_none());
        assert!(transferred_stack(&raw, current, (current, last.1)).is_none());
        let mut other_item = before;
        other_item.insert("id".into(), Value::String("minecraft:stick".into()));
        assert!(
            transferred_stack(&fastnbt::to_bytes(&other_item).unwrap(), current, last).is_none()
        );
    }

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
