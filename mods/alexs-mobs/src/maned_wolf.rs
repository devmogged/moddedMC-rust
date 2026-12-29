//! Maned wolf (Alex's Mobs 1.22.9).
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment,
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnLocation},
    stacks,
};

pub const KIND: &str = "alexsmobs:maned_wolf";
const LURE: super::release_diets::Tempt = super::release_diets::Tempt::MANED_WOLF.calm();
pub const TEMPT: u64 = 64886;
pub const ITEMS: u64 = 64887;
pub const WANDER: u64 = 64888;
const BIOMES: &str = "#minecraft:is_savanna|terralith:arid_highlands|terralith:brushland|terralith:fractured_savanna|terralith:savanna_badlands|terralith:savanna_slopes|terralith:shrubland";
const BREED: &str = "alexsmobs:maned_wolf_breedables";
const STENCH: &str = "alexsmobs:maned_wolf_stench_foods";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct State {
    shake: u8,
    dance: u8,
    tempt_cooldown: u8,
    item_target: Option<[u8; 16]>,
    item_walk_cooldown: u8,
    pollination_hill: Option<Pos>,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        let bytes = mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .unwrap_or_default();
        Self::decode(&bytes)
    }
    fn decode(bytes: &[u8]) -> Self {
        match bytes {
            [shake, dance, rest @ ..] => Self {
                shake: (*shake).min(129),
                dance: (*dance).min(5),
                tempt_cooldown: rest.first().copied().unwrap_or(0).min(100),
                item_walk_cooldown: rest.get(1).copied().unwrap_or(0).min(69),
                item_target: rest
                    .get(2..18)
                    .and_then(|b| b.try_into().ok())
                    .filter(|id| *id != [0; 16]),
                pollination_hill: rest.get(18..).and_then(decode_pollination_hill),
            },
            _ => Self::default(),
        }
    }
    fn encode(self) -> Vec<u8> {
        let mut bytes = vec![
            self.shake,
            self.dance,
            self.tempt_cooldown,
            self.item_walk_cooldown,
        ];
        // The first four bytes and optional 16-byte item UUID are unchanged.
        // A zero UUID reserves the old item slot when only the hill is present.
        if self.item_target.is_some() || self.pollination_hill.is_some() {
            bytes.extend_from_slice(&self.item_target.unwrap_or([0; 16]));
        }
        if let Some(pos) = self.pollination_hill {
            bytes.extend_from_slice(b"POL\x01");
            for axis in [pos.x, pos.y, pos.z] {
                bytes.extend_from_slice(&axis.to_le_bytes());
            }
        }
        bytes
    }
    fn save(&self, mob: Entity<'_>) {
        if let Ok(m) = mobs::require() {
            m.set_state(mob, &self.encode());
        }
    }
    fn stop_temptation(&mut self) {
        self.tempt_cooldown = 100;
    }
    fn temptation_ready(&self) -> bool {
        self.tempt_cooldown == 0
    }
    fn tick_temptation(&mut self) {
        self.tempt_cooldown = self.tempt_cooldown.saturating_sub(1);
    }
    fn start_shake(&mut self, roll: u8) -> bool {
        if self.shake != 0 {
            return false;
        }
        self.shake = 100 + roll % 30;
        self.pollination_hill = None;
        true
    }
    fn tick_shake(&mut self) -> bool {
        if self.shake == 0 {
            return false;
        }
        self.shake -= 1;
        self.shake.is_multiple_of(5)
    }
    fn tick_dance(&mut self, playing: bool) {
        self.dance = if playing {
            (self.dance + 1).min(5)
        } else {
            self.dance.saturating_sub(1)
        };
    }
    fn item_walk_due(&mut self, roll: impl FnOnce() -> u64) -> bool {
        if self.item_walk_cooldown > 0 {
            self.item_walk_cooldown -= 1;
            false
        } else {
            self.item_walk_cooldown = 30 + (roll() % 40) as u8;
            true
        }
    }
}
fn empty_main_hand(mob: Entity<'_>) -> bool {
    equipment::require().is_ok_and(|eq| eq.living_held_item(mob, true).is_none())
}
fn stench(id: &str) -> bool {
    items::tagged(STENCH, id)
}
fn breed(id: &str) -> bool {
    !stench(id) && items::tagged(BREED, id)
}
fn food(id: &str) -> bool {
    stench(id) || breed(id)
}
fn ender(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("plummet") || name.contains("ender")
}

