//! Vertically joined tank cells. Each segment retains its own fluid partition
//! so removing a segment cannot strand the rest of the column's liquid.
use crate::tiers::Attempt;
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    abi::{self, ENTITY_SNEAKING},
    block_output::CellEdit,
    content::{EntitySnapshot, World},
    entities::Entity,
    interaction::{BlockItemPlaced, BlockUseResult, UseBlock},
    multi_entity_cas::{self, Participant},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};

use super::{
    BUCKET, EMPTY_BUCKET, MAX_AMOUNT, MB_PER_POINT, Tank, UPGRADE_SLOTS, XP, bucket_effects,
    bucket_fluid, filled_bucket, matching_bucket, partitions, refresh_contents, stack, tier_at,
    upgraded_state,
};
use crate::{
    API, filters,
    inventory::{Compound, decode_stack},
    limited, stack_upgrades,
};

pub(super) const MAX_HEIGHT: usize = 5;
const BELOW: i8 = 1;
const ABOVE: i8 = 2;
const JOINTS: &str = "tankJoints";

pub(super) type Change = (Pos, EntitySnapshot, Vec<u8>);
type Cell = (Pos, EntitySnapshot, Tank);

pub(super) struct Column(Vec<Cell>);

// Unlike the older parseable endpoint check, linked_marker_shell rejects
// hybrid fluid payloads with either marker field, even malformed ones.
fn ordinary_named_water_cell(data: &Compound) -> bool {
    let empty_shelf = match data.get("UpgradeItems") {
        None => true,
        Some(Value::List(items)) => items.is_empty(),
        _ => false,
    };
    empty_shelf
        && !super::linked_marker_shell(data)
        && matches!(
            data.get(crate::packing::PACKED),
            None | Some(Value::Byte(0))
        )
}

fn at(pos: Pos, offset: i32) -> Pos {
    Pos {
        y: pos.y + offset,
        ..pos
    }
}

fn links(data: &Compound) -> i8 {
    match data.get(JOINTS) {
        Some(Value::Byte(value)) => *value,
        _ => 0,
    }
}

pub(super) fn grouped(data: &Compound) -> bool {
    links(data) != 0
}

pub(super) fn forget(data: &mut Compound) {
    data.remove(JOINTS);
}

fn next(world: World<'_>, pos: Pos, tank: &Tank, offset: i32, packed: bool) -> Option<Cell> {
    let (exit, entry) = if offset < 0 {
        (BELOW, ABOVE)
    } else {
        (ABOVE, BELOW)
    };
    if links(&tank.data) & exit == 0 {
        return None;
    }
    let pos = at(pos, offset);
    let (saved, neighbor) = super::packing_snapshot(world, pos, packed)?;
    (neighbor.tier.id == tank.tier.id && links(&neighbor.data) & entry != 0)
        .then_some((pos, saved, neighbor))
}

type Liquid<'a> = (&'a str, &'a Compound);

fn liquid_total<'a>(tanks: impl Iterator<Item = &'a Tank>) -> Option<(Option<Liquid<'a>>, u32)> {
    let mut resource = None;
    let mut amount = 0u32;
    for tank in tanks.filter(|tank| tank.amount != 0) {
        let exact = (tank.fluid.as_str(), &tank.components);
        if resource.is_some_and(|previous| previous != exact) {
            return None;
        }
        resource = Some(exact);
        amount = amount
            .checked_add(tank.amount)
            .filter(|&sum| sum <= MAX_AMOUNT)?;
    }
    Some((resource, amount))
}

pub(super) fn carried_link_contents(shells: &[Compound], secondary: bool) -> Option<Vec<u8>> {
    let tanks = shells
        .iter()
        .map(|shell| Tank::read(&fastnbt::to_bytes(shell).ok()?))
        .collect::<Option<Vec<_>>>()?;
    link_contents(tanks, secondary)
}

