//! EntityCachalotEcho and ItemEcholocator, Alex's Mobs 1.22.9.
use super::{cachalot_whale as whale, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{UseItem, UseResult},
    items::{self, Item},
    mobs,
    native_entity::{Event, Phase},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const ITEM: &str = "alexsmobs:echolocator";
const CLICK: &str = "alexsmobs:cachalot_whale_click";

#[derive(Serialize, Deserialize)]
struct Echo {
    cachalot_echo_owner: [u8; 16],
    target: Option<i32>,
    returning: bool,
    age: u8,
    motion: [f64; 3],
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn spawn(world: World<'_>, at: [f64; 3], echo: &Echo) -> bool {
    serde_json::to_vec(echo).is_ok_and(|data| super::gust::spawn_actor(world, at, 2., &data))
}

pub(super) fn whale_echo(
    world: World<'_>,
    owner: Entity<'_>,
    target: i32,
    from: [f64; 3],
    at: [f64; 3],
) {
    if let Some(uuid) = mobs::require().ok().and_then(|m| m.uuid(owner)) {
        spawn(
            world,
            from,
            &Echo {
                cachalot_echo_owner: uuid,
                target: Some(target),
                returning: false,
                age: 0,
                motion: whale::direction(from, at),
            },
        );
    }
}

fn tick(world: World<'_>, actor: Entity<'_>, echo: &mut Echo) -> bool {
    echo.age = echo.age.saturating_add(1);
    let Some(v) = actor.view() else { return false };
    let at = v.position;
    if echo.age > 100 {
        return false;
    }
    let next = add(at, echo.motion);
    if let Some(target) = echo.target {
        let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
            return false;
        };
        let Some(owner) = m.by_uuid(world, &echo.cachalot_echo_owner) else {
            return false;
        };
        let Some(mouth) = es.with_entity(world, owner, whale::mouth).flatten() else {
            return false;
        };
        if echo.returning && whale::distance(at, mouth) < 9. {
            es.with_entity(world, owner, |e| whale::receive_echo(e, target));
            return false;
        }
        if !whale::water(world, whale::pos(at)) {
            return false;
        }
        let Some((block, _)) = world.raycast(at, next, Some(actor.id())) else {
            return false;
        };
        let cutoff = block.map_or(1., |p| {
            let base = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
            world
                .collision_shape(p)
                .into_iter()
                .flatten()
                .filter_map(|b| {
                    super::gust::entry(at, echo.motion, add(base, b.min), add(base, b.max))
                })
                .min_by(f64::total_cmp)
                .unwrap_or(1.)
        });
        let min = std::array::from_fn(|i| at[i].min(next[i]) - 2.);
        let max = std::array::from_fn(|i| at[i].max(next[i]) + 2.);
        let hit = es
            .entities_matching(world, min, max, actor.id(), 0)
            .into_iter()
            .filter_map(|id| {
                es.with_entity(world, id, |e| {
                    if (!echo.returning && id == owner)
                        || (echo.returning && m.kind(e) != Some(whale::KIND))
                        || e.flags() & entities::ENTITY_ALIVE == 0
                        || m.game_mode(e) == Some(3)
                        || e.is_attackable() != Some(true)
                    {
                        return None;
                    }
                    let b = e.body()?;
                    let t = super::gust::entry(
                        at,
                        echo.motion,
                        b.min.map(|v| v - 0.3),
                        b.max.map(|v| v + 0.3),
                    )?;
                    (t <= cutoff).then_some(t)
                })
                .flatten()
            })
            .min_by(f64::total_cmp);
        if let Some(t) = hit {
            if echo.returning {
                es.with_entity(world, owner, |e| whale::receive_echo(e, target));
                return false;
            }
            let impact = add(at, echo.motion.map(|v| v * t));
            echo.returning = true;
            echo.age = 0;
            echo.motion = whale::direction(impact, mouth);
            actor.set_position(impact);
            return true;
        }
        if block.is_some() {
            return false;
        }
    }
    // shortcut: the host does not expose the original animated echo sprite.
    if let Ok(fx) = effects::require() {
        fx.particles(world, "minecraft:sonic_boom", at, [0.; 3], 0., 1);
    }
    actor.set_position(next);
    echo.motion = echo.motion.map(|v| v * f64::from(0.99_f32));
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: echo.motion,
        ..Default::default()
    });
    true
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Ok(mut echo) = serde_json::from_slice::<Echo>(data) else {
        return false;
    };
    if tick(event.world, event.actor.entity, &mut echo) {
        if let Ok(data) = serde_json::to_vec(&echo) {
            event.actor.set_data(&data);
        }
    } else {
        event.actor.entity.discard();
    }
    false
}

