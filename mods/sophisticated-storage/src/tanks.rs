use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{LazyLock, Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    block_displays::{self, BlockDisplay},
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World,
    },
    effects,
    entities::Entity,
    fluid_world::{self, FluidRegistration},
    interaction::{BlockItemPlaced, BlockUseResult, UseBlock},
    multi_entity_cas,
    player_transactions::{self, BlockEntityEdit, SlotEdit},
    services::{self, fluid_handlers, item_fluid},
};

mod columns;
pub(crate) mod held;
pub(crate) mod menu;
mod queue;

use crate::{
    API, View,
    blocks::{HORIZONTAL, horizontal_facing},
    controller, filter_menu, filters,
    inventory::{Compound, decode_stack},
    magnets, packing, release_settings as defaults, stack_upgrades, storage_io, voiding,
};

const BUCKET: u32 = 1_000;
const EMPTY_BUCKET: &str = "minecraft:bucket";
const FLUID: &str = "tankFluid";
const VOIDED: &str = "voidedFluid";
const XP: &str = "sophisticatedcore:xp_still";
const MAX_AMOUNT: u32 = i32::MAX as u32;
const UPGRADE_SLOTS: &str = "tankUpgradeSlots";
const BANK_HEIGHT: &str = "linkedTankBankHeight";
pub(crate) const MB_PER_POINT: u32 = 20;
pub(crate) const MAX_COLUMN_HEIGHT: usize = columns::MAX_HEIGHT;
const SHAPE: &[ShapeBox] = &[
    ShapeBox {
        min: [1, 0, 1],
        max: [15, 16, 15],
    },
    ShapeBox {
        min: [0, 0, 0],
        max: [16, 2, 16],
    },
    ShapeBox {
        min: [0, 14, 0],
        max: [16, 16, 16],
    },
];

struct Tier {
    id: &'static str,
    name: &'static str,
    model: &'static str,
    defaults: TierConfig,
}

const TIERS: &[Tier] = &[
    Tier {
        id: crate::release_machine_owners::TANK_BLOCK_ENTITY_TYPE[0],
        name: "Tank",
        model: "sophisticatedstorage:block/tank",
        defaults: TierConfig::new(defaults::WOOD_TANK),
    },
    Tier {
        id: crate::release_machine_owners::TANK_BLOCK_ENTITY_TYPE[1],
        name: "Copper Tank",
        model: "sophisticatedstorage:block/copper_tank",
        defaults: TierConfig::new(defaults::COPPER_TANK),
    },
    Tier {
        id: crate::release_machine_owners::TANK_BLOCK_ENTITY_TYPE[2],
        name: "Iron Tank",
        model: "sophisticatedstorage:block/iron_tank",
        defaults: TierConfig::new(defaults::IRON_TANK),
    },
    Tier {
        id: crate::release_machine_owners::TANK_BLOCK_ENTITY_TYPE[3],
        name: "Gold Tank",
        model: "sophisticatedstorage:block/gold_tank",
        defaults: TierConfig::new(defaults::GOLD_TANK),
    },
    Tier {
        id: crate::release_machine_owners::TANK_BLOCK_ENTITY_TYPE[4],
        name: "Diamond Tank",
        model: "sophisticatedstorage:block/diamond_tank",
        defaults: TierConfig::new(defaults::DIAMOND_TANK),
    },
    Tier {
        id: crate::release_machine_owners::TANK_BLOCK_ENTITY_TYPE[5],
        name: "Netherite Tank",
        model: "sophisticatedstorage:block/netherite_tank",
        defaults: TierConfig::new(defaults::NETHERITE_TANK),
    },
];

#[derive(Clone, Copy)]
struct TierConfig {
    capacity: u32,
    upgrade_slots: u8,
}

impl TierConfig {
    const fn new((capacity, upgrade_slots): (u32, u8)) -> Self {
        Self {
            capacity,
            upgrade_slots,
        }
    }

    fn capacity(self, height: usize) -> u32 {
        self.capacity.saturating_mul(height as u32).min(MAX_AMOUNT)
    }
}

static CONFIG: OnceLock<HashMap<&'static str, TierConfig>> = OnceLock::new();

fn parse_config(bytes: &[u8]) -> Option<HashMap<&'static str, TierConfig>> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let mut result = HashMap::new();
    for (id, entry) in json.as_object()? {
        let tier = tier(id)?;
        let entry = entry.as_object()?;
        let capacity = match entry.get("capacity") {
            Some(value) => u32::try_from(value.as_u64()?).ok()?,
            None => tier.defaults.capacity,
        };
        let upgrade_slots = match entry.get("upgradeSlotCount") {
            Some(value) => u8::try_from(value.as_u64()?).ok()?,
            None => tier.defaults.upgrade_slots,
        };
        if !(1..=MAX_AMOUNT).contains(&capacity) || upgrade_slots > 10 {
            return None;
        }
        result.insert(
            tier.id,
            TierConfig {
                capacity,
                upgrade_slots,
            },
        );
    }
    Some(result)
}

pub(crate) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("tanks.json")) {
            Ok(bytes) => parse_config(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid tanks.json; using release defaults");
                HashMap::new()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read tanks.json; using release defaults");
                HashMap::new()
            }
        },
    );
}

impl Tier {
    fn config(&self) -> TierConfig {
        CONFIG
            .get()
            .and_then(|config| config.get(self.id))
            .copied()
            .unwrap_or(self.defaults)
    }

    fn capacity(&self, height: usize) -> u32 {
        self.config().capacity(height)
    }

    fn slots(&self, data: &Compound) -> u8 {
        let saved = match data.get(UPGRADE_SLOTS) {
            Some(Value::Byte(value)) if (0..=10).contains(value) => *value as u8,
            _ => 0,
        };
        // Older saves have no explicit count. Preserve every occupied slot.
        let occupied = stack_upgrades::installed(data)
            .iter()
            .enumerate()
            .filter_map(|(index, value)| {
                let Value::Compound(stack) = value else {
                    return None;
                };
                match stack.get("Slot") {
                    Some(Value::Byte(slot)) => Some(slot.cast_unsigned().saturating_add(1)),
                    None => u8::try_from(index + 1).ok(),
                    _ => None,
                }
            })
            .max()
            .unwrap_or(0)
            .min(10);
        self.config().upgrade_slots.max(saved).max(occupied)
    }
}

// Preserve excess fluid from a prior, larger capacity. Normal amounts retain
// the gravity-ordered partition; excess can only occupy previously oversized cells.
fn partitions(mut amount: u32, capacity: u32, previous: &[u32]) -> Option<Vec<u32>> {
    let mut result = Vec::with_capacity(previous.len());
    for _ in previous {
        let portion = amount.min(capacity);
        result.push(portion);
        amount -= portion;
    }
    for (portion, old) in result.iter_mut().zip(previous) {
        let extra = amount.min(old.saturating_sub(*portion));
        *portion += extra;
        amount -= extra;
    }
    (amount == 0).then_some(result)
}

static HANDLERS: fluid_handlers::ResourceTable = fluid_handlers::ResourceTable {
    base: fluid_handlers::Table {
        size: size_of::<fluid_handlers::ResourceTable>(),
        query,
        transfer,
    },
    query_resources,
};
static STOCK: fluid_handlers::StockTableV2 = fluid_handlers::StockTableV2::exact::<TankFluidPlan>();
static PLAN: fluid_handlers::LinkedPlanTable =
    fluid_handlers::LinkedPlanTable::exact::<TankFluidPlan, TankFluidPlan>();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    services::require_host()?;
    fluid_world::require_registration()?;
    fluid_world::require_registry()?;
    fluid_world::require_contact()?;
    fluid_world::require_player_transfer()?;
    fluid_world::require_provider_plans()?;
    fluid_handlers::require()?;
    multi_entity_cas::require_player()?;
    multi_entity_cas::require_player_cells()?;
    player_transactions::require()?.require_block_drop()?;
    effects::require()?.require_game_events()
}

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for tier in TIERS {
        let mut defs: Vec<_> = ["", "bottom", "middle", "top"]
            .into_iter()
            .flat_map(|form| {
                HORIZONTAL.map(|(face, y)| {
                    let (properties, model) = if form.is_empty() {
                        (format!("facing={face}"), tier.model.to_owned())
                    } else {
                        (
                            format!("facing={face},form={form}"),
                            format!("{}_{form}", tier.model),
                        )
                    };
                    (properties, y, form, model)
                })
            })
            .collect();
        // Retain the existing visible-state selectors. Hidden tier uses the
        // same shape, facing and tier ID but the untrimmed wooden frame model.
        let hidden: Vec<_> = defs
            .iter()
            .map(|(properties, y, form, _)| {
                let model = if form.is_empty() {
                    "sophisticatedstorage:block/tank".to_owned()
                } else {
                    format!("sophisticatedstorage:block/tank_{form}")
                };
                (format!("{properties},show_tier=false"), *y, *form, model)
            })
            .collect();
        defs.extend(hidden);
        let top_shape = [SHAPE[0], SHAPE[2]];
        let states: Vec<_> = defs
            .iter()
            .map(|(properties, y, form, model)| State {
                properties,
                physical: "minecraft:glass",
                model,
                rotating_model: "",
                x: 0,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: match *form {
                    "bottom" => &SHAPE[..2],
                    "middle" => &SHAPE[..1],
                    "top" => &top_shape,
                    _ => SHAPE,
                },
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id: tier.id,
                display_name: tier.name,
                entity: tier.id,
                item_model: tier.model,
                states: &states,
            },
            Some(crate::blocks::place),
        )?;
        crate::blocks::set_item_defaults(reg, tier.id, false)?;
        content.set_block_material(
            reg,
            tier.id,
            &BlockMaterial {
                template: "minecraft:stone",
                hardness: Some(2.5),
                map_color: Some("metal"),
            },
        )?;
    }
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: both immutable static tables implement the advertised version and ABI.
    unsafe {
        host.publish(
            reg,
            "sophisticated-storage:fluid_handlers",
            fluid_handlers::VERSION,
            (&raw const HANDLERS).cast(),
        )?;
        host.publish(
            reg,
            "sophisticated-storage:fluid_transfer_plan",
            fluid_handlers::PLAN_VERSION,
            (&raw const PLAN).cast(),
        )?;
        host.publish(
            reg,
            "sophisticated-storage:fluid_stock_view",
            fluid_handlers::STOCK_VERSION,
            (&raw const STOCK).cast(),
        )?;
    }
    fluid_handlers::register_retained_plan::<TankRetainedPlan>(reg, "sophisticated-storage")
}

pub(crate) fn ids() -> impl Iterator<Item = &'static str> {
    TIERS.iter().map(|tier| tier.id)
}

pub(crate) fn is_id(id: &str) -> bool {
    tier(id).is_some()
}

pub(crate) fn is_state(state: u32) -> bool {
    tier_at(state).is_some()
}

