//! Charged squid grapple item and native actor from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, ItemUse, ItemUsePhase, ItemUseResult},
    items::{self, Item},
    mobs,
    native_entity::{Event, Phase},
    stacks,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    hash::{BuildHasher, Hasher, RandomState},
    sync::{LazyLock, Mutex},
};

pub const ITEM: &str = "alexsmobs:squid_grapple";
// The ABI stores the native use duration as u16; the Java duration is 72000.
const USE_TICKS: u16 = u16::MAX;
const RETURN_SPEED: f64 = 1.2;
const MAX_RETURN_TICKS: u16 = 200;
type Owner = (usize, [u8; 16]);
type ChargeKey = (Owner, bool);

#[derive(Clone, Default)]
struct Slots {
    hooks: [Option<u64>; 4],
    replace: usize,
}

impl Slots {
    fn insert(&mut self, token: u64) -> usize {
        let slot = self
            .hooks
            .iter()
            .position(Option::is_none)
            .unwrap_or_else(|| {
                let slot = self.replace;
                self.replace = (slot + 1) % self.hooks.len();
                slot
            });
        self.hooks[slot] = Some(token);
        slot
    }

    fn owns(&self, slot: usize, token: u64) -> bool {
        self.hooks.get(slot) == Some(&Some(token))
    }

    fn remove(&mut self, slot: usize, token: u64) {
        if self.owns(slot, token) {
            self.hooks[slot] = None;
        }
    }
}

static CHARGES: LazyLock<Mutex<HashMap<ChargeKey, i64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HOOKS: LazyLock<Mutex<HashMap<Owner, Slots>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Attachment {
    block: [i32; 3],
    face: [i8; 3],
}

