use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, EntitySnapshot, World, WorldExtension},
    entities::{self, EntitiesExtension},
    interaction::{BlockAttackStart, BlockUseResult, Interaction, InteractionExtension, UseBlock},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
    stacks::{self, StacksExtension},
};

use crate::{
    API, automation,
    blocks::{FACES, Storage, storage},
    compacting,
    double_chests::Container,
    inventory::{Compound, Inventory, stack_limit},
    packing,
};

const DOUBLE_CLICK_TICKS: i64 = 10;
const SLOT_COLORS: &str = "slotColors";
const DYE_TEXT_COLORS: [u32; 16] = [
    16_777_215, 16_738_335, 16_711_935, 10_141_901, 16_776_960, 12_582_656, 16_738_740, 8_421_504,
    13_882_323, 65_535, 10_494_192, 255, 9_127_187, 65_280, 16_711_680, 0,
];
pub(crate) const DEFAULT_COUNT_COLOR: u32 = DYE_TEXT_COLORS[0];
type DepositTimes = HashMap<(usize, u64), i64>;
static LAST_DEPOSIT: LazyLock<Mutex<DepositTimes>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn require(
    content: Content,
    interaction: Interaction,
) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Outline)?;
    content.require_extension(WorldExtension::GameTime)?;
    content.require_sneak_use()?;
    interaction.require_extension(InteractionExtension::BlockAttackStart)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    entities.require_extension(EntitiesExtension::Senses)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    player_transactions::require()?;
    player_transactions::require_durable_block_overflow_give()?;
    stacks::require()?.require_extension(StacksExtension::Component)?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct Direction {
    horizontal: u8,
    pub(crate) front: u8,
}

impl Direction {
    pub(crate) fn read(state: u32) -> Option<Self> {
        let state = API.get()?.content.describe_state(state)?;
        let (_, properties) = state.strip_suffix(']')?.split_once('[')?;
        let horizontal = properties
            .split(',')
            .find_map(|entry| entry.strip_prefix("facing="))?;
        let horizontal = FACES.iter().position(|(face, _, _)| *face == horizontal)? as u8;
        let front = match properties
            .split(',')
            .find_map(|entry| entry.strip_prefix("vertical_facing="))
        {
            Some("up") => 1,
            Some("down") => 0,
            Some("no") | None => horizontal,
            _ => return None,
        };
        Some(Self {
            horizontal: if horizontal < 2 { 2 } else { horizontal },
            front,
        })
    }

    pub(crate) fn bottom_top(self) -> (u8, u8) {
        match self.front {
            0 => (self.horizontal ^ 1, self.horizontal),
            1 => (self.horizontal, self.horizontal ^ 1),
            _ => (0, 1),
        }
    }

    pub(crate) fn display(
        self,
        position: Pos,
        right: f64,
        top: f64,
        depth: f64,
    ) -> ([f64; 3], [f32; 4]) {
        let yaw = match self.horizontal {
            3 => 0.0,
            4 => -std::f64::consts::FRAC_PI_2,
            5 => std::f64::consts::FRAC_PI_2,
            _ => std::f64::consts::PI,
        };
        let pitch = match self.front {
            0 => std::f64::consts::FRAC_PI_2,
            1 => -std::f64::consts::FRAC_PI_2,
            _ => 0.0,
        };
        let (sy, cy) = yaw.sin_cos();
        let (sx, cx) = pitch.sin_cos();
        let height = top * cx - depth * sx;
        let toward = top * sx + depth * cx;
        let center = [
            f64::from(position.x) + 0.5 - right * cy + toward * sy,
            f64::from(position.y) + 0.5 + height,
            f64::from(position.z) + 0.5 + right * sy + toward * cy,
        ];
        let (sy, cy) = (yaw / 2.0).sin_cos();
        let (sx, cx) = (pitch / 2.0).sin_cos();
        let rotation = [cy * sx, sy * cx, -sy * sx, cy * cx].map(|value| value as f32);
        (center, rotation)
    }

    fn slot(self, capacity: usize, hit: [f64; 3]) -> usize {
        let [x, y, z] = hit.map(|coordinate| coordinate - 0.5);
        let (right, top) = match (self.front, self.horizontal) {
            (0, 2) => (-x, -z),
            (0, 3) => (x, z),
            (0, 4) => (z, -x),
            (0, 5) => (-z, x),
            (1, 2) => (-x, z),
            (1, 3) => (x, -z),
            (1, 4) => (z, x),
            (1, 5) => (-z, -x),
            (3, _) => (-x, y),
            (4, _) => (z, y),
            (5, _) => (-z, y),
            _ => (x, y),
        };
        let bottom = top <= 0.0;
        let right = usize::from(right > 0.0);
        match capacity {
            2 => usize::from(bottom),
            3 if bottom => 1 + right,
            4 => 2 * usize::from(bottom) + right,
            _ => 0,
        }
    }
}

