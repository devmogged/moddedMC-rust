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
const LURE: super::release_diets::Tempt = super::release_diets::Tempt::BANANA_SLUG.calm();
pub const TEMPT: u64 = 0x4241_4e01;
const FOOD: &str = crate::release_diets::food::BANANA_SLUG;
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
    tempt_cooldown: u8,
}
impl State {
    fn new(variant: u8, roll: u64) -> Self {
        Self {
            variant,
            slime_time: slime_delay(roll),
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
    Pos::from_coords(at)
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
fn motion(face: Face, climbing: bool, original: [f64; 3]) -> [f64; 3] {
    if face == Face::Down {
        return original;
    }
    if face == Face::Up {
        // Attached ceilings are climbable. The last delta update uses the
        // original vector and wins over the earlier horizontal drag.
        return [original[0], original[1] * 0.4, original[2]];
    }
    let mut result = original;
    if !climbing && let Some((_, offset, _)) = SIDES.iter().find(|(side, _, _)| *side == face) {
        for i in 0..3 {
            result[i] += f64::from(offset[i]) * 0.1_f32 as f64;
        }
    }
    if original[1] < 0. {
        result[1] *= 0.5;
    } else if climbing {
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
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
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
    let horizontal = mob.horizontal_collision() == Some(true);
    let vertical = mob.vertical_collision() == Some(true);
    let p = pos(v.position);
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
    // EntityBananaSlug.tick checks the axes separately: a lateral impact
    // below a low roof is not a ceiling hit, and a floor landing detaches.
    let face = attachment(v.on_ground, water || lava, vertical, sides);
    let climbing = face != Face::Down && (horizontal || vertical);
    ai.set_climbing(mob, climbing);
    m.set_no_gravity(mob, face == Face::Up);
    if face != Face::Down {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: motion(face, climbing, v.motion),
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
pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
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
    let at =
        items::nearest_player(world, mob, 10., |player| LURE.attracts(player)).map(|(_, at)| at);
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
            ai.walk_to(mob, at, LURE.speed);
        }
    }
    false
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
    ] {
        m.require_extension(ext)?;
    }
    let e = entities::require()?;
    e.require_extension(EntitiesExtension::WaterContact)?;
    e.require_extension(EntitiesExtension::Movement)?;
    e.require_extension(EntitiesExtension::VerticalCollision)?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::FlightAndClimbing)?;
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
    ai.add_goal(
        reg,
        &Goal {
            kind: KIND,
            key: TEMPT,
            priority: LURE.priority,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    super::release_goals::register(reg, KIND)?;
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
    use super::{Face, attachment, motion};

    #[test]
    fn grounded_or_submerged_slugs_detach_even_after_vertical_impact() {
        let sides = [(Face::North, 0.8), (Face::East, 0.6)];
        assert_eq!(attachment(true, false, true, sides), Face::Down);
        assert_eq!(attachment(false, true, true, sides), Face::Down);
        assert_eq!(attachment(false, false, true, sides), Face::Up);
        assert_eq!(attachment(false, false, false, sides), Face::East);
        assert_eq!(attachment(false, false, false, []), Face::Down);
    }

    #[test]
    fn wall_contact_does_not_inject_an_upward_jump() {
        let falling = [0.2, -0.5, 0.1];
        assert_eq!(motion(Face::East, true, falling), [0.2, -0.25, 0.1]);
        assert!(motion(Face::East, false, falling)[0] > falling[0]);
        assert_eq!(motion(Face::Up, true, falling), [0.2, -0.2, 0.1]);
        assert_eq!(motion(Face::Down, false, falling), falling);
    }
}
