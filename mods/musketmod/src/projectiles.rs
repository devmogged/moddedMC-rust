use std::{
    collections::BTreeMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ENTITY_NO_PHYSICS,
    content::{self, Content, ContentEvent, World, WorldExtension},
    effects::{self, Effects, SOUND_NEUTRAL},
    entities::{self, ENTITY_ALIVE, ENTITY_PLAYER, Entities, EntitiesExtension, Entity},
    fluid_world::{self, FluidGeometry},
    interaction::Stack,
    mobs::{self, Mobs, MobsExtension, ProjectileContact, ProjectileStep},
    projectile_world::{self, DispenseBehaviour, ProjectileWorld},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};

use crate::{
    ballistics::{self, Flight, Profile, Segment, Vec3},
    hit_logic::{self, BlockEffect, Bounds},
};

struct Host {
    content: Content,
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
    stacks: ItemStacks,
    tags: Tags,
    fluid: FluidGeometry,
    projectile_world: ProjectileWorld,
}

static HOST: OnceLock<Host> = OnceLock::new();
static ACTIVE: Mutex<Vec<Bullet>> = Mutex::new(Vec::new());
static SEED: AtomicU64 = AtomicU64::new(0);

struct Bullet {
    dimension: &'static str,
    id: i32,
    owner: i32,
    left_owner: bool,
    flight: Flight,
    flame: bool,
    impact_roll: f64,
    cue_seed: u64,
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

// BulletEntity.java:333-343 and DeferredDamage.java:22-27 ignite after
// attempting damage, even if the target rejects the damage itself.
fn damage_and_ignite(
    hurt: impl FnOnce() -> Option<bool>,
    ignite: impl FnOnce(u32),
    ignite_ticks: u32,
) {
    let _ = hurt();
    if ignite_ticks > 0 {
        ignite(ignite_ticks);
    }
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    for extension in [
        WorldExtension::Dimension,
        WorldExtension::FluidId,
        WorldExtension::DescribeState,
        WorldExtension::Destroy,
        WorldExtension::RandomDistributions,
    ] {
        content.require_extension(extension)?;
    }
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::MobGeometry,
        EntitiesExtension::PreviousPosition,
    ] {
        entities.require_extension(extension)?;
    }
    let mobs = mobs::require()?;
    for extension in [
        MobsExtension::Taming,
        MobsExtension::ControlledProjectiles,
        MobsExtension::ControlledProjectileMargin,
        MobsExtension::ControlledProjectileBlockCallback,
        MobsExtension::ControlledProjectileBlockPermission,
    ] {
        mobs.require_extension(extension)?;
    }
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    let effects = effects::require()?;
    effects.require_mob_explosion()?;
    effects.require_pvp()?;
    effects.require_projectile_owner()?;
    effects.require_game_events()?;
    effects.require_player_sound()?;
    let _ = HOST.set(Host {
        content,
        entities,
        mobs,
        stacks,
        effects,
        tags: tags::require()?,
        fluid: fluid_world::require_geometry()?,
        projectile_world: projectile_world::require()?,
    });
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    host.projectile_world
        .register_dispense::<Cartridge>(reg, crate::CARTRIDGE)?;
    host.content.on_tick(reg, tick)
}

struct Cartridge;

impl DispenseBehaviour for Cartridge {
    fn dispense(world: World<'_>, position: Pos, facing: u8, _: &[u8]) -> u8 {
        u8::from(fire_dispenser(world, position, facing).is_some())
    }
}

fn fire_dispenser(world: World<'_>, position: Pos, facing: u8) -> Option<()> {
    let host = HOST.get()?;
    let dimension = world.dimension_id()?;
    let direction = Vec3(match facing {
        0 => [0.0, -1.0, 0.0],
        1 => [0.0, 1.0, 0.0],
        2 => [0.0, 0.0, -1.0],
        3 => [0.0, 0.0, 1.0],
        4 => [-1.0, 0.0, 0.0],
        5 => [1.0, 0.0, 0.0],
        _ => return None,
    });
    let origin = Vec3([
        f64::from(position.x) + 0.5,
        f64::from(position.y) + 0.5,
        f64::from(position.z) + 0.5,
    ])
    .plus(direction.scale(0.7));
    let profile = ballistics::dispenser_profile();
    let direction = ballistics::dispenser_spread(
        direction,
        profile.spread_degrees,
        world.random_gaussian()?,
        world.random_float()?,
    )?;
    let flight = Flight::new(origin, direction, profile)?;
    let mut seed = SEED.fetch_add(1, Ordering::Relaxed);
    let id = host.projectile_world.spawn_ownerless_controlled(
        world,
        "minecraft:snowball",
        origin.0,
        flight.velocity.0,
    )?;
    ACTIVE
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .push(Bullet {
            dimension,
            id,
            owner: -1,
            left_owner: true,
            flight,
            flame: false,
            impact_roll: ballistics::random_unit(&mut seed),
            cue_seed: seed ^ (id as u64).rotate_left(32),
        });
    host.effects
        .play_sound(world, origin.0, "musketmod:dispenser_fire", 4, 2.5, 1.0);
    for (position, velocity) in ballistics::muzzle_puffs(origin, direction, &mut seed) {
        host.effects
            .particles(world, "minecraft:poof", position.0, velocity.0, 1.0, 0);
    }
    Some(())
}