pub(crate) fn placement(event: &Placement<'_>) -> Option<u32> {
    let tier = tier_at(event.state)?;
    if !event.yaw.is_finite() {
        return None;
    }
    let (face, _) = HORIZONTAL[horizontal_facing(event.yaw)];
    API.get()?
        .content
        .state(&format!("{}[facing={face}]", tier.id))
}

pub(crate) fn placed(event: &BlockItemPlaced<'_>) {
    columns::placed(event);
}

pub(crate) fn join_placed_group(world: World<'_>, pos: Pos, allow_below: bool) {
    columns::join_placed(world, pos, allow_below);
}

fn tier(id: &str) -> Option<&'static Tier> {
    TIERS.iter().find(|tier| tier.id == id)
}

type TankTierCache = std::collections::HashMap<u32, Option<&'static Tier>>;
static TANK_TIER_CACHE: std::sync::LazyLock<std::sync::RwLock<TankTierCache>> =
    std::sync::LazyLock::new(Default::default);

fn tier_at(state: u32) -> Option<&'static Tier> {
    if state == 0 {
        return None;
    }
    if let Ok(cache) = TANK_TIER_CACHE.read()
        && let Some(&cached) = cache.get(&state)
    {
        return cached;
    }
    let resolved = API
        .get()?
        .content
        .describe_state(state)
        .and_then(|selector| tier(selector.split_once('[')?.0));
    if let Ok(mut cache) = TANK_TIER_CACHE.write() {
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(state, resolved);
    }
    resolved
}

struct Tank {
    bank_height: Option<usize>,
    data: Compound,
    fluid: String,
    components: Compound,
    amount: u32,
    tier: &'static Tier,
}

impl Tank {
    fn read(bytes: &[u8]) -> Option<Self> {
        Self::decode(bytes, false)
    }

    fn read_bank(bytes: &[u8]) -> Option<Self> {
        Self::decode(bytes, true)
    }

    fn decode(bytes: &[u8], bank: bool) -> Option<Self> {
        let data: Compound = fastnbt::from_bytes(bytes).ok()?;
        let bank_height = match data.get(BANK_HEIGHT) {
            None => None,
            Some(Value::Byte(h))
                if bank && (2..=MAX_COLUMN_HEIGHT).contains(&usize::try_from(*h).ok()?) =>
            {
                Some(usize::try_from(*h).ok()?)
            }
            _ => return None,
        };
        let Some(Value::String(id)) = data.get("id") else {
            return None;
        };
        let tier = tier(id)?;
        let (fluid, components, amount) = match data.get(FLUID) {
            None => (String::new(), Compound::new(), 0),
            Some(Value::Compound(stack)) => match (stack.get("id"), stack.get("amount")) {
                (Some(Value::String(id)), Some(Value::Int(amount)))
                    if valid_fluid(id) && *amount > 0 =>
                {
                    let components = match stack.get("components") {
                        None => Compound::new(),
                        Some(Value::Compound(components)) => components.clone(),
                        _ => return None,
                    };
                    (id.clone(), components, amount.cast_unsigned())
                }
                _ => return None,
            },
            _ => return None,
        };
        Some(Self {
            bank_height,
            data,
            fluid,
            components,
            amount,
            tier,
        })
    }

    fn retier(&mut self, target: &'static Tier) -> Option<()> {
        if !fits_upgrade_slots(&self.data, self.tier, target) {
            return None;
        }
        self.tier = target;
        self.data
            .insert("id".into(), Value::String(target.id.into()));
        self.data.insert(
            UPGRADE_SLOTS.into(),
            Value::Byte(target.config().upgrade_slots as i8),
        );
        Some(())
    }

    fn capacity(&self, height: usize) -> u32 {
        effective_capacity(self.tier, self.bank_height.unwrap_or(height), &self.data)
    }

    fn exchange(&mut self, fluid: &str, request: u32, insert: bool) -> u32 {
        self.exchange_with_capacity(fluid, request, insert, self.capacity(1))
    }

    fn exchange_with_capacity(
        &mut self,
        fluid: &str,
        request: u32,
        insert: bool,
        capacity: u32,
    ) -> u32 {
        self.exchange_resource(fluid, &Compound::new(), request, insert, capacity)
    }

    fn exchange_resource(
        &mut self,
        fluid: &str,
        components: &Compound,
        request: u32,
        insert: bool,
        capacity: u32,
    ) -> u32 {
        if request == 0
            || self.amount != 0 && (self.fluid != fluid || &self.components != components)
        {
            return 0;
        }
        if insert && self.amount == 0 && crate::locking::is_locked(&self.data) {
            return 0;
        }
        if insert {
            // The legacy filter stores IDs, not arbitrary fluid component patches.
            let plain = components.is_empty();
            if plain && voids(&self.data, fluid, filters::VoidMode::Always) {
                self.record_void(request);
                return request;
            }
            self.fluid = fluid.to_owned();
            self.components.clone_from(components);
            let amount = request.min(capacity.saturating_sub(self.amount));
            self.amount += amount;
            if amount < request
                && plain
                && (voids(&self.data, fluid, filters::VoidMode::StorageOverflow)
                    || voids(&self.data, fluid, filters::VoidMode::SlotOverflow))
            {
                self.record_void(request - amount);
                request
            } else {
                amount
            }
        } else {
            let amount = request.min(self.amount);
            self.amount -= amount;
            amount
        }
    }

    fn record_void(&mut self, amount: u32) {
        // A fully voided fill still needs a block-entity edit in the hand transaction.
        let previous = match self.data.get(VOIDED) {
            Some(Value::Long(value)) => *value,
            _ => 0,
        };
        self.data.insert(
            VOIDED.into(),
            Value::Long(previous.wrapping_add(i64::from(amount))),
        );
    }

    fn encode(mut self) -> Option<Vec<u8>> {
        let slots = self.tier.slots(&self.data);
        self.data
            .insert(UPGRADE_SLOTS.into(), Value::Byte(slots as i8));
        if self.amount == 0 {
            self.data.remove(FLUID);
        } else {
            let mut resource = Compound::from([
                ("id".into(), Value::String(self.fluid)),
                (
                    "amount".into(),
                    Value::Int(i32::try_from(self.amount).ok()?),
                ),
            ]);
            if !self.components.is_empty() {
                resource.insert("components".into(), Value::Compound(self.components));
            }
            self.data.insert(FLUID.into(), Value::Compound(resource));
        }
        fastnbt::to_bytes(&self.data).ok()
    }
}

fn voids(data: &Compound, fluid: &str, mode: filters::VoidMode) -> bool {
    stack_upgrades::installed(data).iter().any(|entry| {
        let Value::Compound(upgrade) = entry else {
            return false;
        };
        let Some(id) = filters::item_id(upgrade).filter(|id| voiding::label(id).is_some()) else {
            return false;
        };
        let Some(slots) = filters::slot_count(id) else {
            return false;
        };
        let Some(settings) = filters::settings(upgrade) else {
            return false;
        };
        let policy = voiding::kind(id, false).resolve(settings);
        if settings.get("enabled") == Some(&Value::Byte(0)) || policy.void_mode != Some(mode) {
            return false;
        }
        let matched = filters::compound(settings, "filter_fluids").is_some_and(|samples| {
            (0..slots).any(|slot| {
                samples
                    .get(&slot.to_string())
                    .is_some_and(|entry| matches!(entry, Value::String(id) if id == fluid))
            })
        }) || filters::compound(settings, "filter_items").is_some_and(|samples| {
            (0..filters::item_slots(slots, settings)).any(|slot| {
                let sample = filters::compound(samples, &slot.to_string());
                sample.is_some_and(|sample| contained_filter_fluid(sample, fluid))
            })
        });
        policy.allows(matched)
    })
}

fn contained_filter_fluid(sample: &Compound, fluid: &str) -> bool {
    let Some(item) = filters::item_id(sample) else {
        return false;
    };
    // The released filter reads resource zero from the item's fluid capability.
    // Tanks currently store a bare fluid ID, so only default resource components match.
    if let Some(provider) = item_fluid::for_item(item) {
        return fastnbt::to_bytes(sample)
            .ok()
            .and_then(|raw| provider.tanks(&raw))
            .and_then(|tanks| tanks.into_iter().next()?.fluid)
            .is_some_and(|resource| resource.id == fluid && resource.components.is_empty());
    }
    fluid_world::require_registration()
        .ok()
        .and_then(|registry| bucket_fluid(registry, item))
        .as_deref()
        == Some(fluid)
}

pub(crate) fn upgrade_view(world: World<'_>, pos: Pos) -> Option<(View, EntitySnapshot, Compound)> {
    let (pos, saved, tank) = columns::Column::load(world, pos)?.into_root();
    Some((view(pos, &saved, &tank), saved, tank.data))
}

fn view(pos: Pos, saved: &EntitySnapshot, tank: &Tank) -> View {
    View {
        position: pos,
        incarnation: saved.incarnation,
        partner: 0,
        page: 0,
        kind: crate::upgrade_limits::Kind::Tank,
        base_limit: 0,
        upgrade_start: 0,
        upgrade_slots: tank.tier.slots(&tank.data),
        primary_slots: 0,
        secondary_slots: 0,
        compression: false,
        compression_mask: 0,
    }
}

pub(crate) fn magnet_radius(world: World<'_>, pos: Pos) -> Option<f64> {
    let cell = world.entity_snapshot(pos)?;
    if let Some(tank) = read_snapshot(&cell) {
        return magnets::xp_radius(&tank.data);
    }
    let bank = crate::linked_storage::FluidView::load(world, pos, &cell.nbt)?;
    if !bank.is_primary() {
        return None;
    }
    magnets::xp_radius(&Tank::read_bank(bank.data())?.data)
}

/// Only the real, loaded primary within the radius of its currently paid magnet
/// may take this freshly observed orb. Its shell itself never receives any fluid.
pub(crate) fn linked_magnet_orb(
    world: World<'_>,
    pos: Pos,
    radius: f64,
    entity: Entity<'_>,
    orb: abi::ExperienceOrbSnapshot,
    transfer: moddedmc_api::stacks::JournaledGroundPlaced,
) -> Option<bool> {
    let cell = world.entity_snapshot(pos)?;
    let mut bank = crate::linked_storage::FluidView::load(world, pos, &cell.nbt)?;
    let mut tank = Tank::read_bank(bank.data())?;
    if !bank.is_primary()
        || tier_at(cell.state)?.id != tank.tier.id
        || packing::is_packed_bytes(&cell.nbt)
        || magnets::xp_radius(&tank.data) != Some(radius)
    {
        return Some(false);
    }
    let Some(points) = columns::bank_orb(&mut tank, orb) else {
        return Some(false);
    };
    let after = bank.stage(tank.encode()?)?;
    let edit = bank.edit(&after);
    let paid = transfer.compare_experience(
        world,
        entity,
        BlockEntityEdit {
            position: pos,
            expected: &cell,
            replacement: &cell.nbt,
        },
        edit.key,
        orb,
        points,
        edit.expected?,
        edit.replacement,
    );
    Some(paid)
}

