//! Ordinary released Ortholance held use. No special enchantment or custom
//! modifier approximation. Existing player waves share the scale-one actor.

use std::{collections::HashMap, num::NonZeroU32};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityChange, EntityView, SET_MOTION, SOUND_NEUTRAL},
    content::World,
    effects,
    entities::{self, ENTITY_ALIVE, ENTITY_NON_LIVING, EntitiesExtension, Entity},
    interaction::{self, ItemUse, ItemUseControl, ItemUseStagePhase, TimedUsePose},
    mob_ai::{self, MobAiExtension},
    mobs::{self, MobsExtension},
    player_transactions::{self, SlotEdit},
    projectile_world,
    stacks::{self, StacksExtension},
};

use super::{CHARGED_SPELL, ID, ORTHOLANCE, Wave, uuid_words};

const USE_TICKS: NonZeroU32 = NonZeroU32::new(72_000).unwrap();
const WAVE_SOUND: &str = "alexscaves:ortholance_wave";
const MAX_DAMAGE: i32 = crate::release_tool_properties::ORTHOLANCE as i32;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require_timed_use_animation()?;
    interaction::require()?.require_extension(interaction::InteractionExtension::ItemUseControl)?;
    let api = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::GlobalLookup,
        EntitiesExtension::PlayerFlight,
        EntitiesExtension::RidingQueries,
    ] {
        api.require_extension(extension)?;
    }
    mobs::require()?.require_extension(MobsExtension::PetsSeats)?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectiles)?;
    mob_ai::require()?.require_extension(MobAiExtension::DirectionalSensing)?;
    player_transactions::require()?.require_item_use()?;
    projectile_world::require_named()?;
    effects::require()?.require_entity_sound()?;
    stacks::require()?.require_extension(StacksExtension::Component)?;
    stacks::require()?.require_damage()
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // As for other held tools, the actual long server use is the phased
    // controller; this bounded client duration is only its ordinary bow pose.
    interaction::require_timed_use_animation()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, ORTHOLANCE, 1_200, TimedUsePose::Bow)
}

fn component(saved: &[u8], id: &str) -> Option<Value> {
    let data = stacks::require().ok()?.component(saved, id)?;
    fastnbt::from_bytes::<HashMap<String, Value>>(&data)
        .ok()?
        .remove("value")
}

