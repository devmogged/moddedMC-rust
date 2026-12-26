use moddedmc_api::{
    Pos,
    abi::{ENTITY_SNEAKING, UNLOADED_STATE},
    content::{EntitySnapshot, NeighborShape, Placement, ShapeBox, World},
    interaction::BlockItemPlaced,
    multi_entity_cas::{self, Participant},
};

use crate::{
    API, View,
    blocks::{Family, HORIZONTAL, Storage, horizontal_facing, storage},
    inventory::{Compound, Inventory},
    locking, packing, stack_upgrades,
};

const LEFT: &str = "left";
const RIGHT: &str = "right";
const SINGLE: &str = "single";
const OFFSETS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
const SHAPES: [[ShapeBox; 1]; 4] = [
    [ShapeBox {
        min: [1, 0, 0],
        max: [15, 14, 15],
    }],
    [ShapeBox {
        min: [1, 0, 1],
        max: [16, 14, 15],
    }],
    [ShapeBox {
        min: [1, 0, 1],
        max: [15, 14, 16],
    }],
    [ShapeBox {
        min: [0, 0, 1],
        max: [15, 14, 15],
    }],
];

#[derive(Clone, Copy)]
struct Chest<'a> {
    facing: usize,
    half: &'a str,
    wood: Option<&'a str>,
    id: &'a str,
    wet: &'a str,
}

impl<'a> Chest<'a> {
    fn read(description: &'a str) -> Option<Self> {
        let (id, properties) = description.strip_suffix(']')?.split_once('[')?;
        let get = |key: &str| {
            properties.split(',').find_map(|part| {
                let (property, value) = part.split_once('=')?;
                (property == key).then_some(value)
            })
        };
        Some(Self {
            id,
            facing: HORIZONTAL
                .iter()
                .position(|(face, _)| Some(*face) == get("facing"))?,
            half: get("type")?,
            wet: get("waterlogged")?,
            wood: get("wood"),
        })
    }

    fn with_half(self, half: &str) -> Option<u32> {
        let face = HORIZONTAL[self.facing].0;
        let wood = self
            .wood
            .map_or_else(String::new, |wood| format!(",wood={wood}"));
        API.get()?.content.state(&format!(
            "{}[facing={face},type={half},waterlogged={}{}]",
            self.id, self.wet, wood
        ))
    }

    fn direction(self) -> usize {
        (self.facing + if self.half == LEFT { 1 } else { 3 }) % 4
    }

    fn matches(self, other: Self) -> bool {
        self.id == other.id
            && self.facing == other.facing
            && self.wood.unwrap_or("acacia") == other.wood.unwrap_or("acacia")
    }
}

pub(crate) fn single_state(state: u32) -> Option<u32> {
    Chest::read(&API.get()?.content.describe_state(state)?)?.with_half(SINGLE)
}

pub(crate) fn is_double(state: u32) -> bool {
    API.get()
        .and_then(|api| api.content.describe_state(state))
        .is_some_and(|description| {
            Chest::read(&description).is_some_and(|chest| chest.half != SINGLE)
        })
}

/// Exact pair in inventory order (main/right, then left). Packed pairs cannot
/// be opened as a Container, but their two saved cells remain authoritative.
pub(crate) fn packing_pair(
    world: World<'_>,
    pos: Pos,
    packed: bool,
) -> Option<Vec<(Pos, EntitySnapshot)>> {
    let current = world.entity_snapshot(pos)?;
    let api = API.get()?;
    let description = api.content.describe_state(current.state)?;
    let chest = Chest::read(&description)?;
    if !matches!(chest.half, LEFT | RIGHT) || packing::is_packed_bytes(&current.nbt) != packed {
        return None;
    }
    let other_pos = offset(pos, chest.direction());
    let other = world.entity_snapshot(other_pos)?;
    let description = api.content.describe_state(other.state)?;
    let partner = Chest::read(&description)?;
    if !chest.matches(partner)
        || partner.half != if chest.half == RIGHT { LEFT } else { RIGHT }
        || packing::is_packed_bytes(&other.nbt) != packed
    {
        return None;
    }
    Some(if chest.half == RIGHT {
        vec![(pos, current), (other_pos, other)]
    } else {
        vec![(other_pos, other), (pos, current)]
    })
}

