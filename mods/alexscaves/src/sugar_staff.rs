//! The released Sugar Staff's ordinary orbit and crouched ground Hex.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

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
const ORBIT_TICKS: u8 = 80;
const HEX_TICKS: u8 = 100;
// SpinningPeppermintEntity.m_8119_ writes these before every movement step,
// overriding the item use method's 3.5-block / 12-degree launch values.
const RADIUS: f32 = 3.;
const ORBIT_SPEED: f32 = 7.;
const PEPPERMINT_MODEL: &str = "alexscaves:moddedmc/parts/cast_peppermint";
const HEX_MODEL: &str = "alexscaves:moddedmc/parts/cast_sugar_hex";

static PRESENTATION: OnceLock<Presentation> = OnceLock::new();

struct Presentation {
    api: Displays,
    hex: Vec<u8>,
    peppermint: Vec<u8>,
    instances: Mutex<HashMap<[u8; 16], i32>>,
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::Random,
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
    #[serde(rename = "DespawnsIn")]
    left: u8,
    #[serde(rename = "StartAngle")]
    start_angle: f32,
    #[serde(rename = "SpinAngle")]
    spin_angle: f32,
    center: Option<[f64; 3]>,
    movement: [f64; 3],
}

fn relative_orbit(age: i32, degrees: f32) -> [f64; 3] {
    let radius = f64::from((age as f32 / 30.).clamp(0., 1.) * RADIUS);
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

fn cast_plan(
    world: World<'_>,
    player: Entity<'_>,
) -> Option<(&'static str, u8, [f64; 3], &'static [f32])> {
    if player.flags() & ENTITY_SNEAKING != 0 {
        let mut at = player.view()?.position;
        at[1] += player.eye_height()?;
        let ground = crate::melted_caramel::ground_below(world, at)?;
        Some((HEX, HEX_TICKS, ground, &[0.]))
    } else {
        Some((
            PEPPERMINT,
            ORBIT_TICKS,
            orbit_center(player)?,
            &[0., 120., 240.],
        ))
    }
}

pub(crate) fn use_staff(click: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseResult {
    let _ = (|| -> Option<()> {
        let player = click.player?;
        if !player.player_item_ready(ID, 0) {
            return None;
        }
        let (kind, cooldown, position, angles) = cast_plan(click.world, player)?;
        let owner = mobs::require().ok()?.uuid(player)?;
        let named = projectile_world::require_named().ok()?;
        let original = click.stack.read()?;
        let worn = if click.creative {
            None
        } else {
            Some(stacks::require().ok()?.damage(&original, 1)?)
        };
        let launches: Vec<_> = angles
            .iter()
            .map(|&start_angle| {
                let state = Cast {
                    spell: kind.into(),
                    owner: uuid_words(owner),
                    left: cooldown,
                    start_angle,
                    spin_angle: 0.,
                    center: None,
                    movement: [0.; 3],
                };
                Some((new_uuid(click.world)?, fastnbt::to_bytes(&state).ok()?))
            })
            .collect::<Option<_>>()?;
        if !player.player_item_ready(ID, u32::from(cooldown)) {
            return None;
        }
        if let Some(worn) = worn
            && !click.stack.write(&worn)
        {
            return None;
        }
        let mut any = false;
        for (uuid, payload) in launches {
            any |= named.spawn(click.world, kind, uuid, position, &payload);
        }
        if any {
            let cue = if kind == HEX {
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

fn orbit(actor: Entity<'_>, owner: Option<Entity<'_>>, cast: &mut Cast) {
    let Some(view) = actor.view() else { return };
    let old_center = cast.center;
    if let Some(center) = owner.and_then(orbit_center) {
        cast.center = Some(center);
    }
    let Some(center) = old_center else {
        cast.center = Some(view.position);
        return;
    };
    actor.move_by(cast.movement);
    let Some(at) = actor.view() else { return };
    let offset = relative_orbit(actor.age().unwrap_or(0), cast.start_angle + cast.spin_angle);
    cast.movement = std::array::from_fn(|i| {
        (center[i] + offset[i] - at.position[i]) * (0.05 * f64::from(ORBIT_SPEED))
    });
    cast.spin_angle += ORBIT_SPEED;
}

fn impact(world: World<'_>, actor: Entity<'_>, owner: Entity<'_>, hex: bool, ending: bool) {
    let (Ok(entities), Ok(mobs), Some(bounds), Some(source)) = (
        entities::require(),
        mobs::require(),
        actor.body(),
        actor.view(),
    ) else {
        return;
    };
    let (damage, amount) = if hex {
        ("minecraft:indirect_magic", if ending { 6. } else { 1. })
    } else {
        ("minecraft:mob_projectile", 3.)
    };
    for id in
        entities.entities_matching(world, bounds.min, bounds.max, actor.id(), ENTITY_NON_LIVING)
    {
        entities.with_entity(world, id, |victim| {
            if victim.id() == owner.id()
                || victim.flags() & ENTITY_ALIVE == 0
                || mobs.allied(victim, owner)
            {
                return;
            }
            let Some(view) = victim.view() else { return };
            let delta: [f64; 3] = std::array::from_fn(|i| view.position[i] - source.position[i]);
            if hex && delta.into_iter().map(|v| v * v).sum::<f64>() > 16. {
                return;
            }
            let accepted = mobs.hurt_from(victim, actor, owner, damage, amount) == Some(true);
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
}

impl Presentation {
    fn show(&self, event: &Event<'_>, hex: bool, spin: f32, remaining: u8) {
        let Some(view) = event.actor.entity.view() else {
            return;
        };
        let mut position = view.position;
        let rotation = if hex {
            position[1] += 0.015;
            [0., 0., 0., 1.]
        } else {
            position[1] += 0.2;
            let (sin, cos) = (-0.5 * spin.to_radians()).sin_cos();
            [0., 0., sin, cos]
        };
        let scale = if hex {
            4.
        } else {
            0.8 * (f32::from(remaining) / 10.).min(1.)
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
    match event.phase {
        Phase::Unloaded | Phase::Removed => presentation.hide(event),
        Phase::Tick if cast.left == 0 => {
            presentation.hide(event);
            actor.discard();
        }
        Phase::Tick => {
            cast.left -= 1;
            let resolved = read_uuid(&cast.owner)
                .and_then(|uuid| mobs::require().ok()?.by_uuid(event.world, &uuid))
                .and_then(|owner| {
                    entities::require()
                        .ok()?
                        .with_entity(event.world, owner, |owner| {
                            if !hex {
                                orbit(actor, Some(owner), &mut cast);
                            }
                            impact(event.world, actor, owner, hex, cast.left < 5);
                        })
                });
            if resolved.is_none() && !hex {
                orbit(actor, None, &mut cast);
            }
            presentation.show(event, hex, cast.spin_angle, cast.left);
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
        assert_eq!(relative_orbit(0, 0.), [0.; 3]);
        assert_eq!(relative_orbit(15, 0.), [0., 0., 1.5]);
        assert_eq!(relative_orbit(30, 0.), [0., 0., 3.]);
        assert_eq!(relative_orbit(80, 0.), [0., 0., 3.]);
        assert!(relative_orbit(30, 90.)[0] < -2.99);
        assert_eq!(ORBIT_SPEED, 7.);
    }

    #[test]
    fn spell_payload_keeps_real_owner_and_loaded_expiry() {
        let original = Cast {
            spell: HEX.into(),
            owner: uuid_words([7; 16]),
            left: HEX_TICKS,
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
