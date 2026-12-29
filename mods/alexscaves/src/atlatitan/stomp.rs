//! The adult's paid mounted charge, released frame-30 Stomp, and exact terrain selection.
mod crushed;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_PLAYER, EntityChange, NativeTerrainCell, SET_BODY_YAW, SET_HEAD_YAW,
        SET_YAW,
    },
    content::{self, Content, World, WorldExtension, state_properties},
    effects,
    entities::{self, Entity},
    mobs, tags,
};

use crate::terrain_actor::Key;
pub use crushed::{Factory, ID, actor_event, register_kind};

const TRIGGER: &str = "alexscaves:atlatitan_stomp";
const RADIUS: i32 = 15;
const FRAME: u8 = 30;
const ANIMATION_LENGTH: u8 = 50;
const MAX_HEIGHT: i32 = 6;
const GROUP: usize = 17;

#[derive(Default)]
struct Charge {
    meter: f32,
    frame: u8,
    last: Option<i64>,
}

#[derive(Clone, Copy)]
struct Impact {
    actor: i32,
    tick: i64,
}

static MAX_RESISTANCE: OnceLock<i32> = OnceLock::new();
static CHARGES: LazyLock<Mutex<HashMap<Key, Charge>>> = LazyLock::new(Mutex::default);
static IMPACTS: LazyLock<Mutex<HashMap<Key, Impact>>> = LazyLock::new(Mutex::default);

impl Charge {
    fn arm(&mut self) -> bool {
        if self.frame == 0 && self.meter >= 1.0 {
            self.meter = 0.0;
            self.frame = 1;
            true
        } else {
            false
        }
    }

    fn advance(&mut self, now: i64, ridden: bool) -> bool {
        if self.last == Some(now) {
            return false;
        }
        if self.last.is_some_and(|last| now.saturating_sub(last) > 1) {
            *self = Self::default();
        }
        self.last = Some(now);
        self.meter = if ridden {
            (self.meter + 0.0025).min(1.0)
        } else {
            0.0
        };
        let impact = self.frame == FRAME;
        if self.frame != 0 {
            self.frame = (self.frame + 1) % (ANIMATION_LENGTH + 1);
        }
        impact
    }
}

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::BlastResistance,
        WorldExtension::CollisionShape,
        WorldExtension::DescribeState,
        WorldExtension::DimensionMinimumY,
    ] {
        content.require_extension(extension)?;
    }
    state_properties::require()?;
    tags::require()?;
    effects::require()?.require_entity_sound()?;
    MAX_RESISTANCE.get_or_init(|| {
        crate::discovery::startup_setting(
            crate::release_settings::ATLATITAN_MAX_EXPLOSION_RESISTANCE,
        )
    });
    crushed::require()
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_criterion_trigger(reg, TRIGGER)
}

fn identity(world: World<'_>, api: mobs::Mobs, mob: Entity<'_>) -> Option<Key> {
    Some((world.dimension_id()?, api.uuid(mob)?))
}

fn rider(world: World<'_>, api: mobs::Mobs, mount: Entity<'_>) -> Option<i32> {
    let id = *api.passengers(mount).first()?;
    entities::require().ok()?.with_entity(world, id, |player| {
        (player.flags() & ENTITY_ALIVE != 0
            && player
                .view()
                .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
            && player.vehicle() == Some(mount.id()))
        .then_some(id)
    })?
}

pub fn on_action(world: World<'_>, mount: Entity<'_>, player: Entity<'_>, api: mobs::Mobs) {
    if player.vehicle() != Some(mount.id())
        || api.passengers(mount).first() != Some(&player.id())
        || api.age(mount).is_none_or(|age| age < 0)
        || mount.flags() & ENTITY_ALIVE == 0
    {
        return;
    }
    let (Some(key), Some(view)) = (identity(world, api, mount), player.view()) else {
        return;
    };
    if CHARGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&key)
        .is_some_and(Charge::arm)
    {
        mount.change(&EntityChange {
            mask: SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
            yaw: view.head_yaw,
            head_yaw: view.head_yaw,
            body_yaw: view.head_yaw,
            ..Default::default()
        });
    }
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(api), Some(now)) = (mobs::require(), world.game_time()) else {
        return;
    };
    let Some(key) = identity(world, api, mob) else {
        return;
    };
    let ridden = mob.flags() & ENTITY_ALIVE != 0 && rider(world, api, mob).is_some();
    let mut charges = CHARGES.lock().unwrap_or_else(PoisonError::into_inner);
    if now % 128 == 0 {
        charges.retain(|(dimension, _), charge| {
            *dimension != key.0
                || charge
                    .last
                    .is_some_and(|last| now.saturating_sub(last) < 128)
        });
    }
    if !ridden && !charges.contains_key(&key) {
        return;
    }
    let charge = charges.entry(key).or_default();
    let impact = charge.advance(now, ridden);
    if !ridden && charge.frame == 0 {
        charges.remove(&key);
    }
    drop(charges);
    if impact {
        IMPACTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                key,
                Impact {
                    actor: mob.id(),
                    tick: now,
                },
            );
        HAS_IMPACTS.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn inside(dx: i32, dy: i32, dz: i32) -> bool {
    dx * dx + dy * dy + dz * dz <= RADIUS * RADIUS
}

