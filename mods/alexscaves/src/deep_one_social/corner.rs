//! The original cornered exit uses a physical ink projectile, or the Mage's own escape.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, PoisonError, Weak},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects::{self, CloudParticle, CloudTimedEffect, RegisteredCloudGroup, SOUND_HOSTILE},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAi, StatefulGoal, goal_control},
    mobs::{self, MobsExtension, ProjectileImpact},
};

use crate::{abyssal_water_bolt, deep_one_barter, deep_one_mage, deep_one_reputation, mob_catalog};

const INK: &str = "alexscaves:deep_one_ink";
const BLINDNESS: &str = "minecraft:blindness";
const VANILLA_THROW: &str = "minecraft:entity.witch.throw";
const INK_EFFECTS: [CloudTimedEffect<'_>; 2] = [
    CloudTimedEffect {
        id: BLINDNESS,
        ticks: 100,
        amplifier: 0,
    },
    CloudTimedEffect {
        id: "minecraft:glowing",
        ticks: 300,
        amplifier: 0,
    },
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Projectiles)?;
    entities.require_opaque_data()?;
    content::require()?.require_extension(WorldExtension::Dimension)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    crate::ink_bombs::require()
}

const ESCAPE_KEY: u64 = 0x646f_2d65_7363_6170;