pub(crate) fn deposit(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
) -> Option<BlockUseResult> {
    let direction = Direction::read(event.state)?;
    if !event.with_item || event.face != direction.front || snapshot.state != event.state {
        return None;
    }
    let slot = direction.slot(storage.slots, event.hit.map(f64::from));
    if !event.sneaking && deposit_front(event, storage, snapshot, slot) == Some(true) {
        return Some(BlockUseResult::Success);
    }
    // The release gates ordinary count dyeing, but its separate sneak-use
    // path still allows dyeing every occupied compartment with one dye.
    if (event.sneaking || crate::general_config::get().count_dyeing)
        && apply_count_dye(event, storage, snapshot, slot) == Some(true)
    {
        return Some(BlockUseResult::Success);
    }
    (!event.sneaking).then_some(BlockUseResult::Consume)
}

fn deposit_front(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
    slot: usize,
) -> Option<bool> {
    let inventory = Inventory::read(&snapshot.nbt, storage.slots)?;
    if double_click(event.world, snapshot.incarnation) {
        return deposit_inventory(event, storage, snapshot, inventory, slot);
    }
    let mut inventory = inventory;
    let hand = event.stack.read()?;
    let info = API.get()?.stacks.info(&hand)?;
    let base_limit = crate::stack_upgrades::base_limit(storage, inventory.entity_data());
    let limit = stack_limit(base_limit, &hand, info.max_count);
    let (remaining, stored) =
        crate::voiding::insert_slot(&mut inventory, storage, slot, &hand, limit, false)?;
    let next = remainder(&hand, remaining)?;
    if stored {
        crate::compacting::on_insert(event.world, storage, &mut inventory, &hand, false);
    }
    automation::persist_with(
        event.world,
        event.position,
        snapshot,
        inventory,
        slot,
        |saved| event.compare_hand_block(&hand, &next, snapshot, saved),
    )
}

