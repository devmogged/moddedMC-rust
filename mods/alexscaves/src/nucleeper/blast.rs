//! Registered 2.0.2 nuclear radiation burst.
//! The loaded entity envelope is independent of the release block-explosion dispatch.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, ENTITY_NON_LIVING, ENTITY_PLAYER, EntityChange, SET_MOTION},
    content::{Content, World},
    entities::{self, EntitiesExtension, Entity},
    native_entity::{Event, Phase},
    projectile_world::{self, NamedProjectiles, ProjectileFactory, Summon},
    tags,
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "alexscaves:nuclear_explosion";
const NUKE: &str = crate::release_damage_keys::NUKE;
const RAYCAT: &str = "alexscaves:raycat";
const TREMORZILLA: &str = "alexscaves:tremorzilla";
const IMMUNITY_TAG: &str = "alexscaves:resists_radiation";
const RADIATION_TICKS: i32 = 48_000;
const DEFAULT_BOMB_SIZE: f32 = 3.;

static NAMED: OnceLock<NamedProjectiles> = OnceLock::new();

#[derive(Deserialize, Serialize)]
struct Burst {
    actor: String,
    size: f32,
    #[serde(rename = "NoGriefing")]
    no_griefing: bool,
    #[serde(rename = "IntentionalGameDesign")]
    intentional: bool,
    tick: u16,
    #[serde(default)]
    egg_sections_done: u16,
}

impl Burst {
    fn new(size: f32, no_griefing: bool, intentional: bool) -> Option<Self> {
        (size.is_finite() && size > 0. && size <= DEFAULT_BOMB_SIZE).then(|| Self {
            actor: ID.into(),
            size,
            no_griefing,
            intentional,
            tick: 0,
            egg_sections_done: 0,
        })
    }

    fn encode(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }

    fn radius(&self) -> f64 {
        f64::from(self.size.ceil()) * 15.
    }

    fn raw_damage(&self, distance: f64) -> f32 {
        let edge = (self.radius() * 1.5 + 1.) as f32;
        let strength = if self.size <= 1.5 {
            100.
        } else {
            100. + (self.size - 1.5) * 400.
        };
        (edge - distance as f32) / edge * strength
    }

    fn cause(&self) -> &'static str {
        if self.intentional {
            "minecraft:bad_respawn_point"
        } else {
            NUKE
        }
    }

    fn affect(&self, position: [f64; 3], entity: Entity<'_>) {
        let Some(view) = entity.view() else { return };
        if entity.flags() & ENTITY_ALIVE == 0 {
            return;
        }
        let delta: [f64; 3] = std::array::from_fn(|i| view.position[i] - position[i]);
        let distance = delta
            .into_iter()
            .map(|axis| axis * axis)
            .sum::<f64>()
            .sqrt();
        let mut damage = self.raw_damage(distance);
        let mut knock = self.size
            * if view.kind & ENTITY_PLAYER != 0 {
                0.165
            } else {
                0.33
            };
        if damage > 0. {
            let kind = crate::mob_catalog::logical_entity_id(entity);
            if kind == RAYCAT {
                damage = 0.;
            } else if tags::require()
                .is_ok_and(|api| api.contains("entity_type", IMMUNITY_TAG, kind))
            {
                damage *= 0.25;
                knock *= 0.1;
                if kind == TREMORZILLA {
                    damage = 0.;
                    knock = 0.;
                }
            }
            if damage > 0. {
                entity.hurt(self.cause(), damage);
            }
        }
        let biased = [delta[0], delta[1] + 0.3, delta[2]];
        let length = biased
            .into_iter()
            .map(|axis| axis * axis)
            .sum::<f64>()
            .sqrt();
        let force = f64::from(damage * 0.1 * knock);
        let motion = if length < 1e-4 {
            [0.; 3]
        } else {
            biased.map(|axis| axis / length * force)
        };
        entity.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..Default::default()
        });
        if !self.intentional {
            entity.add_effect(
                crate::radiation::IRRADIATED,
                RADIATION_TICKS,
                if self.size > 1.5 { 2 } else { 1 },
                false,
                true,
            );
        }
    }
}

struct Factory;
impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == ID).then_some(())?;
        Burst::new(1., false, false)?.encode()
    }

    fn summon_payload(kind: &str, source: Summon<'_>) -> Option<Vec<u8>> {
        (kind == ID).then_some(())?;
        Burst::new(
            source.number("Size").unwrap_or(1.) as f32,
            source.number("NoGriefing").is_some_and(|flag| flag != 0.),
            source
                .number("IntentionalGameDesign")
                .is_some_and(|flag| flag != 0.),
        )?
        .encode()
    }
}