fn link_contents(mut tanks: Vec<Tank>, secondary: bool) -> Option<Vec<u8>> {
    let height = tanks.len();
    if !(2..=super::MAX_COLUMN_HEIGHT).contains(&height) {
        return None;
    }
    let (resource, amount) = liquid_total(tanks.iter())?;
    if amount > tanks.first()?.capacity(height) || (secondary && amount != 0) {
        return None;
    }
    let (fluid, components) = resource
        .map(|(fluid, components)| (fluid.to_owned(), components.clone()))
        .unwrap_or_default();
    for (index, tank) in tanks.iter().enumerate() {
        if !super::admits_link_contents(tank, index == 0 && !secondary)? {
            return None;
        }
    }
    let mut root = tanks.swap_remove(0);
    forget(&mut root.data);
    root.data.insert(
        super::BANK_HEIGHT.into(),
        Value::Byte(i8::try_from(height).ok()?),
    );
    root.fluid = fluid;
    root.components = components;
    root.amount = amount;
    root.encode()
}

impl Column {
    pub(super) fn load(world: World<'_>, pos: Pos) -> Option<Self> {
        Self::load_with_packing(world, pos, false)
    }

    fn load_with_packing(world: World<'_>, pos: Pos, packed: bool) -> Option<Self> {
        let (saved, mut tank) = super::packing_snapshot(world, pos, packed)?;
        let (mut root, mut primary) = (pos, saved);
        for _ in 1..MAX_HEIGHT {
            let Some((pos, saved, below)) = next(world, root, &tank, -1, packed) else {
                break;
            };
            (root, primary, tank) = (pos, saved, below);
        }
        let mut cells = vec![(root, primary, tank)];
        while cells.len() < MAX_HEIGHT {
            let (pos, _, tank) = cells.last()?;
            let Some(cell) = next(world, *pos, tank, 1, packed) else {
                break;
            };
            cells.push(cell);
        }
        cells
            .iter()
            .any(|(site, _, _)| *site == pos)
            .then_some(Self(cells))
    }

    pub(super) fn packing_cells(
        world: World<'_>,
        pos: Pos,
        packed: bool,
    ) -> Option<Vec<(Pos, EntitySnapshot)>> {
        let column = Self::load_with_packing(world, pos, packed)?;
        let height = column.len();
        if height < 2
            || column.total().is_none()
            || column.0.iter().enumerate().any(|(index, (_, _, tank))| {
                links(&tank.data)
                    != (if index > 0 { BELOW } else { 0 }
                        | if index + 1 < height { ABOVE } else { 0 })
            })
        {
            return None;
        }
        Some(
            column
                .0
                .into_iter()
                .map(|(pos, saved, _)| (pos, saved))
                .collect(),
        )
    }

    /// Quote the complete ordinary column before any of its individual partitions
    /// become endpoint shells. Only the lowest cell owns upgrades and queues.
    pub(super) fn quote_link(self, world: World<'_>, secondary: bool) -> Option<super::LinkColumn> {
        if self.len() < 2
            || !self.fully_loaded()
            || self.0.iter().any(|(pos, saved, tank)| {
                crate::MENU.get().is_some_and(|menu| {
                    API.get().is_some_and(|api| {
                        api.menus
                            .is_open(world, *menu, super::view(*pos, saved, tank).menu_id())
                    })
                })
            })
        {
            return None;
        }
        let (cells, tanks) = self
            .0
            .into_iter()
            .map(|(pos, saved, tank)| ((pos, saved), tank))
            .unzip();
        Some(super::LinkColumn {
            data: link_contents(tanks, secondary)?,
            cells,
        })
    }

    pub(super) fn root(&self) -> &Cell {
        &self.0[0]
    }