/// Restore the main and secondary halves in the new placement direction.
pub(crate) fn packed_positions(origin: Pos, facing: usize) -> [Pos; 2] {
    [origin, offset(origin, (facing + 3) % 4)]
}

pub(crate) fn shape(properties: &str) -> Option<&'static [ShapeBox]> {
    let description = format!("chest[{properties}]");
    let chest = Chest::read(&description)?;
    (chest.half != SINGLE).then(|| SHAPES[chest.direction()].as_slice())
}

fn offset(pos: Pos, direction: usize) -> Pos {
    let (x, z) = OFFSETS[direction];
    Pos {
        x: pos.x + x,
        y: pos.y,
        z: pos.z + z,
    }
}

fn state(world: World<'_>, pos: Pos) -> Option<u32> {
    world.block_state(pos)
}

pub(crate) fn sneak_placement(p: &Placement<'_>, storage: &Storage, wet: bool) -> Option<u32> {
    if !p.sneak {
        return None;
    }
    let direction = match p.face {
        2 => 0,
        5 => 1,
        3 => 2,
        4 => 3,
        _ => return None,
    };
    let api = API.get()?;
    let neighbor = p.world.entity_snapshot(offset(p.position, direction))?;
    let description = api.content.describe_state(neighbor.state)?;
    let chest = Chest::read(&description)?;
    if chest.id != storage.id
        || chest.half != SINGLE
        || chest.facing % 2 == direction % 2
        || packing::is_packed_bytes(&neighbor.nbt)
        || crate::linked_storage::has_marker(&neighbor.nbt)
    {
        return None;
    }
    let half = if (chest.facing + 1) % 4 == direction {
        LEFT
    } else {
        RIGHT
    };
    Chest {
        wet: if wet { "true" } else { "false" },
        wood: None,
        ..chest
    }
    .with_half(half)
}

pub(crate) fn placed(event: &BlockItemPlaced<'_>) {
    let world = event.world;
    let pos = event.position;
    let Some(api) = API.get() else { return };
    let Some(current) = world.entity_snapshot(pos) else {
        return;
    };
    let Some(description) = api.content.describe_state(current.state) else {
        return;
    };
    let Some(chest) = Chest::read(&description) else {
        return;
    };
    // A re-placed portable chest has already restored its physical upgrades.
    // Validate/move it through the same owner-aware join as an upgraded neighbor.
    if packing::is_packed_bytes(&current.nbt) || crate::linked_storage::has_marker(&current.nbt) {
        return;
    }

    let sides = if chest.half == SINGLE {
        if event.player.flags() & ENTITY_SNEAKING != 0 {
            return;
        }
        &[LEFT, RIGHT][..]
    } else {
        std::slice::from_ref(&chest.half)
    };
    for &half in sides {
        let other_half = if half == LEFT { RIGHT } else { LEFT };
        let other_pos = offset(pos, Chest { half, ..chest }.direction());
        let Some(neighbor) = world.entity_snapshot(other_pos) else {
            continue;
        };
        let Some(other_description) = api.content.describe_state(neighbor.state) else {
            continue;
        };
        let Some(other) = Chest::read(&other_description) else {
            continue;
        };
        if other.half != SINGLE
            || !chest.matches(other)
            || packing::is_packed_bytes(&neighbor.nbt)
            || crate::linked_storage::has_marker(&neighbor.nbt)
        {
            continue;
        }
        let ((left_pos, left), (right_pos, right)) = if half == LEFT {
            ((pos, &current), (other_pos, &neighbor))
        } else {
            ((other_pos, &neighbor), (pos, &current))
        };
        let Some((left_data, right_data)) = join_upgrades(world, left, right) else {
            continue;
        };
        let (Some(next), Some(next_other)) = (chest.with_half(half), other.with_half(other_half))
        else {
            continue;
        };
        if current.state != next && !world.compare_state(pos, current.state, next) {
            return;
        }
        if world.compare_state(other_pos, neighbor.state, next_other) {
            let (left_state, right_state) = if half == LEFT {
                (next, next_other)
            } else {
                (next_other, next)
            };
            if left_data.is_empty()
                || compare_upgrades(
                    world,
                    (left_pos, left, left_state, &left_data),
                    (right_pos, right, right_state, &right_data),
                )
            {
                world.update_comparator_output(pos);
                world.update_comparator_output(other_pos);
                crate::upgrade_visual::refresh(world, left_pos);
                crate::upgrade_visual::refresh(world, right_pos);
                crate::tier_visual::refresh(world, left_pos);
                crate::tier_visual::refresh(world, right_pos);
                return;
            }
            world.compare_state(other_pos, next_other, neighbor.state);
        }
        if current.state != next {
            world.compare_state(pos, next, current.state);
        }
    }
    if chest.half != SINGLE {
        let facing = event
            .player
            .view()
            .map_or(chest.facing, |view| horizontal_facing(view.yaw));
        if let Some(single) = (Chest { facing, ..chest }).with_half(SINGLE) {
            world.compare_state(pos, current.state, single);
        }
    }
}