impl Attachment {
    fn position(self) -> [f64; 3] {
        std::array::from_fn(|i| {
            f64::from(self.block[i]) + 0.5 + f64::from(self.face[i]) * f64::from(0.55_f32)
        })
    }
    fn block_pos(self) -> Pos {
        Pos {
            x: self.block[0],
            y: self.block[1],
            z: self.block[2],
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Hook {
    squid_grapple_owner: [u8; 16],
    token: u64,
    slot: usize,
    motion: [f64; 3],
    attachment: Option<Attachment>,
    withdrawing: bool,
    return_ticks: u16,
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn delta(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}

fn length(v: [f64; 3]) -> f64 {
    v.into_iter().map(|x| x * x).sum::<f64>().sqrt()
}

fn direction(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    let d = delta(from, to);
    let len = length(d);
    if len < 1.0e-7 {
        [0.; 3]
    } else {
        d.map(|x| x / len)
    }
}

fn charge_power(ticks: i64) -> f32 {
    let t = ticks.max(0) as f32 / 20.;
    ((t * t + t * 3.) / 4.).min(1.)
}

fn pull_strength(input: [f64; 3]) -> f64 {
    0.2 * (1. - (length(input) * f64::from(0.333_f32)).min(1.))
}

fn face_at(from: [f64; 3], motion: [f64; 3], min: [f64; 3], max: [f64; 3], t: f64) -> [i8; 3] {
    let hit = add(from, motion.map(|v| v * t));
    let axis = (0..3)
        .filter(|&i| motion[i] != 0.)
        .min_by(|&a, &b| {
            let distance = |i: usize| (hit[i] - if motion[i] > 0. { min[i] } else { max[i] }).abs();
            distance(a).total_cmp(&distance(b))
        })
        .unwrap_or(1);
    let mut face = [0; 3];
    face[axis] = if motion[axis] > 0. { -1 } else { 1 };
    face
}

fn attachment(world: World<'_>, block: Pos, from: [f64; 3], motion: [f64; 3]) -> Attachment {
    let base = [f64::from(block.x), f64::from(block.y), f64::from(block.z)];
    let face = world
        .collision_shape(block)
        .into_iter()
        .flatten()
        .filter_map(|shape| {
            let min = add(base, shape.min);
            let max = add(base, shape.max);
            super::gust::entry(from, motion, min, max)
                .map(|t| (t, face_at(from, motion, min, max, t)))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, face)| face)
        .unwrap_or_else(|| face_at(from, motion, base, add(base, [1.; 3]), 0.));
    Attachment {
        block: [block.x, block.y, block.z],
        face,
    }
}

fn is_air(world: World<'_>, pos: Pos) -> Option<bool> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    content::require().ok()?.describe_state(state[0]).map(|id| {
        matches!(
            id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    })
}

fn tick(world: World<'_>, actor: Entity<'_>, owner: Entity<'_>, hook: &mut Hook) -> bool {
    let (Some(v), Some(p), Some(eye), Some(body)) =
        (actor.view(), owner.view(), owner.eye_height(), owner.body())
    else {
        return false;
    };
    if owner.flags() & entities::ENTITY_ALIVE == 0 {
        return false;
    }
    if owner.flags() & entities::ENTITY_SNEAKING != 0 {
        hook.withdrawing = true;
    }
    let at = v.position;
    if hook.withdrawing {
        hook.attachment = None;
        hook.return_ticks = hook.return_ticks.saturating_add(1);
        let target = add(p.position, [0., eye - f64::from(0.2_f32), 0.]);
        if length(delta(at, target)) <= f64::from(1.2_f32) || hook.return_ticks >= MAX_RETURN_TICKS
        {
            return false;
        }
        let motion = direction(at, target).map(|x| x * RETURN_SPEED);
        actor.set_position(add(at, motion));
        hook.motion = motion.map(|x| x * 0.99);
    } else if let Some(stuck) = hook.attachment {
        let Some(air) = is_air(world, stuck.block_pos()) else {
            return false;
        };
        let fixed = stuck.position();
        actor.set_position(fixed);
        hook.motion = [0.; 3];
        if length(delta(p.position, fixed)) > 2. {
            let pull = direction(add(p.position, [0., eye / 2., 0.]), fixed)
                .map(|x| x * pull_strength(body.input));
            owner.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion: add(p.motion, pull),
                ..Default::default()
            });
            if !p.on_ground {
                owner.reset_fall_distance();
            }
        }
        if air {
            hook.withdrawing = true;
        }
    } else {
        let next = add(at, hook.motion);
        let Some((block, _)) = world.raycast(at, next, Some(actor.id())) else {
            return false;
        };
        if let Some(block) = block {
            hook.attachment = Some(attachment(world, block, at, hook.motion));
            hook.motion = [0.; 3];
        } else {
            let pos = super::cachalot_whale::pos(next);
            if is_air(world, pos).is_none() {
                return false;
            }
            actor.set_position(next);
            hook.motion = hook.motion.map(|x| x * 0.99);
            hook.motion[1] -= f64::from(0.1_f32);
        }
    }
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: hook.motion,
        ..Default::default()
    });
    // shortcut: native actors lack the original articulated tentacle/rope model.
    if let Ok(fx) = effects::require() {
        fx.particles(world, "minecraft:squid_ink", at, [0.; 3], 0., 1);
    }
    true
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    let Ok(mut hook) = serde_json::from_slice::<Hook>(data) else {
        return false;
    };
    let owner = (event.world.id(), hook.squid_grapple_owner);
    if hook.slot >= 4 {
        event.actor.entity.discard();
        return false;
    }
    match event.phase {
        Phase::Loaded => {
            if !hook.withdrawing {
                let mut all = HOOKS.lock().unwrap_or_else(|e| e.into_inner());
                let slot = &mut all.entry(owner).or_default().hooks[hook.slot];
                if slot.is_none() {
                    *slot = Some(hook.token);
                } else if *slot != Some(hook.token) {
                    hook.withdrawing = true;
                }
            }
        }
        Phase::Tick => {
            if !HOOKS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&owner)
                .is_some_and(|s| s.owns(hook.slot, hook.token))
            {
                hook.withdrawing = true;
            }
            let alive = mobs::require()
                .ok()
                .and_then(|m| m.by_uuid(event.world, &owner.1))
                .and_then(|id| {
                    entities::require()
                        .ok()?
                        .with_entity(event.world, id, |player| {
                            tick(event.world, event.actor.entity, player, &mut hook)
                        })
                })
                .unwrap_or(false);
            if !alive {
                unregister(owner, &hook);
                event.actor.entity.discard();
                return false;
            }
        }
        Phase::Unloaded | Phase::Removed => {
            unregister(owner, &hook);
            return false;
        }
        _ => return false,
    }
    if let Ok(data) = serde_json::to_vec(&hook) {
        event.actor.set_data(&data);
    }
    false
}