    pub(super) fn into_root(mut self) -> Cell {
        self.0.remove(0)
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    /// A partial view at an unloaded neighbor is not an independent tank.
    pub(super) fn fully_loaded(&self) -> bool {
        let height = self.len();
        self.0.iter().enumerate().all(|(index, (_, _, tank))| {
            links(&tank.data)
                == (if index > 0 { BELOW } else { 0 } | if index + 1 < height { ABOVE } else { 0 })
        })
    }

    // Only the fully loaded ordinary two-cell reservoir can share this
    // native name-only bucket admission. Linked and upgraded columns remain
    // separate; malformed installed shelves never look like an empty one.
    pub(super) fn ordinary_named_water_pair(&self) -> bool {
        self.len() == 2
            && self.fully_loaded()
            && self.0.iter().all(|(_, saved, tank)| {
                ordinary_named_water_cell(&tank.data)
                    && !crate::linked_storage::is_fluid_endpoint(&saved.nbt)
            })
    }

    pub(super) fn is_stock_snapshot(
        &self,
        request: &moddedmc_api::services::fluid_handlers::StockRequest<'_>,
    ) -> bool {
        self.fully_loaded()
            && self
                .0
                .iter()
                .all(|(_, saved, _)| !crate::linked_storage::is_fluid_endpoint(&saved.nbt))
            && self.0.iter().any(|(site, saved, _)| {
                *site == request.position
                    && saved.state == request.state
                    && saved.incarnation == request.incarnation
                    && saved.nbt == request.saved
            })
    }

    pub(super) fn components(&self) -> Option<&Compound> {
        self.0
            .iter()
            .find(|(_, _, tank)| tank.amount != 0)
            .map(|(_, _, tank)| &tank.components)
    }

    pub(super) fn total(&self) -> Option<(&str, u32, u32)> {
        let (resource, amount) = liquid_total(self.0.iter().map(|(_, _, tank)| tank))?;
        Some((
            resource.map_or("", |(fluid, _)| fluid),
            amount,
            self.root().2.capacity(self.len()),
        ))
    }

    pub(super) fn render_cell(&self, pos: Pos) -> Option<(&str, u32, u32, usize, usize)> {
        let (fluid, amount, capacity) = self.total()?;
        let index = self.0.iter().position(|(site, ..)| *site == pos)?;
        Some((fluid, amount, capacity, self.len(), index))
    }

    pub(super) fn exchange(
        self,
        fluid: &str,
        request: u32,
        insert: bool,
    ) -> Option<(u32, Vec<Change>)> {
        self.exchange_resource(fluid, &Compound::new(), request, insert)
    }

    pub(super) fn exchange_resource(
        self,
        fluid: &str,
        components: &Compound,
        request: u32,
        insert: bool,
    ) -> Option<(u32, Vec<Change>)> {
        self.plan_resource(fluid, components, request, insert, false)
    }

    pub(super) fn retain_resource(
        self,
        fluid: &str,
        components: &Compound,
        limit: u32,
    ) -> Option<(u32, Vec<Change>)> {
        self.plan_resource(fluid, components, limit, true, true)
    }

    fn plan_resource(
        mut self,
        fluid: &str,
        components: &Compound,
        request: u32,
        insert: bool,
        retain_only: bool,
    ) -> Option<(u32, Vec<Change>)> {
        let (contents, amount, capacity) = self.total()?;
        let contents = contents.to_owned();
        let existing = self.components().cloned().unwrap_or_default();
        let root = &mut self.0[0].2;
        let original = root.amount;
        root.fluid = contents;
        root.components = existing;
        root.amount = amount;
        let request = if retain_only {
            // The refund cannot enter the provider's ordinary overflow lane.
            request.min(capacity.saturating_sub(amount))
        } else {
            request
        };
        let moved = root.exchange_resource(fluid, components, request, insert, capacity);
        if moved == 0 || (retain_only && root.amount.checked_sub(amount)? != moved) {
            // Always-void may accept a positive offer without storing a drop.
            return Some((0, Vec::new()));
        }
        let (fluid, components, amount) =
            (root.fluid.clone(), root.components.clone(), root.amount);
        root.amount = original;
        let edits = self.distribute(&fluid, &components, amount)?;
        Some((moved, edits))
    }

    pub(super) fn magnet_insertion(
        mut self,
        orb: abi::ExperienceOrbSnapshot,
    ) -> Option<(Change, u64)> {
        let (fluid, stored, capacity) = self.total()?;
        // Picked-up experience has no component patch. It must not relabel
        // an occupied column, even when the root shelf is currently empty.
        if self.components().is_some_and(|patch| !patch.is_empty()) {
            return None;
        }
        let root = &self.root().2;
        let available = match orb_capacity(root, fluid, stored, capacity, orb)? {
            OrbCapacity::Void(points) => {
                let (pos, saved, mut tank) = self.into_root();
                tank.record_void(u32::try_from(points).ok()? * MB_PER_POINT);
                return Some(((pos, saved, tank.encode()?), points));
            }
            OrbCapacity::Store(available) => available,
        };
        let per_cell = self.root().2.capacity(1);
        if rises(XP) {
            self.0.reverse();
        }
        for (pos, saved, mut tank) in self.0 {
            let room = per_cell.saturating_sub(tank.amount).min(available);
            if let Some(points) = store_orb(&mut tank, orb, room, available) {
                return Some(((pos, saved, tank.encode()?), points));
            }
        }
        None
    }

    pub(super) fn settle_magnet(self, world: World<'_>) -> Option<()> {
        let (fluid, amount, capacity) = self.total()?;
        let fluid = fluid.to_owned();
        if amount > capacity {
            // A voided pickup can still refresh an oversized save. Never repartition
            // it merely to update the displays.
            for (pos, ..) in self.0 {
                refresh_contents(world, pos);
            }
            return Some(());
        }
        let mut remaining = amount;
        let mut partitions: Vec<_> = self.0.iter().collect();
        if rises(&fluid) {
            partitions.reverse();
        }
        let per_cell = self.root().2.capacity(1);
        let balanced = partitions.into_iter().all(|(_, _, tank)| {
            let fill = remaining.min(per_cell);
            remaining -= fill;
            tank.amount == fill
        });
        if balanced {
            for (pos, ..) in self.0 {
                refresh_contents(world, pos);
            }
        } else {
            let components = self.components().cloned().unwrap_or_default();
            let edits = self.distribute(&fluid, &components, amount)?;
            commit(world, &edits);
            for (pos, ..) in edits {
                refresh_contents(world, pos);
            }
        }
        Some(())
    }

    /// Repartition only after every old segment and the new capacity are known.
    /// A removal is refused, without paying a cursor, while its extra space is occupied.
    pub(super) fn resized(mut self, root_data: Compound) -> Option<Vec<Change>> {
        let (fluid, amount, _) = self.total()?;
        let fluid = fluid.to_owned();
        let components = self.components().cloned().unwrap_or_default();
        self.0.first_mut()?.2.data = root_data;
        if amount > self.root().2.capacity(self.len()) {
            return None;
        }
        self.distribute(&fluid, &components, amount)
    }

    fn distribute(self, fluid: &str, components: &Compound, amount: u32) -> Option<Vec<Change>> {
        let capacity = self.root().2.capacity(1);
        let mut cells = self.0;
        if rises(fluid) {
            cells.reverse();
        }
        let previous: Vec<_> = cells.iter().map(|(_, _, tank)| tank.amount).collect();
        let portions = partitions(amount, capacity, &previous)?;
        cells
            .into_iter()
            .zip(portions)
            .map(|((pos, saved, mut tank), portion)| {
                tank.amount = portion;
                tank.fluid = fluid.to_owned();
                tank.components.clone_from(components);
                Some((pos, saved, tank.encode()?))
            })
            .collect()
    }
}

enum OrbCapacity {
    Void(u64),
    Store(u32),
}

fn orb_capacity(
    root: &Tank,
    fluid: &str,
    stored: u32,
    capacity: u32,
    orb: abi::ExperienceOrbSnapshot,
) -> Option<OrbCapacity> {
    if stored != 0 && fluid != XP || stored == 0 && crate::locking::is_locked(&root.data) {
        return None;
    }
    if super::voids(&root.data, XP, filters::VoidMode::Always)
        || stored >= capacity
            && [
                filters::VoidMode::StorageOverflow,
                filters::VoidMode::SlotOverflow,
            ]
            .into_iter()
            .any(|mode| super::voids(&root.data, XP, mode))
    {
        return debit_points(orb, u32::MAX / MB_PER_POINT).map(OrbCapacity::Void);
    }
    let available = capacity.saturating_sub(stored);
    (available != 0).then_some(OrbCapacity::Store(available))
}

// A single native orb can span several physical cells. Only the last cell can
// accept a final point whose fluid does not fit exactly.
fn store_orb(
    tank: &mut Tank,
    orb: abi::ExperienceOrbSnapshot,
    room: u32,
    available: u32,
) -> Option<u64> {
    let budget = if room == available {
        room.div_ceil(MB_PER_POINT)
    } else {
        room / MB_PER_POINT
    };
    let points = debit_points(orb, budget)?;
    tank.fluid = XP.into();
    tank.components.clear();
    tank.amount += room.min(u32::try_from(points).ok()? * MB_PER_POINT);
    Some(points)
}

/// A standalone shared reservoir has just one capacity and one actual paid shelf.
pub(super) fn bank_orb(tank: &mut Tank, orb: abi::ExperienceOrbSnapshot) -> Option<u64> {
    if tank.amount != 0 && !tank.components.is_empty() {
        return None;
    }
    match orb_capacity(tank, &tank.fluid, tank.amount, tank.capacity(1), orb)? {
        OrbCapacity::Void(points) => {
            tank.record_void(u32::try_from(points).ok()? * MB_PER_POINT);
            Some(points)
        }
        OrbCapacity::Store(available) => store_orb(tank, orb, available, available),
    }
}

/// The host stores a partial remainder in one native orb only if it fits a short.
fn debit_points(orb: abi::ExperienceOrbSnapshot, budget: u32) -> Option<u64> {
    let mut points = orb.total.min(u64::from(budget));
    if orb.total - points > i16::MAX as u64 {
        let denomination = u64::from(orb.value).max(1);
        points -= points % denomination;
    }
    (points != 0).then_some(points)
}

pub(super) fn rises(id: &str) -> bool {
    super::fluid_world::require_native()
        .ok()
        .and_then(|fluids| fluids.definition(id))
        .is_some_and(|fluid| fluid.properties.density < 0)
}

pub(super) fn placed(event: &BlockItemPlaced<'_>) {
    if event.player.flags() & ENTITY_SNEAKING != 0 || !super::is_state(event.state) {
        return;
    }
    let (world, pos) = (event.world, event.position);
    join_placed(world, pos, true);
}

pub(super) fn join_placed(world: World<'_>, pos: Pos, allow_below: bool) {
    if allow_below
        && let (Some(lower), Some(placed)) =
            (Column::load(world, at(pos, -1)), Column::load(world, pos))
    {
        join(world, lower, placed);
    }
    if let Some(column) = Column::load(world, pos)
        && let Some((top, _, _)) = column.0.last()
        && let Some(upper) = Column::load(world, at(*top, 1))
    {
        join(world, column, upper);
    }
}

fn join(world: World<'_>, mut lower: Column, mut upper: Column) -> Option<()> {
    let height = lower.len() + upper.len();
    if height > MAX_HEIGHT
        || lower.root().2.tier.id != upper.root().2.tier.id
        || lower
            .0
            .last()
            .is_none_or(|(pos, _, _)| at(*pos, 1) != upper.root().0)
    {
        return None;
    }
    let (lower_fluid, lower_amount, _) = lower.total()?;
    let (upper_fluid, upper_amount, _) = upper.total()?;
    let amount = lower_amount.checked_add(upper_amount)?;
    if lower_amount != 0
        && upper_amount != 0
        && (lower_fluid != upper_fluid || lower.components() != upper.components())
    {
        return None;
    }
    let fluid = if lower_amount == 0 {
        upper_fluid
    } else {
        lower_fluid
    }
    .to_owned();
    let components = lower
        .components()
        .or_else(|| upper.components())
        .cloned()
        .unwrap_or_default();
    let lower_root = &mut lower.0[0].2;
    let upper_root = &mut upper.0[0].2;
    if let Some(queue) = upper_root.data.remove(super::queue::KEY) {
        if lower_root.data.contains_key(super::queue::KEY) {
            return None;
        }
        lower_root.data.insert(super::queue::KEY.into(), queue);
    }
    if stack_upgrades::has_installed(&upper_root.data) {
        if stack_upgrades::has_installed(&lower_root.data) {
            return None;
        }
        let slot_count = upper_root.tier.slots(&upper_root.data);
        let slots = stack_upgrades::read_slots(&upper_root.data, usize::from(slot_count))?;
        stack_upgrades::write_slots(&mut upper_root.data, Vec::new());
        stack_upgrades::write_slots(&mut lower_root.data, slots);
        // The incoming inventory includes its empty upgrade slots. Once its
        // contents move to the new root, retain that inventory's full capacity.
        lower_root
            .data
            .insert(UPGRADE_SLOTS.into(), Value::Byte(slot_count as i8));
    }
    if amount > lower_root.capacity(height) {
        return None;
    }
    let show_tier = crate::locking::shows_tier(&lower_root.data);
    lower.0.extend(upper.0);
    for (index, (_, _, tank)) in lower.0.iter_mut().enumerate() {
        let joints = if index > 0 { BELOW } else { 0 } | if index + 1 < height { ABOVE } else { 0 };
        tank.data.insert(JOINTS.into(), Value::Byte(joints));
        crate::locking::set_tier(&mut tank.data, show_tier);
    }
    let edits = lower.distribute(&fluid, &components, amount)?;
    if commit(world, &edits) {
        for (pos, ..) in edits {
            refresh_form(world, pos);
            super::magnets::changed(world, pos);
            super::queue::changed(world, pos);
            crate::xp_pump::changed(world, pos);
        }
    }
    Some(())
}

pub(super) fn set_tier_visibility(world: World<'_>, pos: Pos, visible: bool) -> Option<bool> {
    let column = Column::load(world, pos)?;
    let edits = column
        .0
        .into_iter()
        .filter_map(|(pos, saved, mut tank)| {
            if crate::locking::shows_tier(&tank.data) == visible {
                return None;
            }
            crate::locking::set_tier(&mut tank.data, visible);
            Some(tank.encode().map(|bytes| (pos, saved, bytes)))
        })
        .collect::<Option<Vec<_>>>()?;
    if !edits.is_empty() && !commit(world, &edits) {
        return Some(false);
    }
    refresh_form(world, pos);
    Some(true)
}

pub(super) fn refresh_form(world: World<'_>, pos: Pos) {
    if let Some(mut column) = Column::load(world, pos) {
        let content = API.get().map(|api| api.content);
        let height = column.len();
        let hidden = if crate::locking::shows_tier(&column.root().2.data) {
            ""
        } else {
            ",show_tier=false"
        };
        for (index, (pos, saved, tank)) in column.0.iter_mut().enumerate() {
            let joints =
                if index > 0 { BELOW } else { 0 } | if index + 1 < height { ABOVE } else { 0 };
            if joints != links(&tank.data) {
                if joints == 0 {
                    forget(&mut tank.data);
                } else {
                    tank.data.insert(JOINTS.into(), Value::Byte(joints));
                }
                if let Ok(bytes) = fastnbt::to_bytes(&tank.data) {
                    world.compare_entity(*pos, saved, &bytes);
                }
            }
            let form = match (index, height) {
                (_, 1) => "",
                (0, _) => ",form=bottom",
                (index, height) if index + 1 == height => ",form=top",
                _ => ",form=middle",
            };
            if let Some(next) = content
                .and_then(|content| {
                    let state = content.describe_state(saved.state)?;
                    let facing = state
                        .split(['[', ']', ','])
                        .find_map(|field| field.strip_prefix("facing="))?;
                    content.state(&format!("{}[facing={facing}{form}{hidden}]", tank.tier.id))
                })
                .filter(|&next| next != saved.state)
            {
                world.compare_state(*pos, saved.state, next);
            }
            refresh_contents(world, *pos);
            crate::upgrade_visual::refresh(world, *pos);
        }
    }
}

pub(super) fn changes(edits: &[Change]) -> Vec<Participant<'_>> {
    edits
        .iter()
        .map(|(position, expected, replacement)| Participant {
            position: *position,
            expected,
            replacement,
        })
        .collect()
}