pub(crate) fn xp_insertion(
    world: World<'_>,
    pos: Pos,
    orb: abi::ExperienceOrbSnapshot,
) -> Option<(columns::Change, u64)> {
    columns::Column::load(world, pos)?.magnet_insertion(orb)
}

pub(crate) fn refresh_magnet(world: World<'_>, pos: Pos) {
    if let Some(column) = columns::Column::load(world, pos) {
        column.settle_magnet(world);
    } else if let Some(bank) = world
        .entity_snapshot(pos)
        .and_then(|cell| crate::linked_storage::FluidView::load(world, pos, &cell.nbt))
        && bank.is_primary()
    {
        bank.refresh(world);
    }
}

pub(crate) struct PumpMove(Vec<columns::Change>);

impl PumpMove {
    pub(crate) fn commit(&self, world: World<'_>) -> bool {
        columns::commit(world, &self.0)
    }

    pub(crate) fn commit_with_slot(
        &self,
        world: World<'_>,
        player: Entity<'_>,
        slot: SlotEdit<'_>,
    ) -> bool {
        multi_entity_cas::require_player().is_ok_and(|cas| {
            cas.compare_player(world, player, &[slot], &columns::changes(&self.0), None)
        })
    }

    pub(crate) fn commit_with_archive(
        &self,
        world: World<'_>,
        actor: Entity<'_>,
        held: SlotEdit<'_>,
        archive: moddedmc_api::block_output::ArchiveEdit<'_>,
    ) -> bool {
        multi_entity_cas::require_player().is_ok_and(|cas| {
            cas.compare_player(
                world,
                actor,
                &[held],
                &columns::changes(&self.0),
                Some(archive),
            )
        })
    }

    pub(crate) fn refresh(self, world: World<'_>) {
        for (pos, ..) in self.0 {
            refresh_contents(world, pos);
        }
    }
}

pub(crate) fn plan_pump(
    world: World<'_>,
    pos: Pos,
    request: u32,
    insert: bool,
    granularity: u32,
) -> Option<(PumpMove, u32)> {
    let column = columns::Column::load(world, pos)?;
    let (held, stored, capacity) = column.total()?;
    let root = &column.root().2;
    let (fluid, amount) =
        pump_amount(root, (held, stored, capacity), request, insert, granularity)?;
    let fluid = fluid.to_owned();
    let (moved, edits) = column.exchange(&fluid, amount, insert)?;
    (moved != 0 && moved == amount).then_some((PumpMove(edits), moved))
}

/// Both physical and shared Tanks quote the same release limits, whole-point
/// rounding and real fluid tags before any player or tank balance is changed.
fn pump_amount<'a>(
    root: &Tank,
    (held, stored, capacity): (&'a str, u32, u32),
    request: u32,
    insert: bool,
    granularity: u32,
) -> Option<(&'a str, u32)> {
    let fluid = if stored == 0 || held == XP {
        XP
    } else if moddedmc_api::tags::require()
        .ok()?
        .contains("fluid", "c:experience", held)
    {
        held
    } else {
        return None;
    };
    let available = if insert {
        if [
            filters::VoidMode::Always,
            filters::VoidMode::StorageOverflow,
            filters::VoidMode::SlotOverflow,
        ]
        .into_iter()
        .any(|mode| voids(&root.data, fluid, mode))
        {
            request
        } else {
            capacity.saturating_sub(stored)
        }
    } else {
        stored
    };
    let mut amount = request.min(available);
    amount -= amount % granularity;
    (amount > 0).then_some((fluid, amount))
}

pub(crate) fn plan_bank_pump(
    raw: &[u8],
    request: u32,
    insert: bool,
    granularity: u32,
) -> Option<(Vec<u8>, u32)> {
    let mut tank = Tank::read_bank(raw)?;
    let (fluid, amount) = pump_amount(
        &tank,
        (&tank.fluid, tank.amount, tank.capacity(1)),
        request,
        insert,
        granularity,
    )?;
    let fluid = fluid.to_owned();
    (tank.exchange(&fluid, amount, insert) == amount).then_some(())?;
    Some((tank.encode()?, amount))
}

pub(crate) fn refresh_contents(world: World<'_>, pos: Pos) {
    world.update_comparator_output(pos);
    refresh(world, pos);
}

fn valid_fluid(id: &str) -> bool {
    id.len() <= 1024
        && id != "minecraft:empty"
        && id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && !path.is_empty()
                && namespace
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-.".contains(&c))
                && path
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-./".contains(&c))
        })
}

fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Tank)> {
    let saved = world.entity_snapshot(pos)?;
    let tank = read_snapshot(&saved)?;
    Some((saved, tank))
}

fn packing_snapshot(world: World<'_>, pos: Pos, packed: bool) -> Option<(EntitySnapshot, Tank)> {
    let saved = world.entity_snapshot(pos)?;
    let tank = Tank::read(&saved.nbt)?;
    (tier_at(saved.state)?.id == tank.tier.id && packing::is_packed_bytes(&saved.nbt) == packed)
        .then_some((saved, tank))
}

pub(crate) fn packing_cells(
    world: World<'_>,
    pos: Pos,
    packed: bool,
) -> Option<Vec<(Pos, EntitySnapshot)>> {
    columns::Column::packing_cells(world, pos, packed)
}

pub(crate) fn is_group_data(saved: &[u8]) -> bool {
    Tank::read(saved).is_some_and(|tank| columns::grouped(&tank.data))
}

pub(crate) fn validate_group_data(id: &str, data: &[Compound]) -> bool {
    let height = data.len();
    if !(2..=MAX_COLUMN_HEIGHT).contains(&height) {
        return false;
    }
    let mut fluid = None;
    let mut total = 0u32;
    for (index, entity) in data.iter().enumerate() {
        let Some(tank) = fastnbt::to_bytes(entity)
            .ok()
            .and_then(|bytes| Tank::read(&bytes))
        else {
            return false;
        };
        let joints = (if index > 0 { 1 } else { 0 }) | (if index + 1 < height { 2 } else { 0 });
        if tank.tier.id != id || entity.get("tankJoints") != Some(&Value::Byte(joints)) {
            return false;
        }
        if tank.amount != 0 {
            let Some(next) = total
                .checked_add(tank.amount)
                .filter(|&value| value <= MAX_AMOUNT)
            else {
                return false;
            };
            total = next;
            if fluid.as_ref().is_some_and(|(fluid, components)| {
                fluid != &tank.fluid || components != &tank.components
            }) {
                return false;
            }
            fluid = Some((tank.fluid, tank.components));
        }
    }
    true
}

/// A single carried tank retains its exact fluid and settings but gains the
/// destination tier's upgrade slots, just like a carried column.
pub(crate) fn retier_portable(data: &Compound, target: &str) -> Option<Compound> {
    let mut tank = Tank::read(&fastnbt::to_bytes(data).ok()?)?;
    if columns::grouped(&tank.data) || linked_marker_shell(&tank.data) {
        return None;
    }
    tank.retier(tier(target)?)?;
    fastnbt::from_bytes(&tank.encode()?).ok()
}

/// The carried column owns one fluid volume. When its tier changes, restore
/// the target tier's slot count and partition that same volume into its cells.
pub(crate) fn retier_group(data: &[Compound], target: &str) -> Option<Vec<Compound>> {
    let tier = tier(target)?;
    let mut tanks = data
        .iter()
        .map(|cell| Tank::read(&fastnbt::to_bytes(cell).ok()?))
        .collect::<Option<Vec<_>>>()?;
    let amount = tanks.iter().try_fold(0u32, |amount, tank| {
        amount
            .checked_add(tank.amount)
            .filter(|&sum| sum <= MAX_AMOUNT)
    })?;
    let (fluid, components) = tanks
        .iter()
        .find(|tank| tank.amount != 0)
        .map_or_else(Default::default, |tank| {
            (tank.fluid.clone(), tank.components.clone())
        });
    if tanks
        .iter()
        .any(|tank| tank.amount != 0 && (tank.fluid != fluid || tank.components != components))
    {
        return None;
    }
    let per_cell = effective_capacity(tier, 1, &tanks.first()?.data);
    let rises = !fluid.is_empty() && columns::rises(&fluid);
    if rises {
        tanks.reverse();
    }
    let previous: Vec<_> = tanks.iter().map(|tank| tank.amount).collect();
    let portions = partitions(amount, per_cell, &previous)?;
    let mut result = tanks
        .into_iter()
        .zip(portions)
        .map(|(mut tank, portion)| {
            tank.retier(tier)?;
            tank.fluid.clone_from(&fluid);
            tank.components.clone_from(&components);
            tank.amount = portion;
            fastnbt::from_bytes(&tank.encode()?).ok()
        })
        .collect::<Option<Vec<Compound>>>()?;
    if rises {
        result.reverse();
    }
    Some(result)
}

fn read_snapshot(saved: &EntitySnapshot) -> Option<Tank> {
    let actual = tier_at(saved.state)?;
    let tank = Tank::read(&saved.nbt)?;
    if actual.id != tank.tier.id || packing::is_packed_bytes(&saved.nbt) {
        return None;
    }
    Some(tank)
}

pub(crate) fn canonical(world: World<'_>, pos: Pos) -> Option<(Pos, EntitySnapshot, Compound)> {
    let (pos, saved, tank) = columns::Column::load(world, pos)?.into_root();
    Some((pos, saved, tank.data))
}

pub(crate) fn set_tier_visibility(world: World<'_>, pos: Pos, visible: bool) -> Option<bool> {
    columns::set_tier_visibility(world, pos, visible)
}

fn targets(world: World<'_>, pos: Pos, saved: EntitySnapshot) -> Vec<columns::Column> {
    if is_state(saved.state) {
        return columns::Column::load(world, pos).into_iter().collect();
    }
    let Some((root, root_saved)) = storage_io::root(world, pos, saved.state) else {
        return Vec::new();
    };
    let mut distinct = std::collections::HashSet::new();
    controller::network(world, root, &root_saved.nbt)
        .into_iter()
        .filter_map(|pos| columns::Column::load(world, pos))
        .filter(|column| distinct.insert(column.root().0))
        .collect()
}

pub(crate) fn comparator(world: World<'_>, pos: Pos, state: u32) -> u8 {
    if !is_state(state) {
        return 0;
    }
    columns::Column::load(world, pos)
        .and_then(|column| {
            column
                .total()
                .map(|(_, amount, capacity)| (amount, capacity))
        })
        .or_else(|| {
            let cell = world.entity_snapshot(pos)?;
            let bytes = crate::linked_storage::fluid_contents(world, pos, &cell.nbt)?;
            let tank = Tank::read_bank(&bytes)?;
            Some((tank.amount, tank.capacity(1)))
        })
        .map_or(0, |(amount, capacity)| {
            crate::release_comparators::controller_signal(amount, capacity)
        })
}

fn bucket_fluid(registry: FluidRegistration, bucket: &str) -> Option<String> {
    match bucket {
        "minecraft:water_bucket" => Some("minecraft:water".into()),
        "minecraft:lava_bucket" => Some("minecraft:lava".into()),
        _ => registry.by_bucket(bucket).map(|pair| pair.source),
    }
}

