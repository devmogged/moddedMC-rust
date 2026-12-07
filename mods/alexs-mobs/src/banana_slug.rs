//! Alex's Mobs 1.22.9: EntityBananaSlug and AnimalAIWanderRanged.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};

pub const KIND: &str = "alexsmobs:banana_slug";
pub const TEMPT: u64 = 0x4241_4e01;
pub const WANDER: u64 = 0x4241_4e02;
const FOOD: &str = "alexsmobs:banana_slug_breedables";
const SLIME: &str = "alexsmobs:banana_slug_slime";
const BIOMES: &str = "minecraft:old_growth_pine_taiga|minecraft:old_growth_spruce_taiga|#minecraft:is_taiga&#forge:is_dense/overworld&#forge:is_rare|terralith:forested_highlands|terralith:shield|terralith:skylands_autumn|terralith:yosemite_lowlands|biomesoplenty:redwood_forest|biomesoplenty:coniferous_forest|biomesoplenty:fir_clearing|autumnity:maple_forest";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Face {
    #[default]
    Down,
    Up,
    North,
    East,
    South,
    West,
}
const SIDES: [(Face, [i32; 3], u8); 4] = [
    (Face::North, [0, 0, -1], 3),
    (Face::East, [1, 0, 0], 4),
    (Face::South, [0, 0, 1], 2),
    (Face::West, [-1, 0, 0], 5),
];
impl Face {
    fn pose(self) -> &'static str {
        match self {
            Self::Down => "",
            Self::Up => "up",
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
struct State {
    variant: u8,
    slime_time: u32,
    #[serde(default)]
    destination: Option<[f64; 3]>,
    #[serde(default)]
    tempt_cooldown: u8,
}
impl State {
    fn new(variant: u8, roll: u64) -> Self {
        Self {
            variant,
            slime_time: slime_delay(roll),
            destination: None,
            tempt_cooldown: 0,
        }
    }
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| Self::new(random(4) as u8, random(12000)))
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b)
        } else {
            false
        }
    }
    fn advance(&mut self, baby: bool, roll: impl FnOnce() -> u64) -> bool {
        if baby {
            return false;
        }
        self.slime_time = self.slime_time.saturating_sub(1);
        if self.slime_time == 0 {
            // EntityBananaSlug.java:247-249 resets the timer even if the drop fails.
            self.slime_time = slime_delay(roll());
            true
        } else {
            false
        }
    }

    fn stop_temptation(&mut self) {
        self.tempt_cooldown = 100;
    }

    fn tick_temptation_cooldown(&mut self) {
        self.tempt_cooldown = self.tempt_cooldown.saturating_sub(1);
    }

    fn can_start_temptation(&self) -> bool {
        self.tempt_cooldown == 0
    }
}
fn slime_delay(roll: u64) -> u32 {
    24000 + (roll % 12000) as u32
}
fn pos(at: [f64; 3]) -> Pos {
    let [x, y, z] = at.map(|n| n.floor() as i32);
    Pos { x, y, z }
}
fn block_id(world: World<'_>, p: Pos) -> Option<String> {
    let mut raw = [content::UNLOADED_STATE];
    if !world.read(&[p], &mut raw) || raw[0] == content::UNLOADED_STATE {
        return None;
    }
    content::require().ok()?.describe_state(raw[0])
}
fn air(id: &str) -> bool {
    matches!(
        id,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    block_id(
        world,
        Pos {
            y: check.position.y - 1,
            ..check.position
        },
    )
    .is_some_and(|id| !air(&id))
}
pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:fall" | "minecraft:in_wall" | "minecraft:drown"
    )
}
fn attachment(
    ground: bool,
    fluid: bool,
    ceiling: bool,
    sides: impl IntoIterator<Item = (Face, f64)>,
) -> Face {
    if ground || fluid {
        Face::Down
    } else if ceiling {
        Face::Up
    } else {
        sides
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(Face::Down, |(face, _)| face)
    }
}
fn motion(face: Face, collided: bool, original: [f64; 3]) -> [f64; 3] {
    if face == Face::Down {
        return original;
    }
    if face == Face::Up {
        return if collided {
            [original[0], original[1] * 0.4, original[2]]
        } else {
            [original[0] * 0.7, original[1], original[2] * 0.7]
        };
    }
    let mut result = original;
    if !collided && let Some((_, offset, _)) = SIDES.iter().find(|(side, _, _)| *side == face) {
        for i in 0..3 {
            result[i] += f64::from(offset[i]) * 0.1_f32 as f64;
        }
    }
    if original[1] < 0. {
        result[1] *= 0.5;
    } else if collided {
        result[1] *= 0.4;
    }
    result
}
fn spawned(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, _: bool) -> bool {
    State::new(random(4) as u8, random(12000)).save(mob)
}
fn bred(_: World<'_>, parent: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    State::new(State::load(parent).variant, random(12000)).save(baby);
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/banana_slug");
    }
}
fn food(id: &str) -> bool {
    items::tagged(FOOD, id)
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    if click
        .stack
        .read()
        .and_then(|b| items::item(&b))
        .is_some_and(|id| food(&id))
        && m.feed_breeding(mob, player, &mut click.stack)
    {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v), Some(body)) = (mobs::require(), mob.view(), mob.body()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native::SWIM, 1, 1., "");
        g.add(mob, native::LOOK_AT_ENTITY, 5, 5., "minecraft:player");
        g.add(mob, native::LOOK_AROUND, 6, 1., "");
    }
    let mut s = State::load(mob);
    // shortcut: count lifecycle ticks rather than native reduced goal-selector
    // evaluations until the host exposes vanilla TemptGoal for custom food tags.
    s.tick_temptation_cooldown();
    let (water, _, lava) = mob.water_contact().unwrap_or_default();
    let collided = m.movement_collided(mob) == Some(true);
    let p = pos(v.position);
    // shortcut: the host exposes combined collision only; infer ceiling contact
    // from the upper body and sturdy face, until per-axis collision is available.
    let ceiling_pos = pos([v.position[0], body.max[1] + 0.01, v.position[2]]);
    let ceiling = collided && world.face_sturdy(ceiling_pos, 0);
    let sides = SIDES
        .into_iter()
        .filter_map(|(face, [dx, dy, dz], opposite)| {
            let q = Pos {
                x: p.x + dx,
                y: p.y + dy,
                z: p.z + dz,
            };
            world.face_sturdy(q, opposite).then(|| {
                (
                    face,
                    items::distance(
                        v.position,
                        [
                            f64::from(q.x) + 0.5,
                            f64::from(q.y) + 0.5,
                            f64::from(q.z) + 0.5,
                        ],
                    ),
                )
            })
        });
    let face = attachment(v.on_ground, water || lava, ceiling, sides);
    m.set_no_gravity(mob, face == Face::Up);
    if face != Face::Down {
        let mut delta = motion(face, collided, v.motion);
        // shortcut: emulate climbing on a blocked path; the native wall-climber
        // navigation and climbable flag are not exposed by the host.
        if face != Face::Up && collided && mob_ai::require().is_ok_and(|ai| ai.navigating(mob)) {
            delta[1] = delta[1].max(0.2);
        }
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: delta,
            ..Default::default()
        });
    }
    if water {
        mob.set_air_supply(300);
    }
    if mob.flags() & entities::ENTITY_ALIVE != 0
        && s.advance(m.age(mob).is_some_and(|a| a < 0), || random(12000))
    {
        let stack: super::MobNbt = [
            ("id".into(), fastnbt::Value::String(SLIME.into())),
            ("count".into(), fastnbt::Value::Int(1)),
        ]
        .into_iter()
        .collect();
        if let (Ok(st), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&stack)) {
            let _ = st.spawn(world, v.position, [0., 0.04, 0.], &bytes);
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            face.pose(),
            ["0", "1", "2", "3"][usize::from(s.variant.min(3))],
        );
    }
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, TEMPT | WANDER)
}
fn temptation_player(alive: bool, game_mode: Option<i32>, has_food: bool) -> bool {
    alive && game_mode != Some(3) && has_food
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && temptation_player(
                e.flags() & entities::ENTITY_ALIVE != 0,
                mobs::require().ok().and_then(|m| m.game_mode(e)),
                [e.player_selected_slot(), Some(40)]
                    .into_iter()
                    .flatten()
                    .any(|slot| e.player_inventory_item(slot).is_some_and(|id| food(&id))),
            )
    })
    .map(|(_, p)| p)
}
fn wander(world: World<'_>, at: [f64; 3]) -> Option<[f64; 3]> {
    // Sample land destinations within Java's 10 horizontal and 7 vertical range.
    for _ in 0..10 {
        let p = pos([
            at[0] + random(21) as f64 - 10.,
            at[1] + random(15) as f64 - 7.,
            at[2] + random(21) as f64 - 10.,
        ]);
        if world.face_sturdy(Pos { y: p.y - 1, ..p }, 1)
            && block_id(world, p).is_some_and(|id| air(&id))
        {
            return Some([f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]);
        }
    }
    None
}
fn wander_allowed(passengers: &[i32], ready: impl FnOnce() -> bool) -> bool {
    passengers.is_empty() && ready()
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    if key == TEMPT {
        if phase == goal_phase::STOP {
            ai.stop(mob);
            let mut s = State::load(mob);
            s.stop_temptation();
            s.save(mob);
            return false;
        }
        if phase == goal_phase::CAN_START && !State::load(mob).can_start_temptation() {
            return false;
        }
        let at = tempting(world, mob);
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return at.is_some();
        }
        if phase == goal_phase::TICK
            && let Some(at) = at
        {
            ai.look_at(mob, at);
            if items::distance(v.position, at) < 2.5 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, at, 1.);
            }
        }
        return false;
    }
    let Ok(m) = mobs::require() else {
        return false;
    };
    let mut s = State::load(mob);
    match phase {
        goal_phase::CAN_START => {
            if !wander_allowed(&m.passengers(mob), || random(40) == 0) {
                return false;
            }
            s.destination = wander(world, v.position);
            s.save(mob);
            s.destination.is_some()
        }
        goal_phase::START => {
            if let Some(at) = s.destination {
                ai.walk_to(mob, at, 1.);
            }
            false
        }
        goal_phase::CONTINUE => wander_allowed(&m.passengers(mob), || ai.navigating(mob)),
        goal_phase::STOP => {
            ai.stop(mob);
            s.destination = None;
            s.save(mob);
            false
        }
        _ => false,
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for ext in [WorldExtension::DescribeState, WorldExtension::FaceSturdy] {
        c.require_extension(ext)?;
    }
    let m = mobs::require()?;
    for ext in [
        MobsExtension::Taming,
        MobsExtension::LogicalBreeding,
        MobsExtension::OffspringInitialization,
        MobsExtension::MovementCollision,
    ] {
        m.require_extension(ext)?;
    }
    let e = entities::require()?;
    e.require_extension(EntitiesExtension::WaterContact)?;
    e.require_extension(EntitiesExtension::PlayerInventory)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
    effects::require()?.require_mob_sounds()?;
    stacks::require()?;
    tags::require()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:pig",
            attributes: &[
                ("minecraft:max_health", 4.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:movement_speed", 0.1_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.8, 0.4, 0.34], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 14,
            min_count: 2,
            max_count: 3,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_bred(reg, KIND, bred)?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (TEMPT, 2, goal_control::MOVE | goal_control::LOOK),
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
    m.add_breeding_goal(reg, KIND, 3, 1.)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:banana_slug_hurt",
        "alexsmobs:banana_slug_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temptation_ignores_spectators_and_dead_players_even_with_food() {
        assert!(!temptation_player(true, Some(3), true));
        assert!(!temptation_player(false, Some(0), true));
        assert!(!temptation_player(true, Some(0), false));
        assert!(temptation_player(true, Some(0), true));
        assert!(temptation_player(true, Some(1), true));
    }
    #[test]
    fn wandering_requires_no_passengers_and_an_eligible_stroll() {
        assert!(!wander_allowed(&[42], || panic!(
            "ridden slugs must not evaluate stroll admission"
        )));
        assert!(wander_allowed(&[], || true));
        assert!(!wander_allowed(&[], || false));
    }
    #[test]
    fn temptation_cannot_restart_until_cooldown_expires() {
        let mut s: State = serde_json::from_str(r#"{"variant":0,"slime_time":24000}"#).unwrap();
        assert!(s.can_start_temptation());
        s.stop_temptation();
        for _ in 0..99 {
            assert!(!s.can_start_temptation());
            s.tick_temptation_cooldown();
        }
        assert!(!s.can_start_temptation());
        s.tick_temptation_cooldown();
        assert!(s.can_start_temptation());
        s.tick_temptation_cooldown();
        assert!(s.can_start_temptation());
    }
    #[test]
    fn slime_timer_pauses_for_babies_and_persists() {
        assert_eq!((slime_delay(0), slime_delay(11999)), (24000, 35999));
        let mut s = State::new(3, 0);
        assert!(!s.advance(true, || 0));
        assert_eq!(s.slime_time, 24000);
        for _ in 0..23999 {
            assert!(!s.advance(false, || 0));
        }
        let bytes = serde_json::to_vec(&s).unwrap();
        let mut s: State = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(s.variant, 3);
        assert!(s.advance(false, || 0));
    }
    #[test]
    fn slime_timer_resets_without_waiting_for_drop_success() {
        let mut s = State::new(0, 0);
        s.slime_time = 1;
        assert!(s.advance(false, || 11999));
        assert_eq!(s.slime_time, 35999);
        // No successful spawn is reported; the next tick must not try again.
        assert!(!s.advance(false, || panic!("timer has not expired")));
        assert_eq!(s.slime_time, 35998);
    }
    #[test]
    fn attachment_prefers_ground_fluid_ceiling_then_nearest_wall() {
        let sides = [(Face::North, 2.), (Face::East, 1.)];
        assert_eq!(attachment(true, false, true, sides), Face::Down);
        assert_eq!(attachment(false, true, true, sides), Face::Down);
        assert_eq!(attachment(false, false, true, sides), Face::Up);
        assert_eq!(attachment(false, false, false, sides), Face::East);
        assert_eq!(attachment(false, false, false, []), Face::Down);
    }
    #[test]
    fn wall_attraction_and_fall_damping() {
        let v = motion(Face::East, false, [0., -0.2, 0.]);
        assert!((v[0] - 0.1).abs() < 1e-7 && (v[1] + 0.1).abs() < 1e-7);
        assert_eq!(motion(Face::North, true, [0., 0.5, 0.]), [0., 0.2, 0.]);
        assert_eq!(motion(Face::Up, false, [1., 0., 1.]), [0.7, 0., 0.7]);
        assert!(!hurt_allowed("minecraft:fall"));
        assert!(!hurt_allowed("minecraft:in_wall"));
        assert!(!hurt_allowed("minecraft:drown"));
        assert!(hurt_allowed("minecraft:mob_attack"));
        assert!(air("minecraft:cave_air"));
        assert!(!air("minecraft:water"));
    }
}
