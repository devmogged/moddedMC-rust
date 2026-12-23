//! Alex's Caves 2.0.2 Knight weapon choice, charged throw and native retrieval.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{MobNavigator, native_target_predicate},
    content::{Content, Difficulty, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    equipment::{self, Slot, SpawnRandom},
    mob_ai::{self, StatefulGoal},
    mobs,
};

use crate::deep_one_combat::{self, Move};

pub(crate) const ID: &str = "alexscaves:deep_one_knight";
const TRIDENT: &str = "minecraft:trident";
const ORTHOLANCE: &str = "alexscaves:ortholance";
const THROW_LINK: &str = "alexscaves:deep_one_knight_trident";
const RELEASE_TICK: u8 = 9;
const THROW_DURATION: u8 = 20;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::MobWorldQueries)?;
    entities::require()?.require_extension(EntitiesExtension::Projectiles)?;
    entities::require()?.require_extension(EntitiesExtension::ProjectileIdentity)?;
    equipment::require()?.require_living_hands()?;
    equipment::require()?.require_living_actions()?;
    mobs::require_lifecycle()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    deep_one_combat::register_goals::<Attack>(reg, ID, 0x6465_6570_2d6b_6e69)?;
    mobs::require()
        .map_err(invalid)?
        .on_spawn_context(reg, ID, spawn_equipment)?;
    mobs::require_lifecycle().map_err(invalid)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )
}

fn spawn_weapon(roll: f32) -> &'static str {
    if f64::from(roll) > 0.7 {
        ORTHOLANCE
    } else {
        TRIDENT
    }
}

fn put_weapon(mob: Entity<'_>, weapon: &str) -> bool {
    let (Ok(equip), Ok(stack)) = (
        equipment::require(),
        fastnbt::to_bytes(&fastnbt::nbt!({ "id": weapon, "count": 1_i32 })),
    ) else {
        return false;
    };
    equip.set_living_equipment(mob, Slot::MainHand, Some(&stack), false)
}

fn spawn_equipment(_: World<'_>, knight: Entity<'_>, _: u32, mut random: SpawnRandom<'_>) {
    // The Forge finalizer always picks one of these two weapons.
    put_weapon(knight, spawn_weapon(random.next_f32()));
}

#[derive(serde::Serialize, serde::Deserialize)]
struct LastThrow {
    #[serde(rename = "LastTridentUUID")]
    uuid: fastnbt::IntArray,
}

impl LastThrow {
    fn new(uuid: [u8; 16]) -> Self {
        Self {
            uuid: fastnbt::IntArray::new(
                uuid.as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(i32::from_be_bytes)
                    .collect(),
            ),
        }
    }

    fn read(mob: Entity<'_>) -> Option<[u8; 16]> {
        let saved: Self = fastnbt::from_bytes(&mob.data(THROW_LINK)?).ok()?;
        let words: &[i32] = &saved.uuid;
        let [a, b, c, d]: [i32; 4] = words.try_into().ok()?;
        let words = [a, b, c, d].map(i32::to_be_bytes);
        Some(std::array::from_fn(|i| words[i / 4][i % 4]))
    }
}

pub(crate) fn searching_trident(knight: Entity<'_>) -> bool {
    crate::mob_catalog::logical_entity_id(knight) == ID && LastThrow::read(knight).is_some()
}

fn spread(difficulty: Difficulty) -> f64 {
    let id = match difficulty {
        Difficulty::Peaceful => 0,
        Difficulty::Easy => 1,
        Difficulty::Normal => 2,
        Difficulty::Hard => 3,
    };
    f64::from(14 - id * 4) * 0.017_227_5
}

fn velocity(world: World<'_>, delta: [f64; 3]) -> Option<[f64; 3]> {
    let aim = [
        delta[0],
        delta[1] + delta[0].hypot(delta[2]) * f64::from(0.2_f32),
        delta[2],
    ];
    let length = aim[0].hypot(aim[1]).hypot(aim[2]);
    if length <= f64::EPSILON {
        return None;
    }
    let amount = spread(world.difficulty()?);
    let mut result = [0.; 3];
    for (out, axis) in result.iter_mut().zip(aim) {
        let variation = (world.random_double()? - world.random_double()?) * amount;
        *out = (axis / length + variation) * f64::from(1.6_f32);
    }
    Some(result)
}

