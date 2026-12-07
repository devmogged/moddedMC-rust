//! Toucan from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:toucan";
pub const TEMPT: u64 = 0x544F_5501;
pub const WANDER: u64 = 0x544F_5502;
pub const ITEMS: u64 = 0x544F_5503;
pub const PLANT: u64 = 0x544F_5504;
const BREED: &str = "alexsmobs:toucan_breedables";
const GOLD: &str = "alexsmobs:toucan_golden_foods";
const ENCHANTED: &str = "alexsmobs:toucan_enchanted_golden_foods";
const BIOMES: &str = "minecraft:jungle|minecraft:sparse_jungle|terralith:amethyst_canyon|terralith:amethyst_rainforest|terralith:jungle_mountains|terralith:rocky_jungle|terralith:tropical_jungle|terralith:skylands_summer";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    initialized: bool,
    variant: u8,
    golden: i32,
    enchanted: bool,
    sapling: Option<String>,
    held: Vec<u8>,
    held_ticks: u16,
    peck: u8,
    flying: bool,
    flight_ticks: u16,
    destination: Option<[f64; 3]>,
    flight_destination: bool,
    plant_pos: Option<[i32; 3]>,
    cooldown: u16,
    circle: u16,
    clockwise: bool,
    plant_ticks: u16,
    tempt_delay: u8,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        mobs::require().is_ok_and(|m| serde_json::to_vec(self).is_ok_and(|b| m.set_state(mob, &b)))
    }
    fn fly(&mut self, m: mobs::Mobs, mob: Entity<'_>, enabled: bool) {
        self.flying = enabled && m.age(mob).unwrap_or(0) >= 0;
        m.set_no_gravity(mob, self.flying);
        if !self.flying {
            self.flight_ticks = 0;
        }
    }
    fn golden(&self) -> bool {
        self.golden > 0 || self.golden == -1 || self.enchanted
    }
    fn eat(&mut self, sapling: String, golden: bool, enchanted: bool) {
        if golden {
            self.golden = 12000;
        } else if enchanted {
            self.golden = -1;
            self.enchanted = true;
        }
        self.sapling = Some(sapling);
    }
    fn planted(&mut self) {
        if !self.enchanted {
            self.sapling = None;
        }
    }
    fn peck(&mut self) {
        if self.peck == 0 {
            self.peck = 7;
        }
    }
    fn can_tempt(&mut self) -> bool {
        if self.tempt_delay == 0 {
            return true;
        }
        self.tempt_delay -= 1;
        false
    }
}
fn sapling_for(id: &str) -> Option<String> {
    super::config::toucan_sapling(id)
}

