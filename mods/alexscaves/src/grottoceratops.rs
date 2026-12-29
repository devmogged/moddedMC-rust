//! Ordinary released Grottoceratops forage and herd defence (Alex's Caves 2.0.2).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, EntityBody, UPDATE_ALL, goal_control, native_target_predicate},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE, SOUND_NEUTRAL},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    equipment,
    mob_ai::{self, Goal, MobAiExtension, StatefulGoal},
    mobs::{self, MobsExtension},
    tags,
};

use crate::{
    CONTENT, dinosaur_breeding::offsets, mob_catalog::logical_entity_id,
    primordial_flora::FIDDLEHEAD,
};

pub(crate) const ID: &str = "alexscaves:grottoceratops";
const FOOD_BLOCKS: &str = "alexscaves:grottoceratops_food_blocks";
const FERN: &str = "alexscaves:curly_fern";
const GRAZE: &str = "alexscaves:grottoceratops_graze";
const ATTACK: &str = "alexscaves:grottoceratops_attack";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CompareTransition)?;
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::CollisionBox,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::WorldRandom,
    ] {
        entities.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::NavigationQueries)?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    mob_ai::require_goal_control()?;
    mob_ai::require_stateful_goals()?;
    mobs::require_lifecycle()?;
    let mobs = mobs::require()?;
    for extension in [
        MobsExtension::Taming,
        MobsExtension::PetsSeats,
        MobsExtension::EffectProjectiles,
    ] {
        mobs.require_extension(extension)?;
    }
    equipment::require()?.require_living_hands()?;
    effects::require()?.require_entity_sound()?;
    tags::require()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    goals.add::<Revenge>(
        reg,
        &Goal {
            kind: ID,
            key: 0xca64_f390_44c7_dba1,
            priority: 1,
            controls: goal_control::TARGET,
        },
    )?;
    goals.add::<Defend>(
        reg,
        &Goal {
            kind: ID,
            key: 0x67c0_9e43_554c_a057,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    goals.add::<Graze>(
        reg,
        &Goal {
            kind: ID,
            key: 0x3419_882a_d02d_cbb4,
            priority: 5,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )
}

pub(crate) fn tick(mob: Entity<'_>) {
    if mob.age().is_some_and(|age| age % 100 == 0)
        && let Ok(mobs) = mobs::require()
        && mobs
            .health(mob)
            .is_some_and(|(health, max)| health > 0. && health < max)
    {
        mobs.heal(mob, 2.);
    }
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn width(body: EntityBody) -> f64 {
    body.max[0] - body.min[0]
}

fn sound(world: World<'_>, mob: Entity<'_>, id: &str, category: u8) {
    if let Ok(fx) = effects::require() {
        fx.play_entity_sound(world, mob.id(), id, category, 1., 1.);
    }
}

fn admissible(mob: Entity<'_>, victim: Entity<'_>) -> bool {
    mob.id() != victim.id()
        && victim.flags() & ENTITY_ALIVE != 0
        && logical_entity_id(victim) != ID
        && mob_ai::require_goal_control().is_ok_and(|goals| {
            goals.target_predicates(mob, victim.id()) & native_target_predicate::CAN_ATTACK != 0
        })
}

fn target_valid(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    let (Ok(es), Some(origin), Some(range)) = (
        entities::require(),
        mob.view(),
        mob.attribute_value("minecraft:follow_range"),
    ) else {
        return false;
    };
    es.with_entity(world, id, |v| {
        admissible(mob, v)
            && v.view()
                .is_some_and(|p| dist(origin.position, p.position) <= range)
    }) == Some(true)
}

#[derive(Default)]
struct Revenge {
    attacker: Option<i32>,
    last_hurt: Option<i32>,
    saw_at: i32,
    alert: bool,
}

impl StatefulGoal for Revenge {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(ai), Ok(mobs), Ok(es)) = (mob_ai::require(), mobs::require(), entities::require())
        else {
            return false;
        };
        self.alert = false;
        if let Some((id, timestamp)) = ai.last_hurt_by(mob)
            && self.last_hurt != Some(timestamp)
        {
            self.last_hurt = Some(timestamp);
            if target_valid(world, mob, id)
                && es.with_entity(world, id, |victim| {
                    logical_entity_id(victim) != "minecraft:player"
                        || mobs.boolean_gamerule(world, "minecraft:universal_anger") == Some(false)
                }) == Some(true)
            {
                self.attacker = Some(id);
                self.alert = true;
                return true;
            }
        }
        // Herd alerts set a native target for a second logical Grottoceratops. Tracking
        // that target must not recursively re-alert the room or wake other Ravager kinds.
        self.attacker = ai.target(mob).filter(|id| target_valid(world, mob, *id));
        self.attacker.is_some()
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(origin), Some(range), Ok(ai), Ok(es)) = (
            self.attacker,
            mob.view(),
            mob.attribute_value("minecraft:follow_range"),
            mob_ai::require(),
            entities::require(),
        ) else {
            return;
        };
        self.saw_at = mob.age().unwrap_or_default();
        ai.set_target(world, mob, Some(id));
        if !self.alert || ai.target(mob) != Some(id) {
            return;
        }
        let [x, y, z] = origin.position;
        for other in es.entities_matching(
            world,
            [x - range, y - 10., z - range],
            [x + range + 1., y + 11., z + range + 1.],
            mob.id(),
            moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
        ) {
            es.with_entity(world, other, |ally| {
                if logical_entity_id(ally) == ID
                    && ally.flags() & ENTITY_ALIVE != 0
                    && ai.target(ally).is_none()
                    && es.with_entity(world, id, |victim| admissible(ally, victim)) == Some(true)
                {
                    ai.set_target(world, ally, Some(id));
                }
            });
        }
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(id), Some(now), Ok(ai), Ok(es)) = (
            self.attacker,
            mob.age(),
            mob_ai::require(),
            entities::require(),
        ) else {
            return false;
        };
        if ai.target(mob) != Some(id) || !target_valid(world, mob, id) {
            return false;
        }
        if es.with_entity(world, id, |v| ai.can_see(mob, v)) == Some(true) {
            self.saw_at = now;
        }
        now.saturating_sub(self.saw_at) <= 300
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require()
            && self.attacker.is_some()
            && ai.target(mob) == self.attacker
        {
            ai.set_target(world, mob, None);
        }
        self.attacker = None;
        self.alert = false;
    }
}

