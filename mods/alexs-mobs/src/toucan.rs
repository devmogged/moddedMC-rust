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
pub const TEMPT: u64 = 64801;
pub const WANDER: u64 = 64802;
pub const ITEMS: u64 = 64803;
pub const PLANT: u64 = 64804;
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
    fn eat(&mut self, id: &str, golden: bool, enchanted: bool) {
        if golden {
            self.golden = 12000;
        } else if enchanted {
            self.golden = -1;
            self.enchanted = true;
        }
        self.sapling = sapling_for(id).map(str::to_owned);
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
}
fn sapling_for(id: &str) -> Option<&'static str> {
    match id {
        "minecraft:apple" | "minecraft:golden_apple" | "minecraft:enchanted_golden_apple" => {
            Some("minecraft:oak_sapling")
        }
        "alexsmobs:banana" => Some("minecraft:jungle_sapling"),
        _ => None,
    }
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
    let mut s = State::load(mob);
    if sapling_for(&id).is_none() || !s.held.is_empty() {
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
    if !s.save(mob) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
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
            && sapling_for(&id).is_some()
        {
            m.heal(mob, 4.);
            super::desert::mob_sound(world, mob, "minecraft:entity.generic.eat", 1.);
            if let Ok(fx) = effects::require() {
                fx.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
            }
            s.eat(&id, items::tagged(GOLD, &id), items::tagged(ENCHANTED, &id));
            s.held.clear();
            s.held_ticks = 0;
        }
    } else {
        s.held_ticks = 0;
    }
    if let Ok(p) = mobs::require_presentation() {
        let sam = mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.name(mob))
            .is_some_and(|name| name.to_lowercase().contains("sam"));
        let variant = if s.golden() {
            "gold"
        } else if sam {
            "sam"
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
        WorldExtension::CompareState,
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
