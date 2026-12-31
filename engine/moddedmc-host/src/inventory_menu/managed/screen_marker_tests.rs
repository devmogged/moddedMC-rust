use super::{
    Arc, ItemStack, ManagedScreen, Mutex, Recovery, Rule, State, View, apply_mutation_with_before,
    lock,
};
use pumpkin_data::{
    data_component_impl::{CustomDataImpl, EquipmentSlot, ItemNameImpl},
    item::Item,
    screen::WindowType,
    sound::Sound,
    statistic::StatisticCategory,
};
use pumpkin_inventory::{
    entity_equipment::EntityEquipment,
    inventory::Inventory,
    native_menu::{GhostClickKind, MenuSave, PlayerSnapshot, SlotAccess},
    player::player_inventory::PlayerInventory,
    screen_handler::{
        InventoryPlayer, PlayerReturnClick, PlayerReturnCommitFence, PlayerReturnCommitLease,
        ScreenHandler,
    },
    sync_handler::SyncHandler,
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

#[derive(Default)]
struct ReturnTestSupport {
    save: Mutex<()>,
    equipment: Mutex<Vec<(EquipmentSlot, ItemStack)>>,
}

struct CursorPlayer(Arc<PlayerInventory>, Option<Arc<ReturnTestSupport>>);

impl InventoryPlayer for CursorPlayer {
    fn prepare_menu_save(&self, _: &ItemStack) -> Option<MenuSave<'_>> {
        let support = self.1.as_ref()?;
        Some(MenuSave::new(
            1,
            2,
            NbtCompound::new(),
            (0, [0; 32]),
            lock(&support.save),
        ))
    }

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
    fn enqueue_equipment_change(&self, slot: &EquipmentSlot, stack: &ItemStack) {
        if let Some(support) = &self.1 {
            lock(&support.equipment).push((slot.clone(), stack.clone()));
        }
    }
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
    let player = CursorPlayer(
        Arc::new(PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::default(),
        )),
        None,
    );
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
        let player = CursorPlayer(
            Arc::new(PlayerInventory::new(
                Arc::new(Mutex::new(EntityEquipment::new())),
                Arc::default(),
            )),
            None,
        );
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
    let player = CursorPlayer(
        Arc::new(PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::default(),
        )),
        None,
    );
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReturnCase {
    Accept,
    RefusePersistence,
    RefuseFence,
    BusySelection,
    ChangedSelection,
    RetiredBeforeClose,
    RefusedClose,
    StaleRevision,
    NoPacketContext,
    MissingFullCursor,
    BusyViewCapture,
    RealContainerChange,
    ChangedOtherComponent,
    MissingName,
    ChangedLabelCount,
    ChangedLabelItem,
    LockedControl,
    OpenLabel,
    ChangedPlayer,
    ChangedCursor,
    ChangedDestination,
}

struct TestReturnFence<'a> {
    gate: &'a Mutex<()>,
    refuse: bool,
    attempted: bool,
}

struct TestReturnLease<'a> {
    _guard: std::sync::MutexGuard<'a, ()>,
}

impl PlayerReturnCommitLease for TestReturnLease<'_> {}

impl PlayerReturnCommitFence for TestReturnFence<'_> {
    fn try_enter(&mut self) -> Option<Box<dyn PlayerReturnCommitLease + '_>> {
        if std::mem::replace(&mut self.attempted, true) || self.refuse {
            return None;
        }
        Some(Box::new(TestReturnLease {
            _guard: self.gate.try_lock().ok()?,
        }))
    }
}

fn fuel_label(name: &'static str) -> ItemStack {
    let mut stack = ItemStack::new(1, &Item::BLAZE_POWDER);
    stack.set_data_component(ItemNameImpl { name: name.into() });
    stack
}

#[test]
fn ordinary_player_return_refreshes_only_a_locked_label() {
    for case in [
        ReturnCase::Accept,
        ReturnCase::RefusePersistence,
        ReturnCase::RefuseFence,
        ReturnCase::BusySelection,
        ReturnCase::ChangedSelection,
        ReturnCase::RetiredBeforeClose,
        ReturnCase::RefusedClose,
        ReturnCase::StaleRevision,
        ReturnCase::NoPacketContext,
        ReturnCase::MissingFullCursor,
        ReturnCase::BusyViewCapture,
        ReturnCase::RealContainerChange,
        ReturnCase::ChangedOtherComponent,
        ReturnCase::MissingName,
        ReturnCase::ChangedLabelCount,
        ReturnCase::ChangedLabelItem,
        ReturnCase::LockedControl,
        ReturnCase::OpenLabel,
        ReturnCase::ChangedPlayer,
        ReturnCase::ChangedCursor,
        ReturnCase::ChangedDestination,
    ] {
        assert_player_return(case);
    }
}