#[derive(Default, Serialize, Deserialize)]
struct CaveCache {
    position: Option<[i32; 3]>,
    valid: bool,
}

fn cave_air(world: World<'_>, p: Pos) -> bool {
    let mut states = [0];
    world.read(&[p], &mut states)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(states[0]))
            .is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
        && world.sky_light(p) == Some(0)
        && world.raw_brightness(p, 15).is_some_and(|light| light < 4)
}

fn find_cave(world: World<'_>, p: Pos) -> Option<Pos> {
    (0..256).find_map(|_| {
        let check = Pos {
            x: p.x + random(128) as i32 - 64,
            y: p.y + random(128) as i32 / 2 - 64,
            z: p.z + random(128) as i32 - 64,
        };
        cave_air(world, check).then_some(check)
    })
}

fn invalidate_cave_cache(player: Pos, target: Pos, cave_air: bool) -> bool {
    let squared = [player.x, player.y, player.z]
        .into_iter()
        .zip([target.x, target.y, target.z])
        .map(|(a, b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum::<f64>();
    cave_air || squared > 1_000_000.
}

pub(super) fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    let (Some(player), Ok(m), Ok(stacks)) = (ctx.player, mobs::require(), stacks::require()) else {
        return UseResult::Fail;
    };
    let (Some(v), Some(owner), Some(body)) = (player.view(), m.uuid(player), player.body()) else {
        return UseResult::Fail;
    };
    let p = whale::pos(v.position);
    let mut cache: CaveCache = ctx
        .stack
        .data()
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();
    let target = if let Some([x, y, z]) = cache.position.filter(|_| cache.valid) {
        let pos = Pos { x, y, z };
        // The release invalidates a cached cave that is still cave air, but uses
        // that position for this shot before sampling again on the next use.
        if invalidate_cave_cache(p, pos, cave_air(ctx.world, pos)) {
            cache.valid = false;
        }
        Some(pos)
    } else {
        let pos = find_cave(ctx.world, p);
        if let Some(pos) = pos {
            cache.position = Some([pos.x, pos.y, pos.z]);
            cache.valid = true;
        }
        pos
    };
    ctx.cooldown(5);
    if let Some(target) = target {
        let Some(before) = ctx.stack.read() else {
            return UseResult::Fail;
        };
        if !serde_json::to_vec(&cache).is_ok_and(|data| ctx.stack.set_data(&data)) {
            return UseResult::Fail;
        }
        if m.game_mode(player) != Some(1) {
            let Some(after) = ctx.stack.read().and_then(|b| stacks.damage(&b, 1)) else {
                ctx.stack.write(&before);
                return UseResult::Fail;
            };
            if !ctx.stack.write(&after) {
                ctx.stack.write(&before);
                return UseResult::Fail;
            }
        }
        // shortcut: immediate-use callbacks lack hand and dominant-arm information.
        let yaw = f64::from(v.head_yaw + 90.).to_radians();
        let half = (body.max[0] - body.min[0]) * 0.5;
        let from = add(v.position, [-half * yaw.sin(), 1., half * yaw.cos()]);
        let at = [
            f64::from(target.x) + 0.5,
            f64::from(target.y) + 0.5,
            f64::from(target.z) + 0.5,
        ];
        let unit = || (random(1 << 24) as f64 + 1.) / ((1 << 24) as f64 + 1.);
        let gaussian = || (-2. * unit().ln()).sqrt() * (std::f64::consts::TAU * unit()).cos();
        let motion = whale::direction(from, at)
            .map(|v| (v + gaussian() * 0.0075 * 0.3) * f64::from(0.4_f32));
        if !spawn(
            ctx.world,
            from,
            &Echo {
                cachalot_echo_owner: owner,
                target: None,
                returning: false,
                age: 15,
                motion,
            },
        ) {
            ctx.stack.write(&before);
            return UseResult::Fail;
        }
        if let Ok(fx) = effects::require() {
            fx.play_sound(ctx.world, from, CLICK, effects::SOUND_PLAYERS, 1., 1.);
            fx.emit_game_event(
                ctx.world,
                "minecraft:item_interact_start",
                v.position,
                Some(player.id()),
            );
        }
    }
    UseResult::Success
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    for extension in [WorldExtension::RawBrightness, WorldExtension::SkyLight] {
        content::require()?.require_extension(extension)?;
    }
    stacks::require()?.require_damage()?;
    Ok(())
}

// AMItemRegistry.java:134; ItemFuel.java:10-16.
fn ambergris_defaults() -> super::MobNbt {
    use fastnbt::Value;
    super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([(
                "minecraft:cooking_fuel".into(),
                Value::Compound(super::MobNbt::from([(
                    "burn_time".into(),
                    Value::Int(12800),
                )])),
            )])),
        ),
    ])
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let items = items::require().map_err(missing)?;
    // Tooth is already registered by pack6_ingredients.
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: "alexsmobs:ambergris",
            display_name: "Ambergris",
            carrier: "minecraft:paper",
            model: "minecraft:item/clay_ball",
        },
        &fastnbt::to_bytes(&ambergris_defaults())
            .map_err(|_| RegistrationError::InvalidDefinition)?,
    )?;
    items.add_item(
        reg,
        &Item {
            id: ITEM,
            display_name: "Echolocator",
            carrier: "minecraft:paper",
            model: "minecraft:item/compass",
        },
    )?;
    items.item_durability(reg, ITEM, 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locator_cache_uses_block_distance_and_release_invalidation() {
        let player = Pos { x: 0, y: 0, z: 0 };
        assert!(!invalidate_cave_cache(
            player,
            Pos {
                x: 600,
                y: 0,
                z: 800
            },
            false
        ));
        assert!(invalidate_cave_cache(
            player,
            Pos {
                x: 600,
                y: 1,
                z: 800
            },
            false
        ));
        assert!(invalidate_cave_cache(player, player, true));
    }
    #[test]
    fn ambergris_is_release_fuel_without_a_container_remainder() {
        use fastnbt::Value;
        let data = ambergris_defaults();
        let Value::Compound(components) = &data["components"] else {
            panic!("components")
        };
        let Value::Compound(fuel) = &components["minecraft:cooking_fuel"] else {
            panic!("fuel")
        };
        assert_eq!(fuel["burn_time"], Value::Int(12800));
        assert_eq!(components.len(), 1);
    }
    #[test]
    fn actor_payload_distinguishes_player_and_whale_echoes() {
        let mut echo = Echo {
            cachalot_echo_owner: [1; 16],
            target: Some(9),
            returning: true,
            age: 0,
            motion: [1., 0., 0.],
        };
        let data = serde_json::to_vec(&echo).unwrap();
        assert_eq!(
            serde_json::from_slice::<Echo>(&data).unwrap().target,
            Some(9)
        );
        echo.target = None;
        echo.age = 15;
        let data = serde_json::to_vec(&echo).unwrap();
        let restored = serde_json::from_slice::<Echo>(&data).unwrap();
        assert_eq!(restored.target, None);
        assert_eq!(restored.age, 15);
    }
}
