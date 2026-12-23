//! Stage the item use so the projectile and ammo debit publish outside the hand callback.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    content::World,
    effects::SOUND_PLAYERS,
    entities::Entity,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult},
    native_entity::Spawn,
    player_transactions::SlotEdit,
};

use crate::{EFFECTS, ENTITIES, STACKS, logistics_package_entity, logistics_stock};

use super::{
    ID, MOBS, ammo, flight,
    projectile::{Flight, Sibling},
};

const OFFHAND: u32 = 40;
const SWAP: &str = "create:shaper_swap";
const WIDTH: f32 = 0.25;
const HEIGHT: f32 = 0.25;
const MAX_PROJECTILES_PER_SHOT: i32 = 64;

pub(super) fn random_float() -> f32 {
    const FLOAT_STEPS: u32 = 1 << 24;
    crate::belt_inventory::next_int(FLOAT_STEPS) as f32 / FLOAT_STEPS as f32
}

fn uuid() -> [u8; 16] {
    let words = logistics_stock::uuid();
    std::array::from_fn(|i| words[i / 4].to_be_bytes()[i % 4])
}

fn spawn_settings(uuid: [u8; 16], position: [f64; 3], data: &[u8]) -> Spawn<'_> {
    Spawn {
        uuid,
        position,
        width: WIDTH,
        height: HEIGHT,
        physics: false,
        data,
    }
}

pub(super) fn spawn_siblings(
    world: World<'_>,
    mobs: moddedmc_api::mobs::Mobs,
    shot: &mut Flight,
    position: [f64; 3],
) -> bool {
    if shot.siblings.is_empty() {
        return true;
    }
    let Some((actors, kind)) = logistics_package_entity::actor_binding() else {
        return false;
    };
    let mut sibling = shot.clone();
    sibling.recovery_chance = 0.0;
    sibling.siblings.clear();
    shot.siblings.retain(|pending| {
        if mobs.by_uuid(world, &pending.uuid).is_some() {
            return false;
        }
        sibling.motion = pending.motion;
        !sibling.encode().is_some_and(|data| {
            actors.spawn(&world, kind, &spawn_settings(pending.uuid, position, &data))
        })
    });
    shot.siblings.is_empty()
}
type Pending = HashMap<(usize, [u8; 16]), Shot>;
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static HAS_PENDING: AtomicBool = AtomicBool::new(false);

struct Shot {
    main_hand: bool,
    creative: bool,
    weapon_slot: u32,
    selected_slot: u32,
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    cannon: Vec<u8>,
}

pub(crate) fn use_item(context: &mut ItemUse<'_>) -> ItemUseResult {
    if context.phase != ItemUsePhase::Start {
        return ItemUseResult::Pass;
    }
    let Some(player) = context.player else {
        return ItemUseResult::Pass;
    };
    if queue(
        context.world,
        player,
        context.main_hand,
        context.creative,
        context.stack.read(),
    )
    .is_some()
    {
        ItemUseResult::Handled
    } else {
        ItemUseResult::Pass
    }
}

fn queue(
    world: World<'_>,
    player: Entity<'_>,
    main_hand: bool,
    creative: bool,
    cannon: Option<Vec<u8>>,
) -> Option<()> {
    let owner = MOBS.get()?.uuid(player)?;
    let main_slot = player.player_selected_slot()?;
    ammo::select(player, main_slot)?;
    let slot = if main_hand { main_slot } else { OFFHAND };
    let view = player.view()?;
    let mut eye = view.position;
    eye[1] += player.eye_height()?;
    let shot = Shot {
        main_hand,
        creative,
        weapon_slot: slot,
        selected_slot: main_slot,
        eye,
        yaw: view.yaw,
        pitch: view.pitch,
        cannon: cannon?,
    };
    PENDING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(Pending::new)
        .entry((world.id(), owner))
        .or_insert(shot);
    HAS_PENDING.store(true, Ordering::Release);
    Some(())
}

