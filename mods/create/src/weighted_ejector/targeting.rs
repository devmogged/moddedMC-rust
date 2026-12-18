//! Authoritative equivalent of sneak-select, then place toward that release target.
//! A selected target is only a short-lived, player-scoped input to placement.
use fastnbt::Value;
use moddedmc_api::{
    Pos, block_output::CellEdit, fluid_world, interaction::PreUseRay, mobs, multi_entity_cas,
    player_transactions::SlotEdit,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use super::{ID, Saved, Target, encode};

pub(super) const DEFAULT_RANGE: i32 = 32;
const LEASE_TICKS: u64 = 1200;

struct Selection {
    world: usize,
    dimension: String,
    block: Pos,
    slot: u32,
    stack: Vec<u8>,
    expires: u64,
}

impl Selection {
    fn accepts(&self, now: u64, world: usize, dimension: &str, slot: u32, stack: &[u8]) -> bool {
        self.expires > now
            && self.world == world
            && self.dimension == dimension
            && self.slot == slot
            && self.stack == stack
    }
}

static TARGETS: LazyLock<Mutex<HashMap<[u8; 16], Selection>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn use_ray(ctx: &PreUseRay<'_>) -> bool {
    if !ctx.main_hand || ctx.block.is_none() {
        return false;
    }
    let Ok(stack) = fastnbt::from_bytes::<Value>(ctx.stack_nbt) else {
        return false;
    };
    if crate::processing_recipes::item_id(&stack) != Some(ID) {
        return false;
    }
    let Some((clicked, face)) = ctx.block else {
        return false;
    };
    let Some(uuid) = mobs::require().ok().and_then(|mobs| mobs.uuid(ctx.player)) else {
        return false;
    };
    let Some(dimension) = ctx.world.dimension_id() else {
        return false;
    };
    let Some(inspect) = fluid_world::require().ok() else {
        return false;
    };
    let Some(slot) = ctx.player.player_selected_slot().filter(|slot| *slot < 9) else {
        return true;
    };
    let now = moddedmc_api::tick_count();
    let mut targets = TARGETS.lock().unwrap_or_else(PoisonError::into_inner);
    targets.retain(|owner, selection| *owner == uuid || selection.expires > now);
    if ctx.sneaking {
        if ctx.may_build && inspect.inspect(ctx.world, clicked).is_some() {
            targets.insert(
                uuid,
                Selection {
                    world: ctx.world.id(),
                    dimension: dimension.into(),
                    block: clicked,
                    slot,
                    stack: ctx.stack_nbt.to_vec(),
                    expires: now.saturating_add(LEASE_TICKS),
                },
            );
            drop(targets);
            if let Some(player) = ctx.player.as_player() {
                player.action_bar("Weighted Ejector target selected");
            }
        }
        return true;
    }
    let Some(selected) = targets.get(&uuid) else {
        return false;
    };
    if !selected.accepts(now, ctx.world.id(), dimension, slot, ctx.stack_nbt) {
        targets.remove(&uuid);
        drop(targets);
        if let Some(player) = ctx.player.as_player() {
            player.action_bar("Weighted Ejector target expired or changed; select it again");
        }
        return true;
    }
    let target_pos = selected.block;
    drop(targets);

    let place = || -> Option<()> {
        if !ctx.may_build || inspect.inspect(ctx.world, target_pos).is_none() {
            return None;
        }
        let hit = inspect.inspect(ctx.world, clicked)?;
        let position = if hit.replaceable {
            clicked
        } else {
            let [x, y, z] = *crate::kinetics::FACES.get(usize::from(face))?;
            Pos {
                x: clicked.x.checked_add(x)?,
                y: clicked.y.checked_add(y)?,
                z: clicked.z.checked_add(z)?,
            }
        };
        let target = choose(position, target_pos)?;
        let cell = inspect.inspect(ctx.world, position)?;
        if !cell.replaceable || ctx.world.entity_snapshot(position).is_some() {
            return None;
        }
        let wet = cell.fluid.as_deref() == Some("minecraft:water");
        let state = crate::CONTENT.get()?.state(&format!(
            "{ID}[facing={},waterlogged={wet}]",
            crate::DIRECTIONS[usize::from(target.facing)],
        ))?;
        let mut saved = Saved::placed(target.facing)?;
        saved.target = target;
        let fields = [
            ("id".into(), Value::String(ID.into())),
            ("x".into(), Value::Int(position.x)),
            ("y".into(), Value::Int(position.y)),
            ("z".into(), Value::Int(position.z)),
        ]
        .into_iter()
        .collect();
        let entity = encode(fields, &saved)?;
        let count = crate::belt_inventory::count(&stack);
        if count <= 0 {
            return None;
        }
        let creative = mobs::require().ok()?.game_mode(ctx.player)? == 1;
        let rest = if creative {
            ctx.stack_nbt.to_vec()
        } else if count == 1 {
            Vec::new()
        } else {
            fastnbt::to_bytes(&crate::belt_inventory::with_count(&stack, count - 1)).ok()?
        };
        if ctx.player.player_selected_slot() != Some(slot) {
            return None;
        }
        let simulator = multi_entity_cas::require_admitted_placement().ok()?;
        simulator
            .place(
                ctx.world,
                ctx.player,
                &[SlotEdit {
                    slot,
                    expected: ctx.stack_nbt,
                    replacement: &rest,
                }],
                &[CellEdit {
                    position,
                    state: cell.state,
                    incarnation: 0,
                    expected: None,
                    replacement_state: state,
                    replacement: Some(&entity),
                }],
                None,
                1,
            )
            .then_some(())
    };
    let applied = place().is_some();
    if applied {
        TARGETS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&uuid);
    }
    if !applied && let Some(player) = ctx.player.as_player() {
        player.action_bar("Weighted Ejector placement rejected; target must be loaded and aligned");
    }
    // A failed admission does not fall through to an unconfigured vanilla placement.
    true
}