#[derive(Clone, Copy)]
enum Strike {
    Ram,
    Tail,
}

impl Strike {
    fn scale(self) -> f32 {
        match self {
            Self::Ram => 1.,
            Self::Tail => 1.5,
        }
    }

    fn active(frame: u8) -> bool {
        (11..=12).contains(&frame)
    }
}

#[derive(Default)]
struct Defend {
    attack: Option<(Strike, u8)>,
}

impl StatefulGoal for Defend {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require()
            .ok()
            .and_then(|ai| ai.target(mob))
            .is_some_and(|id| target_valid(world, mob, id))
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.attack = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Ok(es), Some(origin), Some(body)) = (
            mob_ai::require(),
            entities::require(),
            mob.view(),
            mob.body(),
        ) else {
            return;
        };
        let Some(id) = ai.target(mob) else { return };
        es.with_entity(world, id, |victim| {
            let (Some(p), Some(b)) = (victim.view(), victim.body()) else {
                return;
            };
            if !admissible(mob, victim) {
                return;
            }
            let distance = dist(origin.position, p.position);
            let widths = width(body) + width(b);
            if self.attack.is_none() && distance < widths + 3. {
                self.attack = match world.random_int(2) {
                    Some(0) => Some((Strike::Ram, 0)),
                    Some(1) => {
                        // Both original tail sides share every server damage and range value.
                        let _side = world.random_int(2);
                        Some((Strike::Tail, 0))
                    }
                    _ => None,
                };
            }
            match self.attack {
                Some((strike, frame)) if Strike::active(frame) => {
                    if distance < widths + 1. && ai.can_see(mob, victim) {
                        sound(world, mob, ATTACK, SOUND_HOSTILE);
                        let scale = strike.scale();
                        if let Some(damage) = mob.attribute_value("minecraft:attack_damage") {
                            ai.attack(world, mob, id, damage as f32 * scale);
                        }
                        if let Ok(mobs) = mobs::require() {
                            mobs.projectile_knockback(
                                victim,
                                0.8 + 0.5 * f64::from(scale),
                                [
                                    p.position[0] - origin.position[0],
                                    p.position[2] - origin.position[2],
                                ],
                                None,
                            );
                        }
                    }
                }
                Some((Strike::Tail, _)) => {
                    ai.stop(mob);
                }
                _ => {
                    let [x, y, z] = p.position;
                    ai.look_at(mob, [x, y + victim.eye_height().unwrap_or(1.), z]);
                    ai.walk_to(mob, p.position, 1.35);
                }
            }
            self.attack = self
                .attack
                .and_then(|(strike, frame)| (frame < 19).then_some((strike, frame + 1)));
        });
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}

