//! Persistent 18-slot package port inventories and server-authoritative menus.
//! The transport target is independent of the inventory. No implicit global routing.
mod frog_visual;
mod viewers;
mod visual;
use crate::{
    CONTAINERS, CONTENT, DIRECTIONS, STACKS, StateIds,
    belt_inventory::count,
    belt_tunnel::{read, shift},
    logistics_package as package,
    processing_recipes::item_id,
};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World, WorldExtension,
    },
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{
        self, Access, Action, Managed, ManagedChange, ManagedSlots, MenuKind, Validity,
    },
    item_input::{Offer, Take},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, PoisonError},
};

pub(crate) const FROG: &str = "create:package_frogport";
pub(crate) const POSTBOXES: [&str; 16] = [
    "create:white_postbox",
    "create:orange_postbox",
    "create:magenta_postbox",
    "create:light_blue_postbox",
    "create:yellow_postbox",
    "create:lime_postbox",
    "create:pink_postbox",
    "create:gray_postbox",
    "create:light_gray_postbox",
    "create:cyan_postbox",
    "create:purple_postbox",
    "create:blue_postbox",
    "create:brown_postbox",
    "create:green_postbox",
    "create:red_postbox",
    "create:black_postbox",
];
const SLOTS: usize = 18;
const ACCESS: [Access; SLOTS] = [Access {
    take: true,
    insert: true,
}; SLOTS];
const FROG_SHAPE: [ShapeBox; 2] = [
    ShapeBox {
        min: [0, 0, 0],
        max: [16, 4, 16],
    },
    ShapeBox {
        min: [2, 2, 2],
        max: [14, 14, 14],
    },
];
const POST_Z: [ShapeBox; 1] = [ShapeBox {
    min: [2, 0, 0],
    max: [14, 14, 16],
}];
const POST_X: [ShapeBox; 1] = [ShapeBox {
    min: [0, 0, 2],
    max: [16, 14, 14],
}];
static MENUS: OnceLock<Managed> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, PortState>> = OnceLock::new();