fn filled_bucket(registry: FluidRegistration, fluid: &str) -> Option<String> {
    match fluid {
        "minecraft:water" => Some("minecraft:water_bucket".into()),
        "minecraft:lava" => Some("minecraft:lava_bucket".into()),
        _ => registry.by_fluid(fluid).map(|pair| pair.bucket),
    }
}

pub(crate) fn fluid_filter_icon(fluid: &str) -> Option<Vec<u8>> {
    let bucket = fluid_world::require_registration()
        .ok()
        .and_then(|registry| filled_bucket(registry, fluid));
    // The stock menu can project an item but not a fluid sprite. Keep the
    // resource identity in the tooltip, including fluids without a bucket.
    crate::pages::control_stack(bucket.as_deref().unwrap_or("minecraft:glass_bottle"), fluid)
}

fn stack(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ]))
    .ok()
}

pub(crate) fn accepts_upgrade(item: &Compound) -> bool {
    filters::item_id(item).is_some_and(|id| {
        voiding::label(id).is_some()
            || magnets::label(id).is_some()
            || id == crate::xp_pump::ID
            || stack_boost(item).is_some()
    })
}

// The default block action runs only for the main hand. Leaving the gesture
// unconsumed lets a following use-item packet pour a bucket into the world.
fn default_action(event: &UseBlock<'_>) -> BlockUseResult {
    if event.main_hand {
        BlockUseResult::TryEmptyHand
    } else {
        BlockUseResult::Consume
    }
}

pub(crate) fn controller_tier(
    event: &UseBlock<'_>,
    pos: Pos,
    before: &[u8],
    held: &Compound,
) -> Option<crate::tiers::Attempt> {
    let cell = event.world.entity_snapshot(pos)?;
    if crate::linked_storage::is_fluid_endpoint(&cell.nbt) {
        return crate::linked_storage::tier_tank(event, pos, &cell, before, held);
    }
    columns::upgrade_at(event, pos, before, held, true)
}

pub(crate) fn link_profile(id: &str) -> Option<&'static str> {
    tier(id).map(|tier| tier.id)
}

pub(crate) fn link_name(id: &str) -> Option<&'static str> {
    tier(id).map(|tier| tier.name)
}

pub(crate) fn link_state_profile(state: u32) -> Option<&'static str> {
    tier_at(state).map(|tier| tier.id)
}

pub(crate) fn is_link_bucket(id: &str) -> bool {
    id == EMPTY_BUCKET
        || fluid_world::require_registration()
            .ok()
            .is_some_and(|r| bucket_fluid(r, id).is_some())
}

// The canonical shelf holds the paid upgrade. Ground entities, player XP and
// equipment each settle through their own existing host transfer.
pub(crate) fn linked_upgrade(item: &Compound) -> bool {
    filters::item_id(item).is_some_and(|id| {
        voiding::label(id).is_some() || magnets::label(id).is_some() || id == crate::xp_pump::ID
    }) || stack_boost(item).is_some()
}

fn linked_supported_now(item: &Compound) -> bool {
    linked_upgrade(item)
        && (filters::item_id(item) != Some(crate::xp_pump::ID)
            || crate::xp_pump::linked_available())
}

fn install_one(tank: &mut Tank, item: &Compound) -> Option<bool> {
    let mut upgrades =
        stack_upgrades::read_slots(&tank.data, usize::from(tank.tier.slots(&tank.data)))?;
    if crate::upgrade_limits::remaining("tank", item, &upgrades) == 0 {
        return Some(false);
    }
    let Some(slot) = upgrades.iter_mut().find(|slot| slot.is_none()) else {
        return Some(false);
    };
    let mut paid = item.clone();
    paid.insert("count".into(), Value::Int(1));
    *slot = Some(paid);
    stack_upgrades::write_slots(&mut tank.data, upgrades);
    Some(true)
}

pub(crate) fn install_linked(data: &[u8], item: &Compound) -> Option<Vec<u8>> {
    let mut tank = Tank::read_bank(data)?;
    if !linked_supported_now(item)
        || !install_one(&mut tank, item)?
        || (stack_boost(item).is_some() && tank.amount > tank.capacity(1))
    {
        return None;
    }
    tank.encode()
}

/// Adopt fluid, supported paid upgrades and queues from the standalone primary. A secondary must be
/// empty, and neither path strands installed upgrades on a marker-only shell.
pub(crate) fn valid_bank_height(raw: &[u8], height: u8) -> bool {
    Tank::read_bank(raw).is_some_and(|t| t.bank_height.unwrap_or(1) == usize::from(height))
}

pub(crate) struct LinkColumn {
    pub data: Vec<u8>,
    pub cells: Vec<(Pos, EntitySnapshot)>,
}

pub(crate) fn link_column(world: World<'_>, pos: Pos, secondary: bool) -> Option<LinkColumn> {
    columns::Column::load(world, pos)?.quote_link(world, secondary)
}

pub(crate) fn linkable(
    world: World<'_>,
    pos: Pos,
    cell: &EntitySnapshot,
    secondary: bool,
) -> Option<Vec<u8>> {
    let tank = read_snapshot(cell)?;
    if !single_linkable(&tank, secondary)?
        || crate::MENU.get().is_some_and(|menu| {
            API.get().is_some_and(|api| {
                api.menus
                    .is_open(world, *menu, view(pos, cell, &tank).menu_id())
            })
        })
    {
        return None;
    }
    tank.encode()
}

fn single_linkable(tank: &Tank, secondary: bool) -> Option<bool> {
    Some(
        !columns::grouped(&tank.data)
            && (!secondary || tank.amount == 0)
            && admits_link_contents(tank, !secondary)?,
    )
}

fn admits_link_contents(tank: &Tank, may_own: bool) -> Option<bool> {
    let queue = queue::read(&tank.data)?;
    let upgrades =
        stack_upgrades::movable_slots(&tank.data, usize::from(tank.tier.slots(&tank.data)))?;
    Some(
        upgrades
            .iter()
            .flatten()
            .all(|item| may_own && linked_supported_now(item))
            && (may_own || queue.iter().all(Option::is_none)),
    )
}

pub(crate) fn carried_linkable(shell: &Compound, secondary: bool) -> Option<Vec<u8>> {
    let tank = Tank::read(&fastnbt::to_bytes(shell).ok()?)?;
    (single_linkable(&tank, secondary)? && tank.amount <= tank.capacity(1)).then_some(())?;
    tank.encode()
}

/// Use the same partition and upgrade admission as a placed column; a packed
/// item has no live menu, chunk, or block-entity incarnation to consult.
pub(crate) fn carried_column_linkable(shells: &[Compound], secondary: bool) -> Option<Vec<u8>> {
    columns::carried_link_contents(shells, secondary)
}

/// Compute the complete successor of an existing paid segment without writing
/// another block. Preserve the facing and tier presentation of this shell.
pub(crate) fn split_segment_form(
    state: u32,
    shell: &mut Compound,
    index: usize,
    height: usize,
) -> Option<u32> {
    if index >= height {
        return None;
    }
    let joints = i8::from(index > 0) | (i8::from(index + 1 < height) << 1);
    if joints == 0 {
        columns::forget(shell);
    } else {
        shell.insert("tankJoints".into(), Value::Byte(joints));
    }
    let api = API.get()?;
    let current = api.content.describe_state(state)?;
    let facing = current
        .split(['[', ']', ','])
        .find_map(|p| p.strip_prefix("facing="))?;
    let hidden = if current
        .split(['[', ']', ','])
        .any(|p| p == "show_tier=false")
    {
        ",show_tier=false"
    } else {
        ""
    };
    let form = match (index, height) {
        (_, 1) => "",
        (0, _) => ",form=bottom",
        (i, h) if i + 1 == h => ",form=top",
        _ => ",form=middle",
    };
    api.content.state(&format!(
        "{}[facing={facing}{form}{hidden}]",
        tier_at(state)?.id
    ))
}

/// The admitted primary's items have moved to the bank in the same decision.
pub(crate) fn clear_admitted_contents(shell: &mut Compound) {
    shell.remove(queue::KEY);
    stack_upgrades::clear_installed(shell);
}

pub(crate) fn linked_primary_changed(world: World<'_>, pos: Pos, raw: &[u8]) {
    let tank = Tank::read_bank(raw);
    let owned = tank.as_ref().map(|tank| &tank.data);
    crate::xp_pump::linked_changed(world, pos, owned);
    magnets::linked_changed(world, pos, owned);
    let pending = owned
        .and_then(queue::read)
        .is_some_and(|slots| slots[0].is_some() || slots[1].is_some());
    queue::schedule_root(world, pos, pending.then_some(pos));
}

pub(crate) fn carried_member_shell(state: u32, saved: &[u8]) -> Option<Vec<u8>> {
    let id = tier_at(state)?.id;
    portable(state, &stack(id)?, saved)
}

pub(crate) fn standalone_transfer_data(cell: &EntitySnapshot) -> Option<Vec<u8>> {
    let tank = read_snapshot(cell)?;
    (!columns::grouped(&tank.data)).then(|| cell.nbt.clone())
}

pub(crate) struct TankExchange {
    pub carried: Vec<u8>,
    pub target: Vec<u8>,
    pub fluid: String,
}

/// Two ordinary storage handlers, one fluid identity and at most a bucket.
/// Grouped block hosts are admitted separately; neither image is modified until
/// the caller settles both with the triggering physical item.
pub(crate) fn move_between(
    carried: &[u8],
    target: &[u8],
    dispense: bool,
    target_bank: bool,
) -> Option<TankExchange> {
    let mut hand = Tank::read_bank(carried)?;
    let mut block = Tank::decode(target, target_bank)?;
    let hand_capacity = hand.capacity(1);
    let block_capacity = block.capacity(1);
    let fluid = if dispense {
        move_fluid(&mut hand, &mut block, block_capacity)?
    } else {
        move_fluid(&mut block, &mut hand, hand_capacity)?
    };
    Some(TankExchange {
        carried: hand.encode()?,
        target: block.encode()?,
        fluid,
    })
}

/// The shared bank is the carried item, not another copy of its fluid.
pub(crate) fn move_bank_column(
    world: World<'_>,
    pos: Pos,
    clicked: &EntitySnapshot,
    data: &[u8],
    dispense: bool,
) -> Option<(Vec<u8>, PumpMove, String)> {
    let column = columns::Column::load(world, pos)?;
    if column.len() < 2 || !column.fully_loaded() {
        return None;
    }
    let mut bank = Tank::read_bank(data)?;
    let (column_fluid, in_column, _) = column.total()?;
    let capacity = bank.capacity(1);
    let (fluid, components, requested) = if dispense {
        (
            bank.fluid.clone(),
            bank.components.clone(),
            bank.amount.min(BUCKET),
        )
    } else {
        let fluid = column_fluid.to_owned();
        let components = column.components()?.clone();
        let accepted =
            bank.exchange_resource(&fluid, &components, in_column.min(BUCKET), true, capacity);
        (fluid, components, accepted)
    };
    if requested == 0 {
        return None;
    }
    let (moved, edits) = column.exchange_resource(&fluid, &components, requested, dispense)?;
    if moved == 0
        || if dispense {
            bank.exchange_resource(&fluid, &components, moved, false, capacity) != moved
        } else {
            moved != requested
        }
        || !edits.iter().any(|(site, saved, _)| {
            *site == pos
                && saved.state == clicked.state
                && saved.incarnation == clicked.incarnation
                && saved.nbt == clicked.nbt
        })
    {
        return None;
    }
    Some((bank.encode()?, PumpMove(edits), fluid))
}

