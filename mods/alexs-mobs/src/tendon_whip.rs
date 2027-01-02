//! Tendon whip and its transient chain actor from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry, abi,
    content::World,
    entities::{self, Entity},
    items::{self, Item},
    mobs,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

const WHIP: &str = "alexsmobs:tendon_whip";
const SEEN: &str = "alexsmobs:tendon_whip_seen";
const ACTIVE: &str = "alexsmobs:tendon_whip_active";
const MAX_TARGETS: usize = 5;
const EXTEND: u8 = 3;

fn text(s: &str) -> Value {
    Value::String(s.into())
}
fn map(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
fn modifier(attribute: &str, id: &str, amount: f64) -> Value {
    map([
        ("type", text(attribute)),
        ("id", text(id)),
        ("amount", Value::Double(amount)),
        ("operation", text("add_value")),
        ("slot", text("mainhand")),
    ])
}
fn components() -> Value {
    map([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(450)),
        ("minecraft:damage", Value::Int(0)),
        ("minecraft:enchantable", map([("value", Value::Int(14))])),
        (
            "minecraft:repairable",
            map([("items", text("#alexsmobs:elastic_tendon_repair"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                modifier(
                    "minecraft:attack_damage",
                    "minecraft:base_attack_damage",
                    4.,
                ),
                modifier("minecraft:attack_speed", "minecraft:base_attack_speed", -3.),
            ]),
        ),
        (
            "minecraft:weapon",
            map([("item_damage_per_attack", Value::Int(1))]),
        ),
    ])
}
pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let bytes = fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), text("minecraft:iron_sword")),
        ("components".into(), components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: WHIP,
            display_name: "Tendon Whip",
            carrier: "minecraft:iron_sword",
            model: "minecraft:item/iron_sword",
        },
        &bytes,
    )
}

pub(super) fn factory_payload() -> Option<Vec<u8>> {
    serde_json::to_vec(&Segment::default()).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Segment {
    tendon_segment_owner: [u8; 16],
    targets: Vec<[u8; 16]>,
    progress: u8,
    retract: u8,
    expires: i64,
}
// EntityTendonSegment.getDamageFor selects the held whip at impact.
fn whip_bonus(bytes: &[u8]) -> Option<f32> {
    let root = fastnbt::from_bytes::<super::MobNbt>(bytes).ok()?;
    if !matches!(root.get("id"), Some(Value::String(id)) if id == WHIP) {
        return None;
    }
    let Some(Value::Compound(components)) = root.get("components") else {
        return Some(0.);
    };
    let Some(Value::Compound(levels)) = components.get("minecraft:enchantments") else {
        return Some(0.);
    };
    // Java passes the player creator's mob type to getDamageBonus.
    Some(match levels.get("minecraft:sharpness") {
        Some(Value::Int(level @ 1..=255)) => 0.5 * (*level as f32 + 1.),
        _ => 0.,
    })
}

fn damage(index: usize, hands: impl IntoIterator<Item = Vec<u8>>) -> f32 {
    let bonus = hands
        .into_iter()
        .find_map(|stack| whip_bonus(&stack))
        .unwrap_or(0.);
    (4_f32 - index as f32).max(2.) + bonus
}
fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}
fn center(e: Entity<'_>) -> Option<[f64; 3]> {
    let b = e.body()?;
    Some([
        (b.min[0] + b.max[0]) * 0.5,
        b.min[1] + (b.max[1] - b.min[1]) * 0.4,
        (b.min[2] + b.max[2]) * 0.5,
    ])
}
fn read_time(e: Entity<'_>, key: &str) -> Option<i64> {
    e.opaque_data(key)
        .and_then(|v| <[u8; 8]>::try_from(v).ok())
        .map(i64::from_le_bytes)
}

