//! Released Nucleeper chase, Raycat counterplay, fuse and post-fuse actor.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, MobNavigator},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    mob_ai::{
        self, Goal, MobAi, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control,
    },
    mobs, stacks, tags,
};

pub(crate) mod blast;
mod egg_hatch;
mod fuse;
use fuse::{Live, Saved, Step};

pub(crate) const ID: &str = "alexscaves:nucleeper";
const RAYCAT: &str = "alexscaves:raycat";
const CUE: &str = "alexscaves:nucleeper_charge";
const IGNITERS: &str = "minecraft:creeper_igniters";
const LIGHTNING: &str = "minecraft:lightning_bolt";

// Keep the native session ID and exact physical UUID. A reused ID or a cold
// replacement must not inherit an earlier Nucleeper's live trigger.
type Key = (&'static str, i32, [u8; 16]);
static LIVE: LazyLock<Mutex<HashMap<Key, (i64, Live)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static FUSE_TICKS: OnceLock<u32> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    entities::require()?.require_opaque_data()?;
    entities::require()?.require_extension(EntitiesExtension::CollisionBox)?;
    entities::require()?.require_extension(EntitiesExtension::DamageAccepted)?;
    mob_ai::require()?.require_extension(MobAiExtension::RandomGroundAway)?;
    mob_ai::require()?.require_extension(MobAiExtension::VanillaGoals)?;
    mob_ai::require_goal_control()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_timed_goals()?;
    mobs::require_lifecycle()?;
    effects::require()?.require_entity_sound()?;
    interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
    stacks::require()?.require_damage()?;
    tags::require()?;
    blast::require(content)
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    FUSE_TICKS
        .set(crate::discovery::integer_setting(crate::release_settings::NUCLEEPER_FUSE_TIME) as u32)
        .map_err(|_| RegistrationError::DuplicateId)?;
    let ai = mob_ai::require().map_err(unavailable)?;
    ai.replace_goals(reg, ID)?;
    ai.configure_navigator(reg, ID, MobNavigator::Ground)?;
    let goals = mob_ai::require_goals().map_err(unavailable)?;
    goals.add(reg, ID, 0, NativeGoal::Swim)?;
    goals.add(
        reg,
        ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    goals.add(
        reg,
        ID,
        4,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 15.,
        },
    )?;
    goals.add(reg, ID, 5, NativeGoal::LookAround)?;
    let timed = mob_ai::require_timed_goals().map_err(unavailable)?;
    timed.add_target(
        reg,
        ID,
        2,
        NearestTarget {
            target: "minecraft:player",
            check_interval: 10,
            check_visibility: true,
            check_can_navigate: false,
        },
    )?;
    timed.add_stroll(reg, ID, 3, 1., 45)?;
    let stateful = mob_ai::require_stateful_goals().map_err(unavailable)?;
    stateful.add::<Flee>(
        reg,
        &Goal {
            kind: ID,
            key: 0x6e75_636c_6565_7061,
            priority: 1,
            controls: goal_control::MOVE | goal_control::REDUCED_TICK,
        },
    )?;
    stateful.add::<Pursue>(
        reg,
        &Goal {
            kind: ID,
            key: 0x6e75_636c_6565_7070,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
        },
    )?;
    mobs::require_lifecycle().map_err(unavailable)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    interaction::require().map_err(unavailable)?.on_use_mob(
        reg,
        ID,
        crate::mob_catalog::interact,
    )?;
    entities::require()
        .map_err(unavailable)?
        .on_damage_accepted(reg, ID, crate::mob_catalog::accepted_hurt)
}

fn key(world: World<'_>, mob: Entity<'_>) -> Option<Key> {
    Some((
        world.dimension_id()?,
        mob.id(),
        mobs::require().ok()?.uuid(mob)?,
    ))
}

