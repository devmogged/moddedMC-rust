use std::{
    collections::BTreeMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Content, ContentEvent, World, WorldExtension},
    effects::{self, Effects},
    entities::{self, ENTITY_PLAYER, Entities, EntitiesExtension, Entity},
    interaction::Stack,
    mobs::{self, Mobs, MobsExtension, ProjectileStep},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};

use crate::{
    ballistics::{self, Flight, Profile, Segment, Vec3},
    hit_logic::{self, BlockEffect},
};

struct Host {
    content: Content,
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
    stacks: ItemStacks,
    tags: Tags,
}

static HOST: OnceLock<Host> = OnceLock::new();
static ACTIVE: Mutex<Vec<Bullet>> = Mutex::new(Vec::new());
static SEED: AtomicU64 = AtomicU64::new(0);

struct Bullet {
    dimension: &'static str,
    id: i32,
    owner: i32,
    flight: Flight,
    flame: bool,
    impact_roll: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PelletHit {
    target: i32,
    owner: i32,
    carrier: i32,
    damage: f32,
    ignite_ticks: u32,
}

fn combined_pellets(hits: &[PelletHit]) -> BTreeMap<i32, PelletHit> {
    let mut combined: BTreeMap<i32, PelletHit> = BTreeMap::new();
    for &hit in hits {
        combined
            .entry(hit.target)
            .and_modify(|entry| {
                entry.damage += hit.damage;
                entry.ignite_ticks = (entry.ignite_ticks + hit.ignite_ticks).min(100);
                entry.owner = hit.owner;
                entry.carrier = hit.carrier;
            })
            .or_insert(hit);
    }
    combined
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    for extension in [
        WorldExtension::Dimension,
        WorldExtension::FluidId,
        WorldExtension::Raycast,
        WorldExtension::DescribeState,
        WorldExtension::Destroy,
    ] {
        content.require_extension(extension)?;
    }
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::MobGeometry,
        EntitiesExtension::Attackable,
        EntitiesExtension::WaterContact,
    ] {
        entities.require_extension(extension)?;
    }
    let mobs = mobs::require()?;
    for extension in [
        MobsExtension::Taming,
        MobsExtension::PetsSeats,
        MobsExtension::ControlledProjectiles,
        MobsExtension::ControlledProjectileHit,
    ] {
        mobs.require_extension(extension)?;
    }
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    let _ = HOST.set(Host {
        content,
        entities,
        mobs,
        stacks,
        effects: effects::require()?,
        tags: tags::require()?,
    });
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    HOST.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .content
        .on_tick(reg, tick)
}

pub fn can_use(player: Entity<'_>, creative: bool) -> bool {
    creative
        || player
            .water_contact()
            .is_some_and(|(_, underwater, lava)| !underwater && !lava)
}

fn aim(yaw: f32, pitch: f32) -> Vec3 {
    let (y, p) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    Vec3([-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()])
}

fn discard(host: &Host, world: World<'_>, bullets: &[Bullet]) {
    for bullet in bullets {
        host.entities
            .with_entity(world, bullet.id, |entity| entity.discard());
    }
}

pub fn fire(
    world: World<'_>,
    player: Entity<'_>,
    stack: &mut Stack<'_>,
    mut profile: Profile,
    power: u8,
    flame: bool,
    creative: bool,
) -> Option<()> {
    let host = HOST.get()?;
    let dimension = world.dimension_id()?;
    let view = player.view()?;
    let mut origin = view.position;
    origin[1] += player.eye_height()?;
    profile.base_damage += crate::config::get().damage_per_power_level * f64::from(power);
    let direction = aim(view.yaw, view.pitch);
    let mut seed = SEED.fetch_add(1, Ordering::Relaxed) ^ (player.id() as u64).rotate_left(32);
    let mut bullets = Vec::with_capacity(usize::from(profile.pellets));
    for _ in 0..profile.pellets {
        let Some(flight) = ballistics::spread(direction, profile.spread_degrees, &mut seed)
            .and_then(|dir| Flight::new(Vec3(origin), dir, profile))
        else {
            discard(host, world, &bullets);
            return None;
        };
        let Some(id) = host.mobs.spawn_controlled_projectile(
            world,
            "minecraft:snowball",
            player.id(),
            origin,
            flight.velocity.0,
        ) else {
            discard(host, world, &bullets);
            return None;
        };
        bullets.push(Bullet {
            dimension,
            id,
            owner: player.id(),
            flight,
            flame,
            impact_roll: ballistics::random_unit(&mut seed),
        });
    }
    let saved = stack.read();
    let updated = saved.as_ref().is_some_and(|_| {
        if !stack.set_data(&[]) {
            return false;
        }
        if creative {
            return true;
        }
        stack
            .read()
            .and_then(|bytes| host.stacks.damage(&bytes, 1))
            .is_some_and(|bytes| stack.write(&bytes))
    });
    if !updated {
        if let Some(saved) = saved {
            stack.write(&saved);
        }
        discard(host, world, &bullets);
        return None;
    }
    ACTIVE
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .extend(bullets);
    host.effects.play_sound(
        world,
        origin,
        "minecraft:entity.generic.explode",
        7,
        0.8,
        1.5,
    );
    host.effects
        .particles(world, "minecraft:smoke", origin, [0.15; 3], 0.04, 12);
    Some(())
}

