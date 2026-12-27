//! Native charged and melee spirits from the released Extinction Spear.
use std::num::NonZeroU32;

use moddedmc_api::{
    InterfaceUnavailable,
    abi::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, EntityChange, SET_MOTION, SOUND_BLOCKS,
        SOUND_NEUTRAL, SOUND_PLAYERS,
    },
    content::{World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment,
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    mobs,
    native_entity::{Event, Phase},
    projectile_world::{self, ProjectileFactory, Summon},
};
use serde::{Deserialize, Serialize};

use crate::weapon_enchantments::level_in_archive;

pub(crate) const ITEM: &str = "alexscaves:extinction_spear";
pub(crate) const SPIRIT: &str = "alexscaves:dinosaur_spirit";
pub(crate) const DAMAGE: &str = crate::release_damage_keys::SPIRIT_DINOSAUR;
const SUMMON: &str = "alexscaves:extinction_spear_summon";
const START_TICKS: u32 = 72_000;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    equipment::require()?.require_living_use_details()?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    moddedmc_api::content::require()?.require_extension(WorldExtension::GameTime)?;
    projectile_world::require_named_commands()?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
enum Ability {
    Orbit {
        offset: f32,
    },
    Bite {
        target: [i8; 16],
        level: i32,
        delay: u8,
        ready: u8,
        since: u8,
    },
    Ferry {
        target: [i8; 16],
        level: i32,
        since: u16,
    },
}

#[derive(Serialize, Deserialize)]
struct Spirit {
    actor: String,
    owner: Option<[i8; 16]>,
    ability: Ability,
    fading: bool,
    fade: u8,
    motion: [f64; 3],
}

impl Spirit {
    fn new(owner: Option<[u8; 16]>, ability: Ability) -> Self {
        Self {
            actor: SPIRIT.into(),
            owner: owner.map(|uuid| uuid.map(u8::cast_signed)),
            ability,
            fading: false,
            fade: 0,
            motion: [0.; 3],
        }
    }

    fn save(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(self).ok()
    }
}

pub(crate) struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == SPIRIT).then_some(())?;
        Spirit::new(None, Ability::Orbit { offset: 0. }).save()
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        (kind == SPIRIT).then_some(())?;
        Spirit::new(
            summon.uuid("UsingPlayerUUID"),
            Ability::Orbit { offset: 0. },
        )
        .save()
    }
}

fn spawn(world: World<'_>, spirit: Spirit, position: [f64; 3]) -> bool {
    let (Some(bytes), Ok(actors)) = (spirit.save(), projectile_world::require_named()) else {
        return false;
    };
    let mut uuid = rand::random::<[u8; 16]>();
    uuid[6] = uuid[6] & 0x0f | 0x40;
    uuid[8] = uuid[8] & 0x3f | 0x80;
    actors.spawn(world, SPIRIT, uuid, position, &bytes)
}

fn summon_sound(world: World<'_>, position: [f64; 3], audience: u8) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, position, SUMMON, audience, 1., 1.);
    }
}

pub(crate) fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    match ctx.phase {
        ItemUseStagePhase::Start if ctx.player.is_some() => {
            ItemUseControl::Start(NonZeroU32::new(START_TICKS).unwrap())
        }
        ItemUseStagePhase::Tick if elapsed == 1 => {
            if let (Some(player), Some(stack), Ok(mobs)) =
                (ctx.player, ctx.stack.read(), mobs::require())
                && let (Some(view), Some(owner)) = (player.view(), mobs.uuid(player))
            {
                let count = 3 + level_in_archive(&stack, "alexscaves:herd_phalanx");
                summon_sound(ctx.world, view.position, SOUND_PLAYERS);
                for index in 0..count {
                    let phase = index as f32 * (360. / count as f32);
                    spawn(
                        ctx.world,
                        Spirit::new(Some(owner), Ability::Orbit { offset: phase }),
                        view.position,
                    );
                }
            }
            ItemUseControl::Handled
        }
        ItemUseStagePhase::Release => crate::spears::use_spear(ctx, elapsed),
        _ => ItemUseControl::Handled,
    }
}