fn ordinary_tool(saved: &[u8]) -> Option<i32> {
    let api = stacks::require().ok()?;
    if let Some(raw) = api.component(saved, "minecraft:enchantments") {
        let mut root: HashMap<String, Value> = fastnbt::from_bytes(&raw).ok()?;
        if !matches!(root.remove("value"), Some(Value::Compound(levels)) if levels.is_empty()) {
            return None;
        }
    }
    let expected = Value::List(vec![
        crate::cave_gear::melee_modifier(ORTHOLANCE, "attack_damage", 5.),
        crate::cave_gear::melee_modifier(ORTHOLANCE, "attack_speed", -2.4),
    ]);
    if component(saved, "minecraft:attribute_modifiers")? != expected
        || component(saved, "minecraft:max_damage")? != Value::Int(MAX_DAMAGE)
    {
        return None;
    }
    match component(saved, "minecraft:damage")? {
        Value::Int(damage) if (0..MAX_DAMAGE).contains(&damage) => Some(damage),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Launch {
    position: [f64; 3],
    yaw: f32,
    lifespan: u8,
}

#[derive(Debug, PartialEq)]
struct Plan {
    motion: [f64; 3],
    sweep: Option<([f64; 3], [f64; 3])>,
    fan: Vec<Launch>,
}

fn plan(view: EntityView, elapsed: u32) -> Option<Plan> {
    let charge = elapsed.min(60);
    if charge == 0
        || !view
            .position
            .iter()
            .chain(&view.motion)
            .all(|v| v.is_finite())
        || !view.yaw.is_finite()
        || !view.pitch.is_finite()
    {
        return None;
    }
    let yaw = f64::from(view.yaw).to_radians();
    let pitch = f64::from(view.pitch).to_radians();
    let look = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let len = look[0].hypot(look[1]).hypot(look[2]);
    let f = 0.1_f32 * charge as f32;
    let speed = [f64::from(f), f64::from(f * 0.15_f32), f64::from(f)];
    let delta: [f64; 3] = std::array::from_fn(|i| view.motion[i] + look[i] / len * speed[i]);
    let [x, y, z] = view.position;
    let motion = [
        delta[0],
        delta[1]
            + if view.on_ground {
                f64::from(0.2_f32)
            } else {
                0.
            },
        delta[2],
    ];
    if !motion.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut fan = Vec::new();
    let mut sweep = None;
    if charge >= 10 {
        let max_waves = charge / 5;
        let heading = -(delta[0].atan2(delta[2]).to_degrees() as f32);
        for wave in 0..max_waves {
            let fraction = wave as f32 / max_waves as f32;
            let lifespan = 3 + ((1_f32 - fraction) * 3_f32) as u8;
            let along = f64::from(fraction) * 2.;
            let position = [x + delta[0] * along, y, z + delta[2] * along];
            if !position.iter().all(|v| v.is_finite()) {
                return None;
            }
            for yaw in [
                heading + 60. - 15. * wave as f32,
                heading - 60. + 15. * wave as f32,
            ] {
                fan.push(Launch {
                    position,
                    yaw,
                    lifespan,
                });
            }
        }
        let endpoint: [f64; 3] =
            std::array::from_fn(|i| view.position[i] + delta[i] * f64::from(max_waves));
        let min = std::array::from_fn(|i| view.position[i].min(endpoint[i]) - 1.);
        let max = std::array::from_fn(|i| view.position[i].max(endpoint[i]) + 1.);
        if !min.iter().chain(&max).all(|v| v.is_finite()) {
            return None;
        }
        sweep = Some((min, max));
    }
    Some(Plan { motion, sweep, fan })
}

fn publish_fan(
    world: World<'_>,
    player: Entity<'_>,
    before: &[u8],
    after: Option<&[u8]>,
    slot: u32,
    fan: &[Launch],
) -> Option<()> {
    let mobs = mobs::require().ok()?;
    let owner = mobs.uuid(player)?;
    let actors = projectile_world::require_named().ok()?;
    let api = entities::require().ok()?;
    let payment = player_transactions::require().ok()?;

    // Like the paid Dreadbow fan, all named actors are placed synchronously
    // before the staged hand CAS. They cannot advance during this invocation.
    // A failed placement or stale hand discards just the freshly accepted
    // UUIDs. This is live all-or-nothing, not a crash-atomic multi-actor journal.
    let shots = fan
        .iter()
        .map(|launch| {
            let mut uuid = rand::random::<[u8; 16]>();
            uuid[6] = (uuid[6] & 0x0f) | 0x40;
            uuid[8] = (uuid[8] & 0x3f) | 0x80;
            let data = fastnbt::to_bytes(&Wave {
                spell: CHARGED_SPELL.into(),
                owner: uuid_words(owner),
                yaw: launch.yaw,
                lifespan: launch.lifespan,
                active: 0,
                slamming: false,
                slam: 0,
            })
            .ok()?;
            Some((uuid, launch.position, data))
        })
        .collect::<Option<Vec<_>>>()?;
    let accepted: Vec<_> = shots
        .iter()
        .map_while(|(uuid, at, data)| actors.spawn(world, ID, *uuid, *at, data).then_some(*uuid))
        .collect();
    let committed = accepted.len() == shots.len()
        && after.is_none_or(|replacement| {
            payment.compare_item_use(
                world,
                player,
                &[SlotEdit {
                    slot,
                    expected: before,
                    replacement,
                }],
            )
        });
    if !committed {
        for uuid in accepted {
            api.with_entity_uuid(world, uuid, |_, actor| actor.discard());
        }
        return None;
    }
    Some(())
}

fn sweep(world: World<'_>, player: Entity<'_>, bounds: ([f64; 3], [f64; 3])) {
    let (Ok(api), Ok(mobs), Ok(sense)) = (entities::require(), mobs::require(), mob_ai::require())
    else {
        return;
    };
    for id in api.entities_matching(world, bounds.0, bounds.1, player.id(), ENTITY_NON_LIVING) {
        api.with_entity(world, id, |target| {
            if target.flags() & ENTITY_ALIVE != 0
                && !mobs.allied(player, target)
                && sense.eye_visibility(player, target)
            {
                // The ordinary released main-hand modifier is five damage;
                // this is the actual wielder's mobAttack source, not another
                // accepted hand swing, and dismount follows even a refused hit.
                mobs.hurt_from(target, player, player, "minecraft:mob_attack", 5.);
                target.stop_riding();
            }
        });
    }
}

fn release(
    ctx: &mut ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    before: &[u8],
    damage: i32,
    elapsed: u32,
) -> Option<()> {
    let plan = plan(player.view()?, elapsed)?;
    if let Some(bounds) = plan.sweep {
        let audio = effects::require().ok()?;
        let after = if ctx.creative {
            None
        } else {
            let after = stacks::require().ok()?.damage(before, 1)?;
            // No ordinary accepted start can break the tool, and the selected
            // unenchanted release must actually pay one wear.
            if ordinary_tool(&after) != Some(damage + 1) {
                return None;
            }
            Some(after)
        };
        let slot = if ctx.main_hand {
            player.player_selected_slot()?
        } else {
            40
        };
        publish_fan(ctx.world, player, before, after.as_deref(), slot, &plan.fan)?;
        audio.play_entity_sound(ctx.world, player.id(), WAVE_SOUND, SOUND_NEUTRAL, 4., 1.);
        sweep(ctx.world, player, bounds);
    }
    player.change(&EntityChange {
        mask: SET_MOTION,
        motion: plan.motion,
        ..Default::default()
    });
    Some(())
}

pub(crate) fn use_charge(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    let (Some(player), Some(before)) = (ctx.player, ctx.stack.read()) else {
        return ItemUseControl::Stop;
    };
    if player.flags() & ENTITY_ALIVE == 0 || ctx.stack.count() != 1 || player.vehicle().is_some() {
        return ItemUseControl::Handled;
    }
    let Some(damage) = ordinary_tool(&before) else {
        return ItemUseControl::Handled;
    };
    if damage >= MAX_DAMAGE - 1 {
        return ItemUseControl::Handled;
    }
    match ctx.phase {
        ItemUseStagePhase::Start => ItemUseControl::Start(USE_TICKS),
        ItemUseStagePhase::Release => {
            release(ctx, player, &before, damage, elapsed);
            ItemUseControl::Handled
        }
        _ => ItemUseControl::Handled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facing(motion: [f64; 3], ground: bool) -> EntityView {
        EntityView {
            on_ground: ground,
            position: [10., 20., 30.],
            motion,
            yaw: -90.,
            ..Default::default()
        }
    }

    #[test]
    fn ordinary_charge_zero_short_and_clamp() {
        assert!(plan(facing([0.; 3], true), 0).is_none());
        let short = plan(facing([0.; 3], true), 4).unwrap();
        assert!(short.sweep.is_none() && short.fan.is_empty());
        assert!(plan(facing([0.; 3], true), 9).unwrap().fan.is_empty());
        assert_eq!(plan(facing([0.; 3], true), 10).unwrap().fan.len(), 4);
        assert!((short.motion[0] - f64::from(0.4_f32)).abs() < 1e-10);
        assert_eq!(short.motion[1], f64::from(0.2_f32));
        let airborne = plan(facing([0.2, -0.3, 0.], false), 4).unwrap();
        assert!((airborne.motion[0] - 0.2 - f64::from(0.4_f32)).abs() < 1e-10);
        assert_eq!(airborne.motion[1], -0.3);
        assert_eq!(
            plan(facing([0.; 3], true), 60),
            plan(facing([0.; 3], true), 600)
        );
        assert_eq!(plan(facing([0.; 3], true), 60).unwrap().fan.len(), 24);
    }

    #[test]
    fn ordinary_paid_fan_uses_pre_jump_velocity_heading_and_life() {
        let p = plan(facing([0.; 3], true), 12).unwrap();
        assert_eq!(p.fan.len(), 4);
        assert_eq!(
            p.fan.iter().map(|w| w.lifespan).collect::<Vec<_>>(),
            vec![6, 6, 4, 4]
        );
        assert_eq!(
            p.fan.iter().map(|w| w.yaw).collect::<Vec<_>>(),
            vec![-30., -150., -45., -135.]
        );
        assert_eq!(p.fan[0].position, [10., 20., 30.]);
        assert!((p.fan[2].position[0] - 10. - f64::from(0.1_f32 * 12_f32)).abs() < 1e-10);
        assert_eq!(p.fan[2].position[1], 20.);
        let (min, max) = p.sweep.unwrap();
        assert!((max[0] - 11. - 2. * f64::from(0.1_f32 * 12_f32)).abs() < 1e-10);
        assert_eq!(min[1], 19.);
        assert_eq!(max[1], 21.);
    }
}
