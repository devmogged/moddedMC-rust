//! Shared charged-spear flight, typed contacts, and paid pickup from 2.0.2.
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::nbt;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError,
    abi::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_NO_PHYSICS, ENTITY_PLAYER, SOUND_PLAYERS},
    content::{World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    mobs::{self, MobsExtension},
    native_entity::{self, ActorKind, Event, Phase, Spawn},
    player_transactions,
    projectile_world::{self, ProjectileFactory, Summon},
    stacks::{self, ItemDisplay},
};
use serde::{Deserialize, Serialize};

const START_TICKS: u32 = 72_000;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Kind {
    Limestone,
    Frostmint,
    Extinction,
}

impl Kind {
    pub(crate) fn of(id: &str) -> Option<Self> {
        match id {
            "alexscaves:limestone_spear" => Some(Self::Limestone),
            crate::frostmint_spear::ID => Some(Self::Frostmint),
            crate::extinction_spear::ITEM => Some(Self::Extinction),
            _ => None,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Limestone => "alexscaves:limestone_spear",
            Self::Frostmint => crate::frostmint_spear::ID,
            Self::Extinction => crate::extinction_spear::ITEM,
        }
    }

    fn sound(self, throwing: bool) -> &'static str {
        match (self, throwing) {
            (Self::Limestone, true) => "alexscaves:limestone_spear_throw",
            (Self::Limestone, false) => "alexscaves:limestone_spear_hit",
            (Self::Frostmint, true) => "alexscaves:frostmint_spear_throw",
            (Self::Frostmint, false) => "alexscaves:frostmint_spear_hit",
            (Self::Extinction, true) => "alexscaves:extinction_spear_throw",
            (Self::Extinction, false) => "alexscaves:extinction_spear_hit",
        }
    }

    fn damage(self) -> f32 {
        match self {
            Self::Limestone => 4.,
            Self::Frostmint => 6.,
            Self::Extinction => 10.,
        }
    }
}

static KIND: OnceLock<ActorKind> = OnceLock::new();
static DISPLAYS: LazyLock<Mutex<HashMap<[u8; 16], i32>>> = LazyLock::new(Mutex::default);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    moddedmc_api::content::require()?.require_extension(WorldExtension::FluidId)?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectiles)?;
    effects::require()?;
    native_entity::require_staged_actor_debit()?;
    projectile_world::require_actor_contact()?;
    projectile_world::require_named_commands()?;
    player_transactions::require_durable_give()?;
    stacks::require_displays()?;
    crate::frostmint_spear::require()?;
    Ok(())
}