pub(crate) fn melee(world: World<'_>, attacker: Entity<'_>, target: Entity<'_>) {
    let (Ok(mobs), Ok(gear), Some(attacker_view), Some(target_view)) = (
        mobs::require(),
        equipment::require(),
        attacker.view(),
        target.view(),
    ) else {
        return;
    };
    mobs.set_on_fire(target, 100);
    let (Some(owner), Some(target)) = (mobs.uuid(attacker), mobs.uuid(target)) else {
        return;
    };
    let level = gear.living_held_stack(attacker, true).map_or(0, |stack| {
        level_in_archive(&stack, "alexscaves:chomping_spirit")
    });
    let position = [
        (attacker_view.position[0] + target_view.position[0]) * 0.5,
        attacker_view.position[1] + 1.,
        (attacker_view.position[2] + target_view.position[2]) * 0.5,
    ];
    spawn(
        world,
        Spirit::new(
            Some(owner),
            Ability::Bite {
                target: target.map(u8::cast_signed),
                level,
                delay: 5,
                ready: 0,
                since: 0,
            },
        ),
        position,
    );
}

pub(crate) fn ferry(world: World<'_>, attacker: Entity<'_>, target: Entity<'_>, stack: &[u8]) {
    let (Ok(mobs), Some(body), Some(view)) = (mobs::require(), target.body(), target.view()) else {
        return;
    };
    let (Some(owner), Some(target)) = (mobs.uuid(attacker), mobs.uuid(target)) else {
        return;
    };
    let p = [view.position[0], body.max[1], view.position[2]];
    summon_sound(world, p, SOUND_NEUTRAL);
    spawn(
        world,
        Spirit::new(
            Some(owner),
            Ability::Ferry {
                target: target.map(u8::cast_signed),
                level: level_in_archive(stack, "alexscaves:plummeting_flight"),
                since: 0,
            },
        ),
        p,
    );
}

pub(crate) fn tephra(world: World<'_>, actor: Entity<'_>, owner: Entity<'_>, center: [f64; 3]) {
    let (Ok(ents), Ok(mobs), Ok(fx), Ok(contact)) = (
        entities::require(),
        mobs::require(),
        effects::require(),
        projectile_world::require_actor_contact(),
    ) else {
        return;
    };
    const RANGE: f64 = 3.;
    fx.emit_game_event(world, "minecraft:explode", center, Some(owner.id()));
    let rng = || world.random_float().unwrap_or(0.5);
    fx.play_sound(
        world,
        center,
        "alexscaves:tephra_hit",
        SOUND_BLOCKS,
        4.,
        (1. + (rng() - rng()) * 0.2) * 0.7,
    );
    fx.particles(world, "minecraft:flame", center, [0.5; 3], 0.12, 20);
    let min = center.map(|v| (v - RANGE - 1.).floor());
    let max = center.map(|v| (v + RANGE + 1.).floor());
    for id in ents.entities_matching(world, min, max, actor.id(), 0) {
        if id == owner.id() {
            continue;
        }
        ents.with_entity(world, id, |target| {
            let (Some(view), Some(body)) = (target.view(), target.body()) else {
                return;
            };
            let kind = crate::mob_catalog::logical_entity_id(target);
            if kind == "alexscaves:luxtructosaurus"
                || target.flags() & ENTITY_ALIVE == 0
                || (view.kind & ENTITY_PLAYER != 0 && mobs.game_mode(target) == Some(3))
            {
                return;
            }
            let mut delta = std::array::from_fn(|axis| view.position[axis] - center[axis]);
            let distance = length(delta);
            if distance > RANGE {
                return;
            }
            if kind != "minecraft:tnt" {
                delta[1] += target.eye_height().unwrap_or(0.);
            }
            let len = length(delta);
            if len == 0. {
                return;
            }
            let seen = crate::frostmint_spear::exposure(world, contact, center, body.min, body.max);
            let intensity = (1. - distance / RANGE) * seen;
            let damage =
                (((intensity * intensity + intensity) / 2. * 9. * RANGE) + 1.) as i32 as f32;
            mobs.hurt_from(target, owner, owner, "minecraft:player_explosion", damage);
            let knockback = if view.kind & (ENTITY_PLAYER | ENTITY_LIVING) != 0 {
                crate::frostmint_spear::blast_knockback(target, intensity)
            } else {
                intensity
            };
            target.change(&EntityChange {
                mask: SET_MOTION,
                motion: std::array::from_fn(|i| view.motion[i] + delta[i] / len * knockback),
                ..Default::default()
            });
        });
    }
}

fn actively_holding(player: Entity<'_>) -> bool {
    let Ok(equipment) = equipment::require() else {
        return false;
    };
    equipment
        .living_use_state(player)
        .and_then(|use_state| use_state.main_hand)
        .and_then(|main| equipment.living_held_item(player, main))
        .as_deref()
        == Some(ITEM)
}