fn move_fluid(from: &mut Tank, to: &mut Tank, capacity: u32) -> Option<String> {
    let (fluid, components) = (from.fluid.clone(), from.components.clone());
    let moved = to.exchange_resource(&fluid, &components, from.amount.min(BUCKET), true, capacity);
    (moved != 0
        && from.exchange_resource(&fluid, &components, moved, false, from.capacity(1)) == moved)
        .then_some(fluid)
}

pub(crate) struct LinkedFluidTransfer {
    pub data: Vec<u8>,
    pub item: Vec<u8>,
    pub fluid: String,
    pub insert: bool,
}

pub(crate) fn linked_bucket(data: &[u8], hand: &Compound) -> Option<LinkedFluidTransfer> {
    let mut tank = Tank::read_bank(data)?;
    let id = crate::filters::item_id(hand)?;
    let reg = fluid_world::require_registration().ok()?;
    let insert = id != EMPTY_BUCKET;
    let (fluid, next) = if insert {
        (bucket_fluid(reg, id)?, stack(EMPTY_BUCKET)?)
    } else {
        (
            tank.fluid.clone(),
            stack(&filled_bucket(reg, &tank.fluid)?)?,
        )
    };
    if tank.exchange(&fluid, BUCKET, insert) != BUCKET {
        return None;
    }
    Some(LinkedFluidTransfer {
        data: tank.encode()?,
        item: next,
        fluid,
        insert,
    })
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    if let Some(result) = crate::linked_storage::use_tank(event) {
        return Some(result);
    }
    if let Some(result) = held::transfer(event) {
        return Some(result);
    }
    tier_at(event.state)?;
    if !event.with_item {
        let entity = event.player?;
        let player = entity.as_player()?;
        let held = entity
            .player_selected_slot()
            .and_then(|slot| entity.player_inventory_stack(slot));
        if held.is_some() || !filter_menu::open_from_tank(event.world, &player, event.position) {
            let _ = menu::open(event.world, &player, event.position);
        }
        return Some(BlockUseResult::Consume);
    }
    let Some(before) = event.stack.read() else {
        return Some(default_action(event));
    };
    let held = decode_stack(&before)?;
    let Value::String(id) = held.get("id")? else {
        return None;
    };
    if tier(id).is_some() {
        return Some(BlockUseResult::Pass);
    }
    let Some((old, mut tank)) = snapshot(event.world, event.position) else {
        if crate::tiers::upgrade_path(id).is_some()
            && event
                .world
                .entity_snapshot(event.position)
                .is_some_and(|cell| {
                    cell.state == event.state
                        && packing::is_packed_bytes(&cell.nbt)
                        && tier_at(cell.state)
                            .is_some_and(|tier| upgraded_state(id, tier, cell.state).is_some())
                })
        {
            crate::tiers::feedback(event, "Unpack the storage before upgrading its tier");
            return Some(BlockUseResult::Fail);
        }
        return Some(default_action(event));
    };
    if old.state != event.state {
        return Some(BlockUseResult::Consume);
    }
    if let Some(result) = crate::group_packing::seal(event, &old) {
        return Some(result);
    }
    if let Some(result) = packing::seal(event, &old, || {
        // Group drops still carry each segment's own partition.
        if columns::grouped(&tank.data) {
            return false;
        }
        stack(tank.tier.id)
            .and_then(|item| packing::wrap_item(&item))
            .and_then(|item| API.get()?.stacks.portable_block_entity(&item, &old.nbt))
            .is_some()
    }) {
        if result == BlockUseResult::Success {
            refresh_contents(event.world, event.position);
            crate::lock_visual::refresh(event.world, event.position);
            crate::tape_visual::refresh(event.world, event.position);
            crate::upgrade_visual::refresh(event.world, event.position);
        }
        return Some(result);
    }
    if let Some(result) = columns::upgrade(event, &before, &held) {
        return Some(result);
    }
    if let Some(result) = columns::buckets(event, &before, &held) {
        return Some(result);
    }
    if let Some(state) = upgraded_state(id, tank.tier, old.state) {
        return Some(upgrade_tier(event, &before, &held, &old, tank, state));
    }
    if accepts_upgrade(&held) {
        let actor = event.player?;
        if !actor.may_build()
            || !crate::within_storage_reach(&actor.as_player()?, event.position)
            || !matches!(
                (
                    event.creative,
                    moddedmc_api::mobs::require().ok()?.game_mode(actor)?
                ),
                (false, 0) | (true, 1)
            )
        {
            return Some(BlockUseResult::Consume);
        }
        let column = columns::Column::load(event.world, event.position)?;
        if stack_boost(&held).is_some() {
            if !column.fully_loaded() {
                return Some(BlockUseResult::Consume);
            }
            // A capacity purchase authorizes all actual segments, including the
            // one a player clicked rather than the lower primary of the column.
            let mut root = Tank::read(&column.root().1.nbt)?;
            if !install_one(&mut root, &held)? {
                return Some(BlockUseResult::Consume);
            }
            let Some(edits) = column.resized(root.data) else {
                return Some(BlockUseResult::Consume);
            };
            let slot = if event.main_hand {
                actor.player_selected_slot()?
            } else {
                40
            };
            let next = crate::tiers::paid_hand(&before, held, 1, event.creative)?;
            let paid = multi_entity_cas::require_player().ok()?.compare_player(
                event.world,
                actor,
                &[SlotEdit {
                    slot,
                    expected: &before,
                    replacement: &next,
                }],
                &columns::changes(&edits),
                None,
            );
            if paid {
                for (pos, ..) in edits {
                    refresh_contents(event.world, pos);
                    crate::upgrade_visual::refresh(event.world, pos);
                    crate::pages::schedule_refresh(event.world, pos);
                }
            }
            return Some(if paid {
                BlockUseResult::Success
            } else {
                BlockUseResult::Consume
            });
        }
        let (position, old, mut tank) = column.into_root();
        if !install_one(&mut tank, &held)? {
            return Some(default_action(event));
        }
        let Value::Int(count) = held.get("count")? else {
            return None;
        };
        if *count < 1 {
            return Some(BlockUseResult::Fail);
        }
        let next = if event.creative {
            before.clone()
        } else {
            crate::limited::remainder(&before, count - 1)?
        };
        let data = tank.encode()?;
        let applied = if event.creative {
            event.world.compare_entity(position, &old, &data)
        } else if position == event.position {
            event.compare_hand_block(&before, &next, &old, &data)
        } else {
            let player = event.player?;
            let slot = if event.main_hand {
                player.player_selected_slot()?
            } else {
                40
            };
            player_transactions::require().ok()?.compare(
                event.world,
                player,
                &[SlotEdit {
                    slot,
                    expected: &before,
                    replacement: &next,
                }],
                Some(BlockEntityEdit {
                    position,
                    expected: &old,
                    replacement: &data,
                }),
            )
        };
        if applied {
            magnets::changed(event.world, position);
            crate::xp_pump::changed(event.world, position);
            crate::upgrade_visual::refresh(event.world, position);
            crate::pages::schedule_refresh(event.world, position);
            return Some(BlockUseResult::Success);
        }
        return Some(BlockUseResult::Consume);
    }
    let registry = fluid_world::require_registration().ok()?;
    let insert = id != EMPTY_BUCKET;
    let (fluid, next) = if insert {
        let Some(fluid) = bucket_fluid(registry, id) else {
            return Some(default_action(event));
        };
        (fluid, stack(EMPTY_BUCKET)?)
    } else {
        let Some(bucket) = filled_bucket(registry, &tank.fluid) else {
            return Some(default_action(event));
        };
        (tank.fluid.clone(), stack(&bucket)?)
    };
    if tank.exchange(&fluid, BUCKET, insert) != BUCKET {
        return Some(default_action(event));
    }
    let data = tank.encode()?;
    let success = if event.creative {
        exchange_creative(event, &next, &old, &data).unwrap_or(false)
    } else {
        match held.get("count") {
            Some(Value::Int(1)) => event.compare_hand_block(&before, &next, &old, &data),
            Some(Value::Int(count)) if *count > 1 => {
                exchange_stacked_hand(event, &before, &next, &old, &data, *count - 1)
                    .unwrap_or(false)
            }
            _ => false,
        }
    };
    if success {
        event.world.update_comparator_output(event.position);
        refresh(event.world, event.position);
        bucket_effects(event, &fluid, insert);
        Some(BlockUseResult::Success)
    } else {
        Some(BlockUseResult::Consume)
    }
}

fn upgraded_state(item: &str, current: &Tier, state: u32) -> Option<u32> {
    let (source, target) = crate::tiers::upgrade_path(item)?;
    let name = current.id.strip_prefix("sophisticatedstorage:")?;
    if source != name.strip_suffix("_tank").unwrap_or("basic") {
        return None;
    }
    let target = tier(&format!("sophisticatedstorage:{target}_tank"))?;
    if target.defaults.capacity <= current.defaults.capacity {
        return None;
    }
    let content = API.get()?.content;
    let description = content.describe_state(state)?;
    let properties = description.strip_prefix(current.id)?;
    content.state(&format!("{}{properties}", target.id))
}

pub(crate) fn upgraded_tank_state(kit: &str, state: u32) -> Option<u32> {
    upgraded_state(kit, tier_at(state)?, state)
}

/// Change the canonical Tank inventory and its physical tier without ever
/// copying fluid, queued containers or installed upgrades into the shell.
pub(crate) struct LinkedTier {
    pub(crate) id: &'static str,
    pub(crate) cells: Vec<(u32, Vec<u8>)>,
    pub(crate) data: Vec<u8>,
}

/// Retier only the canonical linked Tank contents, independent of placement.
pub(crate) fn retier_linked_bank(
    profile: &str,
    canonical: &[u8],
    target: &str,
    height: usize,
) -> Option<Vec<u8>> {
    let mut tank = Tank::read_bank(canonical)?;
    if tank.tier.id != profile
        || tank.bank_height.unwrap_or(1) != height
        || columns::grouped(&tank.data)
    {
        return None;
    }
    let target = tier(target)?;
    if tank.amount > effective_capacity(target, height, &tank.data) {
        return None;
    }
    tank.retier(target)?;
    tank.encode()
}

pub(crate) fn linked_marker_shell(data: &Compound) -> bool {
    filters::compound(data, FLUID)
        .is_some_and(|fluid| fluid.contains_key("Group") || fluid.contains_key("Member"))
}