pub(crate) fn register_kind(kind: ActorKind) -> Result<(), RegistrationError> {
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        Spear::new(Kind::of(kind)?, None, [0.; 3], false).save()
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        Spear::new(
            Kind::of(kind)?,
            summon.uuid("Owner"),
            summon.motion(),
            false,
        )
        .save()
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Spear {
    actor: String,
    // NBT has signed bytes. Preserve every bit even for UUID bytes above 127.
    owner: Option<[i8; 16]>,
    motion: [f64; 3],
    heading: [f64; 3],
    lodged: Option<[i32; 3]>,
    lodged_state: Option<u32>,
    grounded_ticks: u16,
    struck: bool,
    pickup: u8,
    claimed: bool,
    #[serde(default)]
    age: u16,
    #[serde(default)]
    burst: bool,
    #[serde(default)]
    returning: bool,
    #[serde(default)]
    wiggle: u8,
    #[serde(default)]
    held_stack: Option<Vec<i8>>,
}

impl Spear {
    fn new(kind: Kind, owner: Option<[u8; 16]>, motion: [f64; 3], creative: bool) -> Self {
        Self {
            actor: kind.id().into(),
            owner: owner.map(|uuid| uuid.map(u8::cast_signed)),
            motion,
            heading: motion,
            lodged: None,
            lodged_state: None,
            grounded_ticks: 0,
            struck: false,
            pickup: if creative {
                2
            } else {
                u8::from(owner.is_some())
            },
            claimed: false,
            age: 0,
            burst: false,
            returning: false,
            wiggle: 0,
            held_stack: None,
        }
    }

    fn save(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }

    fn pickup_stack(&self, kind: Kind) -> Option<Vec<u8>> {
        if let Some(data) = &self.held_stack {
            Some(data.iter().map(|byte| byte.cast_unsigned()).collect())
        } else {
            plain_stack(kind)
        }
    }

    fn contact(&mut self, event: &Event<'_>, kind: Kind, owner: Option<i32>, from: [f64; 3]) {
        if kind == Kind::Frostmint && !self.burst && self.age > 1 {
            self.burst = true;
            crate::frostmint_spear::explode(event.world, event.actor.entity, owner, from);
        }
    }
}

fn speed(kind: Kind, elapsed: u32) -> Option<f64> {
    let f = elapsed.min(20) as f32 / 20.;
    let power = ((f * f + f * 2.) / 3.).min(1.);
    (f64::from(power) > 0.1)
        .then(|| f64::from(power * if kind == Kind::Extinction { 3.5 } else { 2.5 }))
}

pub(crate) fn use_spear(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    let Some(spear) = Kind::of(ctx.item) else {
        return ItemUseControl::Pass;
    };
    match ctx.phase {
        ItemUseStagePhase::Start if ctx.player.is_some() => {
            return ItemUseControl::Start(NonZeroU32::new(START_TICKS).unwrap());
        }
        ItemUseStagePhase::Release => {}
        _ => return ItemUseControl::Handled,
    }
    let (Some(player), Some(speed), Some(&kind), Ok(mobs), Ok(debit)) = (
        ctx.player,
        speed(spear, elapsed),
        KIND.get(),
        mobs::require(),
        native_entity::require_staged_actor_debit(),
    ) else {
        return ItemUseControl::Handled;
    };
    let (Some(view), Some(eye), Some(owner)) =
        (player.view(), player.eye_height(), mobs.uuid(player))
    else {
        return ItemUseControl::Handled;
    };
    let (sy, cy) = f64::from(view.yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(view.pitch).to_radians().sin_cos();
    let direction = [-sy * cp, -sp, cy * cp];
    let motion = std::array::from_fn(|axis| {
        let divergence = ctx.world.random_gaussian().unwrap_or(0.) * 0.0075;
        let inherited = if axis != 1 || !view.on_ground {
            view.motion[axis]
        } else {
            0.
        };
        (direction[axis] + divergence) * speed + inherited
    });
    let [x, y, z] = view.position;
    let position = [x, y + eye - 0.1, z];
    let mut launched = Spear::new(spear, Some(owner), motion, ctx.creative);
    if spear == Kind::Extinction {
        let Some(stack) = ctx.stack.read() else {
            return ItemUseControl::Handled;
        };
        launched.held_stack = Some(stack.into_iter().map(u8::cast_signed).collect());
    }
    if let Some(data) = launched.save() {
        // The publication history is durable; a seeded world RNG can repeat
        // after boot and must not supply the identity of a newly paid actor.
        let mut uuid = rand::random::<[u8; 16]>();
        uuid[6] = uuid[6] & 0x0f | 0x40;
        uuid[8] = uuid[8] & 0x3f | 0x80;
        let settings = Spawn {
            uuid,
            position,
            width: 0.5,
            height: 0.5,
            physics: false,
            data: &data,
        };
        if debit.spawn(ctx.world, player, &mut ctx.stack, kind, &settings) {
            sound(ctx.world, position, spear.sound(true));
        }
    }
    ItemUseControl::Handled
}

fn sound(world: World<'_>, position: [f64; 3], id: &str) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, position, id, SOUND_PLAYERS, 1., 1.);
    }
}

fn plain_stack(kind: Kind) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&nbt!({"id": kind.id(), "count": 1i32})).ok()
}

fn draw(event: &Event<'_>, kind: Kind, position: [f64; 3], heading: [f64; 3]) {
    let Ok(displays) = stacks::require_displays() else {
        return;
    };
    let yaw = heading[0].atan2(heading[2]) as f32;
    let pitch = -heading[1].atan2(heading[0].hypot(heading[2])) as f32;
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sp, cp) = (pitch * 0.5).sin_cos();
    let shown = ItemDisplay {
        position,
        rotation: [sp * cy, cp * sy, -sp * sy, cp * cy],
        scale: 1.,
        context: 0,
        interpolation: 1,
    };
    let mut visible = DISPLAYS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&id) = visible.get(&event.actor.uuid)
        && displays.update(event.world, id, &shown)
    {
        return;
    }
    if let Some(stack) = plain_stack(kind)
        && let Some(id) = displays.spawn_item(event.world, &stack, &shown)
    {
        visible.insert(event.actor.uuid, id);
    }
}