fn eat_effect(world: World<'_>, mob: Entity<'_>, item: &str) {
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        let [x, y, z] = v.position;
        fx.particles_with_options(
            world,
            "minecraft:item",
            [x, y + 1.26 * 0.6, z],
            [0.02; 3],
            0.02,
            2 + random(2) as u32,
            effects::ParticleOption::Item(item),
            None,
        );
    }
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(id)) = (
        click.mob,
        click.player,
        mobs::require(),
        click.stack.read().and_then(|b| items::item(&b)),
    ) else {
        return UseResult::Pass;
    };
    if click.stack.count() == 0 {
        return UseResult::Pass;
    }
    if stench(&id) {
        let mut s = State::load(mob);
        if !empty_main_hand(mob) || !s.start_shake(random(30) as u8) {
            return UseResult::Pass;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        eat_effect(click.world, mob, &id);
        s.save(mob);
        UseResult::Success
    } else if breed(&id) && m.feed_breeding(mob, player, &mut click.stack) {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

fn dropped_search_bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (at.map(|v| v + 0.5 - 9.), at.map(|v| v + 0.5 + 9.))
}
fn dropped_candidates(
    at: [f64; 3],
    wolf: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    let (min, max) = dropped_search_bounds(at);
    if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i]) {
        return Vec::new();
    }
    query(min, max, wolf, 0)
}

fn dropped(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let st = stacks::require().ok()?;
    let es = entities::require().ok()?;
    let at = mob.view()?.position;
    let query = |min, max, except, exclude| es.entities_matching(world, min, max, except, exclude);
    dropped_candidates(at, mob.id(), query)
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                if e.age().is_some_and(|age| age > 30)
                    && st
                        .entity_stack(e)
                        .and_then(|b| items::item(&b))
                        .is_some_and(|id| food(&id))
                {
                    Some((id, e.view()?.position))
                } else {
                    None
                }
            })
            .flatten()
        })
        .min_by(|a, b| items::distance(at, a.1).total_cmp(&items::distance(at, b.1)))
}
fn item_goal(world: World<'_>, mob: Entity<'_>, phase: u32, s: &mut State) -> bool {
    let (Ok(ai), Ok(m), Ok(es), Ok(st), Some(v)) = (
        mob_ai::require(),
        mobs::require(),
        entities::require(),
        stacks::require(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::CAN_START {
        if s.shake != 0
            || mob.vehicle().is_some()
            || !empty_main_hand(mob)
            || (world
                .game_time()
                .is_some_and(|t| !t.unsigned_abs().is_multiple_of(10))
                && random(10) != 0)
        {
            return false;
        }
        s.item_target = dropped(world, mob)
            .and_then(|(id, _)| es.with_entity(world, id, |e| m.uuid(e)).flatten());
        s.save(mob);
        return s.item_target.is_some();
    }
    let Some(id) = s.item_target.and_then(|uuid| m.by_uuid(world, &uuid)) else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return ai.navigating(mob)
            && es
                .with_entity(world, id, |e| st.entity_stack(e).is_some())
                .unwrap_or(false);
    }
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        es.with_entity(world, id, |e| {
            let Some(at) = e.view().map(|v| v.position) else {
                return;
            };
            if s.item_walk_due(|| random(40)) {
                ai.walk_to(mob, at, 1.);
            }
            if phase == goal_phase::TICK
                && items::distance(v.position, at).powi(2) < 2.
                && empty_main_hand(mob)
                && let Some(b) = st.entity_stack(e)
                && let Some(item) = items::item(&b)
                && st.take_one(e, &b).is_some()
            {
                eat_effect(world, mob, &item);
                if stench(&item) {
                    s.start_shake(random(30) as u8);
                }
                s.item_target = None;
                ai.stop(mob);
            }
        });
        s.save(mob);
    }
    false
}
pub fn owns(key: u64) -> bool {
    matches!(key, TEMPT | ITEMS | WANDER)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == TEMPT {
            let mut s = State::load(mob);
            s.stop_temptation();
            s.save(mob);
        } else if key == ITEMS {
            let mut s = State::load(mob);
            s.item_target = None;
            s.save(mob);
        }
        return false;
    }
    let mut s = State::load(mob);
    if key == ITEMS {
        return item_goal(world, mob, phase, &mut s);
    }
    if s.dance > 0 {
        return false;
    }
    if key == WANDER {
        return match phase {
            goal_phase::CAN_START => random(60) == 0,
            goal_phase::CONTINUE => ai.navigating(mob),
            goal_phase::START => {
                for _ in 0..10 {
                    let p = [
                        v.position[0] + random(21) as f64 - 10.,
                        v.position[1] + random(15) as f64 - 7.,
                        v.position[2] + random(21) as f64 - 10.,
                    ];
                    if ai.walk_to(mob, p, 1.) {
                        break;
                    }
                }
                false
            }
            _ => false,
        };
    }
    let Some((_, at)) = s
        .temptation_ready()
        .then(|| items::nearest_player(world, mob, 10., |player| LURE.attracts(player)))
        .flatten()
    else {
        return false;
    };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START | goal_phase::TICK => {
            let distance = items::distance(v.position, at);
            ai.look_at(mob, at);
            if distance < 2.5 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, at, LURE.speed);
            }
            false
        }
        _ => false,
    }
}