fn throw_trident(world: World<'_>, knight: Entity<'_>, target: [f64; 3], height: f64) -> bool {
    let (Ok(entities), Ok(mobs), Ok(equip), Some(view), Some(eyes)) = (
        entities::require(),
        mobs::require(),
        equipment::require(),
        knight.view(),
        knight.eye_height(),
    ) else {
        return false;
    };
    let Some(owner_uuid) = mobs.uuid(knight) else {
        return false;
    };
    if equip.living_held_item(knight, true).as_deref() != Some(TRIDENT) {
        return false;
    }
    let mut origin = view.position;
    origin[1] += eyes - 0.1;
    let Some(speed) = velocity(
        world,
        [
            target[0] - origin[0],
            target[1] + height / 3. - origin[1],
            target[2] - origin[2],
        ],
    ) else {
        return false;
    };
    let Some(projectile) =
        entities.spawn_projectile(world, TRIDENT, knight.id(), None, origin, speed)
    else {
        return false;
    };
    let linked = entities.with_entity(world, projectile, |actor| {
        let saved = mobs
            .uuid(actor)
            .and_then(|uuid| fastnbt::to_bytes(&LastThrow::new(uuid)).ok());
        if actor.projectile_owner_uuid() == Some(owner_uuid)
            && saved
                .as_deref()
                .is_some_and(|saved| knight.set_data(THROW_LINK, saved))
            && equip.set_living_equipment(knight, Slot::MainHand, None, false)
        {
            true
        } else {
            knight.set_data(THROW_LINK, &[]);
            actor.discard();
            false
        }
    }) == Some(true);
    if linked && let (Ok(effects), Some(random)) = (effects::require(), world.random_float()) {
        effects.play_entity_sound(
            world,
            knight.id(),
            "minecraft:entity.drowned.shoot",
            SOUND_HOSTILE,
            1.,
            1. / (random * 0.4 + 0.8),
        );
    }
    linked
}

fn recover_trident(world: World<'_>, knight: Entity<'_>) -> bool {
    let (Some(uuid), Ok(mobs), Ok(entities), Ok(ai), Some(knight_view)) = (
        LastThrow::read(knight),
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        knight.view(),
    ) else {
        return false;
    };
    let (Some(owner), Some(id)) = (mobs.uuid(knight), mobs.by_uuid(world, &uuid)) else {
        return false;
    };
    entities.with_entity(world, id, |actor| {
        if actor.registry_id() != TRIDENT || actor.projectile_owner_uuid() != Some(owner) {
            return false;
        }
        let Some(view) = actor.view() else {
            return false;
        };
        let p = knight_view.position;
        let q = view.position;
        if (q[0] - p[0]).hypot(q[1] - p[1]).hypot(q[2] - p[2]) < 2. {
            if put_weapon(knight, TRIDENT) {
                actor.discard();
                knight.set_data(THROW_LINK, &[]);
                ai.stop(knight);
            }
        } else {
            ai.walk_to(knight, q, 1.5);
        }
        true
    }) == Some(true)
}

pub(crate) fn idle_retrieval(world: World<'_>, knight: Entity<'_>) {
    if LastThrow::read(knight).is_none() {
        return;
    }
    let (Ok(ai), Ok(entities)) = (mob_ai::require(), entities::require()) else {
        return;
    };
    let target_alive = ai.target(knight).and_then(|id| {
        entities.with_entity(world, id, |target| {
            target.flags() & entities::ENTITY_ALIVE != 0
        })
    }) == Some(true);
    if !target_alive {
        recover_trident(world, knight);
    }
}

#[derive(Clone, Copy)]
enum Animation {
    Throw,
    Melee(Move),
}

impl Animation {
    fn duration(self) -> u8 {
        match self {
            Self::Throw => THROW_DURATION,
            Self::Melee(movement) => movement.duration(),
        }
    }
}

#[derive(Default)]
struct Attack {
    melee: Option<bool>,
    animation: Option<(Animation, u8)>,
    swimming: bool,
}

impl StatefulGoal for Attack {
    fn can_start(&mut self, world: World<'_>, knight: Entity<'_>) -> bool {
        deep_one_combat::target(world, knight).is_some()
    }

