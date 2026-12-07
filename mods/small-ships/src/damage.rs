//! Hull damage, rigging damage and wreck lifecycle from Small Ships 2.0.2.
use crate::{
    API, Interfaces, LIVE, SHIP_ACTION_LOCK,
    ammo::Ammo,
    audio, config, dockyard,
    ship::{SAIL_COLORS, Ship},
    supplies,
};
use moddedmc_api::{
    abi::{
        ENTITY_LIVING, ENTITY_PUSH_IGNORED, EntityChange, MultipartRegion, SET_MOTION,
        SOUND_BLOCKS, SOUND_NEUTRAL,
    },
    content::World,
    entities::{ENTITY_SNEAKING, Entity},
    interaction::{UseMob, UseResult},
    native_entity::{DamageEvent, PayloadEdit},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

// Sailable.java:104-110: applying the current dye is a no-op.
pub(crate) fn changed_sail_color(current: u8, item: &str) -> Option<u8> {
    let color = item.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    let index = SAIL_COLORS
        .iter()
        .position(|&candidate| candidate == color)? as u8;
    (index != current).then_some(index)
}

// Ship.java:1196-1198,1225-1238 and Sailable.java:104-111 gate dyeing
// on the interaction lock and changed color, not the sinking state.
fn sail_dye_color(ship: &Ship, item: &str) -> Option<u8> {
    if !ship.valid() {
        return None;
    }
    changed_sail_color(ship.sail_color, item)
}

// The actor-use callback already holds SHIP_ACTION_LOCK and checked the UUID
// and dockyard lock. Use the actual clicked hand, including the offhand.
pub(crate) fn dye_sail(api: &Interfaces, ctx: &UseMob<'_>, actor: Entity<'_>) -> UseResult {
    use fastnbt::Value;
    let Some(before_hand) = ctx.stack.read() else {
        return UseResult::Pass;
    };
    let Ok(mut stack) = fastnbt::from_bytes::<HashMap<String, Value>>(&before_hand) else {
        return UseResult::Pass;
    };
    let Some(Value::String(item)) = stack.get("id") else {
        return UseResult::Pass;
    };
    if changed_sail_color(u8::MAX, item).is_none() {
        return UseResult::Pass;
    }
    let Some(before_ship) = api.actors.data(actor) else {
        return UseResult::Pass;
    };
    let Ok(mut ship) = serde_json::from_slice::<Ship>(&before_ship) else {
        return UseResult::Pass;
    };
    let Some(color) = sail_dye_color(&ship, item) else {
        return UseResult::Pass;
    };
    let count = ctx.stack.count();
    if count == 0 {
        return UseResult::Pass;
    }
    ship.sail_color = color;
    let Ok(after_ship) = serde_json::to_vec(&ship) else {
        return UseResult::Fail;
    };
    let saved = if ctx.creative {
        api.actors.set_data(actor, &after_ship)
    } else {
        let after_hand = if count == 1 {
            Vec::new()
        } else {
            let Ok(count) = i32::try_from(count - 1) else {
                return UseResult::Fail;
            };
            stack.insert("count".into(), Value::Int(count));
            let Ok(bytes) = fastnbt::to_bytes(&stack) else {
                return UseResult::Fail;
            };
            bytes
        };
        crate::compare_actor_hand(ctx, &before_hand, &after_hand, &before_ship, &after_ship)
    };
    if !saved {
        return UseResult::Fail;
    }
    if let Some(view) = actor.view() {
        let [x, y, z] = view.position;
        api.effects.play_sound(
            ctx.world,
            [x, y + 4., z],
            "minecraft:block.wool.hit",
            SOUND_NEUTRAL,
            15.,
            1.5,
        );
    }
    UseResult::Success
}

#[derive(Clone, Copy)]
enum Repair {
    Hull,
    Sail,
}

impl Repair {
    fn apply(self, ship: &mut Ship, amount: f32) -> Option<()> {
        match self {
            Self::Hull => {
                let max = ship.saved_hull_max();
                let floor = max * (1. - 0.66_f32);
                let damage = ship.hull_damage.unwrap_or(max - ship.health);
                if damage <= floor {
                    return None;
                }
                let repaired = (damage - amount).max(floor);
                ship.hull_damage = Some(repaired);
                ship.health = max - repaired;
            }
            Self::Sail => {
                let limit = ship.max_sail_hp() * 0.33;
                if ship.sail_hp() >= limit {
                    return None;
                }
                ship.sail_health = Some((ship.sail_hp() + amount).min(limit));
            }
        }
        Some(())
    }
}

pub(crate) struct RepairRequest {
    player: i32,
    player_uuid: [u8; 16],
    creative: bool,
    repair: Repair,
    payment: [supplies::Debit; 2],
}

// Ship.java:1263-1335 and SailDamage.java:143-183 each use two materials.
// The host holds a staged hand during actor use, so commit at the next actor
// tick against the originally observed slots and the current hull state.
pub(crate) fn request_hand_repair(
    api: &Interfaces,
    ctx: &UseMob<'_>,
    actor: Entity<'_>,
) -> UseResult {
    let Some(player) = ctx.player else {
        return UseResult::Pass;
    };
    if api.mobs.game_mode(player) == Some(3) {
        return UseResult::Pass;
    }
    let (Some(selected), Some(player_uuid)) =
        (player.player_selected_slot(), api.mobs.uuid(player))
    else {
        return UseResult::Pass;
    };
    let slot = if ctx.main_hand {
        selected
    } else {
        supplies::OFFHAND
    };
    let main = supplies::Slot::read(player, selected);
    let offhand = (!ctx.main_hand)
        .then(|| supplies::Slot::read(player, slot))
        .flatten();
    let clicked = if slot == selected {
        main.as_ref()
    } else {
        offhand.as_ref()
    };
    let hull = main
        .as_ref()
        .filter(|stack| supplies::id(&stack.stack) == Some("minecraft:iron_nugget"));
    let sail = clicked.filter(|stack| {
        supplies::id(&stack.stack) == Some("minecraft:string")
            && ctx.stack.read().as_deref() == Some(stack.before.as_slice())
    });
    if hull.is_none() && sail.is_none() {
        return UseResult::Pass;
    }
    let Some(ship) = saved_ship(api, actor) else {
        return UseResult::Pass;
    };
    let Some((repair, primary, secondary)) = [(Repair::Hull, hull), (Repair::Sail, sail)]
        .into_iter()
        .find_map(|(repair, primary)| {
            let primary = primary?;
            let mut trial = ship.clone();
            repair.apply(&mut trial, 5.)?;
            let secondary = (0..36)
                .chain(std::iter::once(supplies::OFFHAND))
                .filter(|&slot| slot != primary.index)
                .filter_map(|slot| supplies::Slot::read(player, slot))
                .find(|slot| match repair {
                    Repair::Hull => {
                        api.stacks.in_tag(&slot.before, "minecraft:planks") == Some(true)
                    }
                    Repair::Sail => supplies::id(&slot.stack) == Some("minecraft:iron_nugget"),
                })?;
            Some((repair, primary, secondary))
        })
    else {
        return UseResult::Pass;
    };
    let (Some(first), Some(second)) = (primary.clone().debit(1), secondary.debit(1)) else {
        return UseResult::Fail;
    };
    let mut live = LIVE.lock().unwrap();
    let Some(entry) = live.get_mut(&actor.id()) else {
        return UseResult::Fail;
    };
    if entry.repair.is_some() {
        return UseResult::Fail;
    }
    entry.repair = Some(RepairRequest {
        player: player.id(),
        player_uuid,
        creative: ctx.creative,
        repair,
        payment: [first, second],
    });
    UseResult::Success
}

pub(crate) fn finish_hand_repair(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    uuid: [u8; 16],
) {
    let request = LIVE
        .lock()
        .unwrap()
        .get_mut(&actor.id())
        .filter(|entry| entry.uuid == uuid)
        .and_then(|entry| entry.repair.take());
    let Some(request) = request else { return };
    if dockyard::working(world, actor) {
        return;
    }
    api.entities.with_entity(world, request.player, |player| {
        let Some(mode) = api.mobs.game_mode(player) else {
            return;
        };
        if api.mobs.uuid(player) != Some(request.player_uuid)
            || mode == 3
            || (mode == 1) != request.creative
        {
            return;
        }
        let (Some(hull), Some(rider), Some(before)) =
            (actor.view(), player.view(), api.actors.data(actor))
        else {
            return;
        };
        let distance_squared: f64 = hull
            .position
            .iter()
            .zip(rider.position)
            .map(|(a, b)| (a - b).powi(2))
            .sum();
        if !distance_squared.is_finite() || distance_squared > 64. {
            return;
        }
        let Ok(mut ship) = serde_json::from_slice::<Ship>(&before) else {
            return;
        };
        if !ship.valid()
            || ship.removal.is_some()
            || request
                .repair
                .apply(&mut ship, rand::random_range(5..10) as f32)
                .is_none()
        {
            return;
        }
        let Ok(after) = serde_json::to_vec(&ship) else {
            return;
        };
        let edits = request.payment.each_ref().map(supplies::Debit::edit);
        if !api.transactions.compare(
            world,
            actor,
            uuid,
            (!request.creative).then_some(player),
            if request.creative { &[] } else { &edits },
            Some(PayloadEdit {
                expected: &before,
                replacement: &after,
            }),
            &[],
        ) {
            return;
        }
        if let Some(live) = LIVE.lock().unwrap().get_mut(&actor.id()) {
            live.health = ship.health.max(0.);
        }
        let [x, y, z] = hull.position;
        match request.repair {
            Repair::Hull => {
                for (height, sound) in [
                    (1., "minecraft:block.wood.hit"),
                    (2., "minecraft:block.wood.place"),
                ] {
                    api.effects.play_sound(
                        world,
                        [x, y + height, z],
                        sound,
                        SOUND_BLOCKS,
                        1.,
                        rand::random_range(0.9..1.1),
                    );
                }
            }
            Repair::Sail => {
                api.effects.play_sound(
                    world,
                    [x, y + 4., z],
                    "minecraft:block.wool.place",
                    SOUND_NEUTRAL,
                    6.,
                    1.2,
                );
            }
        }
    });
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wreck {
    #[default]
    Afloat,
    Sinking {
        animation: u8,
        ticks: u16,
    },
    Sunken {
        animation: u8,
    },
}

impl Wreck {
    pub fn afloat(self) -> bool {
        self == Self::Afloat
    }

    pub fn sunken(self) -> bool {
        matches!(self, Self::Sunken { .. })
    }

    // SinkingAnimation.java:34-113,152-173,190-197; Ship.java:1664-1669.
    // Pitch, roll and yaw in degrees; a wreck retains its final pose.
    pub fn sinking_angles(self) -> [f32; 3] {
        let (animation, progress) = match self {
            Self::Afloat => return [0.; 3],
            Self::Sinking { animation, ticks } => {
                (animation, f32::from(ticks) / f32::from(duration(animation)))
            }
            Self::Sunken { animation } => (animation, 1.),
        };
        let p = progress.clamp(0., 1.);
        let wave = (p * std::f32::consts::PI).sin();
        match animation {
            0 => [-36. * p * p, 6. * wave, 0.],
            1 => [36. * p * p, -5. * wave, 0.],
            2 => {
                let t = (p / 0.9).min(1.);
                [7. * wave, 52. * t * t * (3. - 2. * t), 0.]
            }
            _ => {
                let wave = (p * std::f32::consts::TAU).sin();
                [
                    3.5 * wave,
                    4. * wave,
                    20. * (p * std::f32::consts::FRAC_PI_2).sin(),
                ]
            }
        }
    }

    pub fn valid(self) -> bool {
        match self {
            Self::Afloat => true,
            Self::Sinking { animation, ticks } => animation < 4 && ticks < duration(animation),
            Self::Sunken { animation } => animation < 4,
        }
    }

    // Ship.java:1610-1618 emits on even ticks after advancing the clock.
    // Use the release's base entity width, not the multipart hull footprint.
    fn sinking_particle_spread(self, kind: usize) -> Option<f64> {
        match self {
            Self::Sinking { ticks, .. } if !ticks.is_multiple_of(2) => {
                Some(base_entity_width(kind)? * 0.6)
            }
            _ => None,
        }
    }

    // SinkingAnimation#getSinkSpeed: each variant uses a quadratic descent.
    pub fn descend(&mut self) -> Option<(f64, bool)> {
        let Self::Sinking { animation, ticks } = *self else {
            return None;
        };
        let progress = f32::from(ticks) / f32::from(duration(animation));
        let max_speed = [0.050_f32, 0.050, 0.055, 0.040][usize::from(animation)];
        let speed = 0.003 + progress * progress * (max_speed - 0.003);
        let finished = ticks + 1 >= duration(animation);
        *self = if finished {
            Self::Sunken { animation }
        } else {
            Self::Sinking {
                animation,
                ticks: ticks + 1,
            }
        };
        Some((f64::from(speed), finished))
    }
}

fn duration(animation: u8) -> u16 {
    [260, 260, 240, 300][usize::from(animation)]
}

fn base_entity_width(kind: usize) -> Option<f64> {
    match kind {
        0 | 3 => Some(1.),
        1 | 2 | 4 | 5 | 6 => Some(3.5),
        _ => None,
    }
}

// Ship.java:422-435: the active service claim emits five crit particles
// before the sinking/sunken state branches.
fn dockyard_particle_spread(ship: &Ship, tick: i64, working: bool) -> Option<f64> {
    if working && tick.rem_euclid(10) == 0 {
        Some(base_entity_width(ship.kind)? * 0.5)
    } else {
        None
    }
}

pub fn dockyard_particles(api: &Interfaces, world: World<'_>, actor: Entity<'_>, ship: &Ship) {
    let Some(tick) = world.game_time() else {
        return;
    };
    if tick.rem_euclid(10) != 0 {
        return;
    }
    let Some(spread) = dockyard_particle_spread(
        ship,
        tick,
        crate::dockyard::has_active_service(world, actor),
    ) else {
        return;
    };
    if let Some(view) = actor.view() {
        let [x, y, z] = view.position;
        api.effects.particles(
            world,
            "minecraft:crit",
            [x, y + 1.5, z],
            [spread, 0.6, spread],
            0.01,
            5,
        );
    }
}

fn expired(ticks: u32, minutes: f64) -> bool {
    f64::from(ticks) > minutes * 20. * 60.
}

#[derive(Debug, PartialEq, Eq)]
enum HullResult {
    Damaged,
    StartedSinking,
    BreakWreck,
}

fn hull_hit(ship: &mut Ship, amount: f32, sunken_ticks: u32, animation: u8) -> Option<HullResult> {
    if !amount.is_finite() || amount < 0. {
        return None;
    }
    let max = ship.saved_hull_max();
    let damage = ship.hull_damage.unwrap_or(max - ship.health) + amount;
    if !damage.is_finite() {
        return None;
    }
    ship.hull_damage = Some(damage);
    ship.health = max - damage;
    if damage > max {
        if ship.wreck.sunken() && sunken_ticks > 200 {
            return Some(HullResult::BreakWreck);
        }
        if ship.wreck.afloat() {
            ship.wreck = Wreck::Sinking {
                animation,
                ticks: 0,
            };
            ship.speed = 0.;
            ship.rudder = 0.;
            ship.sail = 0;
            return Some(HullResult::StartedSinking);
        }
    }
    Some(HullResult::Damaged)
}

// Fore, vertical, lateral, width, height. Each original mast (not each
// split hitbox entity) contributes 100 canvas HP.
pub(crate) fn mast_parts(kind: usize) -> &'static [[f64; 5]] {
    match kind {
        0 => &[[0., 0., 0., 0.3, 9.]],
        1 => &[[2.1, 0., 0., 0.3, 10.5], [-1.4, 0., 0., 0.3, 11.7]],
        2 => &[[-0.275, 0., 0., 0.3, 8.5]],
        3 => &[[2.2, 0., 0., 0.3, 8.5], [-2.3, 0., 0., 0.3, 9.5]],
        4 => &[[-0.1, 0., 0., 0.3, 9.]],
        5 => &[[2.2, 0., 0., 0.3, 10.75], [-2., 0., 0., 0.3, 9.5]],
        6 => &[
            [4.2, 0., 0., 0.3, 12.8],
            [-0.2, 0., 0., 0.3, 15.25],
            [-4.6, 0., 0., 0.3, 11.],
        ],
        _ => &[],
    }
}

pub fn sail_max_health(kind: usize) -> f32 {
    100. * mast_parts(kind).len().max(1) as f32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SailCondition {
    Intact,
    Torn,
    Destroyed,
}

pub fn sail_condition(ship: &Ship) -> SailCondition {
    if ship.sail_hp() <= 0. {
        SailCondition::Destroyed
    } else if ship.sail_hp() <= ship.max_sail_hp() * 0.5 {
        SailCondition::Torn
    } else {
        SailCondition::Intact
    }
}

pub fn sail_speed_factor(ship: &Ship, enabled: bool) -> f64 {
    if !enabled {
        return 1.;
    }
    match sail_condition(ship) {
        SailCondition::Intact => 1.,
        SailCondition::Torn => 0.75,
        SailCondition::Destroyed => 0.,
    }
}

// Cannon shots explicitly target canvas even when it is already shredded.
// Ordinary mast damage instead falls through to Ship#hurt in that case.
fn sail_hit(ship: &mut Ship, amount: f32, enabled: bool) -> bool {
    if !enabled || !amount.is_finite() || amount <= 0. {
        return false;
    }
    let before = sail_condition(ship);
    ship.sail_health = Some((ship.sail_hp() - amount).max(0.));
    before != sail_condition(ship)
}

fn regions(ship: &Ship, yaw: f32) -> Vec<MultipartRegion> {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    ship.hull_parts()
        .iter()
        .chain(ship.mast_parts())
        .map(|&[fore, vertical, lateral, width, height]| {
            let x = -fore * sin - lateral * cos;
            let z = fore * cos - lateral * sin;
            let half = width / 2.;
            MultipartRegion {
                min: [x - half, vertical, z - half],
                max: [x + half, vertical + height, z + half],
                damage_multiplier: 1.,
            }
        })
        .collect()
}

fn is_mast(ship: &Ship, region: Option<usize>) -> bool {
    let hull = ship.hull_parts().len();
    region.is_some_and(|i| (hull..hull + ship.mast_parts().len()).contains(&i))
}

/// Ordinary part damage reaches the canvas only while sail damage is enabled
/// and the ship has canvas left; otherwise the parent hull handles the hit.
fn native_sail_hit(ship: &Ship, region: Option<usize>, enabled: bool) -> bool {
    enabled && ship.sail_hp() > 0. && is_mast(ship, region)
}

pub fn publish_regions(api: &Interfaces, actor: Entity<'_>, ship: &Ship) {
    api.mobs
        .set_multipart_regions(actor, &regions(ship, ship.yaw));
}

fn cannon_damage(ammo: Ammo, roll: u32, mast: bool) -> f32 {
    // AbstractCannonBall rolls 10..19 before both ammunition factors.
    let (damage, hull, sail) = match ammo {
        Ammo::Ball => (1.5, 1.5, 0.33),
        Ammo::Chain => (1., 0.33, 1.),
        Ammo::Grape => (0.5, 0.25, 0.75),
    };
    (roll as f32 * damage) * if mast { sail } else { hull }
}

fn is_crew(api: &Interfaces, world: World<'_>, actor: Entity<'_>, owner: Entity<'_>) -> bool {
    let mut parent = owner.vehicle();
    let mut visited = HashSet::new();
    while let Some(id) = parent {
        if id == actor.id() {
            return true;
        }
        if !visited.insert(id) {
            break;
        }
        parent = api
            .entities
            .with_entity(world, id, |e| e.vehicle())
            .flatten();
    }
    false
}

fn collision_motion(speed: f64, hull_motion: [f64; 3], offset: [f64; 2]) -> [f64; 3] {
    let [x, z] = offset;
    let distance_squared = (x * x + z * z).max(0.1);
    let push = (1. + speed * 1.1) / distance_squared;
    [
        hull_motion[0] + x * push,
        hull_motion[1],
        hull_motion[2] + z * push,
    ]
}

fn collision_damage(speed: f64, modifier: f64) -> f32 {
    if speed > f64::from(0.1_f32) {
        (speed * modifier) as f32
    } else {
        0.
    }
}

/// Ship.java:2381-2434. The knockback setting gates both the push and
/// collision damage; only forward motion above the damage threshold hurts.
pub(crate) fn cruising_collision(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &Ship,
    driver: Option<i32>,
    hull_motion: [f64; 3],
) {
    let config = config::get();
    if !config.ship_general_collision_knock_back || ship.speed.abs() <= f64::from(0.085_f32) {
        return;
    }
    let Some(body) = actor.body() else {
        return;
    };
    let min = [body.min[0] - 2.25, body.min[1] - 3.25, body.min[2] - 2.25];
    let max = [body.max[0] + 2.25, body.max[1] - 0.75, body.max[2] + 2.25];
    for target in api
        .entities
        .entities_matching(world, min, max, actor.id(), ENTITY_PUSH_IGNORED)
    {
        api.entities.with_entity(world, target, |entity| {
            let Some(target_view) = entity.view() else {
                return;
            };
            if target_view.kind & ENTITY_LIVING == 0
                || is_crew(api, world, actor, entity)
                || api.effects.teams_allow_collision(actor, entity) == Some(false)
            {
                return;
            }
            let motion = collision_motion(
                ship.speed,
                hull_motion,
                [
                    target_view.position[0] - (body.min[0] + body.max[0]) * 0.5,
                    target_view.position[2] - (body.min[2] + body.max[2]) * 0.5,
                ],
            );
            entity.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..Default::default()
            });
            let amount = collision_damage(ship.speed, config.ship_general_collision_damage);
            if let Some(driver) = driver
                && amount > 0.
                && crate::living_hit_allowed(
                    api.effects.teams_allow_damage(world, driver, target),
                    entity.as_player().is_some(),
                    || api.effects.can_harm_player(world, driver, target),
                )
            {
                entity.hurt_by(driver, "minecraft:mob_attack", amount);
            }
        });
    }
}

