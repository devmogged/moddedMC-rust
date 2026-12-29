//! The original cornered exit uses a physical ink projectile, or the Mage's own escape.

use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    effects::{self, CloudParticle, CloudTimedEffect, RegisteredCloudGroup, SOUND_HOSTILE},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::MobAi,
    mobs::{self, MobsExtension, ProjectileImpact},
};

use crate::{abyssal_water_bolt, deep_one_mage, deep_one_reputation, mob_catalog};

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
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Projectiles)?;
    entities.require_extension(EntitiesExtension::ProjectileIdentity)?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectiles)?;
    entities.require_opaque_data()?;
    crate::ink_bombs::require()
}

pub(super) struct Cornered {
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
    pub(super) fn tick(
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
    let owner = event.target.and_then(|_| {
        event
            .projectile
            .projectile_owner()
            .zip(event.projectile.projectile_owner_uuid())
    });
    // Resolve an actual contact and remove the marked carrier once; never
    // let the native Snowball path add unrelated damage or a second impact.
    if !event.projectile.discard() || event.world_border {
        return true;
    }
    // The synchronous impact still lends the actual direct projectile after
    // its one-shot removal. Use only the same resolved live owner, never a
    // substituted attacker. Like the release, ink follows even rejected harm.
    if let (Some(target), Some((owner_id, owner_uuid)), Ok(api), Ok(mobs)) =
        (event.target, owner, entities::require(), mobs::require())
    {
        let _ = api.with_entity(event.world, owner_id, |owner| {
            if owner.flags() & ENTITY_ALIVE != 0
                && mobs.uuid(owner) == Some(owner_uuid)
                && (owner.as_player().is_some()
                    || owner
                        .view()
                        .is_some_and(|at| at.kind & entities::ENTITY_LIVING != 0))
            {
                let _ = mobs.hurt_from(target, event.projectile, owner, "minecraft:thrown", 0.);
            }
        });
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