#[derive(Clone, Copy)]
struct PortState {
    block: &'static str,
    facing: u8,
    open: bool,
    wet: bool,
}
impl PortState {
    fn properties(self) -> String {
        if self.block == FROG {
            String::new()
        } else {
            format!(
                "facing={},open={},waterlogged={}",
                DIRECTIONS[usize::from(self.facing)],
                self.open,
                self.wet
            )
        }
    }
    fn selector(self) -> String {
        let props = self.properties();
        if props.is_empty() {
            self.block.into()
        } else {
            format!("{}[{props}]", self.block)
        }
    }
    fn id(self) -> Option<u32> {
        CONTENT.get()?.state(&self.selector())
    }
    fn model(self) -> String {
        if self.block == FROG {
            "create:block/package_frogport/block".into()
        } else {
            format!(
                "create:block/{}_{}",
                self.block.trim_start_matches("create:"),
                if self.open { "open" } else { "closed" }
            )
        }
    }
    // The stock client carrier pool is finite. All ports share an invisible
    // carrier and use the existing host-managed static model overlay instead.
    // JSON blockstate Y rotation is clockwise viewed from above.
    fn orientation(self) -> [f32; 4] {
        let degrees = [0., 0., 0., -180., -270., -90.][usize::from(self.facing)];
        let (sin, cos) = (degrees * std::f32::consts::PI / 360.).sin_cos();
        [0., sin, 0., cos]
    }
    fn variants(block: &'static str) -> Vec<Self> {
        if block == FROG {
            return vec![Self {
                block,
                facing: 2,
                open: false,
                wet: false,
            }];
        }
        (2..6)
            .flat_map(|facing| {
                [false, true].into_iter().flat_map(move |open| {
                    [false, true].into_iter().map(move |wet| Self {
                        block,
                        facing,
                        open,
                        wet,
                    })
                })
            })
            .collect()
    }
}
fn state(id: u32) -> Option<PortState> {
    STATES.get()?.get(&id).copied()
}
pub(crate) fn is_port(id: u32) -> bool {
    state(id).is_some()
}
pub(crate) fn blocks() -> impl Iterator<Item = &'static str> {
    std::iter::once(FROG).chain(POSTBOXES)
}
pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::ContentEntityTransaction)?;
    content.require_extension(WorldExtension::CompareState)?;
    inventory_menu::require_before_slots()?;
    let _ = MENUS.set(inventory_menu::require_managed()?);
    Ok(())
}
pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let menus = MENUS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KIND.set(menus.register(registry, changed, action, valid, accepts, route)?);
    for block in blocks() {
        let variants: Vec<_> = PortState::variants(block)
            .into_iter()
            .map(|s| (s, s.properties(), s.model()))
            .collect();
        let states: Vec<_> = variants
            .iter()
            .map(|(s, props, model)| State {
                properties: props,
                physical: if block == FROG {
                    "minecraft:gold_block"
                } else {
                    "minecraft:stripped_spruce_wood"
                },
                model: "",
                rotating_model: model,
                x: 0,
                y: 0,
                orientation: s.orientation(),
                shape: if block == FROG {
                    &FROG_SHAPE[..]
                } else if s.facing < 4 {
                    &POST_Z[..]
                } else {
                    &POST_X[..]
                },
            })
            .collect();
        let path = block.trim_start_matches("create:");
        let model = format!("create:item/{path}");
        content.add_block(
            registry,
            &Block {
                id: block,
                display_name: if block == FROG { "Frogport" } else { "Postbox" },
                entity: if block == FROG {
                    FROG
                } else {
                    "create:package_postbox"
                },
                item_model: &model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        content.set_block_material(
            registry,
            block,
            &BlockMaterial {
                template: if block == FROG {
                    "minecraft:gold_block"
                } else {
                    "minecraft:stripped_spruce_wood"
                },
                hardness: None,
                map_color: None,
            },
        )?;
    }
    Ok(())
}
pub(crate) fn add_states(content: Content, ids: &mut StateIds) {
    let mut by_id = HashMap::new();
    for block in blocks() {
        for s in PortState::variants(block) {
            ids.add(content, block, &s.properties(), None);
            if let Some(id) = s.id() {
                by_id.insert(id, s);
            }
        }
    }
    let _ = STATES.set(by_id);
}
pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let mut s = state(args.state)?;
    if s.block != FROG {
        s.facing = crate::nearest_looking_direction(args.yaw, 0.) ^ 1;
        s.open = false;
        s.wet = crate::states()?.wet(read(args.world, args.position));
    }
    s.id()
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Inventory {
    size: i32,
    items: Vec<Value>,
}
impl Default for Inventory {
    fn default() -> Self {
        Self {
            size: SLOTS as i32,
            items: Vec::new(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Port {
    accepts_packages: bool,
    address_filter: String,
    inventory: Inventory,
    failed_last_export: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    animated_package: Option<Value>,
    animation_ticks: u8,
    deposit: bool,
    placed_yaw: f32,
    goggles: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<ChainTarget>,
    /// Persistent identity, independent of the host's live entity incarnation.
    #[serde(skip_serializing_if = "Option::is_none")]
    mail_id: Option<[i32; 4]>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct ChainTarget {
    #[serde(rename = "type")]
    kind: String,
    pub(super) relative_pos: fastnbt::IntArray,
    pub(super) chain_pos: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) connection: Option<fastnbt::IntArray>,
    pub(super) flipped: bool,
}
impl Default for Port {
    fn default() -> Self {
        Self {
            accepts_packages: true,
            address_filter: String::new(),
            inventory: Inventory::default(),
            failed_last_export: false,
            animated_package: None,
            animation_ticks: 0,
            deposit: false,
            placed_yaw: 0.,
            goggles: false,
            target: None,
            mail_id: None,
        }
    }
}
fn valid_box(item: &Value) -> bool {
    count(item) == 1
        && item_id(item).is_some_and(package::is_package)
        && package::contents(item).is_some()
}
impl Port {
    fn busy(&self) -> bool {
        self.animation_ticks != 0 || self.animated_package.is_some()
    }

    fn begin_catch(&mut self, item: &Value) -> bool {
        if self.busy()
            || !self.inbound(item)
            || !self
                .slots()
                .is_some_and(|slots| slots.iter().any(Option::is_none))
        {
            return false;
        }
        self.animated_package = Some(item.clone());
        self.animation_ticks = 10;
        self.deposit = false;
        true
    }

    fn begin_deposit(&mut self, item: Value) -> bool {
        if self.busy() || !valid_box(&item) {
            return false;
        }
        self.animated_package = Some(item);
        self.animation_ticks = 10;
        self.deposit = true;
        true
    }

    fn deposit_ready(&self) -> bool {
        self.deposit && self.animation_ticks <= 4 && self.animated_package.is_some()
    }

    fn advance_deposit(&mut self) {
        // The sixth tick is the released export point (> 0.5 progress).
        // Keep ownership until the conveyor tick commits the handoff.
        if !self.deposit_ready() {
            self.animation_ticks = self.animation_ticks.saturating_sub(1);
        }
        if !self.busy() {
            self.deposit = false;
        }
    }

    /// Completing a catch does not reapply the address filter: the package
    /// was accepted at the catch point, before any subsequent configuration.
    fn advance_catch(&mut self) -> Option<Value> {
        self.animated_package.as_ref()?;
        self.animation_ticks = self.animation_ticks.saturating_sub(1);
        if self.animation_ticks != 0 {
            return None;
        }
        let item = self.animated_package.take()?;
        if let Some(mut slots) = self.slots()
            && let Some(empty) = slots.iter_mut().find(|s| s.is_none())
        {
            *empty = Some(item.clone());
            if self.update(slots) {
                return None;
            }
        }
        Some(item)
    }

    fn station_target(&self, position: Pos) -> Option<Pos> {
        let target = self.target.as_ref()?;
        if target.kind != "create:train_station" {
            return None;
        }
        let [x, y, z] = <[i32; 3]>::try_from(target.relative_pos.as_ref()).ok()?;
        let station = Pos {
            x: position.x.checked_add(x)?,
            y: position.y.checked_add(y)?,
            z: position.z.checked_add(z)?,
        };
        station_in_range(position, station).then_some(station)
    }

    fn exchange_mail(&self, cargo: &mut crate::contraption::Blocks) -> Option<Self> {
        let mut updated = self.clone();
        let mut slots = updated.slots()?;
        for slot in &mut slots {
            if slot
                .as_ref()
                .is_some_and(|item| !updated.inbound(item) && cargo.insert_mail(item))
            {
                *slot = None;
            }
        }
        if !updated.update(slots) {
            return None;
        }
        cargo.unload_mail(|item| updated.insert(item.clone(), true));
        Some(updated)
    }

    fn slots(&self) -> Option<Vec<Option<Value>>> {
        if self.inventory.size != SLOTS as i32 {
            return None;
        }
        let mut result = vec![None; SLOTS];
        for entry in &self.inventory.items {
            let Value::Compound(mut fields) = entry.clone() else {
                return None;
            };
            let Some(Value::Int(index)) = fields.remove("Slot") else {
                return None;
            };
            let slot = result.get_mut(usize::try_from(index).ok()?)?;
            let item = Value::Compound(fields);
            if slot.is_some() || !valid_box(&item) {
                return None;
            }
            *slot = Some(item);
        }
        Some(result)
    }
    fn update(&mut self, slots: Vec<Option<Value>>) -> bool {
        if slots.len() != SLOTS || slots.iter().flatten().any(|item| !valid_box(item)) {
            return false;
        }
        let mut items = Vec::new();
        for (slot, item) in slots.into_iter().enumerate() {
            if let Some(item) = item {
                let Value::Compound(mut fields) = item else {
                    return false;
                };
                fields.insert("Slot".into(), Value::Int(slot as i32));
                items.push(Value::Compound(fields));
            }
        }
        self.inventory = Inventory {
            size: SLOTS as i32,
            items,
        };
        true
    }
    fn bytes(&self) -> Option<Vec<Option<Vec<u8>>>> {
        self.slots()?
            .into_iter()
            .map(|slot| {
                slot.map_or(Some(None), |item| {
                    Some(Some(fastnbt::to_bytes(&item).ok()?))
                })
            })
            .collect()
    }
    fn matches_menu_preimage<'a>(
        &self,
        slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>,
    ) -> bool {
        self.slots().is_some_and(|current| {
            slots.len() == current.len()
                && current
                    .iter()
                    .zip(slots)
                    .all(|(item, bytes)| match (item, bytes) {
                        (None, None) => true,
                        (Some(item), Some(bytes)) => {
                            fastnbt::from_bytes::<Value>(bytes).is_ok_and(|before| {
                                valid_box(&before)
                                    && crate::filtering::same_item(item, &before, true)
                            })
                        }
                        _ => false,
                    })
        })
    }
    fn inbound(&self, item: &Value) -> bool {
        self.accepts_packages
            && valid_box(item)
            && package::match_address(package::address(item), &self.address_filter)
    }

    fn has_retrieval(&self, filter: &str) -> bool {
        self.slots().is_some_and(|slots| {
            slots.iter().flatten().any(|item| {
                !self.inbound(item)
                    && (filter.trim().is_empty()
                        || crate::logistics_address::wildcard(filter, package::address(item)))
            })
        })
    }

    fn matches_mail(&self, retrieve: Option<&str>, cargo: &[&crate::contraption::Blocks]) -> bool {
        if let Some(filter) = retrieve {
            self.has_retrieval(filter)
        } else {
            cargo
                .iter()
                .any(|blocks| blocks.any_mail(|item| self.inbound(item)))
        }
    }
    fn insert(&mut self, item: Value, from_network: bool) -> bool {
        if !valid_box(&item) || self.inbound(&item) != from_network {
            return false;
        }
        let Some(mut slots) = self.slots() else {
            return false;
        };
        let Some(empty) = slots.iter_mut().find(|slot| slot.is_none()) else {
            return false;
        };
        *empty = Some(item);
        self.update(slots)
    }

    // The released automation wrapper exposes only packages addressed to this
    // receiving port. A send-only port must not expose anything for extraction.
    fn extract(&mut self, slot: usize, expected: Option<&Value>) -> Option<Value> {
        let mut slots = self.slots()?;
        let item = slots.get(slot)?.as_ref()?;
        if !self.inbound(item) {
            return None;
        }
        let item = item.clone();
        if let Some(expected) = expected {
            if &item != expected {
                return None;
            }
            slots[slot] = None;
            if !self.update(slots) {
                return None;
            }
        }
        Some(item)
    }
}
fn raw_snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Port)> {
    let before = world.entity_snapshot(pos)?;
    state(before.state)?;
    let port: Port = fastnbt::from_bytes(&before.nbt).ok()?;
    port.slots()?;
    if port
        .animated_package
        .as_ref()
        .is_some_and(|item| !valid_box(item))
    {
        return None;
    }
    Some((before, port))
}
fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Port)> {
    let (before, port) = raw_snapshot(world, pos)?;
    if port.station_target(pos).is_some() && !mail_access(world, pos) {
        return None;
    }
    Some((before, port))
}

// Packages are non-stackable; only the 18 physical inventory slots count.
fn signal(occupied: usize) -> u8 {
    let occupied = occupied.min(SLOTS);
    (14 * occupied / SLOTS + usize::from(occupied != 0)) as u8
}

pub(crate) fn comparator(world: World<'_>, pos: Pos, state_id: u32) -> u8 {
    raw_snapshot(world, pos)
        .filter(|(before, _)| before.state == state_id)
        .map_or(0, |(_, port)| signal(port.inventory.items.len()))
}

fn replacement(before: &EntitySnapshot, port: &Port) -> Option<(Vec<u8>, bool)> {
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&before.nbt).ok()?;
    // Reuse the existing NBT decode rather than decoding the inventory again
    // for every animated package tick or menu update.
    let previous_count = fields
        .get("Inventory")
        .and_then(crate::filtering::compound)
        .and_then(|inventory| inventory.get("Items"))
        .and_then(|items| match items {
            Value::List(items) => Some(items.len()),
            _ => None,
        })
        .unwrap_or_default();
    let signal_changed = signal(previous_count) != signal(port.inventory.items.len());
    let update: HashMap<String, Value> =
        fastnbt::from_bytes(&fastnbt::to_bytes(port).ok()?).ok()?;
    // The optional animation payload is owned by exactly one location.
    // Merging the new NBT must remove the old payload when the catch ends.
    fields.remove("AnimatedPackage");
    fields.extend(update);
    let bytes = fastnbt::to_bytes(&fields).ok()?;
    (bytes.len() <= 60_000).then_some((bytes, signal_changed))
}
fn mutate(world: World<'_>, pos: Pos, before: &EntitySnapshot, port: &Port) -> bool {
    mutate_with(world, pos, before, port, false)
}

fn mutate_with(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    port: &Port,
    reconcile: bool,
) -> bool {
    let (Some(menus), Some(kind), Some(slots), Some((bytes, signal_changed))) = (
        MENUS.get(),
        KIND.get(),
        port.bytes(),
        replacement(before, port),
    ) else {
        return false;
    };
    menus.mutate(world, *kind, before.incarnation, &ACCESS, &slots, || {
        let committed = if reconcile {
            world.compare_entity(pos, before, &bytes)
        } else {
            compare_port(world, pos, before, port, &bytes)
        };
        if committed && signal_changed {
            let _ = world.update_comparator_output(pos);
        }
        committed
    })
}
pub(crate) fn receive_item(offer: &Offer<'_>) -> Option<u32> {
    state(offer.state)?;
    let Some((before, mut port)) = snapshot(offer.world, offer.position) else {
        return Some(0);
    };
    let Ok(item) = fastnbt::from_bytes::<Value>(offer.stack) else {
        return Some(0);
    };
    if before.state != offer.state
        || !port.insert(item, false)
        || replacement(&before, &port).is_none()
    {
        return Some(0);
    }
    Some(u32::from(
        offer.simulate || mutate(offer.world, offer.position, &before, &port),
    ))
}

pub(crate) fn extract_item(take: Take<'_>) -> Option<Vec<u8>> {
    let (before, mut port) = snapshot(take.world, take.position)?;
    if before.state != take.state {
        return None;
    }
    let expected = match take.expected {
        Some(bytes) => Some(fastnbt::from_bytes::<Value>(bytes).ok()?),
        None => None,
    };
    let item = port.extract(usize::try_from(take.slot).ok()?, expected.as_ref())?;
    let bytes = fastnbt::to_bytes(&item).ok()?;
    if expected.is_some() && !mutate(take.world, take.position, &before, &port) {
        return None;
    }
    Some(bytes)
}

pub(crate) fn extract_batch(
    world: World<'_>,
    pos: Pos,
    amount: i32,
    simulate: bool,
    accepts: Option<&dyn Fn(&Value) -> bool>,
) -> Option<Value> {
    if amount <= 0 {
        return None;
    }
    let (before, mut port) = snapshot(world, pos)?;
    let (slot, item) = port
        .slots()?
        .into_iter()
        .enumerate()
        .find_map(|(slot, item)| {
            let item = item?;
            (port.inbound(&item) && accepts.is_none_or(|f| f(&item))).then_some((slot, item))
        })?;
    if !simulate {
        port.extract(slot, Some(&item))?;
        if !mutate(world, pos, &before, &port) {
            return None;
        }
    }
    Some(item)
}

type LoadedPorts = HashMap<usize, HashSet<Pos>>;
static LOADED: Mutex<Option<LoadedPorts>> = Mutex::new(None);
static ANIMATIONS: Mutex<Option<LoadedPorts>> = Mutex::new(None);

fn track_animation(world: World<'_>, pos: Pos) {
    ANIMATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .insert(pos);
    frog_visual::notify(world, pos);
}

fn tick_animations(world: World<'_>, events: &[ContentEvent]) {
    let positions = {
        let mut active = ANIMATIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let active = active
            .get_or_insert_with(HashMap::new)
            .entry(world.id())
            .or_default();
        for event in events {
            if event.reason == content::UNLOADED
                || !state(event.state).is_some_and(|s| s.block == FROG)
            {
                active.remove(&event.position);
            } else if raw_snapshot(world, event.position).is_some_and(|(_, p)| p.busy()) {
                active.insert(event.position);
            }
        }
        active.iter().copied().collect::<Vec<_>>()
    };
    for pos in positions {
        let mut finished = true;
        if let Some((before, mut port)) = snapshot(world, pos)
            && state(before.state).is_some_and(|s| s.block == FROG)
            && port.busy()
        {
            let overflow = if port.deposit {
                port.advance_deposit();
                None
            } else {
                port.advance_catch()
            };
            if mutate(world, pos, &before, &port) {
                finished = !port.busy();
                if let Some(item) = overflow {
                    drop_package(world, pos, &item);
                }
            } else {
                finished = false;
            }
        }
        if finished {
            ANIMATIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(HashMap::new)
                .entry(world.id())
                .or_default()
                .remove(&pos);
        }
    }
}

pub(super) fn ready_deposits(world: World<'_>) -> HashSet<Pos> {
    let positions = ANIMATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|m| m.get(&world.id()))
        .cloned()
        .unwrap_or_default();
    positions
        .into_iter()
        .filter(|&pos| snapshot(world, pos).is_some_and(|(_, p)| p.deposit_ready()))
        .collect()
}