fn attraction_candidates(
    min: [f64; 3],
    max: [f64; 3],
    wolf: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i]) {
        return Vec::new();
    }
    let extent = [16.0, 8.0, 16.0];
    let min = std::array::from_fn(|i| min[i] - extent[i]);
    let max = std::array::from_fn(|i| max[i] + extent[i]);
    if min.iter().chain(&max).any(|v| !v.is_finite()) {
        return Vec::new();
    }
    query(min, max, wolf, moddedmc_api::abi::ENTITY_NON_LIVING)
}

fn attract(world: World<'_>, mob: Entity<'_>) {
    let (Ok(es), Ok(ai), Ok(m), Some(v)) = (
        entities::require(),
        mob_ai::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    let [x, y, z] = v.position;
    let (min, max) = mob
        .body()
        .map_or((v.position, v.position), |b| (b.min, b.max));
    let query = |min, max, except, exclude| es.entities_matching(world, min, max, except, exclude);
    for id in attraction_candidates(min, max, mob.id(), query) {
        es.with_entity(world, id, |e| {
            let kind = m.kind(e).unwrap_or(e.registry_id());
            if kind == KIND || e.flags() & entities::ENTITY_ALIVE == 0 {
                return;
            }
            if e.is_animal() != Some(true) {
                return;
            }
            if super::mob_nbt(e)
                .is_some_and(|nbt| matches!(nbt.get("Sitting"), Some(fastnbt::Value::Byte(1))))
            {
                return;
            }
            ai.set_target(world, e, None);
            // shortcut: native LandRandomPos scoring and clearing last-hurt memory
            // are unavailable; try a reachable position towards the wolf.
            if let Some(at) = e.view().map(|v| v.position) {
                let d = items::distance(at, v.position);
                if d > 0.001 {
                    let scale = (20. / d).min(1.);
                    ai.walk_to(
                        e,
                        [
                            at[0] + (x - at[0]) * scale,
                            at[1] + ((y - at[1]) * scale).clamp(-7., 7.),
                            at[2] + (z - at[2]) * scale,
                        ],
                        1.5,
                    );
                }
            }
        });
    }
}
fn decode_pollination_hill(bytes: &[u8]) -> Option<Pos> {
    if bytes.len() != 16 || bytes.get(..4)? != b"POL\x01" {
        return None;
    }
    let axis = |start| {
        Some(i32::from_le_bytes(
            bytes.get(start..start + 4)?.try_into().ok()?,
        ))
    };
    Some(Pos {
        x: axis(4)?,
        y: axis(8)?,
        z: axis(12)?,
    })
}

fn pollination_due(remaining: u8, distance: impl FnOnce() -> f64) -> bool {
    remaining.is_multiple_of(20) && distance() < 6.
}

fn pollinate(world: World<'_>, mob: Entity<'_>, origin: Pos, at: [f64; 3], state: &mut State) {
    let hill = state
        .pollination_hill
        .filter(|&hill| super::anthill::loaded_hill(world, hill))
        .or_else(|| super::anthill::wolf_pollination_hill(world, origin));
    state.pollination_hill = hill;
    let Some(hill) = hill else { return };
    let center = hill.center();
    if state.shake.is_multiple_of(5)
        && let Ok(ai) = mob_ai::require()
    {
        ai.walk_to(mob, [center[0], center[1] + 0.5, center[2]], 1.);
    }
    if pollination_due(state.shake, || items::distance(at, center)) {
        super::anthill::pollinate_fungus(world, hill);
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(v) = mob.view() else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::ESCAPE_DANGER, 1, 1.5, ""),
            (native::FOLLOW_PARENT, 5, 1., ""),
            (native::LOOK_AT_ENTITY, 6, 6., "minecraft:player"),
            (native::LOOK_AROUND, 7, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    let old = s;
    s.tick_temptation();
    let [x, y, z] = v.position;
    let pos = Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    };
    // shortcut: the host exposes playback in a cube, not the exact record position.
    s.tick_dance(world.playing_jukebox_nearby(pos, 15).unwrap_or(false));
    let was_shaking = s.shake > 0;
    if s.tick_shake() {
        attract(world, mob);
    }
    if was_shaking {
        pollinate(world, mob, pos, v.position, &mut s);
        if s.shake == 0 {
            s.pollination_hill = None;
        }
    }
    if s.dance > 0
        && let Ok(ai) = mob_ai::require()
    {
        ai.stop(mob);
    }
    if let Ok(p) = mobs::require_presentation() {
        let variant = if mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.name(mob))
            .is_some_and(|n| ender(&n))
        {
            "ender"
        } else {
            ""
        };
        let pose = if s.dance > 0 {
            "dancing"
        } else if s.shake > 0 {
            "shaking"
        } else {
            ""
        };
        p.set(world, mob, pose, variant);
    }
    if s != old {
        s.save(mob);
    }
}
pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    (State::load(mob).dance > 0).then_some([0.; 3])
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/maned_wolf");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::PlayingJukebox)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    mobs::require()?.require_extension(mobs::MobsExtension::LogicalBreeding)?;
    mobs::require_presentation()?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_particle_options()?;
    stacks::require()?.require_pickup()?;
    equipment::require()?.require_living_hands()?;
    entities::require()?.require_extension(EntitiesExtension::AnimalClass)?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    // A sheep carrier supplies passive animal spawn rules and avoids wolf taming/anger.
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:sheep",
            attributes: &[
                ("minecraft:max_health", 16.),
                ("minecraft:follow_range", 32.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.9, 1.26, 1.26 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 8,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: true,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (
            TEMPT,
            LURE.priority,
            goal_control::MOVE | goal_control::LOOK,
        ),
        (ITEMS, 1, goal_control::MOVE | goal_control::TARGET),
        (WANDER, 4, goal_control::MOVE),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls,
            },
        )?;
    }
    super::release_goals::register(reg, KIND)?;
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:maned_wolf_idle",
        "alexsmobs:maned_wolf_hurt",
        "alexsmobs:maned_wolf_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    Ok(())
}

