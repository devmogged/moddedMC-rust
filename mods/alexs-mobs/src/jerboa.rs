//! Jerboa (Alex's Mobs 1.22.9).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment,
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const JERBOA: &str = "alexsmobs:jerboa";
pub(super) const BIOMES: &[&str] = &[
    "minecraft:desert",
    "terralith:ancient_sands",
    "terralith:desert_canyon",
    "terralith:desert_oasis",
    "terralith:desert_spires",
    "terralith:sandstone_valley",
    "terralith:red_oasis",
];
const SOUNDS: [&str; 3] = [
    "alexsmobs:jerboa_idle",
    "alexsmobs:jerboa_hurt",
    "alexsmobs:jerboa_hurt",
];
const LOOT: &str = "alexsmobs:entities/jerboa";
const BREED: &str = "alexsmobs:jerboa_breedables";
const SEEDS: &str = "alexsmobs:jerboa_begs_for";
const FLEET: &str = "alexsmobs:fleet_footed";
const GEOMETRY: [f32; 3] = [0.5, 0.5, 0.425];
pub const BEG: u64 = 659911;
pub const AVOID_PLAYER: u64 = 659912;
pub const AVOID_CAT: u64 = 659913;
pub const AVOID_OCELOT: u64 = 659914;
pub const AVOID_SNAKE: u64 = 659915;
pub const WANDER: u64 = 659916;
#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct State {
    befriended: bool,
    sleeping: bool,
    begging: bool,
    cooldown: u8,
}
impl State {
    fn can_beg(&mut self, in_love: bool, continuing: bool, empty_hand: bool) -> bool {
        if continuing && !empty_hand {
            return false;
        }
        if self.cooldown > 0 {
            self.cooldown -= 1;
            return false;
        }
        !in_love
    }
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(self, mob: Entity<'_>) {
        if let (Ok(m), Ok(bytes)) = (mobs::require(), serde_json::to_vec(&self)) {
            m.set_state(mob, &bytes);
        }
    }
    fn sleep_tick(&mut self, day: bool, hurt: bool, age: i32, roll: u64) {
        if day && !hurt && !self.begging {
            if age % 10 == 0 && roll == 0 {
                self.sleeping = true;
            }
        } else {
            self.sleeping = false;
        }
    }
}
fn food(id: &str) -> bool {
    super::pack2_items::tagged(BREED, id)
}
fn seeds(id: &str) -> bool {
    super::pack2_items::tagged(SEEDS, id)
}
// JerboaAIBeg.java:44–46 uses Forge's general seeds tag, while
// EntityJerboa.java:221–232 uses JERBOA_BEGS_FOR for interactions.
fn beg_food(id: &str, tagged: impl Fn(&str, &str) -> bool) -> bool {
    tagged(BREED, id) || tagged("forge:seeds", id) || tagged("c:seeds", id)
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let goals = mob_ai::require_goal_control().ok()?;
    let (id, pos) = super::pack2_items::nearest(world, mob, 32., |e| {
        e.registry_id() == "minecraft:player"
            && mobs::require().ok().and_then(|m| m.game_mode(e)) != Some(3)
            && e.flags() & entities::ENTITY_ALIVE != 0
            && goals.target_predicates(mob, e.id()) & mob_ai::native_target_predicate::LINE_OF_SIGHT
                != 0
    })?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| {
                    e.player_inventory_item(slot)
                        .is_some_and(|id| beg_food(&id, super::pack2_items::tagged))
                })
        })
        .unwrap_or(false)
        .then_some((id, pos))
}
fn avoided(key: u64, befriended: bool) -> Option<(&'static str, f64)> {
    match key {
        AVOID_PLAYER if !befriended => Some(("minecraft:player", 5.)),
        AVOID_CAT => Some(("minecraft:cat", 9.)),
        AVOID_OCELOT => Some(("minecraft:ocelot", 9.)),
        AVOID_SNAKE => Some(("alexsmobs:rattlesnake", 9.)),
        _ => None,
    }
}
fn avoidance_speed(distance: f64) -> f64 {
    if distance < 7. { 1. } else { 1.3 }
}
// AvoidEntityGoal uses a combat targeting predicate, including sight.
fn visible_threat(flags: u32) -> bool {
    use mob_ai::native_target_predicate as predicate;
    let required = predicate::CAN_ATTACK | predicate::LINE_OF_SIGHT;
    flags & required == required
}
pub fn owns(key: u64) -> bool {
    matches!(
        key,
        BEG | AVOID_PLAYER | AVOID_CAT | AVOID_OCELOT | AVOID_SNAKE | WANDER
    )
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(m), Some(v)) = (mob_ai::require(), mobs::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == BEG {
            s.begging = false;
            s.cooldown = 100;
            s.save(mob);
        }
        return false;
    }
    if key == BEG {
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            let ready = s.can_beg(
                m.is_in_love(mob) == Some(true),
                phase == goal_phase::CONTINUE,
                equipment::require().is_ok_and(|eq| eq.living_held_item(mob, true).is_none()),
            );
            s.save(mob);
            if !ready {
                return false;
            }
        }
        let Some((_, at)) = tempting(world, mob) else {
            return false;
        };
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => true,
            goal_phase::TICK => {
                ai.look_at(mob, at);
                if super::pack2_items::distance(v.position, at).powi(2) < 12. {
                    ai.stop(mob);
                    s.begging = true;
                    s.sleeping = false;
                    s.save(mob);
                } else {
                    ai.walk_to(mob, at, 1.);
                }
                false
            }
            _ => false,
        };
    }
    if s.sleeping {
        return false;
    }
    if key == WANDER {
        return match phase {
            goal_phase::CAN_START => super::random(20) == 0,
            goal_phase::CONTINUE => ai.navigating(mob),
            goal_phase::START => {
                for _ in 0..10 {
                    let at = [
                        v.position[0] + super::random(21) as f64 - 10.,
                        v.position[1] + super::random(15) as f64 - 7.,
                        v.position[2] + super::random(21) as f64 - 10.,
                    ];
                    if ai.walk_to(mob, at, 1.) {
                        break;
                    }
                }
                false
            }
            _ => false,
        };
    }
    let Some((kind, range)) = avoided(key, s.befriended) else {
        return false;
    };
    let Ok(goals) = mob_ai::require_goal_control() else {
        return false;
    };
    let threat = super::pack2_items::nearest(world, mob, range, |e| {
        m.kind(e).unwrap_or(e.registry_id()) == kind
            && e.flags() & entities::ENTITY_ALIVE != 0
            && (kind != "minecraft:player"
                || m.game_mode(e) == Some(0)
                || m.game_mode(e) == Some(2))
            && visible_threat(goals.target_predicates(mob, e.id()))
    });
    match phase {
        goal_phase::CAN_START => threat.is_some(),
        goal_phase::CONTINUE => ai.navigating(mob),
        goal_phase::START | goal_phase::TICK => {
            if let Some((_, at)) = threat {
                let dx = v.position[0] - at[0];
                let dz = v.position[2] - at[2];
                let length = dx.hypot(dz);
                if length > 0.001 {
                    let speed = avoidance_speed(super::pack2_items::distance(v.position, at));
                    for offset in [0., 3., -3.] {
                        let target = [
                            v.position[0] + (dx * 16. - dz * offset) / length,
                            v.position[1],
                            v.position[2] + (dz * 16. + dx * offset) / length,
                        ];
                        if ai.walk_to(mob, target, speed) {
                            break;
                        }
                    }
                }
            }
            false
        }
        _ => false,
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let Ok(ai) = mob_ai::require() else {
        return;
    };
    let age = mob.age().unwrap_or(0);
    if age == 1
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::ESCAPE_DANGER, 7, 1.1, ""),
            (native::LOOK_AT_ENTITY, 9, 10., "minecraft:player"),
            (native::LOOK_AROUND, 10, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    let old = s;
    // Only sleeping and friendship are saved by EntityJerboa.
    if age == 1 {
        s.begging = false;
        s.cooldown = 0;
    }
    let day = world.day_time().is_some_and(|t| !t.fixed_time)
        && world.sky_darken().is_some_and(|dark| dark < 4);
    s.sleep_tick(
        day,
        ai.last_hurt_by(mob).is_some(),
        age,
        if age % 10 == 0 { super::random(750) } else { 1 },
    );
    if s.sleeping {
        ai.stop(mob);
    }
    if let Ok(p) = mobs::require_presentation() {
        let pose = if s.sleeping {
            "sleeping"
        } else if s.begging {
            "begging"
        } else if mob.view().is_some_and(|v| !v.on_ground) {
            "jumping"
        } else {
            ""
        };
        p.set(world, mob, pose, "");
    }
    if s != old {
        s.save(mob);
    }
}
pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    State::load(mob).sleeping.then_some([0.; 3])
}
fn bred(_: World<'_>, _: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    State {
        befriended: true,
        ..State::default()
    }
    .save(baby);
    if let Ok(m) = mobs::require() {
        m.make_persistent(baby);
    }
}
pub fn hurt(world: World<'_>, mob: Entity<'_>) {
    let mut s = State::load(mob);
    if s.sleeping {
        s.sleeping = false;
        s.save(mob);
    }
    if let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require())
        && let Some((attacker, _)) = ai.damage_source()
        && attacker >= 0
    {
        es.with_entity(world, attacker, |e| {
            e.remove_effect(FLEET);
            clear_fleet(e);
        });
    }
}
const SPEED_ATTRIBUTE: &str = "minecraft:movement_speed";
const FLEET_MODIFIER: &str = "alexsmobs:fleet_footed_sprint_jump";
const FLEET_DATA: &str = "alexsmobs:fleet_footed_linger";
#[derive(serde::Serialize, serde::Deserialize)]
struct FleetLinger {
    ticks: i32,
}
fn fleet_linger(previous: i32, duration: i32, sprinting: bool, grounded: bool) -> i32 {
    if duration <= 1 {
        0
    } else if duration > 2 && sprinting && !grounded {
        5
    } else {
        (previous - 1).max(0)
    }
}
fn clear_fleet(e: Entity<'_>) {
    if let Ok(modifiers) = mobs::require_attribute_modifiers() {
        modifiers.remove(e, SPEED_ATTRIBUTE, FLEET_MODIFIER);
    }
    e.set_data(FLEET_DATA, &[]);
}
fn fleet_effect(_: World<'_>, _: Entity<'_>, _: effects::EffectInstance) -> bool {
    true
}
// The Java effect only comes from a player interaction. Tick the player's
// modifier here so milk, death and other early removal also clear it.
pub fn tick_fleet(world: World<'_>) {
    let (Ok(es), Ok(fx), Ok(modifiers)) = (
        entities::require(),
        effects::require(),
        mobs::require_attribute_modifiers(),
    ) else {
        return;
    };
    for id in es.players(world) {
        es.with_entity(world, id, |e| {
            let previous = e
                .data(FLEET_DATA)
                .and_then(|bytes| fastnbt::from_bytes::<FleetLinger>(&bytes).ok())
                .map_or(0, |s| s.ticks.clamp(0, 5));
            let Some(effect) = fx.effect_instance(e, FLEET) else {
                if previous > 0 {
                    clear_fleet(e);
                }
                return;
            };
            let Some(view) = e.view() else {
                return;
            };
            let sprint = e
                .player_activity()
                .is_some_and(|activity| activity.sprinting);
            let next = fleet_linger(previous, effect.duration, sprint, view.on_ground);
            if next > 0 {
                modifiers.set(
                    e,
                    SPEED_ATTRIBUTE,
                    FLEET_MODIFIER,
                    0.2_f32 as f64,
                    mobs::AttributeOperation::AddValue,
                    false,
                );
            } else if previous > 0 {
                clear_fleet(e);
            }
            if next > 0
                && previous != next
                && let Ok(bytes) = fastnbt::to_bytes(&FleetLinger { ticks: next })
            {
                e.set_data(FLEET_DATA, &bytes);
            }
        });
    }
}
#[derive(Debug, PartialEq, Eq)]
enum Feed {
    Friend,
    Breed,
    Gift,
    Pass,
}
fn feeding(befriended: bool, hurt: bool, food: bool, seeds: bool) -> Feed {
    if (food || seeds) && (!befriended || hurt) {
        Feed::Friend
    } else if food {
        Feed::Breed
    } else if seeds {
        Feed::Gift
    } else {
        Feed::Pass
    }
}
// EntityJerboa.java:236–243 samples particle positions across the body,
// with Y in the upper half, and uses an inclusive Java nextFloat roll.
fn gift_particle_origin(position: [f64; 3], sample: [f64; 3]) -> [f64; 3] {
    let width = f64::from(GEOMETRY[0]);
    let height = f64::from(GEOMETRY[1]);
    [
        position[0] + (sample[0] - 0.5) * width,
        position[1] + (0.5 + sample[1] * 0.5) * height,
        position[2] + (sample[2] - 0.5) * width,
    ]
}
const FLOAT_ROLLS: u64 = 1 << 24;
fn gift_grants_fleet(roll: u64) -> bool {
    (roll as f32 / FLOAT_ROLLS as f32) <= 0.3_f32
}
// EntityJerboa.java:236 rolls the loop bound anew for every condition check.
fn emit_gift_particles(mut roll: impl FnMut() -> u64, mut emit: impl FnMut()) {
    let mut count = 0;
    while count < 6 + roll() {
        emit();
        count += 1;
    }
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(id)) = (
        click.mob,
        click.player,
        mobs::require(),
        click
            .stack
            .read()
            .and_then(|b| super::pack2_items::item(&b)),
    ) else {
        return UseResult::Pass;
    };
    if click.stack.count() == 0 {
        return UseResult::Pass;
    }
    let mut state = State::load(mob);
    match feeding(
        state.befriended,
        m.health(mob).is_some_and(|(h, max)| h < max),
        food(&id),
        seeds(&id),
    ) {
        Feed::Friend => {
            if !click.creative {
                click.stack.shrink(1);
            }
            state.befriended = true;
            state.save(mob);
            m.make_persistent(mob);
            m.heal(mob, 4.);
            UseResult::Success
        }
        Feed::Breed if m.feed_breeding(mob, player, &mut click.stack) => UseResult::Success,
        Feed::Gift => {
            state.sleeping = false;
            state.save(mob);
            if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
                fx.emit_game_event(
                    click.world,
                    "minecraft:entity_interact",
                    v.position,
                    Some(mob.id()),
                );
                fx.play_entity_sound(
                    click.world,
                    mob.id(),
                    "minecraft:entity.parrot.eat",
                    7,
                    1.,
                    1.,
                );
                emit_gift_particles(
                    || super::random(3),
                    || {
                        let sample = std::array::from_fn(|_| {
                            super::random(FLOAT_ROLLS) as f64 / FLOAT_ROLLS as f64
                        });
                        fx.particles_with_options(
                            click.world,
                            "minecraft:item",
                            gift_particle_origin(v.position, sample),
                            [0.; 3],
                            0.02,
                            1,
                            effects::ParticleOption::Item(&id),
                            None,
                        );
                    },
                );
            }
            if gift_grants_fleet(super::random(FLOAT_ROLLS)) {
                player.add_effect(FLEET, 12000, 0, false, true);
            }
            // The release's gift interaction intentionally does not consume the seed.
            UseResult::Success
        }
        _ => UseResult::Pass,
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let world = content::require()?;
    world.require_extension(WorldExtension::Surface)?;
    world.require_extension(WorldExtension::SkyLight)?;
    world.require_extension(WorldExtension::Survival)?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_entity_sound()?;
    effects::require()?.require_particle_options()?;
    effects::require()?.require_custom_effects()?;
    effects::require()?.require_game_events()?;
    equipment::require()?.require_living_hands()?;
    mobs::require_attribute_modifiers()?;
    mobs::require()?.require_extension(mobs::MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(mobs::MobsExtension::OffspringInitialization)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    entities::require()?.require_extension(EntitiesExtension::DamageAccepted)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    entities::require()?.require_extension(EntitiesExtension::MobGeometry)?;
    entities::require()?.require_extension(EntitiesExtension::Players)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerActivity)?;
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::Combat)?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::DamageSource)?;
    mob_ai::require_goal_control()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    moddedmc_api::tags::require()?;
    mobs::require_loot()?.require_select_default()
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    // shortcut: rabbit supplies hopping; exact custom move/jump controllers need host support.
    mobs.add_mob(
        reg,
        &Mob {
            id: JERBOA,
            carrier: "minecraft:rabbit",
            attributes: &[
                ("minecraft:max_health", 4.0),
                ("minecraft:movement_speed", 0.45_f32 as f64),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, JERBOA, GEOMETRY, false, "")?;
    for biome in BIOMES {
        mobs.add_spawn(
            reg,
            &Spawn {
                kind: JERBOA,
                biomes: biome,
                category: SpawnCategory::Ambient,
                weight: 12,
                min_count: 1,
                max_count: 3,
                location: SpawnLocation::OnGround,
                carrier_rules: false,
            },
            super::spawn_rule,
        )?;
    }
    effects::require()
        .map_err(missing)?
        .mob_sounds(reg, JERBOA, SOUNDS[0], SOUNDS[1], SOUNDS[2], "")?;
    effects::require()
        .map_err(missing)?
        .register_custom_effect(
            reg,
            FLEET,
            effects::EffectCategory::Beneficial,
            0x685441,
            &[],
            fleet_effect,
        )?;
    mobs.on_death(reg, JERBOA, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, JERBOA, super::pack2::use_mob)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, JERBOA)?;
    for (key, priority, controls) in [
        (BEG, 1, goal_control::MOVE | goal_control::LOOK),
        (AVOID_PLAYER, 3, goal_control::MOVE),
        (AVOID_CAT, 4, goal_control::MOVE),
        (AVOID_OCELOT, 5, goal_control::MOVE),
        (AVOID_SNAKE, 6, goal_control::MOVE),
        (WANDER, 8, goal_control::MOVE),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: JERBOA,
                key,
                priority,
                controls,
            },
        )?;
    }
    mobs.add_breeding_goal(reg, JERBOA, 2, 1.)?;
    mobs.on_bred(reg, JERBOA, bred)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        JERBOA,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    entities::require()
        .map_err(missing)?
        .on_damage_accepted(reg, JERBOA, super::hurt)?;
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, JERBOA, super::hurt_veto)
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, LOOT);
    }
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let above = Pos {
        y: check.position.y + 1,
        ..check.position
    };
    // EntityJerboa.canJerboaSpawn requires sky visibility and raw light <= 4;
    // AMConfig.jerboaSpawnRolls defaults to 2.
    world.can_see_sky(above)
        && world
            .sky_darken()
            .and_then(|dark| world.raw_brightness(check.position, dark))
            .is_some_and(|light| light <= 4)
        && super::random(2) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn begging_continuation_requires_empty_hand_and_respects_delay() {
        let mut s = State {
            cooldown: 2,
            ..Default::default()
        };
        assert!(!s.can_beg(false, true, false));
        assert_eq!(s.cooldown, 2);
        assert!(!s.can_beg(false, false, false));
        assert!(!s.can_beg(false, true, true));
        assert!(!s.can_beg(true, false, true));
        assert!(s.can_beg(false, false, false));
        assert!(!s.can_beg(false, true, false));
        assert!(s.can_beg(false, true, true));
    }
    #[test]
    fn fleet_footed_adds_five_tick_linger_after_sprint_jump() {
        assert_eq!(fleet_linger(0, 12000, true, false), 5);
        assert_eq!(fleet_linger(0, 12000, true, true), 0);
        assert_eq!(fleet_linger(0, 12000, false, false), 0);
        for previous in 1..=5 {
            assert_eq!(fleet_linger(previous, 100, false, true), previous - 1);
        }
        assert_eq!(fleet_linger(5, 1, true, false), 0);
    }
    #[test]
    fn sleep_only_begins_on_tenth_tick_and_wakes_when_disturbed() {
        let mut s = State::default();
        s.sleep_tick(true, false, 9, 0);
        assert!(!s.sleeping);
        s.sleep_tick(true, false, 10, 1);
        assert!(!s.sleeping);
        s.sleep_tick(true, false, 20, 0);
        assert!(s.sleeping);
        s.begging = true;
        s.sleep_tick(true, false, 21, 0);
        assert!(!s.sleeping);
        s.begging = false;
        s.sleep_tick(true, false, 30, 0);
        s.sleep_tick(false, false, 31, 0);
        assert!(!s.sleeping);
        s.sleep_tick(true, false, 40, 0);
        s.sleep_tick(true, true, 41, 0);
        assert!(!s.sleeping);
    }
    #[test]
    fn friendship_only_disables_player_avoidance() {
        assert_eq!(avoided(AVOID_PLAYER, false), Some(("minecraft:player", 5.)));
        assert_eq!(avoided(AVOID_PLAYER, true), None);
        assert_eq!(avoided(AVOID_CAT, true), Some(("minecraft:cat", 9.)));
        assert_eq!(avoided(AVOID_OCELOT, true), Some(("minecraft:ocelot", 9.)));
        assert_eq!(
            avoided(AVOID_SNAKE, true),
            Some(("alexsmobs:rattlesnake", 9.))
        );
        assert!((avoidance_speed(6.9) - 1.).abs() < 1e-9);
        assert!((avoidance_speed(7.) - 1.3).abs() < 1e-9);
    }
    #[test]
    fn avoidance_requires_a_visible_attackable_threat() {
        use mob_ai::native_target_predicate as predicate;
        assert!(!visible_threat(0));
        assert!(!visible_threat(predicate::CAN_ATTACK));
        assert!(!visible_threat(predicate::LINE_OF_SIGHT));
        assert!(visible_threat(
            predicate::CAN_ATTACK | predicate::LINE_OF_SIGHT | predicate::VALID
        ));
    }
    #[test]
    fn friendship_and_healing_precede_breeding_and_seed_gifts() {
        assert_eq!(feeding(false, false, true, false), Feed::Friend);
        assert_eq!(feeding(true, true, false, true), Feed::Friend);
        assert_eq!(feeding(true, false, true, true), Feed::Breed);
        assert_eq!(feeding(true, false, false, true), Feed::Gift);
        assert_eq!(feeding(false, true, false, false), Feed::Pass);
    }
    #[test]
    fn seed_gift_particles_cover_upper_body_and_fleet_roll_is_inclusive() {
        let origin = [10., 20., -5.];
        for (sample, expected) in [
            ([0.; 3], [9.75, 20.25, -5.25]),
            ([0.5; 3], [10., 20.375, -5.]),
            ([1.; 3], [10.25, 20.5, -4.75]),
        ] {
            for (actual, expected) in gift_particle_origin(origin, sample)
                .into_iter()
                .zip(expected)
            {
                assert!((actual - expected).abs() < 1e-9);
            }
        }
        assert!(gift_grants_fleet(0));
        assert!(gift_grants_fleet(5_033_165));
        assert!(!gift_grants_fleet(5_033_166));
        assert!(!gift_grants_fleet(FLOAT_ROLLS - 1));
    }
    #[test]
    fn seed_gift_particle_limit_is_resampled_after_each_emission() {
        for (rolls, expected) in [([2, 0, 2], 7), ([0, 2, 2], 6), ([1, 2, 0], 8)] {
            let mut rolls = [0; 6].into_iter().chain(rolls);
            let mut emitted = 0;
            emit_gift_particles(|| rolls.next().unwrap(), || emitted += 1);
            assert_eq!(emitted, expected);
        }
    }
    #[test]
    fn begging_uses_general_seeds_independently_of_interaction_tag() {
        // JerboaAIBeg.java:38–46; EntityJerboa.java:221–232.
        let tagged = |tag: &str, item: &str| {
            matches!(
                (tag, item),
                (BREED, "test:breeding_food")
                    | ("forge:seeds", "test:forge_seed")
                    | ("c:seeds", "test:common_seed")
                    | (SEEDS, "test:interaction_only")
            )
        };
        assert!(beg_food("test:breeding_food", tagged));
        assert!(beg_food("test:forge_seed", tagged));
        assert!(beg_food("test:common_seed", tagged));
        assert!(!beg_food("test:interaction_only", tagged));
        assert!(!beg_food("test:unrelated", tagged));
    }
    #[test]
    fn release_sounds_and_empty_loot() {
        assert_eq!(
            SOUNDS,
            [
                "alexsmobs:jerboa_idle",
                "alexsmobs:jerboa_hurt",
                "alexsmobs:jerboa_hurt"
            ]
        );
        let loot: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/loot_table/entities/jerboa.json"
        ))
        .unwrap();
        assert_eq!(LOOT, "alexsmobs:entities/jerboa");
        assert!(loot["pools"].as_array().unwrap().is_empty());
    }
}
