//! Crocodile behaviour from EntityCrocodile and its semi-aquatic goals.
use super::{pack2::CROCODILE, random};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Difficulty, World},
    entities::{self, Entity, EntityChange},
    interaction::{UseMob, UseResult},
    mob_ai,
    mobs::{self, Mobs},
    tags,
};

#[derive(Clone, Copy, Default)]
struct State {
    bask: i32,
    swim: i32,
    sitting: bool,
    egg: bool,
    courtship: u8,
    lunge: u8,
    roll: u8,
    held_ticks: u16,
    stun: u8,
    desert: bool,
    owner: Option<[u8; 16]>,
}
impl State {
    fn decode(b: &[u8]) -> Self {
        if !matches!(b.len(), 15 | 32 | 33) {
            return Self {
                swim: -1000,
                ..Self::default()
            };
        }
        Self {
            bask: i32::from_le_bytes(b[..4].try_into().unwrap()),
            swim: i32::from_le_bytes(b[4..8].try_into().unwrap()),
            sitting: b[8] != 0,
            egg: b[9] != 0,
            courtship: b[10],
            lunge: b[11],
            roll: b[12],
            held_ticks: u16::from_le_bytes(b[13..15].try_into().unwrap()),
            desert: b.get(15) == Some(&1),
            stun: b.get(32).copied().unwrap_or(0).min(44),
            owner: b
                .get(16..32)
                .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
                .filter(|uuid| *uuid != [0; 16]),
        }
    }
    fn read(mobs: Mobs, mob: Entity<'_>) -> Self {
        Self::decode(&mobs.state(mob).unwrap_or_default())
    }
    fn encode(self) -> [u8; 33] {
        let mut b = [0; 33];
        b[..4].copy_from_slice(&self.bask.to_le_bytes());
        b[4..8].copy_from_slice(&self.swim.to_le_bytes());
        b[8] = self.sitting.into();
        b[9] = self.egg.into();
        b[10] = self.courtship;
        b[11] = self.lunge;
        b[12] = self.roll;
        b[13..15].copy_from_slice(&self.held_ticks.to_le_bytes());
        b[15] = self.desert.into();
        b[16..32].copy_from_slice(&self.owner.unwrap_or_default());
        b[32] = self.stun;
        b
    }
    fn save(self, mobs: Mobs, mob: Entity<'_>) {
        mobs.set_state(mob, &self.encode());
    }
    fn bask_tick(&mut self, wet: bool, grounded: bool, target: bool, idle: bool) {
        if self.bask < 0 {
            self.bask += 1;
        }
        self.swim = if wet {
            self.swim.saturating_add(1)
        } else {
            self.swim.saturating_sub(1)
        };
        if !wet && grounded && self.owner.is_none() {
            if !self.sitting && self.bask == 0 && !target && idle {
                self.sitting = true;
                self.bask = 1000 + random(750) as i32;
            }
            if self.sitting && stop_basking(self.bask, target, self.swim) {
                self.sitting = false;
                self.bask = -2000 - random(750) as i32;
            }
            if self.sitting && self.bask > 0 {
                self.bask -= 1;
            }
        }
    }
}

pub(super) fn hatch(world: World<'_>, pos: Pos, state: u32) {
    super::caiman::hatch_reptile(
        world,
        pos,
        state,
        super::pack2::EGG,
        CROCODILE,
        |mobs, mob, owner| {
            State {
                owner,
                sitting: owner.is_some(),
                desert: owner.is_some()
                    && world.in_biome(pos, "#alexsmobs:spawns_desert_crocodiles") == Some(true),
                swim: -1000,
                ..State::default()
            }
            .save(mobs, mob);
            if let Some(owner) = owner {
                mobs.update_native_pet(mob, owner, true);
                mobs.tame_effect(world, mob, true);
            }
        },
    );
}

pub(super) fn owner(mob: Entity<'_>, mobs: Mobs) -> Option<[u8; 16]> {
    State::read(mobs, mob).owner.or_else(|| mobs.pet_owner(mob))
}