#[cfg(test)]
mod pollination_tests {
    use super::*;

    #[test]
    fn pollination_suffix_preserves_existing_hold_and_item_target_bytes() {
        let mut state = State::decode(&[103, 2, 8, 14]);
        assert_eq!(state.encode(), [103, 2, 8, 14]);
        state.pollination_hill = Some(Pos {
            x: -31,
            y: 80,
            z: 119,
        });
        let encoded = state.encode();
        assert_eq!(&encoded[4..20], &[0; 16]);
        assert!(State::decode(&encoded) == state);
        state.item_target = Some([73; 16]);
        let encoded = state.encode();
        assert_eq!(&encoded[4..20], &[73; 16]);
        assert!(State::decode(&encoded) == state);
        let legacy = State::decode(&encoded[..20]);
        assert_eq!(legacy.item_target, Some([73; 16]));
        assert_eq!(legacy.pollination_hill, None);
        assert_eq!(legacy.encode().as_slice(), &encoded[..20]);
        assert_eq!(State::decode(&encoded[..24]).pollination_hill, None);
        let mut unknown = encoded;
        unknown[23] = 2;
        assert_eq!(State::decode(&unknown).pollination_hill, None);
        assert_eq!(State::decode(&unknown).item_target, Some([73; 16]));
    }