#[expect(clippy::unwrap_used, reason = "fixture assertions")]
fn return_screen(
    case: ReturnCase,
    player: &CursorPlayer,
    view: &View,
    calls: &Arc<AtomicUsize>,
    gate: &Arc<Mutex<()>>,
    cursor: &ItemStack,
    next_stacks: &[ItemStack],
) -> ManagedScreen {
    let persist_calls = Arc::clone(calls);
    let live_inventory = Arc::clone(&player.0);
    let gate = Arc::clone(gate);
    let expected_cursor = cursor.clone();
    let expected = next_stacks.to_vec();
    let accepts: Arc<Rule> = Arc::new(|_, _| true);
    ManagedScreen::new(
        1,
        player,
        Arc::clone(view),
        Arc::new(|_| true),
        if case == ReturnCase::LockedControl {
            vec![(11, Arc::new(|_, _| {}))]
        } else {
            Vec::new()
        },
        &accepts,
        Arc::new(|_| 0),
        &[64; 27],
        Arc::new(move |_, transfer, wide, _, _| {
            persist_calls.fetch_add(1, Ordering::Relaxed);
            if case == ReturnCase::RefusedClose {
                return false;
            }
            assert!(gate.try_lock().is_err());
            assert!(live_inventory.try_selection_gate().is_none());
            assert!(transfer.player_save.is_some());
            assert!(wide.is_none());
            assert!(!transfer.container_changed());
            assert!(transfer.overflow.is_empty() && transfer.drops.is_empty());
            assert!(transfer.before_cursor.are_equal(&expected_cursor));
            assert!(transfer.after_cursor.is_empty());
            assert!(transfer.before_player.main()[8].is_empty());
            assert!(transfer.after_player.main()[8].are_equal(&expected_cursor));
            assert_eq!(transfer.before_container.len(), expected.len());
            assert!(
                transfer
                    .before_container
                    .iter()
                    .zip(&expected)
                    .all(|(a, b)| a.are_equal(b))
            );
            case != ReturnCase::RefusePersistence
        }),
        Arc::new(|_, _| true),
        None,
    )
    .unwrap()
}

struct ReturnFixture {
    player: CursorPlayer,
    support: Arc<ReturnTestSupport>,
    cursor: ItemStack,
    view: View,
    stacks: Vec<ItemStack>,
    calls: Arc<AtomicUsize>,
    gate: Arc<Mutex<()>>,
    screen: ManagedScreen,
}