fn join_upgrades(
    world: World<'_>,
    left: &EntitySnapshot,
    right: &EntitySnapshot,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let storage = storage(right.state)?;
    let mut left: Compound = fastnbt::from_bytes(&left.nbt).ok()?;
    let mut right: Compound = fastnbt::from_bytes(&right.nbt).ok()?;
    let moved = stack_upgrades::has_installed(&left);
    if moved && stack_upgrades::has_installed(&right) {
        return None;
    }
    let synchronized = locking::sync_upgrade_visibility(&mut left, &right);
    let left_size_changed = crate::upgrade_slots::remember(storage, &mut left);
    let size_changed = crate::upgrade_slots::join(storage, &left, &mut right);
    let tier = locking::shows_tier(&right);
    let tier_changed = locking::shows_tier(&left) != tier;
    if tier_changed {
        locking::set_tier(&mut left, tier);
    }
    let compression = crate::compression::rebind_on_join(world, storage, &mut left, &mut right)?;
    if !moved
        && !synchronized
        && !tier_changed
        && !size_changed
        && !left_size_changed
        && !compression
    {
        return Some((Vec::new(), Vec::new()));
    }
    if moved {
        stack_upgrades::move_installed(&mut left, &mut right);
    }
    Some((
        fastnbt::to_bytes(&left).ok()?,
        fastnbt::to_bytes(&right).ok()?,
    ))
}

fn compare_upgrades(
    world: World<'_>,
    left: (Pos, &EntitySnapshot, u32, &[u8]),
    right: (Pos, &EntitySnapshot, u32, &[u8]),
) -> bool {
    let (left_pos, left_saved, left_state, left_data) = left;
    let (right_pos, right_saved, right_state, right_data) = right;
    let left_saved = EntitySnapshot {
        state: left_state,
        ..left_saved.clone()
    };
    let right_saved = EntitySnapshot {
        state: right_state,
        ..right_saved.clone()
    };
    multi_entity_cas::require().is_ok_and(|cas| {
        cas.compare(
            world,
            &[
                Participant {
                    position: left_pos,
                    expected: &left_saved,
                    replacement: left_data,
                },
                Participant {
                    position: right_pos,
                    expected: &right_saved,
                    replacement: right_data,
                },
            ],
        )
    })
}

pub(crate) fn update_shape(event: NeighborShape<'_>) -> Option<u32> {
    let api = API.get()?;
    let description = api.content.describe_state(event.state)?;
    let chest = Chest::read(&description)?;
    if chest.half == SINGLE
        || event.neighbor_position != offset(event.position, chest.direction())
        || event.neighbor_state == UNLOADED_STATE
    {
        return None;
    }
    let neighbor_desc = api.content.describe_state(event.neighbor_state)?;
    if Chest::read(&neighbor_desc).is_some_and(|other| chest.matches(other)) {
        return None;
    }
    chest.with_half(SINGLE)
}

pub(crate) struct Container {
    pub(crate) position: Pos,
    pub(crate) snapshot: EntitySnapshot,
    pub(crate) storage: &'static Storage,
    pub(crate) other: Option<(Pos, EntitySnapshot)>,
    shared: Option<crate::linked_storage::SharedBank>,
    primary_slots: usize,
    secondary_slots: usize,
}