pub(super) fn commit(world: World<'_>, edits: &[Change]) -> bool {
    if let [(pos, before, after)] = edits {
        world.compare_entity(*pos, before, after)
    } else {
        multi_entity_cas::require().is_ok_and(|api| api.compare(world, &changes(edits)))
    }
}

pub(super) fn buckets(
    event: &UseBlock<'_>,
    before: &[u8],
    held: &Compound,
) -> Option<BlockUseResult> {
    let id = filters::item_id(held)?;
    let registry = super::fluid_world::require_registration().ok()?;
    let insert = id != EMPTY_BUCKET;
    let column = Column::load(event.world, event.position)?;
    if column.len() == 1 {
        return None;
    }
    let (fluid, next) = if insert {
        (bucket_fluid(registry, id)?, stack(EMPTY_BUCKET)?)
    } else {
        let Some((fluid, bucket)) = column
            .total()
            .and_then(|(fluid, ..)| Some((fluid, filled_bucket(registry, fluid)?)))
        else {
            return Some(super::default_action(event));
        };
        (fluid.to_owned(), stack(&bucket)?)
    };
    let Some((BUCKET, edits)) = column.exchange(&fluid, BUCKET, insert) else {
        return Some(super::default_action(event));
    };
    if exchange_hand(event, before, held, &next, &edits, event.creative) != Some(true) {
        return Some(BlockUseResult::Consume);
    }
    for (pos, ..) in edits {
        refresh_contents(event.world, pos);
    }
    bucket_effects(event, &fluid, insert);
    Some(BlockUseResult::Success)
}

