use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, EntitySnapshot, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    interaction::{BlockAttackStart, BlockUseResult, Interaction, InteractionExtension, UseBlock},
    player_transactions::{self, BlockEntityEdit, CellEdit, SlotEdit},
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
        let [no, up, down] = crate::release_block_defaults::LIMITED_VERTICAL_FACING;
        let front = match properties
            .split(',')
            .find_map(|entry| entry.strip_prefix("vertical_facing="))
        {
            Some(value) if value == up => 1,
            Some(value) if value == down => 0,
            Some(value) if value == no => horizontal,
            None => horizontal,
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

#[derive(Clone, Copy)]
pub(crate) struct FrontGesture {
    slot: usize,
    bulk: bool,
    sneaking: bool,
}

pub(crate) struct FrontHand<'a> {
    pub slot: u8,
    pub selected: u8,
    pub clicked: &'a [u8],
    pub current: &'a [u8],
}

pub(crate) fn front_gesture(
    event: &UseBlock<'_>,
    snapshot: &EntitySnapshot,
    shell: &Storage,
) -> Option<(FrontGesture, Vec<u8>)> {
    let direction = Direction::read(snapshot.state)?;
    if !event.with_item || event.state != snapshot.state || event.face != direction.front {
        return None;
    }
    let raw = event.stack.read()?;
    if event.sneaking && dye_color(&raw).is_none() {
        return None;
    }
    Some((
        FrontGesture {
            slot: direction.slot(shell.slots, event.hit.map(f64::from)),
            bulk: !event.sneaking && double_click(event.world, snapshot.incarnation),
            sneaking: event.sneaking,
        },
        raw,
    ))
}

pub(crate) fn apply_linked_front(
    world: World<'_>,
    actor: Entity<'_>,
    container: &Container,
    gesture: FrontGesture,
    hand: FrontHand<'_>,
) -> Option<bool> {
    let bank = container.shared_bank()?;
    let storage = container.storage;
    let mut inventory = container.inventory()?;
    let same_hand = crate::inventory::decode_stack(hand.clicked)
        .is_some_and(|clicked| Some(clicked) == crate::inventory::decode_stack(hand.current));
    let mut changes = if gesture.bulk {
        quote_bulk(world, storage, actor, &mut inventory, gesture.slot, false)?
    } else {
        Vec::new()
    };
    if changes.is_empty() {
        if !same_hand {
            return None;
        }
        if !gesture.sneaking
            && !gesture.bulk
            && let Some(next) = quote_deposit(
                world,
                storage,
                &mut inventory,
                gesture.slot,
                hand.current,
                false,
            )
        {
            changes.push((u32::from(hand.slot), next, hand.current.to_vec()));
        } else if gesture.sneaking || crate::general_config::get().count_dyeing {
            // The released dye lives on the physical shell, even though the
            // canonical inventory determines which compartments are occupied.
            let occupied = inventory.occupied().collect::<Vec<_>>();
            let cell = &container.snapshot;
            let mut physical: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
            let next = dye_slots(
                &mut physical,
                &occupied,
                gesture.slot,
                gesture.sneaking,
                hand.current,
            )?;
            let replacement = fastnbt::to_bytes(&physical).ok()?;
            let committed = player_transactions::require().ok()?.compare(
                world,
                actor,
                &[SlotEdit {
                    slot: u32::from(hand.slot),
                    expected: hand.current,
                    replacement: &next,
                }],
                Some(BlockEntityEdit {
                    position: container.position,
                    expected: cell,
                    replacement: &replacement,
                }),
            );
            if committed {
                crate::limited_visual::changed(world, container.position);
            }
            return Some(committed);
        } else {
            return None;
        }
    }
    let cell = &container.snapshot;
    bank.commit_front(
        world,
        actor,
        CellEdit {
            position: container.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: Some(&cell.nbt),
            replacement_state: cell.state,
            replacement: Some(&cell.nbt),
        },
        &edits(&changes),
        hand.selected,
        inventory,
    )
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
    let next = quote_deposit(event.world, storage, &mut inventory, slot, &hand, true)?;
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
    let hand = event.stack.read()?;
    let occupied = Inventory::read(&snapshot.nbt, storage.slots)?
        .occupied()
        .collect::<Vec<_>>();
    let mut data: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let next = dye_slots(&mut data, &occupied, slot, event.sneaking, &hand)?;
    let saved = fastnbt::to_bytes(&data).ok()?;
    let committed = event.compare_hand_block(&hand, &next, snapshot, &saved);
    if committed {
        crate::limited_visual::changed(event.world, event.position);
    }
    Some(committed)
}