fn hide(event: &Event<'_>) {
    let display = DISPLAYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&event.actor.uuid);
    if let (Ok(displays), Some(id)) = (stacks::require_displays(), display) {
        displays.remove(event.world, id);
    }
}

fn recover(event: &Event<'_>, kind: Kind, spear: &Spear, expected: &[u8], point: [f64; 3]) -> bool {
    if spear.pickup == 0 {
        return false;
    }
    let (Some(stack), Ok(entities), Ok(mobs), Ok(give)) = (
        spear.pickup_stack(kind),
        entities::require(),
        mobs::require(),
        player_transactions::require_durable_give(),
    ) else {
        return false;
    };
    let mut after = spear.clone();
    after.claimed = true;
    let Some(after) = after.save() else {
        return false;
    };
    let actor = event.actor;
    let returning_owner = (kind == Kind::Extinction)
        .then(|| {
            spear
                .owner
                .and_then(|owner| mobs.by_uuid(event.world, &owner.map(i8::cast_unsigned)))
        })
        .flatten();
    entities
        .entities_matching(
            event.world,
            point.map(|v| v - 0.25),
            point.map(|v| v + 0.25),
            actor.entity.id(),
            0,
        )
        .into_iter()
        .filter(|&id| returning_owner.is_none_or(|owner| owner == id))
        .any(|id| {
            entities.with_entity(event.world, id, |player| {
                if !player
                    .view()
                    .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
                    || player.flags() & ENTITY_ALIVE == 0
                {
                    return false;
                }
                let mode = mobs.game_mode(player);
                if spear.pickup == 2 {
                    return mode == Some(1);
                }
                mode != Some(3)
                    && give.give_actor(
                        event.world,
                        player,
                        &stack,
                        actor.entity,
                        &actor.uuid,
                        expected,
                        &after,
                    )
            }) == Some(true)
        })
}

fn extinction_return(
    event: &Event<'_>,
    spear: &mut Spear,
    expected: &[u8],
    from: [f64; 3],
) -> Option<bool> {
    if spear.lodged.is_none() && !spear.returning {
        return None;
    }
    let (world, actor) = (event.world, event.actor.entity);
    let (mobs, entities) = (mobs::require().ok()?, entities::require().ok()?);
    let owner = mobs.by_uuid(world, &spear.owner?.map(i8::cast_unsigned))?;
    entities.with_entity(world, owner, |owner| {
        if owner.flags() & ENTITY_ALIVE == 0 || mobs.game_mode(owner) == Some(3) {
            if spear.pickup != 1 {
                return false;
            }
            let stack = spear.pickup_stack(Kind::Extinction);
            let spawned = stacks::require()
                .ok()
                .zip(stack)
                .is_some_and(|(api, stack)| {
                    api.spawn(world, [from[0], from[1] + 0.1, from[2]], [0.; 3], &stack)
                        .is_some()
                });
            return !spawned;
        }
        if recover(event, Kind::Extinction, spear, expected, from) {
            return false;
        }
        if spear.wiggle != 0 {
            if spear.wiggle > 20 {
                spear.wiggle = 0;
                crate::extinction_spear::tephra(
                    world,
                    actor,
                    owner,
                    [from[0], from[1] + 0.25, from[2]],
                );
            } else {
                spear.wiggle += 1;
            }
            return true;
        }
        let Some(view) = owner.view() else {
            return true;
        };
        let eye = [
            view.position[0],
            view.position[1] + owner.eye_height().unwrap_or(1.62),
            view.position[2],
        ];
        let delta: [f64; 3] = std::array::from_fn(|i| eye[i] - from[i]);
        let distance = delta.into_iter().map(|v| v * v).sum::<f64>().sqrt();
        if !spear.returning {
            spear.motion = [0.; 3];
        }
        spear.returning = true;
        spear.motion = std::array::from_fn(|i| {
            spear.motion[i] * 0.95
                + if distance == 0. {
                    0.
                } else {
                    delta[i] / distance * 0.3
                }
        });
        spear.heading = spear.motion;
        actor.set_position(std::array::from_fn(|i| from[i] + spear.motion[i]));
        true
    })
}

fn segment(from: [f64; 3], to: [f64; 3], min: [f64; 3], max: [f64; 3]) -> Option<f64> {
    let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
    for i in 0..3 {
        let (lo, hi, delta) = (min[i] - 0.3, max[i] + 0.3, to[i] - from[i]);
        if delta == 0. {
            if from[i] < lo || from[i] > hi {
                return None;
            }
        } else {
            let a = (lo - from[i]) / delta;
            let b = (hi - from[i]) / delta;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            if enter > exit {
                return None;
            }
        }
    }
    Some(enter)
}