fn orbit_point(center: [f64; 3], offset: f32, owner_ticks: i32) -> [f64; 3] {
    let angle = f64::from(offset + owner_ticks.wrapping_mul(5) as f32).to_radians() as f32;
    let (s, c) = angle.sin_cos();
    [
        center[0] - f64::from(s) * 2.,
        center[1] + 1.,
        center[2] + f64::from(c) * 2.,
    ]
}

fn length(v: [f64; 3]) -> f64 {
    v.into_iter().map(|part| part * part).sum::<f64>().sqrt()
}

fn ferry_velocity_after_move(motion: [f64; 3], level: i32) -> [f64; 3] {
    let mut next = motion.map(|part| part * f64::from(0.9_f32));
    next[1] += 0.03 + f64::from(0.005_f32 * level as f32);
    next
}

fn advance_ferry(actor: Entity<'_>, motion: &mut [f64; 3], level: i32) -> Option<[f64; 3]> {
    // Move with the preceding velocity, then apply the released damping
    // and ascent. The existing spectral carrier has no physical collision;
    // this is the open-air path, not a replacement for the released body.
    actor.move_by(*motion);
    let moved = actor.view()?.position;
    *motion = ferry_velocity_after_move(*motion, level);
    Some(moved)
}

fn tick(event: &Event<'_>, spirit: &mut Spirit) -> bool {
    let (world, actor) = (event.world, event.actor.entity);
    let (Some(view), Ok(entities), Ok(mobs)) = (actor.view(), entities::require(), mobs::require())
    else {
        return false;
    };
    let position = view.position;
    let owner = spirit
        .owner
        .and_then(|owner| mobs.by_uuid(world, &owner.map(i8::cast_unsigned)));
    if owner.is_none() {
        spirit.fading = true;
    }
    if spirit.fading {
        spirit.fade = spirit.fade.saturating_sub(1);
        if owner.is_some()
            && let Ability::Ferry { level, .. } = &spirit.ability
        {
            // The released winged spirit continues ascending during its
            // terminal fade, but an expired carry never lifts the target.
            return spirit.fade != 0
                && advance_ferry(actor, &mut spirit.motion, *level).is_some();
        }
        actor.set_position(std::array::from_fn(|i| position[i] + spirit.motion[i]));
        return spirit.fade != 0;
    }
    match &mut spirit.ability {
        Ability::Orbit { offset } => {
            let Some((center, active, age)) = owner
                .and_then(|id| {
                    entities.with_entity(world, id, |player| {
                        player.view().map(|view| {
                            (
                                view.position,
                                player.flags() & ENTITY_ALIVE != 0 && actively_holding(player),
                                player.age().unwrap_or(0),
                            )
                        })
                    })
                })
                .flatten()
            else {
                return false;
            };
            if !active {
                spirit.fading = true;
            }
            // The owner, not the saved world's clock, determines the phase.
            let next = orbit_point(center, *offset, age);
            let motion = std::array::from_fn(|i| (next[i] - position[i]) * 0.25);
            actor.set_position(std::array::from_fn(|i| position[i] + motion[i]));
            spirit.motion = motion;
        }
        Ability::Bite {
            target,
            level,
            delay,
            ready,
            since,
        } => {
            if *delay != 0 {
                *delay -= 1;
                if *delay == 0 {
                    summon_sound(world, position, SOUND_NEUTRAL);
                }
                return true;
            }
            if *since != 0 {
                *ready = ready.saturating_add(1).min(5);
            }
            *since = since.saturating_add(1);
            let id = mobs.by_uuid(world, &target.map(i8::cast_unsigned));
            if let (Some(id), Some(owner)) = (id, owner) {
                entities.with_entity(world, id, |target| {
                    let (Some(view), Some(body)) = (target.view(), target.body()) else {
                        return;
                    };
                    let delta = std::array::from_fn(|i| view.position[i] - position[i]);
                    let distance = length(delta);
                    if distance < (body.max[0] - body.min[0]) + 3.5 {
                        if *ready == 5 {
                            entities.with_entity(world, owner, |owner| {
                                mobs.hurt_from(
                                    target,
                                    owner,
                                    owner,
                                    DAMAGE,
                                    (3 + 2 * *level) as f32,
                                );
                            });
                            spirit.fading = true;
                        }
                    } else {
                        spirit.motion = delta.map(|v| v / distance.max(1.) * f64::from(0.15_f32));
                    }
                });
            }
            actor.set_position(std::array::from_fn(|i| position[i] + spirit.motion[i]));
            spirit.fading |= *since > 20;
        }
        Ability::Ferry {
            target,
            level,
            since,
        } => {
            let Some(moved) = advance_ferry(actor, &mut spirit.motion, *level) else {
                return false;
            };
            let target = mobs.by_uuid(world, &target.map(i8::cast_unsigned));
            if i32::from(*since) >= 40 + *level * 5 || target.is_none() {
                spirit.fading = true;
            } else if let Some(target) = target {
                // The released carry uses the spirit's actual position
                // after that tick's motion, not its previous origin.
                ents_carry(entities, world, target, moved);
                *since += 1;
            }
        }
    }
    spirit.fade = spirit.fade.saturating_add(1).min(10);
    // A stock player gets a real moving cue without claiming the original
    // animated creature renderers are available on the native carrier.
    if world.game_time().is_some_and(|tick| tick % 3 == 0)
        && let Ok(fx) = effects::require()
    {
        fx.particles(
            world,
            "minecraft:soul",
            position,
            [0.16, 0.22, 0.16],
            0.025,
            2,
        );
    }
    true
}