pub(crate) fn retier_linked_shell(shell: &mut Compound, profile: &str, target: &str) -> Option<()> {
    if filters::item_id(shell)? != profile || !linked_marker_shell(shell) {
        return None;
    }
    let target = tier(target)?;
    shell.insert("id".into(), Value::String(target.id.into()));
    shell.insert(
        UPGRADE_SLOTS.into(),
        Value::Byte(target.config().upgrade_slots as i8),
    );
    Some(())
}

pub(crate) fn linked_tier(
    cells: &[(Pos, EntitySnapshot)],
    profile: &str,
    canonical: &[u8],
    target_state: u32,
    kit: &str,
) -> Option<LinkedTier> {
    let height = cells.len();
    let current = tier(profile)?;
    let target = tier_at(target_state)?;
    let canonical = retier_linked_bank(profile, canonical, target.id, height)?;
    let replacements = cells
        .iter()
        .map(|(_, cell)| {
            let mut shell: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
            if tier_at(cell.state)?.id != profile
                || filters::item_id(&shell)? != profile
                || columns::grouped(&shell) != (height > 1)
                || packing::is_packed_bytes(&cell.nbt)
                || filters::compound(&shell, FLUID)?.len() != 2
                || stack_upgrades::has_installed(&shell)
                || queue::read(&shell)?.iter().any(Option::is_some)
            {
                return None;
            }
            let state = upgraded_state(kit, current, cell.state)?;
            retier_linked_shell(&mut shell, profile, target.id)?;
            Some((state, fastnbt::to_bytes(&shell).ok()?))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(LinkedTier {
        id: target.id,
        data: canonical,
        cells: replacements,
    })
}

fn upgrade_tier(
    event: &UseBlock<'_>,
    before: &[u8],
    held: &Compound,
    old: &EntitySnapshot,
    mut tank: Tank,
    state: u32,
) -> BlockUseResult {
    let upgrade = || {
        let Value::Int(count) = held.get("count")? else {
            return None;
        };
        if *count < 1 {
            return None;
        }
        let tier = tier_at(state)?;
        if tank.amount > effective_capacity(tier, 1, &tank.data) {
            return None;
        }
        tank.retier(tier)?;
        let data = tank.encode()?;
        Some(if event.creative {
            event
                .world
                .compare_replace_entity(event.position, old, state, Some(&data))
        } else {
            let next = crate::limited::remainder(before, count - 1)?;
            event.compare_hand_block_state(before, &next, old, state, &data)
        })
    };
    if upgrade() == Some(true) {
        event.world.update_comparator_output(event.position);
        refresh(event.world, event.position);
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

/// The native item's capacity uses exactly the enabled Stack Upgrade wrappers,
/// multiplied before truncation and capped at the release's signed-fluid limit.
fn stack_boost(item: &Compound) -> Option<f64> {
    stack_upgrades::factor(item).filter(|factor| *factor > 1.0)
}

fn effective_capacity(tier: &Tier, height: usize, data: &Compound) -> u32 {
    let factor = stack_upgrades::installed(data)
        .iter()
        .filter_map(|paid| {
            let Value::Compound(item) = paid else {
                return None;
            };
            let enabled = filters::compound(item, "components")
                .and_then(|c| filters::compound(c, "minecraft:custom_data"))
                .and_then(|c| c.get("sophisticatedcore:enabled"));
            matches!(enabled, None | Some(Value::Byte(1)))
                .then(|| stack_boost(item))
                .flatten()
        })
        .product::<f64>();
    (f64::from(tier.capacity(height)) * factor).min(f64::from(MAX_AMOUNT)) as u32
}

fn fits_upgrade_slots(data: &Compound, current: &Tier, target: &Tier) -> bool {
    stack_upgrades::read_slots(data, usize::from(current.slots(data))).is_some_and(|slots| {
        slots
            .into_iter()
            .skip(usize::from(target.config().upgrade_slots))
            .all(|slot| slot.is_none())
    })
}

fn bucket_effects(event: &UseBlock<'_>, fluid: &str, insert: bool) {
    fluid_effects(
        event.world,
        event.position,
        event.player.map(|player| player.id()),
        fluid,
        insert,
    );
}

pub(crate) fn fluid_effects(
    world: World<'_>,
    pos: Pos,
    actor: Option<i32>,
    fluid: &str,
    insert: bool,
) {
    let Ok(effects) = effects::require() else {
        return;
    };
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    let sound = match (fluid, insert) {
        ("minecraft:water", true) => Some("minecraft:item.bucket.empty"),
        ("minecraft:water", false) => Some("minecraft:item.bucket.fill"),
        ("minecraft:lava", true) => Some("minecraft:item.bucket.empty_lava"),
        ("minecraft:lava", false) => Some("minecraft:item.bucket.fill_lava"),
        _ => None,
    };
    if let Some(sound) = sound {
        effects.play_sound(world, center, sound, abi::SOUND_BLOCKS, 1.0, 1.0);
    }
    let game_event = if insert {
        "minecraft:fluid_place"
    } else {
        "minecraft:fluid_pickup"
    };
    effects.emit_game_event(world, game_event, center, actor);
}

fn exchange_stacked_hand(
    event: &UseBlock<'_>,
    before: &[u8],
    next: &[u8],
    old: &EntitySnapshot,
    data: &[u8],
    remaining: i32,
) -> Option<bool> {
    let player = event.player?;
    let hand = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let held = crate::limited::remainder(before, remaining)?;
    let hand_edit = SlotEdit {
        slot: hand,
        expected: before,
        replacement: &held,
    };
    let block = BlockEntityEdit {
        position: event.position,
        expected: old,
        replacement: data,
    };
    let transactions = player_transactions::require().ok()?;
    let item = decode_stack(next)?;
    let max_count = API.get()?.stacks.info(next)?.max_count;
    let match_in = |slot| {
        if slot == hand {
            return None;
        }
        let before = player.player_inventory_stack(slot)?;
        let existing = decode_stack(&before)?;
        let count = matching_bucket(&item, existing)?;
        if count.cast_unsigned() >= max_count {
            return None;
        }
        let after = crate::limited::remainder(&before, count + 1)?;
        Some((slot, before, after))
    };
    let output = [player.player_selected_slot()?, 40]
        .into_iter()
        .chain(0..36)
        .find_map(match_in)
        .or_else(|| {
            (0..36)
                .filter(|&slot| slot != hand)
                .find(|&slot| player.player_inventory_stack(slot).is_none())
                .map(|slot| (slot, Vec::new(), next.to_vec()))
        });
    Some(if let Some((slot, expected, replacement)) = output {
        transactions.compare(
            event.world,
            player,
            &[
                hand_edit,
                SlotEdit {
                    slot,
                    expected: &expected,
                    replacement: &replacement,
                },
            ],
            Some(block),
        )
    } else {
        transactions.compare_block_drop(event.world, player, hand_edit, block, next)
    })
}

fn matching_bucket(item: &Compound, mut existing: Compound) -> Option<i32> {
    let Some(Value::Int(count)) = existing.insert("count".into(), Value::Int(1)) else {
        return None;
    };
    (count > 0 && *item == existing).then_some(count)
}

fn exchange_creative(
    event: &UseBlock<'_>,
    next: &[u8],
    old: &EntitySnapshot,
    data: &[u8],
) -> Option<bool> {
    let player = event.player?;
    let item = decode_stack(next)?;
    let mut empty = None;
    for slot in 0..36 {
        match player.player_inventory_stack(slot) {
            Some(bytes) => {
                let existing = decode_stack(&bytes)?;
                if matching_bucket(&item, existing).is_some() {
                    return Some(event.world.compare_entity(event.position, old, data));
                }
            }
            None => {
                empty.get_or_insert(slot);
            }
        }
    }
    Some(if let Some(slot) = empty {
        player_transactions::require().ok()?.compare(
            event.world,
            player,
            &[SlotEdit {
                slot,
                expected: &[],
                replacement: next,
            }],
            Some(BlockEntityEdit {
                position: event.position,
                expected: old,
                replacement: data,
            }),
        )
    } else {
        event.world.compare_entity(event.position, old, data)
    })
}

fn observed_stock_column(
    world: World<'_>,
    request: &fluid_handlers::StockRequest<'_>,
) -> Result<Option<columns::Column>, ()> {
    if !is_state(request.state) || crate::linked_storage::is_fluid_endpoint(request.saved) {
        return Ok(None);
    }
    columns::Column::load(world, request.position)
        .filter(|column| column.is_stock_snapshot(request))
        .map(Some)
        .ok_or(())
}

impl fluid_handlers::ExactFluidStock for TankFluidPlan {
    fn read(
        world: World<'_>,
        request: fluid_handlers::StockRequest<'_>,
    ) -> fluid_handlers::StockObservation {
        use fluid_handlers::StockObservation;
        let column = match observed_stock_column(world, &request) {
            Ok(Some(column)) => column,
            Ok(None) => return StockObservation::Unsupported,
            Err(()) => return StockObservation::Refused,
        };
        let observed = (|| {
            let components: Compound = if request.components.is_empty() {
                Compound::new()
            } else {
                fastnbt::from_bytes(request.components).ok()?
            };
            let (fluid, amount, capacity) = column.total()?;
            if amount > capacity {
                return None;
            }
            let matches = fluid == request.fluid
                && column
                    .components()
                    .is_some_and(|exact| *exact == components);
            Some(StockObservation::Loaded {
                bank: column.root().0,
                amount: if matches { amount } else { 0 },
            })
        })();
        observed.unwrap_or(StockObservation::Refused)
    }
}

impl fluid_handlers::ExactFluidStockVariants for TankFluidPlan {
    fn variants(
        world: World<'_>,
        request: fluid_handlers::StockRequest<'_>,
    ) -> fluid_handlers::StockVariantsObservation {
        use fluid_handlers::StockVariantsObservation;
        let column = match observed_stock_column(world, &request) {
            Ok(Some(column)) => column,
            Ok(None) => return StockVariantsObservation::Unsupported,
            Err(()) => return StockVariantsObservation::Refused,
        };
        let observed = (|| {
            let (id, stored, capacity) = column.total()?;
            if stored > capacity {
                return None;
            }
            let amount = if id == request.fluid { stored } else { 0 };
            let fluid = if amount == 0 {
                None
            } else {
                let patch = column.components()?;
                let components = if patch.is_empty() {
                    Vec::new()
                } else {
                    fastnbt::to_bytes(patch).ok()?
                };
                Some(item_fluid::Fluid {
                    id: id.to_owned(),
                    components,
                })
            };
            Some(StockVariantsObservation::Loaded {
                bank: column.root().0,
                tanks: vec![item_fluid::Tank {
                    fluid,
                    amount,
                    capacity,
                }],
            })
        })();
        observed.unwrap_or(StockVariantsObservation::Refused)
    }
}

fn visit_provider_tanks(
    world: World<'_>,
    pos: Pos,
    saved: EntitySnapshot,
    mut visit: impl FnMut(&str, Option<&Compound>, u32, u32) -> Option<()>,
) -> Option<()> {
    let tanks = targets(world, pos, saved);
    for column in &tanks {
        if let Some((fluid, amount, capacity)) = column.total() {
            visit(
                fluid,
                column.components().filter(|patch| !patch.is_empty()),
                amount,
                capacity,
            )?;
        }
    }
    (!tanks.is_empty()).then_some(())
}

unsafe extern "C" fn query(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    context: *mut c_void,
    visit: fluid_handlers::TankVisit,
) -> bool {
    std::panic::catch_unwind(|| {
        if face >= 6 {
            return false;
        }
        // SAFETY: the world and visitor are borrowed for this synchronous query.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                visit_provider_tanks(
                    world,
                    pos,
                    world.entity_snapshot(pos)?,
                    |id, components, amount, capacity| {
                        // Never advertise a component-bearing fluid through the ID-only API.
                        if components.is_none() {
                            visit(context, abi::Str::from(id), amount, capacity);
                        }
                        Some(())
                    },
                )
            })
        }
        .flatten()
        .is_some()
    })
    .unwrap_or(false)
}