type ActorKey = (&'static str, i32, [u8; 16]);
type Cell = Mutex<Option<Visitor>>;
static CORNERS: LazyLock<Mutex<HashMap<ActorKey, Weak<Cell>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Visitor {
    id: i32,
    uuid: [u8; 16],
}

impl Visitor {
    fn current(player: Entity<'_>) -> Option<Self> {
        player.as_player()?;
        Some(Self {
            id: player.id(),
            uuid: mobs::require().ok()?.uuid(player)?,
        })
    }
}

fn actor_key(world: World<'_>, mob: Entity<'_>) -> Option<ActorKey> {
    Some((
        world.dimension_id()?,
        mob.id(),
        mobs::require().ok()?.uuid(mob)?,
    ))
}

struct Binding {
    actor: ActorKey,
    cell: Option<Arc<Cell>>,
}

impl Drop for Binding {
    fn drop(&mut self) {
        let mut corners = CORNERS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(cell) = self.cell.take() else {
            return;
        };
        let identity = Arc::downgrade(&cell);
        // Release this binding's real strong owner while the same map lock
        // still excludes another binding or concurrent retirement. Otherwise
        // two Drop bodies could both observe two not-yet-dropped fields.
        drop(cell);
        if identity.strong_count() == 0
            && corners
                .get(&self.actor)
                .is_some_and(|current| current.ptr_eq(&identity))
        {
            corners.remove(&self.actor);
        }
    }
}

/// A cornered visitor is actor-bound but deliberately not persistent across a
/// new entity load. Both native selector instances retain the same live cell.
#[derive(Default)]
pub(super) struct Lease(Option<Binding>);

impl Lease {
    fn cell(&mut self, world: World<'_>, mob: Entity<'_>) -> Option<&Cell> {
        let actor = actor_key(world, mob)?;
        self.bind(actor);
        self.0.as_ref()?.cell.as_deref()
    }

    fn bind(&mut self, actor: ActorKey) {
        if self.0.as_ref().is_none_or(|binding| binding.actor != actor) {
            self.0 = None;
            let cell = {
                let mut corners = CORNERS.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(cell) = corners.get(&actor).and_then(Weak::upgrade) {
                    cell
                } else {
                    let cell = Arc::new(Mutex::new(None));
                    corners.insert(actor, Arc::downgrade(&cell));
                    cell
                }
            };
            self.0 = Some(Binding {
                actor,
                cell: Some(cell),
            });
        }
    }

    fn retained(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
    ) -> Option<(ActorKey, Option<Visitor>)> {
        let actor = actor_key(world, mob)?;
        self.bind(actor);
        let binding = self.0.as_ref()?;
        let visitor = *binding
            .cell
            .as_ref()?
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Some((actor, visitor))
    }

    pub(super) fn pending(&mut self, world: World<'_>, mob: Entity<'_>) -> Option<bool> {
        self.retained(world, mob)
            .map(|(_, visitor)| visitor.is_some())
    }

    pub(super) fn remember(&mut self, world: World<'_>, mob: Entity<'_>, player: Entity<'_>) {
        let Some(visitor) = Visitor::current(player) else {
            return;
        };
        if let Some(cell) = self.cell(world, mob) {
            // Do not replace an outstanding cornered visitor.
            let _ = cell
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert(visitor);
        }
    }

    fn clear(&self, actor: ActorKey, visitor: Visitor) {
        // A stale stop must not rebind and erase a different world's visitor.
        if let Some(cell) = self
            .0
            .as_ref()
            .filter(|binding| binding.actor == actor)
            .and_then(|binding| binding.cell.as_deref())
        {
            let mut current = cell.lock().unwrap_or_else(PoisonError::into_inner);
            if *current == Some(visitor) {
                *current = None;
            }
        }
    }
}

pub(super) fn register(
    goals: mob_ai::StatefulGoals,
    reg: &mut Registry<'_>,
    kind: &str,
) -> Result<(), RegistrationError> {
    goals.add::<Escape>(
        reg,
        &Goal {
            kind,
            key: ESCAPE_KEY,
            priority: 3,
            controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
        },
    )
}

fn eligible(world: World<'_>, mob: Entity<'_>, visitor: Visitor) -> bool {
    if deep_one_barter::combat_locked(world, mob) {
        return false;
    }
    let (Some(origin), Ok(api), Ok(mobs)) = (mob.view(), entities::require(), mobs::require())
    else {
        return false;
    };
    api.with_entity(world, visitor.id, |player| {
        Visitor::current(player) == Some(visitor)
            && player.flags() & ENTITY_ALIVE != 0
            && mobs.game_mode(player).is_some_and(|mode| mode != 3)
            && player.view().is_some_and(|at| {
                deep_one_reputation::distance2(at.position, origin.position) < 100.
            })
    })
    .unwrap_or(false)
}

#[derive(Default)]
struct Escape {
    lease: Lease,
    active: Option<(ActorKey, Visitor)>,
    state: Cornered,
}

impl StatefulGoal for Escape {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.active = self.lease.retained(world, mob).and_then(|(actor, visitor)| {
            visitor
                .filter(|visitor| eligible(world, mob, *visitor))
                .map(|visitor| (actor, visitor))
        });
        self.active.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.active.is_some_and(|(actor, visitor)| {
            actor_key(world, mob) == Some(actor)
                && self.lease.retained(world, mob) == Some((actor, Some(visitor)))
                && eligible(world, mob, visitor)
        })
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.state = Cornered::default();
        if self.active.is_none_or(|(actor, _)| actor_key(world, mob) != Some(actor)) {
            return;
        }
        if let Ok(ai) = mob_ai::require() {
            // Keep the existing native corner entry's ground-controller
            // approximation, but only after the released priority-three
            // goal is actually selected.
            ai.stop(mob);
            ai.set_navigator(mob, moddedmc_api::abi::MobNavigator::Ground);
        }
    }

    fn stop(&mut self, _: World<'_>, _: Entity<'_>) {
        if let Some((actor, visitor)) = self.active.take() {
            self.lease.clear(actor, visitor);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some((actor, visitor)), Ok(api), Ok(ai)) =
            (self.active, entities::require(), mob_ai::require())
        else {
            return;
        };
        if actor_key(world, mob) != Some(actor)
            || self.lease.retained(world, mob) != Some((actor, Some(visitor)))
            || !eligible(world, mob, visitor)
        {
            return;
        }
        api.with_entity(world, visitor.id, |player| {
            if Visitor::current(player) == Some(visitor) {
                self.state.tick(world, mob, player, ai);
            }
        });
    }
}

struct Cornered {
    bomb_delay: i16,
    blinded_ticks: i16,
    animation_started: Option<i64>,
}

impl Default for Cornered {
    fn default() -> Self {
        Self {
            bomb_delay: 10,
            blinded_ticks: 20,
            animation_started: None,
        }
    }
}