fn choose(source: Pos, target: Pos) -> Option<Target> {
    let x = target.x.checked_sub(source.x)?;
    let z = target.z.checked_sub(source.z)?;
    let y = target.y.checked_sub(source.y)?;
    let (facing, distance) = match (x, z) {
        (0, 0) => return None,
        (0, z) => (if z < 0 { 2 } else { 3 }, z.checked_abs()?),
        (x, 0) => (if x < 0 { 4 } else { 5 }, x.checked_abs()?),
        _ => return None,
    };
    Target::new(distance, y, facing, DEFAULT_RANGE)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placement_uses_a_single_horizontal_axis_and_keeps_signed_height() {
        let source = Pos { x: 0, y: 64, z: 0 };
        let route = choose(
            source,
            Pos {
                x: 0,
                y: 61,
                z: -31,
            },
        )
        .unwrap();
        assert_eq!(
            (route.facing, route.horizontal, route.vertical),
            (2, 31, -3)
        );
        assert!(choose(source, Pos { x: 0, y: 65, z: 0 }).is_none());
        assert!(choose(source, Pos { x: 1, y: 64, z: 1 }).is_none());
        assert!(choose(source, Pos { x: 33, y: 64, z: 0 }).is_none());
    }

    #[test]
    fn placement_ticket_rejects_expiry_and_stale_actor_inventory() {
        let s = Selection {
            world: 3,
            dimension: "minecraft:overworld".into(),
            block: Pos {
                x: 1,
                y: 111,
                z: -2,
            },
            slot: 0,
            stack: b"test-original".to_vec(),
            expires: 60,
        };
        assert!(s.accepts(59, 3, "minecraft:overworld", 0, b"test-original"));
        assert!(!s.accepts(60, 3, "minecraft:overworld", 0, b"test-original"));
        assert!(!s.accepts(59, 2, "minecraft:overworld", 0, b"test-original"));
        assert!(!s.accepts(59, 3, "minecraft:the_nether", 0, b"test-original"));
        assert!(!s.accepts(59, 3, "minecraft:overworld", 1, b"test-original"));
        assert!(!s.accepts(59, 3, "minecraft:overworld", 0, b"test-edited"));
    }
}
