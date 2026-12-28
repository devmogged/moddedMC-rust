use super::{
    Arc, ItemStack, ManagedScreen, Mutex, Recovery, Rule, State, View, apply_mutation_with_before,
    lock,
};
use pumpkin_data::{
    data_component_impl::{CustomDataImpl, EquipmentSlot},
    item::Item,
    screen::WindowType,
    sound::Sound,
    statistic::StatisticCategory,
};
use pumpkin_inventory::{
    entity_equipment::EntityEquipment,
    inventory::Inventory,
    native_menu::{GhostClickKind, SlotAccess},
    player::player_inventory::PlayerInventory,
    screen_handler::{InventoryPlayer, ScreenHandler},
};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_protocol::java::{
    client::play::{
        CSetContainerContent, CSetContainerProperty, CSetContainerSlot, CSetCursorItem,
        CSetPlayerInventory, CSetSelectedSlot,
    },
    server::play::SlotActionType,
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct CursorPlayer(Arc<PlayerInventory>);

impl InventoryPlayer for CursorPlayer {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn get_inventory(&self) -> Arc<PlayerInventory> {
        Arc::clone(&self.0)
    }

    fn drop_item(&self, _: ItemStack, _: bool) {}
    fn has_infinite_materials(&self) -> bool {
        false
    }
    fn is_creative(&self) -> bool {
        false
    }
    fn experience_level(&self) -> i32 {
        0
    }
    fn add_experience_levels(&self, _: i32) {}
    fn enchantment_seed(&self) -> i32 {
        0
    }
    fn set_enchantment_seed(&self, _: i32) {}
    fn enqueue_inventory_packet(&self, _: &CSetContainerContent, _: Option<WindowType>) {}
    fn enqueue_slot_packet(&self, _: &CSetContainerSlot, _: Option<WindowType>, _: usize) {}
    fn enqueue_cursor_packet(&self, _: &CSetCursorItem) {}
    fn enqueue_property_packet(&self, _: &CSetContainerProperty, _: Option<WindowType>) {}
    fn enqueue_slot_set_packet(&self, _: &CSetPlayerInventory) {}
    fn enqueue_set_held_item_packet(&self, _: &CSetSelectedSlot) {}
    fn enqueue_equipment_change(&self, _: &EquipmentSlot, _: &ItemStack) {}
    fn award_experience(&self, _: i32) {}
    fn increment_stat(&self, _: StatisticCategory, _: i32, _: i32) {}
    fn play_block_sound(&self, _: Sound, _: f32) {}
}

fn screen_state_marker(progress: i32, other: i32, count: u8) -> ItemStack {
    let mut state = NbtCompound::new();
    state.put_int("progress", progress);
    let mut data = NbtCompound::new();
    data.put_compound("moddedmc:screen_state", state);
    data.put_int("other", other);
    let mut stack = ItemStack::new(count, &Item::PAPER);
    stack.set_data_component(CustomDataImpl::new(data));
    stack
}

#[test]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
fn catalogue_clicks_preserve_the_cursor_and_reject_stale_samples() {
    let player = CursorPlayer(Arc::new(PlayerInventory::new(
        Arc::new(Mutex::new(EntityEquipment::new())),
        Arc::default(),
    )));
    player.0.set_stack(0, ItemStack::new(5, &Item::BOWL));
    let mut stacks = vec![ItemStack::EMPTY.clone(); 9];
    stacks[0] = ItemStack::new(18, &Item::DIAMOND);
    stacks[2] = ItemStack::new(3, &Item::PAPER);
    let mut access = vec![
        SlotAccess {
            take: false,
            insert: false
        };
        9
    ];
    access[2].take = true;
    let view = Arc::new(Mutex::new(Some(State {
        stacks,
        access,
        policies: vec![0; 9],
        controls: 3,
        return_slots: 4,
        drop_inputs: false,
        wide: None,
    })));
    let accepts: Arc<Rule> = Arc::new(|_, _| false);
    let mut screen = ManagedScreen::new(
        1,
        &player,
        Arc::clone(&view),
        Arc::new(|_| true),
        vec![(0, Arc::new(|_, _| {})), (1, Arc::new(|_, _| {}))],
        &accepts,
        Arc::new(|_| 0),
        &[0; 9],
        Arc::new(|_, _, _, _, _| false),
        Arc::new(|_, _| true),
        None,
    )
    .unwrap();
    let clicks = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&clicks);
    assert!(screen.allow_result_actions(2));
    assert!(!screen.allow_catalogue(2, 0, true, Arc::new(|_, _| {})));
    assert!(!screen.allow_catalogue(4, 0, true, Arc::new(|_, _| {})));
    assert!(!screen.allow_catalogue(1, 8, true, Arc::new(|_, _| {})));
    assert!(screen.allow_catalogue(
        1,
        4,
        true,
        Arc::new(move |_, click| {
            lock(&recorded).push((
                click.kind,
                click.button,
                click.player_slot,
                click.stack.item_count,
                click.cursor.item_count,
            ));
        })
    ));
    assert!(!screen.allow_result_actions(1));
    *lock(&screen.get_behaviour().cursor_stack) = ItemStack::new(2, &Item::PAPER);
    for (slot, button, action) in [
        (0, 1, SlotActionType::Pickup),
        (0, 0, SlotActionType::Throw),
        (2, 0, SlotActionType::QuickMove),
        (36, 0, SlotActionType::QuickMove),
    ] {
        screen.on_slot_click(slot, button, action, &player);
        let action = screen.take_slot_action().unwrap();
        action(&player);
    }
    assert_eq!(
        &*lock(&clicks),
        &[
            (GhostClickKind::Pickup, 1, None, 18, 2),
            (GhostClickKind::SelectOne, 0, None, 18, 2),
            (GhostClickKind::QuickMove, 0, None, 3, 2),
            (GhostClickKind::QuickMove, 0, Some(0), 5, 2),
        ]
    );
    assert_eq!(player.0.get_stack(0).item_count, 5);
    assert_eq!(lock(&screen.get_behaviour().cursor_stack).item_count, 2);
    lock(&view).as_mut().unwrap().stacks[0] = ItemStack::new(7, &Item::EMERALD);
    screen.on_slot_click(0, 0, SlotActionType::Pickup, &player);
    assert!(screen.take_slot_action().is_none());
    player.0.set_stack(0, ItemStack::new(3, &Item::BOWL));
    screen.on_slot_click(36, 0, SlotActionType::QuickMove, &player);
    assert!(screen.take_slot_action().is_none());
}