impl Cornered {
    fn tick(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        player: Entity<'_>,
        ai: MobAi,
    ) {
        if let Some((view, eyes)) = player.view().zip(player.eye_height()) {
            let [x, y, z] = view.position;
            ai.look_at(mob, [x, y + eyes, z]);
        }
        self.bomb_delay = self.bomb_delay.saturating_sub(1);
        if effects::require().is_ok_and(|fx| fx.effect_instance(player, BLINDNESS).is_some()) {
            if self.blinded_ticks < 0 {
                mob.discard();
            } else {
                self.blinded_ticks -= 1;
            }
            return;
        }
        if self.bomb_delay >= 0 {
            return;
        }
        let Some(now) = world.game_time() else { return };
        // The Goal evaluates on reduced ticks, but the entity animation
        // itself advances on each ordinary world tick.
        let animation = now.saturating_sub(*self.animation_started.get_or_insert(now));
        if mob_catalog::logical_entity_id(mob) == deep_one_mage::ID {
            ai.stop(mob);
            if animation > 50 {
                mob.discard();
            }
        } else if animation > 10 && throw_ink(world, mob, player) {
            self.bomb_delay = 10;
            self.blinded_ticks = 0;
            self.animation_started = None;
        }
    }
}

fn throw_ink(world: World<'_>, mob: Entity<'_>, player: Entity<'_>) -> bool {
    let (Ok(api), Ok(mobs), Some(own), Some(at), Some(eyes), Some(player_eyes)) = (
        entities::require(),
        mobs::require(),
        mob.view(),
        player.view(),
        mob.eye_height(),
        player.eye_height(),
    ) else {
        return false;
    };
    let mut aim: [f64; 3] =
        std::array::from_fn(|i| at.position[i] + at.motion[i] - own.position[i]);
    aim[1] += player_eyes - eyes;
    let speed = 0.5 + 0.2 * aim[0].hypot(aim[1]).hypot(aim[2]) as f32;
    let Some(velocity) = abyssal_water_bolt::shot_velocity(world, aim, speed, 12.) else {
        return false;
    };
    let [x, y, z] = own.position;
    let Some(id) = api.spawn_projectile(
        world,
        "minecraft:snowball",
        mob.id(),
        None,
        [x, y + eyes - f64::from(0.1_f32), z],
        velocity,
    ) else {
        return false;
    };
    if api.with_entity(world, id, |projectile| {
        if projectile.set_opaque_data(INK, &[1]) {
            return true;
        }
        projectile.discard();
        false
    }) != Some(true)
    {
        return false;
    }
    if let Ok(fx) = effects::require() {
        let pitch = 0.8 + 0.4 * mob.combat_random_float().unwrap_or(0.5);
        fx.play_sound(world, own.position, VANILLA_THROW, SOUND_HOSTILE, 1., pitch);
    }
    if let Some(uuid) = mobs.uuid(player) {
        deep_one_reputation::apply_delta(world, own.position, uuid, -1);
    }
    true
}

pub(crate) fn ink_impact(event: &ProjectileImpact<'_>) -> bool {
    let original_ink = event.projectile.opaque_data(INK).as_deref() == Some(&[1]);
    let glowing = if original_ink {
        false
    } else if let Some(payload) = crate::ink_bombs::payload(event.projectile) {
        payload.glowing
    } else {
        return false;
    };
    // Resolve an actual contact and remove the marked carrier once; never
    // let the native Snowball path add unrelated damage or a second impact.
    if !event.projectile.discard() || event.world_border {
        return true;
    }
    if let Some(rider) = event.target.and_then(crate::submarine::ink_blackout)
        && let Ok(api) = entities::require()
    {
        api.with_entity(event.world, rider, |player| {
            if player.as_player().is_some() {
                apply_ink(player);
                if glowing {
                    player.add_effect("minecraft:glowing", 300, 0, false, true);
                }
            }
        });
    }
    if let Some(target) = event.target
        && (target.as_player().is_some()
            || target
                .view()
                .is_some_and(|at| at.kind & entities::ENTITY_LIVING != 0))
    {
        apply_ink(target);
    }
    if let Ok(fx) = effects::require() {
        let item = if glowing {
            crate::ink_bombs::GLOW_ID
        } else {
            crate::ink_bombs::ID
        };
        if let Ok(shards) = fastnbt::to_bytes(&fastnbt::nbt!({ "id": item, "count": 1_i32 })) {
            fx.item_stack_particles(
                event.world,
                &shards,
                event.position,
                [0.04; 3],
                0.08,
                8,
                None,
            );
        }
        let [x, y, z] = event.position;
        let (particle, len) = if glowing {
            (CloudParticle::GlowSquidInk, 2)
        } else {
            (CloudParticle::SquidInk, 1)
        };
        fx.spawn_registered_cloud_group(
            event.world,
            [x, y + f64::from(0.2_f32), z],
            &RegisteredCloudGroup {
                effects: &INK_EFFECTS[..len],
                particle,
                color: 0,
                lifetime: 60,
                radius: 2.,
                wait: 0,
                reapply: 20,
            },
        );
    }
    true
}

