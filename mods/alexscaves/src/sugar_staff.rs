//! The released Sugar Staff's ordinary and enchanted Peppermint and Hex casts.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_PLAYERS},
    entities::{self, ENTITY_ALIVE, ENTITY_NON_LIVING, ENTITY_SNEAKING, EntitiesExtension, Entity},
    interaction::{ItemUse, ItemUseResult, ItemUseStagePhase},
    mobs,
    native_entity::{Event, Phase},
    player_swing,
    projectile_world::{self, ProjectileFactory},
    stacks::{self, Displays, ItemDisplay},
};
use serde::{Deserialize, Serialize};

use crate::abyssal_waves::{new_uuid, read_uuid, uuid_words};

pub(crate) const ID: &str = "alexscaves:sugar_staff";
pub(crate) const PEPPERMINT: &str = "alexscaves:spinning_peppermint";
pub(crate) const HEX: &str = "alexscaves:sugar_staff_hex";
const ORBIT_TICKS: i32 = 80;
const LICOWITCH_ORBIT_TICKS: i32 = 200;
const HEX_TICKS: i32 = 100;
const SEEK_SIGHT: f64 = 32.;
// SpinningPeppermintEntity.m_8119_ writes these before every movement step,
// overriding the item use method's 3.5-block / 12-degree launch values.
const RADIUS: f32 = 3.;
const ORBIT_SPEED: f32 = 7.;
const PEPPERMINT_MODEL: &str = "alexscaves:moddedmc/parts/cast_peppermint";
const HEX_MODEL: &str = "alexscaves:moddedmc/parts/cast_sugar_hex";

static PRESENTATION: OnceLock<Presentation> = OnceLock::new();
// The original seeking ID is live/synced, not part of the saved Peppermint NBT.
static SEEKING: LazyLock<Mutex<HashMap<[u8; 16], [u8; 16]>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct Presentation {
    api: Displays,
    hex: Vec<u8>,
    peppermint: Vec<u8>,
    instances: Mutex<HashMap<[u8; 16], i32>>,
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::Random,
        WorldExtension::ClipColliders,
        WorldExtension::CollisionShape,
        WorldExtension::DimensionMinimumY,
    ] {
        content.require_extension(extension)?;
    }
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::MobGeometry,
        EntitiesExtension::VerticalCollision,
    ] {
        entities.require_extension(extension)?;
    }
    projectile_world::require_named_actors()?;
    stacks::require()?.require_damage()?;
    stacks::require_displays()?;
    player_swing::require()?;
    Ok(())
}

struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        // Keep the registered command actor ownerless. Only real casts carry damage state.
        matches!(kind, HEX | PEPPERMINT).then(|| kind.as_bytes().to_vec())
    }
}

pub(crate) fn register_actor(
    registry: &mut Registry<'_>,
    kind: &str,
    width: f32,
    height: f32,
) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    if PRESENTATION.get().is_none() {
        let model = |key| {
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {"minecraft:item_model": key},
            }))
            .map_err(|_| RegistrationError::InvalidDefinition)
        };
        PRESENTATION
            .set(Presentation {
                api: stacks::require_displays().map_err(unavailable)?,
                hex: model(HEX_MODEL)?,
                peppermint: model(PEPPERMINT_MODEL)?,
                instances: Mutex::default(),
            })
            .map_err(|_| RegistrationError::DuplicateId)?;
    }
    projectile_world::require_named_actors()
        .map_err(unavailable)?
        .register_physical::<Factory>(registry, kind, width, height)
}

#[derive(Deserialize, Serialize)]
struct Cast {
    spell: String,
    #[serde(rename = "Owner")]
    owner: fastnbt::IntArray,
    #[serde(rename = "DespawnsIn", deserialize_with = "read_remaining")]
    left: i32,
    #[serde(rename = "Straight", default)]
    straight: bool,
    #[serde(rename = "LaunchYaw", default)]
    launch_yaw: f32,
    #[serde(rename = "HexScale", default = "ordinary_hex_scale")]
    hex_scale: f32,
    #[serde(rename = "StartAngle")]
    start_angle: f32,
    #[serde(rename = "SpinAngle")]
    spin_angle: f32,
    center: Option<[f64; 3]>,
    movement: [f64; 3],
}