pub(crate) fn tick(world: World<'_>) {
    if !HAS_PENDING.load(Ordering::Acquire) {
        return;
    }
    let shots = {
        let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(pending) = pending.as_mut() else {
            HAS_PENDING.store(false, Ordering::Release);
            return;
        };
        let id = world.id();
        let shots = pending
            .extract_if(|(key, _), _| *key == id)
            .collect::<Vec<_>>();
        HAS_PENDING.store(!pending.is_empty(), Ordering::Release);
        shots
    };
    if shots.is_empty() {
        return;
    }
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let Some(mobs) = MOBS.get() else { return };
    for ((_, owner), shot) in shots {
        if let Some(id) = mobs.by_uuid(world, &owner) {
            entities.with_entity(world, id, |player| {
                let _ = launch(world, player, owner, shot);
            });
        }
    }
}

fn launch(world: World<'_>, player: Entity<'_>, owner: [u8; 16], shot: Shot) -> Option<()> {
    let mobs = *MOBS.get()?;
    let main_slot = player.player_selected_slot()?;
    if main_slot != shot.selected_slot
        || player.player_inventory_stack(shot.weapon_slot)? != shot.cannon
        || !player.player_item_ready(ID, 0)
        || mobs.game_mode(player) == Some(3)
    {
        return None;
    }
    let ammunition = ammo::select(player, main_slot)?;
    let mut equipped = equipped(player, main_slot, &shot)?;
    let main_hand = equipped.slot == main_slot;
    let cannon = fastnbt::from_bytes::<Value>(&equipped.stack).ok()?;
    let ty = ammunition.projectile_type;
    let (actors, kind) = logistics_package_entity::actor_binding()?;
    let reference = player.as_player()?;
    let right_arm = actors
        .player_profile(&reference)
        .and_then(|bytes| {
            fastnbt::from_bytes::<std::collections::HashMap<String, Value>>(&bytes).ok()
        })
        .is_none_or(|profile| profile.get("main_arm") != Some(&Value::Int(0)));
    let launch = flight::launch(shot.eye, shot.yaw, shot.pitch, main_hand, right_arm, &ty);
    if !(1..=MAX_PROJECTILES_PER_SHOT).contains(&ty.split) {
        return None;
    }
    let pitch = ty.sound_pitch + (random_float() - 0.5) / 4.0;
    let mut velocities = flight::spray(launch.velocity, ty.split, random_float).into_iter();
    let projectile = Flight {
        projectile_type: ammunition.type_id,
        owner,
        item: ammunition.item,
        motion: velocities.next()?,
        recovery_chance: ammo::recovery_chance(enchantment(&cannon, "create:potato_recovery")),
        age: 0,
        left_owner: false,
        stuck: None,
        siblings: velocities
            .map(|motion| Sibling {
                motion,
                uuid: uuid(),
            })
            .collect(),
    };
    let data = projectile.encode()?;
    let settings = spawn_settings(uuid(), launch.origin, &data);

    let mut air_warning = 0;
    let spawned = if shot.creative {
        if !actors.spawn(&world, kind, &settings) {
            return None;
        }
        let slots = slot_edits(&equipped.changes);
        if !slots.is_empty() {
            moddedmc_api::player_transactions::require()
                .ok()?
                .compare(world, player, &slots, None);
        }
        true
    } else {
        let uses = crate::server_settings::max_potato_cannon_shots();
        if let Some(debit) = crate::backtank::spend_tool_air(player, uses) {
            air_warning = debit.warnings();
            equipped
                .changes
                .insert(debit.slot, (debit.expected, debit.replacement));
        } else if uses > 0 && equipped.slot != ammunition.slot {
            let damage_input = equipped
                .changes
                .get(&equipped.slot)
                .map_or(equipped.stack.as_slice(), |(_, after)| after.as_slice());
            let damaged = STACKS.get()?.damage(damage_input, 1)?;
            if damaged != equipped.stack {
                equipped
                    .changes
                    .insert(equipped.slot, (equipped.stack, damaged));
            }
        }
        equipped.changes.insert(
            ammunition.slot,
            (ammunition.original, ammunition.replacement),
        );
        let slots = slot_edits(&equipped.changes);
        actors.spawn_player_journaled(&world, kind, &settings, player, &slots)
    };
    if !spawned {
        return None;
    }
    crate::backtank::PaidAir::play(world, player, air_warning);

    let cooldown = ammo::reload_ticks(ty.reload_ticks, equipped.dual);
    if cooldown > 0 {
        player.player_item_ready(ID, cooldown);
    }
    if let Some(effects) = EFFECTS.get() {
        effects.held_item_animation(player, "create:potato_cannon_shot", main_hand);
        effects.play_sound(
            world,
            launch.origin,
            "create:fwoomp",
            SOUND_PLAYERS,
            1.0,
            pitch,
        );
    }
    Some(())
}

