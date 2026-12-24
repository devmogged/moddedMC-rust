//! Timed 2.0.2 Underzealot strikes and delayed re-emergence.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, EntityChange, SET_MOTION, native_target_predicate},
    content::World,
    entities::{self, Entity},
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs,
};

const STRIKE_SOUND: &str = "alexscaves:underzealot_attack";
const DIG_SOUND: &str = "alexscaves:underzealot_dig";
const BURIAL: &str = "alexscaves:underzealot_burial";
const RISING: &str = "alexscaves:underzealot_rising";
const WINDUP: i64 = 8;
const ANIMATION: i64 = 15;
const DIGGING: i64 = 14; // 20 progress units, 1.5 per game tick.

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let goals =
        mob_ai::require_stateful_goals().map_err(|_| RegistrationError::InvalidDefinition)?;
    goals.add::<BurrowClock>(
        reg,
        &Goal {
            kind: super::ID,
            key: 0x756e_6465_7264_6967,
            priority: 1,
            controls: 0,
        },
    )?;
    goals.add::<DigStill>(
        reg,
        &Goal {
            kind: super::ID,
            key: 0x756e_6465_7273_746c,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        },
    )?;
    goals.add::<Melee>(
        reg,
        &Goal {
            kind: super::ID,
            key: 0x756e_6465_726d_656c,
            priority: 4,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )
}

#[derive(Clone, Copy)]
struct Burial {
    emergence: i64,
    site: Pos,
}

impl Burial {
    fn read(mob: Entity<'_>) -> Option<Self> {
        let bytes = mob.opaque_data(BURIAL)?;
        if bytes.len() != 20 {
            return None;
        }
        let emergence = i64::from_le_bytes(bytes[0..8].try_into().ok()?);
        let x = i32::from_le_bytes(bytes[8..12].try_into().ok()?);
        let y = i32::from_le_bytes(bytes[12..16].try_into().ok()?);
        let z = i32::from_le_bytes(bytes[16..20].try_into().ok()?);
        Some(Self {
            emergence,
            site: Pos { x, y, z },
        })
    }

    fn write(self, mob: Entity<'_>) -> bool {
        let mut bytes = [0; 20];
        bytes[0..8].copy_from_slice(&self.emergence.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.site.x.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.site.y.to_le_bytes());
        bytes[16..20].copy_from_slice(&self.site.z.to_le_bytes());
        mob.set_opaque_data(BURIAL, &bytes)
    }
}

pub(super) fn digging(world: World<'_>, mob: Entity<'_>) -> bool {
    Burial::read(mob).is_some()
        || world
            .game_time()
            .zip(super::at_tick(mob, RISING))
            .is_some_and(|(now, until)| now < until)
}

fn clear_surface(world: World<'_>, site: Pos) -> bool {
    world.block_solid(Pos {
        y: site.y.saturating_sub(1),
        ..site
    }) == Some(true)
        && super::air(world, site) == Some(true)
        && super::air(
            world,
            Pos {
                y: site.y.saturating_add(1),
                ..site
            },
        ) == Some(true)
}

fn surface(world: World<'_>, mut pos: Pos, center: Pos, range: i32) -> Option<Pos> {
    // A candidate farther than the source's final spherical bound may still
    // find its floor by approaching the center, but can never finish outside it.
    let bottom = center.y.saturating_sub(range);
    let top = center.y.saturating_add(range);
    while !super::air(world, pos)? && pos.y <= top {
        pos.y += 1;
    }
    while pos.y >= bottom
        && super::air(
            world,
            Pos {
                y: pos.y - 1,
                ..pos
            },
        )?
    {
        pos.y -= 1;
    }
    let [x, y, z] = [pos.x - center.x, pos.y - center.y, pos.z - center.z];
    (x * x + y * y + z * z < range * range + 10 && clear_surface(world, pos)).then_some(pos)
}

fn reemerge(world: World<'_>, mob: Entity<'_>, center: Pos, range: i32) -> Option<Pos> {
    for _ in 0..15 {
        let x = center.x + mob.combat_random_int(range)? - range / 2;
        let y = center.y + mob.combat_random_int(range)? - range / 2;
        let z = center.z + mob.combat_random_int(range)? - range / 2;
        if let Some(site) = surface(world, Pos { x, y, z }, center, range) {
            return Some(site);
        }
    }
    clear_surface(world, center).then_some(center)
}

fn begin(world: World<'_>, mob: Entity<'_>, center: Pos, range: i32, wait: i64) -> bool {
    let (Some(now), Some(site), Some(extra)) = (
        world.game_time(),
        reemerge(world, mob, center, range),
        mob.combat_random_int(60),
    ) else {
        return false;
    };
    if !(Burial {
        emergence: now + DIGGING + wait + i64::from(extra),
        site,
    })
    .write(mob)
    {
        return false;
    }
    super::sound(world, mob, DIG_SOUND, 1.);
    true
}

#[derive(Default)]
struct BurrowClock {
    idle_left: Option<i64>,
    previous: Option<i64>,
}

