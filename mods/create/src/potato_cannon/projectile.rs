//! Saved state for the flying and stuck forms of a Potato Cannon projectile.

use fastnbt::Value;
use moddedmc_api::{
    content::World,
    entities::Entity,
    mobs::{EffectProjectileContact, Mobs},
    native_entity::Event,
};
use serde::{Deserialize, Serialize};

use super::{flight, projectile_type::ProjectileType};

const PAYLOAD: &[u8] = b"create:potato_projectile\0";
const COLLISION_MARGIN: f64 = 0.3;
const STUCK_GRAVITY: f64 = 0.007;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Flight {
    pub projectile_type: String,
    #[serde(with = "uuid_bytes")]
    pub owner: [u8; 16],
    pub item: Value,
    pub motion: [f64; 3],
    pub recovery_chance: f32,
    pub age: u32,
    #[serde(default)]
    pub left_owner: bool,
    pub stuck: Option<Stuck>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub siblings: Vec<Sibling>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Sibling {
    #[serde(with = "uuid_bytes")]
    pub uuid: [u8; 16],
    pub motion: [f64; 3],
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Stuck {
    #[serde(with = "uuid_bytes")]
    pub target: [u8; 16],
    pub offset: [f64; 3],
    pub fall_speed: f64,
}

pub(super) enum Step {
    Flying([f64; 3]),
    Stuck([f64; 3]),
    Pop([f64; 3]),
    Contact(EffectProjectileContact),
}

impl Flight {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        fastnbt::from_bytes(bytes.strip_prefix(PAYLOAD)?).ok()
    }

    pub(super) fn encode(&self) -> Option<Vec<u8>> {
        let mut bytes = PAYLOAD.to_vec();
        bytes.extend_from_slice(&fastnbt::to_bytes(self).ok()?);
        Some(bytes)
    }

    pub(super) fn stick(&mut self, mobs: Mobs, entity: Entity<'_>, hit: [f64; 3]) -> Option<()> {
        let target = mobs.uuid(entity)?;
        let position = entity.view()?.position;
        self.stuck = Some(Stuck {
            target,
            offset: std::array::from_fn(|axis| hit[axis] - position[axis]),
            fall_speed: 0.0,
        });
        self.motion = [0.0; 3];
        Some(())
    }

    pub(super) fn step(
        &mut self,
        event: &Event<'_>,
        mobs: Mobs,
        ty: &ProjectileType,
    ) -> Option<Step> {
        let projectile = event.actor.entity;
        let position = projectile.view()?.position;
        self.age = self.age.saturating_add(1);
        if let Some(stuck) = self.stuck.as_mut() {
            if let Some(target) = position_of(event.world, mobs, stuck.target) {
                if position[1] < target[1] - 0.1 {
                    return Some(Step::Pop(position));
                }
                stuck.fall_speed += STUCK_GRAVITY * f64::from(ty.gravity_multiplier);
                stuck.offset[1] -= stuck.fall_speed;
                let next = std::array::from_fn(|axis| target[axis] + stuck.offset[axis]);
                projectile.set_position(next);
                return Some(Step::Stuck(next));
            }
            self.stuck = None;
        }
        let effects = *crate::EFFECTS.get()?;
        let owner = mobs.by_uuid(event.world, &self.owner).unwrap_or(-1);
        if !self.left_owner {
            let body = projectile.body()?;
            // The native test takes the pre-move box expanded along its old motion.
            let min = std::array::from_fn(|i| body.min[i] + self.motion[i].min(0.0) - 1.0);
            let max = std::array::from_fn(|i| body.max[i] + self.motion[i].max(0.0) + 1.0);
            self.left_owner = effects.projectile_left_owner(event.world, owner, min, max);
        }
        self.motion = flight::advance(self.motion, ty);
        let contact = mobs.step_effect_projectile_contact(
            projectile,
            self.motion,
            COLLISION_MARGIN,
            |candidate| {
                if candidate.is_attackable() == Some(true) {
                    return effects.projectile_can_hit(
                        event.world,
                        owner,
                        candidate.id(),
                        self.left_owner,
                    );
                }
                other_projectile(candidate).is_some_and(|other| self.age >= 10 || other.age >= 10)
            },
        )?;
        match contact {
            EffectProjectileContact::Miss(position) => Some(Step::Flying(position)),
            contact => Some(Step::Contact(contact)),
        }
    }
}

pub(super) fn other_projectile(candidate: Entity<'_>) -> Option<Flight> {
    if candidate.type_id() != "minecraft:interaction" {
        return None;
    }
    let (actors, _) = crate::logistics_package_entity::actor_binding()?;
    Flight::decode(&actors.data(candidate)?)
}

fn position_of(world: World<'_>, mobs: Mobs, uuid: [u8; 16]) -> Option<[f64; 3]> {
    let id = mobs.by_uuid(world, &uuid)?;
    crate::ENTITIES.get()?.with_entity(world, id, |entity| {
        if entity.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
            return None;
        }
        Some(entity.view()?.position)
    })?
}

// NBT list elements are signed bytes, including UUID bytes with the high bit set.
mod uuid_bytes {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        uuid: &[u8; 16],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        uuid.map(u8::cast_signed).serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[u8; 16], D::Error> {
        <[i8; 16]>::deserialize(deserializer).map(|uuid| uuid.map(i8::cast_unsigned))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_nbt_round_trips_signed_uuid_bytes() -> Result<(), &'static str> {
        let shot = Flight {
            projectile_type: "create:potato".into(),
            owner: [0xfe; 16],
            item: fastnbt::nbt!({"id":"minecraft:potato","count":1i32}),
            motion: [0.0, 0.0, 2.0],
            recovery_chance: 0.25,
            age: 7,
            left_owner: true,
            stuck: Some(Stuck {
                target: [0x80; 16],
                offset: [0.25; 3],
                fall_speed: 0.01,
            }),
            siblings: vec![Sibling {
                uuid: [0xff; 16],
                motion: [0.0, 0.1, 2.0],
            }],
        };
        let encoded = shot.encode().ok_or("encode projectile")?;
        let saved = Flight::decode(&encoded).ok_or("decode projectile")?;
        assert_eq!(saved.owner, shot.owner);
        assert!(saved.left_owner);
        assert_eq!(saved.stuck.ok_or("missing target")?.target, [0x80; 16]);
        assert_eq!(saved.siblings[0].uuid, [0xff; 16]);
        assert_eq!(saved.item, shot.item);
        Ok(())
    }
}