fn select(world: World<'_>, base: Pos, height: i32) -> Vec<NativeTerrainCell> {
    let (Ok(content), Ok(props), Ok(tags)) = (
        content::require(),
        state_properties::require(),
        tags::require(),
    ) else {
        return Vec::new();
    };
    let limit = MAX_RESISTANCE
        .get()
        .copied()
        .unwrap_or(crate::release_settings::ATLATITAN_MAX_EXPLOSION_RESISTANCE.default)
        as f32;
    let mut cells = Vec::new();
    for dx in -RADIUS..=RADIUS {
        for dz in -RADIUS..=RADIUS {
            if !inside(dx, height, dz) {
                continue;
            }
            let position = Pos {
                x: base.x + dx,
                y: base.y + height,
                z: base.z + dz,
            };
            let Some(state) = world.block_state(position) else {
                continue;
            };
            if props
                .get(state)
                .is_none_or(|properties| properties.replaceable)
                || world
                    .blast_resistance(position)
                    .is_none_or(|resistance| resistance > limit)
                || world.block_entity(position).is_some()
            {
                continue;
            }
            let Some(selector) = content.describe_state(state) else {
                continue;
            };
            let id = selector.split('[').next().unwrap_or(&selector);
            if matches!(
                id,
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            ) || tags.contains("block", "alexscaves:unmovable", id)
            {
                continue;
            }
            cells.push(NativeTerrainCell { position, state });
        }
    }
    cells
}

fn impact(world: World<'_>, mob: Entity<'_>, api: mobs::Mobs) {
    let (Some(view), Ok(fx), Ok(es)) = (mob.view(), effects::require(), entities::require()) else {
        return;
    };
    fx.play_entity_sound(world, mob.id(), TRIGGER, effects::SOUND_NEUTRAL, 3.0, 1.0);
    fx.screen_shake(world, mob.id(), 24.0, 4.0, 0, 0.45);
    let controller = rider(world, api, mob);
    if controller.is_some() || api.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true) {
        let [x, y, z] = view.position.map(|coordinate| coordinate.floor() as i32);
        // The released body samples its leg solver on uneven ground. The
        // native carrier starts at its real foot level; we don't guess a pose.
        let base = Pos { x, y, z };
        for height in 0..=MAX_HEIGHT {
            for group in select(world, base, height).chunks(GROUP) {
                crushed::capture(world, mob, base, height, group, controller.is_none());
            }
        }
    }
    for passenger in api.passengers(mob) {
        es.with_entity(world, passenger, |player| {
            if player
                .view()
                .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
                && player.vehicle() == Some(mob.id())
            {
                api.fire_criterion_trigger(player, TRIGGER, "{}");
            }
        });
    }
}

static HAS_IMPACTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn publish_ready(world: World<'_>) {
    if !HAS_IMPACTS.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let (Some(dimension), Some(now), Ok(entities), Ok(api)) = (
        world.dimension_id(),
        world.game_time(),
        entities::require(),
        mobs::require(),
    ) else {
        return;
    };
    let impacts = {
        let mut map = IMPACTS.lock().unwrap_or_else(PoisonError::into_inner);
        let impacts = map
            .extract_if(|(dim, _), _| *dim == dimension)
            .collect::<Vec<_>>();
        if map.is_empty() {
            HAS_IMPACTS.store(false, std::sync::atomic::Ordering::Release);
        }
        impacts
    };
    for (key, pending) in impacts {
        if now.saturating_sub(pending.tick) > 1 {
            continue;
        }
        entities.with_entity(world, pending.actor, |mob| {
            if mob.flags() & ENTITY_ALIVE != 0 && identity(world, api, mob) == Some(key) {
                impact(world, mob, api);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charge_can_only_arm_after_loaded_ridden_ticks_and_hits_at_frame_thirty() {
        let mut charge = Charge::default();
        for time in 1..100 {
            assert!(!charge.advance(time, true));
        }
        assert!(!charge.arm());
        for time in 100..=420 {
            assert!(!charge.advance(time, true));
            assert!(!charge.advance(time, true));
        }
        assert!(charge.arm());
        assert!(!charge.arm());
        for time in 421..450 {
            assert!(!charge.advance(time, true));
        }
        assert!(charge.advance(450, true));
        assert!(!charge.advance(450, true));
        assert!(!charge.arm());
        assert!(!charge.advance(510, false));
        assert!(!charge.arm());
    }

    #[test]
    fn released_range_includes_layer_height_and_not_all_horizontal_corners() {
        assert!(inside(15, 0, 0));
        assert!(!inside(15, 1, 0));
        assert!(inside(12, 5, 6));
        assert!(!inside(12, 6, 8));
        assert!(!inside(15, 0, 15));
    }
}