fn apply_ink(target: Entity<'_>) {
    target.add_effect(BLINDNESS, 100, 0, false, true);
    let creative = target.as_player().is_some()
        && mobs::require().is_ok_and(|api| api.game_mode(target) == Some(1));
    if !creative {
        target.remove_effect("minecraft:night_vision");
        target.remove_effect("minecraft:conduit_power");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_live_actor_entries_share_and_retain_the_corner() -> Result<(), &'static str> {
        let actor = ("minecraft:overworld", i32::MAX, [91; 16]);
        let visitor = Visitor { id: 12, uuid: [92; 16] };
        let mut follow = Lease::default();
        follow.bind(actor);
        let mut escape = Lease::default();
        escape.bind(actor);
        {
            let first = follow
                .0
                .as_ref()
                .and_then(|binding| binding.cell.as_ref())
                .ok_or("follow binding")?;
            let second = escape
                .0
                .as_ref()
                .and_then(|binding| binding.cell.as_ref())
                .ok_or("escape binding")?;
            assert!(Arc::ptr_eq(first, second));
            *first.lock().unwrap_or_else(PoisonError::into_inner) = Some(visitor);
        }

        // A different UUID in the same dimension/runtime slot has no corner.
        let mut another = Lease::default();
        another.bind((actor.0, actor.1, [93; 16]));
        assert_eq!(
            *another
                .0
                .as_ref()
                .and_then(|binding| binding.cell.as_ref())
                .ok_or("distinct actor binding")?
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            None
        );

        // Wrong actor or visitor must not clear a live pending lease.
        escape.clear((actor.0, actor.1, [93; 16]), visitor);
        escape.clear(actor, Visitor { id: visitor.id, uuid: [94; 16] });
        assert_eq!(
            *escape
                .0
                .as_ref()
                .and_then(|binding| binding.cell.as_ref())
                .ok_or("escape binding")?
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            Some(visitor)
        );

        // Destroying one selector instance does not erase the other's cell.
        drop(follow);
        let mut replacement = Lease::default();
        replacement.bind(actor);
        {
            let first = replacement
                .0
                .as_ref()
                .and_then(|binding| binding.cell.as_ref())
                .ok_or("replacement binding")?;
            let second = escape
                .0
                .as_ref()
                .and_then(|binding| binding.cell.as_ref())
                .ok_or("escape binding")?;
            assert!(Arc::ptr_eq(first, second));
            assert_eq!(
                *first.lock().unwrap_or_else(PoisonError::into_inner),
                Some(visitor)
            );
        }
        drop(escape);
        drop(replacement);
        assert!(
            !CORNERS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&actor)
        );

        // No saved actor state is recreated by a new pair after teardown.
        let mut fresh = Lease::default();
        fresh.bind(actor);
        assert_eq!(
            *fresh
                .0
                .as_ref()
                .and_then(|binding| binding.cell.as_ref())
                .ok_or("fresh binding")?
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            None
        );
        Ok(())
    }

    #[test]
    fn simultaneous_retirement_removes_the_last_weak_actor_key() {
        let actor = ("minecraft:overworld", i32::MAX - 1, [95; 16]);
        let mut first = Lease::default();
        first.bind(actor);
        let mut second = Lease::default();
        second.bind(actor);
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let _first = scope.spawn(|| {
                barrier.wait();
                drop(first);
            });
            let _second = scope.spawn(|| {
                barrier.wait();
                drop(second);
            });
        });
        assert!(
            !CORNERS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&actor)
        );
    }
}