#[derive(PartialEq, Eq)]
pub(crate) struct PlacedSource {
    primary: u64,
    side: Option<(Pos, u64)>,
    group: Option<u64>,
}

impl Container {
    pub(crate) fn load(world: World<'_>, pos: Pos) -> Option<Self> {
        Self::from_snapshot(world, pos, world.entity_snapshot(pos)?)
    }

    pub(crate) fn from_snapshot(
        world: World<'_>,
        pos: Pos,
        snapshot: EntitySnapshot,
    ) -> Option<Self> {
        let storage = storage(snapshot.state)?;
        let api = API.get()?;
        let data: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        if packing::is_packed(&data) || crate::infinity::has(&data) {
            return None;
        }
        let slots = crate::upgrade_slots::inventory_count(storage, &data);
        if storage.family == Family::Chest {
            let description = api.content.describe_state(snapshot.state)?;
            let chest = Chest::read(&description)?;
            if chest.half != SINGLE {
                let other_pos = offset(pos, chest.direction());
                let other_state = state(world, other_pos)?;
                let description = api.content.describe_state(other_state)?;
                if Chest::read(&description).is_some_and(|other| {
                    chest.matches(other)
                        && ((chest.half == RIGHT && other.half == LEFT)
                            || (chest.half == LEFT && other.half == RIGHT))
                }) {
                    let other = world.entity_snapshot(other_pos)?;
                    let other_data: Compound = fastnbt::from_bytes(&other.nbt).ok()?;
                    let secondary = if chest.half == LEFT {
                        &data
                    } else {
                        &other_data
                    };
                    if other.state != other_state
                        || packing::is_packed(&other_data)
                        || crate::compression::has_mode(secondary)
                    {
                        // A joined shape cannot expose the old left partition
                        // while the paid upgrade is still being moved.
                        return None;
                    }
                    let other_slots = crate::upgrade_slots::inventory_count(storage, &other_data);
                    let (
                        (position, primary, main, primary_slots),
                        (tail, secondary, side, secondary_slots),
                    ) = if chest.half == RIGHT {
                        (
                            (pos, snapshot, data, slots),
                            (other_pos, other, other_data, other_slots),
                        )
                    } else {
                        (
                            (other_pos, other, other_data, other_slots),
                            (pos, snapshot, data, slots),
                        )
                    };
                    if crate::compression::has_ranges(&main)
                        && !crate::compression::joined_ranges(storage, &main, &side)
                    {
                        return None;
                    }
                    let shared = if crate::linked_storage::is_marked(&main) {
                        crate::linked_storage::same_pair(&main, &side)?;
                        Some(crate::linked_storage::SharedBank::read(
                            world, position, storage, &main,
                        )?)
                    } else {
                        if crate::linked_storage::belongs_to_pair(&main)
                            || crate::linked_storage::belongs_to_pair(&side)
                            || crate::linked_storage::is_marked(&side)
                        {
                            return None;
                        }
                        None
                    };
                    let (storage, primary_slots, secondary_slots) = if let Some(bank) = &shared {
                        (bank.profile(), bank.inventory()?.capacity(), 0)
                    } else {
                        (storage, primary_slots, secondary_slots)
                    };
                    return Some(Self {
                        position,
                        snapshot: primary,
                        storage,
                        other: Some((tail, secondary)),
                        shared,
                        primary_slots,
                        secondary_slots,
                    });
                }
                if crate::compression::has_ranges(&data) {
                    // Do not open an unpaired-looking slice of an unloaded or
                    // mismatched double. A genuine physical split changes type.
                    return None;
                }
            }
        }
        if crate::linked_storage::belongs_to_pair(&data)
            || crate::linked_storage::is_pair_primary(&data)
        {
            return None;
        }
        let shared = if crate::linked_storage::is_marked(&data) {
            Some(crate::linked_storage::SharedBank::read(
                world, pos, storage, &data,
            )?)
        } else {
            None
        };
        let (storage, slots) = if let Some(bank) = &shared {
            (bank.profile(), bank.inventory()?.capacity())
        } else {
            (storage, slots)
        };
        Some(Self {
            position: pos,
            snapshot,
            storage,
            other: None,
            shared,
            primary_slots: slots,
            secondary_slots: 0,
        })
    }

