//! Player inventory and block edits made together by Quark interactions.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    block_output::CellEdit,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    fluid_world,
    interaction::{PreUseRay, UseBlock},
    mobs::{self, MobsExtension},
    multi_entity_cas, native_item_use,
    player_transactions::SlotEdit,
    stacks,
};

use crate::{CONTENT, change_count, item_id};

pub(crate) fn require_placement() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    multi_entity_cas::require_player_cells()?;
    Ok(())
}

pub(crate) fn require_water_ray() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    entities::require()?.require_extension(EntitiesExtension::MayBuild)?;
    entities::require()?.require_extension(EntitiesExtension::MobGeometry)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    native_item_use::require()?;
    fluid_world::require_contact()?;
    Ok(())
}

/// Use the packet rotation, not the last server tick. A source-fluid outline
/// can also hit lava, a waterlogged block or a solid occluder.
pub(crate) fn water_ray(action: &native_item_use::Use<'_>) -> Option<(Pos, u32)> {
    let player = action.player;
    if !player.may_build() {
        return None;
    }
    let mut eye = player.view()?.position;
    eye[1] += player.eye_height()?;
    let reach = player.attribute_value("minecraft:block_interaction_range")?;
    let yaw = f64::from(action.yaw).to_radians();
    let pitch = f64::from(action.pitch).to_radians();
    let direction = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let end = std::array::from_fn(|i| eye[i] + direction[i] * reach);
    let hit = fluid_world::require_contact()
        .ok()?
        .source_outline(action.world, eye, end)?;
    let water = CONTENT.get()?.state("minecraft:water[level=0]")?;
    (hit.hit && action.world.block_state(hit.block) == Some(water)).then_some((hit.block, water))
}

pub(crate) fn cell(pos: Pos, state: u32, replacement_state: u32) -> CellEdit<'static> {
    CellEdit {
        position: pos,
        state,
        replacement_state,
        incarnation: 0,
        expected: None,
        replacement: None,
    }
}

pub(crate) fn with_water(state: u32, wet: bool) -> Option<u32> {
    let content = CONTENT.get()?;
    let selector = content.describe_state(state)?;
    let (old, new) = if wet {
        ("waterlogged=false", "waterlogged=true")
    } else {
        ("waterlogged=true", "waterlogged=false")
    };
    if selector.contains(old) {
        content.state(&selector.replace(old, new))
    } else {
        Some(state)
    }
}

/// Validate the event hand even when Creative keeps the stack.
pub(crate) fn place_one(
    world: World<'_>,
    player: Entity<'_>,
    main_hand: bool,
    stack: &[u8],
    cell: CellEdit<'_>,
) -> Option<()> {
    let slot = if main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let replacement = if mobs::require().ok()?.game_mode(player)? == 1 {
        stack.to_vec()
    } else {
        change_count(stack, -1)?
    };
    let edit = SlotEdit {
        slot,
        expected: stack,
        replacement: &replacement,
    };
    multi_entity_cas::require_player_cells()
        .ok()?
        .compare(world, player, &[edit], &[cell], &[])
        .then_some(())
}

/// Spend at most one main-hand item and give at most one result, dropping overflow.
pub(crate) fn settle(
    event: &UseBlock<'_>,
    cells: &[CellEdit<'_>],
    spend: bool,
    result: Option<&str>,
) -> Option<bool> {
    let player = event.player?;
    let held = if event.with_item && event.stack.count() > 0 {
        Some(event.stack.read()?)
    } else {
        None
    };
    settle_hand(
        event.world,
        player,
        true,
        held.as_deref(),
        cells,
        spend,
        result,
    )
}

pub(crate) fn settle_ray(
    ray: &PreUseRay<'_>,
    cells: &[CellEdit<'_>],
    spend: bool,
    result: Option<&str>,
) -> Option<bool> {
    settle_hand(
        ray.world,
        ray.player,
        ray.main_hand,
        Some(ray.stack_nbt),
        cells,
        spend,
        result,
    )
}

fn settle_hand(
    world: World<'_>,
    player: Entity<'_>,
    main_hand: bool,
    held: Option<&[u8]>,
    cells: &[CellEdit<'_>],
    spend: bool,
    result: Option<&str>,
) -> Option<bool> {
    let selected = usize::try_from(player.player_selected_slot()?)
        .ok()
        .filter(|slot| *slot < 9)?;
    let hand = if main_hand { selected } else { 40 };
    let mut before: Vec<_> = (0..41)
        .map(|slot| player.player_inventory_stack(slot).unwrap_or_default())
        .collect();
    if let Some(held) = held {
        before[hand] = held.to_vec();
    }
    let mut after = before.clone();
    if spend {
        after[hand] = change_count(&before[hand], -1)?;
    }
    let mut overflow = None;
    if let Some(id) = result {
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1i32})).ok()?;
        let stacks = stacks::require().ok()?;
        if !insert_item(&mut after, selected, id, &stack, |existing, output| {
            stacks
                .info(existing)
                .is_some_and(|info| info.count < info.max_count)
                && stacks.matches_components(existing, output, true, true) == Some(true)
        })? {
            overflow = Some(stack);
        }
    }
    let edits: Vec<_> = before
        .iter()
        .zip(&after)
        .enumerate()
        .filter(|(i, (left, right))| *i == hand || left != right)
        .map(|(i, (expected, replacement))| SlotEdit {
            slot: i as u32,
            expected,
            replacement,
        })
        .collect();
    Some(multi_entity_cas::require_player_cells().ok()?.compare(
        world,
        player,
        &edits,
        cells,
        overflow.as_deref().as_slice(),
    ))
}

// Inventory.add prefers a matching selected/offhand stack, then matching
// main inventory stacks, then the first empty main inventory slot.
pub(crate) fn insert_item(
    slots: &mut [Vec<u8>],
    selected: usize,
    id: &str,
    output: &[u8],
    can_merge: impl Fn(&[u8], &[u8]) -> bool,
) -> Option<bool> {
    for slot in [selected, 40].into_iter().chain(0..36) {
        let existing = slots.get_mut(slot)?;
        if item_id(existing).as_deref() == Some(id) && can_merge(existing, output) {
            *existing = change_count(existing, 1)?;
            return Some(true);
        }
    }
    if let Some(empty) = slots.get_mut(..36)?.iter_mut().find(|s| s.is_empty()) {
        *empty = output.to_vec();
        return Some(true);
    }
    Some(false)
}