type SlotChanges = BTreeMap<u32, (Vec<u8>, Vec<u8>)>;

struct Equipped {
    slot: u32,
    stack: Vec<u8>,
    dual: bool,
    changes: SlotChanges,
}

fn slot_edits(changes: &SlotChanges) -> Vec<SlotEdit<'_>> {
    changes
        .iter()
        .map(|(&slot, (expected, replacement))| SlotEdit {
            slot,
            expected,
            replacement,
        })
        .collect()
}

fn equipped(player: Entity<'_>, main_slot: u32, shot: &Shot) -> Option<Equipped> {
    let other = if shot.main_hand { OFFHAND } else { main_slot };
    let dual = player.player_inventory_item(other).as_deref() == Some(ID);
    let mut equipped = Equipped {
        slot: shot.weapon_slot,
        stack: shot.cannon.clone(),
        dual,
        changes: BTreeMap::new(),
    };
    if !dual && shot.main_hand {
        return Some(equipped);
    }

    let main = if shot.main_hand {
        shot.cannon.clone()
    } else if dual {
        player.player_inventory_stack(main_slot)?
    } else {
        Vec::new()
    };
    let off = if dual && shot.main_hand {
        player.player_inventory_stack(OFFHAND)?
    } else {
        shot.cannon.clone()
    };
    let main_marked = !main.is_empty() && has_swap(&main)?;
    let shoot_offhand = !shot.main_hand || main_marked;
    if shoot_offhand {
        equipped.slot = OFFHAND;
        equipped.stack.clone_from(&off);
        write_swap(&mut equipped.changes, main_slot, main, main_marked, false)?;
        write_swap(
            &mut equipped.changes,
            OFFHAND,
            off.clone(),
            has_swap(&off)?,
            false,
        )?;
    } else {
        write_swap(&mut equipped.changes, main_slot, main, false, true)?;
    }
    Some(equipped)
}

fn has_swap(bytes: &[u8]) -> Option<bool> {
    let stack = fastnbt::from_bytes::<HashMap<String, Value>>(bytes).ok()?;
    let Some(Value::Compound(parts)) = stack.get("components") else {
        return Some(false);
    };
    let Some(Value::Compound(custom)) = parts.get("minecraft:custom_data") else {
        return Some(false);
    };
    Some(custom.contains_key(SWAP))
}

fn write_swap(
    changes: &mut SlotChanges,
    slot: u32,
    before: Vec<u8>,
    marked: bool,
    set: bool,
) -> Option<()> {
    if set == marked {
        return Some(());
    }
    let mut stack = fastnbt::from_bytes::<HashMap<String, Value>>(&before).ok()?;
    let Value::Compound(parts) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = parts
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    if set {
        custom.insert(SWAP.into(), Value::Byte(1));
    } else {
        custom.remove(SWAP);
        if custom.is_empty() {
            parts.remove("minecraft:custom_data");
        }
    }
    changes.insert(slot, (before, fastnbt::to_bytes(&stack).ok()?));
    Some(())
}

fn enchantment(item: &Value, id: &str) -> i32 {
    use moddedmc_processing_results::enchantment_levels::{APPLIED, Format, Levels};
    let Value::Compound(stack) = item else {
        return 0;
    };
    Levels::from_stack(stack, APPLIED, Format::Retained)
        .and_then(|levels| levels.level(id))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn potato_recovery_reads_flat_and_retained_legacy_enchantment_levels() {
        for parts in [
            fastnbt::nbt!({"create:potato_recovery": 3i32}),
            fastnbt::nbt!({"levels": {"create:potato_recovery": 3i16}, "show_in_tooltip": 0i8}),
        ] {
            let item = fastnbt::nbt!({
                "id": "create:potato_cannon",
                "components": {"minecraft:enchantments": (parts)}
            });
            assert_eq!(enchantment(&item, "create:potato_recovery"), 3);
            assert_eq!(enchantment(&item, "minecraft:mending"), 0);
        }
    }
}