fn return_fixture(case: ReturnCase) -> ReturnFixture {
    let support = Arc::new(ReturnTestSupport::default());
    let player = CursorPlayer(
        Arc::new(PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::default(),
        )),
        Some(Arc::clone(&support)),
    );
    player.0.set_selected_slot(8);
    player.0.set_stack(5, ItemStack::new(1, &Item::DIAMOND));
    let mut cursor = ItemStack::new(2, &Item::GOLD_INGOT);
    let mut proof = NbtCompound::new();
    proof.put_int("AwardMark", 668104);
    cursor.set_data_component(CustomDataImpl::new(proof));

    let open = SlotAccess {
        take: true,
        insert: true,
    };
    let closed = SlotAccess {
        take: false,
        insert: false,
    };
    let mut access = vec![open; 27];
    access[11] = if case == ReturnCase::OpenLabel {
        open
    } else {
        closed
    };
    let mut stacks = vec![ItemStack::EMPTY.clone(); 27];
    stacks[11] = fuel_label("Fuel: 698 ticks left");
    stacks[14] = ItemStack::new(1, &Item::GOLD_INGOT);
    let view = Arc::new(Mutex::new(Some(State {
        stacks: stacks.clone(),
        access: access.clone(),
        policies: vec![0; 27],
        controls: if case == ReturnCase::LockedControl {
            1 << 11
        } else {
            0
        },
        return_slots: 0,
        drop_inputs: false,
        wide: None,
    })));
    stacks[11] = fuel_label("Fuel: 688 ticks left");
    if case == ReturnCase::RealContainerChange {
        stacks[14] = ItemStack::new(2, &Item::GOLD_INGOT);
    }
    if case == ReturnCase::ChangedOtherComponent {
        let mut data = NbtCompound::new();
        data.put_int("unrelated", 1);
        stacks[11].set_data_component(CustomDataImpl::new(data));
    } else if case == ReturnCase::MissingName {
        stacks[11] = ItemStack::new(1, &Item::BLAZE_POWDER);
    } else if case == ReturnCase::ChangedLabelCount {
        stacks[11] = stacks[11].copy_with_count(2);
    } else if case == ReturnCase::ChangedLabelItem {
        stacks[11] = ItemStack::new(1, &Item::CHARCOAL);
        stacks[11].set_data_component(ItemNameImpl {
            name: "Fuel: 688 ticks left".into(),
        });
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Mutex::new(()));
    let mut screen = return_screen(case, &player, &view, &calls, &gate, &cursor, &stacks);
    *lock(&screen.get_behaviour().cursor_stack) = cursor.clone();
    screen.update_sync_handler(Arc::new(SyncHandler::new()));
    assert!(apply_mutation_with_before(
        &view,
        stacks.clone(),
        access,
        vec![0; 27],
        None,
        Recovery::Strict,
        || true,
    ));
    ReturnFixture {
        player,
        support,
        cursor,
        view,
        stacks,
        calls,
        gate,
        screen,
    }
}

#[expect(clippy::unwrap_used, reason = "fixture assertions")]
fn assert_player_return(case: ReturnCase) {
    let ReturnFixture {
        player,
        support,
        cursor,
        view,
        stacks,
        calls,
        gate,
        mut screen,
    } = return_fixture(case);
    let context = capture_return_context(case, &player, &mut screen, &view);
    mutate_return_after_capture(case, &player, &mut screen, &cursor, &calls);
    let before_player = PlayerSnapshot::capture(&player.0);
    let before_cursor = lock(&screen.get_behaviour().cursor_stack).clone();
    let before_calls = calls.load(Ordering::Relaxed);
    let busy = (case == ReturnCase::BusySelection).then(|| player.0.try_selection_gate().unwrap());
    let mut fence = TestReturnFence {
        gate: &gate,
        refuse: case == ReturnCase::RefuseFence,
        attempted: false,
    };
    if let Some(before) = context {
        let result = screen.on_player_return_slot_click(
            62,
            0,
            SlotActionType::Pickup,
            &player,
            &before,
            &mut fence,
        );
        assert_eq!(
            result,
            if case == ReturnCase::Accept {
                PlayerReturnClick::Committed
            } else {
                PlayerReturnClick::Refused
            }
        );
    } else {
        assert!(matches!(
            case,
            ReturnCase::StaleRevision
                | ReturnCase::NoPacketContext
                | ReturnCase::MissingFullCursor
                | ReturnCase::BusyViewCapture
                | ReturnCase::RealContainerChange
                | ReturnCase::ChangedOtherComponent
                | ReturnCase::MissingName
                | ReturnCase::ChangedLabelCount
                | ReturnCase::ChangedLabelItem
                | ReturnCase::LockedControl
                | ReturnCase::OpenLabel
        ));
        screen.on_slot_click(62, 0, SlotActionType::Pickup, &player);
    }
    drop(busy);
    let accepted = case == ReturnCase::Accept;
    let checkpoint_attempt = matches!(case, ReturnCase::Accept | ReturnCase::RefusePersistence);
    assert_eq!(
        calls.load(Ordering::Relaxed),
        before_calls + usize::from(checkpoint_attempt)
    );
    assert_return_inventory(
        &player,
        &screen,
        &support,
        &before_player,
        &before_cursor,
        accepted,
    );
    let view = lock(&view);
    assert!(
        view.as_ref()
            .unwrap()
            .stacks
            .iter()
            .zip(&stacks)
            .all(|(a, b)| a.are_equal(b))
    );
    assert_eq!(
        fence.attempted,
        matches!(
            case,
            ReturnCase::Accept
                | ReturnCase::RefusePersistence
                | ReturnCase::RefuseFence
                | ReturnCase::BusySelection
        )
    );
    assert!(gate.try_lock().is_ok());
}