impl StatefulGoal for BurrowClock {
    fn can_start(&mut self, _: World<'_>, _: Entity<'_>) -> bool {
        true
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(now), Some(view), Ok(ai), Ok(registry)) = (
            world.game_time(),
            mob.view(),
            mob_ai::require(),
            mobs::require(),
        ) else {
            return;
        };
        let first_loaded_tick = self.previous.is_none();
        let elapsed = self
            .previous
            .replace(now)
            .map_or(1, |old| (now - old).clamp(0, 2));
        if let Some(mut burial) = Burial::read(mob) {
            if first_loaded_tick {
                // The released save carries Buried and the chosen RX/RY/RZ
                // site, but not reemergeTime. Its loaded clock starts at 0.
                // Keep the existing save codec backward compatible.
                burial.emergence = now.saturating_add(1);
                if !burial.write(mob) {
                    return;
                }
            }
            if now < burial.emergence {
                return;
            }
            // A player may have built over the chosen cell while the mob was
            // below. Never move an actor into newly obstructed/unloaded blocks.
            if clear_surface(world, burial.site) {
                mob.set_position(super::center(burial.site));
            }
            mob.set_opaque_data(BURIAL, &[]);
            self.idle_left = None;
            mob.set_opaque_data(RISING, &(now + DIGGING).to_le_bytes());
            super::sound(world, mob, DIG_SOUND, 1.);
            return;
        }
        if let Some(mut until) = super::at_tick(mob, RISING) {
            if first_loaded_tick {
                // Native animation progress itself is not saved upstream.
                until = now.saturating_add(DIGGING);
                if !mob.set_opaque_data(RISING, &until.to_le_bytes()) {
                    return;
                }
            }
            if now < until {
                ai.stop(mob);
                return;
            }
            mob.set_opaque_data(RISING, &[]);
        }
        if ai.target(mob).is_some() || !registry.passengers(mob).is_empty() {
            return;
        }
        let solo_and_idle = registry.uuid(mob).is_some_and(|own| {
            super::packs(|packs| {
                packs
                    .0
                    .get(&own)
                    .is_none_or(|node| node.before.is_none() && !node.praying)
            })
        });
        if !solo_and_idle {
            return;
        }
        if self.idle_left.is_none() {
            self.idle_left = mob.combat_random_int(800).map(|n| 400 + i64::from(n));
        }
        if let Some(left) = self.idle_left.as_mut() {
            *left -= elapsed;
            if *left < 0 && view.on_ground && !begin(world, mob, super::cell(view.position), 10, 40)
            {
                // A blocked site does not count as an actual burrow.
                *left = 20;
            }
        }
    }
}

#[derive(Default)]
struct DigStill;

impl StatefulGoal for DigStill {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        digging(world, mob)
    }

    fn tick(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let (Ok(ai), Some(view)) = (mob_ai::require(), mob.view()) {
            ai.stop(mob);
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0., view.motion[1], 0.],
                ..Default::default()
            });
        }
    }
}

#[derive(Default)]
struct Melee {
    opening: Option<i64>,
    hit: bool,
    burrow_after: bool,
    next_path: i64,
}

impl StatefulGoal for Melee {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let Ok(ai) = mob_ai::require_goal_control() else {
            return false;
        };
        let Some(target) = ai.target(mob) else {
            return false;
        };
        !digging(world, mob)
            && !super::in_ritual(world, mob)
            && ai.target_predicates(mob, target) & native_target_predicate::CAN_ATTACK != 0
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        *self = Self::default();
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Ok(es), Ok(registry), Some(now), Some(from), Some(body)) = (
            mob_ai::require(),
            entities::require(),
            mobs::require(),
            world.game_time(),
            mob.view(),
            mob.body(),
        ) else {
            return;
        };
        let Some(target) = ai.target(mob) else { return };
        let Some((at, width, visible)) = es
            .with_entity(world, target, |other| {
                if other.flags() & ENTITY_ALIVE == 0 {
                    return None;
                }
                let view = other.view()?;
                let body = other.body()?;
                Some((
                    view.position,
                    body.max[0] - body.min[0],
                    ai.can_see(mob, other),
                ))
            })
            .flatten()
        else {
            return;
        };
        if self.burrow_after && from.on_ground {
            self.burrow_after = false;
            if begin(world, mob, super::cell(at), 15, 20) {
                ai.stop(mob);
                return;
            }
        }
        let reach = body.max[0] - body.min[0] + width + 1.;
        let close = super::d2(from.position, at) < reach * reach;
        ai.look_at(mob, at);
        if now >= self.next_path {
            ai.walk_to(mob, at, 1.3);
            self.next_path = now + 4;
        }
        if self.opening.is_some_and(|start| now - start >= ANIMATION) {
            self.opening = None;
        }
        if self.opening.is_none() && close && mob.combat_random_int(2).is_some() {
            // Both released fifteen-tick clips use the same damage tick.
            self.opening = Some(now);
            self.hit = false;
            super::sound(world, mob, STRIKE_SOUND, 1.);
        }
        if self.hit || self.opening.is_none_or(|start| now - start < WINDUP) {
            return;
        }
        self.hit = true;
        if visible
            && close
            && let Some(amount) = mob.attribute_value("minecraft:attack_damage")
        {
            ai.attack(world, mob, target, amount as f32);
            let mounted = es
                .with_entity(world, target, |other| {
                    registry.projectile_knockback(
                        other,
                        0.5,
                        [at[0] - from.position[0], at[2] - from.position[2]],
                        None,
                    );
                    // Read the actual victim motion after applying knockback.
                    Some((other.vehicle()?, other.view()?.motion))
                })
                .flatten();
            self.burrow_after = world.random_int(2) == Some(0);
            if let Some((vehicle, motion)) = mounted {
                es.with_entity(world, vehicle, |actor| {
                    actor.change(&EntityChange {
                        mask: SET_MOTION,
                        motion,
                        ..Default::default()
                    });
                    actor.hurt_by(mob.id(), "minecraft:mob_attack", amount as f32 * 0.5);
                });
            }
        }
    }
}