fn unregister(owner: Owner, hook: &Hook) {
    let mut all = HOOKS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slots) = all.get_mut(&owner) {
        slots.remove(hook.slot, hook.token);
        if slots.hooks.iter().all(Option::is_none) {
            all.remove(&owner);
        }
    }
}

fn aim(yaw: f32, pitch: f32) -> [f64; 3] {
    let (y, p) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

fn spawn(world: World<'_>, owner: Owner, from: [f64; 3], motion: [f64; 3]) -> bool {
    let token = RandomState::new().build_hasher().finish();
    let (slot, before) = {
        let mut all = HOOKS.lock().unwrap_or_else(|e| e.into_inner());
        let slots = all.entry(owner).or_default();
        let before = slots.clone();
        (slots.insert(token), before)
    };
    let hook = Hook {
        squid_grapple_owner: owner.1,
        token,
        slot,
        motion,
        attachment: None,
        withdrawing: false,
        return_ticks: 0,
    };
    if serde_json::to_vec(&hook).is_ok_and(|data| super::gust::spawn_actor(world, from, 0.5, &data))
    {
        true
    } else {
        let mut all = HOOKS.lock().unwrap_or_else(|e| e.into_inner());
        if all.get(&owner).is_some_and(|s| s.owns(slot, token)) {
            all.insert(owner, before);
        }
        false
    }
}

pub(super) fn item_use(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    let (Some(player), Ok(m), Some(now)) = (ctx.player, mobs::require(), ctx.world.game_time())
    else {
        return ItemUseResult::Handled;
    };
    let Some(uuid) = m.uuid(player) else {
        return ItemUseResult::Handled;
    };
    let owner = (ctx.world.id(), uuid);
    let key = (owner, ctx.main_hand);
    if ctx.phase == ItemUsePhase::Start {
        CHARGES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, now);
        return ItemUseResult::Start(USE_TICKS);
    }
    let started = CHARGES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
    let Some(started) = started else {
        return ItemUseResult::Handled;
    };
    if ctx.phase != ItemUsePhase::Release || player.player_fall_flying() == Some(true) {
        return ItemUseResult::Handled;
    }
    let (Some(v), Some(body), Some(eye), Some(before)) = (
        player.view(),
        player.body(),
        player.eye_height(),
        ctx.stack.read(),
    ) else {
        return ItemUseResult::Handled;
    };
    if !ctx.creative {
        let Some(after) = stacks::require().ok().and_then(|s| s.damage(&before, 1)) else {
            return ItemUseResult::Handled;
        };
        if !ctx.stack.write(&after) {
            return ItemUseResult::Handled;
        }
    }
    // shortcut: the item-use ABI exposes main/offhand but not dominant arm.
    let rot = f64::from(v.head_yaw + if ctx.main_hand { 60. } else { -60. }).to_radians();
    let half = (body.max[0] - body.min[0]) * 0.5;
    let from = add(
        v.position,
        [
            -half * rot.sin(),
            eye - f64::from(0.2_f32),
            half * rot.cos(),
        ],
    );
    let speed = f64::from(charge_power(now.saturating_sub(started))) * 3.;
    let unit = || (super::random(1 << 24) as f64 + 1.) / ((1 << 24) as f64 + 1.);
    let gaussian = || (-2. * unit().ln()).sqrt() * (std::f64::consts::TAU * unit()).cos();
    let motion = aim(v.yaw, v.pitch).map(|x| (x + gaussian() * f64::from(0.0075_f32)) * speed);
    if !spawn(ctx.world, owner, from, motion) {
        if !ctx.creative {
            ctx.stack.write(&before);
        }
        return ItemUseResult::Handled;
    }
    if let Ok(fx) = effects::require() {
        fx.play_sound(
            ctx.world,
            v.position,
            "alexsmobs:giant_squid_tentacle",
            effects::SOUND_PLAYERS,
            1.,
            1. + (super::random(10000) as f32 - super::random(10000) as f32) * 0.00002,
        );
        fx.emit_game_event(
            ctx.world,
            "minecraft:item_interact_finish",
            v.position,
            Some(player.id()),
        );
    }
    ItemUseResult::Handled
}