    fn tick(&mut self, world: World<'_>, knight: Entity<'_>) {
        let (Ok(ai), Ok(control), Ok(equip), Ok(entities), Some(id), Some(view), Some(width)) = (
            mob_ai::require(),
            mob_ai::require_goal_control(),
            equipment::require(),
            entities::require(),
            deep_one_combat::target(world, knight),
            knight.view(),
            deep_one_combat::width(knight),
        ) else {
            return;
        };
        let Some(Some((pos, eyes, height, target_width))) =
            entities.with_entity(world, id, |target| {
                let body = target.body()?;
                Some((
                    target.view()?.position,
                    target.eye_height()?,
                    body.max[1] - body.min[1],
                    deep_one_combat::width(target)?,
                ))
            })
        else {
            return;
        };
        let [dx, dy, dz] = std::array::from_fn(|i| pos[i] - view.position[i]);
        let distance = dx.hypot(dy).hypot(dz);
        let reach = width + target_width;
        ai.look_at(knight, [pos[0], pos[1] + eyes, pos[2]]);
        let wet = knight.water_contact().is_some_and(|flags| flags.0);
        if self.swimming != wet
            && ai.set_navigator(
                knight,
                if wet {
                    MobNavigator::AmphibiousSwimmer
                } else {
                    MobNavigator::Ground
                },
            )
        {
            self.swimming = wet;
        }

        let mut melee = self
            .melee
            .or_else(|| knight.world_random_int(2).map(|roll| roll == 0))
            .unwrap_or(false);
        let weapon = equip.living_held_item(knight, true);
        let lance = weapon.as_deref() == Some(ORTHOLANCE);
        let visible =
            control.target_predicates(knight, id) & native_target_predicate::LINE_OF_SIGHT != 0;
        if (distance > 15. || !melee) && !lance {
            melee = false;
            if !recover_trident(world, knight) && weapon.as_deref() == Some(TRIDENT) {
                if visible && distance < 35. {
                    ai.stop(knight);
                    match self.animation {
                        None => self.animation = Some((Animation::Throw, 0)),
                        Some((Animation::Throw, t)) if t >= RELEASE_TICK => {
                            melee = throw_trident(world, knight, pos, height);
                        }
                        _ => {}
                    }
                } else {
                    ai.walk_to(knight, pos, 1.2);
                }
            }
        }
        if melee || lance {
            if distance < reach + 1. {
                if self.animation.is_none()
                    && let Some(roll) = knight.world_random_int(2)
                {
                    let attack = if roll == 0 { Move::Scratch } else { Move::Bite };
                    self.animation = Some((Animation::Melee(attack), 0));
                    if let Ok(effects) = effects::require() {
                        effects.play_entity_sound(
                            world,
                            knight.id(),
                            "alexscaves:deep_one_knight_attack",
                            SOUND_HOSTILE,
                            1.,
                            1.,
                        );
                    }
                }
            } else {
                ai.walk_to(knight, pos, 1.2);
            }
        }
        if let Some((animation, tick)) = self.animation {
            if let Animation::Melee(attack) = animation
                && attack.connects(tick)
            {
                if distance < reach + 5. {
                    deep_one_combat::strike(world, knight, id, [dx, dz]);
                }
                melee = knight.world_random_int(2).map_or(melee, |roll| roll == 0);
            }
            self.animation = (tick + 1 < animation.duration()).then_some((animation, tick + 1));
        }
        self.melee = Some(melee);
    }

    fn stop(&mut self, _: World<'_>, knight: Entity<'_>) {
        self.animation = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(knight);
            if self.swimming && ai.set_navigator(knight, MobNavigator::Ground) {
                self.swimming = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_spawn_and_charge_boundaries() {
        assert_eq!(spawn_weapon(0.7), TRIDENT);
        assert_eq!(spawn_weapon(0.700_000_05), ORTHOLANCE);
        assert_eq!(RELEASE_TICK, 9);
        assert_eq!(Animation::Throw.duration(), 20);
        assert!(spread(Difficulty::Peaceful) > spread(Difficulty::Normal));
        assert!(spread(Difficulty::Normal) > spread(Difficulty::Hard));
    }
}