pub(super) fn require(_: Content) -> Result<(), InterfaceUnavailable> {
    let api = entities::require()?;
    for extension in [
        EntitiesExtension::Damage,
        EntitiesExtension::Carriers,
        EntitiesExtension::Movement,
    ] {
        api.require_extension(extension)?;
    }
    tags::require()?;
    projectile_world::require_named_actors()?;
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    width: f32,
    height: f32,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    NAMED
        .set(projectile_world::require_named().map_err(missing)?)
        .map_err(|_| RegistrationError::DuplicateId)?;
    projectile_world::require_named_actors()
        .map_err(missing)?
        .register_physical::<Factory>(reg, ID, width, height)
}

pub(super) fn launch(world: World<'_>, mob: Entity<'_>, charged: bool) -> bool {
    mob.view()
        .is_some_and(|view| launch_at(world, view.position, if charged { 1.75 } else { 1. }))
}

pub(crate) fn launch_bomb(world: World<'_>, position: [f64; 3]) -> bool {
    launch_at(world, position, DEFAULT_BOMB_SIZE)
}

pub(crate) fn launch_furnace(world: World<'_>, position: [f64; 3]) -> bool {
    launch_at(world, position, 0.75)
}

fn launch_at(world: World<'_>, position: [f64; 3], size: f32) -> bool {
    let (Some(named), Some(uuid)) = (NAMED.get(), crate::abyssal_waves::new_uuid(world)) else {
        return false;
    };
    let no_griefing = moddedmc_api::mobs::require()
        .ok()
        .and_then(|api| api.boolean_gamerule(world, "minecraft:mob_griefing"))
        != Some(true);
    Burst::new(size, no_griefing, false)
        .and_then(|burst| burst.encode())
        .is_some_and(|payload| named.spawn(world, ID, uuid, position, &payload))
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(mut burst) = event
        .actor
        .data()
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<Burst>(bytes).ok())
    else {
        return false;
    };
    if burst.actor != ID {
        return false;
    }
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        super::egg_hatch::release(&event.actor.uuid);
    }
    if matches!(event.phase, Phase::Tick) {
        let actor = event.actor.entity;
        let terrain = !burst.no_griefing
            && moddedmc_api::mobs::require()
                .ok()
                .and_then(|api| api.boolean_gamerule(event.world, "minecraft:mob_griefing"))
                == Some(true);
        if !burst.size.is_finite()
            || !(0. < burst.size && burst.size <= DEFAULT_BOMB_SIZE)
            || burst.tick >= if burst.size > 2. { 180 } else { 80 }
            || (burst.tick >= 40
                && (!terrain || super::egg_hatch::done(burst.size, burst.egg_sections_done)))
        {
            super::egg_hatch::release(&event.actor.uuid);
            actor.discard();
            return true;
        }
        let (Some(view), Some(body), Ok(api)) = (actor.view(), actor.body(), entities::require())
        else {
            return true;
        };
        if terrain {
            super::egg_hatch::tick(
                event.world,
                actor,
                event.actor.uuid,
                moddedmc_api::Pos::from_coords(view.position),
                burst.size,
                burst.tick,
                &mut burst.egg_sections_done,
            );
        }
        let radius = burst.radius();
        let extent = [radius * 1.5, radius * 0.6, radius * 1.5];
        for id in api.entities_matching(
            event.world,
            std::array::from_fn(|i| body.min[i] - extent[i]),
            std::array::from_fn(|i| body.max[i] + extent[i]),
            actor.id(),
            ENTITY_NON_LIVING,
        ) {
            api.with_entity(event.world, id, |entity| {
                burst.affect(view.position, entity)
            });
        }
        burst.tick = burst.tick.saturating_add(1);
        if let Some(data) = burst.encode() {
            event.actor.set_data(&data);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_original_charge_changes_peak_falloff_and_radiation_envelope() {
        let normal = Burst::new(1., true, false).unwrap();
        let powered = Burst::new(1.75, true, false).unwrap();
        assert_eq!((normal.radius(), powered.radius()), (15., 30.));
        assert_eq!(normal.raw_damage(0.), 100.);
        assert_eq!(powered.raw_damage(0.), 200.);
        assert_eq!(normal.raw_damage(23.5), 0.);
        assert_eq!(powered.raw_damage(46.), 0.);
        assert_eq!(normal.raw_damage(11.75), 50.);
        assert_eq!(powered.raw_damage(23.), 100.);
    }

    #[test]
    fn bomb_uses_default_size_three_and_old_bursts_still_decode() {
        let bomb = Burst::new(DEFAULT_BOMB_SIZE, false, false).unwrap();
        assert_eq!(bomb.radius(), 45.);
        assert_eq!(bomb.raw_damage(0.), 700.);
        let bytes = fastnbt::to_bytes(&fastnbt::nbt!({
            "actor": ID, "size": 1.75f32, "NoGriefing": 1i8,
            "IntentionalGameDesign": 0i8, "tick": 38i8, "egg_sections_done": 112i8
        }))
        .unwrap();
        let old: Burst = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!((old.tick, old.egg_sections_done), (38, 112));
    }
}