/// Consumes only the persisted package at the sixth animation tick. A failed
/// compare leaves it owned by the Frogport for retry.
pub(super) fn take_ready_deposit(world: World<'_>, pos: Pos) -> Option<Value> {
    let (before, mut port) = snapshot(world, pos)?;
    if !port.deposit_ready() {
        return None;
    }
    let item = port.animated_package.take()?;
    mutate(world, pos, &before, &port).then_some(item)
}

pub(super) fn drop_ready_deposit(world: World<'_>, pos: Pos) {
    if let Some(item) = take_ready_deposit(world, pos) {
        drop_package(world, pos, &item);
    }
}

fn drop_package(world: World<'_>, pos: Pos, item: &Value) {
    if let Some(stacks) = STACKS.get()
        && let Ok(bytes) = fastnbt::to_bytes(item)
    {
        let _ = stacks.spawn(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            [0.; 3],
            &bytes,
        );
    }
}
// Stock clients cannot send the release's target-placement packet. Keep the
// two-click selection server-side, scoped to the player and station incarnation.
type StationSelections = HashMap<(usize, i32), (Pos, u64, u64)>;
static STATION_SELECTIONS: Mutex<Option<StationSelections>> = Mutex::new(None);

fn station_in_range(port: Pos, station: Pos) -> bool {
    let dx = f64::from(station.x) - f64::from(port.x);
    let dy = f64::from(station.y) - f64::from(port.y) + 0.5;
    let dz = f64::from(station.z) - f64::from(port.z);
    // CLogistics.packagePortRange defaults to five blocks; the source is
    // the bottom centre of the port, the target the centre of the station.
    dx * dx + dy * dy + dz * dz <= 25.0
}

pub(crate) fn select_station(ctx: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !ctx.main_hand || !ctx.with_item {
        return None;
    }
    let item = ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())?;
    if !item_id(&item).is_some_and(|id| POSTBOXES.contains(&id)) {
        return None;
    }
    let content = *CONTENT.get()?;
    if !crate::trains::station::is_station_state(content, ctx.state) {
        return None;
    }
    let Some(player) = ctx.player.filter(|player| player.may_build()) else {
        return Some(BlockUseResult::Fail);
    };
    let now = moddedmc_api::tick_count();
    let mut selected = STATION_SELECTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let selected = selected.get_or_insert_with(HashMap::new);
    selected.retain(|_, (_, _, expires)| *expires > now);
    let key = (ctx.world.id(), player.id());
    selected.remove(&key);
    if ctx.sneaking {
        return Some(BlockUseResult::Success);
    }
    if !crate::trains::station::registered(ctx.world, ctx.position) {
        ctx.action_bar("Select a connected train station");
        return Some(BlockUseResult::Fail);
    }
    let Some(before) = ctx.world.entity_snapshot(ctx.position) else {
        return Some(BlockUseResult::Fail);
    };
    selected.insert(
        key,
        (ctx.position, before.incarnation, now.saturating_add(1200)),
    );
    ctx.action_bar("Train station selected; place Postbox within five blocks");
    Some(BlockUseResult::Success)
}

