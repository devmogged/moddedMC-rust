//! Released physical waves: the Mage fan, Sea Swing, and ordinary Ortholance charge.
mod charge;
pub(crate) use charge::use_charge;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityChange, SET_MOTION},
    content::World,
    entities::{self, ENTITY_ALIVE, ENTITY_NON_LIVING, Entity},
    equipment::{self, PostMeleeWear},
    mobs,
    native_entity::{Event, Phase},
    projectile_world::{self, ProjectileFactory},
};

pub(crate) const ID: &str = "alexscaves:wave";
pub(crate) const ORTHOLANCE: &str = "alexscaves:ortholance";
const SEA_SWING: &str = "alexscaves:sea_swing";
const SEA_SWING_SPELL: &str = "alexscaves:ortholance_sea_swing";
const CHARGED_SPELL: &str = "alexscaves:ortholance_charged_wave";
const SLAM_TICKS: u8 = 10;

struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _position: [f64; 3]) -> Option<Vec<u8>> {
        // Preserve the existing ownerless command carrier, not a damage source.
        Some(kind.as_bytes().to_vec())
    }
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    width: f32,
    height: f32,
) -> Result<(), RegistrationError> {
    projectile_world::require_named_actors()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_physical::<Factory>(reg, ID, width, height)
}

pub(crate) fn require_ortholance() -> Result<(), InterfaceUnavailable> {
    equipment::require()?.require_successful_weapon_wear()?;
    projectile_world::require_named()?;
    mobs::require()?;
    entities::require()?;
    charge::require()
}

