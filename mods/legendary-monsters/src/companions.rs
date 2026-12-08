//! Ownership and commands shared by the released Legendary Monsters companions.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entity,
    interaction::{Stack, UseMob, UseResult},
    mob_ai::{Goal, goal_control, goal_phase, native_goal_kind},
    mobs::Mob,
    stacks::{self, ItemStacks},
};

use crate::{ENTITIES, INTERACTION, MOB_AI, MOBS};

pub const SKELORAPTOR: &str = "legendary_monsters:skeloraptor";
pub const MOSSY_GOLEM: &str = "legendary_monsters:mossy_golem";
pub const GUARD: &str = "legendary_monsters:guard";
pub const KNIGHT: &str = "legendary_monsters:knights_armor";

const COMMAND_GOAL: u64 = 0x4c4d_5045_5400;
const FOLLOW_START_SQUARED: f64 = 100.0;
const FOLLOW_STOP_SQUARED: f64 = 4.0;
const FOLLOW_SPEED: f64 = 4.0;
static STACKS: OnceLock<ItemStacks> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = STACKS.set(stacks::require()?);
    Ok(())
}

#[derive(Clone, Copy)]
struct Ownership {
    owner: [u8; 16],
    command: u8,
}

impl Ownership {
    fn read(mob: Entity<'_>) -> Option<Self> {
        let data = MOBS.get()?.state(mob)?;
        let [b'L', b'M', b'P', 1, owner @ .., command] = data.as_slice() else {
            return None;
        };
        (*command <= 3).then_some(Self {
            owner: owner.try_into().ok()?,
            command: *command,
        })
    }

    fn save(self, mob: Entity<'_>) -> bool {
        let mut bytes = [0; 21];
        bytes[..4].copy_from_slice(b"LMP\x01");
        bytes[4..20].copy_from_slice(&self.owner);
        bytes[20] = self.command;
        MOBS.get().is_some_and(|mobs| mobs.set_state(mob, &bytes))
    }
}

pub fn summoner(item: &str) -> Option<(&'static str, i32)> {
    match item {
        "legendary_monsters:totem_of_moss" => Some((MOSSY_GOLEM, 2)),
        "legendary_monsters:guard_summoner" => Some((GUARD, 3)),
        "legendary_monsters:knight_summoner" => Some((KNIGHT, 3)),
        _ => None,
    }
}

pub fn bind_owner(mob: Entity<'_>, owner: [u8; 16]) -> bool {
    Ownership { owner, command: 0 }.save(mob)
}

pub fn command(mob: Entity<'_>) -> Option<u8> {
    Ownership::read(mob).map(|state| state.command)
}

pub fn owner(mob: Entity<'_>) -> Option<[u8; 16]> {
    Ownership::read(mob).map(|state| state.owner)
}

fn item(stack: &Stack<'_>) -> Option<String> {
    let fields: HashMap<String, Value> = fastnbt::from_bytes(&stack.read()?).ok()?;
    match fields.get("id")? {
        Value::String(id) => Some(id.clone()),
        _ => None,
    }
}

fn death(world: World<'_>, mob: Entity<'_>) {
    let (Some(mobs), Some(stacks), Some(view)) = (MOBS.get(), STACKS.get(), mob.view()) else {
        return;
    };
    let item = match mobs.kind(mob) {
        Some(GUARD) => "legendary_monsters:deactivated_guard_summoner",
        Some(KNIGHT) => "legendary_monsters:deactivated_knight_summoner",
        _ => return,
    };
    let stack = crate::equipment::compound([
        ("id", Value::String(item.to_owned())),
        ("count", Value::Int(1)),
    ]);
    if let Ok(bytes) = fastnbt::to_bytes(&stack) {
        stacks.spawn(world, view.position, [0.0, 0.2, 0.0], &bytes);
    }
}

fn use_mob(context: &mut UseMob<'_>) -> UseResult {
    let (Some(mobs), Some(ai), Some(player), Some(mob)) =
        (MOBS.get(), MOB_AI.get(), context.player, context.mob)
    else {
        return UseResult::Fail;
    };
    let (Some(kind), Some(player_uuid)) = (mobs.kind(mob), mobs.uuid(player)) else {
        return UseResult::Fail;
    };
    let state = Ownership::read(mob);
    let world = context.world;
    let skeloraptor = kind == SKELORAPTOR;
    if matches!(kind, KNIGHT | GUARD) && !context.sneaking {
        return UseResult::Fail;
    }
    if let Some(mut state) = state
        && state.owner == player_uuid
        && (context.sneaking || kind == MOSSY_GOLEM)
    {
        state.command = (state.command + 1) % if skeloraptor { 3 } else { 4 };
        if !state.save(mob) {
            return UseResult::Fail;
        }
        ai.stop(mob);
        return UseResult::Consume;
    }
    if !skeloraptor {
        return UseResult::Pass;
    }
    let food = item(&context.stack).is_some_and(|id| {
        matches!(
            id.as_str(),
            "minecraft:beef"
                | "minecraft:mutton"
                | "minecraft:porkchop"
                | "minecraft:chicken"
                | "minecraft:rabbit"
        )
    });
    if food && state.is_none() {
        let success = world.random_int(3) == Some(0) && bind_owner(mob, player_uuid);
        if success {
            ai.stop(mob);
            ai.set_target(world, mob, None);
        }
        if !context.creative {
            context.stack.shrink(1);
        }
        mobs.make_persistent(mob);
        mobs.tame_effect(world, mob, success);
        return UseResult::Consume;
    }
    if food && mobs.feed_breeding(mob, player, &mut context.stack) {
        return UseResult::Consume;
    }
    if state.is_some_and(|state| state.command != 1)
        && mobs.age(mob).is_some_and(|age| age >= 0)
        && mobs.passengers(mob).is_empty()
        && player.start_riding(mob.id(), false)
    {
        return UseResult::Success;
    }
    UseResult::Fail
}

