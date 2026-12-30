//! Persist only the released fields. In particular, a reload during the
//! wake animation resumes asleep, never halfway through a transient attack.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{content::World, entities::Entity};

use super::ID;
use crate::{ENTITIES, MOB_AI, MOBS, companions, haunted_guard, mini_boss, vanilla_type_path};

const MARKER: &[u8; 4] = b"LMC\x01";

#[derive(Default, Debug, PartialEq)]
struct Saved {
    asleep: bool,
    variant: i32,
    stun: i32,
}

impl Saved {
    fn from_structure(nbt: &[u8]) -> Option<Self> {
        let fields = fastnbt::from_bytes::<HashMap<String, Value>>(nbt).ok()?;
        let number = |key| match fields.get(key) {
            Some(Value::Int(value)) => *value,
            _ => 0,
        };
        Some(Self {
            asleep: fields.get("is_Sleep") == Some(&Value::Byte(1)),
            variant: number("TextureVariant"),
            stun: number("StunCooldown"),
        })
    }

    fn encode(&self) -> [u8; 13] {
        let mut bytes = [0; 13];
        bytes[..4].copy_from_slice(MARKER);
        bytes[4] = u8::from(self.asleep);
        bytes[5..9].copy_from_slice(&self.variant.to_le_bytes());
        bytes[9..].copy_from_slice(&self.stun.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 13 || !bytes.starts_with(MARKER) || bytes[4] > 1 {
            return None;
        }
        Some(Self {
            asleep: bytes[4] != 0,
            variant: i32::from_le_bytes(bytes[5..9].try_into().ok()?),
            stun: i32::from_le_bytes(bytes[9..].try_into().ok()?),
        })
    }
}

pub(crate) fn spawned_from_structure(mob: Entity<'_>, nbt: &[u8]) {
    if let (Some(mobs), Some(saved)) = (MOBS.get(), Saved::from_structure(nbt)) {
        mobs.set_state(mob, &saved.encode());
    }
}

fn load(mob: Entity<'_>) -> Option<Saved> {
    Saved::decode(&MOBS.get()?.state(mob)?)
}

pub(crate) fn sleeping(mob: Entity<'_>) -> bool {
    load(mob).is_some_and(|saved| saved.asleep)
}

pub(super) fn wake(mob: Entity<'_>) {
    if let (Some(mobs), Some(mut saved)) = (MOBS.get(), load(mob)) {
        saved.asleep = false;
        mobs.set_state(mob, &saved.encode());
    }
}

// This is the additional release class check after the team's normal
// alliance check. A vanilla Iron Golem carrier is not part of either family.
pub(super) fn protected(kind: Option<&str>) -> bool {
    matches!(kind, Some(ID | companions::MOSSY_GOLEM))
}

fn admitted(
    asleep: bool,
    bypass: bool,
    damage: &str,
    amount: f32,
    height_delta: Option<f64>,
    blocked_source: bool,
) -> Option<f32> {
    if (asleep && !bypass)
        || matches!(
            damage,
            "minecraft:in_fire" | "minecraft:magic" | "minecraft:fall" | "minecraft:in_wall"
        )
        || blocked_source
        || height_delta.is_some_and(|d| d.abs() >= 4.0)
    {
        return None;
    }
    // IAnimatedMiniBoss.hurt caps incoming damage before armour, but not /kill.
    Some(if bypass { amount } else { amount.min(21.0) })
}

pub(crate) fn damage_allowed(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    // IAnimatedMonster.hurt rejects even bypass damage while carrying a passenger.
    if MOBS
        .get()
        .is_some_and(|mobs| !mobs.passengers(mob).is_empty())
    {
        return false;
    }
    let bypass = mini_boss::bypasses_invulnerability(damage);
    let blocked_source = MOB_AI
        .get()
        .and_then(|ai| ai.damage_source())
        .and_then(|(_, direct)| {
            ENTITIES.get()?.with_entity(world, direct, |source| {
                mini_boss::rejects_direct(vanilla_type_path(source.type_id()))
            })
        })
        == Some(true);
    let height_delta =
        haunted_guard::target(world, mob).and_then(|(_, at)| Some(at[1] - mob.view()?.position[1]));
    admitted(
        sleeping(mob),
        bypass,
        damage,
        amount,
        height_delta,
        blocked_source,
    )
    .is_some_and(|hit| hit == amount || mob.set_incoming_damage(hit) == Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waking_reloads_asleep_and_preserves_appearance_and_stun() {
        let nbt = fastnbt::to_bytes(&HashMap::from([
            ("is_Sleep", Value::Byte(1)),
            ("TextureVariant", Value::Int(1)),
            ("StunCooldown", Value::Int(45)),
        ]))
        .unwrap();
        let from_spawn = Saved::from_structure(&nbt).unwrap();
        let mut on_reload = Saved::decode(&from_spawn.encode()).unwrap();
        assert!(on_reload.asleep);
        assert_eq!(
            admitted(
                on_reload.asleep,
                false,
                "minecraft:generic",
                9.0,
                None,
                false
            ),
            None
        );
        on_reload.asleep = false;
        assert_eq!(
            Saved::decode(&on_reload.encode()),
            Some(Saved {
                asleep: false,
                variant: 1,
                stun: 45
            })
        );
        assert!(Saved::decode(&from_spawn.encode()[..12]).is_none());
        assert!(Saved::decode(&[0; 13]).is_none());
    }

    #[test]
    fn immunity_is_not_a_blanket_exclusion_for_fire_or_magic_damage() {
        for kind in [
            "minecraft:in_fire",
            "minecraft:magic",
            "minecraft:fall",
            "minecraft:in_wall",
        ] {
            assert_eq!(admitted(false, false, kind, 7.0, None, false), None);
        }
        for kind in [
            "minecraft:on_fire",
            "minecraft:indirect_magic",
            "minecraft:generic",
        ] {
            assert_eq!(admitted(false, false, kind, 7.0, None, false), Some(7.0));
        }
    }

    #[test]
    fn cap_precedes_armour_and_height_limits_include_the_endpoints() {
        let hit = |delta| admitted(false, false, "minecraft:generic", 35.0, Some(delta), false);
        assert_eq!(hit(-4.0), None);
        assert_eq!(hit(3.99), Some(21.0));
        assert_eq!(hit(4.0), None);
        assert_eq!(
            admitted(true, true, "minecraft:generic_kill", 1000.0, None, false),
            Some(1000.0)
        );
    }

    #[test]
    fn direct_source_and_companion_identity_are_independent_of_carriers() {
        assert!(protected(Some(ID)));
        assert!(protected(Some(companions::MOSSY_GOLEM)));
        assert!(!protected(None));
        assert!(!protected(Some("minecraft:iron_golem")));
        assert!(
            mini_boss::rejects_direct("trident") && mini_boss::rejects_direct("area_effect_cloud")
        );
        assert!(!mini_boss::rejects_direct("player") && !mini_boss::rejects_direct("snowball"));
        assert_eq!(
            admitted(false, false, "minecraft:generic", 2.0, None, true),
            None
        );
    }
}