fn play_hit(
    api: &Interfaces,
    world: World<'_>,
    position: [f64; 3],
    mast: bool,
    volume: f32,
    pitch: f32,
) {
    api.effects.play_sound(
        world,
        position,
        audio::damage_sound(mast),
        SOUND_NEUTRAL,
        volume,
        pitch,
    );
}

fn saved_ship(api: &Interfaces, actor: Entity<'_>) -> Option<Ship> {
    let uuid = api.mobs.uuid(actor)?;
    if !LIVE
        .lock()
        .unwrap()
        .get(&actor.id())
        .is_some_and(|l| l.uuid == uuid)
    {
        return None;
    }
    api.actors
        .data(actor)
        .and_then(|bytes| serde_json::from_slice::<Ship>(&bytes).ok())
        .filter(Ship::valid)
}

fn save(api: &Interfaces, actor: Entity<'_>, ship: &Ship) -> bool {
    if !serde_json::to_vec(ship).is_ok_and(|bytes| api.actors.set_data(actor, &bytes)) {
        return false;
    }
    if let Some(live) = LIVE.lock().unwrap().get_mut(&actor.id()) {
        live.health = ship.health.max(0.);
        live.wreck = ship.wreck;
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Removal {
    Wreck,
    CreativeDiscard,
}

pub(crate) fn remove_hull(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &Ship,
) -> bool {
    let Some(removal) = ship.removal else {
        return false;
    };
    let Some(payload) = api.actors.data(actor) else {
        return false;
    };
    // The checkpoint owns the root only. Release persistent riders through
    // their separate journal so the root's removal never destroys them.
    for id in api.mobs.passengers(actor) {
        let released = api.entities.with_entity(world, id, |passenger| {
            if passenger.as_player().is_some() {
                passenger.stop_riding()
            } else {
                api.actors.dismount_persistent(world, actor, id, &payload)
            }
        });
        if released != Some(true) {
            return false;
        }
    }
    let drops = removal == Removal::Wreck
        && api.mobs.boolean_gamerule(world, "minecraft:entity_drops") == Some(true);
    if let Some(live) = LIVE.lock().unwrap().get_mut(&actor.id()) {
        live.discard_without_drops = true;
    }
    let removed = dockyard::discard_hull(world, actor, &payload, drops).unwrap_or(false);
    if !removed && let Some(live) = LIVE.lock().unwrap().get_mut(&actor.id()) {
        live.discard_without_drops = false;
    }
    removed
}

fn apply_hull_hit(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &mut Ship,
    owner: Option<Entity<'_>>,
    amount: f32,
    projectile: bool,
) -> bool {
    if ship.removal.is_some() || owner.is_some_and(|owner| is_crew(api, world, actor, owner)) {
        return false;
    }
    let Some(view) = actor.view() else {
        return false;
    };
    let ticks = LIVE
        .lock()
        .unwrap()
        .get(&actor.id())
        .map_or(0, |l| l.sunken_ticks);
    let reduced = amount * crate::shields::damage_factor(actor, ship.kind);
    let Some(outcome) = hull_hit(ship, reduced, ticks, rand::random_range(0..4)) else {
        return false;
    };
    ship.removal = if outcome == HullResult::BreakWreck {
        Some(Removal::Wreck)
    } else if owner.is_some_and(|owner| {
        api.mobs.game_mode(owner) == Some(1) && owner.flags() & ENTITY_SNEAKING != 0
    }) {
        // Ship.java:2361?2363 bypasses destruction drops.
        Some(Removal::CreativeDiscard)
    } else {
        None
    };
    if !save(api, actor, ship) {
        return false;
    }
    api.effects.emit_game_event(
        world,
        "minecraft:entity_damage",
        view.position,
        owner.map(|e| e.id()),
    );
    let [x, y, z] = view.position;
    if amount > 10. && !projectile {
        play_hit(
            api,
            world,
            [x, y + 4., z],
            false,
            3.3,
            rand::random_range(0.8..1.2),
        );
    }
    if outcome == HullResult::StartedSinking {
        play_hit(api, world, [x, y + 1., z], false, 4., 0.6);
    }
    true
}

fn impact_kmh(speed: f64) -> f32 {
    (speed.abs() as f32 * 20. * 60. * 60.) / 1000.
}

pub(crate) fn take_ram_impulse(id: i32) -> [f64; 2] {
    let mut live = LIVE.lock().unwrap();
    let Some(live) = live.get_mut(&id) else {
        return [0.; 2];
    };
    let impulse = live.ram_impulse;
    live.ram_impulse = impulse.map(|v| if v.abs() < 0.001 { 0. } else { v * 0.9 });
    impulse
}

fn mass(ship: &Ship) -> f64 {
    ship.hull_parts()
        .iter()
        .map(|part| part[3].powi(2) * part[4])
        .sum::<f64>()
        .max(1.)
}

fn drive(ship: &Ship) -> [f64; 2] {
    let (sin, cos) = f64::from(ship.yaw).to_radians().sin_cos();
    [-sin * ship.speed, cos * ship.speed]
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

#[derive(Debug)]
struct Ram {
    shares: [f64; 2],
    drive_into: [f64; 2],
    normal: [f64; 2],
    closing: f64,
    hit: f32,
}

fn ram_plan(a: &Ship, b: &Ship, offset: [f64; 2], impulses: [[f64; 2]; 2]) -> Option<Ram> {
    let length = dot(offset, offset).sqrt();
    if length < 0.01 {
        return None;
    }
    let normal = offset.map(|v| v / length);
    let drives = [drive(a), drive(b)];
    let closing = dot(
        std::array::from_fn(|i| drives[0][i] + impulses[0][i] - drives[1][i] - impulses[1][i]),
        normal,
    );
    let kmh = closing * 72.;
    if kmh < 20. || !kmh.is_finite() {
        return None;
    }
    let masses = [mass(a), mass(b)];
    let total = masses.iter().sum::<f64>();
    let shares = [2. * masses[1] / total, 2. * masses[0] / total];
    let into = |ship: &Ship, velocity: [f64; 2], direction: [f64; 2]| {
        if ship.speed == 0. {
            0.
        } else {
            (dot(velocity, direction) / ship.speed.abs()).clamp(0., 1.)
        }
    };
    Some(Ram {
        shares,
        drive_into: [
            into(a, drives[0], normal),
            into(b, drives[1], normal.map(|v| -v)),
        ],
        normal,
        closing,
        hit: (7. + (kmh - 20.) * 2.) as f32,
    })
}

fn ram_damage(plan: &Ram, index: usize, kind: usize, other_kind: usize) -> (f32, f32) {
    let share = plan.hit * plan.shares[index] as f32;
    let ramming = plan.drive_into[index] > 0.;
    let other_ramming = plan.drive_into[1 - index] > 0.;
    let immune = kind == 2 && ramming;
    let factor = if other_kind == 2 && other_ramming {
        1.75
    } else {
        1.
    };
    if immune {
        (0., 0.)
    } else {
        (share * factor, share * 0.15)
    }
}

fn damp_ram(ship: &mut Ship, amount: f64) {
    if amount > 0. {
        ship.speed *= 1. - amount;
        ship.rudder = 0.;
    }
}

fn ram_crew(api: &Interfaces, world: World<'_>, actor: Entity<'_>, damage: f32) {
    if damage >= 1. {
        for id in api.mobs.passengers(actor) {
            api.entities.with_entity(world, id, |passenger| {
                passenger.hurt("minecraft:fly_into_wall", damage);
            });
        }
    }
}

pub(crate) fn ram_ship(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &mut Ship,
    position: [f64; 3],
    impulse: [f64; 2],
    target: &crate::placement::Vessel,
) {
    if ship.speed.abs() * 72. < 10. || !ship.wreck.afloat() {
        return;
    }
    let ready = LIVE.lock().unwrap().get(&actor.id()).is_some_and(|live| {
        live.ram_rearm_pos.is_none_or(|p| {
            p.into_iter()
                .zip(position)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                >= 100.
        })
    });
    if !ready {
        return;
    }
    api.entities.with_entity(world, target.id, |other| {
        if api.mobs.uuid(other) != target.uuid || dockyard::working(world, other) {
            return;
        }
        let Some(other_pos) = other.view().map(|view| view.position) else {
            return;
        };
        let Some(mut other_ship) = saved_ship(api, other).filter(|ship| ship.wreck.afloat()) else {
            return;
        };
        let Some(other_impulse) = LIVE
            .lock()
            .unwrap()
            .get(&target.id)
            .map(|live| live.ram_impulse)
        else {
            return;
        };
        let Some(plan) = ram_plan(
            ship,
            &other_ship,
            [other_pos[0] - position[0], other_pos[2] - position[2]],
            [impulse, other_impulse],
        ) else {
            return;
        };
        let (own_hull, own_crew) = ram_damage(&plan, 0, ship.kind, other_ship.kind);
        let (other_hull, other_crew) = ram_damage(&plan, 1, other_ship.kind, ship.kind);
        damp_ram(&mut other_ship, plan.drive_into[1]);
        if !save(api, other, &other_ship) {
            return;
        }
        damp_ram(ship, plan.drive_into[0]);
        {
            let mut live = LIVE.lock().unwrap();
            for (index, id, at) in [(0, actor.id(), position), (1, target.id, other_pos)] {
                if let Some(live) = live.get_mut(&id) {
                    live.ram_rearm_pos = Some(at);
                    if plan.drive_into[index] == 0. {
                        let shove = (plan.closing * plan.shares[index]).min(2.5)
                            * if index == 0 { -1. } else { 1. };
                        for (value, direction) in live.ram_impulse.iter_mut().zip(plan.normal) {
                            *value += direction * shove;
                        }
                    }
                }
            }
        }
        if own_hull >= 1. {
            apply_hull_hit(api, world, actor, ship, None, own_hull, false);
        }
        if other_hull >= 1. {
            apply_hull_hit(api, world, other, &mut other_ship, None, other_hull, false);
        }
        ram_crew(api, world, actor, own_crew);
        ram_crew(api, world, other, other_crew);
        play_hit(
            api,
            world,
            [position[0], position[1] + 1., position[2]],
            false,
            2.,
            0.6,
        );
    });
}

// Ship.java:223-225,2419-2424: quiet below 4 km/h, full volume at 15.
fn collision_volume(speed: f64, max_volume: f32) -> Option<f32> {
    let kmh = impact_kmh(speed);
    (kmh >= 4.).then(|| max_volume * (kmh / 15.).clamp(0., 1.))
}

// Ship.java:1984-1988,2112-2120,2216-2229; Kalkuel.java:74-75.
fn grounding_damage(speed: f64, position: [f64; 3], rearm: Option<[f64; 3]>) -> Option<f32> {
    let kmh = impact_kmh(speed);
    if kmh < 16.
        || rearm.is_some_and(|last| {
            position
                .into_iter()
                .zip(last)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                < 100.
        })
    {
        return None;
    }
    Some(7. + (kmh - 16.) * 2.)
}

// The galley's reinforced bow and crew are immune to their own ram.
fn grounding_shares(kind: usize, damage: f32) -> (f32, f32) {
    if kind == 2 {
        (0., 0.)
    } else {
        (damage, damage * 0.15)
    }
}

pub fn grounding_hit(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &mut Ship,
    speed: f64,
    position: [f64; 3],
) {
    let [x, y, z] = position;
    let sound_position = [x, y + 1., z];
    if let Some(volume) = collision_volume(speed, 1.6) {
        play_hit(
            api,
            world,
            sound_position,
            false,
            volume,
            rand::random_range(0.6..0.8),
        );
    }
    let rearm = {
        let live = LIVE.lock().unwrap();
        let Some(live) = live.get(&actor.id()) else {
            return;
        };
        live.ram_rearm_pos
    };
    let Some(damage) = grounding_damage(speed, position, rearm) else {
        return;
    };
    let (hull, crew) = grounding_shares(ship.kind, damage);
    if hull >= 1. {
        let mut damaged = ship.clone();
        if !apply_hull_hit(api, world, actor, &mut damaged, None, hull, false) {
            return;
        }
        *ship = damaged;
    }
    if let Some(live) = LIVE.lock().unwrap().get_mut(&actor.id()) {
        live.ram_rearm_pos = Some(position);
    }
    if crew >= 1. {
        for id in api.mobs.passengers(actor) {
            api.entities.with_entity(world, id, |passenger| {
                passenger.hurt("minecraft:fly_into_wall", crew);
            });
        }
    }
    if let Some(volume) = collision_volume(speed, 2.) {
        play_hit(api, world, sound_position, false, volume, 0.6);
    }
}

// Ship.java:2345-2349 excludes damage tagged IS_PROJECTILE from the heavy
// hull hit cue. When the tag registry is unavailable, use the target's
// vanilla projectile types and the indirect-source fallback.
fn projectile_damage(key: Option<&str>, indirect: bool) -> bool {
    match key.and_then(|key| key.strip_prefix("minecraft:")) {
        Some(
            "arrow"
            | "trident"
            | "mob_projectile"
            | "unattributed_fireball"
            | "fireball"
            | "wither_skull"
            | "thrown"
            | "wind_charge",
        ) => true,
        Some(_) => false,
        None => indirect,
    }
}

pub fn native_hit(event: DamageEvent<'_>) -> bool {
    let Some(api) = API.get() else { return false };
    if crate::ground_cannon::known(event.actor.id()) {
        return crate::ground_cannon::hit(api, event);
    }

    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some(mut ship) = saved_ship(api, event.actor) else {
        return false;
    };
    if event
        .cause
        .is_some_and(|owner| is_crew(api, event.world, event.actor, owner))
    {
        return false;
    }
    if native_sail_hit(&ship, event.region, config::get().sail_damage_enable) {
        let changed = sail_hit(&mut ship, event.amount, true);
        if !save(api, event.actor, &ship) {
            return false;
        }
        if changed && let Some(view) = event.actor.view() {
            let [x, y, z] = view.position;
            play_hit(
                api,
                event.world,
                [x, y + 4., z],
                true,
                3.,
                rand::random_range(0.9..1.1),
            );
        }
        return true;
    }
    let indirect = event
        .source
        .is_some_and(|source| event.cause.is_some_and(|cause| source.id() != cause.id()));
    let projectile = event
        .registry_key
        .and_then(|key| {
            api.tags
                .values("damage_type", "minecraft:is_projectile")
                .map(|ids| ids.iter().any(|id| id == key))
        })
        .unwrap_or_else(|| projectile_damage(event.registry_key, indirect));
    apply_hull_hit(
        api,
        event.world,
        event.actor,
        &mut ship,
        event.cause,
        event.amount,
        projectile,
    )
}

// Ship.java:734-740,760-770 and AbstractCannonBall.java:269-273:
// only an eligible helmsman protects a ship against allied cannon fire.
fn impact_helm(
    wreck: Wreck,
    working: bool,
    seated_helm: impl FnOnce() -> Option<i32>,
) -> Option<i32> {
    if wreck.afloat() && !working {
        seated_helm()
    } else {
        None
    }
}

pub fn cannon_hit(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    owner: Entity<'_>,
    ammo: Ammo,
    region: Option<usize>,
    position: [f64; 3],
) {
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some(mut ship) = saved_ship(api, actor) else {
        return;
    };
    if is_crew(api, world, actor, owner) {
        return;
    }
    if let Some(helm) = impact_helm(ship.wreck, crate::dockyard::working(world, actor), || {
        crate::current_seats(api, world, actor).and_then(|(_, driver)| driver)
    }) && !api.effects.teams_allow_damage(world, owner.id(), helm)
    {
        return;
    }
    let mast = is_mast(&ship, region);
    let amount = cannon_damage(ammo, rand::random_range(10..20), mast);
    if mast {
        let changed = sail_hit(&mut ship, amount, config::get().sail_damage_enable);
        if !save(api, actor, &ship) {
            return;
        }
        if changed && let Some(view) = actor.view() {
            let [x, y, z] = view.position;
            play_hit(
                api,
                world,
                [x, y + 4., z],
                true,
                3.,
                rand::random_range(0.9..1.1),
            );
        }
    } else {
        apply_hull_hit(api, world, actor, &mut ship, Some(owner), amount, true);
    }
    play_hit(
        api,
        world,
        position,
        mast,
        3.3,
        rand::random_range(0.8..1.2),
    );
}

fn fire_step(ticks: u16, lava: bool, wet: bool) -> (u16, f32) {
    // Entity.baseTick: lava ignites for 15 seconds and deals four points
    // each tick. The residual fire ticks on whole seconds outside lava.
    if lava {
        return (300, 4.);
    }
    let amount = if ticks != 0 && ticks.is_multiple_of(20) {
        1.
    } else {
        0.
    };
    (if wet { 0 } else { ticks.saturating_sub(1) }, amount)
}

pub(crate) fn tick_fire(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &mut Ship,
    currents: crate::boat_physics::Currents,
) -> bool {
    let lava = currents.lava.is_some();
    let wet = currents.water.is_some()
        || (ship.hull_fire_ticks > 0
            && !lava
            && actor.view().is_some_and(|view| {
                let [x, bottom, z] = view.position;
                [bottom, bottom + crate::boat_physics::HEIGHT]
                    .into_iter()
                    .any(|y| world.raining_at(crate::block_pos([x, y, z])) == Some(true))
            }));
    let (ticks, amount) = fire_step(ship.hull_fire_ticks, lava, wet);
    if ticks == ship.hull_fire_ticks && amount == 0. {
        return true;
    }
    ship.hull_fire_ticks = ticks;
    if amount > 0. {
        let _ = apply_hull_hit(api, world, actor, ship, None, amount, false);
    } else {
        let _ = save(api, actor, ship);
    }
    LIVE.lock().unwrap().contains_key(&actor.id())
}

// Returns false once the wreck is removed; called under the ship action lock.
pub fn tick_wreck(api: &Interfaces, world: World<'_>, actor: Entity<'_>, ship: &mut Ship) -> bool {
    let spread = ship.wreck.sinking_particle_spread(ship.kind);
    if let Some((descent, finished)) = ship.wreck.descend() {
        if !save(api, actor, ship) {
            return true;
        }
        if let Some(view) = actor.view() {
            let [x, y, z] = view.position;
            actor.set_position([x, y - descent, z]);
            if let Some(spread) = spread {
                for (particle, height, vertical) in [
                    ("minecraft:bubble", 0.5, 0.3),
                    ("minecraft:splash", 1., 0.1),
                ] {
                    api.effects.particles(
                        world,
                        particle,
                        [x, y - descent + height, z],
                        [spread, vertical, spread],
                        0.,
                        50,
                    );
                }
            }
        }
        if finished {
            for id in api.mobs.passengers(actor) {
                api.entities
                    .with_entity(world, id, |passenger| passenger.stop_riding());
            }
        }
    } else if ship.wreck.sunken() {
        let ticks = {
            let mut live = LIVE.lock().unwrap();
            let Some(live) = live.get_mut(&actor.id()) else {
                return true;
            };
            live.sunken_ticks = live.sunken_ticks.saturating_add(1);
            live.sunken_ticks
        };
        if expired(ticks, config::get().ship_general_despawn_time_sunken) {
            ship.removal = Some(Removal::Wreck);
            if save(api, actor, ship) {
                let _ = remove_hull(api, world, actor, ship);
            }
            return false;
        }
        actor.move_by([0., -0.2, 0.]);
    }
    true
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
mod tests {
    use super::*;
    use crate::ship::profile;

    #[test]
    fn lava_applies_one_contact_hit_each_tick_and_leaves_residual_fire() {
        assert_eq!(fire_step(0, true, false), (300, 4.));
        assert_eq!(fire_step(300, true, false), (300, 4.));
        assert_eq!(fire_step(300, false, false), (299, 1.));
        assert_eq!(fire_step(299, false, false), (298, 0.));
        assert_eq!(fire_step(299, false, true), (0, 0.));
        assert_eq!(fire_step(0, false, false), (0, 0.));
    }

    #[test]
    fn cannon_alliance_uses_only_an_eligible_helm() {
        assert_eq!(impact_helm(Wreck::Afloat, false, || Some(42)), Some(42));
        assert_eq!(impact_helm(Wreck::Afloat, false, || None), None);
        assert_eq!(
            impact_helm(Wreck::Afloat, true, || panic!("locked helm")),
            None
        );
        for wreck in [
            Wreck::Sinking {
                animation: 0,
                ticks: 0,
            },
            Wreck::Sunken { animation: 0 },
        ] {
            assert_eq!(impact_helm(wreck, false, || panic!("wreck helm")), None);
        }
    }

    #[test]
    fn native_projectile_audio_uses_damage_type_before_source_identity() {
        for kind in [
            "minecraft:arrow",
            "minecraft:trident",
            "minecraft:mob_projectile",
            "minecraft:unattributed_fireball",
            "minecraft:fireball",
            "minecraft:wither_skull",
            "minecraft:thrown",
            "minecraft:wind_charge",
        ] {
            assert!(projectile_damage(Some(kind), false));
        }
        assert!(!projectile_damage(Some("minecraft:explosion"), true));
        assert!(!projectile_damage(Some("minecraft:player_explosion"), true));
        assert!(!projectile_damage(Some("minecraft:player_attack"), false));
        assert!(projectile_damage(Some("example:shot"), true));
        assert!(!projectile_damage(None, false));
    }

    #[test]
    fn dockyard_particles_use_base_width_and_ten_tick_work_cadence() {
        for kind in 0..7 {
            let ship = Ship::new(0, kind, 0.).unwrap();
            let expected = if matches!(kind, 0 | 3) { 0.5 } else { 1.75 };
            assert!((dockyard_particle_spread(&ship, 20, true).unwrap() - expected).abs() < 1e-5);
            assert!(dockyard_particle_spread(&ship, 21, true).is_none());
            assert!(dockyard_particle_spread(&ship, 20, false).is_none());
        }
        let mut invalid = Ship::new(0, 0, 0.).unwrap();
        invalid.kind = 7;
        assert!(dockyard_particle_spread(&invalid, 20, true).is_none());
    }

    #[test]
    fn dockyard_work_particles_continue_during_sinking_and_wreck() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        for wreck in [
            Wreck::Sinking {
                animation: 0,
                ticks: 10,
            },
            Wreck::Sunken { animation: 0 },
        ] {
            ship.wreck = wreck;
            assert!((dockyard_particle_spread(&ship, 20, true).unwrap() - 0.5).abs() < 1e-5);
            assert!(dockyard_particle_spread(&ship, 21, true).is_none());
            assert!(dockyard_particle_spread(&ship, 20, false).is_none());
        }
    }

    #[test]
    fn ram_uses_closing_speed_mass_and_galley_bow_only_when_driving() {
        let mut galley = Ship::new(0, 2, 0.).unwrap();
        let mut cog = Ship::new(0, 0, 180.).unwrap();
        galley.speed = 0.3;
        cog.speed = 0.3;
        let plan = ram_plan(&galley, &cog, [0., 4.], [[0.; 2]; 2]).unwrap();
        assert!((plan.closing - 0.6).abs() < 1e-6);
        assert!((plan.shares.iter().sum::<f64>() - 2.).abs() < 1e-9);
        assert_eq!(ram_damage(&plan, 0, 2, 0), (0., 0.));
        let (hull, crew) = ram_damage(&plan, 1, 0, 2);
        assert!(hull > crew);
        assert!(ram_plan(&galley, &cog, [4., 0.], [[0.; 2]; 2]).is_none());
        galley.speed = 0.;
        let plan = ram_plan(&galley, &cog, [0., 4.], [[0.; 2]; 2]).unwrap();
        assert!(ram_damage(&plan, 0, 2, 0).0 > 0.);
    }

    #[test]
    fn cruising_collision_damage_is_forward_only_and_configurable() {
        assert_eq!(collision_damage(-0.3, 7.5), 0.);
        assert_eq!(collision_damage(0.08, 7.5), 0.);
        assert_eq!(collision_damage(0.3, 0.), 0.);
        assert!((collision_damage(0.3, 7.5) - 2.25).abs() < 1e-6);
        let motion = collision_motion(0.2, [0., 0.1, 0.2], [2., 0.]);
        assert!((motion[0] - 0.61).abs() < 1e-9);
        assert!((motion[1] - 0.1).abs() < 1e-9);
        assert!((motion[2] - 0.2).abs() < 1e-9);
    }

    #[test]
    fn terrain_collision_audio_scales_and_is_independent_of_damage_rearm() {
        assert!(collision_volume(3.99 / 72., 1.6).is_none());
        assert!((collision_volume(4. / 72., 1.6).unwrap() - 1.6 * 4. / 15.).abs() < 1e-5);
        assert!((collision_volume(-7.5 / 72., 1.6).unwrap() - 0.8).abs() < 1e-5);
        assert!((collision_volume(15. / 72., 1.6).unwrap() - 1.6).abs() < 1e-5);
        assert!((collision_volume(25. / 72., 2.).unwrap() - 2.).abs() < 1e-5);
        let origin = [0.; 3];
        assert!(grounding_damage(25. / 72., origin, Some(origin)).is_none());
        assert!((collision_volume(25. / 72., 1.6).unwrap() - 1.6).abs() < 1e-5);
    }

    #[test]
    fn grounding_damage_matches_release_threshold_rearm_and_galley_immunity() {
        let origin = [0.; 3];
        assert_eq!(grounding_damage(15. / 72., origin, None), None);
        assert!((grounding_damage(16. / 72., origin, None).unwrap() - 7.).abs() < 1e-5);
        assert_eq!(grounding_damage(-25. / 72., origin, None), Some(25.));
        assert_eq!(
            grounding_damage(25. / 72., [9.99, 0., 0.], Some(origin)),
            None
        );
        assert_eq!(
            grounding_damage(25. / 72., [6., 8., 0.], Some(origin)),
            Some(25.)
        );
        assert_eq!(grounding_shares(2, 25.), (0., 0.));
        let (hull, crew) = grounding_shares(0, 25.);
        assert_eq!(hull, 25.);
        assert!((crew - 3.75).abs() < 1e-5);
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        let health = ship.health;
        assert_eq!(hull_hit(&mut ship, 25., 0, 0), Some(HullResult::Damaged));
        assert_eq!(ship.health, health - 25.);
    }

    #[test]
    fn release_dyes_change_only_to_a_different_vanilla_color() {
        // Sailable.java:46-67,104-110; Ship.java:602 starts with white.
        for (index, color) in SAIL_COLORS.iter().enumerate() {
            let item = format!("minecraft:{color}_dye");
            assert_eq!(changed_sail_color(u8::MAX, &item), Some(index as u8));
            assert_eq!(changed_sail_color(index as u8, &item), None);
        }
        assert_eq!(changed_sail_color(0, "other:red_dye"), None);
        assert_eq!(changed_sail_color(0, "minecraft:red_wool"), None);
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        let mut legacy = serde_json::to_value(&ship).unwrap();
        legacy.as_object_mut().unwrap().remove("sail_color");
        let old: Ship = serde_json::from_value(legacy).unwrap();
        assert_eq!(old.sail_color_name(), "white");
        ship.sail_color = changed_sail_color(0, "minecraft:red_dye").unwrap();
        let restored: Ship = serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.sail_color_name(), "red");
        ship.sail_color = 16;
        assert!(!ship.valid());
    }

    #[test]
    fn sail_dye_admission_does_not_depend_on_wreck_state() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        assert_eq!(sail_dye_color(&ship, "minecraft:red_dye"), Some(14));
        let damage = ship.health + 1.;
        assert_eq!(
            hull_hit(&mut ship, damage, 0, 0),
            Some(HullResult::StartedSinking)
        );
        assert_eq!(sail_dye_color(&ship, "minecraft:red_dye"), Some(14));
        ship.wreck = Wreck::Sunken { animation: 0 };
        assert_eq!(sail_dye_color(&ship, "minecraft:red_dye"), Some(14));
        ship.sail_color = 14;
        assert_eq!(sail_dye_color(&ship, "minecraft:red_dye"), None);
        assert_eq!(sail_dye_color(&ship, "minecraft:red_wool"), None);
    }

    #[test]
    fn hull_damage_accumulates_and_sinks_strictly_above_health() {
        for kind in 0..7 {
            let mut ship = Ship::new(0, kind, 0.).unwrap();
            let max = ship.health;
            ship.sail = 4;
            ship.speed = 0.1;
            ship.rudder = 0.1;
            assert_eq!(hull_hit(&mut ship, max, 0, 0), Some(HullResult::Damaged));
            assert_eq!(ship.health, 0.);
            assert!(ship.wreck.afloat());
            assert_eq!(
                hull_hit(&mut ship, 1., 0, 0),
                Some(HullResult::StartedSinking)
            );
            assert_eq!(
                (ship.health, ship.sail, ship.speed, ship.rudder),
                (-1., 0, 0., 0.)
            );
            assert!(ship.valid());
            let mut restored: Ship =
                serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
            assert!(restored.valid());
            assert_eq!(restored.wreck, ship.wreck);
            assert_eq!(
                hull_hit(&mut restored, 1., 999, 2),
                Some(HullResult::Damaged)
            );
        }
    }

    #[test]
    fn hand_repair_caps_hull_and_canvas_and_preserves_wreck_state() {
        let mut ship = Ship::new(0, 1, 0.).unwrap();
        assert!(Repair::Hull.apply(&mut ship, 9.).is_none());
        assert!(Repair::Sail.apply(&mut ship, 9.).is_none());

        let max = profile(ship.kind).unwrap().health;
        let floor = max * (1. - 0.66_f32);
        hull_hit(&mut ship, floor + 2., 0, 0).unwrap();
        assert!(Repair::Hull.apply(&mut ship, 5.).is_some());
        assert_eq!(ship.hull_damage, Some(floor));
        assert_eq!(ship.health, max - floor);
        assert!(Repair::Hull.apply(&mut ship, 5.).is_none());

        hull_hit(&mut ship, max, 0, 0).unwrap();
        let wreck = ship.wreck;
        assert!(Repair::Hull.apply(&mut ship, 9.).is_some());
        assert_eq!(ship.wreck, wreck);

        ship.sail_health = Some(63.);
        assert!(Repair::Sail.apply(&mut ship, 5.).is_some());
        assert_eq!(ship.sail_hp(), ship.max_sail_hp() * 0.33);
        assert!(Repair::Sail.apply(&mut ship, 5.).is_none());
        assert!(ship.valid());
    }

    #[test]
    fn sinking_particles_follow_the_persisted_clock_and_base_width() {
        for (kind, width) in [1., 3.5, 3.5, 1., 3.5, 3.5, 3.5].into_iter().enumerate() {
            let spread = width * 0.6;
            assert_eq!(Wreck::Afloat.sinking_particle_spread(kind), None);
            for animation in 0..4 {
                let mut wreck = Wreck::Sinking {
                    animation,
                    ticks: 0,
                };
                let total = duration(animation);
                for tick in 1..=total {
                    assert_eq!(
                        wreck.sinking_particle_spread(kind),
                        tick.is_multiple_of(2).then_some(spread)
                    );
                    wreck.descend().unwrap();
                }
                assert!(wreck.sunken());
                assert_eq!(wreck.sinking_particle_spread(kind), None);
            }
        }
    }

    #[test]
    fn exact_sinking_curves_and_wreck_destruction_boundaries() {
        for (animation, expected_ticks) in [260, 260, 240, 300].into_iter().enumerate() {
            let animation = animation as u8;
            let mut ship = Ship::new(0, 0, 0.).unwrap();
            hull_hit(&mut ship, 401., 0, animation);
            for tick in 0..expected_ticks {
                let (speed, finished) = ship.wreck.descend().unwrap();
                assert!(speed >= f64::from(0.003_f32));
                assert_eq!(finished, tick == expected_ticks - 1);
                assert!(ship.valid());
            }
            assert!(ship.wreck.sunken());
            assert_eq!(hull_hit(&mut ship, 1., 200, 0), Some(HullResult::Damaged));
            assert_eq!(
                hull_hit(&mut ship, 1., 201, 0),
                Some(HullResult::BreakWreck)
            );
        }
        assert!(!expired(18_000, 15.));
        assert!(expired(18_001, 15.));
        assert!(expired(1, 0.));
    }

    #[test]
    fn release_canvas_counts_thresholds_and_migration() {
        for (kind, max) in [100., 200., 100., 200., 100., 200., 300.]
            .into_iter()
            .enumerate()
        {
            let mut ship = Ship::new(0, kind, 0.).unwrap();
            assert_eq!(ship.sail_hp(), max);
            assert!(!sail_hit(&mut ship, max, false));
            assert_eq!(sail_speed_factor(&ship, true), 1.);
            assert!(sail_hit(&mut ship, max / 2., true));
            assert_eq!(sail_speed_factor(&ship, true), 0.75);
            assert!(!sail_hit(&mut ship, 1., true));
            assert!(sail_hit(&mut ship, max, true));
            assert_eq!(ship.sail_hp(), 0.);
            assert_eq!(sail_speed_factor(&ship, true), 0.);
            assert_eq!(sail_speed_factor(&ship, false), 1.);
            assert!(!sail_hit(&mut ship, max, true));
            assert_eq!(ship.health, profile(kind).unwrap().health);
        }
        let legacy: Ship = serde_json::from_str(r#"{"wood":0,"kind":1,"yaw":0,"speed":0,"rudder":0,"sail":0,"sail_cooldown":0,"health":500}"#).unwrap();
        assert!(legacy.valid());
        assert_eq!(legacy.sail_hp(), 200.);
        assert!(legacy.wreck.afloat());
    }

    #[test]
    fn ordinary_native_mast_damage_only_routes_to_remaining_canvas() {
        for kind in 0..7 {
            let mut ship: Ship = serde_json::from_str(r#"{"wood":0,"kind":1,"yaw":0,"speed":0,"rudder":0,"sail":0,"sail_cooldown":0,"health":500}"#).unwrap();
            ship.kind = kind;
            let hull = dockyard::hull_parts(kind).len();
            assert!(!native_sail_hit(&ship, None, true));
            assert!(!native_sail_hit(&ship, Some(hull - 1), true));
            assert!(!native_sail_hit(&ship, Some(hull), false));
            assert!(native_sail_hit(&ship, Some(hull), true));
            let health = ship.health;
            let max = ship.sail_hp();
            assert!(!sail_hit(&mut ship, max * 0.25, true));
            assert_eq!(ship.sail_hp(), max * 0.75);
            assert_eq!(ship.health, health);
            assert!(sail_hit(&mut ship, max, true));
            assert!(!native_sail_hit(&ship, Some(hull), true));
            assert_eq!(ship.health, health);
        }
    }

    #[test]
    fn projectile_damage_and_region_order_match_release() {
        for (ammo, hull, mast) in [
            (Ammo::Ball, 22.5, 4.95),
            (Ammo::Chain, 3.3, 10.),
            (Ammo::Grape, 1.25, 3.75),
        ] {
            for roll in [10, 19] {
                let factor = roll as f32 / 10.;
                assert!((cannon_damage(ammo, roll, false) - hull * factor).abs() < 0.00001);
                assert!((cannon_damage(ammo, roll, true) - mast * factor).abs() < 0.00001);
            }
        }
        for kind in 0..7 {
            let hull = dockyard::hull_parts(kind).len();
            let ship = Ship::new(0, kind, 90.).unwrap();
            let parts = regions(&ship, 90.);
            assert_eq!(parts.len(), hull + mast_parts(kind).len());
            assert!(!is_mast(&ship, None));
            assert!(!is_mast(&ship, Some(hull - 1)));
            assert!(is_mast(&ship, Some(hull)));
            assert!(!is_mast(&ship, Some(parts.len())));
            let [fore, _, lateral, width, height] = mast_parts(kind)[0];
            assert!((parts[hull].min[0] - (-fore - width / 2.)).abs() < 1e-9);
            assert!((parts[hull].max[2] - (-lateral + width / 2.)).abs() < 1e-9);
            assert_eq!(parts[hull].max[1], height);
        }
    }
}