fn read_remaining<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<i32, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::Byte(n) if n >= 0 => Ok(i32::from(n)),
        Value::Int(n) if (0..=280).contains(&n) => Ok(n),
        _ => Err(serde::de::Error::custom(
            "invalid Sugar Staff remaining lifetime",
        )),
    }
}

fn ordinary_hex_scale() -> f32 {
    1.
}

#[derive(Default)]
struct Enchanted {
    extra: u8,
    straight: bool,
    seek: bool,
    hex_size: u8,
    hex_duration: u8,
}

fn read_enchantments(archive: &[u8]) -> Enchanted {
    let Ok(root) = fastnbt::from_bytes::<HashMap<String, Value>>(archive) else {
        return Enchanted::default();
    };
    let Some(Value::Compound(components)) = root.get("components") else {
        return Enchanted::default();
    };
    let Some(Value::Compound(levels)) = components.get("minecraft:enchantments") else {
        return Enchanted::default();
    };
    let level = |id: &str, max: u8| match levels.get(id) {
        Some(Value::Int(n)) => (*n).clamp(0, i32::from(max)) as u8,
        _ => 0,
    };
    Enchanted {
        extra: level("alexscaves:multiple_mint", 2),
        straight: level("alexscaves:peppermint_punting", 1) != 0,
        seek: level("alexscaves:seekcandy", 1) != 0,
        hex_size: level("alexscaves:humungous_hex", 2),
        hex_duration: level("alexscaves:spell_lasting", 3),
    }
}

fn orbit_offset(age: i32, degrees: f32, full_radius: f32) -> [f64; 3] {
    let radius = f64::from((age as f32 / 30.).clamp(0., 1.) * full_radius);
    let (sine, cosine) = (-degrees.to_radians()).sin_cos();
    [f64::from(sine) * radius, 0., f64::from(cosine) * radius]
}

fn orbit_center(entity: Entity<'_>) -> Option<[f64; 3]> {
    let [x, y, z] = entity.view()?.position;
    let body = entity.body()?;
    let height = (body.max[1] - body.min[1]) as f32;
    // SugarStaffItem and SpinningPeppermintEntity read getBbHeight, not eye height.
    Some([x, y + f64::from(height * 0.45), z])
}

struct Plan {
    kind: &'static str,
    cooldown: u32,
    lifetime: i32,
    count: u8,
    position: [f64; 3],
    straight: bool,
    yaw: f32,
    seek: Option<[u8; 16]>,
    hex_scale: f32,
}

fn cast_plan(world: World<'_>, player: Entity<'_>, enchants: Enchanted) -> Option<Plan> {
    let view = player.view()?;
    if player.flags() & ENTITY_SNEAKING != 0 {
        let mut at = view.position;
        at[1] += player.eye_height()?;
        Some(Plan {
            kind: HEX,
            cooldown: HEX_TICKS as u32,
            lifetime: HEX_TICKS + 60 * i32::from(enchants.hex_duration),
            count: 1,
            position: crate::melted_caramel::ground_below(world, at)?,
            straight: false,
            yaw: 0.,
            seek: None,
            hex_scale: 1. + 0.25 * f32::from(enchants.hex_size),
        })
    } else {
        let seek = enchants
            .seek
            .then(|| {
                crate::sea_staff::acquire_target(
                    world,
                    player,
                    view,
                    player.eye_height()?,
                    SEEK_SIGHT,
                )
            })
            .flatten();
        Some(Plan {
            kind: PEPPERMINT,
            cooldown: if seek.is_some() {
                50
            } else if enchants.straight {
                20
            } else {
                80
            },
            lifetime: ORBIT_TICKS,
            count: 3 + enchants.extra,
            position: orbit_center(player)?,
            straight: enchants.straight,
            yaw: view.head_yaw,
            seek,
            hex_scale: 1.,
        })
    }
}

struct WitchCast {
    kind: &'static str,
    lifetime: i32,
    count: u8,
    position: [f64; 3],
    straight: bool,
    yaw: f32,
    movement: [f64; 3],
}