    pub(crate) fn state_at(&self, pos: Pos) -> Option<u32> {
        self.cell_at(pos).map(|cell| cell.state)
    }

    pub(crate) fn cell_at(&self, pos: Pos) -> Option<&EntitySnapshot> {
        if self.position == pos {
            Some(&self.snapshot)
        } else {
            self.other
                .as_ref()
                .filter(|(other_pos, _)| *other_pos == pos)
                .map(|(_, other)| other)
        }
    }

    pub(crate) fn slots(&self) -> usize {
        self.primary_slots + self.secondary_slots
    }

    pub(crate) fn primary_slots(&self) -> usize {
        self.primary_slots
    }

    pub(crate) fn data(&self) -> &[u8] {
        self.shared
            .as_ref()
            .map_or(self.snapshot.nbt.as_slice(), |bank| bank.data())
    }

    pub(crate) fn inventory(&self) -> Option<Inventory> {
        if let Some(bank) = &self.shared {
            let mut inventory = bank.inventory()?;
            let physical = fastnbt::from_bytes(&self.snapshot.nbt).ok()?;
            locking::copy_shell_settings(&physical, inventory.entity_data_mut());
            return Some(inventory);
        }
        let mut inventory = Inventory::read_storage(&self.snapshot.nbt, self.storage)?;
        if let Some((_, other)) = &self.other {
            inventory.append(Inventory::read_storage(&other.nbt, self.storage)?);
        } else if crate::compression::ordinary_workstations(self) {
            inventory.admit_ordinary_workstation_layout(self.storage, &self.snapshot.nbt);
        }
        Some(inventory)
    }

    pub(crate) fn page(&self, index: u8) -> Option<crate::pages::Page> {
        let data = fastnbt::from_bytes(self.data()).ok()?;
        crate::pages::Page::new(
            self.slots(),
            crate::upgrade_slots::count(self.storage, &data),
            !self.storage.is_limited(),
            index,
        )
    }

    /// A linked secondary never runs the bank's ticking upgrades.
    pub(crate) fn is_tick_owner(&self) -> bool {
        self.shared
            .as_ref()
            .is_none_or(crate::linked_storage::SharedBank::is_primary)
    }

    /// A delayed drink belongs to these physical cells and this bank, not
    /// another endpoint subsequently placed at the same coordinate.
    pub(crate) fn placed_source(&self) -> PlacedSource {
        PlacedSource {
            primary: self.snapshot.incarnation,
            side: self
                .other
                .as_ref()
                .map(|(pos, cell)| (*pos, cell.incarnation)),
            group: self
                .shared
                .as_ref()
                .map(crate::linked_storage::SharedBank::id),
        }
    }