pub(crate) fn player_placed(
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    pos: Pos,
    id: u32,
) {
    if state(id).is_some_and(|s| s.block == FROG) {
        if let Some(player) = player.as_player()
            && let Some((before, mut port)) = snapshot(world, pos)
        {
            let p = player.position();
            let dx = f64::from(pos.x) + 0.5 - p.x;
            let dz = f64::from(pos.z) + 0.5 - p.z;
            port.placed_yaw = ((dx.atan2(dz).to_degrees() / 11.25).round() * 11.25) as f32;
            let _ = mutate(world, pos, &before, &port);
        }
        frog_visual::notify(world, pos);
        return;
    }
    if !state(id).is_some_and(|s| s.block != FROG) {
        return;
    }
    let selected = STATION_SELECTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|selections| selections.remove(&(world.id(), player.id())));
    let Some((station, incarnation, expires)) = selected else {
        return;
    };
    if expires <= moddedmc_api::tick_count()
        || !station_in_range(pos, station)
        || world
            .entity_snapshot(station)
            .is_none_or(|before| before.incarnation != incarnation)
        || !crate::trains::station::registered(world, station)
    {
        return;
    }
    let Some((before, mut port)) = snapshot(world, pos) else {
        return;
    };
    port.target = Some(ChainTarget {
        kind: "create:train_station".into(),
        relative_pos: fastnbt::IntArray::new(
            crate::logistics_chain::difference(pos, station).to_vec(),
        ),
        chain_pos: 0.0,
        connection: None,
        flipped: false,
    });
    port.mail_id = Some(crate::logistics_stock::uuid());
    let _ = mutate(world, pos, &before, &port);
}

/// Frogport's lazy tick exports received packages to the inventory directly
/// below. Outbound packages are retained for the connected transport target.
/// The transfer is serial, not a durable transaction across saved chunks.
fn export_received(world: World<'_>, pos: Pos) {
    let Some((_, initial)) = snapshot(world, pos) else {
        return;
    };
    if initial.busy() {
        return;
    }
    let Some(slots) = initial.slots() else {
        return;
    };
    let inbound: Vec<_> = slots
        .iter()
        .enumerate()
        .filter_map(|(slot, item)| {
            item.as_ref()
                .filter(|item| initial.inbound(item))
                .map(|_| slot)
        })
        .collect();
    if inbound.is_empty() && !initial.failed_last_export {
        return;
    }
    let below = shift(pos, 0);
    let adjacent = state(read(world, below));
    let container = if adjacent.is_some_and(|s| s.block == FROG) {
        None
    } else {
        CONTAINERS.get().and_then(|api| api.at(world, below, 1))
    };
    let mut failed = false;
    if let Some(container) = container {
        for slot in inbound {
            let Some((before, mut port)) = snapshot(world, pos) else {
                return;
            };
            let Some(item) = port.extract(slot, None) else {
                continue;
            };
            let Ok(bytes) = fastnbt::to_bytes(&item) else {
                failed = true;
                continue;
            };
            if !container
                .insert_stacked(&bytes, true)
                .is_some_and(|r| r.is_empty())
            {
                failed = true;
                continue;
            }
            if port.extract(slot, Some(&item)).is_none() || !mutate(world, pos, &before, &port) {
                failed = true;
                continue;
            }
            if container
                .insert_stacked(&bytes, false)
                .is_some_and(|r| r.is_empty())
            {
                continue;
            }
            // A whole unstackable package was rejected after simulation.
            // Restore against the fresh incarnation, or drop at the source
            // if the inventory was replaced or filled during the operation.
            failed = true;
            let restored = snapshot(world, pos).is_some_and(|(latest, mut current)| {
                if latest.incarnation != before.incarnation {
                    return false;
                }
                let Some(mut slots) = current.slots() else {
                    return false;
                };
                let Some(empty) = slots.iter_mut().find(|s| s.is_none()) else {
                    return false;
                };
                *empty = Some(item);
                current.update(slots) && mutate(world, pos, &latest, &current)
            });
            if !restored && let Some(stacks) = STACKS.get() {
                let _ = stacks.spawn(
                    world,
                    [
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.5,
                        f64::from(pos.z) + 0.5,
                    ],
                    [0.; 3],
                    &bytes,
                );
            }
        }
    }
    if let Some((before, mut port)) = snapshot(world, pos)
        && port.failed_last_export != failed
    {
        port.failed_last_export = failed;
        let _ = mutate(world, pos, &before, &port);
    }
}

pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    tick_animations(world, events);
    frog_visual::tick(world, time, events);
    visual::tick(world, time, events);
    let positions = {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        let worlds = loaded.get_or_insert_with(HashMap::new);
        let positions = if let Some(existing) = worlds.get_mut(&world.id()) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            worlds.entry(world.id()).or_default()
        };
        for event in events {
            if event.reason == content::UNLOADED || state(event.state).is_none() {
                positions.remove(&event.position);
            } else {
                positions.insert(event.position);
            }
        }
        if !time.is_multiple_of(11) || positions.is_empty() {
            return;
        }
        positions.iter().copied().collect::<Vec<_>>()
    };
    for pos in positions {
        if state(read(world, pos)).is_some_and(|s| s.block == FROG) {
            export_received(world, pos);
        }
    }
}
fn context(pos: Pos) -> [u8; 12] {
    let mut result = [0; 12];
    for (i, v) in [pos.x, pos.y, pos.z].into_iter().enumerate() {
        result[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    result
}
fn decode_pos(bytes: &[u8]) -> Option<Pos> {
    if bytes.len() != 12 {
        return None;
    }
    Some(Pos {
        x: i32::from_le_bytes(bytes[0..4].try_into().ok()?),
        y: i32::from_le_bytes(bytes[4..8].try_into().ok()?),
        z: i32::from_le_bytes(bytes[8..12].try_into().ok()?),
    })
}
fn reachable(player: &Player<'_>, pos: Pos) -> bool {
    let p = player.position();
    (p.x - f64::from(pos.x) - 0.5).powi(2)
        + (p.y - f64::from(pos.y) - 0.5).powi(2)
        + (p.z - f64::from(pos.z) - 0.5).powi(2)
        <= 64.
}
pub(crate) fn managed_menu() -> Option<(Managed, MenuKind)> {
    Some((*MENUS.get()?, *KIND.get()?))
}

fn valid(v: Validity<'_>) -> bool {
    if crate::toolbox::menu_context(v.context) {
        return crate::toolbox::menu_valid(v);
    }
    decode_pos(v.context).is_some_and(|pos| {
        if !reachable(&v.player, pos) || v.world.dimension_id() != Some(v.player.dimension()) {
            return false;
        }
        let Some((before, _)) = snapshot(v.world, pos) else {
            return false;
        };
        if before.incarnation != v.inventory {
            return false;
        }
        match state(before.state) {
            Some(s) if s.block == FROG => {
                frog_visual::manual_view(v.world, pos, v.inventory, v.player.name())
            }
            Some(_) => visual::manual_view(v.world, pos, v.inventory, v.player.name()),
            None => return false,
        }
        true
    })
}
fn accepts(ctx: &[u8], slot: u8, bytes: &[u8]) -> bool {
    if crate::toolbox::menu_context(ctx) {
        return crate::toolbox::menu_accepts(ctx, slot, bytes);
    }
    decode_pos(ctx).is_some()
        && usize::from(slot) < SLOTS
        && fastnbt::from_bytes::<Value>(bytes)
            .ok()
            .is_some_and(|item| valid_box(&item))
}
fn route(ctx: &[u8], bytes: &[u8]) -> u64 {
    if crate::toolbox::menu_context(ctx) {
        return 0;
    }
    if accepts(ctx, 0, bytes) {
        (1u64 << SLOTS) - 1
    } else {
        0
    }
}
fn action(_action: Action<'_>) {}
fn changed(mut event: ManagedChange<'_>) {
    if crate::toolbox::menu_context(event.context) {
        return crate::toolbox::menu_changed(event);
    }
    let Some(pos) = decode_pos(event.context) else {
        return;
    };
    let world = event.change.world;
    let Some((before, mut port)) = snapshot(world, pos) else {
        return;
    };
    if before.incarnation != event.change.inventory || event.change.overflow().len() != 0 {
        return;
    }
    if !event
        .change
        .before_slots()
        .is_some_and(|slots| port.matches_menu_preimage(slots))
    {
        return;
    }
    let Some(slots) = event
        .change
        .slots()
        .map(|s| {
            s.map_or(Some(None), |bytes| {
                Some(Some(fastnbt::from_bytes::<Value>(bytes).ok()?))
            })
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    if !port.update(slots) {
        return;
    }
    let Some((bytes, signal_changed)) = replacement(&before, &port) else {
        return;
    };
    event.commit_external(|| {
        let committed = compare_port(world, pos, &before, &port, &bytes);
        if committed && signal_changed {
            let _ = world.update_comparator_output(pos);
        }
        committed
    });
}
pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let s = state(ctx.state)?;
    if s.block == FROG
        && let Some(player) = ctx.player
        && player
            .player_selected_slot()
            .and_then(|slot| player.player_inventory_item(slot))
            .as_deref()
            == Some(crate::goggles::ID)
        && let Some((before, mut port)) = snapshot(ctx.world, ctx.position)
        && !port.goggles
    {
        port.goggles = true;
        if !mutate(ctx.world, ctx.position, &before, &port) {
            return Some(BlockUseResult::Fail);
        }
        frog_visual::notify(ctx.world, ctx.position);
        if let Some(effects) = crate::EFFECTS.get() {
            effects.play_sound(
                ctx.world,
                [ctx.position.x, ctx.position.y, ctx.position.z].map(|v| f64::from(v) + 0.5),
                "minecraft:item.armor.equip_gold",
                moddedmc_api::effects::SOUND_BLOCKS,
                0.5,
                1.,
            );
        }
        // Source deliberately leaves the held goggles in the player's hand.
        return Some(BlockUseResult::Success);
    }
    if ctx.main_hand && ctx.sneaking && ctx.stack.count() == 0 {
        if let Some(entity) = ctx.player
            && entity.may_build()
            && let Some(player) = entity.as_player()
        {
            crate::logistics_config::open_port(&player, ctx.world, ctx.position);
            return Some(BlockUseResult::Success);
        }
        return Some(BlockUseResult::Fail);
    }
    if ctx.sneaking || !ctx.main_hand {
        return None;
    }
    if ctx.with_item
        && let Some(mut item) = ctx
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
        && item_id(&item) == Some(crate::clipboard::ID)
    {
        let Some((_, port)) = snapshot(ctx.world, ctx.position) else {
            return Some(BlockUseResult::Fail);
        };
        return Some(
            match crate::clipboard::append_address(&mut item, &port.address_filter) {
                Some(true)
                    if fastnbt::to_bytes(&item).is_ok_and(|bytes| ctx.stack.write(&bytes)) =>
                {
                    ctx.action_bar(&format!("Address added: {}", port.address_filter));
                    BlockUseResult::Success
                }
                Some(false) => BlockUseResult::Success,
                _ => BlockUseResult::Fail,
            },
        );
    }
    let (Some(player), Some(menus), Some(kind), Some((before, port))) = (
        ctx.player.and_then(|entity| entity.as_player()),
        MENUS.get(),
        KIND.get(),
        snapshot(ctx.world, ctx.position),
    ) else {
        return Some(BlockUseResult::Fail);
    };
    let world = ctx.world;
    let pos = ctx.position;
    let opened = menus.open(
        &player,
        *kind,
        before.incarnation,
        if s.block == FROG {
            "Frogport"
        } else {
            "Postbox"
        },
        ManagedSlots {
            world,
            access: &ACCESS,
            controls: &[],
            context: &context(pos),
        },
        || {
            let (latest, current) = snapshot(world, pos)?;
            if latest.incarnation != before.incarnation || current != port {
                return None;
            }
            current.bytes()
        },
    );
    Some(if opened {
        if s.block == FROG {
            frog_visual::manual_opened(world, pos, before.incarnation, player.name());
            if let (Some(effects), Some(entity)) = (crate::EFFECTS.get(), ctx.player) {
                let center = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
                if !effects.play_player_sound(
                    entity,
                    center,
                    "create:frogport_open",
                    moddedmc_api::effects::SOUND_BLOCKS,
                    0.5,
                    1.,
                ) {
                    effects.play_sound(
                        world,
                        center,
                        "create:frogport_open",
                        moddedmc_api::effects::SOUND_BLOCKS,
                        0.5,
                        1.,
                    );
                }
            }
        } else {
            visual::manual_opened(world, pos, before.incarnation, player.name());
        }
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}
pub(crate) fn configuration(world: World<'_>, pos: Pos) -> Option<(u64, String, bool)> {
    let (before, port) = snapshot(world, pos)?;
    Some((
        before.incarnation,
        port.address_filter,
        port.accepts_packages,
    ))
}

pub(super) fn attach_chain(
    world: World<'_>,
    pos: Pos,
    conveyor: Pos,
    angle: f32,
    flipped: bool,
    connection: Option<[i32; 3]>,
) -> bool {
    let Some((before, mut port)) = snapshot(world, pos) else {
        return false;
    };
    if !state(before.state).is_some_and(|s| s.block == FROG) {
        return false;
    }
    let relative = crate::logistics_chain::difference(pos, conveyor);
    if connection.is_none()
        && (relative.iter().any(|v| v.unsigned_abs() > 7)
            || relative.iter().map(|v| v * v).sum::<i32>() > 49)
    {
        return false;
    }
    port.target = Some(ChainTarget {
        kind: "create:chain_conveyor".into(),
        relative_pos: fastnbt::IntArray::new(relative.to_vec()),
        chain_pos: angle,
        connection: connection.map(|step| fastnbt::IntArray::new(step.to_vec())),
        flipped,
    });
    mutate(world, pos, &before, &port)
}

/// Swap the stored chain endpoint after a direction change, without changing
/// the package inventory or a subsequently edited target.
pub(super) fn reverse_chain_target(
    world: World<'_>,
    pos: Pos,
    expected: &ChainTarget,
    relative: [i32; 3],
    connection: [i32; 3],
    chain_pos: f32,
) -> bool {
    let Some((before, mut port)) = snapshot(world, pos) else {
        return false;
    };
    let Some(target) = port.target.as_mut().filter(|target| *target == expected) else {
        return false;
    };
    target.relative_pos = fastnbt::IntArray::new(relative.to_vec());
    target.connection = Some(fastnbt::IntArray::new(connection.to_vec()));
    target.chain_pos = chain_pos;
    target.flipped = !target.flipped;
    mutate(world, pos, &before, &port)
}

pub(super) fn chain_ports(world: World<'_>) -> Vec<(Pos, ChainTarget, Option<String>)> {
    let positions = {
        let loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        loaded
            .as_ref()
            .and_then(|m| m.get(&world.id()))
            .map(|p| p.iter().copied().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    positions
        .into_iter()
        .filter_map(|pos| {
            let (_, port) = snapshot(world, pos)?;
            let target = port.target?;
            if target.kind != "create:chain_conveyor" || !target.chain_pos.is_finite() {
                return None;
            }
            let filter = port.accepts_packages.then_some(port.address_filter);
            Some((pos, target, filter))
        })
        .collect()
}

pub(super) fn receive_from_chain(world: World<'_>, pos: Pos, item: &Value) -> bool {
    let Some((before, mut port)) = snapshot(world, pos) else {
        return false;
    };
    if !state(before.state).is_some_and(|s| s.block == FROG)
        || !port.begin_catch(item)
        || !mutate(world, pos, &before, &port)
    {
        return false;
    }
    track_animation(world, pos);
    true
}

pub(super) fn anticipate_chain(world: World<'_>, pos: Pos) {
    if raw_snapshot(world, pos).is_some_and(|(_, port)| {
        !port.busy()
            && port
                .slots()
                .is_some_and(|slots| slots.iter().any(Option::is_none))
    }) {
        frog_visual::anticipate(world, pos);
    }
}

fn targets_station(port: &Port, position: Pos, station: Pos) -> bool {
    port.station_target(position) == Some(station)
}

fn loaded_positions(world: World<'_>) -> Vec<Pos> {
    LOADED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|loaded| loaded.get(&world.id()))
        .map(|positions| positions.iter().copied().collect::<Vec<_>>())
        .unwrap_or_default()
}

pub(crate) fn station_ports(world: World<'_>, station: Pos) -> Vec<Pos> {
    let mut ports: Vec<_> = loaded_positions(world)
        .into_iter()
        .filter(|&position| {
            station_in_range(position, station)
                && snapshot(world, position).is_some_and(|(before, port)| {
                    state(before.state).is_some_and(|s| s.block != FROG)
                        && targets_station(&port, position, station)
                })
        })
        .collect();
    ports.sort_by_key(|p| (p.x, p.y, p.z));
    ports
}

/// Only the live inventory of a loaded port, or its offline mirror when the
/// chunk is actually unloaded, may contribute a schedule destination.
pub(crate) fn station_matches_mail(
    world: World<'_>,
    station: Pos,
    records: &[OfflineMail],
    retrieve: Option<&str>,
    cargo: &[&crate::contraption::Blocks],
) -> bool {
    if station_ports(world, station)
        .into_iter()
        .any(|pos| snapshot(world, pos).is_some_and(|(_, port)| port.matches_mail(retrieve, cargo)))
    {
        return true;
    }
    records.iter().any(|record| {
        world.dimension_id() == Some(record.dimension.as_str())
            && record.station == coordinates(station)
            && read(world, record.position()) == content::UNLOADED_STATE
            && record.current.matches_mail(retrieve, cargo)
    })
}

/// The station save owns the offline inventory while the Postbox is unloaded.
/// `previous` is the exact still-saved chunk inventory, not another available
/// copy of its contents. Keep it until the loaded block has accepted `current`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct OfflineMail {
    pub(crate) dimension: String,
    pub(crate) position: [i32; 3],
    pub(crate) station: [i32; 3],
    current: Port,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Port>,
}

fn coordinates(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}

fn from_coordinates([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}

impl OfflineMail {
    fn observed(world: World<'_>, position: Pos, port: &Port) -> Option<Self> {
        port.mail_id?;
        Some(Self {
            dimension: world.dimension_id()?.into(),
            position: coordinates(position),
            station: coordinates(port.station_target(position)?),
            current: port.clone(),
            previous: None,
        })
    }

    pub(crate) fn position(&self) -> Pos {
        from_coordinates(self.position)
    }

    pub(crate) fn pending(&self) -> bool {
        self.previous.is_some()
    }

    pub(crate) fn package_count(&self) -> usize {
        self.current.inventory.items.len()
    }

    fn accepts_preimage(&self, live: &Port) -> bool {
        self.current.mail_id.is_some()
            && live.mail_id == self.current.mail_id
            && (live == &self.current || self.previous.as_ref() == Some(live))
    }

    pub(crate) fn exchange(&mut self, cargo: &mut crate::contraption::Blocks) -> bool {
        if self.current.mail_id.is_none() {
            return false;
        }
        let Some(next) = self.current.exchange_mail(cargo) else {
            return false;
        };
        if next == self.current || !fastnbt::to_bytes(&next).is_ok_and(|b| b.len() <= 58_000) {
            return false;
        }
        if self.previous.is_none() {
            self.previous = Some(self.current.clone());
        }
        self.current = next;
        true
    }
}

#[derive(Default)]
struct MailCache {
    initialized: bool,
    pending: HashMap<Pos, OfflineMail>,
    // Every successful live mutation is captured before its chunk can unload.
    dirty: HashMap<Pos, Option<OfflineMail>>,
}
static MAIL: Mutex<Option<HashMap<usize, MailCache>>> = Mutex::new(None);

fn with_mail<T>(world: World<'_>, f: impl FnOnce(&mut MailCache) -> T) -> T {
    let mut cache = MAIL.lock().unwrap_or_else(PoisonError::into_inner);
    f(cache
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default())
}

fn mail_access(world: World<'_>, pos: Pos) -> bool {
    with_mail(world, |cache| {
        cache.initialized && !cache.pending.contains_key(&pos)
    })
}

fn compare_port(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    port: &Port,
    bytes: &[u8],
) -> bool {
    if port.station_target(pos).is_none() {
        return world.compare_entity(pos, before, bytes);
    }
    with_mail(world, |cache| {
        if !cache.initialized || cache.pending.contains_key(&pos) {
            return false;
        }
        if !world.compare_entity(pos, before, bytes) {
            return false;
        }
        if let Some(record) = OfflineMail::observed(world, pos, port) {
            cache.dirty.insert(pos, Some(record));
        }
        true
    })
}

fn mail_on_break(world: World<'_>, pos: Pos, data: Port) -> Option<Port> {
    if data.station_target(pos).is_none() {
        return Some(data);
    }
    // The first content tick normally initializes the index before interaction.
    // A break before that tick still has to honor a saved pending exchange.
    let persisted = (!with_mail(world, |cache| cache.initialized))
        .then(|| crate::trains::station::pending_mail_at(world, pos))
        .flatten();
    with_mail(world, |cache| {
        let pending = cache.pending.get(&pos).or(persisted.as_ref());
        let output = match pending {
            Some(record) if record.current.mail_id == data.mail_id => {
                if !record.accepts_preimage(&data) {
                    moddedmc_api::warn("Postbox offline mail preimage changed before break");
                    return None;
                }
                record.current.clone()
            }
            Some(_) => return Some(data),
            None => data,
        };
        cache.dirty.insert(pos, None);
        Some(output)
    })
}

pub(crate) fn mail_needs_sync(world: World<'_>, time: u64, events: &[ContentEvent]) -> bool {
    with_mail(world, |cache| !cache.initialized || !cache.dirty.is_empty())
        || events.iter().any(|event| {
            state(event.previous).is_some_and(|s| s.block != FROG)
                || state(event.state).is_some_and(|s| s.block != FROG)
        })
        || (time.is_multiple_of(20) && !loaded_positions(world).is_empty())
}

pub(crate) struct MailSync {
    dirty: HashMap<Pos, Option<OfflineMail>>,
    pub(crate) changed: bool,
}

fn set_record(
    records: &mut Vec<OfflineMail>,
    dimension: &str,
    pos: Pos,
    record: Option<OfflineMail>,
) {
    let old = records
        .iter()
        .position(|old| old.dimension == dimension && old.position == coordinates(pos));
    match (old, record) {
        (Some(index), Some(record)) => records[index] = record,
        (Some(index), None) => {
            records.remove(index);
        }
        (None, Some(record)) => records.push(record),
        (None, None) => {}
    }
}

pub(crate) fn reconcile_mail(
    world: World<'_>,
    dimension: &str,
    records: &mut Vec<OfflineMail>,
    station_exists: impl Fn(Pos) -> bool,
) -> MailSync {
    let before = records.clone();
    let dirty = with_mail(world, |cache| {
        cache.pending = records
            .iter()
            .filter(|record| record.dimension == dimension && record.pending())
            .map(|record| (record.position(), record.clone()))
            .collect();
        cache.initialized = true;
        cache.dirty.clone()
    });
    for (&pos, record) in &dirty {
        let record = record
            .clone()
            .filter(|record| station_exists(from_coordinates(record.station)));
        set_record(records, dimension, pos, record);
    }
    let mut loaded = loaded_positions(world);
    loaded.extend(
        records
            .iter()
            .filter(|record| record.dimension == dimension)
            .map(OfflineMail::position),
    );
    loaded.sort_by_key(|p| (p.x, p.y, p.z));
    loaded.dedup();
    for position in loaded {
        if read(world, position) == moddedmc_api::content::UNLOADED_STATE {
            continue;
        }
        let pending = records
            .iter()
            .find(|record| {
                record.dimension == dimension && record.position() == position && record.pending()
            })
            .cloned();
        let Some((snapshot, mut live)) = raw_snapshot(world, position)
            .filter(|(before, _)| state(before.state).is_some_and(|s| s.block != FROG))
        else {
            if pending.is_none() {
                set_record(records, dimension, position, None);
            }
            continue;
        };
        if let Some(pending) = pending {
            if !pending.accepts_preimage(&live) {
                // Keep the pending inventory and close the live port to access.
                // A stale or replaced block is never treated as another copy.
                continue;
            }
            if live != pending.current
                && !mutate_with(world, position, &snapshot, &pending.current, true)
            {
                continue;
            }
            live = pending.current;
        }
        let Some(station) = live
            .station_target(position)
            .filter(|station| station_exists(*station))
        else {
            set_record(records, dimension, position, None);
            continue;
        };
        if live.mail_id.is_none() {
            live.mail_id = Some(crate::logistics_stock::uuid());
            if !mutate_with(world, position, &snapshot, &live, true) {
                continue;
            }
        }
        debug_assert_eq!(live.station_target(position), Some(station));
        set_record(
            records,
            dimension,
            position,
            OfflineMail::observed(world, position, &live),
        );
    }
    records.retain(|record| {
        record.dimension != dimension
            || record.pending()
            || station_exists(from_coordinates(record.station))
    });
    MailSync {
        dirty,
        changed: *records != before,
    }
}

pub(crate) fn acknowledge_mail(
    world: World<'_>,
    dimension: &str,
    records: &[OfflineMail],
    sync: MailSync,
) {
    with_mail(world, |cache| {
        cache.pending = records
            .iter()
            .filter(|record| record.dimension == dimension && record.pending())
            .map(|record| (record.position(), record.clone()))
            .collect();
        for (pos, record) in sync.dirty {
            if cache.dirty.get(&pos) == Some(&record) {
                cache.dirty.remove(&pos);
            }
        }
    });
}

/// Publish both owners in one station save. A concurrent live mutation or a
/// chunk loading during planning invalidates the draft before publication.
pub(crate) fn commit_offline_mail(
    world: World<'_>,
    record: &OfflineMail,
    persist: impl FnOnce() -> bool,
) -> bool {
    let pos = record.position();
    with_mail(world, |cache| {
        if !cache.initialized
            || cache.dirty.contains_key(&pos)
            || read(world, pos) != moddedmc_api::content::UNLOADED_STATE
            || !persist()
        {
            return false;
        }
        cache.pending.insert(pos, record.clone());
        true
    })
}

pub(crate) struct MailExchange {
    position: Pos,
    before: EntitySnapshot,
    original: Port,
    updated: Port,
}

impl MailExchange {
    pub(crate) fn particles(&self, world: World<'_>) {
        visual::mail_particles(world, self.position);
    }
    pub(crate) fn commit(&self, world: World<'_>) -> bool {
        mutate(world, self.position, &self.before, &self.updated)
    }

    pub(crate) fn rollback(&self, world: World<'_>) -> bool {
        let Some((current, port)) = snapshot(world, self.position) else {
            return false;
        };
        current.incarnation == self.before.incarnation
            && port == self.updated
            && mutate(world, self.position, &current, &self.original)
    }
}

/// Plan both directions against private drafts before touching either owner.
/// Loaded ports use a block-entity compare; offline buffers use the station save.
pub(crate) fn plan_mail(
    world: World<'_>,
    station: Pos,
    position: Pos,
    cargo: &mut crate::contraption::Blocks,
) -> Option<MailExchange> {
    let (before, original) = snapshot(world, position)?;
    if !state(before.state).is_some_and(|s| s.block != FROG)
        || !targets_station(&original, position, station)
    {
        return None;
    }
    let updated = original.exchange_mail(cargo)?;
    if updated == original || replacement(&before, &updated).is_none() {
        return None;
    }
    Some(MailExchange {
        position,
        before,
        original,
        updated,
    })
}

pub(super) fn begin_outbound(world: World<'_>, pos: Pos) -> Option<()> {
    let (before, mut port) = snapshot(world, pos)?;
    if port.busy() {
        return None;
    }
    let mut slots = port.slots()?;
    if let Some(slot) = slots
        .iter_mut()
        .find(|s| s.as_ref().is_some_and(|item| !port.inbound(item)))
    {
        let item = slot.take()?;
        if port.update(slots) && port.begin_deposit(item) && mutate(world, pos, &before, &port) {
            track_animation(world, pos);
            return Some(());
        }
        return None;
    }
    // Frogports pull from the inventory below only after their own outbound
    // slots. Packager outputs bypass the address filter, as in Create.
    let below = shift(pos, 0);
    let below_state = read(world, below);
    if state(below_state).is_some_and(|s| s.block == FROG) {
        return None;
    }
    if crate::logistics_packager::is_package_machine(below_state) {
        let item = crate::logistics_packager::take_held_package(world, below)?;
        if port.begin_deposit(item.clone()) && mutate(world, pos, &before, &port) {
            track_animation(world, pos);
            return Some(());
        }
        // The adjacent machine has already relinquished ownership. Do not
        // silently lose the stack if the destination preimage changed.
        drop_package(world, below, &item);
        return None;
    }
    let container = CONTAINERS.get()?.at(world, below, 1)?;
    for slot in 0..container.slots()? {
        let Some(expected) = container.extract(slot, 1, true) else {
            continue;
        };
        let Ok(item) = fastnbt::from_bytes::<Value>(&expected) else {
            continue;
        };
        if !valid_box(&item) || port.inbound(&item) {
            continue;
        }
        let Some(actual) = container.extract(slot, 1, false) else {
            continue;
        };
        if fastnbt::from_bytes::<Value>(&actual).ok().as_ref() == Some(&item)
            && port.begin_deposit(item)
            && mutate(world, pos, &before, &port)
        {
            track_animation(world, pos);
            return Some(());
        }
        // A changed extraction must not publish the simulated stack. Restore
        // the actual extracted contents, dropping only a rejected remainder.
        let remainder = container.insert(slot, &actual, false).unwrap_or(actual);
        if !remainder.is_empty() {
            let remainder = container
                .insert_stacked(&remainder, false)
                .unwrap_or(remainder);
            if !remainder.is_empty()
                && let Some(stacks) = STACKS.get()
            {
                let _ = stacks.spawn(
                    world,
                    [
                        f64::from(below.x) + 0.5,
                        f64::from(below.y) + 0.5,
                        f64::from(below.z) + 0.5,
                    ],
                    [0.; 3],
                    &remainder,
                );
            }
        }
        return None;
    }
    None
}

pub(crate) fn configure(
    player: &Player<'_>,
    world: World<'_>,
    pos: Pos,
    incarnation: u64,
    old: (&str, bool),
    new: (&str, bool),
) -> bool {
    if !reachable(player, pos) {
        return false;
    }
    let Some((before, mut port)) = snapshot(world, pos) else {
        return false;
    };
    if before.incarnation != incarnation
        || port.address_filter != old.0
        || port.accepts_packages != old.1
    {
        return false;
    }
    port.address_filter = new.0.into();
    port.accepts_packages = new.1;
    mutate(world, pos, &before, &port)
}
pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    if event.reason != content::STATE_CHANGED
        || state(event.previous).is_none()
        || state(event.state).is_some()
    {
        return;
    }
    let Some(data) = world
        .entity(event.position)
        .and_then(|bytes| fastnbt::from_bytes::<Port>(&bytes).ok())
    else {
        return;
    };
    let pos = event.position;
    let Some(data) = mail_on_break(world, pos, data) else {
        return;
    };
    let Some(stacks) = STACKS.get() else {
        return;
    };
    let Some(slots) = data.slots() else {
        return;
    };
    for item in slots.into_iter().flatten().chain(data.animated_package) {
        if let Ok(bytes) = fastnbt::to_bytes(&item) {
            let _ = stacks.spawn(
                world,
                [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5,
                    f64::from(pos.z) + 0.5,
                ],
                [0.; 3],
                &bytes,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn box_item(address: &str) -> Value {
        package::make_package(
            &[fastnbt::nbt!({"id":"minecraft:diamond","count":1i32})],
            address,
        )
        .unwrap()
    }
    #[test]
    fn menu_preimage_rejects_replaced_package_and_changed_slots() {
        let mut port = Port::default();
        let mut slots = vec![None; SLOTS];
        slots[0] = Some(box_item("Old"));
        assert!(port.update(slots.clone()));
        let before = port.bytes().unwrap();
        assert!(port.matches_menu_preimage(before.iter().map(Option::as_deref)));
        slots[0] = Some(box_item("New"));
        assert!(port.update(slots.clone()));
        assert!(!port.matches_menu_preimage(before.iter().map(Option::as_deref)));
        slots[0] = None;
        slots[1] = Some(box_item("Old"));
        assert!(port.update(slots));
        assert!(!port.matches_menu_preimage(before.iter().map(Option::as_deref)));
    }
    #[test]
    fn catch_owns_package_until_tenth_tick_and_survives_save() {
        let mut port = Port {
            address_filter: "Depot".into(),
            ..Port::default()
        };
        let item = box_item("Depot");
        assert!(!port.begin_catch(&box_item("Elsewhere")));
        assert!(port.begin_catch(&item));
        assert!(!port.begin_catch(&item));
        for _ in 0..4 {
            assert!(port.advance_catch().is_none());
        }
        port = fastnbt::from_bytes(&fastnbt::to_bytes(&port).unwrap()).unwrap();
        assert_eq!(port.animation_ticks, 6);
        assert!(port.slots().unwrap().iter().all(Option::is_none));
        port.address_filter = "Changed".into();
        for _ in 0..5 {
            assert!(port.advance_catch().is_none());
            assert!(port.slots().unwrap().iter().all(Option::is_none));
        }
        assert!(port.advance_catch().is_none());
        assert_eq!(port.slots().unwrap()[0], Some(item));
        assert!(port.animated_package.is_none());
    }

    #[test]
    fn catch_returns_exact_overflow_if_inventory_filled_during_animation() {
        let mut port = Port {
            address_filter: "Depot".into(),
            ..Port::default()
        };
        let item = box_item("Depot");
        assert!(port.begin_catch(&item));
        for _ in 0..SLOTS {
            assert!(port.insert(box_item("Outbound"), false));
        }
        for _ in 0..9 {
            assert!(port.advance_catch().is_none());
        }
        assert_eq!(port.advance_catch(), Some(item));
        assert!(port.animated_package.is_none());
        assert!(!port.begin_catch(&box_item("Depot")));
    }

    #[test]
    fn deposit_exports_on_sixth_tick_but_remains_busy_for_ten() {
        let mut port = Port::default();
        let item = box_item("Depot");
        assert!(port.begin_deposit(item.clone()));
        for _ in 0..5 {
            port.advance_deposit();
            assert!(!port.deposit_ready());
        }
        port = fastnbt::from_bytes(&fastnbt::to_bytes(&port).unwrap()).unwrap();
        port.advance_deposit();
        assert!(port.deposit_ready());
        assert_eq!(port.animation_ticks, 4);
        // A failed target CAS must not lose ownership or progress past export.
        port.advance_deposit();
        assert_eq!(port.animation_ticks, 4);
        assert_eq!(port.animated_package.take(), Some(item.clone()));
        for _ in 0..3 {
            port.advance_deposit();
            assert!(port.busy());
            assert!(!port.begin_deposit(item.clone()));
        }
        port.advance_deposit();
        assert!(!port.busy());
        assert!(!port.deposit);
        assert!(port.begin_deposit(item));
    }
    #[test]
    fn all_release_states() {
        assert_eq!(
            blocks()
                .map(|id| PortState::variants(id).len())
                .sum::<usize>(),
            257
        );
        for id in POSTBOXES {
            let states = PortState::variants(id);
            assert_eq!(states.len(), 16);
            let selectors = states
                .iter()
                .map(|s| s.selector())
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(selectors.len(), 16);
            assert!(selectors.contains(&format!("{id}[facing=north,open=false,waterlogged=true]")));
            assert!(selectors.contains(&format!("{id}[facing=east,open=true,waterlogged=false]")));
        }
    }
    #[test]
    fn automation_direction_capacity_and_roundtrip() {
        let mut port = Port {
            address_filter: "A*".into(),
            ..Port::default()
        };
        let inbound = box_item("A1");
        let outbound = box_item("B1");
        assert!(!port.insert(inbound.clone(), false));
        assert!(!port.insert(outbound.clone(), true));
        assert!(port.insert(inbound, true));
        for _ in 1..SLOTS {
            assert!(port.insert(outbound.clone(), false));
        }
        assert!(!port.insert(outbound, false));
        let saved = fastnbt::to_bytes(&port).unwrap();
        assert_eq!(fastnbt::from_bytes::<Port>(&saved).unwrap(), port);
        assert!(port.slots().unwrap().iter().all(Option::is_some));
    }

    #[test]
    fn send_only_accepts_outgoing_even_when_address_matches() {
        let mut port = Port {
            address_filter: "A*".into(),
            accepts_packages: false,
            ..Port::default()
        };
        let item = box_item("A1");
        assert!(!port.insert(item.clone(), true));
        assert!(port.insert(item, false));
    }

    #[test]
    fn comparator_reports_inventory_fill_and_ignores_animation_payload() {
        let mut port = Port::default();
        let snapshot = |port: &Port| EntitySnapshot {
            state: 1,
            incarnation: 1,
            nbt: fastnbt::to_bytes(port).unwrap(),
        };
        let empty = snapshot(&port);
        port.animated_package = Some(box_item("Depot"));
        port.animation_ticks = 10;
        assert!(!replacement(&empty, &port).unwrap().1);
        assert_eq!(signal(port.inventory.items.len()), 0);
        for expected in [1, 2, 3, 4, 4, 5, 6, 7, 8, 8, 9, 10, 11, 11, 12, 13, 14, 15] {
            let before = snapshot(&port);
            let old_signal = signal(port.inventory.items.len());
            assert!(port.insert(box_item("Depot"), false));
            assert_eq!(signal(port.inventory.items.len()), expected);
            assert_eq!(
                replacement(&before, &port).unwrap().1,
                old_signal != expected
            );
        }
        assert!(!port.insert(box_item("Depot"), false));
    }

    #[test]
    fn mail_retrieval_filter_is_directional_and_ignores_inbound_packages() {
        let mut port = Port {
            address_filter: "Local".into(),
            ..Port::default()
        };
        assert!(port.insert(box_item("Local"), true));
        assert!(port.insert(box_item("Depot-1"), false));
        assert!(port.has_retrieval(""));
        assert!(port.has_retrieval("Depot-*"));
        assert!(!port.has_retrieval("Local"));
        assert!(!port.has_retrieval("Depot-2"));
        assert!(port.insert(box_item("Other-*"), false));
        assert!(!port.has_retrieval("Other-1"));
    }

    #[test]
    fn corrupt_inventory_is_rejected_without_discarding_items() {
        let mut port = Port {
            address_filter: "A*".into(),
            ..Port::default()
        };
        assert!(port.insert(box_item("A1"), true));
        port.inventory.items.push(port.inventory.items[0].clone());
        assert!(port.slots().is_none());
        assert!(port.bytes().is_none());
        assert_eq!(port.inventory.items.len(), 2);
    }

    #[test]
    fn inventory_nbt_keeps_slot_and_complete_stack_components() {
        let mut port = Port::default();
        let item = box_item("Destination");
        assert!(port.insert(item.clone(), false));
        let bytes = fastnbt::to_bytes(&port).unwrap();
        let saved: Value = fastnbt::from_bytes(&bytes).unwrap();
        let fields = crate::filtering::compound(&saved).unwrap();
        let inventory = crate::filtering::compound(&fields["Inventory"]).unwrap();
        assert_eq!(inventory["Size"], Value::Int(18));
        let Value::List(items) = &inventory["Items"] else {
            panic!("missing Items");
        };
        let mut fields = crate::filtering::compound(&items[0]).unwrap().clone();
        assert_eq!(fields.remove("Slot"), Some(Value::Int(0)));
        assert_eq!(Value::Compound(fields), item);
    }

    #[test]
    fn extraction_requires_address_and_exact_preimage() {
        let mut port = Port {
            address_filter: "A*".into(),
            ..Port::default()
        };
        let inbound = box_item("A1");
        let outbound = box_item("B1");
        assert!(port.insert(inbound.clone(), true));
        assert!(port.insert(outbound.clone(), false));
        let before = port.clone();
        assert_eq!(port.extract(0, None), Some(inbound.clone()));
        assert_eq!(port, before);
        assert!(port.extract(1, None).is_none());
        assert!(port.extract(0, Some(&outbound)).is_none());
        assert_eq!(port, before);
        assert_eq!(port.extract(0, Some(&inbound)), Some(inbound));
        assert!(port.extract(0, None).is_none());
        assert_eq!(port.slots().unwrap()[1], Some(outbound));
    }

    #[test]
    fn offline_mail_keeps_first_preimage_across_exchanges_and_restart() {
        use crate::contraption::{Blocks, PaletteEntry};
        let position = Pos { x: 0, y: 0, z: 0 };
        let mut original = Port {
            address_filter: "Local".into(),
            mail_id: Some([1, 2, 3, 4]),
            ..Port::default()
        };
        let outbound = box_item("Remote");
        assert!(original.insert(outbound.clone(), false));
        let mut record = OfflineMail {
            dimension: "minecraft:overworld".into(),
            position: [0; 3],
            station: [1, 0, 0],
            current: original.clone(),
            previous: None,
        };
        let mut cargo = Blocks::default();
        cargo
            .push(
                position,
                PaletteEntry::parse("minecraft:chest"),
                &mut HashMap::new(),
            )
            .nbt = Some(HashMap::new());
        assert!(record.exchange(&mut cargo));
        assert!(record.current.slots().unwrap().iter().all(Option::is_none));
        let intermediate = record.current.clone();
        let inbound = box_item("Local");
        assert!(cargo.insert_mail(&inbound));
        assert!(record.exchange(&mut cargo));
        assert_eq!(record.current.slots().unwrap()[0], Some(inbound));
        let encoded = fastnbt::to_bytes(&record).unwrap();
        let restored: OfflineMail = fastnbt::from_bytes(&encoded).unwrap();
        assert_eq!(record, restored);
        assert_eq!(restored.previous, Some(original.clone()));
        assert!(restored.accepts_preimage(&original));
        assert!(restored.accepts_preimage(&restored.current));
        assert!(!restored.accepts_preimage(&intermediate));
        original.mail_id = Some([5, 6, 7, 8]);
        assert!(!restored.accepts_preimage(&original));
        let mut remaining = Vec::new();
        cargo.unload_mail(|item| {
            remaining.push(item.clone());
            true
        });
        assert_eq!(remaining, vec![outbound]);
    }
}