fn death_roll_damage(animation_tick: u32) -> bool {
    animation_tick < 40 && animation_tick.is_multiple_of(10)
}
fn stop_basking(timer: i32, has_target: bool, swim_timer: i32) -> bool {
    timer <= 0 || has_target || swim_timer < -1000
}
fn difficulty_allows_target(difficulty: Option<Difficulty>, player: bool) -> bool {
    !player || difficulty != Some(Difficulty::Peaceful)
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt()
}
fn pos(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]
}
fn wet(mob: Entity<'_>) -> bool {
    mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
}
fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}
fn habitat(world: World<'_>, p: Pos) -> bool {
    let (Ok(api), Ok(tags)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut states = [0; 2];
    let below = Pos { y: p.y - 1, ..p };
    world.read(&[p, below], &mut states)
        && api
            .describe_state(states[0])
            .is_some_and(|s| s == "minecraft:air")
        && api.describe_state(states[1]).is_some_and(|s| {
            let id = s.split('[').next().unwrap_or(&s);
            tags.contains("block", "minecraft:sand", id)
                || tags.contains("block", "alexsmobs:crocodile_spawns", id)
        })
}
fn nearest(
    world: World<'_>,
    mob: Entity<'_>,
    radius: f64,
    predicate: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let api = entities::require().ok()?;
    let at = mob.view()?.position;
    api.entities_in(
        world,
        at.map(|x| x - radius),
        at.map(|x| x + radius),
        mob.id(),
    )
    .into_iter()
    .filter_map(|id| {
        api.with_entity(world, id, |other| {
            let p = other.view()?.position;
            (predicate(other) && distance(at, p) <= radius).then_some((id, p))
        })
        .flatten()
    })
    .min_by(|a, b| distance(at, a.1).total_cmp(&distance(at, b.1)))
}
fn valid(mobs: Mobs, mob: Entity<'_>, other: Entity<'_>) -> bool {
    other.is_attackable() == Some(true)
        && other.flags() & entities::ENTITY_ALIVE != 0
        && !matches!(mobs.game_mode(other), Some(1 | 3))
        && !mobs.allied(mob, other)
}
fn seek_water(world: World<'_>, origin: Pos, range: i32, home: Option<Pos>) -> Option<Pos> {
    (0..15).fold(None, |last, _| {
        let x = origin.x + random(range as u64) as i32 - range / 2;
        let z = origin.z + random(range as u64) as i32 - range / 2;
        (origin.y - 4..=origin.y + 3)
            .rev()
            .map(|y| Pos { x, y, z })
            .find(|&p| super::caiman::inside_home(home, p) && water(world, p))
            .or(last)
    })
}
fn seek_egg_site(world: World<'_>, origin: Pos, home: Option<Pos>) -> Option<Pos> {
    for radius in 0_i32..=16 {
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx.abs().max(dz.abs()) != radius {
                    continue;
                }
                for dy in [0, -1, 1, -2, 2] {
                    let p = Pos {
                        x: origin.x + dx,
                        y: origin.y + dy,
                        z: origin.z + dz,
                    };
                    if super::caiman::inside_home(home, p) && habitat(world, p) {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}
pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mob_ai::require()
        .map_err(missing)?
        .replace_goals(reg, CROCODILE)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        CROCODILE,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )
}
pub(super) fn wake(mob: Entity<'_>) {
    if let Ok(mobs) = mobs::require() {
        let mut state = State::read(mobs, mob);
        state.sitting = false;
        state.bask = -2000;
        state.save(mobs, mob);
    }
}
pub(super) fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    let state = State::read(mobs::require().ok()?, mob);
    (state.sitting || state.roll != 0 || state.stun != 0).then_some([0.; 3])
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(tags), Ok(_stacks)) = (
        click.mob,
        click.player,
        mobs::require(),
        tags::require(),
        moddedmc_api::stacks::require(),
    ) else {
        return UseResult::Pass;
    };
    let item = click
        .stack
        .read()
        .and_then(|b| super::pack2_items::item(&b))
        .unwrap_or_default();
    let mut state = State::read(mobs, mob);
    if item == "minecraft:name_tag" {
        return UseResult::Pass;
    }
    if tags.contains("item", "alexsmobs:crocodile_breedables", &item) {
        if state.egg {
            return UseResult::Fail;
        }
        return if mobs.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    if state.owner.is_some() && state.owner == mobs.uuid(player) {
        state.sitting = !state.sitting;
        state.save(mobs, mob);
        return UseResult::Success;
    }
    if mobs.is_breeding_food(mob, &item) || item == "minecraft:bone" {
        UseResult::Fail
    } else {
        UseResult::Pass
    }
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Ok(api), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::read(mobs, mob);
    let now = world.game_time().unwrap_or(0);
    let in_water = wet(mob);
    let at = pos(view.position);
    let adult = mobs.age(mob).is_some_and(|a| a >= 0);
    let difficulty = world.difficulty();
    let owner = s.owner.or_else(|| mobs.pet_owner(mob));
    let home = super::caiman::hatch_home(world, mob);
    let eligible = |entity: Entity<'_>| {
        (owner.is_none() || mobs.uuid(entity) != owner)
            && valid(mobs, mob, entity)
            && difficulty_allows_target(difficulty, entity.registry_id() == "minecraft:player")
    };
    let mut target = ai
        .target(mob)
        .filter(|&id| adult && api.with_entity(world, id, eligible).unwrap_or(false));
    if mobs.is_in_love(mob) == Some(true) || s.egg || (s.sitting && owner.is_some()) {
        target = None;
    } else if adult && target.is_none() {
        target = ai
            .last_hurt_by(mob)
            .filter(|&(_, t)| mob.age().is_some_and(|age| age.saturating_sub(t) < 100))
            .map(|(id, _)| id)
            .filter(|&id| api.with_entity(world, id, eligible).unwrap_or(false));
        if target.is_none()
            && difficulty_allows_target(difficulty, true)
            && random(80) == 0
            && owner.is_none()
        {
            target = nearest(world, mob, 15., |e| {
                e.registry_id() == "minecraft:player" && eligible(e)
            })
            .map(|p| p.0);
        }
        if target.is_none()
            && random(180) == 0
            && owner.is_none()
            && let Ok(tags) = tags::require()
        {
            target = nearest(world, mob, 15., |e| {
                eligible(e)
                    && tags.contains(
                        "entity_type",
                        "alexsmobs:crocodile_targets",
                        mobs.kind(e).unwrap_or(e.registry_id()),
                    )
            })
            .map(|p| p.0);
        }
    }
    if target != ai.target(mob) {
        ai.set_target(world, mob, target);
    }
    let passengers = mobs.passengers(mob);
    s.bask_tick(
        in_water,
        view.on_ground,
        target.is_some(),
        !ai.navigating(mob),
    );
    if s.stun != 0 {
        ai.stop(mob);
        s.stun -= 1;
        if s.lunge != 0 {
            s.lunge = if s.lunge >= 23 { 0 } else { s.lunge + 1 };
        }
    } else if !passengers.is_empty() {
        s.sitting = false;
        s.held_ticks = s.held_ticks.wrapping_add(1);
        for &id in &passengers {
            if s.held_ticks.is_multiple_of(40) {
                ai.attack(world, mob, id, 2.);
            }
        }
        if in_water {
            ai.stop(mob);
            if s.roll == 0 {
                s.roll = 1;
            }
            if let Some(id) = target.filter(|id| passengers.contains(id))
                && death_roll_damage(u32::from(s.roll - 1))
            {
                ai.attack(world, mob, id, 5.);
            }
            s.roll = if s.roll >= 40 { 0 } else { s.roll + 1 };
        } else {
            s.roll = 0;
            if now % 10 == 0
                && let Some(p) = seek_water(world, at, 45, home)
            {
                ai.walk_to(mob, center(p), 1.);
            }
        }
    } else {
        s.roll = 0;
        s.held_ticks = 0;
        if let Some(id) = target {
            api.with_entity(world, id, |other| {
                let Some(v) = other.view() else { return };
                let d = distance(view.position, v.position);
                ai.look_at(mob, v.position);
                if s.lunge == 0 && d < 3.5 {
                    s.lunge = 1;
                }
                if (6..=8).contains(&s.lunge) {
                    let angle = f64::from(view.yaw).to_radians();
                    let (sin, cos) = angle.sin_cos();
                    mob.change(&EntityChange {
                        mask: entities::SET_MOTION,
                        motion: [
                            view.motion[0] - sin * 0.02,
                            view.motion[1],
                            view.motion[2] + cos * 0.02,
                        ],
                        ..Default::default()
                    });
                    let mut source_eye = view.position;
                    source_eye[1] += mob.eye_height().unwrap_or(0.5);
                    let mut target_eye = v.position;
                    target_eye[1] += other.eye_height().unwrap_or(0.5);
                    if d < 3.5
                        && world
                            .raycast(source_eye, target_eye, Some(mob.id()))
                            .is_some_and(|(block, _)| block.is_none())
                    {
                        let damage = mob
                            .attribute_value("minecraft:attack_damage")
                            .unwrap_or(10.);
                        if other.flags() & entities::ENTITY_BLOCKING != 0 {
                            other.player_damage_blocking_item(if damage >= 3. {
                                (damage.floor() as u32).saturating_add(1)
                            } else {
                                0
                            });
                            s.stun = 25 + random(20) as u8;
                            ai.stop(mob);
                        } else {
                            if other.flags() & entities::ENTITY_SNEAKING == 0
                                && mob
                                    .body()
                                    .zip(other.body())
                                    .is_some_and(|(a, b)| b.max[0] - b.min[0] < a.max[0] - a.min[0])
                            {
                                other.start_riding(mob.id(), true);
                            }
                            ai.attack(world, mob, id, damage as f32);
                        }
                        super::desert::mob_sound(world, mob, "alexsmobs:crocodile_bite", 1.);
                    }
                }
                if s.lunge > 0 {
                    s.lunge = if s.lunge >= 23 { 0 } else { s.lunge + 1 };
                }
                if !s.sitting && s.stun == 0 {
                    ai.walk_to(mob, v.position, 1.);
                }
            });
        } else if s.egg {
            s.sitting = false;
            s.bask = -100;
            if now % 20 == 0
                && let Some(p) = seek_egg_site(world, at, home)
            {
                if !in_water && distance(view.position, center(p)) < 2.5 {
                    if let Ok(content) = content::require()
                        && let (Some(air), Some(egg)) = (
                            content.state("minecraft:air"),
                            content.state("alexsmobs:crocodile_egg[eggs=1,hatch=0]"),
                        )
                        && super::replace_block(world, p, air, egg)
                    {
                        s.egg = false;
                        mobs.set_love_ticks(mob, 600);
                        super::desert::mob_sound(
                            world,
                            mob,
                            "minecraft:entity.turtle.lay_egg",
                            0.3,
                        );
                    }
                } else {
                    ai.walk_to(mob, center(p), 1.);
                }
            }
        } else if mobs.is_in_love(mob) == Some(true) {
            s.sitting = false;
            if let Some((id, p)) = nearest(world, mob, 8., |e| {
                mobs.kind(e) == Some(CROCODILE)
                    && mobs.is_in_love(e) == Some(true)
                    && !State::read(mobs, e).egg
            }) {
                ai.walk_to(mob, p, 1.);
                s.courtship = if distance(view.position, p) < 3. {
                    s.courtship.saturating_add(1)
                } else {
                    0
                };
                if s.courtship >= 60 {
                    api.with_entity(world, id, |partner| {
                        if mobs.is_in_love(partner) == Some(true) {
                            mobs.set_love_ticks(partner, 0);
                            mobs.set_love_ticks(mob, 0);
                            mobs.set_age(partner, 6000);
                            mobs.set_age(mob, 6000);
                            s.egg = true;
                            if mobs.boolean_gamerule(world, "minecraft:do_mob_loot") == Some(true) {
                                mobs.award_experience(world, view.position, 1 + random(7) as u32);
                            }
                        }
                    });
                    s.courtship = 0;
                }
            } else {
                s.courtship = 0;
            }
        } else if s.sitting {
            ai.stop(mob);
        } else if !in_water && view.on_ground && s.swim <= -1000 && s.bask <= 0 && random(30) == 0 {
            if let Some(p) = seek_water(world, at, 15, home) {
                ai.walk_to(mob, center(p), 1.);
            }
        } else if in_water && s.swim > 600 && random(30) == 0 {
            for _ in 0..8 {
                let p = Pos {
                    x: at.x + random(23) as i32 - 11,
                    y: at.y,
                    z: at.z + random(23) as i32 - 11,
                };
                if super::caiman::inside_home(home, p)
                    && !water(world, p)
                    && world.block_solid(Pos { y: p.y - 1, ..p }) == Some(true)
                    && ai.walk_to(mob, center(p), 1.)
                {
                    break;
                }
            }
        }
    }
    if let Ok(presentation) = mobs::require_presentation() {
        let pose = if s.stun > 0 {
            "stunned"
        } else if s.roll > 0 {
            "deathroll"
        } else if s.sitting {
            "basking"
        } else if s.lunge > 0 {
            "lunge"
        } else {
            ""
        };
        presentation.set(world, mob, pose, if s.desert { "desert" } else { "" });
    }
    s.save(mobs, mob);
    if let Some(owner) = s.owner {
        mobs.update_native_pet(mob, owner, s.sitting);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn peaceful_blocks_player_attacks_but_not_animal_targets() {
        assert!(!difficulty_allows_target(Some(Difficulty::Peaceful), true));
        assert!(difficulty_allows_target(Some(Difficulty::Peaceful), false));
        assert!(difficulty_allows_target(Some(Difficulty::Normal), true));
    }
    #[test]
    fn roll_hits_at_source_intervals() {
        let hits: Vec<_> = (0..=40).filter(|&tick| death_roll_damage(tick)).collect();
        assert_eq!(hits, [0, 10, 20, 30]);
    }
    #[test]
    fn basking_interruptions_and_water_timer() {
        assert!(!stop_basking(1, false, -1000));
        assert!(stop_basking(0, false, 0));
        assert!(stop_basking(100, true, 0));
        assert!(stop_basking(100, false, -1001));
        let mut s = State {
            bask: 100,
            swim: 20,
            sitting: true,
            ..State::default()
        };
        s.bask_tick(false, true, true, false);
        assert!(!s.sitting);
        s.bask_tick(true, false, false, false);
        assert_eq!(s.swim, 20);
    }
    #[test]
    fn saved_egg_and_roll_survive_roundtrip() {
        let s = State {
            egg: true,
            roll: 12,
            stun: 33,
            swim: -800,
            ..State::default()
        };
        let decoded = State::decode(&s.encode());
        assert!(decoded.egg);
        assert_eq!(decoded.roll, 12);
        assert_eq!(decoded.stun, 33);
        assert_eq!(State::decode(&s.encode()[..32]).stun, 0);
        assert_eq!(decoded.swim, -800);
    }

    #[test]
    fn hatch_owner_and_biome_variant_survive_reload() {
        let state = State {
            sitting: true,
            desert: true,
            owner: Some([4; 16]),
            ..State::default()
        };
        let saved = state.encode();
        let restored = State::decode(&saved);
        assert!(restored.sitting && restored.desert);
        assert_eq!(restored.owner, Some([4; 16]));
        let legacy = State::decode(&saved[..15]);
        assert!(legacy.sitting && !legacy.desert);
        assert_eq!(legacy.owner, None);
    }
}