pub(super) fn upgrade(
    event: &UseBlock<'_>,
    before: &[u8],
    held: &Compound,
) -> Option<BlockUseResult> {
    Some(
        match upgrade_at(event, event.position, before, held, false)? {
            Attempt::Applied => BlockUseResult::Success,
            Attempt::NotApplied => BlockUseResult::Fail,
            Attempt::Refused(message) => {
                crate::tiers::feedback(event, &message);
                BlockUseResult::Fail
            }
        },
    )
}

pub(super) fn upgrade_at(
    event: &UseBlock<'_>,
    pos: Pos,
    before: &[u8],
    held: &Compound,
    include_single: bool,
) -> Option<Attempt> {
    let id = filters::item_id(held)?;
    crate::tiers::upgrade_path(id)?;
    let column = Column::load(event.world, pos)?;
    let count = column.len() as i32;
    if !column.fully_loaded() {
        return Some(Attempt::NotApplied);
    }
    if count == 1 && !include_single {
        return None;
    }
    let root = column.root();
    let target_state = upgraded_state(id, root.2.tier, root.1.state)?;
    let target_tier = tier_at(target_state)?;
    let Value::Int(held_count) = held.get("count")? else {
        return None;
    };
    if *held_count < count {
        return Some(crate::tiers::insufficient(held, count));
    }
    let player = event.player?;
    let hand = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let remainder = if event.creative {
        before.to_vec()
    } else {
        limited::remainder(before, held_count - count)?
    };
    let (fluid, mut amount, _) = column.total()?;
    if amount > super::effective_capacity(target_tier, column.len(), &column.root().2.data)
        || column
            .0
            .iter()
            .any(|(_, _, tank)| !super::fits_upgrade_slots(&tank.data, tank.tier, target_tier))
    {
        return Some(Attempt::Refused(crate::tiers::DOES_NOT_FIT.into()));
    }
    let fluid = fluid.to_owned();
    let per_cell = super::effective_capacity(target_tier, 1, &column.root().2.data);
    let components = column.components().cloned().unwrap_or_default();
    let mut column_cells = column.0;
    if rises(&fluid) {
        column_cells.reverse();
    }
    let cells = column_cells
        .into_iter()
        .map(|(pos, saved, mut tank)| {
            let state = upgraded_state(id, tank.tier, saved.state)?;
            let tier = tier_at(state)?;
            tank.data.insert("id".into(), Value::String(tier.id.into()));
            tank.data.insert(
                UPGRADE_SLOTS.into(),
                Value::Byte(tier.config().upgrade_slots as i8),
            );
            tank.tier = tier;
            tank.fluid.clone_from(&fluid);
            tank.components.clone_from(&components);
            tank.amount = amount.min(per_cell);
            amount -= tank.amount;
            Some((pos, saved, state, tank.encode()?))
        })
        .collect::<Option<Vec<_>>>()?;
    let edits = cells
        .iter()
        .map(|(pos, saved, state, nbt)| CellEdit {
            position: *pos,
            state: saved.state,
            incarnation: saved.incarnation,
            expected: Some(&saved.nbt),
            replacement_state: *state,
            replacement: Some(nbt),
        })
        .collect::<Vec<_>>();
    if multi_entity_cas::require_player_replacement()
        .ok()?
        .replace(
            event.world,
            player,
            &[SlotEdit {
                slot: hand,
                expected: before,
                replacement: &remainder,
            }],
            &edits,
            None,
        )
    {
        refresh_form(event.world, pos);
        for (site, ..) in &cells {
            event.world.update_comparator_output(*site);
        }
        Some(Attempt::Applied)
    } else {
        Some(Attempt::NotApplied)
    }
}