    pub(crate) fn unchanged_participants(&self) -> Vec<Participant<'_>> {
        std::iter::once((self.position, &self.snapshot))
            .chain(self.other.as_ref().map(|(pos, cell)| (*pos, cell)))
            .map(|(position, expected)| Participant {
                position,
                expected,
                replacement: &expected.nbt,
            })
            .collect()
    }

    pub(crate) fn unchanged(&self, world: World<'_>) -> bool {
        let matches = |position, expected: &EntitySnapshot| {
            world.entity_snapshot(position).is_some_and(|current| {
                current.state == expected.state
                    && current.incarnation == expected.incarnation
                    && current.nbt == expected.nbt
            })
        };
        matches(self.position, &self.snapshot)
            && self
                .other
                .as_ref()
                .is_none_or(|(pos, cell)| matches(*pos, cell))
    }

    pub(crate) fn view(&self, page: crate::pages::Page) -> View {
        let data: Option<crate::inventory::Compound> = fastnbt::from_bytes(self.data()).ok();
        let compression = data.as_ref().is_some_and(crate::compression::has_mode);
        View {
            position: self.position,
            incarnation: self.snapshot.incarnation,
            partner: self
                .other
                .as_ref()
                .map_or(0, |(_, other)| other.incarnation),
            page: page.index,
            kind: crate::upgrade_limits::Kind::of(self.storage),
            upgrade_start: page.item_count() as u8,
            upgrade_slots: page.upgrade_slots() as u8,
            primary_slots: self.primary_slots as u16,
            secondary_slots: self.secondary_slots as u8,
            compression,
            compression_mask: if compression {
                data.as_ref()
                    .map_or(u64::MAX, |d| {
                        crate::compression::page_mask_for_view(
                            d,
                            page.range(),
                            crate::compression::ordinary_workstations(self)
                                && crate::compression::ordinary_workstation_holder(self.storage, d),
                        )
                    })
            } else {
                0
            },
            base_limit: data.as_ref().map_or_else(
                || crate::limited_config::multiplier(self.storage) * 64,
                |data| crate::stack_upgrades::base_limit(self.storage, data),
            ),
        }
    }

    pub(crate) fn blocked(&self, world: World<'_>) -> bool {
        storage(self.snapshot.state).is_some_and(|physical| physical.family == Family::Chest)
            && (world.chest_blocked(self.position) != Some(false)
                || self
                    .other
                    .as_ref()
                    .is_some_and(|(pos, _)| world.chest_blocked(*pos) != Some(false)))
    }

    pub(crate) fn lid_blocked(&self, world: World<'_>) -> bool {
        self.blocked(world)
            || (storage(self.snapshot.state)
                .is_some_and(|physical| physical.family == Family::Shulker)
                && crate::shulkers::can_open(world, self.position, self.snapshot.state)
                    != Some(true))
    }

    pub(crate) fn shared_bank(&self) -> Option<&crate::linked_storage::SharedBank> {
        self.shared.as_ref()
    }

    pub(crate) fn shared_bank_id(&self) -> Option<u64> {
        self.shared
            .as_ref()
            .map(crate::linked_storage::SharedBank::id)
    }

    /// Scheduled installed Hopper upgrades act at the released physical
    /// primary only, independently of ordinary hopper/controller access.
    pub(crate) fn ticks_hopper_upgrade(&self) -> bool {
        self.shared
            .as_ref()
            .is_none_or(crate::linked_storage::SharedBank::is_primary)
    }

    pub(crate) fn commit_shared_native(
        &self,
        world: World<'_>,
        inventory: Inventory,
        transfer: crate::linked_storage::NativeMove<'_>,
    ) -> bool {
        self.shared.as_ref().is_some_and(|bank| {
            bank.commit(
                world,
                self.position,
                &self.snapshot,
                self.other.as_ref(),
                inventory,
                Some(transfer),
            )
            .unwrap_or(false)
        })
    }

    pub(crate) fn commit(&self, world: World<'_>, inventory: Inventory) -> bool {
        if let Some(bank) = &self.shared {
            return bank
                .commit(
                    world,
                    self.position,
                    &self.snapshot,
                    self.other.as_ref(),
                    inventory,
                    None,
                )
                .unwrap_or(false);
        }
        self.commit_with(inventory, |participants| {
            if let [single] = participants {
                world.compare_entity(single.position, single.expected, single.replacement)
            } else {
                multi_entity_cas::require().is_ok_and(|cas| cas.compare(world, participants))
            }
        })
    }

    pub(crate) fn commit_with(
        &self,
        mut inventory: Inventory,
        compare: impl FnOnce(&[Participant<'_>]) -> bool,
    ) -> bool {
        if self.shared.is_some() || inventory.capacity() != self.slots() {
            return false;
        }
        let right = self.position;
        let Some((left, other)) = &self.other else {
            return inventory.encode().is_some_and(|saved| {
                compare(&[Participant {
                    position: right,
                    expected: &self.snapshot,
                    replacement: &saved,
                }])
            });
        };
        let Some(mut left_inventory) = Inventory::read_storage(&other.nbt, self.storage) else {
            return false;
        };
        left_inventory.take_tail(&mut inventory, self.primary_slots);
        let (Some(right_nbt), Some(left_nbt)) = (inventory.encode(), left_inventory.encode())
        else {
            return false;
        };
        compare(&[
            Participant {
                position: right,
                expected: &self.snapshot,
                replacement: &right_nbt,
            },
            Participant {
                position: *left,
                expected: other,
                replacement: &left_nbt,
            },
        ])
    }

    pub(crate) fn update_comparators(&self, world: World<'_>) {
        world.update_comparator_output(self.position);
        if let Some((pos, _)) = &self.other {
            world.update_comparator_output(*pos);
        }
    }
}