fn live_linked_provider(
    world: World<'_>,
    pos: Pos,
    saved: &EntitySnapshot,
) -> Option<(crate::linked_storage::FluidView, Tank)> {
    if !is_state(saved.state) || packing::is_packed_bytes(&saved.nbt) {
        return None;
    }
    let view = crate::linked_storage::FluidView::load(world, pos, &saved.nbt)?;
    let tank = Tank::read_bank(view.data())?;
    (tank.amount <= tank.capacity(1)).then_some((view, tank))
}

unsafe extern "C" fn query_resources(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    context: *mut c_void,
    visit: item_fluid::Visit,
) -> bool {
    std::panic::catch_unwind(|| {
        if face >= 6 {
            return false;
        }
        // SAFETY: the world, visitor and each encoded patch are borrowed only for this visit.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let publish = |id: &str, components: Option<&Compound>, amount, capacity| {
                    let data = match components {
                        Some(patch) => fastnbt::to_bytes(patch).ok()?,
                        None => Vec::new(),
                    };
                    visit(
                        context,
                        abi::Str::from(id),
                        abi::Str::new(&data),
                        amount,
                        capacity,
                    );
                    Some(())
                };
                let saved = world.entity_snapshot(pos)?;
                if is_state(saved.state) && crate::linked_storage::is_fluid_endpoint(&saved.nbt) {
                    let (view, tank) = live_linked_provider(world, pos, &saved)?;
                    view.provider_guards(world, pos, &saved)?;
                    publish(
                        &tank.fluid,
                        (!tank.components.is_empty()).then_some(&tank.components),
                        tank.amount,
                        tank.capacity(1),
                    )
                } else {
                    visit_provider_tanks(world, pos, saved, publish)
                }
            })
        }
        .flatten()
        .is_some()
    })
    .unwrap_or(false)
}
unsafe extern "C" fn transfer(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    fluid: abi::Str,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    std::panic::catch_unwind(|| {
        if face >= 6 || fluid.len == 0 || fluid.len > 1024 {
            return 0;
        }
        // SAFETY: the provider borrows the ID for the duration of this transfer.
        let fluid = unsafe { fluid.str() };
        if !valid_fluid(fluid)
            || fluid_world::require_registry()
                .ok()
                .and_then(|registry| registry.registry_id(fluid))
                .is_none()
        {
            return 0;
        }
        // SAFETY: the provider borrows the live world for this synchronous call.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                transfer_to_targets(world, pos, fluid, amount, insert, simulate).unwrap_or(0)
            })
        }
        .unwrap_or(0)
    })
    .unwrap_or(0)
}