pub fn can_use(world: World<'_>, player: Entity<'_>, creative: bool) -> bool {
    if creative {
        return true;
    }
    let (Some(host), Some(view), Some(eye_height)) =
        (HOST.get(), player.view(), player.eye_height())
    else {
        return false;
    };
    let mut eye = view.position;
    eye[1] += eye_height;
    eye_is_dry(eye, |pos| {
        let fluid = world.fluid_id(pos)?;
        let height = host.fluid.heights(world, pos)?.height;
        Some((is_water(&fluid) || is_lava(&fluid), f64::from(height)))
    })
}

fn eye_is_dry(mut eye: [f64; 3], mut fluid: impl FnMut(Pos) -> Option<(bool, f64)>) -> bool {
    // Vanilla's eye-fluid update samples just below eye height.
    eye[1] -= 0.1111111119389534;
    let [x, y, z] = eye.map(|v| v.floor() as i32);
    fluid(Pos { x, y, z })
        .is_some_and(|(blocking, height)| !blocking || eye[1] >= f64::from(y) + height)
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
    item: &str,
    power: u8,
    flame: bool,
    creative: bool,
) -> Option<()> {
    let view = player.view()?;
    let host = HOST.get()?;
    let shot = Shot {
        direction: aim(view.yaw, view.pitch),
        item,
        profile: ballistics::profile(item)?,
        power,
        flame,
    };
    fire_with(world, player, shot, || {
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
        if !updated && let Some(saved) = saved {
            stack.write(&saved);
        }
        updated
    })
}

pub(super) struct Shot<'a> {
    pub direction: Vec3,
    pub item: &'a str,
    pub profile: Profile,
    pub power: u8,
    pub flame: bool,
}

pub(super) fn fire_with(
    world: World<'_>,
    shooter: Entity<'_>,
    Shot {
        direction,
        item,
        mut profile,
        power,
        flame,
    }: Shot<'_>,
    consume_loaded: impl FnOnce() -> bool,
) -> Option<()> {
    let host = HOST.get()?;
    let dimension = world.dimension_id()?;
    let view = shooter.view()?;
    let mut origin = view.position;
    origin[1] += shooter.eye_height()?;
    profile.base_damage += crate::config::get().damage_per_power_level * f64::from(power);
    let mut seed = SEED.fetch_add(1, Ordering::Relaxed) ^ (shooter.id() as u64).rotate_left(32);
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
            shooter.id(),
            origin,
            flight.velocity.0,
        ) else {
            discard(host, world, &bullets);
            return None;
        };
        bullets.push(Bullet {
            dimension,
            id,
            owner: shooter.id(),
            left_owner: false,
            flight,
            flame,
            impact_roll: ballistics::random_unit(&mut seed),
            cue_seed: seed ^ (id as u64).rotate_left(32),
        });
    }
    if !consume_loaded() {
        discard(host, world, &bullets);
        return None;
    }
    ACTIVE
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .extend(bullets);
    play_shot_sound(
        item,
        flame,
        sound_category(view.kind),
        |sound, source, volume, pitch| {
            host.effects
                .play_sound(world, view.position, sound, source, volume, pitch);
        },
    );
    // A zero-count vanilla particle packet uses its offset as a velocity
    // vector (scaled by speed), rather than spawning a Gaussian cloud.
    for (position, velocity) in ballistics::muzzle_puffs(Vec3(origin), direction, &mut seed) {
        host.effects
            .particles(world, "minecraft:poof", position.0, velocity.0, 1.0, 0);
    }
    Some(())
}

fn sound_category(kind: u8) -> u8 {
    // The only non-player gun users are hostile skeletons and pillagers.
    if kind & ENTITY_PLAYER != 0 { 7 } else { 5 }
}

fn play_shot_sound(item: &str, flame: bool, category: u8, play: impl FnOnce(&str, u8, f32, f32)) {
    // GunItem.java:170,287: shooter sound at volume 3.5 and pitch 1.
    let sound = match item.trim_start_matches("musketmod:") {
        "blunderbuss" if flame => "musketmod:blunderbuss_fire_flame",
        "blunderbuss" => "musketmod:blunderbuss_fire",
        "pistol" => "musketmod:pistol_fire",
        _ => "musketmod:musket_fire",
    };
    play(sound, category, 3.5, 1.0);
}

