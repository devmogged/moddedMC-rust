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
    native_menu::SlotAccess,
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
        Arc::new(move |_, transfer, _, _| {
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