#[test]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
fn quick_move_restricts_the_whole_gesture_against_the_current_slots() {
    use super::{Str, WideStack, screen::WideState};

    unsafe extern "C" fn limit_one(
        context: Str,
        stack: Str,
        slots: *const Str,
        count: usize,
    ) -> u64 {
        if count != 9 || context.len != 1 || stack.len == 0 || slots.is_null() {
            return 0;
        }
        // SAFETY: the host lends all nine descriptors during this callback.
        let slots = unsafe { std::slice::from_raw_parts(slots, count) };
        if slots[2].len == 0 { 0b101 } else { 0 }
    }

    for wide in [false, true] {
        let player = CursorPlayer(Arc::new(PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::default(),
        )));
        player.0.set_stack(0, ItemStack::new(2, &Item::BOWL));
        let view = Arc::new(Mutex::new(Some(State {
            stacks: vec![ItemStack::EMPTY.clone(); 9],
            access: vec![
                SlotAccess {
                    take: true,
                    insert: true
                };
                9
            ],
            policies: vec![0; 9],
            controls: 0,
            return_slots: 0,
            drop_inputs: false,
            wide: wide.then(|| WideState {
                slots: vec![WideStack::empty(); 9],
                limits: vec![1; 9],
                capacity: None,
            }),
        })));
        let accepts: Arc<Rule> = Arc::new(|_, _| true);
        let mut screen = ManagedScreen::new(
            1,
            &player,
            Arc::clone(&view),
            Arc::new(|_| true),
            Vec::new(),
            &accepts,
            Arc::new(|_| 0b110),
            &[1; 9],
            Arc::new(|_, _, _, _, _| true),
            Arc::new(|_, _| true),
            None,
        )
        .unwrap();
        screen.context = Arc::from([1]);
        screen.route_filter = Some(limit_one);
        // Only slot 2 is permitted by both rules. A second click sees it occupied.
        for _ in 0..2 {
            screen.on_slot_click(36, 0, SlotActionType::QuickMove, &player);
            let state = lock(&view);
            let stacks = &state.as_ref().unwrap().stacks;
            assert!(stacks[0].is_empty() && stacks[1].is_empty());
            assert!(stacks[2].are_equal(&ItemStack::new(1, &Item::BOWL)));
            assert_eq!(player.0.get_stack(0).item_count, 1);
        }
    }
}