pub fn reload_sound(world: World<'_>, player: Entity<'_>, ready: bool) {
    if let (Some(host), Some(view)) = (HOST.get(), player.view()) {
        let sound = if ready {
            "minecraft:item.crossbow.loading_end"
        } else {
            "minecraft:item.crossbow.loading_start"
        };
        host.effects
            .play_sound(world, view.position, sound, 7, 1.0, 1.0);
    }
}

fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let (Some(host), Some(dimension)) = (HOST.get(), world.dimension_id()) else {
        return;
    };
    let mut local = {
        let mut active = ACTIVE.lock().unwrap_or_else(|err| err.into_inner());
        let (local, other): (Vec<_>, Vec<_>) = std::mem::take(&mut *active)
            .into_iter()
            .partition(|b| b.dimension == dimension);
        *active = other;
        local
    };
    let mut pellets = Vec::new();
    local.retain_mut(|b| {
        host.entities
            .with_entity(world, b.id, |carrier| {
                let before = pellets.len();
                if step(host, world, b, carrier, &mut pellets) {
                    true
                } else {
                    // Keep the damage source alive until the combined hit is applied.
                    if pellets.len() == before {
                        carrier.discard();
                    }
                    false
                }
            })
            .unwrap_or(false)
    });
    apply_pellets(host, world, &pellets);
    ACTIVE
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .extend(local);
}

fn apply_pellets(host: &Host, world: World<'_>, hits: &[PelletHit]) {
    for hit in combined_pellets(hits).into_values() {
        host.entities.with_entity(world, hit.owner, |owner| {
            host.entities.with_entity(world, hit.carrier, |carrier| {
                host.entities.with_entity(world, hit.target, |target| {
                    host.mobs.reset_hurt_cooldown(target);
                    if host
                        .mobs
                        .hurt_from(target, carrier, owner, "musketmod:bullet", hit.damage)
                        == Some(true)
                        && hit.ignite_ticks > 0
                    {
                        host.mobs.set_on_fire(target, hit.ignite_ticks);
                    }
                });
            });
        });
    }
    for hit in hits {
        host.entities
            .with_entity(world, hit.carrier, |entity| entity.discard());
    }
}