fn dye_color(hand: &[u8]) -> Option<String> {
    let api = API.get()?;
    let item: Compound = fastnbt::from_bytes(hand).ok()?;
    let Value::String(id) = item.get("id")? else {
        return None;
    };
    let dye_item = id.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    if !crate::shulkers::COLORS.contains(&dye_item) {
        return None;
    }
    let mut dye: Compound =
        fastnbt::from_bytes(&api.stacks.component(hand, "minecraft:dye")?).ok()?;
    let Value::String(color) = dye.remove("value")? else {
        return None;
    };
    crate::shulkers::COLORS
        .contains(&color.as_str())
        .then_some(color)
}

fn dye_slots(
    data: &mut Compound,
    occupied: &[u32],
    slot: usize,
    all: bool,
    hand: &[u8],
) -> Option<Vec<u8>> {
    let color = dye_color(hand)?;
    let count = i32::try_from(API.get()?.stacks.info(hand)?.count)
        .ok()?
        .checked_sub(1)?;
    let next = remainder(hand, count)?;
    let Value::Compound(colors) = data
        .entry(SLOT_COLORS.into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let mut updated = false;
    for &index in occupied
        .iter()
        .filter(|&&index| all || index as usize == slot)
    {
        let key = index.to_string();
        if !matches!(colors.get(&key), Some(Value::String(old)) if *old == color) {
            colors.insert(key, Value::String(color.clone()));
            updated = true;
        }
    }
    updated.then_some(next)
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

type Change = (u32, Vec<u8>, Vec<u8>);
type Changes = Vec<Change>;

fn edits(changes: &[Change]) -> Vec<SlotEdit<'_>> {
    changes
        .iter()
        .map(|(slot, replacement, expected)| SlotEdit {
            slot: *slot,
            expected,
            replacement,
        })
        .collect()
}

fn quote_deposit(
    world: World<'_>,
    storage: &Storage,
    inventory: &mut Inventory,
    slot: usize,
    hand: &[u8],
    allow_void: bool,
) -> Option<Vec<u8>> {
    let info = API.get()?.stacks.info(hand)?;
    let base_limit = crate::stack_upgrades::base_limit(storage, inventory.entity_data());
    let limit = stack_limit(base_limit, hand, info.max_count);
    let (remaining, stored) =
        quote_offer(inventory, storage, slot, hand, limit, false, allow_void)?;
    let next = remainder(hand, remaining)?;
    if stored {
        compacting::on_insert(world, storage, inventory, hand, false);
    }
    Some(next)
}

fn quote_offer(
    inventory: &mut Inventory,
    storage: &Storage,
    slot: usize,
    stack: &[u8],
    limit: u32,
    existing_only: bool,
    allow_void: bool,
) -> Option<(i32, bool)> {
    if allow_void {
        crate::voiding::insert_slot(inventory, storage, slot, stack, limit, existing_only)
    } else {
        // Linked input uses the same non-destructive admission as its hoppers.
        inventory
            .insert_slot(slot, stack, limit, existing_only)
            .map(|remaining| (remaining, true))
    }
}

fn quote_bulk(
    world: World<'_>,
    storage: &Storage,
    player: Entity<'_>,
    inventory: &mut Inventory,
    slot: usize,
    allow_void: bool,
) -> Option<Changes> {
    let api = API.get()?;
    let mut changes = Vec::new();
    let mut last_stored = None;
    // A remembered empty compartment can be seeded by the bulk gesture, but
    // an ordinary empty compartment cannot. Each offer must match its exact filter.
    let authored_empty =
        inventory.empty_slot(slot) && crate::memory::reserved(inventory.entity_data(), slot);
    let base_limit = crate::stack_upgrades::base_limit(storage, inventory.entity_data());
    for player_slot in 0..36 {
        let Some(stack) = player.player_inventory_stack(player_slot) else {
            continue;
        };
        let Some(info) = api.stacks.info(&stack) else {
            continue;
        };
        let limit = stack_limit(base_limit, &stack, info.max_count);
        if let Some((remaining, stored)) = quote_offer(
            inventory,
            storage,
            slot,
            &stack,
            limit,
            !authored_empty,
            allow_void,
        ) {
            if stored {
                last_stored = Some(changes.len());
            }
            changes.push((player_slot, remainder(&stack, remaining)?, stack));
        }
    }
    if let Some(index) = last_stored {
        compacting::on_insert(world, storage, inventory, &changes[index].2, false);
    }
    Some(changes)
}

fn deposit_inventory(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
    mut inventory: Inventory,
    slot: usize,
) -> Option<bool> {
    let player = event.player?;
    let transactions = player_transactions::require().ok()?;
    let changes = quote_bulk(event.world, storage, player, &mut inventory, slot, true)?;
    if changes.is_empty() {
        return None;
    }
    let edits = edits(&changes);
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
    let container = Container::from_snapshot(event.world, event.position, snapshot.clone())?;
    let mut inventory = container.inventory()?;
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
    if let Some(bank) = container.shared_bank() {
        let committed =
            bank.pay_front(event.world, event.position, event.player, inventory, &taken)?;
        if committed {
            compacting::schedule(event.world, retries);
        }
        return Some(committed);
    }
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
mod hopper_contents_menu_tests {
    use super::{Compound, Direction, Value};
    use crate::{
        filter_menu::TagPicker,
        hopper_menu::{change, render},
        hopper_upgrades::{self, Hopper, INPUT_FILTER, OUTPUT_FILTER},
        inventory::decode_stack,
    };

    const HOPPERS: [&str; 2] = [
        "sophisticatedstorage:hopper_upgrade",
        "sophisticatedstorage:advanced_hopper_upgrade",
    ];
    // The first sample and list-mode button in each real managed-menu row.
    const ROWS: [(&str, &str, usize, usize); 2] = [
        (INPUT_FILTER, OUTPUT_FILTER, 0, 9),
        (OUTPUT_FILTER, INPUT_FILTER, 9, 0),
    ];
    const COUNTS: [usize; 2] = [1, 1];
    const HORIZONTAL: Direction = Direction {
        horizontal: 2,
        front: 2,
    };

    fn sample(id: &str) -> Compound {
        Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
        ])
    }

    fn row(id: &str, allow: bool) -> Value {
        Value::Compound(Compound::from([
            ("is_allow_list".into(), Value::Byte(i8::from(allow))),
            (
                "filter_items".into(),
                Value::Compound(Compound::from([("0".into(), Value::Compound(sample(id)))])),
            ),
        ]))
    }

    fn settings(key: &str, opposite: &str) -> Compound {
        Compound::from([
            (key.into(), row("minecraft:emerald", false)),
            (opposite.into(), row("minecraft:iron_ingot", true)),
        ])
    }

    fn projection(
        settings: &Compound,
        hopper: Hopper,
        pickers: &[TagPicker; 2],
    ) -> Vec<Option<Vec<u8>>> {
        let mut slots = vec![None; 54];
        render(settings, hopper, HORIZONTAL, &mut slots, COUNTS, pickers).unwrap();
        slots
    }

    fn displayed(slots: &[Option<Vec<u8>>], slot: usize) -> Option<Compound> {
        slots[slot].as_deref().and_then(decode_stack)
    }

    fn cycle_mode(settings: &mut Compound, hopper: Hopper, slot: usize, pickers: &[TagPicker; 2]) {
        change(settings, hopper, HORIZONTAL, slot + 5, &[], COUNTS, pickers).unwrap();
    }

    #[test]
    fn storage_mode_hides_only_its_row_and_allow_restores_the_saved_sample() {
        let pickers = [TagPicker::default(), TagPicker::default()];

        for id in HOPPERS {
            for (key, opposite, slot, other) in ROWS {
                let hopper = hopper_upgrades::kind(id).unwrap();
                let mut settings = settings(key, opposite);
                let before = projection(&settings, hopper, &pickers);
                assert_eq!(displayed(&before, slot), Some(sample("minecraft:emerald")));
                assert_eq!(
                    displayed(&before, other),
                    Some(sample("minecraft:iron_ingot"))
                );

                cycle_mode(&mut settings, hopper, slot, &pickers);
                let storage = projection(&settings, hopper, &pickers);
                assert_eq!(displayed(&storage, slot), None, "{id} {key}");
                assert_eq!(displayed(&storage, other), displayed(&before, other));

                cycle_mode(&mut settings, hopper, slot, &pickers);
                let allow = projection(&settings, hopper, &pickers);
                assert_eq!(displayed(&allow, slot), displayed(&before, slot));
                assert_eq!(displayed(&allow, other), displayed(&before, other));
            }
        }
    }

    #[test]
    fn storage_mode_refuses_replacing_and_clearing_the_saved_sample() {
        let pickers = [TagPicker::default(), TagPicker::default()];
        let carried = fastnbt::to_bytes(&sample("minecraft:coal")).unwrap();

        for id in HOPPERS {
            for (key, opposite, slot, other) in ROWS {
                let hopper = hopper_upgrades::kind(id).unwrap();
                let mut settings = settings(key, opposite);
                cycle_mode(&mut settings, hopper, slot, &pickers);
                let before = settings.clone();

                for cursor in [&[][..], carried.as_slice()] {
                    assert!(
                        change(
                            &mut settings,
                            hopper,
                            HORIZONTAL,
                            slot,
                            cursor,
                            COUNTS,
                            &pickers
                        )
                        .is_none(),
                        "{id} {key}",
                    );
                    assert_eq!(settings, before);
                }

                change(
                    &mut settings,
                    hopper,
                    HORIZONTAL,
                    other,
                    &carried,
                    COUNTS,
                    &pickers,
                )
                .unwrap();
                let after = projection(&settings, hopper, &pickers);
                assert_eq!(displayed(&after, other), Some(sample("minecraft:coal")));
                assert_eq!(settings.get(key), before.get(key));
            }
        }
    }
}