pub(super) fn exchange_hand(
    event: &UseBlock<'_>,
    before: &[u8],
    held: &Compound,
    next: &[u8],
    edits: &[Change],
    keep_hand: bool,
) -> Option<bool> {
    let player = event.player?;
    let hand = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    exchange_hand_at(
        (event.world, player, hand),
        before,
        held,
        next,
        edits,
        keep_hand,
    )
}

pub(super) fn exchange_hand_at(
    (world, player, hand): (World<'_>, Entity<'_>, u32),
    before: &[u8],
    held: &Compound,
    next: &[u8],
    edits: &[Change],
    keep_hand: bool,
) -> Option<bool> {
    let api = multi_entity_cas::require_player().ok()?;
    settle_hand(
        player,
        hand,
        before,
        held,
        next,
        keep_hand,
        |slots, spill| {
            if slots.is_empty() {
                return Some(commit(world, edits));
            }
            if !spill {
                return Some(api.compare_player(world, player, slots, &changes(edits), None));
            }
            let ([(position, expected, replacement)], [debit]) = (edits, slots) else {
                return Some(false);
            };
            Some(player_transactions::require().ok()?.compare_block_drop(
                world,
                player,
                SlotEdit { ..*debit },
                BlockEntityEdit {
                    position: *position,
                    expected,
                    replacement,
                },
                next,
            ))
        },
    )
}

