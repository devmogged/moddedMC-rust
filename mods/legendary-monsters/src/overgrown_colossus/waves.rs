//! Colossus-only PoisonousShockwave variants. Do not conflate these with
//! the short-lived Mossy Boots or Skeloraptor effects that share the name.
use std::f32::consts::{PI, TAU};

use moddedmc_api::{
    content::World,
    effects::SOUND_HOSTILE,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity},
    native_entity::{Event, Phase, Spawn},
};

use super::ID;
use crate::{EFFECTS, ENTITIES, MOBS, actors, terrain_attacks};

pub(crate) const PAYLOAD: &[u8; 5] = b"LMCW\x01";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Ring,
    Trail,
}

impl Kind {
    const fn width(self) -> f32 {
        match self {
            Self::Ring => 1.0,
            Self::Trail => 3.0,
        }
    }

    const fn damage(self) -> f32 {
        match self {
            Self::Ring => 7.0,
            Self::Trail => 4.0,
        }
    }

    const fn life(self) -> u8 {
        match self {
            Self::Ring => 6,
            Self::Trail => 60,
        }
    }

    const fn hits(self, age: u8) -> bool {
        // Only the parameterized constructor does damage at placement.
        (age > 0 || matches!(self, Self::Ring)) && age <= self.life() && age.is_multiple_of(5)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pulse {
    owner: [u8; 16],
    kind: Kind,
    age: u8,
}

impl Pulse {
    fn encode(&self) -> [u8; 23] {
        let mut data = [0; 23];
        data[..5].copy_from_slice(PAYLOAD);
        data[5..21].copy_from_slice(&self.owner);
        data[21] = u8::from(self.kind == Kind::Trail);
        data[22] = self.age;
        data
    }

    fn decode(data: &[u8]) -> Option<Self> {
        let (owner, &[variant, age]) = data.strip_prefix(PAYLOAD)?.split_last_chunk::<2>()?;
        let kind = match variant {
            0 => Kind::Ring,
            1 => Kind::Trail,
            _ => return None,
        };
        if age > kind.life() {
            return None;
        }
        Some(Self {
            owner: owner.try_into().ok()?,
            kind,
            age,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ring {
    count: u8,
    radius: f64,
    offset: f32,
}

fn ring(frame: u8) -> Option<Ring> {
    // The third sequence ends one tick early in 2.2.4.
    let (count, radius, divisor) = match frame {
        14 | 42 | 70 => (6, 2.5, 5.0),
        17 | 45 | 73 => (11, 3.5, 10.0),
        20 | 48 | 76 => (14, 4.5, 20.0),
        23 | 51 | 79 => (19, 5.5, 25.0),
        26 | 54 | 81 => (26, 6.5, 35.0),
        _ => return None,
    };
    Some(Ring {
        count,
        radius,
        offset: TAU / divisor,
    })
}

impl Ring {
    fn offset(self, index: u8) -> [f64; 2] {
        let angle = f32::from(index) * PI * 2.0 / f32::from(self.count) + self.offset;
        // The release indexes Mth's 65536-entry sine table. Quantization
        // before the ground lookup matters at integer block boundaries.
        let step = angle * (65536.0 / TAU);
        let coordinate = |i: f32| {
            let phase = f64::from(i as u32 & 0xffff) * std::f64::consts::TAU / 65536.0;
            self.radius * f64::from(phase.sin() as f32)
        };
        [coordinate(step + 16384.0), coordinate(step)]
    }
}

pub(super) fn rings(world: World<'_>, mob: Entity<'_>, at: [f64; 3], frame: u8) {
    let Some(ring) = ring(frame) else {
        return;
    };
    let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) else {
        return;
    };
    for i in 0..ring.count {
        let [dx, dz] = ring.offset(i);
        let x = at[0] + dx;
        let z = at[2] + dz;
        // The release narrows x, max_y and z with d2i (not floor).
        if let Some(y) = terrain_attacks::floor_at(
            world,
            x as i32,
            z as i32,
            at[1].floor(),
            (at[1] + 1.0).trunc(),
        ) {
            spawn(world, mob, owner, [x, y, z], Kind::Ring);
        }
    }
}

pub(super) fn trail(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) {
    if let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(mob)) {
        spawn(world, mob, owner, at, Kind::Trail);
    }
}

fn spawn(world: World<'_>, mob: Entity<'_>, owner: [u8; 16], at: [f64; 3], kind: Kind) {
    let pulse = Pulse {
        owner,
        kind,
        age: 0,
    };
    if actors::spawn(
        world,
        &Spawn {
            uuid: actors::uuid(),
            position: at,
            width: kind.width(),
            height: 1.0,
            physics: false,
            data: &pulse.encode(),
        },
    ) && kind.hits(0)
    {
        if let Some(effects) = EFFECTS.get() {
            effects.play_sound(
                world,
                at,
                "minecraft:block.fire.extinguish",
                SOUND_HOSTILE,
                1.0,
                1.0,
            );
        }
        contact(world, mob, at, kind);
    }
}

fn contact(world: World<'_>, source: Entity<'_>, at: [f64; 3], kind: Kind) {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return;
    };
    let [x, y, z] = at;
    let radius = f64::from(kind.width()) * 0.5 + 0.2;
    let min = [x - radius, y, z - radius];
    let max = [x + radius, y + 1.0, z + radius];
    for id in entities.entities_matching(
        world,
        min,
        max,
        source.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |victim| {
            let Some(view) = victim.view() else {
                return;
            };
            if victim.flags() & ENTITY_ALIVE == 0
                || view.kind & ENTITY_LIVING == 0
                || (view.kind & ENTITY_PLAYER != 0
                    && !matches!(mobs.game_mode(victim), Some(0 | 2)))
                || victim.is_attackable() != Some(true)
                || mobs.allied(source, victim)
            {
                return;
            }
            // A second ring can overlap during vanilla hurt cooldown. The
            // release heals on contact, not only on an accepted damage roll.
            victim.hurt_by(source.id(), "minecraft:mob_attack", kind.damage());
            if kind == Kind::Ring {
                mobs.heal(source, 2.0);
            }
            victim.add_effect("minecraft:poison", 80, 2, false, true);
        });
    }
}

pub(crate) fn tick(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let actor = event.actor.entity;
    let Some(mut pulse) = Pulse::decode(data) else {
        actor.discard();
        return false;
    };
    pulse.age += 1;
    if pulse.age > pulse.kind.life() || !event.actor.set_data(&pulse.encode()) {
        actor.discard();
        return false;
    }
    if pulse.kind.hits(pulse.age)
        && let (Some(view), Some(mobs), Some(entities)) = (actor.view(), MOBS.get(), ENTITIES.get())
        && let Some(owner) = mobs.by_uuid(event.world, &pulse.owner)
    {
        entities.with_entity(event.world, owner, |source| {
            if mobs.kind(source) == Some(ID) {
                contact(event.world, source, view.position, pulse.kind);
            }
        });
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_series_emit_228_points_with_the_last_ring_at_81() {
        let waves: Vec<_> = (0..=85)
            .filter_map(|frame| ring(frame).map(|r| (frame, r)))
            .collect();
        assert_eq!(waves.len(), 15);
        assert_eq!(
            waves
                .iter()
                .map(|(_, r)| usize::from(r.count))
                .sum::<usize>(),
            228
        );
        assert_eq!(waves.last().unwrap().0, 81);
        assert!(ring(82).is_none());
        for (_, r) in waves {
            for i in 0..r.count {
                let [x, z] = r.offset(i);
                assert!((x.hypot(z) - r.radius).abs() < 0.001);
            }
        }
        let [x, z] = ring(14).unwrap().offset(0);
        assert!((x - 0.7725).abs() < 0.001 && (z - 2.3776).abs() < 0.001);
    }

    #[test]
    fn rings_and_charge_trails_do_not_share_contact_or_lifetime_rules() {
        let hits = |kind: Kind| (0..=65).filter(|&age| kind.hits(age)).collect::<Vec<_>>();
        assert_eq!(hits(Kind::Ring), [0, 5]);
        assert_eq!(
            hits(Kind::Trail),
            [5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60]
        );
        assert_eq!((Kind::Ring.damage(), Kind::Ring.width()), (7.0, 1.0));
        assert_eq!((Kind::Trail.damage(), Kind::Trail.width()), (4.0, 3.0));
    }

    #[test]
    fn save_retains_owner_and_age_and_rejects_other_actors() {
        let pulse = Pulse {
            owner: [29; 16],
            kind: Kind::Trail,
            age: 55,
        };
        let mut data = pulse.encode();
        assert_eq!(Pulse::decode(&data), Some(pulse));
        assert!(Pulse::decode(&data[..22]).is_none());
        data[21] = 0;
        assert!(Pulse::decode(&data).is_none());
        data[21] = 2;
        assert!(Pulse::decode(&data).is_none());
        data[21] = 1;
        data[0] = 0;
        assert!(Pulse::decode(&data).is_none());
    }
}