fn is_fruit(id: &str) -> bool {
    sapling_for(id).is_some_and(|sapling| {
        content::require().is_ok_and(|blocks| blocks.state(&sapling).is_some())
    })
}
fn pos(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}
fn read(world: World<'_>, p: Pos) -> Option<u32> {
    let mut out = [0];
    world.read(&[p], &mut out).then_some(out[0])
}
fn block_id(world: World<'_>, p: Pos) -> Option<String> {
    let desc = content::require().ok()?.describe_state(read(world, p)?)?;
    Some(desc.split('[').next()?.to_owned())
}
fn leaves(world: World<'_>, p: Pos) -> bool {
    block_id(world, p).is_some_and(|id| {
        tags::require().is_ok_and(|t| t.contains("block", "minecraft:leaves", &id))
    })
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    let below = Pos { y: p.y - 1, ..p };
    p.y >= 63
        && check.biome != "minecraft:bamboo_jungle"
        && world.fluid_id(p).as_deref() == Some("minecraft:empty")
        && (block_id(world, below).as_deref() == Some("minecraft:grass_block")
            || leaves(world, below))
}
fn spawned(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, _: bool) -> bool {
    State {
        initialized: true,
        variant: random(4) as u8,
        ..Default::default()
    }
    .save(mob)
}
fn bred(_: World<'_>, parent: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    State {
        initialized: true,
        variant: State::load(parent).variant,
        ..Default::default()
    }
    .save(baby);
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/toucan");
    }
    let mut s = State::load(mob);
    if !s.held.is_empty()
        && let (Ok(st), Some(v)) = (stacks::require(), mob.view())
        && st.spawn(world, v.position, [0.; 3], &s.held).is_some()
    {
        s.held.clear();
        s.save(mob);
    }
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(raw) = click.stack.read() else {
        return UseResult::Pass;
    };
    let Some(id) = items::item(&raw) else {
        return UseResult::Pass;
    };
    if items::tagged(BREED, &id) && m.feed_breeding(mob, player, &mut click.stack) {
        return UseResult::Success;
    }
    let before = m.state(mob).unwrap_or_default();
    let mut s = serde_json::from_slice::<State>(&before).unwrap_or_default();
    if !is_fruit(&id) || !s.held.is_empty() {
        return UseResult::Pass;
    }
    let Some(count) = stacks::require()
        .ok()
        .and_then(|st| st.info(&raw))
        .map(|info| info.count)
    else {
        return UseResult::Fail;
    };
    if count == 0 {
        return UseResult::Pass;
    }
    let Ok(mut nbt) = fastnbt::from_bytes::<super::MobNbt>(&raw) else {
        return UseResult::Fail;
    };
    nbt.insert("count".into(), fastnbt::Value::Int(1));
    let Ok(one) = fastnbt::to_bytes(&nbt) else {
        return UseResult::Fail;
    };
    s.held = one;
    s.held_ticks = 0;
    s.peck();
    let Ok(after) = serde_json::to_vec(&s) else {
        return UseResult::Fail;
    };
    let remaining = if count == 1 {
        Vec::new()
    } else {
        nbt.insert("count".into(), fastnbt::Value::Int(count as i32 - 1));
        let Ok(remaining) = fastnbt::to_bytes(&nbt) else {
            return UseResult::Fail;
        };
        remaining
    };
    let committed = if click.creative {
        m.set_state(mob, &after)
    } else {
        click.compare_hand_entity(&raw, &remaining, &before, &after)
    };
    if committed {
        items::sync_hand(mob, &s.held);
        UseResult::Success
    } else {
        UseResult::Fail
    }
}
fn ready_to_eat(ticks: u16) -> bool {
    ticks > 10
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::ESCAPE_DANGER, 1, 1.3, ""),
            (native::LOOK_AT_ENTITY, 7, 6., "minecraft:player"),
            (native::LOOK_AROUND, 9, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    if !s.initialized {
        s.initialized = true;
        s.variant = random(4) as u8;
    }
    if s.golden > 0 {
        s.golden -= 1;
    }
    s.peck = s.peck.saturating_sub(1);
    if s.flying {
        s.flight_ticks = s.flight_ticks.saturating_add(1);
        if m.age(mob).unwrap_or(0) < 0 || (v.on_ground && s.flight_ticks > 10) {
            s.fly(m, mob, false);
        } else if !v.on_ground && !mob.water_contact().is_some_and(|(w, _, b)| w || b) {
            let mut motion = v.motion;
            motion[1] *= 0.6;
            if block_id(world, pos(v.position)).as_deref() == Some("minecraft:vine") {
                let yaw = f64::from(v.yaw).to_radians();
                motion[0] -= yaw.sin() * 0.2;
                motion[1] += 0.4;
                motion[2] += yaw.cos() * 0.2;
            }
            mob.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion,
                ..Default::default()
            });
        }
    }
    m.set_no_gravity(mob, s.flying);
    if !s.held.is_empty() {
        s.held_ticks = s.held_ticks.saturating_add(1);
        if ready_to_eat(s.held_ticks)
            && let Some(id) = items::item(&s.held)
            && let Some(sapling) = sapling_for(&id)
        {
            m.heal(mob, 4.);
            super::desert::mob_sound(world, mob, "minecraft:entity.generic.eat", 1.);
            if let Ok(fx) = effects::require() {
                fx.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
            }
            if let (Ok(crafting), Ok(stacks)) =
                (moddedmc_api::crafting::require(), stacks::require())
                && let Some(remainder) = crafting.remainder(&s.held)
            {
                stacks.spawn(world, v.position, [0.; 3], &remainder);
            }
            s.eat(
                sapling,
                items::tagged(GOLD, &id),
                items::tagged(ENCHANTED, &id),
            );
            s.held.clear();
            items::sync_hand(mob, &[]);
            s.held_ticks = 0;
        }
    } else {
        s.held_ticks = 0;
    }
    if mob.age() == Some(1) && !s.held.is_empty() {
        items::sync_hand(mob, &s.held);
    }
    if let Ok(p) = mobs::require_presentation() {
        let sam = mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.name(mob))
            .is_some_and(|name| name.to_lowercase().contains("sam"));
        let variant = if sam {
            "sam"
        } else if s.golden() {
            "gold"
        } else {
            ["0", "1", "2", "3"][usize::from(s.variant.min(3))]
        };
        p.set(
            world,
            mob,
            if s.peck > 0 {
                "attack"
            } else if s.flying {
                "fly"
            } else {
                ""
            },
            variant,
        );
    }
    s.save(mob);
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for ext in [
        WorldExtension::DescribeState,
        WorldExtension::FluidId,
        WorldExtension::Surface,
        WorldExtension::Raycast,
        WorldExtension::BlockSolid,
        WorldExtension::Survival,
        WorldExtension::MovementProperties,
    ] {
        c.require_extension(ext)?;
    }
    let m = mobs::require()?;
    m.require_extension(MobsExtension::LogicalBreeding)?;
    m.require_extension(MobsExtension::OffspringInitialization)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    entities::require()?.require_extension(entities::EntitiesExtension::PlayerInventory)?;
    stacks::require()?.require_pickup()?;
    interaction::require()?
        .require_extension(interaction::InteractionExtension::HandEntityTransaction)?;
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
            carrier: "minecraft:cat",
            attributes: &[
                ("minecraft:max_health", 6.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.45, 0.45, 0.45 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 23,
            min_count: 5,
            max_count: 5,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_bred(reg, KIND, bred)?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (ITEMS, 1, goal_control::MOVE | goal_control::LOOK),
        (PLANT, 2, goal_control::MOVE | goal_control::LOOK),
        (TEMPT, 4, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 5, goal_control::MOVE),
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
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:toucan_idle",
        "alexsmobs:toucan_hurt",
        "alexsmobs:toucan_hurt",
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
fn steer(mob: Entity<'_>, at: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else {
        return;
    };
    let d = items::distance(v.position, at);
    let motion = if d < 0.45 {
        v.motion.map(|x| x * 0.5)
    } else {
        let mut motion =
            std::array::from_fn(|i| v.motion[i] + (at[i] - v.position[i]) * speed * 0.03 / d);
        motion[1] += mob
            .attribute_value("minecraft:movement_speed")
            .unwrap_or(0.2)
            * 0.36
            * (at[1] - v.position[1]).clamp(-1., 1.);
        motion
    };
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn visible(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> bool {
    let Some(v) = mob.view() else {
        return false;
    };
    let mut eye = v.position;
    eye[1] += mob.eye_height().unwrap_or(0.38);
    world
        .raycast(eye, at, Some(mob.id()))
        .is_some_and(|(b, _)| b.is_none() || b == Some(pos(at)))
}
fn ground(world: World<'_>, p: Pos) -> Option<Pos> {
    let mut p = p;
    while p.y > -64 {
        if world.block_solid(p)? || world.fluid_id(p)?.as_str() != "minecraft:empty" {
            return Some(p);
        }
        p.y -= 1;
    }
    None
}
fn over_water(world: World<'_>, p: Pos) -> bool {
    ground(world, p).is_none_or(|g| {
        g.y <= 0
            || world.fluid_id(g).as_deref() != Some("minecraft:empty")
            || block_id(world, g).as_deref() == Some("minecraft:vine")
    })
}
fn wander_destination(
    world: World<'_>,
    mob: Entity<'_>,
    flight: bool,
    landing: bool,
) -> Option<[f64; 3]> {
    let v = mob.view()?;
    if landing {
        let g = ground(world, pos(v.position))?;
        let at = center(Pos { y: g.y + 1, ..g });
        return visible(world, mob, at).then_some(at);
    }
    if flight {
        let radius = (7 + random(8)) as f64;
        let angle = f64::from(v.body_yaw).to_radians() + 3.15 + random(2001) as f64 / 1000. - 1.;
        let p = pos([
            v.position[0] - radius * angle.sin(),
            v.position[1],
            v.position[2] + radius * angle.cos(),
        ]);
        let g = ground(world, p)?;
        let height = if leaves(world, g) {
            1 + random(3)
        } else if v.position[1] - f64::from(g.y) > 9. {
            8 + random(4)
        } else {
            18 + random(6)
        };
        let at = center(Pos {
            y: g.y + height as i32,
            ..g
        });
        return (items::distance(v.position, at) > 1. && visible(world, mob, at)).then_some(at);
    }
    let p = pos(v.position);
    for _ in 0..15 {
        let x = p.x + random(33) as i32 - 16;
        let z = p.z + random(33) as i32 - 16;
        let y = world.surface_height(x, z, abi::heightmap::MOTION_BLOCKING)?;
        if (y - p.y).abs() <= 7 {
            let at = center(Pos { x, y, z });
            return Some(at);
        }
    }
    None
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| {
                    e.player_inventory_item(slot)
                        .is_some_and(|id| is_fruit(&id))
                })
    })
    .map(|(_, p)| p)
}
fn dropped(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let st = stacks::require().ok()?;
    items::nearest(world, mob, 16., |e| {
        e.view()
            .is_some_and(|v| v.kind & entities::ENTITY_ITEM != 0)
            && e.age().is_some_and(|a| a > 15)
            && st
                .entity_stack(e)
                .and_then(|b| items::item(&b))
                .is_some_and(|id| is_fruit(&id))
    })
}
fn item_goal(phase: u32, world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return false;
    };
    if !s.held.is_empty() {
        return false;
    }
    if phase == goal_phase::CAN_START && mob.vehicle().is_some() {
        return false;
    }
    let target = dropped(world, mob);
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return target.is_some();
    }
    if let Some((id, mut at)) = target {
        let dist = items::distance(v.position, at);
        if dist < 2. {
            s.peck();
        }
        if dist < 2_f64.sqrt()
            && let (Ok(es), Ok(st)) = (entities::require(), stacks::require())
        {
            es.with_entity(world, id, |e| {
                let Some(raw) = st.entity_stack(e) else {
                    return;
                };
                if !items::item(&raw).is_some_and(|id| is_fruit(&id)) {
                    return;
                }
                if let Some(one) = st.take_one(e, &raw) {
                    s.held = one;
                    s.held_ticks = 0;
                    s.peck();
                    s.fly(m, mob, true);
                    if !s.save(mob) {
                        st.spawn(world, at, [0.; 3], &s.held);
                        s.held.clear();
                    } else {
                        items::sync_hand(mob, &s.held);
                    }
                }
            });
        } else if dist > 8. || s.flying {
            s.fly(m, mob, true);
            if !visible(world, mob, at) {
                at[1] = v.position[1] + 1.;
            } else if (v.position[0] - at[0]).hypot(v.position[2] - at[2]) >= 5. {
                at[1] += 1.8;
            }
            if s.flying {
                steer(mob, at, 1.5);
            } else {
                ai.walk_to(mob, at, 1.5);
            }
        } else {
            ai.walk_to(mob, at, 1.5);
        }
    }
    s.save(mob);
    false
}
fn cooldown(golden: bool, enchanted: bool, roll: u64) -> u16 {
    if golden && !enchanted {
        50 + (roll % 40) as u16
    } else {
        200 + (roll % 200) as u16
    }
}
fn circle_ticks(golden: bool, roll: u64) -> u16 {
    (if golden { 20 } else { 100 }) + (roll % 100) as u16
}
fn plant_candidate(world: World<'_>, mob: Entity<'_>, sapling: u32) -> Option<[i32; 3]> {
    let p = pos(mob.view()?.position);
    for _ in 0..15 {
        let dest = Pos {
            x: p.x + random(10) as i32 - 8,
            y: p.y + random(8) as i32 - 4,
            z: p.z + random(16) as i32 - 8,
        };
        if world.can_survive(dest, sapling) == Some(true)
            && world
                .block_movement_properties(dest)
                .is_some_and(|b| b.replaceable)
            && block_id(
                world,
                Pos {
                    y: dest.y + 1,
                    ..dest
                },
            )
            .as_deref()
                == Some("minecraft:air")
            && visible(world, mob, center(dest))
        {
            return Some([dest.x, dest.y, dest.z]);
        }
    }
    None
}
fn plant_goal(phase: u32, world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    let (Ok(m), Ok(ai), Some(v), Ok(c)) = (
        mobs::require(),
        mob_ai::require(),
        mob.view(),
        content::require(),
    ) else {
        return false;
    };
    let Some(sapling) = s.sapling.as_deref().and_then(|id| c.state(id)) else {
        return false;
    };
    if phase == goal_phase::CAN_START {
        if s.cooldown > 0 {
            s.cooldown -= 1;
            s.save(mob);
            return false;
        }
        s.cooldown = cooldown(s.golden(), s.enchanted, random(200));
        s.plant_pos = plant_candidate(world, mob, sapling);
        s.circle = circle_ticks(s.golden(), random(100));
        s.clockwise = random(2) == 0;
        s.plant_ticks = 0;
        return s.save(mob) && s.plant_pos.is_some();
    }
    let Some([x, y, z]) = s.plant_pos else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return true;
    }
    let p = Pos { x, y, z };
    let at = center(p);
    s.circle = s.circle.saturating_sub(1);
    if items::distance(v.position, at) < 3_f64.sqrt() {
        s.fly(m, mob, false);
        s.peck();
        s.plant_ticks += 1;
        if s.plant_ticks > 60 {
            if world.can_survive(p, sapling) == Some(true)
                && world
                    .block_movement_properties(p)
                    .is_some_and(|b| b.replaceable)
                && world.write(&[abi::BlockUpdate {
                    position: p,
                    state: sapling,
                    flags: abi::UPDATE_ALL,
                }]) == 1
            {
                s.planted();
            }
            s.plant_pos = None;
            s.plant_ticks = 0;
        }
    } else {
        let up = if s.circle == 0 && (v.position[0] - at[0]).hypot(v.position[2] - at[2]) < 5. {
            0.
        } else {
            3.
        };
        let mut dest = [at[0], at[1] + up, at[2]];
        if s.circle > 0 {
            let angle =
                f64::from(s.circle) * 8_f64.to_radians() * if s.clockwise { -1. } else { 1. };
            dest[0] += 3. * angle.sin();
            dest[1] += 1. + up;
            dest[2] += 3. * angle.cos();
            if block_id(world, pos(dest)).as_deref() != Some("minecraft:air") {
                s.save(mob);
                return false;
            }
        }
        s.fly(m, mob, s.circle > 0 || visible(world, mob, at));
        if s.flying {
            steer(mob, dest, 1.);
        } else {
            ai.walk_to(mob, dest, 1.);
        }
    }
    s.save(mob);
    false
}
pub fn owns(key: u64) -> bool {
    matches!(key, TEMPT | WANDER | ITEMS | PLANT)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        if key == TEMPT {
            s.tempt_delay = 100;
        }
        if key == WANDER {
            s.destination = None;
        }
        if key == PLANT {
            s.plant_pos = None;
            s.plant_ticks = 0;
            s.circle = 0;
        }
        ai.stop(mob);
        s.save(mob);
        return false;
    }
    if key == ITEMS {
        return item_goal(phase, world, mob, &mut s);
    }
    if key == PLANT {
        return plant_goal(phase, world, mob, &mut s);
    }
    if key == TEMPT {
        if phase == goal_phase::CAN_START && !s.can_tempt() {
            s.save(mob);
            return false;
        }
        let at = tempting(world, mob);
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return at.is_some();
        }
        if let Some(at) = at {
            ai.look_at(mob, at);
            if items::distance(v.position, at) < 2.5 {
                ai.stop(mob);
            } else if s.flying {
                steer(mob, at, 1.);
            } else {
                ai.walk_to(mob, at, 1.);
            }
        }
        return false;
    }
    if key != WANDER {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if mob.vehicle().is_some() || s.sapling.is_some() || (!s.flying && random(45) != 0) {
            return false;
        }
        let water = over_water(world, pos(v.position));
        let over_leaves = ground(world, pos(v.position)).is_some_and(|g| {
            leaves(world, g) || block_id(world, g).as_deref() == Some("minecraft:vine")
        });
        let flight = m.age(mob).unwrap_or(0) >= 0
            && (water
                || if v.on_ground {
                    random(6) == 0
                } else {
                    random(5) != 0 && s.flight_ticks < 200
                });
        let landing = (!flight && !v.on_ground)
            || (flight
                && ((s.flight_ticks > 50 && over_leaves && !v.on_ground)
                    || (s.flight_ticks >= 200 && !water)));
        s.flight_destination = flight;
        s.destination = wander_destination(world, mob, flight, landing);
        return s.destination.is_some() && s.save(mob);
    }
    let Some(at) = s.destination else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return if s.flight_destination {
            s.flying && items::distance(v.position, at) > 2_f64.sqrt()
        } else {
            ai.navigating(mob) && mob.vehicle().is_none()
        };
    }
    if phase == goal_phase::START && s.flight_destination {
        s.fly(m, mob, true);
    }
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        if s.flying {
            steer(mob, at, 1.);
        } else {
            ai.walk_to(mob, at, 1.);
        }
        if !s.flight_destination && s.flying && v.on_ground {
            s.fly(m, mob, false);
        }
        s.save(mob);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temptation_waits_one_hundred_admission_checks() {
        let mut s = State {
            tempt_delay: 100,
            ..Default::default()
        };
        for _ in 0..100 {
            assert!(!s.can_tempt());
        }
        assert!(s.can_tempt());
    }
    #[test]
    fn feeding_and_planting_timing() {
        assert!(!ready_to_eat(10));
        assert!(ready_to_eat(11));
        assert_eq!(
            (cooldown(true, false, 0), cooldown(true, false, 39)),
            (50, 89)
        );
        assert_eq!(
            (cooldown(false, false, 0), cooldown(true, true, 199)),
            (200, 399)
        );
        assert_eq!(
            (circle_ticks(true, 99), circle_ticks(false, 99)),
            (119, 199)
        );
    }
    #[test]
    fn ordinary_and_enchanted_planting() {
        let mut s = State::default();
        s.eat("minecraft:oak_sapling".into(), true, false);
        assert_eq!(s.golden, 12000);
        assert!(s.golden());
        s.planted();
        assert!(s.sapling.is_none());
        s.eat("minecraft:oak_sapling".into(), false, true);
        assert_eq!(s.golden, -1);
        assert!(s.enchanted);
        s.planted();
        assert_eq!(s.sapling.as_deref(), Some("minecraft:oak_sapling"));
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(restored.golden());
        assert_eq!(restored.sapling, s.sapling);
    }
}