pub(crate) fn register_ortholance(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    equipment::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_successful_weapon_wear(reg, ORTHOLANCE, sea_swing)?;
    charge::register(reg)
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Wave {
    spell: String,
    owner: fastnbt::IntArray,
    yaw: f32,
    lifespan: u8,
    active: u8,
    slamming: bool,
    slam: u8,
}

pub(crate) fn uuid_words(uuid: [u8; 16]) -> fastnbt::IntArray {
    fastnbt::IntArray::new(
        uuid.as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(i32::from_be_bytes)
            .collect(),
    )
}

pub(crate) fn read_uuid(words: &[i32]) -> Option<[u8; 16]> {
    let words: [i32; 4] = words.try_into().ok()?;
    let bytes = words.map(i32::to_be_bytes);
    Some(std::array::from_fn(|i| bytes[i / 4][i % 4]))
}

pub(crate) fn new_uuid(world: World<'_>) -> Option<[u8; 16]> {
    let mut uuid = [0_u8; 16];
    for word in uuid.as_chunks_mut::<4>().0 {
        *word = world.random_int(i32::MAX)?.to_be_bytes();
    }
    uuid[6] = (uuid[6] & 0x0f) | 0x40;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    Some(uuid)
}

fn fan(position: [f64; 3], target: [f64; 3]) -> (u8, [f32; 5]) {
    let [x, y, z] = std::array::from_fn(|i| target[i] - position[i]);
    let lifetime = (x.hypot(y).hypot(z).floor() as u8).saturating_add(10);
    let yaw = -(x.atan2(z).to_degrees() as f32);
    (
        lifetime,
        [-20., -10., 0., 10., 20.].map(|offset| yaw + offset),
    )
}

pub(crate) fn spawn_waves(world: World<'_>, mage: Entity<'_>, target: [f64; 3]) -> bool {
    let (Ok(mobs), Ok(named), Some(view)) = (
        mobs::require(),
        projectile_world::require_named(),
        mage.view(),
    ) else {
        return false;
    };
    let Some(owner) = mobs.uuid(mage) else {
        return false;
    };
    let (lifespan, headings) = fan(view.position, target);
    let origin = [view.position[0], target[1], view.position[2]];
    let mut any = false;
    for yaw in headings {
        let (Some(uuid), Ok(data)) = (
            new_uuid(world),
            fastnbt::to_bytes(&Wave {
                spell: ID.into(),
                owner: uuid_words(owner),
                yaw,
                lifespan,
                active: 0,
                slamming: false,
                slam: 0,
            }),
        ) else {
            break;
        };
        any |= named.spawn(world, ID, uuid, origin, &data);
    }
    any
}

fn sea_swing_plan(
    owner: [u8; 16],
    position: [f64; 3],
    target_y: f64,
    yaw: f32,
) -> ([f64; 3], Wave) {
    (
        [position[0], target_y, position[2]],
        Wave {
            spell: SEA_SWING_SPELL.into(),
            owner: uuid_words(owner),
            // atan2 of the released view vector is the wrapped horizontal yaw.
            yaw: (yaw + 180.).rem_euclid(360.) - 180.,
            lifespan: 5,
            active: 0,
            slamming: false,
            slam: 0,
        },
    )
}

fn sea_swing(
    world: World<'_>,
    item: &str,
    player: Entity<'_>,
    quarry: Entity<'_>,
    _: f32,
    outcome: PostMeleeWear<'_>,
) {
    // The original hurtEnemy applies wear before reading Sea Swing. A
    // multipart legacy callback does not lend a committed intact image.
    let PostMeleeWear::Surviving(stack) = outcome else {
        return;
    };
    if item != ORTHOLANCE
        || player.as_player().is_none()
        || crate::weapon_enchantments::level_in_archive(stack, SEA_SWING) <= 0
    {
        return;
    }
    let (Ok(mobs), Ok(named), Some(view), Some(target)) = (
        mobs::require(),
        projectile_world::require_named(),
        player.view(),
        quarry.view(),
    ) else {
        return;
    };
    let Some(owner) = mobs.uuid(player) else {
        return;
    };
    let (position, wave) = sea_swing_plan(owner, view.position, target.position[1], view.yaw);
    let Ok(data) = fastnbt::to_bytes(&wave) else {
        return;
    };
    let mut uuid = rand::random::<[u8; 16]>();
    uuid[6] = uuid[6] & 0x0f | 0x40;
    uuid[8] = uuid[8] & 0x3f | 0x80;
    // One original wave is an effect of the already-accepted native melee
    // hit. Do not apply extra wear, or mint a second held item.
    named.spawn(world, ID, uuid, position, &data);
}

pub(crate) fn is_deep_one(entity: Entity<'_>) -> bool {
    matches!(
        crate::mob_catalog::logical_entity_id(entity),
        "alexscaves:deep_one" | "alexscaves:deep_one_knight" | "alexscaves:deep_one_mage"
    )
}

fn player_wave(spell: &str) -> bool {
    matches!(spell, SEA_SWING_SPELL | CHARGED_SPELL)
}

fn hit(world: World<'_>, actor: Entity<'_>, owner: Entity<'_>, wave: &Wave) -> bool {
    let (Ok(entities), Ok(mobs), Some(body)) = (entities::require(), mobs::require(), actor.body())
    else {
        return false;
    };
    let amount = 2. + f32::from(wave.slam) * 0.2;
    let (sin, cos) = f64::from(wave.yaw).to_radians().sin_cos();
    let mut contacted = false;
    for id in entities.entities_matching(
        world,
        body.min.map(|v| v - 0.5),
        body.max.map(|v| v + 0.5),
        actor.id(),
        ENTITY_NON_LIVING,
    ) {
        contacted |= entities
            .with_entity(world, id, |victim| {
                if victim.id() == owner.id() || victim.flags() & ENTITY_ALIVE == 0 {
                    return false;
                }
                let player_wave = player_wave(&wave.spell);
                let friendly = if player_wave {
                    is_deep_one(victim) || mobs.allied(actor, victim) || mobs.allied(owner, victim)
                } else {
                    crate::deep_one_reputation::friendly_to(world, owner, victim)
                };
                if friendly {
                    return false;
                }
                mobs.hurt_from(
                    victim,
                    actor,
                    owner,
                    if player_wave {
                        "minecraft:mob_projectile"
                    } else {
                        "minecraft:indirect_magic"
                    },
                    amount + 1.,
                );
                // The SDK accepts the outward vector; the original living
                // knockback subtracts its supplied vector. Preserve the old
                // Mage route, and translate the new player's released sign.
                let direction = if player_wave {
                    [-sin, cos]
                } else {
                    [sin, -cos]
                };
                mobs.projectile_knockback(victim, 0.1 + 0.5 * f64::from(amount), direction, None);
                true
            })
            .unwrap_or(false);
    }
    contacted
}

fn step(world: World<'_>, actor: Entity<'_>, wave: &mut Wave) {
    let (Ok(entities), Ok(mobs), Some(view)) = (entities::require(), mobs::require(), actor.view())
    else {
        return;
    };
    if wave.slamming {
        wave.slam += 1;
        if wave.slam >= SLAM_TICKS {
            actor.discard();
            return;
        }
    }
    if let Some(owner) = read_uuid(&wave.owner).and_then(|uuid| mobs.by_uuid(world, &uuid)) {
        // Every wave has its actual same-world living source; the existing
        // Mage path stays exact, and only the new Sea Swing admits a player.
        wave.slamming |= entities.with_entity(world, owner, |owner| {
            let correct_owner = if player_wave(&wave.spell) {
                owner.as_player().is_some()
            } else {
                crate::mob_catalog::logical_entity_id(owner) == "alexscaves:deep_one_mage"
            };
            correct_owner && owner.flags() & ENTITY_ALIVE != 0 && hit(world, actor, owner, wave)
        }) == Some(true);
    }
    let mut velocity = view.motion;
    let immersed = actor
        .water_contact()
        .is_some_and(|(water, _, lava)| water || lava);
    if !immersed {
        velocity[1] -= f64::from(0.04_f32);
    }
    let (sin, cos) = f64::from(wave.yaw).to_radians().sin_cos();
    let ramp = f32::from(wave.active.min(10)) / 10.;
    let speed = f64::from(ramp * ramp * 0.2);
    velocity = velocity.map(|v| v * f64::from(0.9_f32));
    velocity[0] -= sin * speed;
    velocity[2] += cos * speed;
    actor.change(&EntityChange {
        mask: SET_MOTION,
        motion: velocity,
        ..Default::default()
    });
    actor.move_by(velocity);
    let [x, y, z] = [
        velocity[0] * f64::from(0.99_f32),
        velocity[1] * f64::from(0.98_f32),
        velocity[2] * f64::from(0.99_f32),
    ];
    actor.change(&EntityChange {
        mask: SET_MOTION,
        motion: [x, y, z],
        ..Default::default()
    });
    wave.slamming |=
        wave.active > wave.lifespan || (wave.active > 10 && x * x + y * y + z * z < 0.04);
    wave.active = wave.active.saturating_add(1);
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let actor = event.actor.entity;
    let Some(mut wave) = event
        .actor
        .data()
        .as_deref()
        .and_then(|data| fastnbt::from_bytes::<Wave>(data).ok())
    else {
        return false;
    };
    if !matches!(wave.spell.as_str(), ID | SEA_SWING_SPELL | CHARGED_SPELL) {
        return false;
    }
    match event.phase {
        Phase::Loaded => actor.set_step_height(2.),
        Phase::Tick => {
            step(event.world, actor, &mut wave);
            if let Ok(data) = fastnbt::to_bytes(&wave) {
                event.actor.set_data(&data);
            }
        }
        _ => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_wave_fans_and_signed_owner_words() {
        assert_eq!(
            fan([0., 0., 0.], [0., 0., 12.5]),
            (22, [-20., -10., 0., 10., 20.])
        );
        let uuid = [
            0xFE, 0x27, 0x00, 0xFF, 0x8A, 0x42, 0x41, 0xFF, 0x81, 0xFA, 1, 8, 9, 10, 254, 12,
        ];
        assert_eq!(read_uuid(&uuid_words(uuid)), Some(uuid));
    }

    #[test]
    fn sea_swing_uses_owner_horizontal_position_and_quarry_height() {
        let owner = [0x2a; 16];
        let (position, wave) = sea_swing_plan(owner, [1.25, 2., -7.5], 9., -80.);
        assert_eq!(position, [1.25, 9., -7.5]);
        assert_eq!(wave.spell, SEA_SWING_SPELL);
        assert_eq!(read_uuid(&wave.owner), Some(owner));
        assert_eq!(wave.yaw, -80.);
        assert_eq!(
            sea_swing_plan(owner, [1.25, 2., -7.5], 9., 280.).1.yaw,
            -80.
        );
        assert_eq!(
            (wave.lifespan, wave.active, wave.slamming, wave.slam),
            (5, 0, false, 0)
        );
    }
}