pub(crate) fn licowitch_mints(world: World<'_>, witch: Entity<'_>, target: [f64; 3]) -> bool {
    let (Some(view), Some(straight), Some(right)) = (
        witch.view(),
        witch.world_random_int(2),
        witch.is_right_handed(),
    ) else {
        return false;
    };
    let [x, y, z] = view.position;
    let yaw = (-(target[0] - x).atan2(target[2] - z)).to_degrees() as f32;
    let (sin, cos) = f64::from(-view.body_yaw).to_radians().sin_cos();
    let hand = f64::from(if right { -0.18_f32 } else { 0.18_f32 });
    let reach = 1.625;
    emit_licowitch(
        world,
        witch,
        WitchCast {
            kind: PEPPERMINT,
            lifetime: LICOWITCH_ORBIT_TICKS,
            count: 3,
            position: [
                x + hand * cos + reach * sin,
                y + reach,
                z + reach * cos - hand * sin,
            ],
            straight: straight == 0,
            yaw,
            movement: [0.; 3],
        },
    )
}

pub(crate) fn licowitch_hex(world: World<'_>, witch: Entity<'_>, target_eyes: [f64; 3]) -> bool {
    let ground = |eyes| crate::melted_caramel::ground_below(world, eyes);
    let Some((view, eye_height)) = witch.view().zip(witch.eye_height()) else {
        return false;
    };
    let [x, y, z] = view.position;
    let (Some(source), Some(target)) = (ground([x, y + eye_height, z]), ground(target_eyes)) else {
        return false;
    };
    emit_licowitch(
        world,
        witch,
        WitchCast {
            kind: HEX,
            lifetime: HEX_TICKS,
            count: 1,
            position: [source[0], target[1], source[2]],
            straight: false,
            yaw: 0.,
            movement: [
                (target[0] - source[0]) * 0.25,
                0.,
                (target[2] - source[2]) * 0.25,
            ],
        },
    )
}

fn emit_licowitch(world: World<'_>, witch: Entity<'_>, plan: WitchCast) -> bool {
    let (Some(owner), Ok(named)) = (
        mobs::require().ok().and_then(|api| api.uuid(witch)),
        projectile_world::require_named(),
    ) else {
        return false;
    };
    let mut emitted = false;
    for i in 0..plan.count {
        let cast = Cast {
            spell: plan.kind.into(),
            owner: uuid_words(owner),
            left: plan.lifetime,
            straight: plan.straight,
            launch_yaw: 180. + plan.yaw + (f32::from(i) - 1.) * 30.,
            hex_scale: 1.,
            start_angle: f32::from(i) * 360. / f32::from(plan.count),
            spin_angle: 0.,
            center: None,
            movement: plan.movement,
        };
        if let (Some(uuid), Ok(bytes)) = (new_uuid(world), fastnbt::to_bytes(&cast)) {
            emitted |= named.spawn(world, plan.kind, uuid, plan.position, &bytes);
        }
    }
    emitted
}