fn defaults() -> Result<Vec<u8>, RegistrationError> {
    let repair = super::MobNbt::from([(
        "items".into(),
        Value::String("alexsmobs:lost_tentacle".into()),
    )]);
    let components = super::MobNbt::from([
        ("minecraft:max_stack_size".into(), Value::Int(1)),
        ("minecraft:max_damage".into(), Value::Int(450)),
        ("minecraft:damage".into(), Value::Int(0)),
        ("minecraft:repairable".into(), Value::Compound(repair)),
    ]);
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("components".into(), Value::Compound(components)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: ITEM,
            display_name: "Squid Grapple",
            carrier: "minecraft:paper",
            model: "minecraft:item/crossbow",
        },
        &defaults()?,
    )?;
    interaction::require()
        .map_err(missing)?
        .item_use_animation(reg, ITEM, USE_TICKS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charge_pull_and_attachment_match_release() {
        for (ticks, expected) in [(0, 0.), (10, 0.4375), (20, 1.), (40, 1.)] {
            assert!((charge_power(ticks) - expected).abs() < 1e-6);
        }
        assert!((pull_strength([0.; 3]) - 0.2).abs() < 1e-6);
        assert!((pull_strength([1., 0., 0.]) - 0.1334).abs() < 1e-6);
        assert_eq!(pull_strength([4., 0., 0.]), 0.);
        let face = face_at([-1., 0.5, 0.5], [2., 0., 0.], [0.; 3], [1.; 3], 0.5);
        assert_eq!(face, [-1, 0, 0]);
        let a = Attachment {
            block: [3, 4, 5],
            face,
        };
        assert!((a.position()[0] - 2.95).abs() < 1e-6);
        assert_eq!(a.position()[1], 4.5);
    }

    #[test]
    fn four_hooks_replace_in_round_robin_and_old_removal_cannot_clear_new() {
        let mut slots = Slots::default();
        for token in 0..4 {
            assert_eq!(slots.insert(token), token as usize);
        }
        assert_eq!(slots.insert(4), 0);
        assert!(!slots.owns(0, 0));
        slots.remove(0, 0);
        assert!(slots.owns(0, 4));
        assert_eq!(slots.insert(5), 1);
        slots.remove(2, 2);
        assert_eq!(slots.insert(6), 2);
        assert_eq!(slots.insert(7), 2);
    }

    #[test]
    fn grapple_durability_repair_and_recipe() {
        let nbt: super::super::MobNbt = fastnbt::from_bytes(&defaults().unwrap()).unwrap();
        let Value::Compound(c) = &nbt["components"] else {
            panic!("components")
        };
        assert_eq!(c["minecraft:max_damage"], Value::Int(450));
        assert_eq!(
            c["minecraft:repairable"],
            Value::Compound(super::super::MobNbt::from([(
                "items".into(),
                Value::String("alexsmobs:lost_tentacle".into())
            ),]))
        );
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/squid_grapple.json"
        ))
        .unwrap();
        assert_eq!(recipe["result"]["id"], ITEM);
        assert_eq!(recipe["key"]["T"]["item"], "alexsmobs:lost_tentacle");
        assert_eq!(recipe["pattern"], serde_json::json!(["TTT", "CBC", " C "]));
    }
}
