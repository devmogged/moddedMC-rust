//! Vine lasso projectile and persistent tether (Alex's Mobs 1.22.9).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, ItemUse, ItemUseResult, ItemUseStagePhase, UseMob, UseResult},
    items::{self, Item},
    mob_ai, mobs,
    native_entity::{Event, Phase},
    player_transactions, stacks,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

pub(super) const ITEM: &str = "alexsmobs:vine_lasso";
const MARKER: &str = "alexsmobs:vine_lasso";
// A click and a projectile tick may both edit a target's marker.
static BINDINGS: Mutex<()> = Mutex::new(());

pub(super) fn factory_payload() -> Option<Vec<u8>> {
    serde_json::to_vec(&Lasso::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Lasso {
    lasso_owner: [u8; 16],
    motion: [f64; 3],
    left_owner: bool,
    target: Option<[u8; 16]>,
    #[serde(default)]
    target_is_player: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Marker {
    actor: [i32; 16],
}

fn marker(uuid: [u8; 16]) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Marker {
        actor: uuid.map(i32::from),
    })
    .ok()
}

fn matches_marker(entity: Entity<'_>, uuid: [u8; 16]) -> bool {
    entity
        .data(MARKER)
        .and_then(|data| fastnbt::from_bytes::<Marker>(&data).ok())
        == Some(Marker {
            actor: uuid.map(i32::from),
        })
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(entities::EntitiesExtension::Data)?;
    effects::require()?.require_projectile_owner()?;
    player_transactions::require_atomic_give()?;
    mobs::require_lookup()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let defaults = fastnbt::to_bytes(&super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:paper".into()),
        ),
        (
            "components".into(),
            fastnbt::Value::Compound(super::MobNbt::from([(
                "minecraft:max_stack_size".into(),
                fastnbt::Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    // shortcut: original hand/inventory meshes and textures await licensed assets
    // and context-sensitive item rendering; use the stock lead model for now.
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: ITEM,
            display_name: "Vine Lasso",
            carrier: "minecraft:paper",
            model: "minecraft:item/lead",
        },
        &defaults,
    )?;
    for (id, name) in [
        ("alexsmobs:vine_lasso_inventory", "Vine Lasso Inventory"),
        ("alexsmobs:vine_lasso_hand", "Vine Lasso Hand"),
    ] {
        items::require().map_err(missing)?.add_item(
            reg,
            &Item {
                id,
                display_name: name,
                carrier: "minecraft:paper",
                model: "minecraft:item/lead",
            },
        )?;
    }
    interaction::require()
        .map_err(missing)?
        .item_use_animation(reg, ITEM, u16::MAX)
}

fn power(ticks: u64) -> f64 {
    let f = ticks.min(20) as f32 / 20.;
    f64::from((f * f + f * 2.) / 3.)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn drag(mut motion: [f64; 3]) -> [f64; 3] {
    motion = motion.map(|v| v * f64::from(0.99_f32));
    motion[1] -= f64::from(0.02_f32);
    motion
}

fn pull(from: [f64; 3], to: [f64; 3], player: bool) -> [f64; 3] {
    let d = distance(from, to);
    if d <= 10. {
        return [0.; 3];
    }
    let mut delta = std::array::from_fn(|i| {
        let n = (to[i] - from[i]) / d;
        (n * n * 0.4).copysign(n)
    });
    if player {
        delta[1] = 0.;
    }
    delta
}

fn swing_tick(elapsed: u16) -> bool {
    // Java counts down from 72000; the remaining count must be divisible by seven.
    (72000_u32 - u32::from(elapsed)).is_multiple_of(7)
}

pub(super) fn item_use(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u16) -> ItemUseResult {
    if ctx.phase == ItemUseStagePhase::Start {
        return ItemUseResult::Start(u16::MAX);
    }
    if ctx.phase == ItemUseStagePhase::Tick {
        if swing_tick(elapsed)
            && let (Some(player), Ok(fx)) = (ctx.player, effects::require())
            && let Some(view) = player.view()
        {
            fx.emit_game_event(
                ctx.world,
                "minecraft:item_interact_start",
                view.position,
                Some(player.id()),
            );
            fx.play_sound(
                ctx.world,
                view.position,
                "alexsmobs:vine_lasso",
                effects::SOUND_PLAYERS,
                1.,
                1. + (super::random(10000) as f32 - super::random(10000) as f32) * 0.00002,
            );
        }
        return ItemUseResult::Handled;
    }
    if ctx.phase != ItemUseStagePhase::Release {
        return ItemUseResult::Handled;
    }
    let (Some(player), Ok(m)) = (ctx.player, mobs::require()) else {
        return ItemUseResult::Handled;
    };
    let (Some(owner), Some(view), Some(eye)) = (m.uuid(player), player.view(), player.eye_height())
    else {
        return ItemUseResult::Handled;
    };
    let speed = power(u64::from(elapsed));
    let (yaw, pitch) = (
        f64::from(view.yaw).to_radians(),
        f64::from(view.pitch).to_radians(),
    );
    let unit = || (super::random(1 << 24) as f64 + 1.) / ((1 << 24) as f64 + 1.);
    let motion = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
    .map(|v| {
        (v + (-2. * unit().ln()).sqrt()
            * (std::f64::consts::TAU * unit()).cos()
            * f64::from(0.0075_f32))
            * speed
    });
    let mut at = view.position;
    at[1] += eye + f64::from(0.15_f32);
    let shot = Lasso {
        lasso_owner: owner,
        motion,
        left_owner: false,
        target: None,
        target_is_player: false,
    };
    if ctx.stack.count() > 0
        && serde_json::to_vec(&shot).is_ok_and(|data| {
            super::gust::spawn_projectile(ctx.world, "alexsmobs:vine_lasso", at, &data)
        })
    {
        ctx.stack.shrink(1);
    }
    ItemUseResult::Handled
}

fn stack() -> Option<Vec<u8>> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(ITEM.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]))
    .ok()
}

fn drop_lasso(world: World<'_>, at: [f64; 3]) -> bool {
    stacks::require()
        .ok()
        .zip(stack())
        .is_some_and(|(s, stack)| s.spawn(world, at, [0., 0.04, 0.], &stack).is_some())
}

fn recover(world: World<'_>, at: [f64; 3], owner: Option<i32>) -> bool {
    if let (Some(owner), Ok(es), Ok(give), Some(stack)) = (
        owner,
        entities::require(),
        player_transactions::require_atomic_give(),
        stack(),
    ) && es
        .with_entity(world, owner, |e| give.give(world, e, &stack))
        .unwrap_or(false)
    {
        return true;
    }
    drop_lasso(world, at)
}

fn release_target(world: World<'_>, target: Entity<'_>, expected: [u8; 16]) -> bool {
    let _guard = BINDINGS.lock().unwrap_or_else(|e| e.into_inner());
    if !matches_marker(target, expected) {
        return false;
    }
    let (Some(saved), Some(view)) = (target.data(MARKER), target.view()) else {
        return false;
    };
    if !target.set_data(MARKER, &[]) {
        return false;
    }
    if drop_lasso(world, view.position) {
        true
    } else {
        target.set_data(MARKER, &saved);
        false
    }
}

pub(super) fn interact(click: &UseMob<'_>) -> UseResult {
    let released = !click.sneaking
        && click.mob.is_some_and(|target| {
            let Some(marker) = target
                .data(MARKER)
                .and_then(|data| fastnbt::from_bytes::<Marker>(&data).ok())
            else {
                return false;
            };
            let uuid = marker.actor.map(|value| value as u8);
            let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
                return false;
            };
            let Some(id) = m.by_uuid(click.world, &uuid) else {
                return false;
            };
            es.with_entity(click.world, id, |proxy| {
                if release_target(click.world, target, uuid) {
                    proxy.discard();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false)
        });
    if released {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

fn occupied(world: World<'_>, min: [f64; 3], max: [f64; 3]) -> bool {
    let min = min.map(|v| (v + 0.001).floor() as i32);
    let max = max.map(|v| (v - 0.001).floor() as i32);
    let Ok(content) = content::require() else {
        return false;
    };
    (min[0]..=max[0]).all(|x| {
        (min[1]..=max[1]).all(|y| {
            (min[2]..=max[2]).all(|z| {
                let p = Pos { x, y, z };
                let mut state = [0];
                world.read(&[p], &mut state)
                    && content.describe_state(state[0]).is_some_and(|id| {
                        !matches!(
                            id.split('[').next(),
                            Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
                        )
                    })
                    && !world.fluid_id(p).is_some_and(|id| {
                        matches!(
                            id.as_str(),
                            "minecraft:water"
                                | "minecraft:flowing_water"
                                | "minecraft:lava"
                                | "minecraft:flowing_lava"
                        )
                    })
            })
        })
    })
}

fn flight(event: &Event<'_>, shot: &mut Lasso) {
    let (world, actor) = (event.world, event.actor.entity);
    let (Some(view), Some(body), Ok(es), Ok(m), Ok(fx)) = (
        actor.view(),
        actor.body(),
        entities::require(),
        mobs::require(),
        effects::require(),
    ) else {
        return;
    };
    let at = view.position;
    let owner = m.by_uuid(world, &shot.lasso_owner);
    let next = std::array::from_fn(|i| at[i] + shot.motion[i]);
    let min = std::array::from_fn(|i| body.min[i] + shot.motion[i].min(0.) - 1.);
    let max = std::array::from_fn(|i| body.max[i] + shot.motion[i].max(0.) + 1.);
    if !shot.left_owner {
        shot.left_owner = owner.is_none_or(|id| fx.projectile_left_owner(world, id, min, max));
    }
    // Trace the actual movement segment and clip entity hits at the first block.
    let Some((block, _)) = world.raycast(at, next, Some(actor.id())) else {
        return;
    };
    let cutoff = block.map_or(1., |p| {
        let base = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
        world
            .collision_shape(p)
            .into_iter()
            .flatten()
            .filter_map(|b| {
                super::gust::entry(
                    at,
                    shot.motion,
                    std::array::from_fn(|i| base[i] + b.min[i]),
                    std::array::from_fn(|i| base[i] + b.max[i]),
                )
            })
            .min_by(f64::total_cmp)
            .unwrap_or(1.)
    });
    let hit = es
        .entities_matching(
            world,
            min,
            max,
            actor.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                if !fx.projectile_can_hit(world, owner.unwrap_or(-1), id, shot.left_owner) {
                    return None;
                }
                let b = e.body()?;
                let t = super::gust::entry(
                    at,
                    shot.motion,
                    b.min.map(|v| v - 0.3),
                    b.max.map(|v| v + 0.3),
                )?;
                (t <= cutoff).then_some((id, t))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = hit {
        if owner.is_some_and(|owner| owner != id)
            && es
                .with_entity(world, id, |target| {
                    let _guard = BINDINGS.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(view) = target.view() else {
                        return false;
                    };
                    if view.kind & entities::ENTITY_LIVING == 0
                        || target.flags() & entities::ENTITY_ALIVE == 0
                        || target.data(MARKER).is_some()
                    {
                        return false;
                    }
                    let (Some(uuid), Some(mark)) = (m.uuid(target), marker(event.actor.uuid))
                    else {
                        return false;
                    };
                    if !target.set_data(MARKER, &mark) {
                        return false;
                    }
                    shot.target = Some(uuid);
                    shot.target_is_player = view.kind & entities::ENTITY_PLAYER != 0;
                    if serde_json::to_vec(shot).is_ok_and(|data| event.actor.set_data(&data)) {
                        actor.set_position(view.position);
                        actor.change(&EntityChange {
                            mask: entities::SET_MOTION,
                            motion: [0.; 3],
                            ..Default::default()
                        });
                        true
                    } else {
                        shot.target = None;
                        target.set_data(MARKER, &[]);
                        false
                    }
                })
                .unwrap_or(false)
        {
            return;
        }
    } else if block.is_some() && recover(world, at, owner) {
        actor.discard();
        return;
    }
    let too_far = owner
        .and_then(|id| es.with_entity(world, id, |e| e.view()).flatten())
        .is_some_and(|v| distance(at, v.position) > 15.);
    if (too_far || occupied(world, body.min, body.max)) && recover(world, at, owner) {
        actor.discard();
        return;
    }
    actor.set_position(next);
    shot.motion = drag(shot.motion);
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: shot.motion,
        ..Default::default()
    });
    if let Ok(data) = serde_json::to_vec(shot) {
        event.actor.set_data(&data);
    }
}

fn tether(event: &Event<'_>, shot: &Lasso, target_uuid: [u8; 16]) -> bool {
    let (world, actor) = (event.world, event.actor.entity);
    let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
        return false;
    };
    let Some(target) = m.by_uuid(world, &target_uuid) else {
        // Preserve unloaded targets and offline players. A confirmed missing
        // mob was removed before the tether could observe its death.
        if !shot.target_is_player
            && event.phase == Phase::Tick
            && moddedmc_api::tick_count().is_multiple_of(20)
            && mobs::require_lookup()
                .is_ok_and(|lookup| lookup.lookup(world, target_uuid) == mobs::MobIdentity::Absent)
            && actor.view().is_some_and(|v| drop_lasso(world, v.position))
        {
            actor.discard();
        }
        return false;
    };
    let owner = m
        .by_uuid(world, &shot.lasso_owner)
        .and_then(|id| es.with_entity(world, id, |e| e.view()).flatten());
    es.with_entity(world, target, |target| {
        if !matches_marker(target, event.actor.uuid) {
            actor.discard();
            return false;
        }
        if event.phase == Phase::Used {
            if event
                .player
                .as_ref()
                .and_then(|p| {
                    p.with_entity_context(|_, e| e.flags() & entities::ENTITY_SNEAKING == 0)
                })
                .unwrap_or(false)
                && release_target(world, target, event.actor.uuid)
            {
                actor.discard();
                return true;
            }
            return false;
        }
        let Some(v) = target.view() else { return false };
        actor.set_position(v.position);
        if target.flags() & entities::ENTITY_ALIVE == 0 {
            if release_target(world, target, event.actor.uuid) {
                actor.discard();
            }
            return false;
        }
        if let Some(owner) = owner {
            let player = v.kind & entities::ENTITY_PLAYER != 0;
            if !player && let Ok(ai) = mob_ai::require() {
                if distance(v.position, owner.position) > 3. {
                    ai.walk_to(target, owner.position, 1.);
                } else {
                    ai.stop(target);
                }
            }
            let force = pull(v.position, owner.position, player);
            if force != [0.; 3] {
                target.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: std::array::from_fn(|i| v.motion[i] + force[i]),
                    ..Default::default()
                });
            }
        }
        false
    })
    .unwrap_or(false)
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    let Ok(mut shot) = serde_json::from_slice::<Lasso>(data) else {
        return false;
    };
    match event.phase {
        Phase::Tick | Phase::Used if shot.target.is_some() => {
            tether(&event, &shot, shot.target.unwrap())
        }
        Phase::Tick => {
            flight(&event, &mut shot);
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swing_sound_follows_release_remaining_tick_cadence() {
        assert!(!swing_tick(4));
        assert!(swing_tick(5));
        assert!(swing_tick(12));
        assert!(!swing_tick(13));
    }

    #[test]
    fn charge_and_flight_match_release() {
        assert_eq!(power(0), 0.);
        assert!((power(10) - 5. / 12.).abs() < 1e-7);
        assert_eq!(power(20), 1.);
        assert_eq!(power(100), 1.);
        let motion = drag([1., 0., -1.]);
        assert!((motion[0] - 0.99).abs() < 1e-7);
        assert!((motion[1] + 0.02).abs() < 1e-7);
        assert!((motion[2] + 0.99).abs() < 1e-7);
    }
    #[test]
    fn tether_force_has_source_threshold_and_player_vertical_exception() {
        assert_eq!(pull([0.; 3], [10., 0., 0.], false), [0.; 3]);
        let force = pull([0.; 3], [-12., 16., 0.], false);
        assert!((force[0] + 0.144).abs() < 1e-12);
        assert!((force[1] - 0.256).abs() < 1e-12);
        assert_eq!(pull([0.; 3], [-12., 16., 0.], true)[1], 0.);
    }
    #[test]
    fn tether_marker_and_recipe_preserve_identity() {
        let uuid = [255; 16];
        assert_eq!(
            fastnbt::from_bytes::<Marker>(&marker(uuid).unwrap())
                .unwrap()
                .actor,
            [255; 16]
        );
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/vine_lasso.json"
        ))
        .unwrap();
        assert_eq!(recipe["result"]["id"], ITEM);
        assert_eq!(recipe["key"]["S"]["item"], "alexsmobs:shed_snake_skin");
    }
}