fn food_state(state: u32) -> Option<bool> {
    let content = CONTENT.get()?;
    let description = content.describe_state(state)?;
    let id = description.split('[').next()?;
    // The release food tag itself includes Curly Fern, including the general tag
    // path after the Java special case for its lower state.
    tags::require()
        .ok()?
        .contains("block", FOOD_BLOCKS, id)
        .then_some(id == FERN)
}

fn plant(world: World<'_>, at: Pos) -> Option<(u32, bool)> {
    let state = world.block_state(at)?;
    Some((state, food_state(state)?))
}

fn find_plant(world: World<'_>, position: [f64; 3]) -> Option<Pos> {
    let [x, y, z] = position.map(|v| v.floor() as i32);
    // A sweep reads live blocks and tags but decodes each encountered state once.
    let mut food = std::collections::HashMap::new();
    for dy in offsets(6) {
        for radius in 0..16 {
            for dx in offsets(radius) {
                for dz in offsets(radius).filter(|dz| dx.abs() == radius || dz.abs() == radius) {
                    let at = Pos {
                        x: x + dx,
                        y: y + dy,
                        z: z + dz,
                    };
                    if let Some(state) = world.block_state(at)
                        && *food
                            .entry(state)
                            .or_insert_with(|| food_state(state).is_some())
                    {
                        return Some(at);
                    }
                }
            }
        }
    }
    None
}

fn empty_main(mob: Entity<'_>) -> bool {
    equipment::require().is_ok_and(|kit| kit.living_held_item(mob, true).is_none())
}

#[derive(Default)]
struct Graze {
    target: Option<Pos>,
    next_search: i32,
    travel_until: i32,
    replan_at: i32,
    jaw: Option<u8>,
    ate: bool,
}

impl StatefulGoal for Graze {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(origin)) = (mob.age(), mob.view()) else {
            return false;
        };
        if now < self.next_search || !empty_main(mob) {
            return false;
        }
        // MoveToBlockGoal's reducedTickDelay halves its Java 200..399 search ticks.
        self.next_search =
            now.saturating_add((201 + world.random_int(200).unwrap_or_default()) / 2);
        self.target = find_plant(world, origin.position);
        self.target.is_some()
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.travel_until = mob.age().unwrap_or_default().saturating_add(1_200);
        self.replan_at = 0;
        self.jaw = None;
        self.ate = false;
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let Some(target) = self.target else {
            return false;
        };
        let chewing = self.jaw.is_some_and(|frame| frame <= 60);
        chewing && self.ate
            || (mob.age().is_some_and(|age| age <= self.travel_until)
                && empty_main(mob)
                && plant(world, target).is_some())
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        self.jaw = None;
        self.ate = false;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(target), Some(view), Some(body), Some(now), Ok(ai), Some(content)) = (
            self.target,
            mob.view(),
            mob.body(),
            mob.age(),
            mob_ai::require(),
            CONTENT.get(),
        ) else {
            return;
        };
        let position = center(target);
        let settled = dist(view.position, position) <= width(body) + 1.;
        if self.jaw.is_none() && !settled {
            ai.look_at(mob, position);
            if now >= self.replan_at {
                ai.walk_to(mob, position, 1.);
                self.replan_at = now.saturating_add(40);
            }
            return;
        }
        if !settled && !self.ate {
            self.jaw = None;
            return;
        }
        ai.stop(mob);
        ai.look_at(mob, position);
        let frame = self.jaw.unwrap_or(0);
        if frame == 10 {
            sound(world, mob, GRAZE, SOUND_NEUTRAL);
        }
        if frame > 15
            && !self.ate
            && let Some((state, fern)) = plant(world, target)
            && let Some(next) = content.state(if fern { FIDDLEHEAD } else { "minecraft:air" })
        {
            self.ate = world.compare_transition(
                BlockUpdate {
                    position: target,
                    state: next,
                    flags: UPDATE_ALL,
                },
                state,
                Some(("minecraft:block_destroy", position, Some(mob.id()))),
            );
        }
        if frame == 60 {
            if self.ate
                && let Ok(mobs) = mobs::require()
            {
                mobs.heal(mob, 5.);
            }
            self.target = None;
        }
        self.jaw = Some(frame + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ram_and_tail_share_strike_frames_but_not_damage() {
        for frame in 0..20 {
            assert_eq!(Strike::active(frame), frame == 11 || frame == 12);
        }
        assert_eq!(Strike::Ram.scale(), 1.);
        assert_eq!(Strike::Tail.scale(), 1.5);
    }
}