fn apply_count_dye(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
    slot: usize,
) -> Option<bool> {
    let api = API.get()?;
    let hand = event.stack.read()?;
    let item: Compound = fastnbt::from_bytes(&hand).ok()?;
    let Value::String(id) = item.get("id")? else {
        return None;
    };
    let dye_item = id.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    if !crate::shulkers::COLORS.contains(&dye_item) {
        return None;
    }
    let dye: Compound = fastnbt::from_bytes(&api.stacks.component(&hand, "minecraft:dye")?).ok()?;
    let Value::String(color) = dye.get("value")? else {
        return None;
    };
    if !crate::shulkers::COLORS.contains(&color.as_str()) {
        return None;
    }
    let occupied = Inventory::read(&snapshot.nbt, storage.slots)?;
    let mut data: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let Value::Compound(colors) = data
        .entry(SLOT_COLORS.into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let mut updated = false;
    for slot in occupied
        .occupied()
        .filter(|index| event.sneaking || *index as usize == slot)
    {
        let key = slot.to_string();
        if !matches!(colors.get(&key), Some(Value::String(old)) if old == color) {
            colors.insert(key, Value::String(color.clone()));
            updated = true;
        }
    }
    if !updated {
        return None;
    }
    let count = i32::try_from(api.stacks.info(&hand)?.count)
        .ok()?
        .checked_sub(1)?;
    let next = remainder(&hand, count)?;
    let saved = fastnbt::to_bytes(&data).ok()?;
    let committed = event.compare_hand_block(&hand, &next, snapshot, &saved);
    if committed {
        crate::limited_visual::changed(event.world, event.position);
    }
    Some(committed)
}

pub(crate) fn slot_color(data: &Compound, slot: usize) -> u32 {
    let read = || {
        let Value::Compound(colors) = data.get(SLOT_COLORS)? else {
            return None;
        };
        let Value::String(color) = colors.get(&slot.to_string())? else {
            return None;
        };
        let index = crate::shulkers::COLORS
            .iter()
            .position(|known| *known == color.as_str())?;
        DYE_TEXT_COLORS.get(index).copied()
    };
    read().unwrap_or(DEFAULT_COUNT_COLOR)
}

fn double_click(world: World<'_>, incarnation: u64) -> bool {
    let (Some(now), Ok(mut times)) = (world.game_time(), LAST_DEPOSIT.lock()) else {
        return false;
    };
    times.retain(|(world_id, _), previous| {
        *world_id != world.id() || (0..DOUBLE_CLICK_TICKS).contains(&now.saturating_sub(*previous))
    });
    times.insert((world.id(), incarnation), now).is_some()
}

fn deposit_inventory(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
    mut inventory: Inventory,
    slot: usize,
) -> Option<bool> {
    let player = event.player?;
    let api = API.get()?;
    let transactions = player_transactions::require().ok()?;
    let mut changes = Vec::new();
    let mut last_stored = None;
    let base_limit = crate::stack_upgrades::base_limit(storage, inventory.entity_data());
    for player_slot in 0..36 {
        let Some(stack) = player.player_inventory_stack(player_slot) else {
            continue;
        };
        let Some(info) = api.stacks.info(&stack) else {
            continue;
        };
        let limit = stack_limit(base_limit, &stack, info.max_count);
        if let Some((remaining, stored)) =
            crate::voiding::insert_slot(&mut inventory, storage, slot, &stack, limit, true)
        {
            if stored {
                last_stored = Some(changes.len());
            }
            changes.push((player_slot, remainder(&stack, remaining)?, stack));
        }
    }
    changes.last()?;
    if let Some(index) = last_stored {
        crate::compacting::on_insert(
            event.world,
            storage,
            &mut inventory,
            &changes[index].2,
            false,
        );
    }
    let edits = changes
        .iter()
        .map(|(slot, replacement, expected)| SlotEdit {
            slot: *slot,
            expected,
            replacement,
        })
        .collect::<Vec<_>>();
    automation::persist_with(
        event.world,
        event.position,
        snapshot,
        inventory,
        slot,
        |saved| {
            transactions.compare(
                event.world,
                player,
                &edits,
                Some(BlockEntityEdit {
                    position: event.position,
                    expected: snapshot,
                    replacement: saved,
                }),
            )
        },
    )
}

pub(crate) fn remainder(stack: &[u8], amount: i32) -> Option<Vec<u8>> {
    if amount == 0 {
        return Some(Vec::new());
    }
    let mut stack: Compound = fastnbt::from_bytes(stack).ok()?;
    stack.insert("count".into(), Value::Int(amount));
    fastnbt::to_bytes(&stack).ok()
}

pub(crate) fn attack(event: &BlockAttackStart<'_>) -> bool {
    let Some(storage) = storage(event.state).filter(|storage| storage.is_limited()) else {
        return false;
    };
    let Some(direction) =
        Direction::read(event.state).filter(|direction| direction.front == event.face)
    else {
        return false;
    };
    take_front(event, storage, direction);
    true
}

fn take_front(
    event: &BlockAttackStart<'_>,
    storage: &Storage,
    direction: Direction,
) -> Option<bool> {
    let hit = attack_hit(event)?;
    let slot = direction.slot(storage.slots, hit);
    let snapshot = event.world.entity_snapshot(event.position)?;
    if snapshot.state != event.state || packing::is_packed_bytes(&snapshot.nbt) {
        return None;
    }
    let mut inventory = Inventory::read(&snapshot.nbt, storage.slots)?;
    let container = Container::from_snapshot(event.world, event.position, snapshot.clone())?;
    let seed = inventory.take_one(slot, None)?;
    let retries = compacting::retries(
        event.world,
        &container,
        &inventory,
        compacting::extracted_id(&seed, None),
    );
    let native = API.get()?.stacks.info(&seed)?.max_count;
    let count = if event.sneaking { native } else { 1 };
    let expected = inventory.take(slot, count, None)?;
    let taken = inventory.take(slot, count, Some(&expected))?;
    let transfer = player_transactions::require_durable_block_overflow_give().ok()?;
    let saved = automation::persist_with(
        event.world,
        event.position,
        &snapshot,
        inventory,
        slot,
        |saved| {
            transfer.give_block(
                event.world,
                event.player,
                &taken,
                BlockEntityEdit {
                    position: event.position,
                    expected: &snapshot,
                    replacement: saved,
                },
            )
        },
    )?;
    if saved {
        compacting::schedule(event.world, retries);
    }
    Some(saved)
}

fn attack_hit(event: &BlockAttackStart<'_>) -> Option<[f64; 3]> {
    let view = event.player.view()?;
    let mut eye = view.position;
    eye[1] += event.player.eye_height()?;
    let (sin_yaw, cos_yaw) = f64::from(view.yaw).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(view.pitch).to_radians().sin_cos();
    let reach = event
        .player
        .attribute_value("minecraft:block_interaction_range")?;
    let to = [
        eye[0] - reach * sin_yaw * cos_pitch,
        eye[1] - reach * sin_pitch,
        eye[2] + reach * cos_yaw * cos_pitch,
    ];
    let hit = event.world.outline(eye, to)?;
    (hit.hit && hit.block == event.position && hit.face == event.face)
        .then(|| local_hit(hit.location.0, event.position))
}

fn local_hit([x, y, z]: [f64; 3], position: Pos) -> [f64; 3] {
    [
        x - f64::from(position.x),
        y - f64::from(position.y),
        z - f64::from(position.z),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_clicks_follow_the_drawers_on_horizontal_and_vertical_barrels() {
        let north = Direction {
            horizontal: 2,
            front: 2,
        };
        assert_eq!(north.slot(3, [0.75, 0.75, 0.0]), 0);
        assert_eq!(north.slot(3, [0.25, 0.25, 0.0]), 1);
        assert_eq!(north.slot(3, [0.75, 0.25, 0.0]), 2);

        let east = Direction {
            horizontal: 5,
            front: 5,
        };
        assert_eq!(east.slot(4, [1.0, 0.75, 0.75]), 0);
        assert_eq!(east.slot(4, [1.0, 0.75, 0.25]), 1);

        let up_facing_west = Direction {
            horizontal: 4,
            front: 1,
        };
        assert_eq!(up_facing_west.slot(4, [0.75, 1.0, 0.75]), 1);
        assert_eq!(up_facing_west.slot(4, [0.25, 1.0, 0.75]), 3);
    }
}