fn with_live(world: World<'_>, mob: Entity<'_>, update: impl FnOnce(&mut Live)) {
    let (Some(key), Some(now)) = (key(world, mob), world.game_time()) else {
        return;
    };
    let mut all = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let (last, current) = all.entry(key).or_default();
    // A resumed chase or flee runs before the body hook; it must not
    // carry an old trigger or final animation from an inactive chunk.
    if now.saturating_sub(*last) > 2 {
        *current = Live::default();
    }
    *last = now;
    update(current);
}

fn arm(world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let mut was_armed = false;
    with_live(world, mob, |live| {
        was_armed = live.active();
        live.armed = true;
    });
    if !was_armed && let Ok(native) = effects::require() {
        native.play_entity_sound(world, mob.id(), CUE, SOUND_HOSTILE, 1., 1.);
    }
}

pub(crate) fn accepted_lightning(mob: Entity<'_>, source: &str) {
    if source == LIGHTNING {
        let mut save = Saved::read(mob);
        if !save.charged {
            save.charged = true;
            save.store(mob);
        }
    }
}

pub(crate) fn ignite(event: &mut UseMob<'_>) -> UseResult {
    use_tagged_igniter(event, arm)
}

/// Both released creeper relatives use the item tag and one native hand wear
/// before starting their own server-side body action.
pub(crate) fn use_tagged_igniter(
    event: &mut UseMob<'_>,
    arm: impl FnOnce(World<'_>, Entity<'_>),
) -> UseResult {
    let (Some(mob), Some(_player), Ok(tags), Some(stack)) =
        (event.mob, event.player, tags::require(), event.stack.read())
    else {
        return UseResult::Pass;
    };
    let Ok(fields) =
        fastnbt::from_bytes::<std::collections::BTreeMap<String, fastnbt::Value>>(&stack)
    else {
        return UseResult::Pass;
    };
    let Some(fastnbt::Value::String(id)) = fields.get("id") else {
        return UseResult::Pass;
    };
    if !tags.contains("item", IGNITERS, id) {
        return UseResult::Pass;
    }
    if !event.creative {
        // Mob use already owns this hand's transaction. Native damage does
        // the single Unbreaking/break calculation on the staged stack.
        let Some(worn) = stacks::require()
            .ok()
            .and_then(|stacks| stacks.damage(&stack, 1))
        else {
            return UseResult::Fail;
        };
        if !event.stack.write(&worn) {
            return UseResult::Fail;
        }
    }
    arm(event.world, mob);
    if let (Ok(native), Some(at)) = (effects::require(), mob.view()) {
        let cue = if id == "minecraft:fire_charge" {
            "minecraft:item.firecharge.use"
        } else {
            "minecraft:item.flintandsteel.use"
        };
        let pitch = 0.8 + event.world.random_float().unwrap_or(0.5) * 0.4;
        native.play_sound(event.world, at.position, cue, SOUND_HOSTILE, 1., pitch);
    }
    UseResult::Success
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(time), Some(key), Some(&ticks)) =
        (world.game_time(), key(world, mob), FUSE_TICKS.get())
    else {
        return;
    };
    if mob.flags() & ENTITY_ALIVE == 0 {
        LIVE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        return;
    }
    let mut saved = Saved::read(mob);
    if saved.charged
        && mob.age().is_some_and(|age| age % 150 == 0)
        && let Ok(api) = mobs::require()
    {
        api.heal(mob, 1.);
    }
    let before = saved;
    let step = {
        let mut all = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        // Drop short-lived state belonging to a despawned mob without
        // persisting arm or fright flags through a chunk cold reload.
        if all.len() > 32 && time.saturating_add(i64::from(mob.id())) % 80 == 0 {
            all.retain(|_, (last, _)| time.saturating_sub(*last) < 80);
        }
        let Some((last, current)) = all.get_mut(&key) else {
            return;
        };
        if time.saturating_sub(*last) > 2 {
            *current = Live::default();
        }
        *last = time;
        let step = current.step(&mut saved, time, ticks);
        if matches!(step, Step::Idle | Step::Disarmed)
            && current.scare_until.is_none_or(|end| end <= time)
        {
            all.remove(&key);
        }
        step
    };
    if saved != before {
        saved.store(mob);
    }
    if matches!(step, Step::Continue | Step::Ready)
        && time.saturating_add(i64::from(mob.id())) % 10 == 0
    {
        crate::nuclear_siren::remote_nucleeper(world, mob);
    }
    if matches!(step, Step::Ready) && blast::launch(world, mob, saved.charged) {
        LIVE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        mob.discard();
    }
}

