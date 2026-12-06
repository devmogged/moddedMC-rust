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
    stacks, tags,
};

pub const KIND: &str = "alexsmobs:maned_wolf";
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
            },
            _ => Self::default(),
        }
    }
    fn save(&self, mob: Entity<'_>) {
        if let Ok(m) = mobs::require() {
            let mut bytes = vec![
                self.shake,
                self.dance,
                self.tempt_cooldown,
                self.item_walk_cooldown,
            ];
            if let Some(target) = self.item_target {
                bytes.extend_from_slice(&target);
            }
            m.set_state(mob, &bytes);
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

fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && mobs::require().ok().and_then(|m| m.game_mode(e)) != Some(3)
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| e.player_inventory_item(slot).is_some_and(|id| food(&id)))
    })
}
fn dropped_search_bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (at.map(|v| v + 0.5 - 9.), at.map(|v| v + 0.5 + 9.))
}
fn dropped(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let st = stacks::require().ok()?;
    let es = entities::require().ok()?;
    let at = mob.view()?.position;
    let (min, max) = dropped_search_bounds(at);
    es.entities_in(world, min, max, mob.id())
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
    let Some((_, at)) = s.temptation_ready().then(|| tempting(world, mob)).flatten() else {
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
                ai.walk_to(mob, at, 1.1);
            }
            false
        }
        _ => false,
    }
}

fn attract(world: World<'_>, mob: Entity<'_>) {
    let (Ok(es), Ok(ai), Ok(m), Ok(tags), Ok(life), Some(v)) = (
        entities::require(),
        mob_ai::require(),
        mobs::require(),
        tags::require(),
        mobs::require_lifecycle(),
        mob.view(),
    ) else {
        return;
    };
    let [x, y, z] = v.position;
    let (min, max) = mob
        .body()
        .map_or((v.position, v.position), |b| (b.min, b.max));
    for id in es.entities_in(
        world,
        [min[0] - 16., min[1] - 8., min[2] - 16.],
        [max[0] + 16., max[1] + 8., max[2] + 16.],
        mob.id(),
    ) {
        es.with_entity(world, id, |e| {
            let kind = m.kind(e).unwrap_or(e.registry_id());
            if kind == KIND || e.flags() & entities::ENTITY_ALIVE == 0 {
                return;
            }
            // shortcut: the ABI has no Animal class predicate; ageable animals and
            // the release's passive animal tag cover the available carriers.
            if !tags.contains("entity_type", "alexsmobs:passive_land_animals", kind)
                && (life.age(e).is_none()
                    || matches!(kind, "minecraft:villager" | "minecraft:wandering_trader"))
            {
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
    if s.tick_shake() {
        attract(world, mob);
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
    tags::require()?;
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
        (TEMPT, 3, goal_control::MOVE | goal_control::LOOK),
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
    m.add_breeding_goal(reg, KIND, 2, 1.)?;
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
mod tests {
    use super::*;
    #[test]
    fn item_path_refresh_preserves_selected_uuid_and_callback_interval() {
        let mut s = State::decode(&[0, 0]);
        s.item_target = Some([42; 16]);
        assert!(s.item_walk_due(|| 39));
        for _ in 0..69 {
            assert!(!s.item_walk_due(|| panic!("path refresh is not due")));
            assert_eq!(s.item_target, Some([42; 16]));
        }
        assert!(s.item_walk_due(|| 0));
        assert_eq!(s.item_walk_cooldown, 30);
    }
    #[test]
    fn dropped_food_search_covers_offset_cube_corners() {
        let at = [10., 64., -10.];
        let (min, max) = dropped_search_bounds(at);
        let corner = [19., 73., -1.];
        for axis in 0..3 {
            assert!((min[axis] - (at[axis] - 8.5)).abs() < 1e-9);
            assert!((max[axis] - (at[axis] + 9.5)).abs() < 1e-9);
            assert!(corner[axis] > min[axis] && corner[axis] < max[axis]);
        }
        assert!(items::distance(at, corner) > 9.);
    }
    #[test]
    fn temptation_cooldown_preserves_legacy_state_and_expires() {
        let mut s = State::decode(&[110, 3]);
        assert_eq!((s.shake, s.dance, s.tempt_cooldown), (110, 3, 0));
        assert!(s.temptation_ready());
        s.stop_temptation();
        let mut s = State::decode(&[s.shake, s.dance, s.tempt_cooldown]);
        for remaining in (1..=100).rev() {
            assert_eq!(s.tempt_cooldown, remaining);
            assert!(!s.temptation_ready());
            s.tick_temptation();
        }
        assert_eq!(s.tempt_cooldown, 0);
        assert!(s.temptation_ready());
        s.tick_temptation();
        assert_eq!(s.tempt_cooldown, 0);
        assert_eq!((s.shake, s.dance), (110, 3));
    }
    #[test]
    fn shake_duration_and_attraction_interval() {
        for roll in 0..30 {
            let mut s = State::default();
            assert!(s.start_shake(roll));
            assert_eq!(s.shake, 100 + roll);
            assert!(!s.start_shake(0));
            let mut pulses = 0;
            for remaining in (0..100 + roll).rev() {
                assert_eq!(s.tick_shake(), remaining % 5 == 0);
                pulses += u32::from(remaining % 5 == 0);
            }
            assert_eq!(pulses, u32::from((99 + roll) / 5) + 1);
            assert!(!s.tick_shake());
            assert!(s.start_shake(0));
        }
    }
    #[test]
    fn dancing_ramps_and_name_variant() {
        let mut s = State::default();
        for _ in 0..10 {
            s.tick_dance(true);
        }
        assert_eq!(s.dance, 5);
        for remaining in (0..5).rev() {
            s.tick_dance(false);
            assert_eq!(s.dance, remaining);
        }
        assert!(ender("PLUMMET"));
        assert!(ender("The Ender Wolf"));
        assert!(!ender("Maned Wolf"));
    }
}