fn target(
    world: World<'_>,
    actor: Entity<'_>,
    owner: Option<i32>,
    from: [f64; 3],
    to: [f64; 3],
    limit: f64,
) -> Option<(f64, i32)> {
    let entities = entities::require().ok()?;
    let min = std::array::from_fn(|i| from[i].min(to[i]) - 1.);
    let max = std::array::from_fn(|i| from[i].max(to[i]) + 1.);
    entities
        .entities_matching(world, min, max, actor.id(), ENTITY_NO_PHYSICS)
        .into_iter()
        .filter_map(|id| {
            if Some(id) == owner {
                return None;
            }
            entities
                .with_entity(world, id, |mob| {
                    let kind = mob.view()?.kind;
                    if mob.flags() & ENTITY_ALIVE == 0
                        || kind & (ENTITY_LIVING | ENTITY_PLAYER) == 0
                        || (kind & ENTITY_PLAYER != 0
                            && mobs::require().ok()?.game_mode(mob) == Some(3))
                    {
                        return None;
                    }
                    let body = mob.body()?;
                    let fraction = segment(from, to, body.min, body.max)?;
                    (fraction < limit).then_some((fraction, id))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
}

fn step(event: &Event<'_>, kind: Kind, spear: &mut Spear, expected: &[u8]) -> bool {
    let (world, actor) = (event.world, event.actor.entity);
    let (Some(view), Ok(contact), Ok(entities), Ok(mobs)) = (
        actor.view(),
        projectile_world::require_actor_contact(),
        entities::require(),
        mobs::require(),
    ) else {
        return false;
    };
    if spear.claimed || !spear.motion.iter().all(|v| v.is_finite()) {
        return false;
    }
    spear.age = spear.age.saturating_add(1);
    let from = view.position;
    if kind == Kind::Extinction
        && let Some(result) = extinction_return(event, spear, expected, from)
    {
        return result;
    }
    if let Some([x, y, z]) = spear.lodged {
        match world.block_state(Pos { x, y, z }) {
            None => return true,
            Some(state) if spear.lodged_state == Some(state) => {
                if recover(event, kind, spear, expected, from) {
                    return false;
                }
                spear.grounded_ticks = spear.grounded_ticks.saturating_add(1);
                return spear.grounded_ticks < 1_200;
            }
            _ => {
                spear.lodged = None;
                spear.grounded_ticks = 0;
                spear.motion = spear
                    .motion
                    .map(|v| v * world.random_double().unwrap_or(0.) * 0.2);
            }
        }
    }
    let to = std::array::from_fn(|i| from[i] + spear.motion[i]);
    let block = contact.sweep(world, from, to);
    let owner = spear
        .owner
        .and_then(|owner| mobs.by_uuid(world, &owner.map(i8::cast_unsigned)));
    let incoming = spear.motion;
    let point = |fraction| std::array::from_fn(|i| from[i] + incoming[i] * fraction);
    if !spear.struck
        && let Some((at, id)) = target(
            world,
            actor,
            owner,
            from,
            to,
            block.as_ref().map_or(1., |b| b.fraction),
        )
    {
        let impact = point(at);
        spear.contact(event, kind, owner, from);
        spear.struck = true;
        let moved_enderman = entities.with_entity(world, id, |victim| {
            let damage_id = if kind == Kind::Extinction {
                crate::extinction_spear::DAMAGE
            } else {
                "minecraft:trident"
            };
            if kind == Kind::Extinction {
                mobs.set_on_fire(victim, 100);
            }
            let mut paid_owner = false;
            let hit = owner
                .and_then(|id| {
                    entities.with_entity(world, id, |owner| {
                        if kind == Kind::Frostmint {
                            paid_owner = crate::frostmint_spear::ordinary_owner(owner);
                        }
                        let direct = if kind == Kind::Extinction {
                            owner
                        } else {
                            actor
                        };
                        let hit = mobs.hurt_from(victim, direct, owner, damage_id, kind.damage());
                        if hit == Some(true)
                            && kind == Kind::Extinction
                            && crate::mob_catalog::logical_entity_id(victim) != "minecraft:enderman"
                            && let Some(stack) = spear.pickup_stack(kind)
                        {
                            crate::extinction_spear::ferry(world, owner, victim, &stack);
                        }
                        hit
                    })
                })
                .flatten()
                .unwrap_or_else(|| {
                    mobs.hurt_from(victim, actor, actor, damage_id, kind.damage())
                        .unwrap_or(false)
                });
            let enderman = crate::mob_catalog::logical_entity_id(victim) == "minecraft:enderman";
            if hit && kind == Kind::Frostmint && !enderman {
                crate::frostmint_spear::freeze_direct(victim, paid_owner);
            }
            hit && enderman
        }) == Some(true);
        if !moved_enderman {
            sound(world, impact, kind.sound(false));
            spear.heading = spear.motion;
            spear.motion = [
                -0.01 * spear.motion[0],
                -0.1 * spear.motion[1],
                -0.01 * spear.motion[2],
            ];
        }
        actor.set_position(impact);
        return true;
    }
    if let Some(block) = block {
        if block.loaded {
            let impact = point(block.fraction);
            spear.contact(event, kind, owner, from);
            contact.block(actor, owner, true, block.block, impact);
            if kind == Kind::Extinction {
                spear.wiggle = 1;
                sound(world, impact, Kind::Limestone.sound(false));
            } else {
                sound(world, impact, kind.sound(false));
            }
            spear.heading = spear.motion;
            spear.lodged = Some([block.block.x, block.block.y, block.block.z]);
            spear.lodged_state = world.block_state(block.block);
            actor.set_position(point((block.fraction - 0.02).max(0.)));
        }
        return true;
    }
    if to[1] < f64::from(world.min_y().unwrap_or(-64)) - 64. {
        return false;
    }
    actor.set_position(to);
    spear.heading = spear.motion;
    let drag = if world.fluid_id(Pos::from_coords(to)).as_deref() == Some("minecraft:water") {
        0.6
    } else {
        f64::from(0.99_f32)
    };
    spear.motion = spear.motion.map(|v| v * drag);
    spear.motion[1] -= f64::from(0.05_f32);
    true
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(bytes) = event.actor.data() else {
        return false;
    };
    let Ok(mut spear) = fastnbt::from_bytes::<Spear>(&bytes) else {
        return false;
    };
    let Some(kind) = Kind::of(&spear.actor) else {
        return false;
    };
    match event.phase {
        Phase::Loaded => {
            if let Ok(named) = projectile_world::require_named_actors() {
                named.assign(event.actor.entity, kind.id());
            }
        }
        Phase::Tick => {
            if !step(event, kind, &mut spear, &bytes) {
                hide(event);
                event.actor.entity.discard();
            } else if let Some(data) = spear.save() {
                event.actor.set_data(&data);
                if let Some(view) = event.actor.entity.view() {
                    draw(event, kind, view.position, spear.heading);
                }
            }
        }
        Phase::Removed | Phase::Unloaded => hide(event),
        Phase::Used => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_threshold_and_speed_limit() {
        assert_eq!(speed(Kind::Limestone, 2), None);
        assert!(speed(Kind::Limestone, 3).is_some_and(|speed| speed > 0.25));
        assert_eq!(speed(Kind::Limestone, 20), Some(2.5));
        assert_eq!(speed(Kind::Limestone, 72_000), Some(2.5));
        assert_eq!(speed(Kind::Extinction, 20), Some(3.5));
    }

    #[test]
    fn release_launch_policy_does_not_mint_items_for_command_or_creative() {
        for kind in [Kind::Limestone, Kind::Frostmint] {
            assert_eq!(Spear::new(kind, None, [0.; 3], false).pickup, 0);
            assert_eq!(Spear::new(kind, Some([1; 16]), [0.; 3], true).pickup, 2);
            assert_eq!(Spear::new(kind, Some([1; 16]), [0.; 3], false).pickup, 1);
        }
    }

    #[test]
    fn player_owned_spear_reads_all_uuid_bytes_on_publication_and_cold_load() {
        let mut uuid = [0; 16];
        uuid[..4].copy_from_slice(&[1, 127, 128, 255]);
        let raw = Spear::new(Kind::Limestone, Some(uuid), [2.5, 0., 0.], false)
            .save()
            .unwrap();
        let read = fastnbt::from_bytes::<Spear>(&raw).unwrap();
        assert_eq!(read.owner.unwrap().map(i8::cast_unsigned), uuid);
    }
}