pub const fn owns_goal(key: u64) -> bool {
    key == COMMAND_GOAL
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(state), Some(mobs), Some(ai), Some(entities), Some(view)) = (
        Ownership::read(mob),
        MOBS.get(),
        MOB_AI.get(),
        ENTITIES.get(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP || state.command == 1 {
        if matches!(phase, goal_phase::START | goal_phase::STOP) {
            ai.stop(mob);
        }
        return state.command == 1;
    }
    if state.command == 2
        || state.command == 3 && mobs.kind(mob) == Some(MOSSY_GOLEM)
        || !mobs.passengers(mob).is_empty()
    {
        return false;
    }
    let Some(owner) = mobs.by_uuid(world, &state.owner).and_then(|id| {
        entities
            .with_entity(world, id, |owner| owner.view())
            .flatten()
    }) else {
        return false;
    };
    let distance = view
        .position
        .into_iter()
        .zip(owner.position)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>();
    match phase {
        goal_phase::CAN_START => distance >= FOLLOW_START_SQUARED,
        goal_phase::CONTINUE => distance > FOLLOW_STOP_SQUARED,
        goal_phase::START => {
            ai.walk_to(mob, owner.position, FOLLOW_SPEED);
            false
        }
        goal_phase::TICK if moddedmc_api::tick_count().is_multiple_of(10) => {
            ai.walk_to(mob, owner.position, FOLLOW_SPEED);
            false
        }
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let mobs = MOBS.get().ok_or(missing)?;
    let entities = ENTITIES.get().ok_or(missing)?;
    let ai = MOB_AI.get().ok_or(missing)?;
    let interaction = INTERACTION.get().ok_or(missing)?;
    // ModEntities and each species' createAttributes in 2.2.4.
    for (id, carrier, width, height, health, armor, resistance, follow, damage, knockback) in [
        (
            SKELORAPTOR,
            "minecraft:wolf",
            1.25,
            2.6,
            60.0,
            10.0,
            1.0,
            30.0,
            2.0,
            0.5,
        ),
        (
            MOSSY_GOLEM,
            "minecraft:iron_golem",
            1.0,
            1.2,
            60.0,
            6.0,
            0.5,
            14.0,
            16.0,
            0.5,
        ),
        (
            GUARD,
            "minecraft:wither_skeleton",
            1.0,
            2.5,
            140.0,
            14.0,
            f64::from(0.7_f32),
            30.0,
            18.0,
            1.0,
        ),
        (
            KNIGHT,
            "minecraft:wither_skeleton",
            1.0,
            2.5,
            120.0,
            14.0,
            f64::from(0.7_f32),
            30.0,
            18.0,
            1.0,
        ),
    ] {
        let mut attributes = vec![
            ("minecraft:max_health", health),
            ("minecraft:armor", armor),
            ("minecraft:knockback_resistance", resistance),
            ("minecraft:follow_range", follow),
            ("minecraft:attack_damage", damage),
            ("minecraft:attack_knockback", knockback),
            ("minecraft:movement_speed", f64::from(0.1_f32)),
        ];
        if id == SKELORAPTOR {
            attributes.push(("minecraft:jump_strength", 0.9));
        }
        mobs.add_mob(
            registry,
            &Mob {
                id,
                carrier,
                attributes: &attributes,
            },
        )?;
        entities.mob_geometry(registry, id, [width, height, height * 0.85], false, "")?;
        ai.replace_goals(registry, id)?;
        if id == SKELORAPTOR {
            crate::skeloraptor::register(registry)?;
        }
        if id == MOSSY_GOLEM {
            crate::mossy_golem::register(registry)?;
        }
        ai.add_goal(
            registry,
            &Goal {
                kind: id,
                key: COMMAND_GOAL,
                priority: 2,
                controls: goal_control::MOVE,
            },
        )?;
        ai.add_navigation_goal(
            registry,
            id,
            native_goal_kind::WATER_AVOIDING_WANDER,
            3,
            3.0,
        )?;
        interaction.on_use_mob(registry, id, use_mob)?;
    }
    mobs.on_death(registry, GUARD, death)?;
    mobs.on_death(registry, KNIGHT, death)?;
    Ok(())
}
