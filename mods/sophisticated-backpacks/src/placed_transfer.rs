//! Physical backpack transitions through the shared archive/player/cell journal.
//! Call only from a validated player action outside native held-slot locks.
use super::*;
use moddedmc_api::{
    Pos,
    content::EntitySnapshot,
    player_transactions::{ArchiveEdit, CellEdit, InventorySnapshot, StackEdit},
};

const ENTITY_ID: &str = "sophisticatedbackpacks:placed_backpack";

impl HorizontalFacing {
    fn property(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }
}

fn state_selector(tier: u8, facing: HorizontalFacing, waterlogged: bool) -> Option<String> {
    let name = TIERS.get(usize::from(tier))?.0;
    Some(format!(
        "{NS}{name}_block[facing={},waterlogged={waterlogged}]",
        facing.property()
    ))
}

fn entity_fields(placed: &PlacedCarrier) -> HashMap<String, Value> {
    let [x, y, z] = placed.position;
    HashMap::from([
        ("id".into(), Value::String(ENTITY_ID.into())),
        ("x".into(), Value::Int(x)),
        ("y".into(), Value::Int(y)),
        ("z".into(), Value::Int(z)),
        (
            "carrier".into(),
            Value::ByteArray(fastnbt::ByteArray::new(
                placed.stack.iter().map(|byte| *byte as i8).collect(),
            )),
        ),
    ])
}

fn matches_entity(placed: &PlacedCarrier, raw: &[u8]) -> bool {
    fastnbt::from_bytes::<HashMap<String, Value>>(raw)
        .is_ok_and(|fields| fields == entity_fields(placed))
}

fn available(store: &Store, id: u64, views: &HashMap<u64, ActiveView>) -> bool {
    let root = store.canonical(id);
    !views.keys().any(|other| store.canonical(*other) == root)
}

#[allow(clippy::too_many_arguments)]
fn commit(
    world: World<'_>,
    player: Entity<'_>,
    key: Key,
    before: Option<&[u8]>,
    store: &Store,
    snapshot: &InventorySnapshot,
    after: &[Vec<u8>],
    cell: CellEdit<'_>,
) -> Option<bool> {
    if snapshot.slots.len() != 41 || after.len() != 41 || !store.placements_valid() {
        return None;
    }
    let replacement = serde_json::to_vec(store).ok()?;
    let slots: Vec<_> = snapshot
        .slots
        .iter()
        .zip(after)
        .enumerate()
        .map(|(slot, (expected, replacement))| SlotEdit {
            slot: slot as u32,
            expected,
            replacement,
        })
        .collect();
    Some(
        player_transactions::require_archive_cell_transfers()
            .ok()?
            .compare(
                world,
                player,
                ArchiveEdit {
                    key,
                    expected: before,
                    replacement: &replacement,
                    slots: &slots,
                    selected: Some(snapshot.selected),
                    selected_after: None,
                    cursor: Some(StackEdit {
                        expected: &snapshot.cursor,
                        replacement: &snapshot.cursor,
                    }),
                    item: None,
                },
                cell,
            ),
    )
}

fn empty_state(content: content::Content, waterlogged: bool) -> Option<u32> {
    content.state(if waterlogged {
        "minecraft:water[level=0]"
    } else {
        "minecraft:air"
    })
}

/// Reserve or move exactly one held carrier into the observed air/source-water
/// cell. The ledger and physical entity receive the same immutable stack.
pub(super) fn place(
    world: World<'_>,
    player: Entity<'_>,
    position: Pos,
    slot: usize,
    expected_stack: &[u8],
    facing: HorizontalFacing,
    waterlogged: bool,
) -> Option<bool> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    let views = ACTIVE.try_lock().ok()?;
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)?;
    let mut store = match before.as_deref() {
        Some(bytes) => Store::decode(bytes)?,
        None => Store::default(),
    };
    let snapshot = host.transfers.snapshot(player)?;
    if slot != usize::from(snapshot.selected) && slot != 40 {
        return None;
    }
    let stack = snapshot.slots.get(slot)?.clone();
    if !same_stack(&Some(stack.clone()), &Some(expected_stack.to_vec())) {
        return None;
    }
    let (tier, identity) = carrier(&stack)?;
    if let Identity::Existing(id) = identity
        && !available(&store, id, &views)
    {
        return None;
    }
    let content = content::require().ok()?;
    let expected = empty_state(content, waterlogged)?;
    let replacement_state = content.state(&state_selector(tier, facing, waterlogged)?)?;
    let placement = PlacedCarrier {
        dimension: world.dimension_id()?.into(),
        position: [position.x, position.y, position.z],
        facing,
        waterlogged,
        stack,
    };
    let (id, after) = store.plan_placement(placement, &snapshot.slots, slot, &snapshot.cursor)?;
    let nbt = fastnbt::to_bytes(&entity_fields(store.placed.get(&id)?)).ok()?;
    commit(
        world,
        player,
        key,
        before.as_deref(),
        &store,
        &snapshot,
        &after,
        CellEdit {
            position,
            state: expected,
            incarnation: 0,
            expected: None,
            replacement_state,
            replacement: Some(&nbt),
        },
    )
}

/// Restore the exact carrier to the empty selected hand, restoring source
/// water if needed. A mismatching or replaced entity cannot release the bag.
pub(super) fn take(
    world: World<'_>,
    player: Entity<'_>,
    position: Pos,
    observed: &EntitySnapshot,
    admin: bool,
) -> Option<bool> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    let views = ACTIVE.try_lock().ok()?;
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let dimension = world.dimension_id()?;
    let coordinates = [position.x, position.y, position.z];
    let (&id, placed) = store
        .placed
        .iter()
        .find(|(_, placed)| placed.dimension == dimension && placed.position == coordinates)?;
    let placed = placed.clone();
    let (_, tier) = single_bag(&placed.stack)?;
    let content = content::require().ok()?;
    let expected_state =
        content.state(&state_selector(tier, placed.facing, placed.waterlogged)?)?;
    if observed.incarnation == 0
        || observed.state != expected_state
        || !matches_entity(&placed, &observed.nbt)
        || !available(&store, id, &views)
    {
        return None;
    }
    let snapshot = host.transfers.snapshot(player)?;
    let after = store.plan_pickup(
        &placed,
        &snapshot.slots,
        usize::from(snapshot.selected),
        &snapshot.cursor,
        admin,
    )?;
    commit(
        world,
        player,
        key,
        Some(&before),
        &store,
        &snapshot,
        &after,
        CellEdit {
            position,
            state: observed.state,
            incarnation: observed.incarnation,
            expected: Some(&observed.nbt),
            replacement_state: empty_state(content, placed.waterlogged)?,
            replacement: None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_image_binds_exact_carrier_and_coordinates() {
        let raw = marker("sophisticatedbackpacks:backpack").unwrap();
        let mut placed = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [-4, 64, 9],
            facing: HorizontalFacing::West,
            waterlogged: true,
            stack: with_new_identity(&raw, 17).unwrap(),
        };
        let bytes = fastnbt::to_bytes(&entity_fields(&placed)).unwrap();
        assert!(matches_entity(&placed, &bytes));
        placed.position[0] += 1;
        assert!(!matches_entity(&placed, &bytes));
        placed.position[0] -= 1;
        placed.stack = with_new_identity(&raw, 18).unwrap();
        assert!(!matches_entity(&placed, &bytes));
        assert_eq!(
            state_selector(0, placed.facing, placed.waterlogged).as_deref(),
            Some("sophisticatedbackpacks:backpack_block[facing=west,waterlogged=true]")
        );
    }
}