#[test]
fn screen_state_refresh_preserves_quick_move_and_exact_item_preimages() {
    let marker = screen_state_marker;
    let open = SlotAccess {
        take: true,
        insert: true,
    };
    let closed = SlotAccess {
        take: false,
        insert: false,
    };
    // Only a presentation-compound change in an inaccessible slot may be
    // refreshed without rejecting the click. Real item mutations must fail.
    for (next_marker, next_item, marker_access, accepted) in [
        (marker(2, 7, 1), ItemStack::EMPTY.clone(), closed, true),
        (marker(2, 8, 1), ItemStack::EMPTY.clone(), closed, false),
        (marker(2, 7, 2), ItemStack::EMPTY.clone(), closed, false),
        (
            ItemStack::new(1, &Item::PAPER),
            ItemStack::EMPTY.clone(),
            closed,
            false,
        ),
        (
            marker(2, 7, 1),
            ItemStack::new(1, &Item::DIAMOND),
            closed,
            false,
        ),
        (marker(2, 7, 1), ItemStack::EMPTY.clone(), open, false),
    ] {
        assert_screen_state_click(&next_marker, &next_item, marker_access, accepted);
    }
}

#[expect(clippy::unwrap_used, reason = "fixture assertions")]
fn assert_screen_state_click(
    next_marker: &ItemStack,
    next_item: &ItemStack,
    marker_access: SlotAccess,
    accepted: bool,
) {
    let open = SlotAccess {
        take: true,
        insert: true,
    };
    let player = CursorPlayer(Arc::new(PlayerInventory::new(
        Arc::new(Mutex::new(EntityEquipment::new())),
        Arc::default(),
    )));
    let bowl = ItemStack::new(1, &Item::BOWL);
    player.0.set_stack(0, bowl.clone());
    let mut stacks = vec![ItemStack::EMPTY.clone(); 9];
    stacks[8] = screen_state_marker(1, 7, 1);
    let mut access = vec![open; 9];
    access[8] = marker_access;
    let view: View = Arc::new(Mutex::new(Some(State {
        stacks: stacks.clone(),
        access: access.clone(),
        policies: vec![0; 9],
        controls: 0,
        return_slots: 0,
        drop_inputs: false,
        wide: None,
    })));
    let accepts: Arc<Rule> = Arc::new(|_, _| true);
    let calls = Arc::new(AtomicUsize::new(0));
    let persist_calls = Arc::clone(&calls);
    let expected_marker = next_marker.clone();
    let expected_bowl = bowl.clone();
    let mut screen = ManagedScreen::new(
        1,
        &player,
        Arc::clone(&view),
        Arc::new(|_| true),
        Vec::new(),
        &accepts,
        Arc::new(|_| 1),
        &[0; 9],
        Arc::new(move |_, transfer, _, _, _| {
            persist_calls.fetch_add(1, Ordering::Relaxed);
            assert!(transfer.before_container[0].is_empty());
            assert!(transfer.after_container[0].are_equal(&expected_bowl));
            assert!(transfer.before_container[8].are_equal(&expected_marker));
            assert!(transfer.after_container[8].are_equal(&expected_marker));
            true
        }),
        Arc::new(|_, _| true),
        None,
    )
    .unwrap();
    let player_slot = screen.get_behaviour().slots[9..]
        .iter()
        .position(|slot| slot.get_index() == 0)
        .unwrap()
        + 9;
    stacks[0] = next_item.clone();
    stacks[8] = next_marker.clone();
    assert!(apply_mutation_with_before(
        &view,
        stacks,
        access,
        vec![0; 9],
        None,
        Recovery::Strict,
        || true
    ));
    // No screen sync between the guarded mutation and the packet.
    screen.on_slot_click(player_slot as i32, 0, SlotActionType::QuickMove, &player);
    assert_eq!(calls.load(Ordering::Relaxed), usize::from(accepted));
    let state = lock(&view);
    let state = state.as_ref().unwrap();
    assert!(state.stacks[8].are_equal(next_marker));
    if accepted {
        assert!(player.0.get_stack(0).is_empty());
        assert!(state.stacks[0].are_equal(&bowl));
    } else {
        assert!(player.0.get_stack(0).are_equal(&bowl));
        assert!(state.stacks[0].are_equal(next_item));
    }
}