pub(crate) fn use_staff(click: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseResult {
    let _ = (|| -> Option<()> {
        let player = click.player?;
        if !player.player_item_ready(ID, 0) {
            return None;
        }
        let original = click.stack.read()?;
        let plan = cast_plan(click.world, player, read_enchantments(&original))?;
        let owner = mobs::require().ok()?.uuid(player)?;
        let named = projectile_world::require_named().ok()?;
        let worn = if click.creative {
            None
        } else {
            Some(stacks::require().ok()?.damage(&original, 1)?)
        };
        let launches: Vec<_> = (0..plan.count)
            .map(|index| {
                let state = Cast {
                    spell: plan.kind.into(),
                    owner: uuid_words(owner),
                    left: plan.lifetime,
                    straight: plan.straight,
                    launch_yaw: 180. + plan.yaw + (f32::from(index) - 1.) * 15.,
                    hex_scale: plan.hex_scale,
                    start_angle: f32::from(index) * 360. / f32::from(plan.count),
                    spin_angle: 0.,
                    center: None,
                    movement: [0.; 3],
                };
                Some((new_uuid(click.world)?, fastnbt::to_bytes(&state).ok()?))
            })
            .collect::<Option<_>>()?;
        if !player.player_item_ready(ID, plan.cooldown) {
            return None;
        }
        if let Some(worn) = worn
            && !click.stack.write(&worn)
        {
            return None;
        }
        let mut any = false;
        for (uuid, payload) in launches {
            if named.spawn(click.world, plan.kind, uuid, plan.position, &payload) {
                any = true;
                if let Some(target) = plan.seek {
                    SEEKING
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(uuid, target);
                }
            }
        }
        if any {
            let cue = if plan.kind == HEX {
                "alexscaves:sugar_staff_cast_hex"
            } else {
                "alexscaves:sugar_staff_cast_peppermint"
            };
            if let (Ok(effects), Some(view)) = (effects::require(), player.view()) {
                effects.play_sound(
                    click.world,
                    view.position.map(f64::floor),
                    cue,
                    SOUND_PLAYERS,
                    1.,
                    1.,
                );
            }
            if let (Ok(swing), Some(player)) = (player_swing::require(), player.as_player()) {
                swing.swing(player, click.main_hand);
            }
        }
        Some(())
    })();
    ItemUseResult::Handled
}

fn seek_position(world: World<'_>, target: &[u8; 16]) -> Option<[f64; 3]> {
    let id = mobs::require().ok()?.by_uuid(world, target)?;
    entities::require().ok()?.with_entity(world, id, |target| {
        let mut position = target.view()?.position;
        position[1] += target.eye_height()?;
        Some(position)
    })?
}

fn orbit(actor: Entity<'_>, owner: Option<Entity<'_>>, target: Option<[f64; 3]>, cast: &mut Cast) {
    let Some(view) = actor.view() else { return };
    let age = actor.age().unwrap_or(0);
    let old_center = cast.center;
    let radius = if let Some(eye) = target {
        let delta: [f64; 3] = std::array::from_fn(|i| eye[i] - view.position[i]);
        let length = delta.into_iter().map(|v| v * v).sum::<f64>().sqrt().max(1.);
        cast.center = Some(std::array::from_fn(|i| {
            view.position[i] + delta[i] / length
        }));
        4. - 4. * (age as f32 / 30.).clamp(0., 1.)
    } else {
        if let Some(center) = owner.and_then(orbit_center) {
            cast.center = Some(center);
        }
        RADIUS
    };
    let Some(center) = old_center else {
        cast.center = Some(view.position);
        return;
    };
    actor.move_by(cast.movement);
    let Some(at) = actor.view() else { return };
    let offset = orbit_offset(age, cast.start_angle + cast.spin_angle, radius);
    cast.movement = std::array::from_fn(|i| {
        (center[i] + offset[i] - at.position[i]) * (0.05 * f64::from(ORBIT_SPEED))
    });
    cast.spin_angle += ORBIT_SPEED;
}

fn straight_motion(mut moving: [f64; 3], yaw: f32, vertical_collision: bool) -> [f64; 3] {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let push = f64::from(0.01 * ORBIT_SPEED);
    let drag = f64::from(0.9_f32);
    moving[0] = (moving[0] + f64::from(sin) * push) * drag;
    moving[1] = moving[1] * drag - 0.08;
    moving[2] = (moving[2] - f64::from(cos) * push) * drag;
    if vertical_collision {
        moving[0] *= 0.4;
        moving[1] += f64::from(0.9_f32);
        moving[2] *= 0.4;
    }
    moving
}

fn stop_clipped_axes(moving: &mut [f64; 3], before: [f64; 3], after: [f64; 3]) {
    // Vanilla Entity.move zeros only a clipped horizontal component. Keep
    // the tangent and retain vertical velocity for the next bounce frame.
    for axis in [0, 2] {
        if (after[axis] - before[axis] - moving[axis]).abs() > 1e-7 {
            moving[axis] = 0.;
        }
    }
}

fn move_peppermint(
    actor: Entity<'_>,
    owner: Option<Entity<'_>>,
    target: Option<[f64; 3]>,
    cast: &mut Cast,
) {
    if cast.straight {
        let Some(before) = actor.view() else {
            return;
        };
        cast.movement = straight_motion(
            cast.movement,
            cast.launch_yaw,
            actor.vertical_collision() == Some(true),
        );
        cast.spin_angle += ORBIT_SPEED;
        actor.move_by(cast.movement);
        if let Some(after) = actor.view() {
            stop_clipped_axes(&mut cast.movement, before.position, after.position);
        }
    } else {
        orbit(actor, owner, target, cast);
    }
}

fn impact(world: World<'_>, actor: Entity<'_>, owner: Entity<'_>, hex: bool, cast: &Cast) -> bool {
    let ending = cast.left < 5;
    let (Ok(entities), Ok(mobs), Some(bounds), Some(source)) = (
        entities::require(),
        mobs::require(),
        actor.body(),
        actor.view(),
    ) else {
        return false;
    };
    let (damage, amount) = if hex {
        ("minecraft:indirect_magic", if ending { 6. } else { 1. })
    } else {
        ("minecraft:mob_projectile", 3.)
    };
    let (min, max) = if hex {
        // The released Hex refreshes horizontal dimensions, but the
        // four-block center-distance limit in hurtEntities never scales.
        let half = 2. * f64::from(cast.hex_scale);
        let [x, y, z] = source.position;
        ([x - half, y, z - half], [x + half, y + 0.25, z + half])
    } else {
        (bounds.min, bounds.max)
    };
    let mut hit = false;
    for id in entities.entities_matching(world, min, max, actor.id(), ENTITY_NON_LIVING) {
        entities.with_entity(world, id, |victim| {
            if victim.id() == owner.id()
                || victim.flags() & ENTITY_ALIVE == 0
                || if crate::mob_catalog::logical_entity_id(owner) == crate::licowitch::ID {
                    crate::licowitch::friendly_spell(mobs, owner, victim)
                } else {
                    mobs.allied(victim, owner)
                }
            {
                return;
            }
            let Some(view) = victim.view() else { return };
            let delta: [f64; 3] = std::array::from_fn(|i| view.position[i] - source.position[i]);
            if hex && delta.into_iter().map(|v| v * v).sum::<f64>() > 16. {
                return;
            }
            let accepted = mobs.hurt_from(victim, actor, owner, damage, amount) == Some(true);
            hit |= accepted;
            if (hex && ending) || (!hex && accepted) {
                let strength = if hex {
                    f64::from(0.9_f32)
                } else {
                    f64::from(0.3_f32)
                };
                mobs.projectile_knockback(victim, strength, [delta[0], delta[2]], None);
            }
        });
    }
    hit
}

impl Presentation {
    fn show(&self, event: &Event<'_>, hex: bool, cast: &Cast) {
        let Some(view) = event.actor.entity.view() else {
            return;
        };
        let mut position = view.position;
        let rotation = if hex {
            position[1] += 0.015;
            [0., 0., 0., 1.]
        } else {
            position[1] += 0.2;
            let (sin, cos) = (-0.5 * cast.spin_angle.to_radians()).sin_cos();
            [0., 0., sin, cos]
        };
        let scale = if hex {
            4. * cast.hex_scale
        } else {
            0.8 * (cast.left as f32 / 10.).min(1.)
        };
        let display = ItemDisplay {
            position,
            rotation,
            scale,
            interpolation: 1,
            context: 0,
        };
        let key = event.actor.uuid;
        let previous = self
            .instances
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .copied();
        if previous.is_some_and(|id| self.api.update(event.world, id, &display)) {
            return;
        }
        let stack = if hex { &self.hex } else { &self.peppermint };
        if let Some(id) = self.api.spawn_item(event.world, stack, &display) {
            self.instances
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, id);
        }
    }

    fn hide(&self, event: &Event<'_>) {
        let prior = self
            .instances
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&event.actor.uuid);
        if let Some(id) = prior {
            self.api.remove(event.world, id);
        }
    }
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(mut cast) = event
        .actor
        .data()
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<Cast>(bytes).ok())
    else {
        return false;
    };
    let hex = match cast.spell.as_str() {
        HEX => true,
        PEPPERMINT => false,
        _ => return false,
    };
    let Some(presentation) = PRESENTATION.get() else {
        return true;
    };
    let actor = event.actor.entity;
    let key = event.actor.uuid;
    match event.phase {
        Phase::Unloaded | Phase::Removed => {
            SEEKING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key);
            presentation.hide(event);
        }
        Phase::Tick if cast.left == 0 => {
            presentation.hide(event);
            actor.discard();
        }
        Phase::Tick => {
            cast.left -= 1;
            let seeking = (!hex)
                .then(|| {
                    SEEKING
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(&key)
                        .copied()
                })
                .flatten();
            let target = seeking
                .as_ref()
                .and_then(|id| seek_position(event.world, id));
            let resolved = read_uuid(&cast.owner)
                .and_then(|uuid| mobs::require().ok()?.by_uuid(event.world, &uuid))
                .and_then(|owner| {
                    entities::require()
                        .ok()?
                        .with_entity(event.world, owner, |owner| {
                            if !hex {
                                move_peppermint(actor, Some(owner), target, &mut cast);
                            }
                            impact(event.world, actor, owner, hex, &cast)
                        })
                });
            if resolved.is_none() && !hex {
                move_peppermint(actor, None, target, &mut cast);
            }
            if hex
                && cast.movement != [0.; 3]
                && let Some(view) = actor.view()
            {
                // SugarStaffHexEntity moves after impact, with no collider clipping.
                // Existing player-cast Hexes still have exactly zero motion.
                actor.set_position(std::array::from_fn(|axis| {
                    view.position[axis] + cast.movement[axis]
                }));
                const DRAG: [f64; 3] = [0.7_f32 as f64, 0.8_f32 as f64, 0.7_f32 as f64];
                for (delta, drag) in cast.movement.iter_mut().zip(DRAG) {
                    *delta *= drag;
                }
            }
            if seeking.is_some() && resolved == Some(true) {
                presentation.hide(event);
                actor.discard();
                return true;
            }
            presentation.show(event, hex, &cast);
            if let Ok(data) = fastnbt::to_bytes(&cast) {
                event.actor.set_data(&data);
            }
        }
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_radius_expands_over_thirty_loaded_ticks_then_stops() {
        assert_eq!(orbit_offset(0, 0., RADIUS), [0.; 3]);
        assert_eq!(orbit_offset(15, 0., RADIUS), [0., 0., 1.5]);
        assert_eq!(orbit_offset(30, 0., RADIUS), [0., 0., 3.]);
        assert_eq!(orbit_offset(80, 0., RADIUS), [0., 0., 3.]);
        assert!(orbit_offset(30, 90., RADIUS)[0] < -2.99);
        assert_eq!(ORBIT_SPEED, 7.);
    }

    #[test]
    fn item_component_levels_and_released_native_bounds_are_respected() {
        let archive = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "alexscaves:sugar_staff", "count": 1i32,
            "components": {"minecraft:enchantments": {
                "alexscaves:multiple_mint": 2i32,
                "alexscaves:peppermint_punting": 1i32,
                "alexscaves:seekcandy": 1i32,
                "alexscaves:humungous_hex": 2i32,
                "alexscaves:spell_lasting": 3i32,
            }}
        }))
        .unwrap();
        let e = read_enchantments(&archive);
        assert_eq!(
            (e.extra, e.straight, e.seek, e.hex_size, e.hex_duration),
            (2, true, true, 2, 3)
        );
        assert_eq!(HEX_TICKS + 60 * i32::from(e.hex_duration), 280);
        assert_eq!(1. + 0.25 * f32::from(e.hex_size), 1.5);
    }

    #[test]
    fn straight_mint_accelerates_and_bounces_without_using_launch_speed() {
        let flying = straight_motion([0.; 3], 180., false);
        assert!(flying[0].abs() < 1e-7);
        assert_eq!(flying[1], -0.08);
        assert!((0.0629..0.0631).contains(&flying[2]));
        let bounce = straight_motion(flying, 180., true);
        assert!(bounce[1] > 0.74);
        assert!(bounce[2] < flying[2]);
    }

    #[test]
    fn one_wall_axis_does_not_erase_motion_along_the_wall() {
        let mut velocity = [0.35, -0.12, 0.42];
        stop_clipped_axes(&mut velocity, [100.; 3], [100.13, 100., 100.42]);
        assert_eq!(velocity, [0., -0.12, 0.42]);
    }

    #[test]
    fn cold_payload_reads_original_signed_byte_and_new_long_int() {
        for (remaining, want) in [(Value::Byte(100), 100), (Value::Int(280), 280)] {
            let bytes = fastnbt::to_bytes(&fastnbt::nbt!({
                "spell":"alexscaves:sugar_staff_hex",
                "Owner":uuid_words([4; 16]),
                "DespawnsIn":remaining,
                "StartAngle":0_f32,
                "SpinAngle":0_f32,
                "movement":[0_f64,0_f64,0_f64],
            }))
            .unwrap();
            let saved: Cast = fastnbt::from_bytes(&bytes).unwrap();
            assert_eq!(
                (saved.left, saved.hex_scale, saved.straight),
                (want, 1., false)
            );
        }
    }

    #[test]
    fn spell_payload_keeps_real_owner_and_loaded_expiry() {
        let original = Cast {
            spell: HEX.into(),
            owner: uuid_words([7; 16]),
            left: HEX_TICKS,
            straight: false,
            launch_yaw: 0.,
            hex_scale: 1.,
            start_angle: 0.,
            spin_angle: 0.,
            center: None,
            movement: [0.; 3],
        };
        let bytes = fastnbt::to_bytes(&original).unwrap();
        let saved: Cast = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(read_uuid(&saved.owner), Some([7; 16]));
        assert_eq!(saved.left, 100);
    }
}