fn step(
    host: &Host,
    world: World<'_>,
    b: &mut Bullet,
    carrier: Entity<'_>,
    pellets: &mut Vec<PelletHit>,
) -> bool {
    let [x, y, z] = b.flight.position.0.map(|v| v.floor() as i32);
    let Some(fluid) = world.fluid_id(Pos { x, y, z }) else {
        return false;
    };
    let water = matches!(
        fluid.as_str(),
        "minecraft:water" | "minecraft:flowing_water"
    );
    let Some(segment) = b.flight.advance(water) else {
        return false;
    };
    let movement = segment.to.plus(segment.from.scale(-1.0));
    let Some((hit, target)) =
        host.mobs
            .step_controlled_projectile_hit(carrier, movement.0, |entity| {
                entity.id() != b.owner && entity.is_attackable().unwrap_or(false)
            })
    else {
        return false;
    };
    match hit {
        ProjectileStep::Miss(position) => {
            b.flight.position = Vec3(position);
            true
        }
        ProjectileStep::Block(position) => {
            host.effects
                .particles(world, "minecraft:smoke", position, [0.05; 3], 0.02, 3);
            impact_block(host, world, b, segment, position);
            false
        }
        ProjectileStep::Entity(_) => {
            if let Some((target_id, multiplier)) = target {
                host.entities.with_entity(world, b.owner, |owner| {
                    host.entities.with_entity(world, target_id, |target| {
                        // The current damage ABI does not expose the server's PvP
                        // gamerule or scoreboard friendly-fire permission.
                        if target.view().is_none_or(|v| v.kind & ENTITY_PLAYER != 0)
                            || host.mobs.allied(owner, target)
                        {
                            return;
                        }
                        let headshot = host.tags.contains(
                            "entity_type",
                            "musketmod:headshotable",
                            target.type_id(),
                        ) && target
                            .body()
                            .and_then(|body| {
                                crate::hit_logic::Bounds {
                                    min: Vec3(body.min),
                                    max: Vec3(body.max),
                                }
                                .head_zone()
                            })
                            .is_some_and(|head| head.clip(segment).is_some());
                        let mut impact = b.flight;
                        impact.velocity = movement;
                        if let Some(damage) = impact.hit_damage(headshot, false) {
                            let damage = damage as f32 * multiplier;
                            let ignite = b.flame
                                && !impact.touched_water
                                && target.type_id() != "minecraft:enderman";
                            if impact.pellets > 1 {
                                pellets.push(PelletHit {
                                    target: target_id,
                                    owner: b.owner,
                                    carrier: b.id,
                                    damage,
                                    ignite_ticks: if ignite { 20 } else { 0 },
                                });
                                return;
                            }
                            host.mobs.reset_hurt_cooldown(target);
                            if host.mobs.hurt_from(
                                target,
                                carrier,
                                owner,
                                "musketmod:bullet",
                                damage,
                            ) == Some(true)
                                && ignite
                            {
                                host.mobs.set_on_fire(target, 100);
                            }
                        }
                    });
                });
            }
            false
        }
    }
}

fn impact_block(host: &Host, world: World<'_>, bullet: &Bullet, segment: Segment, hit: [f64; 3]) {
    // The controlled step reports a hit point, not a block coordinate. Clip
    // again only on a confirmed block hit, stopping at the same surface
    // (with a small tolerance for a hit exactly on a voxel boundary).
    let movement = segment.to.plus(segment.from.scale(-1.0));
    let Some(direction) = movement.normalized() else {
        return;
    };
    let end = Vec3(hit).plus(direction.scale(1e-6));
    let Some((Some(pos), _)) = world.raycast(segment.from.0, end.0, Some(bullet.id)) else {
        return;
    };
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return;
    }
    let Some(selector) = host.content.describe_state(state[0]) else {
        return;
    };
    let id = selector.split('[').next().unwrap_or(&selector);
    let mut impact = bullet.flight;
    impact.velocity = movement;
    match hit_logic::block_effect(
        id == "minecraft:tnt",
        host.tags
            .contains("block", "musketmod:destroyed_by_bullets", id),
        host.tags
            .contains("block", "musketmod:dropped_by_bullets", id),
        impact.energy_fraction(),
        impact.pellets,
        bullet.impact_roll,
    ) {
        BlockEffect::Destroy => {
            world.destroy(pos, false);
        }
        BlockEffect::DropResources => {
            world.destroy(pos, true);
        }
        // shortcut: the host has no native TNT priming operation.
        BlockEffect::IgniteTnt | BlockEffect::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minecraft_rotation_points_along_expected_axes() {
        assert_eq!(aim(0.0, 0.0), Vec3([0.0, 0.0, 1.0]));
        assert!((aim(90.0, 0.0).0[0] + 1.0).abs() < 1e-9);
        assert!((aim(0.0, 90.0).0[1] + 1.0).abs() < 1e-9);
    }

    #[test]
    fn pellets_combine_per_target_with_last_source_and_capped_ignition() {
        let first = PelletHit {
            target: 1,
            owner: 2,
            carrier: 3,
            damage: 2.5,
            ignite_ticks: 20,
        };
        let last = PelletHit {
            owner: 4,
            carrier: 5,
            ..first
        };
        let other = PelletHit {
            target: 6,
            ignite_ticks: 0,
            ..first
        };
        let combined = combined_pellets(&[first, first, first, other, first, first, last]);
        assert_eq!(combined.len(), 2);
        assert_eq!(
            combined.get(&1),
            Some(&PelletHit {
                damage: 15.0,
                ignite_ticks: 100,
                ..last
            })
        );
        assert_eq!(combined.get(&6), Some(&other));
        assert!(combined_pellets(&[]).is_empty());
    }
}