// The host exposes last-hurt history, but no empty-air attack/swing callback.
// Consume only a fresh successful hit while the whip is selected.
pub(super) fn tick_players(world: World<'_>, es: entities::Entities, players: &[i32]) {
    let (Ok(m), Some(now)) = (mobs::require(), world.game_time()) else {
        return;
    };
    for &id in players {
        es.with_entity(world, id, |player| {
            let Some((target, hit)) = m.last_hurt_mob(player) else {
                return;
            };
            if read_time(player, SEEN).is_some_and(|seen| seen >= hit) {
                return;
            }
            if !player.set_opaque_data(SEEN, &hit.to_le_bytes()) {
                return;
            }
            if !(0..=1).contains(&now.saturating_sub(hit))
                || read_time(player, ACTIVE).is_some_and(|until| now < until)
                || player
                    .player_selected_slot()
                    .and_then(|slot| player.player_inventory_item(slot))
                    .as_deref()
                    != Some(WHIP)
            {
                return;
            }
            let (Some(owner), Some(from)) = (m.uuid(player), center(player)) else {
                return;
            };
            let Some(uuid) = es
                .with_entity(world, target, |e| {
                    (e.id() != player.id() && e.flags() & entities::ENTITY_ALIVE != 0)
                        .then(|| m.uuid(e))
                        .flatten()
                })
                .flatten()
            else {
                return;
            };
            let expires = now.saturating_add(50);
            let segment = Segment {
                tendon_segment_owner: owner,
                targets: vec![uuid],
                progress: 0,
                retract: 0,
                expires,
            };
            if let Ok(data) = serde_json::to_vec(&segment)
                && player.set_opaque_data(ACTIVE, &expires.to_le_bytes())
                && !super::gust::spawn_projectile(world, "alexsmobs:tendon_segment", from, &data)
            {
                player.set_opaque_data(ACTIVE, &[]);
            }
        });
    }
}