/// Plan the hand debit and one result together. The caller must compare its
/// fluid source, every slot, and any overflow in a single host transaction.
pub(super) fn settle_hand(
    player: Entity<'_>,
    hand: u32,
    before: &[u8],
    held: &Compound,
    next: &[u8],
    keep_hand: bool,
    commit: impl FnOnce(&[SlotEdit<'_>], bool) -> Option<bool>,
) -> Option<bool> {
    let Value::Int(count) = held.get("count")? else {
        return None;
    };
    if *count < 1 {
        return Some(false);
    }
    if !keep_hand && *count == 1 {
        return commit(
            &[SlotEdit {
                slot: hand,
                expected: before,
                replacement: next,
            }],
            false,
        );
    }
    let item = decode_stack(next)?;
    let maximum = API.get()?.stacks.info(next)?.max_count;
    let mut empty = None;
    let output = (0..36)
        .filter(|&slot| slot != hand)
        .chain([40].into_iter().filter(|&slot| slot != hand))
        .find_map(|slot| {
            let Some(expected) = player.player_inventory_stack(slot) else {
                if slot != 40 {
                    empty.get_or_insert(slot);
                }
                return None;
            };
            let existing = decode_stack(&expected)?;
            let count = matching_bucket(&item, existing)?;
            if count as u32 >= maximum && !keep_hand {
                return None;
            }
            let taken = limited::remainder(&expected, count + 1)?;
            Some((slot, expected, taken))
        });
    if keep_hand && output.is_some() {
        return commit(&[], false);
    }
    let remainder = if keep_hand {
        before.to_vec()
    } else {
        limited::remainder(before, count - 1)?
    };
    let hand_edit = SlotEdit {
        slot: hand,
        expected: before,
        replacement: &remainder,
    };
    let destination = output.or_else(|| empty.map(|slot| (slot, Vec::new(), next.to_vec())));
    if let Some((slot, expected, replacement)) = destination {
        return commit(
            &[
                hand_edit,
                SlotEdit {
                    slot,
                    expected: &expected,
                    replacement: &replacement,
                },
            ],
            false,
        );
    }
    if keep_hand {
        return commit(&[], false);
    }
    commit(&[hand_edit], true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_named_water_cell_accepts_empty_and_filled() {
        let mut data = Compound::new();
        assert!(ordinary_named_water_cell(&data));
        data.insert("UpgradeItems".into(), Value::List(Vec::new()));
        data.insert(crate::packing::PACKED.into(), Value::Byte(0));
        let fluid = Compound::from([
            ("id".into(), Value::String("minecraft:water".into())),
            ("amount".into(), Value::Int(8_000)),
        ]);
        data.insert(super::super::FLUID.into(), Value::Compound(fluid));
        assert!(ordinary_named_water_cell(&data));
    }

    #[test]
    fn ordinary_named_water_cell_refuses_uncertain_shelf_pack_or_link() {
        let mut data = Compound::new();
        for value in [
            Value::Int(0),
            Value::List(vec![Value::Compound(Compound::new())]),
        ] {
            data.insert("UpgradeItems".into(), value);
            assert!(!ordinary_named_water_cell(&data));
        }
        data.remove("UpgradeItems");
        for value in [Value::Byte(1), Value::Int(0)] {
            data.insert(crate::packing::PACKED.into(), value);
            assert!(!ordinary_named_water_cell(&data));
        }
        data.remove(crate::packing::PACKED);
        for field in ["Group", "Member"] {
            let fluid = Compound::from([
                ("id".into(), Value::String("minecraft:water".into())),
                ("amount".into(), Value::Int(8_000)),
                (field.into(), Value::String("malformed".into())),
            ]);
            data.insert(super::super::FLUID.into(), Value::Compound(fluid));
            assert!(!ordinary_named_water_cell(&data));
        }
    }
}