fn transfer_to_targets(
    world: World<'_>,
    pos: Pos,
    fluid: &str,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> Option<u32> {
    let saved = world.entity_snapshot(pos)?;
    let port = storage_io::kind(saved.state);
    if insert && port == Some(storage_io::OUTPUT) || !insert && port == Some(storage_io::INPUT) {
        return None;
    }
    let (moved, changes) = plan_transfer_to_columns(
        targets(world, pos, saved),
        (fluid, &Compound::new()),
        amount,
        insert,
    );
    if moved == 0 || simulate {
        return Some(moved);
    }
    if !columns::commit(world, &changes) {
        return None;
    }
    for (pos, _, _) in changes {
        world.update_comparator_output(pos);
        refresh(world, pos);
    }
    Some(moved)
}

fn plan_transfer_to_columns(
    mut tanks: Vec<columns::Column>,
    (fluid, components): (&str, &Compound),
    amount: u32,
    insert: bool,
) -> (u32, Vec<columns::Change>) {
    if insert {
        // Fill matching tanks before empty tanks while preserving the network order.
        tanks.sort_by_key(|column| column.total().is_none_or(|(_, amount, _)| amount == 0));
    }
    let mut moved = 0;
    let mut changes = Vec::new();
    for column in tanks {
        let Some((present, stored, _)) = column.total() else {
            continue;
        };
        if (stored != 0 && present != fluid) || (stored == 0 && !insert) {
            continue;
        }
        if changes.len() + column.len() > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS {
            break;
        }
        let Some((accepted, edits)) =
            column.exchange_resource(fluid, components, amount - moved, insert)
        else {
            continue;
        };
        if accepted == 0 {
            continue;
        }
        changes.extend(edits);
        moved += accepted;
        if moved == amount || changes.len() == abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS {
            break;
        }
    }
    (moved, changes)
}

fn settle_live_tank(
    world: World<'_>,
    offer: fluid_handlers::LivePlanRequest<'_>,
    retain_only: bool,
    submit: impl FnOnce(
        u32,
        &[multi_entity_cas::Participant<'_>],
        Option<moddedmc_api::block_output::ArchiveEdit<'_>>,
    ) -> bool,
) -> Option<()> {
    let fluid_handlers::LivePlanRequest {
        position,
        expected,
        fluid,
        components,
        amount,
        insert,
        simulate,
        ..
    } = offer;
    if amount == 0
        || !valid_fluid(fluid)
        || packing::is_packed_bytes(&expected.nbt)
        || (retain_only && !insert)
    {
        return None;
    }
    let components = if components.is_empty() {
        Compound::new()
    } else {
        fastnbt::from_bytes(components).ok()?
    };
    if crate::linked_storage::is_fluid_endpoint(&expected.nbt) {
        if retain_only {
            // An archive-backed Tank is a distinct owner transaction.
            return None;
        }
        let (mut view, mut tank) = live_linked_provider(world, position, expected)?;
        let guards = view.provider_guards(world, position, expected)?;
        let moved = tank.exchange_resource(fluid, &components, amount, insert, tank.capacity(1));
        if moved == 0 || (!simulate && moved != amount) {
            return None;
        }
        let after = view.stage(tank.encode()?)?;
        let cells: Vec<_> = guards
            .iter()
            .map(|(site, guard)| multi_entity_cas::Participant {
                position: *site,
                expected: guard,
                replacement: &guard.nbt,
            })
            .collect();
        if submit(moved, &cells, Some(view.edit(&after))) && !simulate {
            view.refresh(world);
        }
        return Some(());
    }

    let column = columns::Column::load(world, position)?;
    if !column.fully_loaded() {
        return None;
    }
    let (moved, changes) = if retain_only {
        column.retain_resource(fluid, &components, amount)?
    } else {
        column.exchange_resource(fluid, &components, amount, insert)?
    };
    if moved == 0
        || (!simulate && moved != amount)
        || !changes.iter().any(|(site, saved, _)| {
            *site == position
                && saved.state == expected.state
                && saved.incarnation == expected.incarnation
                && saved.nbt == expected.nbt
        })
    {
        return None;
    }
    let cells: Vec<_> = changes
        .iter()
        .map(|(site, saved, after)| multi_entity_cas::Participant {
            position: *site,
            expected: saved,
            replacement: after,
        })
        .collect();
    if submit(moved, &cells, None) && !simulate {
        for (site, _, _) in changes {
            refresh_contents(world, site);
            crate::pages::schedule_refresh(world, site);
        }
    }
    Some(())
}

struct TankFluidPlan;

impl fluid_handlers::LiveExactFluidPlan for TankFluidPlan {
    fn plan(
        world: World<'_>,
        offer: fluid_handlers::LivePlanRequest<'_>,
        decision: fluid_handlers::LiveFluidDecision<'_>,
    ) {
        // TankBlockEntity.getExternalFluidHandler uses the live primary
        // regardless of the queried face. The SDK validates that face.
        let _ = settle_live_tank(world, offer, false, |moved, cells, archive| {
            decision.submit(moved, cells, archive)
        });
    }
}

struct TankRetainedPlan;

impl fluid_handlers::LiveExactFluidPlan for TankRetainedPlan {
    fn plan(
        world: World<'_>,
        offer: fluid_handlers::LivePlanRequest<'_>,
        decision: fluid_handlers::LiveFluidDecision<'_>,
    ) {
        let _ = settle_live_tank(world, offer, true, |moved, cells, archive| {
            if archive.is_some() {
                return false;
            }
            decision.submit(moved, cells, None)
        });
    }
}

impl fluid_handlers::ExactFluidPlan for TankFluidPlan {
    fn exchange(request: fluid_handlers::PlanRequest<'_>) -> Option<(u32, Vec<u8>)> {
        if !valid_fluid(request.fluid) || packing::is_packed_bytes(request.saved) {
            return None;
        }
        let mut tank = Tank::read(request.saved)?;
        if columns::grouped(&tank.data) || tier_at(request.state)?.id != tank.tier.id {
            return None;
        }
        let components = if request.components.is_empty() {
            Compound::new()
        } else {
            fastnbt::from_bytes(request.components).ok()?
        };
        let moved = tank.exchange_resource(
            request.fluid,
            &components,
            request.amount,
            request.insert,
            tank.capacity(1),
        );
        Some((moved, tank.encode()?))
    }
}

pub(crate) fn portable(state: u32, item: &[u8], saved: &[u8]) -> Option<Vec<u8>> {
    if crate::linked_storage::is_fluid_endpoint(saved) {
        let shell: Compound = fastnbt::from_bytes(saved).ok()?;
        if crate::filters::item_id(&shell)? != tier_at(state)?.id {
            return None;
        }
        return API.get()?.stacks.portable_block_entity(item, saved);
    }
    let mut tank = Tank::read(saved)?;
    if tier_at(state)?.id != tank.tier.id {
        return None;
    }
    let packed = packing::is_packed_bytes(saved);
    if tank.amount == 0
        && !packed
        && !stack_upgrades::has_installed(&tank.data)
        && !tank.data.contains_key(queue::KEY)
        && !crate::locking::preserves_settings(&tank.data)
        && tank.tier.slots(&tank.data) <= tank.tier.config().upgrade_slots
    {
        return None;
    }
    columns::forget(&mut tank.data);
    let data = tank.encode()?;
    let stacks = API.get()?.stacks;
    if packed {
        stacks.portable_block_entity(&packing::wrap_item(item)?, &packing::unpack(&data)?)
    } else {
        stacks.portable_block_entity(item, &data)
    }
}

pub(crate) fn packed_upgrade_drops(id: &str, cells: &[Compound]) -> Option<Vec<Vec<u8>>> {
    let tier = tier(id)?;
    let mut drops = Vec::new();
    for cell in cells {
        for upgrade in stack_upgrades::read_slots(cell, usize::from(tier.slots(cell)))?
            .into_iter()
            .flatten()
        {
            drops.push(fastnbt::to_bytes(&upgrade).ok()?);
        }
    }
    for cell in cells {
        for item in queue::read(cell)?.into_iter().flatten() {
            drops.push(fastnbt::to_bytes(&item).ok()?);
        }
    }
    Some(drops)
}

/// A standalone tank also packs when its item queue would otherwise be ejected.
pub(crate) fn automatic_single_drops(
    state: u32,
    saved: &[u8],
    creative: bool,
    drop_items: bool,
) -> Option<Option<Vec<Vec<u8>>>> {
    if crate::linked_storage::is_fluid_endpoint(saved) {
        return Some(None); // native loot carries only the membership, exactly once
    }
    let mut tank = Tank::read(saved)?;
    if tier_at(state)?.id != tank.tier.id || columns::grouped(&tank.data) {
        return None;
    }
    let upgrades = packed_upgrade_drops(tank.tier.id, std::slice::from_ref(&tank.data))?;
    if upgrades.is_empty() {
        return Some(None);
    }
    if !drop_items {
        return Some(Some(Vec::new()));
    }
    if creative && tank.amount == 0 {
        return Some(Some(upgrades));
    }
    let item = stack(tank.tier.id)?;
    tank.data.remove("controllerPos");
    crate::controller::automatic::forget(&mut tank.data);
    tank.data.insert(packing::PACKED.into(), Value::Byte(1));
    Some(Some(vec![portable(state, &item, &tank.encode()?)?]))
}

struct TankDisplay {
    shell: i32,
    fluid: Option<(u32, i32)>,
}

type Displays = HashMap<(usize, Pos), TankDisplay>;
static DISPLAY: LazyLock<Mutex<Displays>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn take_display(world: World<'_>, pos: Pos) -> Option<TankDisplay> {
    DISPLAY.lock().ok()?.remove(&(world.id(), pos))
}

impl TankDisplay {
    fn remove(self, world: World<'_>) {
        if let Ok(displays) = block_displays::require() {
            displays.remove(world, self.shell);
            if let Some((_, handle)) = self.fluid {
                displays.remove(world, handle);
            }
        }
    }
}

pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    queue::tick(world, time, events);
    for event in events {
        if tier_at(event.state).is_none() && tier_at(event.previous).is_none() {
            continue;
        }
        if event.reason == content::UNLOADED {
            if let Some(display) = take_display(world, event.position) {
                display.remove(world);
            }
        } else {
            let pos = event.position;
            if is_state(event.state) {
                if event.reason == content::LOADED
                    || (event.reason == content::STATE_CHANGED && !is_state(event.previous))
                {
                    remember_upgrade_slots(world, pos);
                }
                columns::refresh_form(world, pos);
            } else {
                refresh(world, pos);
                columns::refresh_form(
                    world,
                    Pos {
                        y: pos.y - 1,
                        ..pos
                    },
                );
                columns::refresh_form(
                    world,
                    Pos {
                        y: pos.y + 1,
                        ..pos
                    },
                );
            }
        }
    }
}

fn remember_upgrade_slots(world: World<'_>, pos: Pos) {
    let Some(saved) = world.entity_snapshot(pos) else {
        return;
    };
    let Some(mut tank) = Tank::read(&saved.nbt) else {
        return;
    };
    if tier_at(saved.state).is_none_or(|tier| tier.id != tank.tier.id) {
        return;
    }
    let count = Value::Byte(tank.tier.slots(&tank.data) as i8);
    if tank.data.get(UPGRADE_SLOTS) != Some(&count) {
        tank.data.insert(UPGRADE_SLOTS.into(), count);
        if let Ok(next) = fastnbt::to_bytes(&tank.data) {
            world.compare_entity(pos, &saved, &next);
        }
    }
}

fn transform(pos: Pos, inset: f64, below: f32, width: f32, height: f32) -> BlockDisplay {
    BlockDisplay {
        position: [
            f64::from(pos.x) + inset,
            f64::from(pos.y) + f64::from(below),
            f64::from(pos.z) + inset,
        ],
        translation: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [width, height, width],
        transform_interpolation: 0,
        position_interpolation: 0,
        brightness: -1,
    }
}

// The release renders the entire column from its aggregate amount, rounding
// up to a texture pixel. The saved per-cell partitions may be oversized after
// a config reduction, but their display must never grow when fluid is removed.
fn fluid_bounds(
    amount: u32,
    capacity: u32,
    height: usize,
    index: usize,
    rises: bool,
) -> (f32, f32) {
    let pixels = height as u64 * 16 - 4;
    let filled = (u64::from(amount) * pixels)
        .div_ceil(u64::from(capacity))
        .min(pixels) as f32
        / 16.0;
    let floor = 0.125;
    let ceiling = height as f32 - floor;
    let (bottom, top) = if rises {
        (ceiling - filled, ceiling)
    } else {
        (floor, floor + filled)
    };
    let bottom = (bottom - index as f32).clamp(0.0, 1.0);
    let top = (top - index as f32).clamp(0.0, 1.0);
    (bottom, (top - bottom).max(0.0))
}

fn refresh(world: World<'_>, pos: Pos) {
    let (Some(api), Ok(displays)) = (API.get(), block_displays::require()) else {
        return;
    };
    let previous = take_display(world, pos);
    let visible = || {
        let saved = world.entity_snapshot(pos)?;
        let bank = crate::linked_storage::FluidView::load(world, pos, &saved.nbt)?;
        let segment = bank.display_segment(pos)?;
        Some((saved, Tank::read_bank(bank.data())?, segment))
    };
    let Some((saved, tank, segment)) = snapshot(world, pos)
        .map(|(s, t)| (s, t, (1, 0)))
        .or_else(visible)
    else {
        if let Some(display) = previous {
            display.remove(world);
        }
        return;
    };
    let form = api.content.describe_state(saved.state);
    let form = form.as_deref().and_then(|state| {
        state
            .split(['[', ']', ','])
            .find_map(|field| field.strip_prefix("form="))
    });
    let (below, above) = match form {
        Some("bottom") => (0.125, 0.0),
        Some("middle") => (0.0, 0.0),
        Some("top") => (0.0, 0.125),
        _ => (0.125, 0.125),
    };
    let usable = 1.0 - below - above;
    let shell_geometry = transform(pos, 0.0625, below, 0.875, usable);
    let column = columns::grouped(&tank.data)
        .then(|| columns::Column::load(world, pos))
        .flatten();
    let (root, root_saved, root_tank) = column.as_ref().map_or((pos, &saved, &tank), |column| {
        let (position, snapshot, tank) = column.root();
        (*position, snapshot, tank)
    });
    if let Some(&menu) = crate::MENU.get()
        && api
            .menus
            .is_open(world, menu, view(root, root_saved, root_tank).menu_id())
    {
        crate::pages::schedule_refresh(world, root);
    }
    let (fluid_id, amount, capacity, height, index) = column
        .as_ref()
        .and_then(|column| column.render_cell(pos))
        .unwrap_or((
            &tank.fluid,
            tank.amount,
            tank.capacity(1),
            segment.0,
            segment.1,
        ));
    let (bottom, fill) = fluid_bounds(amount, capacity, height, index, columns::rises(fluid_id));
    let display = || {
        let mut display = if let Some(previous) = previous {
            if !displays.update(world, previous.shell, &shell_geometry) {
                previous.remove(world);
                return None;
            }
            previous
        } else {
            // Keep the recessed collision shape and render the shell on the vanilla glass layer.
            let glass = api.content.state("minecraft:glass")?;
            let shell = displays.spawn(world, glass, &shell_geometry)?;
            TankDisplay { shell, fluid: None }
        };
        let model = match fluid_id {
            "minecraft:water" => "minecraft:blue_concrete",
            "minecraft:lava" => "minecraft:orange_concrete",
            _ => "minecraft:cyan_concrete",
        };
        let fluid = (fill > 0.0).then(|| api.content.state(model)).flatten();
        let geometry = transform(pos, 0.08, bottom, 0.84, fill);
        if let Some((old, handle)) = display.fluid
            && (fluid != Some(old) || !displays.update(world, handle, &geometry))
        {
            displays.remove(world, handle);
            display.fluid = None;
        }
        if display.fluid.is_none()
            && let Some(state) = fluid
        {
            display.fluid = displays
                .spawn(world, state, &geometry)
                .map(|handle| (state, handle));
        }
        Some(display)
    };
    if let Some(display) = display()
        && let Ok(mut handles) = DISPLAY.lock()
    {
        handles.insert((world.id(), pos), display);
    }
}

#[cfg(test)]
mod stack_capacity_tests {
    use super::*;

    fn marked_tank() -> Vec<u8> {
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "sophisticatedstorage:tank",
            "tankFluid": {"id": "railways:paint", "amount": 625i32, "components": {"Color": "red"}}
        }))
        .unwrap()
    }

    #[test]
    fn a_standalone_tank_retains_its_released_fluid_patch_when_saved_again() {
        let original = marked_tank();
        let replacement = Tank::read(&original).unwrap().encode().unwrap();
        let before: Compound = fastnbt::from_bytes(&original).unwrap();
        let after: Compound = fastnbt::from_bytes(&replacement).unwrap();
        assert_eq!(before.get(FLUID), after.get(FLUID));
    }

    #[test]
    fn the_plain_handler_cannot_turn_a_marked_fluid_into_unmarked_stock() {
        let mut tank = Tank::read(&marked_tank()).unwrap();
        assert_eq!(tank.exchange("railways:paint", 125, false), 0);
        assert_eq!(tank.amount, 625);
    }

    fn upgrade(id: &str, enabled: bool) -> Option<Compound> {
        Some(Compound::from([
            (
                "id".into(),
                Value::String(format!("sophisticatedstorage:{id}")),
            ),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "sophisticatedcore:enabled".into(),
                        Value::Byte(i8::from(enabled)),
                    )])),
                )])),
            ),
        ]))
    }

    #[test]
    fn every_enabled_paid_wrapper_multiplies_the_whole_column_under_the_native_limit() {
        let tier = tier("sophisticatedstorage:tank").unwrap();
        let mut data = Compound::new();
        stack_upgrades::write_slots(
            &mut data,
            vec![
                upgrade("stack_upgrade_tier_1", true),
                upgrade("stack_upgrade_tier_1_plus", true),
                upgrade("stack_upgrade_tier_5", false),
            ],
        );
        assert_eq!(effective_capacity(tier, 2, &data), tier.capacity(2) * 6);
        stack_upgrades::write_slots(&mut data, vec![upgrade("stack_upgrade_omega_tier", true)]);
        assert_eq!(effective_capacity(tier, 5, &data), MAX_AMOUNT);
    }
}