fn tick(world: World<'_>, actor: Entity<'_>, owner: Entity<'_>, segment: &mut Segment) -> bool {
    let (Ok(es), Ok(m), Some(view), Some(from), Some(now)) = (
        entities::require(),
        mobs::require(),
        actor.view(),
        center(owner),
        world.game_time(),
    ) else {
        return false;
    };
    if now >= segment.expires
        || read_time(owner, ACTIVE) != Some(segment.expires)
        || distance_sq(view.position, from) > 900.
        || segment.targets.is_empty()
    {
        return false;
    }
    if segment.retract > 0 {
        segment.retract -= 1;
        return segment.retract > 0;
    }
    let target = segment
        .targets
        .last()
        .and_then(|uuid| m.by_uuid(world, uuid));
    let Some(target) = target else { return false };
    let Some(to) = es.with_entity(world, target, center).flatten() else {
        return false;
    };
    actor.set_position(std::array::from_fn(|i| (view.position[i] + to[i]) * 0.5));
    if segment.progress < EXTEND {
        segment.progress += 1;
        return true;
    }
    es.with_entity(world, target, |e| {
        if e.flags() & entities::ENTITY_ALIVE != 0 {
            let hands = owner
                .player_selected_slot()
                .into_iter()
                .chain([40])
                .filter_map(|slot| owner.player_inventory_stack(slot));
            m.hurt_from(
                e,
                actor,
                owner,
                "minecraft:mob_projectile",
                damage(segment.targets.len() - 1, hands),
            );
        }
    });
    // Remember our own projectile damage so it cannot launch another chain.
    if let Some((_, hit)) = m.last_hurt_mob(owner) {
        owner.set_opaque_data(SEEN, &hit.to_le_bytes());
    }
    if segment.targets.len() < MAX_TARGETS {
        let mut nearest: Option<(f64, [u8; 16], [f64; 3])> = None;
        for id in es.entities_matching(
            world,
            to.map(|v| v - 8.),
            to.map(|v| v + 8.),
            actor.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING
                | moddedmc_api::abi::ENTITY_IS_PLAYER,
        ) {
            es.with_entity(world, id, |e| {
                if e.id() == owner.id()
                    || e.flags() & entities::ENTITY_ALIVE == 0
                    || e.view().is_none_or(|v| {
                        v.kind & abi::ENTITY_LIVING == 0 || v.kind & abi::ENTITY_PLAYER != 0
                    })
                    || m.allied(owner, e)
                    || m.allied(e, owner)
                    || e.is_attackable() != Some(true)
                {
                    return;
                }
                let (Some(uuid), Some(at)) = (m.uuid(e), center(e)) else {
                    return;
                };
                if segment.targets.contains(&uuid)
                    || !world
                        .raycast(to, at, Some(actor.id()))
                        .is_some_and(|(block, _)| block.is_none())
                {
                    return;
                }
                let d = distance_sq(to, at);
                if nearest.is_none_or(|(old, _, _)| d < old) {
                    nearest = Some((d, uuid, at));
                }
            });
        }
        if let Some((_, uuid, at)) = nearest {
            segment.targets.push(uuid);
            segment.progress = 0;
            actor.set_position(at);
            return true;
        }
    }
    // A single native actor represents the active tip; retain the chain length
    // to model the time required for the preceding segments to retract.
    segment.retract = (segment.targets.len() as u8) * (EXTEND + 1);
    true
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Ok(mut segment) = serde_json::from_slice::<Segment>(data) else {
        event.actor.entity.discard();
        return false;
    };
    let actor = event.actor.entity;
    let world = event.world;
    let alive = entities::require()
        .ok()
        .zip(mobs::require().ok())
        .is_some_and(|(es, m)| {
            m.by_uuid(world, &segment.tendon_segment_owner)
                .and_then(|id| {
                    es.with_entity(world, id, |owner| {
                        let alive = tick(world, actor, owner, &mut segment);
                        if !alive && read_time(owner, ACTIVE) == Some(segment.expires) {
                            owner.set_opaque_data(ACTIVE, &[]);
                        }
                        alive
                    })
                })
                .unwrap_or(false)
        });
    if alive {
        if let Ok(data) = serde_json::to_vec(&segment) {
            event.actor.set_data(&data);
        }
    } else {
        actor.discard();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{WHIP, damage, map, text};
    use fastnbt::Value;

    fn stack(id: &str, component: &'static str, enchantment: &'static str, level: i32) -> Vec<u8> {
        fastnbt::to_bytes(&crate::MobNbt::from([
            ("id".into(), text(id)),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                map([(component, map([(enchantment, Value::Int(level))]))]),
            ),
        ]))
        .unwrap()
    }

    fn sharp(level: i32) -> Vec<u8> {
        stack(WHIP, "minecraft:enchantments", "minecraft:sharpness", level)
    }

    #[test]
    fn tendon_sharpness_adds_to_each_decayed_base() {
        for (index, base) in [4., 3., 2., 2., 2.].into_iter().enumerate() {
            assert_eq!(damage(index, []), base);
            assert_eq!(damage(index, [sharp(1)]), base + 1.);
            assert_eq!(damage(index, [sharp(3)]), base + 2.);
            assert_eq!(damage(index, [sharp(5)]), base + 3.);
        }
    }

    #[test]
    fn tendon_uses_first_held_whip_and_only_applied_sharpness() {
        let sword = stack(
            "minecraft:iron_sword",
            "minecraft:enchantments",
            "minecraft:sharpness",
            5,
        );
        let plain = fastnbt::to_bytes(&crate::MobNbt::from([
            ("id".into(), text(WHIP)),
            ("count".into(), Value::Int(1)),
        ]))
        .unwrap();
        let stored = stack(
            WHIP,
            "minecraft:stored_enchantments",
            "minecraft:sharpness",
            5,
        );
        let smite = stack(WHIP, "minecraft:enchantments", "minecraft:smite", 5);
        assert_eq!(damage(1, [sword.clone()]), 3.);
        assert_eq!(damage(1, [sword, sharp(3)]), 5.);
        assert_eq!(damage(1, [plain, sharp(5)]), 3.);
        assert_eq!(damage(1, [sharp(1), sharp(5)]), 4.);
        assert_eq!(damage(1, [stored]), 3.);
        assert_eq!(damage(1, [smite]), 3.);
        assert_eq!(damage(1, [sharp(0)]), 3.);
        assert_eq!(damage(1, [sharp(-1)]), 3.);
    }
}