fn reload_sound_id(cue: crate::ReloadCue) -> &'static str {
    match cue {
        crate::ReloadCue::Insert => "musketmod:musket_load0",
        crate::ReloadCue::Ram => "musketmod:musket_load1",
        crate::ReloadCue::Cock => "musketmod:musket_load2",
        crate::ReloadCue::Ready => "musketmod:musket_ready",
    }
}

pub(super) fn reload_sound(world: World<'_>, player: Entity<'_>, cue: crate::ReloadCue) {
    if let (Some(host), Some(view)) = (HOST.get(), player.view()) {
        host.effects.play_sound(
            world,
            view.position,
            reload_sound_id(cue),
            sound_category(view.kind),
            0.8,
            1.0,
        );
    }
}

// BulletEntity.java:113-116. Keep cosmetic draws independent of the
// projectile's gameplay spread and block-impact probability.
fn cue_roll(pellets: u8, seed: &mut u64) -> bool {
    pellets == 1 || ballistics::random_unit(seed) < 1.5 / f64::from(pellets)
}

fn cue_energy(flight: Flight, movement: Vec3) -> f32 {
    Flight {
        velocity: movement,
        ..flight
    }
    .energy_fraction() as f32
}

fn fly_by_position(segment: Segment, eye: Vec3) -> Option<Vec3> {
    let movement = segment.to.plus(segment.from.scale(-1.0));
    let direction = movement.normalized()?;
    let projection = direction.dot(eye.plus(segment.from.scale(-1.0)));
    (projection > 0.0 && projection < movement.length())
        .then(|| segment.from.plus(direction.scale(projection)))
}

fn fly_by(host: &Host, world: World<'_>, bullet: &mut Bullet, segment: Segment) {
    if !cue_roll(bullet.flight.pellets, &mut bullet.cue_seed) {
        return;
    }
    // Source selects players intersecting the swept bullet box inflated by
    // eight blocks. The server sends each eligible listener their own cue.
    let min = std::array::from_fn(|i| {
        segment.from.0[i].min(segment.to.0[i]) - if i == 1 { 8.0 } else { 8.25 }
    });
    let max = std::array::from_fn(|i| {
        segment.from.0[i].max(segment.to.0[i]) + if i == 1 { 8.5 } else { 8.25 }
    });
    let volume = cue_energy(bullet.flight, segment.to.plus(segment.from.scale(-1.0)));
    for id in host.entities.entities_in(world, min, max, bullet.id) {
        if id == bullet.owner {
            continue;
        }
        host.entities.with_entity(world, id, |listener| {
            let Some(view) = listener
                .view()
                .filter(|view| view.kind & ENTITY_PLAYER != 0)
            else {
                return;
            };
            let Some(eye_height) = listener.eye_height() else {
                return;
            };
            let mut eye = view.position;
            eye[1] += eye_height;
            let Some(position) = fly_by_position(segment, Vec3(eye)) else {
                return;
            };
            let pitch = 0.92 + 0.16 * ballistics::random_unit(&mut bullet.cue_seed) as f32;
            host.effects.play_player_sound(
                listener,
                position.0,
                "musketmod:bullet_fly_by",
                SOUND_NEUTRAL,
                volume,
                pitch,
            );
        });
    }
}

