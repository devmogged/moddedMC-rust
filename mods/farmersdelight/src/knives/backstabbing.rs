use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::ENTITY_PLAYER,
    content::World,
    effects::{self, Effects, SOUND_BLOCKS},
    entities::{self, Entities, Entity},
    equipment::{self, Equipment},
    mob_ai::{self, MobAi, MobAiExtension},
    stacks::{self, ItemStacks, StacksExtension},
};

const ID: &str = "farmersdelight:backstabbing";
const BASE_MULTIPLIER: f32 = 1.4;
const PER_LEVEL_ABOVE_FIRST: f32 = 0.2;

struct Host {
    equipment: Equipment,
    stacks: ItemStacks,
    entities: Entities,
    mob_ai: MobAi,
    effects: Effects,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let equipment = equipment::require()?;
    equipment.require_causing_weapon_hurt()?;
    equipment.require_living_hands()?;
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::Component)?;
    let mob_ai = mob_ai::require()?;
    mob_ai.require_extension(MobAiExtension::DamageSource)?;
    let _ = HOST.set(Host {
        equipment,
        stacks,
        entities: entities::require()?,
        mob_ai,
        effects: effects::require()?,
    });
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>, item: &str) -> Result<(), RegistrationError> {
    HOST.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .equipment
        .on_causing_weapon_hurt(reg, item, damage)
}

fn bonus(
    host: &Host,
    world: World<'_>,
    attacker: Entity<'_>,
    target: Entity<'_>,
) -> Option<(f32, [f64; 3])> {
    let attacker_view = attacker.view()?;
    let target = target.view()?;
    let (_, direct) = host.mob_ai.damage_source()?;
    let source = if direct < 0 || direct == attacker.id() {
        attacker_view.position
    } else {
        host.entities.with_entity(world, direct, |entity| {
            entity.view().map(|view| view.position)
        })??
    };
    let [dx, dy, dz] = std::array::from_fn(|axis| source[axis] - target.position[axis]);
    let distance = (dx * dx + dy * dy + dz * dz).sqrt();
    if distance < 1.0e-4 {
        return None;
    }
    let yaw = if target.kind & ENTITY_PLAYER != 0 {
        target.yaw
    } else {
        target.head_yaw
    };
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let pitch_cos = f64::from(target.pitch).to_radians().cos();
    if (-dx * sin + dz * cos) * pitch_cos / distance >= -0.5 {
        return None;
    }

    let stack = host.equipment.living_held_stack(attacker, true)?;
    let encoded = host.stacks.component(&stack, "minecraft:enchantments")?;
    let mut root: HashMap<String, Value> = fastnbt::from_bytes(&encoded).ok()?;
    let Value::Compound(levels) = root.remove("value")? else {
        return None;
    };
    let levels = match levels.get("levels") {
        Some(Value::Compound(nested)) => nested,
        Some(_) => return None,
        None => &levels,
    };
    let level = match levels.get(ID)? {
        Value::Byte(level) => i32::from(*level),
        Value::Short(level) => i32::from(*level),
        Value::Int(level) => *level,
        _ => return None,
    };
    if level < 1 {
        return None;
    }
    Some((
        BASE_MULTIPLIER + PER_LEVEL_ABOVE_FIRST * (level - 1) as f32,
        attacker_view.position,
    ))
}

fn damage(
    world: World<'_>,
    _: &str,
    attacker: Entity<'_>,
    target: Entity<'_>,
    _: &str,
    amount: f32,
) -> f32 {
    if amount <= 0.0 {
        return amount;
    }
    let Some(host) = HOST.get() else {
        return amount;
    };
    let Some((multiplier, position)) = bonus(host, world, attacker, target) else {
        return amount;
    };
    host.effects.play_sound(
        world,
        position,
        "minecraft:entity.player.attack.crit",
        SOUND_BLOCKS,
        1.0,
        1.0,
    );
    amount * multiplier
}