    #[test]
    fn pollination_uses_the_remaining_shake_clock_and_strict_growth_distance() {
        assert!(pollination_due(20, || 5.999));
        assert!(!pollination_due(19, || panic!("not a growth tick")));
        assert!(!pollination_due(20, || 6.));
        assert!(!pollination_due(20, || f64::NAN));
        let mut state = State::decode(&[0, 0, 0, 0]);
        state.pollination_hill = Some(Pos { x: 1, y: 2, z: 3 });
        assert!(state.start_shake(6));
        assert_eq!(state.shake, 106);
        assert_eq!(state.pollination_hill, None);
    }
}

#[cfg(test)]
mod dropped_query_tests {
    use super::dropped_candidates;

    #[test]
    fn dropped_query_keeps_point_center_and_late_item_order() {
        let ids = dropped_candidates([-2.25, 10.0, 34.75], 701, |min, max, except, exclude| {
            assert_eq!(min, [-10.75, 1.5, 26.25]);
            assert_eq!(max, [7.25, 19.5, 44.25]);
            assert_eq!(except, 701);
            assert_eq!(exclude, 0);
            (1..=300).collect()
        });
        assert_eq!(ids, (1..=300).collect::<Vec<_>>());
    }

    #[test]
    fn nonfinite_dropped_query_never_runs() {
        for at in [
            [f64::NAN, 0.0, 0.0],
            [0.0, f64::INFINITY, 0.0],
            [0.0, 0.0, f64::NEG_INFINITY],
        ] {
            assert!(
                dropped_candidates(at, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}

#[cfg(test)]
mod attraction_query_tests {
    use super::attraction_candidates;

    #[test]
    fn attraction_query_preserves_body_and_legacy_point_bounds() {
        for (min, max, expected_min, expected_max) in [
            (
                [10.0, 20.0, 30.0],
                [14.0, 24.0, 34.0],
                [-6.0, 12.0, 14.0],
                [30.0, 32.0, 50.0],
            ),
            (
                [10.0, 20.0, 30.0],
                [10.0, 20.0, 30.0],
                [-6.0, 12.0, 14.0],
                [26.0, 28.0, 46.0],
            ),
        ] {
            let ids = attraction_candidates(min, max, 701, |min, max, except, exclude| {
                assert_eq!(min, expected_min);
                assert_eq!(max, expected_max);
                assert_eq!(except, 701);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                (1..=300).collect()
            });
            assert_eq!(ids, (1..=300).collect::<Vec<_>>());
        }
    }

    #[test]
    fn malformed_attraction_bounds_never_query() {
        for (min, max) in [
            ([f64::NAN, 0.0, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([0.0, 2.0, 0.0], [1.0; 3]),
        ] {
            assert!(
                attraction_candidates(min, max, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}