fn water_hit(host: &Host, world: World<'_>, bullet: &mut Bullet, position: Vec3, movement: Vec3) {
    if cue_roll(bullet.flight.pellets, &mut bullet.cue_seed) {
        let pitch = 0.95 + 0.1 * ballistics::random_unit(&mut bullet.cue_seed) as f32;
        host.effects.play_sound(
            world,
            position.0,
            "musketmod:bullet_water_hit",
            SOUND_NEUTRAL,
            cue_energy(bullet.flight, movement),
            pitch,
        );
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
        host.entities.with_entity(world, hit.carrier, |carrier| {
            with_damage_owner(host, world, hit.owner, carrier, |owner, _| {
                host.entities.with_entity(world, hit.target, |target| {
                    host.mobs.reset_hurt_cooldown(target);
                    damage_and_ignite(
                        || {
                            host.mobs.hurt_from(
                                target,
                                carrier,
                                owner,
                                "musketmod:bullet",
                                hit.damage,
                            )
                        },
                        |ticks| {
                            host.mobs.set_on_fire(target, ticks);
                        },
                        hit.ignite_ticks,
                    );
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
    let cell = Pos { x, y, z };
    let Some(heights) = host.fluid.heights(world, cell) else {
        return false;
    };
    let water = touches_water(b.flight.position, |pos| {
        if pos.x == cell.x && pos.y == cell.y && pos.z == cell.z {
            return is_water(&fluid).then_some(f64::from(heights.height));
        }
        if is_water(&world.fluid_id(pos)?) {
            host.fluid.heights(world, pos).map(|h| f64::from(h.height))
        } else {
            None
        }
    });
    let Some(mut segment) = b.flight.advance(water) else {
        return false;
    };
    let movement = segment.to.plus(segment.from.scale(-1.0));
    if !b.left_owner {
        let min = std::array::from_fn(|i| {
            segment.from.0[i].min(segment.to.0[i]) - if i == 1 { 1.0 } else { 1.25 }
        });
        let max = std::array::from_fn(|i| {
            segment.from.0[i].max(segment.to.0[i]) + if i == 1 { 1.5 } else { 1.25 }
        });
        b.left_owner = host.effects.projectile_left_owner(world, b.owner, min, max);
    }
    let Some(contact) =
        host.mobs
            .step_controlled_projectile_with_margin(carrier, movement.0, 0.0, |entity| {
                bullet_target(host, world, b.owner, b.left_owner, entity)
            })
    else {
        return false;
    };
    let (mut hit, mut target, mut block) = match contact {
        ProjectileContact::Miss(position) => (ProjectileStep::Miss(position), None, None),
        ProjectileContact::Block { position, block } => {
            (ProjectileStep::Block(position), None, block)
        }
        ProjectileContact::Entity {
            position,
            target,
            multiplier,
            ..
        } => (
            ProjectileStep::Entity(position),
            Some((target, multiplier)),
            None,
        ),
    };
    let previous_bounds =
        previous_entity_hit(host, world, carrier, b, segment, hit).map(|(id, position, bounds)| {
            carrier.set_position(position);
            hit = ProjectileStep::Entity(position);
            target = Some((id, 1.0));
            bounds
        });
    let fluid = if water {
        FluidEntry::Water(None)
    } else {
        apply_fluid_entry(host, world, &mut b.flight, carrier, &mut segment, &mut hit)
    };
    let movement = segment.to.plus(segment.from.scale(-1.0));
    if let FluidEntry::Water(Some(position)) = fluid {
        water_hit(host, world, b, position, movement);
    }
    if let FluidEntry::Lava { position, cell } = fluid {
        // BulletEntity.java:204-208,219-249 treats lava as the selected
        // block impact, including the land event and tagged block effects.
        carrier.set_position(position.0);
        hit = ProjectileStep::Block(position.0);
        block = Some(cell);
    }
    match hit {
        ProjectileStep::Miss(position) => {
            if matches!(fluid, FluidEntry::Dry) {
                fly_by(host, world, b, segment);
            }
            b.flight.position = Vec3(position);
            true
        }
        ProjectileStep::Block(position) => {
            host.effects
                .particles(world, "minecraft:smoke", position, [0.05; 3], 0.02, 3);
            if let Some(block) = block {
                if b.flame && !b.flight.touched_water {
                    host.mobs.set_on_fire(carrier, 1);
                }
                host.mobs
                    .controlled_projectile_block_callback(carrier, block);
                let _ = host.effects.emit_game_event(
                    world,
                    "minecraft:projectile_land",
                    position,
                    Some(carrier.id()),
                );
                impact_block(host, world, b, carrier, segment, block);
            }
            false
        }
        ProjectileStep::Entity(position) => {
            let _ = host.effects.emit_game_event(
                world,
                "minecraft:projectile_land",
                position,
                Some(carrier.id()),
            );
            if let Some((target_id, multiplier)) = target {
                with_damage_owner(host, world, b.owner, carrier, |owner, has_owner| {
                    host.entities.with_entity(world, target_id, |target| {
                        let Some(damage_multiplier) =
                            damage_multiplier(host, world, has_owner.then_some(owner), target)
                        else {
                            return;
                        };
                        let headshot = host.tags.contains(
                            "entity_type",
                            "musketmod:headshotable",
                            target.type_id(),
                        ) && previous_bounds
                            .or_else(|| {
                                target.body().map(|body| Bounds {
                                    min: Vec3(body.min),
                                    max: Vec3(body.max),
                                })
                            })
                            .is_some_and(|bounds| bounds.clips_head(segment));
                        let mut impact = b.flight;
                        impact.velocity = movement;
                        if let Some(damage) = impact.hit_damage(headshot, false) {
                            let damage = damage as f32 * multiplier * damage_multiplier;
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
                            damage_and_ignite(
                                || {
                                    host.mobs.hurt_from(
                                        target,
                                        carrier,
                                        owner,
                                        "musketmod:bullet",
                                        damage,
                                    )
                                },
                                |ticks| {
                                    host.mobs.set_on_fire(target, ticks);
                                },
                                if ignite { 100 } else { 0 },
                            );
                        }
                    });
                });
            }
            false
        }
    }
}

// Native physical actors (siege machines, vehicles, etc.) opt into
// projectile damage through their host callback. Invisible effect carriers
// and ordinary interaction markers must not intercept bullets.
fn bullet_target(
    host: &Host,
    world: World<'_>,
    owner: i32,
    left_owner: bool,
    entity: Entity<'_>,
) -> bool {
    (left_owner || entity.id() != owner)
        && entity.flags() & (ENTITY_ALIVE | ENTITY_NO_PHYSICS) == ENTITY_ALIVE
        && host
            .effects
            .projectile_can_hit(world, owner, entity.id(), left_owner)
}

/// BulletEntity.java:356-385: query current nearby boxes and, on a miss,
/// test the same box translated to the entity's previous position. Keep
/// native multipart hits and terrain occlusion ahead of any fallback.
fn previous_entity_hit(
    host: &Host,
    world: World<'_>,
    carrier: Entity<'_>,
    bullet: &Bullet,
    segment: Segment,
    hit: ProjectileStep,
) -> Option<(i32, [f64; 3], Bounds)> {
    let stop = match hit {
        ProjectileStep::Miss(position)
        | ProjectileStep::Block(position)
        | ProjectileStep::Entity(position) => Vec3(position),
    };
    let movement = segment.to.plus(segment.from.scale(-1.0));
    let min = std::array::from_fn(|i| {
        segment.from.0[i].min(segment.to.0[i]) - if i == 1 { 0.5 } else { 0.75 }
    });
    let max = std::array::from_fn(|i| {
        segment.from.0[i].max(segment.to.0[i]) + if i == 1 { 1.0 } else { 0.75 }
    });
    let mut closest = stop.plus(segment.from.scale(-1.0)).length();
    let mut result = None;
    for id in host.entities.entities_in(world, min, max, carrier.id()) {
        let candidate = host
            .entities
            .with_entity(world, id, |entity| {
                if !bullet_target(host, world, bullet.owner, bullet.left_owner, entity) {
                    return None;
                }
                let body = entity.body()?;
                let bounds = Bounds {
                    min: Vec3(body.min),
                    max: Vec3(body.max),
                };
                let view = entity.view()?;
                bounds.previous_hit(
                    segment,
                    Vec3(view.position),
                    Vec3(entity.previous_position()?),
                )
            })
            .flatten();
        if let Some((fraction, bounds)) = candidate {
            let position = segment.from.plus(movement.scale(fraction));
            let distance = position.plus(segment.from.scale(-1.0)).length();
            if distance < closest {
                closest = distance;
                result = Some((id, position.0, bounds));
            }
        }
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum FluidEntry {
    Dry,
    // A new surface entry has a cue position; continued water contact and
    // contact coincident with another hit have none.
    Water(Option<Vec3>),
    Lava { position: Vec3, cell: Pos },
}

fn apply_fluid_entry(
    host: &Host,
    world: World<'_>,
    flight: &mut Flight,
    carrier: Entity<'_>,
    segment: &mut Segment,
    hit: &mut ProjectileStep,
) -> FluidEntry {
    let position = match *hit {
        ProjectileStep::Miss(position)
        | ProjectileStep::Block(position)
        | ProjectileStep::Entity(position) => position,
    };
    let clipped = Segment {
        from: segment.from,
        to: Vec3(position),
    };
    let movement = segment.to.plus(segment.from.scale(-1.0));
    let speed = movement.length();
    if speed <= f64::EPSILON {
        return FluidEntry::Dry;
    }
    let Some(contact) = first_fluid_entry(clipped, |pos| {
        let fluid = world.fluid_id(pos)?;
        if !is_water(&fluid) && !is_lava(&fluid) {
            return None;
        }
        host.fluid
            .clip(world, pos, clipped.from.0, clipped.to.0)
            .map(|point| (Vec3(point), is_lava(&fluid)))
    }) else {
        return FluidEntry::Dry;
    };
    let entry = contact.distance;
    let hit_distance = clipped.to.plus(clipped.from.scale(-1.0)).length();
    let collision = !matches!(hit, ProjectileStep::Miss(_));
    if contact.lava {
        return lava_entry(contact, collision.then_some(hit_distance));
    }
    let surface = (!collision || entry < hit_distance)
        .then(|| segment.from.plus(movement.scale(entry / speed)));
    let (new_speed, reaches_hit) = water_speed(speed, entry, collision.then_some(hit_distance));
    let movement = movement.scale(new_speed / speed);
    segment.to = segment.from.plus(movement);
    flight.touched_water = true;
    flight.travelled += new_speed - speed;
    flight.velocity = movement;
    flight.velocity.0[1] -= ballistics::GRAVITY * (1.0 - flight.drop_reduction);
    if !reaches_hit {
        carrier.set_position(segment.to.0);
        *hit = ProjectileStep::Miss(segment.to.0);
    }
    FluidEntry::Water(surface)
}

fn lava_entry(contact: FluidContact, hit: Option<f64>) -> FluidEntry {
    // A solid or entity contact at the same distance keeps priority.
    if hit.is_some_and(|distance| distance <= contact.distance) {
        FluidEntry::Dry
    } else {
        FluidEntry::Lava {
            position: contact.position,
            cell: contact.cell,
        }
    }
}

/// The source uses the bullet itself as the attacker when its owner is absent.
fn with_damage_owner(
    host: &Host,
    world: World<'_>,
    id: i32,
    carrier: Entity<'_>,
    mut visit: impl FnMut(Entity<'_>, bool),
) {
    if host
        .entities
        .with_entity(world, id, |owner| visit(owner, true))
        .is_none()
    {
        visit(carrier, false);
    }
}

fn damage_multiplier(
    host: &Host,
    world: World<'_>,
    owner: Option<Entity<'_>>,
    target: Entity<'_>,
) -> Option<f32> {
    let victim = target.view()?;
    let config = crate::config::get();
    let Some(owner) = owner else {
        return admitted_damage(
            None,
            victim.kind & ENTITY_PLAYER != 0,
            false,
            config.pvp_damage_multiplier as f32,
            config.mob_damage_multiplier as f32,
        );
    };
    let shooter = owner.view()?;
    let shooter_is_player = shooter.kind & ENTITY_PLAYER != 0;
    let pvp = shooter_is_player && victim.kind & ENTITY_PLAYER != 0;
    let allowed = if pvp {
        host.effects.can_harm_player(world, owner.id(), target.id())
    } else {
        host.effects
            .teams_allow_damage(world, owner.id(), target.id())
    };
    admitted_damage(
        Some(shooter_is_player),
        victim.kind & ENTITY_PLAYER != 0,
        allowed,
        config.pvp_damage_multiplier as f32,
        config.mob_damage_multiplier as f32,
    )
}

fn admitted_damage(
    shooter_is_player: Option<bool>,
    target_is_player: bool,
    allowed: bool,
    pvp_multiplier: f32,
    mob_multiplier: f32,
) -> Option<f32> {
    (allowed || shooter_is_player.is_none()).then_some(if shooter_is_player != Some(true) {
        mob_multiplier
    } else if target_is_player {
        pvp_multiplier
    } else {
        1.0
    })
}

fn is_water(fluid: &str) -> bool {
    matches!(fluid, "minecraft:water" | "minecraft:flowing_water")
}

fn is_lava(fluid: &str) -> bool {
    matches!(fluid, "minecraft:lava" | "minecraft:flowing_lava")
}

/// BulletEntity.java:75-79,147-154: the 0.5 by 0.5 bullet checks its
/// bounding box for water before moving, even if its position is in air.
fn touches_water(position: Vec3, mut water_height: impl FnMut(Pos) -> Option<f64>) -> bool {
    // Minecraft's fluid contact scan deflates the entity box by 0.001.
    let [x, y, z] = position.0;
    let min = [x - 0.249, y + 0.001, z - 0.249];
    let max = [x + 0.249, y + 0.499, z + 0.249];
    for x in min[0].floor() as i32..max[0].ceil() as i32 {
        for y in min[1].floor() as i32..max[1].ceil() as i32 {
            for z in min[2].floor() as i32..max[2].ceil() as i32 {
                if water_height(Pos { x, y, z })
                    .is_some_and(|height| f64::from(y) + height >= min[1])
                {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FluidContact {
    distance: f64,
    position: Vec3,
    cell: Pos,
    lava: bool,
}

/// Walk the segment in voxel order, querying each cell's actual fluid shape.
fn first_fluid_entry(
    segment: Segment,
    mut clip: impl FnMut(Pos) -> Option<(Vec3, bool)>,
) -> Option<FluidContact> {
    let start = segment.from.0;
    let delta = segment.to.plus(segment.from.scale(-1.0)).0;
    let mut cell = start.map(|v| v.floor() as i32);
    let step = delta.map(|v| {
        if v > 0.0 {
            1
        } else if v < 0.0 {
            -1
        } else {
            0
        }
    });
    let mut next: [f64; 3] = std::array::from_fn(|axis| {
        if step[axis] == 0 {
            f64::INFINITY
        } else {
            let edge = f64::from(cell[axis]) + f64::from(i32::from(step[axis] > 0));
            (edge - start[axis]) / delta[axis]
        }
    });
    loop {
        let [x, y, z] = cell;
        let block = Pos { x, y, z };
        if let Some((position, lava)) = clip(block) {
            return Some(FluidContact {
                distance: position.plus(segment.from.scale(-1.0)).length(),
                position,
                cell: block,
                lava,
            });
        }
        let entry = next.into_iter().fold(f64::INFINITY, f64::min);
        if entry > 1.0 {
            return None;
        }
        for axis in 0..3 {
            if next[axis] <= entry {
                cell[axis] += step[axis];
                next[axis] += 1.0 / delta[axis].abs();
            }
        }
    }
}

fn water_speed(speed: f64, entry: f64, hit: Option<f64>) -> (f64, bool) {
    let attenuate = |time: f64| speed * (1.0 - time + time * ballistics::WATER_FRICTION.powf(time));
    let slowed = attenuate((1.0 - entry / speed).clamp(0.0, 1.0));
    match hit {
        // BulletEntity.java:176-197 still slows and wets the bullet when
        // water entry coincides with the solid or entity hit.
        Some(distance) if distance <= entry => (slowed, true),
        Some(distance) if distance < slowed => (attenuate((distance - entry) / speed), true),
        _ => (slowed, false),
    }
}

fn impact_block(
    host: &Host,
    world: World<'_>,
    bullet: &Bullet,
    carrier: Entity<'_>,
    segment: Segment,
    pos: Pos,
) {
    // Use the exact cell from the native sweep, never re-raycast the boundary.
    let movement = segment.to.plus(segment.from.scale(-1.0));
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
    let effect = hit_logic::block_effect(
        id == "minecraft:tnt",
        host.tags
            .contains("block", "musketmod:destroyed_by_bullets", id),
        host.tags
            .contains("block", "musketmod:dropped_by_bullets", id),
        impact.energy_fraction(),
        impact.pellets,
        bullet.impact_roll,
    );
    if effect == BlockEffect::None || !host.mobs.controlled_projectile_may_interact(carrier, pos) {
        return;
    }
    match effect {
        BlockEffect::Destroy => {
            world.destroy(pos, false);
        }
        BlockEffect::DropResources => {
            world.destroy(pos, true);
        }
        BlockEffect::IgniteTnt => {
            // Source calls TntBlock.explode without an igniter.
            host.projectile_world.prime_tnt(world, pos, 80, None);
        }
        BlockEffect::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_sound_ids_have_default_aliases_and_shots_preserve_volume() {
        let aliases: serde_json::Value =
            serde_json::from_str(include_str!("../resources/assets/musketmod/sounds.json"))
                .unwrap();
        for (item, flame, expected) in [
            ("musket", false, "musket_fire"),
            ("musket_with_bayonet", false, "musket_fire"),
            ("musket_with_scope", false, "musket_fire"),
            ("pistol", false, "pistol_fire"),
            ("blunderbuss", false, "blunderbuss_fire"),
            ("blunderbuss", true, "blunderbuss_fire_flame"),
        ] {
            for (kind, category) in [(ENTITY_PLAYER, 7), (0, 5)] {
                play_shot_sound(
                    item,
                    flame,
                    sound_category(kind),
                    |sound, source, volume, pitch| {
                        assert_eq!(sound, format!("musketmod:{expected}"));
                        assert!(aliases[expected].is_object());
                        assert_eq!(source, category);
                        assert!((volume - 3.5).abs() < f32::EPSILON);
                        assert!((pitch - 1.0).abs() < f32::EPSILON);
                    },
                );
            }
        }
        for (cue, expected) in [
            (crate::ReloadCue::Insert, "musket_load0"),
            (crate::ReloadCue::Ram, "musket_load1"),
            (crate::ReloadCue::Cock, "musket_load2"),
            (crate::ReloadCue::Ready, "musket_ready"),
        ] {
            assert_eq!(reload_sound_id(cue), format!("musketmod:{expected}"));
            assert!(aliases[expected].is_object());
        }
        for expected in ["bullet_fly_by", "bullet_water_hit", "dispenser_fire"] {
            assert!(aliases[expected].is_object());
        }
    }

    #[test]
    fn fly_by_uses_the_listener_projection_inside_the_swept_segment() {
        let segment = Segment {
            from: Vec3([0.0, 2.0, 0.0]),
            to: Vec3([8.0, 2.0, 0.0]),
        };
        assert_eq!(
            fly_by_position(segment, Vec3([3.0, 3.0, 4.0])),
            Some(Vec3([3.0, 2.0, 0.0]))
        );
        for x in [-1.0, 0.0, 8.0, 9.0] {
            assert_eq!(fly_by_position(segment, Vec3([x, 2.0, 1.0])), None);
        }
        assert_eq!(
            fly_by_position(
                Segment {
                    to: segment.from,
                    ..segment
                },
                segment.from
            ),
            None
        );
    }

    #[test]
    fn projectile_cue_rolls_are_unconditional_for_single_bullets() {
        let mut seed = 123;
        assert!(cue_roll(1, &mut seed));
        assert_eq!(seed, 123);
        let count = (0..900).filter(|_| cue_roll(9, &mut seed)).count();
        // The source rolls 1.5 / pellet count, independently of hit odds.
        assert!((110..190).contains(&count), "{count}");
    }

    #[test]
    fn flame_ignition_follows_damage_attempt_even_when_rejected() {
        use std::cell::RefCell;

        for (accepted, ticks) in [(true, 100), (false, 100), (false, 40), (false, 0)] {
            let events = RefCell::new(Vec::new());
            damage_and_ignite(
                || {
                    events.borrow_mut().push(0);
                    Some(accepted)
                },
                |duration| events.borrow_mut().push(duration),
                ticks,
            );
            assert_eq!(
                events.into_inner(),
                if ticks == 0 { vec![0] } else { vec![0, ticks] }
            );
        }
    }
    #[test]
    fn damage_admission_respects_permissions_and_shooter_type() {
        for (shooter, target, expected) in [
            (true, true, 0.75),
            (true, false, 1.0),
            (false, true, 0.25),
            (false, false, 0.25),
        ] {
            assert!(admitted_damage(Some(shooter), target, false, 0.75, 0.25).is_none());
            let actual = admitted_damage(Some(shooter), target, true, 0.75, 0.25).unwrap();
            assert!((actual - expected).abs() < 1e-6);
        }
        for target in [true, false] {
            let actual = admitted_damage(None, target, false, 0.75, 0.25).unwrap();
            assert!((actual - 0.25).abs() < 1e-6);
        }
    }
    #[test]
    fn water_crossing_slows_a_fast_bullet_before_a_distant_hit() {
        let segment = Segment {
            from: Vec3([0.5, 0.5, 0.5]),
            to: Vec3([9.5, 0.5, 0.5]),
        };
        let entry = first_fluid_entry(segment, |pos| {
            (pos.x == 2).then_some((Vec3([2.0, 0.5, 0.5]), false))
        });
        assert_eq!(
            entry,
            Some(FluidContact {
                distance: 1.5,
                position: Vec3([2.0, 0.5, 0.5]),
                cell: Pos { x: 2, y: 0, z: 0 },
                lava: false,
            })
        );
        let (speed, reaches) = water_speed(9.0, 1.5, Some(8.0));
        assert!(!reaches);
        assert!(speed > 5.4 && speed < 8.0);
        let (near_speed, reaches) = water_speed(9.0, 1.5, Some(3.0));
        assert!(reaches && near_speed > speed && near_speed < 9.0);
    }
    #[test]
    fn water_entry_at_hit_surface_slows_bullet_without_cancelling_hit() {
        let (speed, reaches) = water_speed(10.0, 5.0, Some(5.0));
        assert!(reaches);
        let expected = 5.0 + 5.0 * ballistics::WATER_FRICTION.sqrt();
        assert!((speed - expected).abs() < 1e-9);
    }
    #[test]
    fn fluid_shape_miss_does_not_hide_later_lava_surface() {
        let segment = Segment {
            from: Vec3([0.5, 0.8, 0.5]),
            to: Vec3([4.5, 0.8, 0.5]),
        };
        // The first fluid cell is below the ray; the next clips its surface.
        let entry = first_fluid_entry(segment, |pos| {
            (pos.x == 3).then_some((Vec3([3.0, 0.8, 0.5]), true))
        });
        let contact = entry.unwrap();
        assert_eq!(contact.distance, 2.5);
        assert!(contact.lava);
        let impact = FluidEntry::Lava {
            position: Vec3([3.0, 0.8, 0.5]),
            cell: Pos { x: 3, y: 0, z: 0 },
        };
        assert_eq!(lava_entry(contact, None), impact);
        assert_eq!(lava_entry(contact, Some(3.0)), impact);
        assert_eq!(lava_entry(contact, Some(2.5)), FluidEntry::Dry);
        assert_eq!(lava_entry(contact, Some(2.0)), FluidEntry::Dry);
    }
    #[test]
    fn water_contact_uses_source_bullet_bounds_before_moving() {
        // BulletEntity.java:75-79,147-154. The bullet overlaps the next
        // block horizontally, despite its center remaining in air.
        let water = |pos: Pos| (pos.x == 1 && pos.y == 0 && pos.z == 0).then_some(0.75);
        assert!(touches_water(Vec3([0.9, 0.5, 0.5]), water));
        assert!(!touches_water(Vec3([0.7, 0.5, 0.5]), water));
        assert!(!touches_water(Vec3([0.9, 0.8, 0.5]), water));
        assert!(!touches_water(Vec3([0.75, 0.5, 0.5]), water));
        let above = |pos: Pos| (pos.y == 1).then_some(1.0);
        assert!(touches_water(Vec3([-0.1, 0.8, -0.1]), above));
    }
    #[test]
    fn firearm_fluid_gate_samples_eyes_not_feet() {
        let lava = |pos: Pos| Some((pos.y == 0, 1.0));
        assert!(eye_is_dry([0.5, 1.62, 0.5], lava));
        assert!(!eye_is_dry([0.5, 1.05, 0.5], lava));
        let shallow_water = |_: Pos| Some((true, 0.5));
        assert!(eye_is_dry([0.5, 0.8, 0.5], shallow_water));
        assert!(!eye_is_dry([0.5, 0.55, 0.5], shallow_water));
        assert!(!eye_is_dry([0.5, 1.62, 0.5], |_| None));
    }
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