pub(crate) fn is_sounding(world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(now) = world.game_time() else {
        return false;
    };
    mob.flags() & ENTITY_ALIVE != 0
        && key(world, mob).is_some_and(|key| {
            LIVE.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&key)
                .is_some_and(|(last, state)| now.saturating_sub(*last) <= 2 && state.active())
        })
}

#[derive(Default)]
struct Pursue;

impl StatefulGoal for Pursue {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require().is_ok_and(|ai| ai.target(mob).is_some())
    }
    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Ok(entities), Some(at)) = (mob_ai::require(), entities::require(), mob.view())
        else {
            return;
        };
        let Some(target) = ai.target(mob) else { return };
        entities.with_entity(world, target, |quarry| {
            let (Some(prey), Some(body)) = (quarry.view(), quarry.body()) else {
                return;
            };
            if quarry.flags() & ENTITY_ALIVE == 0 {
                return;
            }
            ai.walk_to(mob, prey.position, 1.);
            let range = 3.5 + body.max[0] - body.min[0];
            if squared(prey.position, at.position) < range * range {
                arm(world, mob);
            }
        });
    }
    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[derive(Default)]
struct Flee {
    chosen: Option<(i32, [f64; 3])>,
    sprinting: bool,
}

fn squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn nearby_cat(world: World<'_>, mob: Entity<'_>, ai: MobAi) -> Option<(i32, [f64; 3], f64)> {
    let api = entities::require().ok()?;
    let at = mob.view()?.position;
    let range = [10., 3., 10.];
    api.entities_matching(
        world,
        std::array::from_fn(|i| at[i] - range[i]),
        std::array::from_fn(|i| at[i] + range[i]),
        mob.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING,
    )
    .into_iter()
    .filter_map(|id| {
        api.with_entity(world, id, |cat| {
            if cat.flags() & ENTITY_ALIVE == 0
                || crate::mob_catalog::logical_entity_id(cat) != RAYCAT
                || !ai.can_see(mob, cat)
            {
                return None;
            }
            let position = cat.view()?.position;
            let distance = squared(position, at);
            (distance < 100.).then_some((id, position, distance))
        })
        .flatten()
    })
    .min_by(|left, right| left.2.total_cmp(&right.2))
}

impl StatefulGoal for Flee {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let Ok(ai) = mob_ai::require() else {
            return false;
        };
        let Some((id, at, original)) = nearby_cat(world, mob, ai) else {
            return false;
        };
        let Some(next) = ai.random_ground_away(mob, 16, 7, at) else {
            return false;
        };
        if squared(next, at) < original {
            return false;
        }
        self.chosen = Some((id, next));
        self.sprinting = false;
        true
    }
    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let (Some((_, next)), Ok(ai)) = (self.chosen, mob_ai::require())
            && !ai.walk_to(mob, next, 1.)
        {
            self.chosen = None;
        }
    }
    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        self.chosen.is_some() && mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some((cat, next)), Some(now)) = (self.chosen, world.game_time()) else {
            return;
        };
        with_live(world, mob, |state| {
            state.scare_until = Some(now.saturating_add(20))
        });
        let sprinting = mob.view().is_some_and(|own| {
            entities::require().is_ok_and(|api| {
                api.with_entity(world, cat, |raycat| {
                    raycat
                        .view()
                        .is_some_and(|view| squared(view.position, own.position) < 49.)
                })
                .unwrap_or(false)
            })
        });
        if sprinting != self.sprinting
            && let Ok(ai) = mob_ai::require()
        {
            self.sprinting = sprinting;
            if !ai.walk_to(mob, next, if sprinting { 1.2 } else { 1. }) {
                self.chosen = None;
            }
        }
    }
    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.chosen = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}
