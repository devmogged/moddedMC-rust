//! Alex's Mobs 1.22.9: rhinoceros.
use super::{pack2_items as items, random};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{
        self, Goal, goal_control, goal_phase, native_goal_kind as native,
        native_target_predicate as predicate,
    },
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};

pub const KIND: &str = "alexsmobs:rhinoceros";
pub const MELEE: u64 = 0x5248_1001;
pub const TEMPT: u64 = 0x5248_1002;
pub const WANDER: u64 = 0x5248_1003;
const BIOMES: &str = "#minecraft:is_savanna|terralith:arid_highlands|terralith:brushland|terralith:fractured_savanna|terralith:savanna_badlands|terralith:savanna_slopes|terralith:shrubland|terralith:red_oasis";
const FOOD: &str = "alexsmobs:rhinoceros_foodstuffs";
const BREED: &str = "alexsmobs:rhinoceros_breedables";
const WIDTH: f64 = 2.3_f32 as f64;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Animation {
    #[default]
    None,
    Ears,
    Grass,
    Fling,
    Slash,
}
impl Animation {
    fn duration(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Ears => 20,
            Self::Grass => 35,
            Self::Fling => 15,
            Self::Slash => 30,
        }
    }
    fn strike(self, frame: u8) -> Option<f32> {
        match (self, frame) {
            (Self::Fling, 5..=8) => Some(0.),
            (Self::Slash, 9..=11) => Some(-90.),
            (Self::Slash, 19..=21) => Some(90.),
            _ => None,
        }
    }
    fn pose(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Ears => "flick_ears",
            Self::Grass => "eat_grass",
            Self::Fling => "fling",
            Self::Slash => "slash",
        }
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Potion {
    id: String,
    duration: i32,
    amplifier: u8,
    hits: u8,
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct State {
    trusted: [Option<[u8; 16]>; 2],
    owner_history: [[Option<i64>; 2]; 2],
    last_hurt: Option<i32>,
    potion: Option<Potion>,
    animation: Animation,
    frame: u8,
    target_priority: u8,
    wander: Option<[f64; 3]>,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        mobs::require().is_ok_and(|m| serde_json::to_vec(self).is_ok_and(|b| m.set_state(mob, &b)))
    }
    fn trusts(&self, uuid: [u8; 16]) -> bool {
        self.trusted.contains(&Some(uuid))
    }
    fn trust(&mut self, uuid: [u8; 16]) {
        if !self.trusts(uuid) {
            let slot = usize::from(self.trusted[0].is_some());
            self.trusted[slot] = Some(uuid);
            self.owner_history[slot] = [None; 2];
        }
    }
    fn start(&mut self, animation: Animation) {
        if self.animation == Animation::None {
            self.animation = animation;
            self.frame = 0;
        }
    }
    fn advance(&mut self) {
        if self.animation != Animation::None {
            self.frame += 1;
            if self.frame >= self.animation.duration() {
                self.animation = Animation::None;
                self.frame = 0;
            }
        }
    }
}
fn potion_exhausted(hits: u8, roll: u64) -> bool {
    hits > 20 || (hits > 15 && roll == 0)
}
fn launch(
    yaw: f32,
    angle: f32,
    motion: [f64; 3],
    resistance: f64,
    scale: f64,
    roll: f64,
) -> [f64; 3] {
    let rotation = f64::from(180. + angle + yaw).to_radians();
    let strength = 1. + roll * 0.5 * scale;
    let horizontal = strength * (1. - resistance);
    [
        motion[0] + rotation.sin() * horizontal,
        strength * 0.3,
        motion[2] - rotation.cos() * horizontal,
    ]
}
fn raider(e: Entity<'_>) -> bool {
    matches!(
        e.registry_id(),
        "minecraft:pillager"
            | "minecraft:vindicator"
            | "minecraft:evoker"
            | "minecraft:ravager"
            | "minecraft:witch"
            | "minecraft:illusioner"
    )
}
fn baby(e: Entity<'_>) -> bool {
    mobs::require()
        .ok()
        .and_then(|m| m.age(e))
        .is_some_and(|a| a < 0)
}
fn allied(m: mobs::Mobs, mob: Entity<'_>, other: Entity<'_>, s: &State) -> bool {
    m.allied(mob, other)
        || m.uuid(other).is_some_and(|u| s.trusts(u))
        || m.pet_owner(other).is_some_and(|u| s.trusts(u))
}
fn valid(mob: Entity<'_>, other: Entity<'_>, s: &State) -> bool {
    let (Ok(m), Ok(g)) = (mobs::require(), mob_ai::require_goal_control()) else {
        return false;
    };
    other.id() != mob.id()
        && !allied(m, mob, other, s)
        && !matches!(m.game_mode(other), Some(1 | 3))
        && g.target_predicates(mob, other.id()) & predicate::CAN_ATTACK != 0
}
fn visible(mob: Entity<'_>, id: i32) -> bool {
    mob_ai::require_goal_control()
        .is_ok_and(|g| g.target_predicates(mob, id) & predicate::LINE_OF_SIGHT != 0)
}
fn target_in_range(priority: u8, follow_range: f64, distance: f64) -> bool {
    distance <= if priority == 3 { 3. } else { follow_range }
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    if baby(mob) {
        ai.set_target(world, mob, None);
        s.target_priority = 0;
        // AnimalAIHurtByTargetNotBaby alerts nearby adults instead of fighting.
        if let Some((id, stamp)) = ai.last_hurt_by(mob)
            && s.last_hurt != Some(stamp)
        {
            s.last_hurt = Some(stamp);
            for other in es.entities_in(
                world,
                v.position.map(|x| x - 32.),
                v.position.map(|x| x + 32.),
                mob.id(),
            ) {
                es.with_entity(world, other, |adult| {
                    if m.kind(adult) == Some(KIND) && !baby(adult) && ai.target(adult).is_none() {
                        let mut state = State::load(adult);
                        if es
                            .with_entity(world, id, |enemy| valid(adult, enemy, &state))
                            .unwrap_or(false)
                        {
                            ai.set_target(world, adult, Some(id));
                            state.target_priority = 4;
                            state.save(adult);
                        }
                    }
                });
            }
        }
        return;
    }
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(32.);
    let acceptable = |id, state: &State, priority| {
        es.with_entity(world, id, |e| {
            valid(mob, e, state)
                && e.view().is_some_and(|t| {
                    target_in_range(priority, range, items::distance(v.position, t.position))
                })
        })
        .unwrap_or(false)
    };
    if ai
        .target(mob)
        .is_none_or(|id| !acceptable(id, s, s.target_priority))
    {
        ai.set_target(world, mob, None);
        s.target_priority = 0;
    }
    if random(10) == 0 && s.target_priority != 1 {
        for slot in 0..2 {
            let Some(id) = s.trusted[slot].and_then(|u| m.by_uuid(world, &u)) else {
                continue;
            };
            let Some(history) =
                es.with_entity(world, id, |e| [m.last_hurt_by_mob(e), m.last_hurt_mob(e)])
            else {
                continue;
            };
            for (direction, hit) in history.into_iter().enumerate() {
                if let Some((id, stamp)) = hit
                    && s.owner_history[slot][direction] != Some(stamp)
                {
                    s.owner_history[slot][direction] = Some(stamp);
                    if acceptable(id, s, 1) {
                        ai.set_target(world, mob, Some(id));
                        s.target_priority = 1;
                        return;
                    }
                }
            }
        }
    }
    if (s.target_priority == 0 || s.target_priority > 2)
        && random(50) == 0
        && let Some((id, _)) = items::nearest(world, mob, range, |e| {
            raider(e) && valid(mob, e, s) && visible(mob, e.id())
        })
    {
        ai.set_target(world, mob, Some(id));
        s.target_priority = 2;
        return;
    }
    if (s.target_priority == 0 || s.target_priority > 3)
        && s.trusted[0].is_none()
        && m.is_in_love(mob) != Some(true)
        && random(80) == 0
        && let Some((id, _)) = items::nearest(world, mob, 3., |e| {
            e.registry_id() == "minecraft:player" && valid(mob, e, s) && visible(mob, e.id())
        })
    {
        ai.set_target(world, mob, Some(id));
        s.target_priority = 3;
        return;
    }
    if s.target_priority == 0
        && let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hurt != Some(stamp)
    {
        s.last_hurt = Some(stamp);
        if acceptable(id, s, 4) {
            ai.set_target(world, mob, Some(id));
            s.target_priority = 4;
        }
    }
}
fn strike(
    world: World<'_>,
    mob: Entity<'_>,
    other: Entity<'_>,
    s: &mut State,
    damage: f32,
    angle: f32,
    scale: f64,
) {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return;
    };
    ai.attack(world, mob, other.id(), damage);
    if let Some(p) = &mut s.potion {
        if let Ok(fx) = effects::require()
            && fx.has_effect(other, &p.id) == Some(false)
            && other.add_effect(&p.id, p.duration, p.amplifier, false, true)
        {
            p.hits += 1;
        }
        if potion_exhausted(p.hits, random(3)) {
            s.potion = None;
        }
    }
    let resistance = other
        .attribute_value("minecraft:knockback_resistance")
        .unwrap_or(0.);
    other.change(&EntityChange {
        mask: abi::SET_MOTION | abi::SET_ON_GROUND,
        motion: launch(
            v.yaw,
            angle,
            v.motion,
            resistance,
            scale,
            random(10000) as f64 / 10000.,
        ),
        on_ground: false,
        ..Default::default()
    });
}
fn grass_state(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    content::require()
        .ok()?
        .describe_state(state[0])?
        .starts_with("minecraft:grass_block")
        .then_some(state[0])
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    grass_state(
        world,
        Pos {
            y: check.position.y - 1,
            ..check.position
        },
    )
    .is_some()
        && world
            .raw_brightness(check.position, 0)
            .is_some_and(|light| light > 8)
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    mob.set_step_height(1.1_f32 as f64);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::FOLLOW_PARENT, 5, 1.1, ""),
            (native::LOOK_AT_ENTITY, 8, 15., "minecraft:player"),
            (native::LOOK_AROUND, 8, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
        if baby(mob) {
            g.add(mob, native::ESCAPE_DANGER, 2, 1.25, "");
        }
    }
    if !baby(mob)
        && mob.age().is_some_and(|a| a % 20 == 0)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.remove(mob, native::ESCAPE_DANGER, Some(2));
    }
    choose_target(world, mob, &mut s);
    s.advance();
    let target = ai.target(mob);
    let below = Pos {
        x: v.position[0].floor() as i32,
        y: v.position[1].floor() as i32 - 1,
        z: v.position[2].floor() as i32,
    };
    let mut angry = false;
    if let Some(id) = target {
        es.with_entity(world, id, |enemy| {
            let Some(t) = enemy.view() else { return };
            if !valid(mob, enemy, &s) {
                return;
            }
            let distance = items::distance(v.position, t.position);
            angry = distance < 20.;
            let sight = visible(mob, id);
            if sight {
                ai.look_at(mob, t.position);
            }
            if distance < WIDTH + 3. {
                s.start(if random(2) == 0 {
                    Animation::Slash
                } else {
                    Animation::Fling
                });
                if distance < WIDTH + 1.5
                    && sight
                    && let Some(angle) = s.animation.strike(s.frame)
                {
                    let damage = if raider(enemy) { 10. } else { 8. };
                    strike(world, mob, enemy, &mut s, damage, angle, 1.);
                    if let Some(body) = mob.body() {
                        for nearby in es.entities_in(
                            world,
                            body.min.map(|x| x - 1.),
                            body.max.map(|x| x + 1.),
                            mob.id(),
                        ) {
                            if nearby == id {
                                continue;
                            }
                            es.with_entity(world, nearby, |other| {
                                if other.flags() & entities::ENTITY_ALIVE != 0
                                    && other.view().is_some_and(|v| {
                                        v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER)
                                            != 0
                                    })
                                    && m.love_ticks(other).is_none()
                                    && !allied(m, mob, other, &s)
                                {
                                    strike(
                                        world,
                                        mob,
                                        other,
                                        &mut s,
                                        (damage - 5.).max(1.),
                                        angle,
                                        0.5,
                                    );
                                }
                            });
                        }
                    }
                }
            }
        });
    } else if s.animation == Animation::None {
        if v.motion.iter().map(|x| x * x).sum::<f64>() < 0.03
            && random(500) == 0
            && grass_state(world, below).is_some()
        {
            s.start(Animation::Grass);
        } else if random(200) == 0 {
            s.start(Animation::Ears);
        }
    }
    if s.animation == Animation::Grass
        && s.frame == 30
        && let Some(grass) = grass_state(world, below)
        && let Some(dirt) = content::require()
            .ok()
            .and_then(|c| c.state("minecraft:dirt"))
        && super::replace_block(world, below, grass, dirt)
    {
        m.heal(mob, 10.);
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            s.animation.pose(),
            if angry { "angry" } else { "" },
        );
    }
    s.save(mob);
}
fn breed_food(item: &str) -> bool {
    items::tagged(BREED, item)
}
fn trust_food(item: &str) -> bool {
    items::tagged(FOOD, item)
}
fn tempting(e: Entity<'_>) -> bool {
    e.registry_id() == "minecraft:player"
        && [e.player_selected_slot(), Some(40)]
            .into_iter()
            .flatten()
            .filter_map(|slot| e.player_inventory_item(slot))
            .any(|item| breed_food(&item) || trust_food(&item))
}
pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | TEMPT | WANDER)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        if key == WANDER {
            s.wander = None;
            s.save(mob);
        }
        ai.stop(mob);
        return false;
    }
    if key == MELEE {
        let Some(id) = ai.target(mob) else {
            return false;
        };
        return es
            .with_entity(world, id, |enemy| {
                if !valid(mob, enemy, &s) || baby(mob) {
                    return false;
                }
                if phase == goal_phase::TICK
                    && let Some(t) = enemy.view()
                {
                    ai.look_at(mob, t.position);
                    if items::distance(v.position, t.position) >= WIDTH + 1.5 {
                        ai.walk_to(mob, t.position, 1.4);
                    } else {
                        ai.stop(mob);
                    }
                }
                matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
            })
            .unwrap_or(false);
    }
    if key == TEMPT {
        let Some((_, at)) = items::nearest(world, mob, 10., tempting) else {
            return false;
        };
        if phase == goal_phase::TICK {
            ai.look_at(mob, at);
            if items::distance(v.position, at) < 2.5 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, at, 1.);
            }
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if key != WANDER {
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            if random(90) != 0 || mob.vehicle().is_some() {
                return false;
            }
            s.wander = (0..10).find_map(|_| {
                let p = Pos {
                    x: v.position[0].floor() as i32 + random(37) as i32 - 18,
                    y: v.position[1].floor() as i32 + random(15) as i32 - 7,
                    z: v.position[2].floor() as i32 + random(37) as i32 - 18,
                };
                (world.block_solid(Pos { y: p.y - 1, ..p }) == Some(true)
                    && world.block_solid(p) == Some(false)
                    && world.block_solid(Pos { y: p.y + 1, ..p }) == Some(false)
                    && world.block_solid(Pos { y: p.y + 2, ..p }) == Some(false))
                .then_some([p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5])
            });
            s.save(mob);
            s.wander.is_some()
        }
        goal_phase::CONTINUE => s.wander.is_some() && ai.navigating(mob),
        goal_phase::START => {
            if let Some(at) = s.wander {
                ai.walk_to(mob, at, 1.);
            }
            false
        }
        _ => false,
    }
}
fn base_potion(raw: &[u8]) -> Option<(String, Vec<u8>)> {
    let mut nbt: super::MobNbt = fastnbt::from_bytes(raw).ok()?;
    let Value::Compound(components) = nbt.get_mut("components")? else {
        return None;
    };
    let Value::Compound(contents) = components.get_mut("minecraft:potion_contents")? else {
        return None;
    };
    let Value::String(id) = contents.get("potion")? else {
        return None;
    };
    let id = id.clone();
    // Java uses the base Potion's effects, not custom effects on the ItemStack.
    contents.remove("custom_effects");
    Some((id, fastnbt::to_bytes(&nbt).ok()?))
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(raw)) =
        (click.mob, click.player, mobs::require(), click.stack.read())
    else {
        return UseResult::Pass;
    };
    let Some(item) = items::item(&raw) else {
        return UseResult::Pass;
    };
    if breed_food(&item) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    let mut s = State::load(mob);
    let sound;
    let event;
    if !baby(mob)
        && matches!(
            item.as_str(),
            "minecraft:potion" | "minecraft:splash_potion" | "minecraft:lingering_potion"
        )
    {
        let Some((id, raw)) = base_potion(&raw) else {
            return UseResult::Pass;
        };
        let old = s.potion.clone();
        if id == "minecraft:water" {
            s.potion = None;
        } else {
            let Some(effect) = stacks::require_inspection()
                .ok()
                .and_then(|i| i.potion_effects(&raw))
                .and_then(|e| e.into_iter().next())
            else {
                return UseResult::Pass;
            };
            s.potion = Some(Potion {
                id: effect.id,
                duration: effect.duration,
                amplifier: effect.amplifier,
                hits: 0,
            });
        }
        if !s.save(mob) {
            return UseResult::Fail;
        }
        let bottle = super::MobNbt::from([
            ("id".into(), Value::String("minecraft:glass_bottle".into())),
            ("count".into(), Value::Int(1)),
        ]);
        if !fastnbt::to_bytes(&bottle).is_ok_and(|bytes| click.give(&bytes)) {
            s.potion = old;
            s.save(mob);
            return UseResult::Fail;
        }
        sound = "minecraft:item.dye.use";
        event = "minecraft:entity_interact";
    } else if trust_food(&item)
        && let Some(uuid) = m.uuid(player)
        && !s.trusts(uuid)
    {
        s.trust(uuid);
        if !s.save(mob) {
            return UseResult::Fail;
        }
        sound = "minecraft:entity.horse.eat";
        event = "minecraft:eat";
    } else if matches!(item.as_str(), "minecraft:bucket" | "minecraft:wheat") {
        // Cow carrier would otherwise allow milking or breeding on trust food.
        return UseResult::Fail;
    } else {
        return UseResult::Pass;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(click.world, v.position, sound, 7, 1., 1.);
        fx.emit_game_event(click.world, event, v.position, Some(mob.id()));
    }
    UseResult::Success
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/rhinoceros");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for e in [
        WorldExtension::DescribeState,
        WorldExtension::BlockSolid,
        WorldExtension::RawBrightness,
    ] {
        c.require_extension(e)?;
    }
    let m = mobs::require()?;
    for e in [
        MobsExtension::CombatHistory,
        MobsExtension::LogicalBreeding,
        MobsExtension::PetsSeats,
    ] {
        m.require_extension(e)?;
    }
    mobs::require_loot()?.require_select_default()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
    stacks::require_inspection()?;
    tags::require()?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_effect_flags()?;
    fx.require_game_events()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cow",
            attributes: &[
                ("minecraft:max_health", 60.),
                ("minecraft:attack_damage", 8.),
                ("minecraft:follow_range", 32.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:armor", 12.),
                ("minecraft:armor_toughness", 4.),
                ("minecraft:knockback_resistance", 0.9),
                ("minecraft:attack_knockback", 2.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [2.3, 2.4, 2.04], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 24,
            min_count: 3,
            max_count: 5,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (TEMPT, 4, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 6, goal_control::MOVE),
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
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:rhinoceros_idle",
        "alexsmobs:rhinoceros_hurt",
        "alexsmobs:rhinoceros_hurt",
        "alexsmobs:elephant_walk",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_food_and_empty_loot() {
        let breed: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/tags/item/rhinoceros_breedables.json"
        ))
        .unwrap();
        let trust: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/tags/item/rhinoceros_foodstuffs.json"
        ))
        .unwrap();
        let loot: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/loot_table/entities/rhinoceros.json"
        ))
        .unwrap();
        assert_eq!(
            breed["values"],
            serde_json::json!(["minecraft:dead_bush", "minecraft:short_grass"])
        );
        assert_eq!(trust["values"], serde_json::json!(["minecraft:wheat"]));
        assert_eq!(loot["pools"], serde_json::json!([]));
    }
    #[test]
    fn trust_retains_first_and_replaces_second() {
        let mut s = State::default();
        s.trust([1; 16]);
        s.trust([2; 16]);
        s.trust([1; 16]);
        s.trust([3; 16]);
        assert!(s.trusts([1; 16]) && s.trusts([3; 16]) && !s.trusts([2; 16]));
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.trusted, s.trusted);
    }
    #[test]
    fn proximity_target_retains_only_three_block_range() {
        assert!(target_in_range(3, 32., 3.));
        assert!(!target_in_range(3, 32., 3.01));
        for priority in [1, 2, 4] {
            assert!(target_in_range(priority, 32., 32.));
            assert!(!target_in_range(priority, 32., 32.01));
        }
        assert!(target_in_range(3, 2., 3.));
    }
    #[test]
    fn attack_windows_and_lengths() {
        for (animation, expected) in [
            (Animation::Fling, vec![(5, 0.), (6, 0.), (7, 0.), (8, 0.)]),
            (
                Animation::Slash,
                vec![
                    (9, -90.),
                    (10, -90.),
                    (11, -90.),
                    (19, 90.),
                    (20, 90.),
                    (21, 90.),
                ],
            ),
        ] {
            let mut s = State::default();
            s.start(animation);
            let mut hits = Vec::new();
            for _ in 0..animation.duration() {
                if let Some(angle) = s.animation.strike(s.frame) {
                    hits.push((s.frame, angle));
                }
                s.advance();
            }
            assert_eq!(hits, expected);
            assert!(s.animation == Animation::None);
        }
        assert_eq!(Animation::Grass.duration(), 35);
        assert_eq!(Animation::Ears.duration(), 20);
    }
    #[test]
    fn potion_wear_and_launch() {
        assert!(!potion_exhausted(15, 0));
        assert!(potion_exhausted(16, 0));
        assert!(!potion_exhausted(20, 1));
        assert!(potion_exhausted(21, 2));
        let motion = launch(0., 0., [0.; 3], 0.5, 1., 0.);
        assert!((motion[2] - 0.5).abs() < 1e-6);
        assert!((motion[1] - 0.3).abs() < 1e-6);
        let side = launch(0., -90., [0.; 3], 0., 0.5, 1.);
        assert!((side[0] - 1.25).abs() < 1e-6);
        assert!(side[2].abs() < 1e-6);
    }
}