fn ents_carry(entities: entities::Entities, world: World<'_>, target: i32, anchor: [f64; 3]) {
    entities.with_entity(world, target, |target| {
        if let Some(body) = target.body() {
            target.change(&EntityChange {
                mask: SET_MOTION,
                ..Default::default()
            });
            target.set_position([
                anchor[0],
                anchor[1] - (body.max[1] - body.min[1]),
                anchor[2],
            ]);
        }
    });
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(data) = event.actor.data() else {
        return false;
    };
    let Ok(mut spirit) = serde_json::from_slice::<Spirit>(&data) else {
        return false;
    };
    if spirit.actor != SPIRIT {
        return false;
    }
    if event.phase == Phase::Tick {
        if !tick(event, &mut spirit) {
            event.actor.entity.discard();
        } else if let Some(data) = spirit.save() {
            event.actor.set_data(&data);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_orbit_and_bite_saved_payloads_round_trip() {
        let uuid = [239; 16];
        for ability in [
            Ability::Orbit { offset: 120. },
            Ability::Bite {
                target: uuid.map(u8::cast_signed),
                level: 2,
                delay: 5,
                ready: 0,
                since: 0,
            },
        ] {
            let bytes = Spirit::new(Some(uuid), ability).save().unwrap();
            let read = serde_json::from_slice::<Spirit>(&bytes).unwrap();
            assert_eq!(read.actor, SPIRIT);
            assert_eq!(read.owner.unwrap().map(i8::cast_unsigned), uuid);
        }
    }

    #[test]
    fn ferry_moves_before_damping_and_uses_the_released_f32_coefficients() {
        let mut low = [0.0; 3];
        let mut high = [0.0; 3];
        let mut low_rise = 0.0;
        let mut high_rise = 0.0;
        for _ in 0..40 {
            low_rise += low[1];
            low = ferry_velocity_after_move(low, 0);
        }
        for _ in 0..55 {
            high_rise += high[1];
            high = ferry_velocity_after_move(high, 3);
        }
        assert!((low_rise - 9.044_341_150_181_669).abs() < 1e-10);
        assert!((high_rise - 20.263_690_704_698_313).abs() < 1e-10);
        let first = ferry_velocity_after_move([0.0; 3], 3);
        assert_eq!(first, [0.0, 0.03 + f64::from(0.005_f32 * 3.0), 0.0]);
        let second = ferry_velocity_after_move(first, 3);
        assert_eq!(second[1], first[1] * f64::from(0.9_f32) + first[1]);
    }

    #[test]
    fn ring_advances_five_degrees_and_returns_after_one_revolution() {
        let a = orbit_point([0.; 3], 0., 0);
        let b = orbit_point([0.; 3], 0., 1);
        assert_eq!(a, [0., 1., 2.]);
        assert!(b[0] < 0. && b[2] < 2.);
        let end = orbit_point([0.; 3], 0., 72);
        assert!(
            a.into_iter()
                .zip(end)
                .all(|(a, b)| (a - b).abs() < 0.000_001)
        );
        assert!(orbit_point([10., 30., 40.], 60., 0)[0] < 9.);
    }
}