fn capture_return_context(
    case: ReturnCase,
    player: &CursorPlayer,
    screen: &mut ManagedScreen,
    view: &View,
) -> Option<pumpkin_inventory::screen_handler::PlayerReturnBefore> {
    let revision = screen.get_behaviour().revision.load(Ordering::Relaxed) as i32;
    if case == ReturnCase::BusyViewCapture {
        busy_view_refuses_capture(player, screen, view, revision);
        return None;
    }
    if case == ReturnCase::MissingFullCursor {
        screen
            .get_behaviour_mut()
            .previous_cursor_stack
            .received_stack = None;
    }
    if case == ReturnCase::NoPacketContext {
        None
    } else {
        screen.player_return_before(
            62,
            0,
            &SlotActionType::Pickup,
            player,
            if case == ReturnCase::StaleRevision {
                revision + 1
            } else {
                revision
            },
        )
    }
}

fn busy_view_refuses_capture(
    player: &CursorPlayer,
    screen: &ManagedScreen,
    view: &View,
    revision: i32,
) {
    let held = lock(view);
    std::thread::scope(|scope| {
        let (sender, receiver) = std::sync::mpsc::channel();
        scope.spawn(move || {
            let eligible = screen
                .player_return_before(62, 0, &SlotActionType::Pickup, player, revision)
                .is_none();
            let control = screen
                .player_return_before(11, 0, &SlotActionType::Pickup, player, revision)
                .is_none();
            let quick_move = screen
                .player_return_before(62, 0, &SlotActionType::QuickMove, player, revision)
                .is_none();
            let _ = sender.send(eligible && control && quick_move);
        });
        let result = receiver.recv_timeout(std::time::Duration::from_secs(5));
        // Release even if a regression blocks the worker, so the test joins
        // and reports a bounded refusal rather than leaving CI hung.
        drop(held);
        assert_eq!(result, Ok(true));
    });
}

fn mutate_return_after_capture(
    case: ReturnCase,
    player: &CursorPlayer,
    screen: &mut ManagedScreen,
    cursor: &ItemStack,
    calls: &AtomicUsize,
) {
    match case {
        ReturnCase::RetiredBeforeClose => screen.begin_ordinary_close(),
        ReturnCase::RefusedClose => {
            screen.on_closed(player);
            assert!(!screen.player_return_unretired());
            assert!(lock(&screen.get_behaviour().cursor_stack).are_equal(cursor));
            assert_eq!(calls.load(Ordering::Relaxed), 1);
        }
        ReturnCase::ChangedSelection => player.0.set_selected_slot(7),
        ReturnCase::ChangedPlayer => player.0.set_stack(4, ItemStack::new(1, &Item::EMERALD)),
        ReturnCase::ChangedCursor => {
            *lock(&screen.get_behaviour().cursor_stack) = ItemStack::new(1, &Item::BOWL);
        }
        ReturnCase::ChangedDestination => player.0.set_stack(8, ItemStack::new(1, &Item::EMERALD)),
        _ => {}
    }
}

fn assert_return_inventory(
    player: &CursorPlayer,
    screen: &ManagedScreen,
    support: &ReturnTestSupport,
    before_player: &PlayerSnapshot,
    before_cursor: &ItemStack,
    accepted: bool,
) {
    let after = PlayerSnapshot::capture(&player.0);
    let equipment = lock(&support.equipment);
    if accepted {
        assert!(player.0.get_stack(8).are_equal(before_cursor));
        assert!(lock(&screen.get_behaviour().cursor_stack).is_empty());
        assert_eq!(before_player.selected(), after.selected());
        assert!(
            before_player
                .main()
                .iter()
                .zip(after.main())
                .enumerate()
                .all(|(i, (old, new))| i == 8 || old.are_equal(new))
        );
        assert!(after.equipment().is_empty());
        assert_eq!(equipment.len(), 1);
        assert_eq!(equipment[0].0, EquipmentSlot::MAIN_HAND);
        assert!(equipment[0].1.are_equal(before_cursor));
    } else {
        assert!(after.same_state(before_player));
        assert!(lock(&screen.get_behaviour().cursor_stack).are_equal(before_cursor));
        assert!(equipment.is_empty());
    }
}
