//! Canonical placed Storage banks. The placed cells retain their physical
//! identity; the shared inventory is saved independently of either chunk.
use fastnbt::{ByteArray, IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_output::ArchiveEdit as OutputArchive,
    containers::{self, NO_FACE},
    content::{EntitySnapshot, World},
    entities::{self, Entity},
    interaction::{BlockItemPlaced, BlockUseResult, UseBlock},
    item_input::HopperTransfer,
    mobs,
    multi_entity_cas::{self, Participant},
    player_transactions::{self, ArchiveEdit, CellEdit, SlotEdit},
    saved_data::{self, Key, SavedData},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    API,
    blocks::{Family, STORAGE, Storage},
    double_chests::Container,
    filters,
    inventory::{Compound, Inventory, decode_stack},
    tiers,
};

mod fluid;
mod item;

pub(crate) use fluid::{
    FluidView, column_pickup as fluid_column_pickup, contents as fluid_contents,
    is_column_shell as is_fluid_column_shell, is_endpoint as is_fluid_endpoint,
    prepare_column_move as prepare_fluid_column_move, queue_carried_provider,
    remove_player as remove_tank_member, secondary_segment as is_secondary_tank_segment,
    split_secondary_column, tier_tank, use_tank, valid_column_shells as valid_fluid_column_shells,
};

pub(crate) enum MenuDebitOffer<'a> {
    Hotbar {
        ticket: moddedmc_api::inventory_menu::HotbarDebitTicket,
        payer: SlotEdit<'a>,
        selected_stack: &'a [u8],
    },
    Cursor {
        ticket: moddedmc_api::inventory_menu::CursorDebitTicket,
        selected_stack: &'a [u8],
    },
}

enum BankSettlement<'a> {
    Edit(OutputArchive<'a>),
    Unchanged(containers::ArchiveWitness<'a>),
}

const ITEM: &str = "sophisticatedcore:ender_linker";
const WIRE: &[u8; 4] = b"SSB1";
const DATA: &str = "moddedmc:data";
const MARK: &str = "sophisticatedstorage:shared_bank";
const PAIRED: &str = "sophisticatedstorage:paired_bank";
const SIDE: &str = "sophisticatedstorage:paired_bank_side";
const PORTABLE: &str = "pumpkin:portable_block_entity";
const RELOCATE_ATTEMPTS: u8 = 8;
// An old bound Linker checks endpoint dimension before it pays, without
// opening Data. Its legacy check must not enroll another shell in a wide bank.
// '!' cannot begin a Minecraft dimension; this prefix is archive-wire only.
const WIDE_DIM: &str = "!ssw1!";

static SAVED: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static PENDING: AtomicBool = AtomicBool::new(false);
type Requests = BTreeMap<(usize, i32), Vec<Request>>;
static REQUESTS: LazyLock<Mutex<Requests>> = LazyLock::new(|| Mutex::new(BTreeMap::new()));

static HAS_CARRIED: AtomicBool = AtomicBool::new(false);
static CARRIED: LazyLock<Mutex<HashMap<(usize, Pos), CarriedPlacement>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Copy, PartialEq, Eq)]
struct Mark {
    group: u64,
    member: u64,
}

impl Mark {
    fn read(data: &Compound) -> Option<Self> {
        Self::read_key(data, MARK)
    }

    fn read_key(data: &Compound, key: &str) -> Option<Self> {
        let marker = filters::compound(data, key)?;
        Some(Self {
            group: read_id(marker.get("Group")?)?,
            member: read_id(marker.get("Member")?)?,
        })
    }

    fn write(self, data: &mut Compound) -> Option<()> {
        self.write_key(data, MARK)
    }

    fn write_key(self, data: &mut Compound, key: &str) -> Option<()> {
        let group = i64::try_from(self.group).ok()?;
        let member = i64::try_from(self.member).ok()?;
        data.insert(
            key.into(),
            fastnbt::nbt!({"Group": group, "Member": member}),
        );
        Some(())
    }
}

#[derive(Clone, Copy)]
struct CarriedPlacement {
    fluid: bool,
    mark: Mark,
    incarnation: u64,
    attempts: u8,
}

impl CarriedPlacement {
    fn retry_after(mut self, result: Option<bool>) -> Option<Self> {
        if result != Some(false) || self.attempts <= 1 {
            return None;
        }
        self.attempts -= 1;
        Some(self)
    }
}

#[derive(Clone, Copy)]
enum Gesture {
    FluidLink,
    FluidContainer,
    FluidUpgrade,
    CarriedFluid,
    CarriedProvider(u8),
    Linker,
    Tier,
    ControllerTier,
    Limited(crate::limited::FrontGesture),
}

/// The delayed gesture belongs to the exact pair and archive membership seen
/// on click. Removing and re-placing the other half cannot redirect a purchase.
#[derive(PartialEq, Eq)]
pub(crate) struct TierTarget {
    position: Pos,
    primary: u64,
    other: Option<(Pos, u64)>,
    bank: u64,
    member: u64,
}

impl TierTarget {
    pub(crate) fn from(container: &Container) -> Option<Self> {
        let bank = container.shared_bank()?;
        Some(Self {
            position: container.position,
            primary: container.snapshot.incarnation,
            other: container
                .other
                .as_ref()
                .map(|(pos, cell)| (*pos, cell.incarnation)),
            bank: bank.id,
            member: bank.member,
        })
    }
}

use fluid::FluidClick;

struct Request {
    gesture: Gesture,
    column: Vec<(Pos, u64)>,
    linked_targets: Vec<TierTarget>,
    prior_tier_refusals: Vec<String>,
    uuid: [u8; 16],
    position: Pos,
    state: u32,
    incarnation: u64,
    slot: u8,
    raw: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Linker {
    Blank,
    Bank(u64),
}

#[derive(Clone)]
struct Archive<P = &'static Storage> {
    next: u64,
    banks: BTreeMap<u64, Bank<P>>,
}

#[derive(Clone)]
struct Bank<P = &'static Storage> {
    profile: P,
    data: Vec<u8>,
    endpoints: BTreeMap<u64, Endpoint>,
    // A presentation-only snapshot of the actual canonical primary. Legacy
    // archives have no such authority and must not copy an alias's name.
    display_name: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
struct Endpoint {
    // A carried member owns membership but no world address. Keep the last
    // ordinary dimension/position, or the primary's for a never-placed member.
    carried: bool,
    dimension: String,
    position: [i32; 3],
    // Both paid cells belong to this address. If the secondary endpoint splits,
    // either physical half may be the surviving single without moving the bank.
    partner: Option<[i32; 3]>,
    // A placed Tank column is one endpoint at its lowest cell, not a set of
    // separately payable members. Chest pairs still use only `partner`.
    height: u8,
}

impl Endpoint {
    fn at(world: World<'_>, position: Pos) -> Option<Self> {
        Some(Self {
            carried: false,
            dimension: world.dimension_id()?.into(),
            position: [position.x, position.y, position.z],
            partner: None,
            height: 1,
        })
    }

    fn paired(mut self, other: Option<Pos>) -> Self {
        self.partner = other.map(|p| [p.x, p.y, p.z]);
        self
    }

    fn positions(&self) -> impl Iterator<Item = Pos> + '_ {
        let [x, base, z] = self.position;
        (0..self.height)
            .filter_map(move |dy| Some([x, base.checked_add(i32::from(dy))?, z]))
            .chain(self.partner)
            .map(|[x, y, z]| Pos { x, y, z })
    }

    // Coordinates are only an address inside their dimension. Carried endpoints
    // own their paid membership, not a reservation on their previous air space.
    fn overlaps(&self, other: &Self) -> bool {
        !self.carried
            && !other.carried
            && self.dimension == other.dimension
            && self.positions().any(|p| other.positions().any(|q| p == q))
    }

    fn blocks_enrollment(&self, destination: &Self) -> bool {
        // Preserve unrecognized future wire addresses while editing unrelated
        // banks, but never authorize an endpoint against one as a dimension.
        !crate::resource_id(&self.dimension) || self.overlaps(destination)
    }

    /// Visit an already-loaded dimension without loading a chunk on behalf of
    /// a remote bank member. The existing local path works on older Hosts.
    fn in_loaded_dimension(&self, local: World<'_>, visit: impl for<'a> FnOnce(World<'a>)) {
        if local.dimension_id() == Some(self.dimension.as_str()) {
            visit(local);
        } else if let Ok(worlds) = moddedmc_api::content::loaded_worlds::require() {
            let _ = worlds.with_world(&self.dimension, visit);
        }
    }

    fn admits(&self, world: World<'_>, pos: Pos) -> bool {
        !self.carried
            && world.dimension_id() == Some(self.dimension.as_str())
            && self.positions().any(|p| p == pos)
    }

    fn decode(value: &Value, wide: bool, column: bool) -> Option<Self> {
        let Value::Compound(fields) = value else {
            return None;
        };
        let Value::String(dimension) = fields.get("Dimension")? else {
            return None;
        };
        let Value::IntArray(position) = fields.get("Position")? else {
            return None;
        };
        // Older versions project addresses to known fields when rewriting unrelated
        // banks. Preserve the geometry in the already-roundtripped address field.
        let (height, dim) = if column {
            let (h, dim) = dimension.strip_prefix(WIDE_DIM)?.split_once('|')?;
            let h: u8 = h.parse().ok()?;
            if h == 0
                || usize::from(h) > crate::tanks::MAX_COLUMN_HEIGHT
                || fields.contains_key("Partner")
            {
                return None;
            }
            (h, dim)
        } else if wide {
            (1, dimension.strip_prefix(WIDE_DIM)?)
        } else {
            (1, dimension.as_str())
        };
        let position: [i32; 3] = position.as_ref().try_into().ok()?;
        position[1].checked_add(i32::from(height - 1))?;
        Some(Self {
            carried: match fields.get("Carried") {
                None | Some(Value::Byte(0)) => false,
                Some(Value::Byte(1)) if !fields.contains_key("Partner") => true,
                _ => return None,
            },
            dimension: dim.to_owned(),
            position,
            height,
            partner: match fields.get("Partner") {
                None => None,
                Some(Value::IntArray(position)) => Some(position.as_ref().try_into().ok()?),
                _ => return None,
            },
        })
    }

    fn encode(&self, wide: bool, column: bool) -> Value {
        let dimension = if column {
            format!("{WIDE_DIM}{}|{}", self.height, self.dimension)
        } else if wide {
            format!("{WIDE_DIM}{}", self.dimension)
        } else {
            self.dimension.clone()
        };
        let position = IntArray::new(self.position.to_vec());
        let mut fields = Compound::from([
            ("Dimension".into(), Value::String(dimension)),
            ("Position".into(), Value::IntArray(position)),
        ]);
        if self.carried {
            fields.insert("Carried".into(), Value::Byte(1));
        }
        if let Some(other) = self.partner {
            fields.insert(
                "Partner".into(),
                Value::IntArray(IntArray::new(other.to_vec())),
            );
        }
        Value::Compound(fields)
    }
}

pub(crate) struct SharedBank {
    id: u64,
    member: u64,
    before: Vec<u8>,
    archive: Archive,
}

/// Already quoted native slot mutation; the linked bank supplies the exact
/// physical member guard and canonical inventory revision for settlement.
pub(crate) struct NativeMove<'a> {
    pub position: Pos,
    pub face: u8,
    pub slot: u32,
    pub state: u32,
    pub expected: &'a [u8],
    pub moved: &'a [u8],
    pub insert: bool,
}

impl<'a> From<&HopperTransfer<'a>> for NativeMove<'a> {
    fn from(request: &HopperTransfer<'a>) -> Self {
        Self {
            position: request.hopper,
            face: NO_FACE,
            slot: request.hopper_slot,
            state: request.hopper_state,
            expected: request.expected,
            moved: request.item,
            insert: request.output_slot.is_some(),
        }
    }
}

struct HeldPayment {
    hand: Vec<u8>,
    additional: Option<Vec<u8>>,
}

impl Bank {
    fn inventory(&self) -> Option<Inventory> {
        Inventory::read_bank(&self.data, self.profile)
    }
}

// The archive format is shared, not the storage family: each factory has
// its own durable key, target wire, admitted profiles, and cargo reader.
trait BankProfile: Copy {
    // Old Tank readers must not interpret the first physical segment as a
    // complete column or allow a remote member to spend from a truncated bank.
    const COLUMN_WIRE: Option<&'static [u8]> = None;
    fn valid_column(_: &[u8], _: u8) -> bool {
        false
    }
    fn resolve(name: &str) -> Option<Self>;
    fn profile_id(self) -> &'static str;
    fn wide(data: &[u8]) -> bool;
    fn label_supported(self) -> bool {
        true
    }
}

impl BankProfile for &'static Storage {
    fn resolve(name: &str) -> Option<Self> {
        STORAGE.iter().find(|profile| profile.id == name)
    }
    fn profile_id(self) -> &'static str {
        self.id
    }
    fn wide(data: &[u8]) -> bool {
        crate::inventory::bank_payload(data).1
    }
    fn label_supported(self) -> bool {
        !self.is_limited()
    }
}

impl<P> Default for Archive<P> {
    fn default() -> Self {
        Self {
            next: 0,
            banks: BTreeMap::new(),
        }
    }
}

impl<P: BankProfile> Archive<P> {
    fn decode(raw: &[u8]) -> Option<Self> {
        let nbt: Compound = fastnbt::from_bytes(raw).ok()?;
        let next = read_id(nbt.get("Next")?)?;
        let Value::List(entries) = nbt.get("Banks")? else {
            return None;
        };
        let mut banks = BTreeMap::new();
        for entry in entries {
            let Value::Compound(fields) = entry else {
                return None;
            };
            let id = read_id(fields.get("Id")?)?;
            if id > next {
                return None;
            }
            let name = filters::string(fields, "Profile", "");
            let profile = P::resolve(name)?;
            let Value::ByteArray(data) = fields.get("Data")? else {
                return None;
            };
            let data: Vec<_> = data.iter().map(|&byte| byte as u8).collect();
            let column = P::COLUMN_WIRE.is_some_and(|prefix| data.starts_with(prefix));
            let data = if column {
                data[P::COLUMN_WIRE?.len()..].to_vec()
            } else {
                data
            };
            let wide = column || P::wide(&data);
            let Value::List(endpoints) = fields.get("Endpoints")? else {
                return None;
            };
            let mut members = BTreeMap::new();
            for endpoint in endpoints {
                let Value::Compound(fields) = endpoint else {
                    return None;
                };
                let member = read_id(fields.get("Member")?)?;
                if member > next
                    || members
                        .insert(member, Endpoint::decode(endpoint, wide, column)?)
                        .is_some()
                {
                    return None;
                }
            }
            let endpoints = members;
            if column && !P::valid_column(&data, endpoints.get(&id)?.height) {
                return None;
            }
            if column != endpoints.values().any(|endpoint| endpoint.height > 1) {
                return None;
            }
            if endpoints.is_empty()
                || banks
                    .insert(
                        id,
                        Bank {
                            profile,
                            data,
                            endpoints,
                            display_name: match fields.get("DisplayName") {
                                Some(Value::String(name))
                                    if crate::linker_presentation::valid_name(name) =>
                                {
                                    Some(name.clone())
                                }
                                _ => None,
                            },
                        },
                    )
                    .is_some()
            {
                return None;
            }
        }
        Some(Self { next, banks })
    }

    fn encode(&self) -> Option<Vec<u8>> {
        let mut banks = Vec::with_capacity(self.banks.len());
        for (&id, bank) in &self.banks {
            let id = i64::try_from(id).ok()?;
            let column = bank.endpoints.values().any(|endpoint| endpoint.height > 1);
            let prefix = if column { P::COLUMN_WIRE? } else { &[] };
            let data = ByteArray::new(prefix.iter().chain(&bank.data).map(|&b| b as i8).collect());
            let wide = P::wide(&bank.data);
            let mut endpoints = Vec::with_capacity(bank.endpoints.len());
            for (&member, address) in &bank.endpoints {
                let Value::Compound(mut entry) = address.encode(wide, column) else {
                    return None;
                };
                entry.insert("Member".into(), Value::Long(i64::try_from(member).ok()?));
                endpoints.push(Value::Compound(entry));
            }
            let mut fields = Compound::from([
                ("Id".into(), Value::Long(id)),
                (
                    "Profile".into(),
                    Value::String(bank.profile.profile_id().into()),
                ),
                ("Data".into(), Value::ByteArray(data)),
                ("Endpoints".into(), Value::List(endpoints)),
            ]);
            if let Some(name) = &bank.display_name {
                fields.insert("DisplayName".into(), Value::String(name.clone()));
            }
            banks.push(Value::Compound(fields));
        }
        let next = i64::try_from(self.next).ok()?;
        fastnbt::to_bytes(&fastnbt::nbt!({"Next": next, "Banks": banks})).ok()
    }

    /// Callers have already validated the actual physical primary, including
    /// its current role and carrier identity. A secondary can never set this.
    fn supports_name(&self, mark: Mark) -> bool {
        let Some(bank) = self.banks.get(&mark.group) else {
            return false;
        };
        bank.profile.label_supported()
            && [mark.group, mark.member].into_iter().all(|member| {
                bank.endpoints
                    .get(&member)
                    .is_some_and(|ep| ep.height == 1 && ep.partner.is_none())
            })
    }

    fn remember_primary_name(&mut self, mark: Mark, name: Option<String>) {
        if mark.member == mark.group
            && self.supports_name(mark)
            && let Some(bank) = self.banks.get_mut(&mark.group)
        {
            bank.display_name = name;
        }
    }

    fn allocate(&mut self) -> Option<u64> {
        self.next = self.next.checked_add(1)?;
        Some(self.next)
    }

    fn add(&mut self, profile: P, data: Vec<u8>, endpoint: Endpoint) -> Option<Mark> {
        let group = self.allocate()?;
        self.banks.insert(
            group,
            Bank {
                profile,
                data,
                endpoints: BTreeMap::from([(group, endpoint)]),
                display_name: None,
            },
        );
        Some(Mark {
            group,
            member: group,
        })
    }
}

fn read_id(value: &Value) -> Option<u64> {
    let Value::Long(value) = value else {
        return None;
    };
    u64::try_from(*value).ok().filter(|&id| id != 0)
}

pub(crate) fn has_marker(raw: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(raw)
        .is_ok_and(|data| is_marked(&data) || belongs_to_pair(&data))
}

pub(crate) fn is_marked(data: &Compound) -> bool {
    data.contains_key(MARK)
}

pub(crate) fn is_pair_primary(data: &Compound) -> bool {
    data.contains_key(PAIRED)
}

pub(crate) fn belongs_to_pair(data: &Compound) -> bool {
    data.contains_key(SIDE)
}

/// Only the clicked half's ordinary rolled shell survives a secondary split.
pub(crate) fn secondary_pair_shell(raw: &[u8]) -> bool {
    let Some(data) = fastnbt::from_bytes::<Compound>(raw).ok() else {
        return false;
    };
    let marker = if data.get(PAIRED) == Some(&Value::Byte(1)) && !belongs_to_pair(&data) {
        Mark::read(&data)
    } else if !is_marked(&data) && !is_pair_primary(&data) {
        Mark::read_key(&data, SIDE)
    } else {
        None
    };
    marker.is_some_and(|m| m.member != m.group) && body_is_empty(&data)
}

pub(crate) fn same_pair(main: &Compound, side: &Compound) -> Option<()> {
    (main.get(PAIRED) == Some(&Value::Byte(1))
        && !belongs_to_pair(main)
        && !is_marked(side)
        && !is_pair_primary(side)
        && Mark::read(main)? == Mark::read_key(side, SIDE)?
        && body_is_empty(main)
        && body_is_empty(side))
    .then_some(())
}

/// A linked primary drops one re-placeable pair. The two empty shells, never
/// bank cargo, move together. Compare the destination and archive with the
/// physical item in the existing admitted group placement.
pub(crate) struct PairMove {
    key: Key,
    before: Vec<u8>,
    after: Vec<u8>,
}

impl PairMove {
    pub(crate) fn edit(&self) -> OutputArchive<'_> {
        OutputArchive {
            key: self.key,
            expected: Some(&self.before),
            replacement: &self.after,
        }
    }
}

pub(crate) fn prepare_pair_move(
    world: World<'_>,
    main: Pos,
    side: Pos,
    shells: &[Compound],
) -> Option<Option<PairMove>> {
    let [first, second] = shells else { return None };
    if ![first, second]
        .iter()
        .any(|e| is_marked(e) || belongs_to_pair(e) || is_pair_primary(e))
    {
        return Some(None);
    }
    same_pair(first, second)?;
    let mark = Mark::read(first)?;
    if mark.group != mark.member {
        return None;
    }
    let key = *KEY.get()?;
    let before = SAVED.get()?.read(&world, key)?;
    let mut archive = Archive::<&'static Storage>::decode(&before)?;
    let bank = archive.banks.get_mut(&mark.group)?;
    if bank.profile.id != filters::item_id(first)? {
        return None;
    }
    let current = bank.endpoints.get_mut(&mark.member)?;
    if !current
        .positions()
        .all(|p| live_marker(world, p) != Some(mark))
        || world.dimension_id() != Some(current.dimension.as_str())
    {
        return None;
    }
    let next = Endpoint::at(world, main)?.paired(Some(side));
    let same_address = *current == next;
    *current = next;
    if same_address {
        // Even replacing the paid pair at its old address is a new physical
        // placement, not a byte-identical archive settlement.
        archive.allocate()?;
    }
    Some(Some(PairMove {
        key,
        after: archive.encode()?,
        before,
    }))
}

/// On a secondary split the one surviving physical chest keeps its mark.
/// The broken shell is ordinary again: it cannot mint another bank endpoint.
pub(crate) fn split_pair(
    main: &Compound,
    side: &Compound,
    broken_main: bool,
) -> Option<(Compound, Compound)> {
    same_pair(main, side)?;
    let mark = Mark::read(main)?;
    if mark.member == mark.group {
        return None;
    }
    let (mut broken, mut survivor) = if broken_main {
        (main.clone(), side.clone())
    } else {
        (side.clone(), main.clone())
    };
    for shell in [&mut broken, &mut survivor] {
        shell.remove(MARK);
        shell.remove(SIDE);
        shell.remove(PAIRED);
    }
    mark.write(&mut survivor)?;
    Some((broken, survivor))
}

fn body_is_empty(data: &Compound) -> bool {
    ["Items", "UpgradeItems"]
        .into_iter()
        .all(|key| empty_list(data, key))
}

/// A mined Shulker pays out its shell and its existing membership together.
/// The archive retains its bank even when neither the primary nor a peer is placed.
pub(crate) fn remove_shulker_member(
    event: &moddedmc_api::block_output::PlayerBreak<'_>,
    cell: &EntitySnapshot,
    storage: &Storage,
) -> moddedmc_api::block_output::BreakDecision {
    use moddedmc_api::block_output::BreakDecision;

    if !event.allowed || cell.state != event.state {
        return BreakDecision::Denied;
    }
    let Some(mode) = mobs::require().ok().and_then(|m| m.game_mode(event.player)) else {
        return BreakDecision::Denied;
    };
    // A linked Shulker pays one shell in Creative even though the normal
    // block drop is disabled. Otherwise use the native tool/drop decision.
    if mode != 1 && !event.drop_block {
        return BreakDecision::Pass;
    }
    let Some(bank) = shulker_pickup_bank(event.world, event.position, cell, storage) else {
        // Older orphaned shells remain removable without making a second bank.
        return BreakDecision::Pass;
    };
    if mode != 1 && block_drops_enabled(event.world) == Some(false) {
        return settle_shulker_drops(event.world, event.position, cell, &[], None);
    }
    let Some(drop) = crate::shulkers::portable(storage, &cell.nbt, cell.state) else {
        return BreakDecision::Denied;
    };
    settle_shulker_drops(event.world, event.position, cell, &[&drop], Some(bank))
}

pub(crate) fn destroy_shulker_member(
    event: &moddedmc_api::block_output::NonPlayerBreak<'_>,
    cell: &EntitySnapshot,
    storage: &Storage,
) -> moddedmc_api::block_output::BreakDecision {
    use moddedmc_api::block_output::BreakDecision;
    let Some(bank) = shulker_pickup_bank(event.world, event.position, cell, storage) else {
        return BreakDecision::Pass;
    };
    // The event's drop flag represents the native break flags. The world
    // gamerule independently disables block drops, as in native split output.
    let rule = block_drops_enabled(event.world);
    if !event.drop_items || rule == Some(false) {
        return settle_shulker_drops(event.world, event.position, cell, &[], None);
    }
    if rule.is_none() {
        return BreakDecision::Pass;
    }
    // This is the actual rolled and decorated loot, not a synthetic shell.
    // Settle even an empty result rather than letting vanilla roll again.
    let Some(rolled) = event.drops_at(event.position, cell.state) else {
        return BreakDecision::Denied;
    };
    let mut paid = false;
    for raw in &rolled {
        let member = || {
            let stack = decode_stack(raw)?;
            if filters::item_id(&stack)? != storage.id {
                return None;
            }
            let components = filters::compound(&stack, "components")?;
            let custom = filters::compound(components, "minecraft:custom_data")?;
            let payload = filters::compound(custom, PORTABLE)?;
            let mark = Mark::read(payload)?;
            if mark.group != bank.id || mark.member != bank.member {
                return None;
            }
            count(&stack)
        };
        if let Some(rolled_count) = member() {
            if paid || rolled_count != 1 {
                return BreakDecision::Denied;
            }
            paid = true;
        }
    }
    let drops: Vec<_> = rolled.iter().map(Vec::as_slice).collect();
    settle_shulker_drops(
        event.world,
        event.position,
        cell,
        &drops,
        paid.then_some(bank),
    )
}

fn block_drops_enabled(world: World<'_>) -> Option<bool> {
    mobs::require()
        .ok()?
        .boolean_gamerule(world, "minecraft:block_drops")
}

fn shulker_pickup_bank(
    world: World<'_>,
    position: Pos,
    cell: &EntitySnapshot,
    storage: &Storage,
) -> Option<SharedBank> {
    let shell: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
    if is_pair_primary(&shell) || belongs_to_pair(&shell) || !body_is_empty(&shell) {
        return None;
    }
    SharedBank::read(world, position, storage, &shell)
}

fn settle_shulker_drops(
    world: World<'_>,
    position: Pos,
    cell: &EntitySnapshot,
    drops: &[&[u8]],
    bank: Option<SharedBank>,
) -> moddedmc_api::block_output::BreakDecision {
    use moddedmc_api::block_output::{self, BreakDecision, CellEdit};
    let settle = || {
        let removal = CellEdit {
            position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: Some(&cell.nbt),
            replacement_state: API.get()?.content.state("minecraft:air")?,
            replacement: None,
        };
        let output = block_output::require().ok()?;
        let Some(mut bank) = bank else {
            return output.break_drops(world, removal, drops).then_some(());
        };
        let ep = bank
            .archive
            .banks
            .get_mut(&bank.id)?
            .endpoints
            .get_mut(&bank.member)?;
        if ep.partner.is_some() || ep.height != 1 {
            return None;
        }
        ep.carried = true;
        let after = bank.archive.encode()?;
        output
            .break_drops_archive(
                world,
                removal,
                drops,
                OutputArchive {
                    key: *KEY.get()?,
                    expected: Some(&bank.before),
                    replacement: &after,
                },
            )
            .then_some(())
    };
    if settle().is_some() {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

fn empty_list(data: &Compound, key: &str) -> bool {
    match data.get(key) {
        None => true,
        Some(Value::List(items)) => items.is_empty(),
        Some(_) => false,
    }
}

impl SharedBank {
    pub(crate) fn read(
        world: World<'_>,
        position: Pos,
        shell: &Storage,
        data: &Compound,
    ) -> Option<Self> {
        let shape = compatibility(shell)?;
        let mark = Mark::read(data)?;
        let id = mark.group;
        let before = SAVED.get()?.read(&world, *KEY.get()?)?;
        let archive = Archive::<&'static Storage>::decode(&before)?;
        archive
            .banks
            .get(&id)
            .filter(|bank| compatibility(bank.profile) == Some(shape))?
            .endpoints
            .get(&mark.member)
            .is_some_and(|current| current.admits(world, position))
            .then_some(Self {
                id,
                member: mark.member,
                before,
                archive,
            })
    }

    fn bank(&self) -> &Bank {
        &self.archive.banks[&self.id]
    }

    /// A paired view may mutate its archive only from the two positions
    /// enrolled together, not a surviving alias joined to a new shell.
    pub(crate) fn owns_pair(&self, main: Pos, side: Pos) -> bool {
        self.bank().endpoints.get(&self.member).is_some_and(|ep| {
            !ep.carried
                && ep.height == 1
                && ep.position == [main.x, main.y, main.z]
                && ep.partner == Some([side.x, side.y, side.z])
        })
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn endpoint_identity(&self) -> (u64, u64) {
        (self.id, self.member)
    }

    pub(crate) fn is_primary(&self) -> bool {
        // The first enrolled member owns the original group ID. Moving that
        // member changes its physical address, never its upgrade role.
        self.member == self.id
    }

    /// The original placed primary is the speaker, even when playback was
    /// requested at a secondary. Its address is not evidence that it is loaded.
    pub(crate) fn primary_address(&self) -> Option<(&str, Pos)> {
        let ep = self.bank().endpoints.get(&self.id)?;
        let [x, y, z] = ep.position;
        Some((&ep.dimension, Pos { x, y, z }))
    }

    pub(crate) fn profile(&self) -> &'static Storage {
        self.bank().profile
    }

    pub(crate) fn data(&self) -> &[u8] {
        crate::inventory::bank_payload(&self.bank().data).0
    }

    pub(crate) fn inventory(&self) -> Option<Inventory> {
        self.bank().inventory()
    }

    /// A Storage Tool edits the actual endpoint, not a copy of the shared cargo.
    /// Require the same contents used for limited-slot memory and both original
    /// cells. Another distinct Controller member may already have edited its flags.
    pub(crate) fn edit_shells(
        &self,
        world: World<'_>,
        container: &Container,
        primary: &[u8],
        side: Option<&[u8]>,
        controller: Option<(Pos, &EntitySnapshot)>,
    ) -> Option<bool> {
        let key = *KEY.get()?;
        let latest = SAVED.get()?.read(&world, key)?;
        let mut archive = Archive::<&'static Storage>::decode(&latest)?;
        let current = archive.banks.get(&self.id)?;
        if current.data != self.bank().data
            || current.endpoints.get(&self.member)? != self.bank().endpoints.get(&self.member)?
        {
            return None;
        }
        // The archive CAS requires a changed revision. Its contents and endpoint
        // ownership do not change; no bank Items may be written into either shell.
        archive.allocate()?;
        let after = archive.encode()?;
        let mut cells = vec![multi_entity_cas::Participant {
            position: container.position,
            expected: &container.snapshot,
            replacement: primary,
        }];
        match (&container.other, side) {
            (Some((position, expected)), Some(replacement)) => {
                cells.push(multi_entity_cas::Participant {
                    position: *position,
                    expected,
                    replacement,
                });
            }
            (None, None) => {}
            _ => return None,
        }
        if let Some((position, expected)) = controller {
            cells.push(multi_entity_cas::Participant {
                position,
                expected,
                replacement: &expected.nbt,
            });
        }
        Some(multi_entity_cas::require_archive().ok()?.compare_archive(
            world,
            &cells,
            OutputArchive {
                key,
                expected: Some(&latest),
                replacement: &after,
            },
        ))
    }

    pub(crate) fn commit(
        &self,
        world: World<'_>,
        pos: Pos,
        cell: &EntitySnapshot,
        other: Option<&(Pos, EntitySnapshot)>,
        inventory: Inventory,
        native: Option<NativeMove<'_>>,
    ) -> Option<bool> {
        self.commit_using(world, pos, inventory, |edit| {
            Some(if let Some(request) = native {
                containers::require_guarded_archive_transfer()
                    .ok()?
                    .compare_carrier_at(
                        world,
                        request.position,
                        request.face,
                        request.slot,
                        request.state,
                        request.expected,
                        request.moved,
                        request.insert,
                        (pos, cell),
                        other.map(|(position, snapshot)| (*position, snapshot)),
                        edit,
                    )
            } else {
                let mut cells = vec![multi_entity_cas::Participant {
                    position: pos,
                    expected: cell,
                    replacement: &cell.nbt,
                }];
                if let Some((position, expected)) = other {
                    cells.push(multi_entity_cas::Participant {
                        position: *position,
                        expected,
                        replacement: &expected.nbt,
                    });
                }
                multi_entity_cas::require_archive()
                    .ok()?
                    .compare_archive(world, &cells, edit)
            })
        })
    }

    /// A fully disposed offer pays its exact native source while the linked
    /// member and its actual saved filter/cargo revision are only witnesses.
    pub(crate) fn commit_native_debit(
        &self,
        world: World<'_>,
        container: &Container,
        native: NativeMove<'_>,
    ) -> bool {
        self.commit_guarded_native_debit(world, native, &container.unchanged_participants())
    }

    pub(crate) fn commit_routed_native_debit(
        &self,
        world: World<'_>,
        container: &Container,
        controller: (Pos, &EntitySnapshot),
        native: NativeMove<'_>,
    ) -> bool {
        let mut guards = container.unchanged_participants();
        guards.push(Participant {
            position: controller.0,
            expected: controller.1,
            replacement: &controller.1.nbt,
        });
        self.commit_guarded_native_debit(world, native, &guards)
    }

    fn commit_guarded_native_debit(
        &self,
        world: World<'_>,
        native: NativeMove<'_>,
        guards: &[Participant<'_>],
    ) -> bool {
        let (Some(&key), Ok(debit)) = (KEY.get(), containers::require_guarded_archive_debit())
        else {
            return false;
        };
        !native.insert
            && debit.compare_at(
                world,
                native.position,
                native.face,
                native.slot,
                native.state,
                native.expected,
                native.moved,
                guards,
                containers::ArchiveWitness {
                    key,
                    expected: &self.before,
                },
            )
    }

    /// The paid adjacent vehicle can discard a full matching offer without
    /// manufacturing a different bank image or relaxing the owner's guards.
    pub(crate) fn commit_adjacent_debit(
        &self,
        container: &Container,
        vehicle: &containers::AdjacentInventory<'_>,
        movement: NativeMove<'_>,
    ) -> bool {
        let (Some(&key), Ok(debit)) = (KEY.get(), containers::require_adjacent_archive_debit())
        else {
            return false;
        };
        self.is_primary()
            && !movement.insert
            && debit.compare(
                vehicle,
                movement.slot,
                movement.expected,
                movement.moved,
                &container.unchanged_participants(),
                containers::ArchiveWitness {
                    key,
                    expected: &self.before,
                },
            )
    }

    /// The chosen adjacent vehicle slot and canonical bank pay together. The
    /// actual primary cells are only guards, including the far half of a pair.
    pub(crate) fn commit_adjacent_inventory(
        &self,
        world: World<'_>,
        container: &Container,
        inventory: Inventory,
        transfer: containers::AdjacentArchiveTransfer,
        vehicle: &containers::AdjacentInventory<'_>,
        movement: NativeMove<'_>,
    ) -> Option<bool> {
        if !self.is_primary() {
            return None;
        }
        let cells = container.unchanged_participants();
        self.commit_using(world, container.position, inventory, |archive| {
            Some(transfer.compare(
                vehicle,
                movement.slot,
                movement.expected,
                movement.moved,
                movement.insert,
                &cells,
                archive,
            ))
        })
    }
    /// Exchange a projected cargo slot through the same archive and native
    /// menu transaction as the player's cursor. The shell remains unchanged.
    pub(crate) fn commit_menu_cursor(
        &self,
        world: World<'_>,
        actor: Entity<'_>,
        container: &Container,
        inventory: Inventory,
        edit: multi_entity_cas::MenuEdit<'_>,
        debit: Option<MenuDebitOffer<'_>>,
    ) -> Option<bool> {
        self.commit_using_or(world, container.position, inventory, |settlement| {
            let cells = container.unchanged_participants();
            match settlement {
                BankSettlement::Edit(archive) => {
                    Some(multi_entity_cas::require_menu().ok()?.compare(
                        world,
                        actor,
                        multi_entity_cas::MenuEdit {
                            cells: &cells,
                            archive: Some(archive),
                            ..edit
                        },
                    ))
                }
                BankSettlement::Unchanged(archive) => Some(match debit {
                    Some(MenuDebitOffer::Hotbar {
                        ticket,
                        payer,
                        selected_stack,
                    }) => {
                        let offhand = payer.slot == u32::from(moddedmc_api::abi::MENU_SWAP_OFFHAND);
                        let request = multi_entity_cas::MenuHotbarDebitRequest {
                            menu: edit.menu,
                            ticket,
                            payer,
                            selected: edit.selected,
                            selected_stack,
                            members: &cells,
                            archive,
                        };
                        if offhand {
                            multi_entity_cas::require_menu_offhand_debit()
                                .ok()?
                                .compare(world, actor, request)
                        } else {
                            multi_entity_cas::require_menu_hotbar_debit()
                                .ok()?
                                .compare(world, actor, request)
                        }
                    }
                    Some(MenuDebitOffer::Cursor {
                        ticket,
                        selected_stack,
                    }) => multi_entity_cas::require_menu_cursor_debit().ok()?.compare(
                        world,
                        actor,
                        multi_entity_cas::MenuCursorDebitRequest {
                            menu: edit.menu,
                            ticket,
                            cursor: edit.cursor,
                            selected: edit.selected,
                            selected_stack,
                            members: &cells,
                            archive,
                        },
                    ),
                    None => false,
                }),
            }
        })
    }

    /// Finish a detached meal or medicine at the real primary. The shells
    /// authorize the source but never receive a second copy of its stock.
    pub(crate) fn commit_consumable(
        &self,
        world: World<'_>,
        target: Entity<'_>,
        container: &Container,
        inventory: Inventory,
        stack: &[u8],
        return_food_container: bool,
    ) -> Option<bool> {
        if !self.is_primary() {
            return None;
        }
        let native = moddedmc_api::interaction::require_placed_consumable_archive_cells().ok()?;
        let cells = container.unchanged_participants();
        self.commit_using(world, container.position, inventory, |archive| {
            Some(native.finish(world, target, stack, &cells, archive, return_food_container))
        })
    }

    /// Reserve both physical halves and the canonical bank while a real
    /// ground entity pays precisely the accepted part of its stack.
    pub(crate) fn commit_ground_item(
        &self,
        world: World<'_>,
        container: &Container,
        inventory: Inventory,
        transfer: moddedmc_api::stacks::GroundItemCells,
        offered: (Entity<'_>, &[u8], u32),
    ) -> Option<bool> {
        if !self.is_primary() {
            return None;
        }
        let cells = container.unchanged_participants();
        let (entity, bytes, count) = offered;
        self.commit_using(world, container.position, inventory, |archive| {
            Some(transfer.compare(
                world,
                entity,
                &cells,
                archive.key,
                bytes,
                count,
                archive.expected?,
                archive.replacement,
            ))
        })
    }
    /// An entirely discarded ground offer has no inventory change. Check
    /// the exact still-owned physical primary and the existing canonical
    /// image as witnesses, instead of creating a fake archive replacement.
    pub(crate) fn commit_ground_void(
        &self,
        world: World<'_>,
        container: &Container,
        debit: moddedmc_api::stacks::GroundArchiveDebit,
        offered: (Entity<'_>, &[u8], u32),
    ) -> Option<bool> {
        if !self.is_primary() {
            return None;
        }
        let cells = container.unchanged_participants();
        let [member] = cells.as_slice() else {
            return None;
        };
        let (entity, bytes, count) = offered;
        Some(debit.compare(
            world,
            entity,
            member,
            bytes,
            count,
            containers::ArchiveWitness {
                key: *KEY.get()?,
                expected: &self.before,
            },
        ))
    }

    /// Controller deposits can name any real player slot. Pay it and edit
    /// the canonical bank under the same guarded physical member snapshot.
    pub(crate) fn commit_controller_deposit(
        &self,
        world: World<'_>,
        actor: Entity<'_>,
        container: &Container,
        inventory: Inventory,
        slots: &[SlotEdit<'_>],
    ) -> Option<bool> {
        self.commit_using(world, container.position, inventory, |archive| {
            let cells = container.unchanged_participants();
            Some(multi_entity_cas::require_player().ok()?.compare_player(
                world,
                actor,
                slots,
                &cells,
                Some(archive),
            ))
        })
    }

    pub(crate) fn commit_front(
        &self,
        world: World<'_>,
        actor: Entity<'_>,
        cell: CellEdit<'_>,
        slots: &[SlotEdit<'_>],
        selected: u8,
        inventory: Inventory,
    ) -> Option<bool> {
        self.commit_using(world, cell.position, inventory, |edit| {
            Some(
                player_transactions::require_archive_cell_transfers()
                    .ok()?
                    .compare(
                        world,
                        actor,
                        ArchiveEdit {
                            key: edit.key,
                            expected: edit.expected,
                            replacement: edit.replacement,
                            slots,
                            selected: Some(selected),
                            selected_after: None,
                            cursor: None,
                            item: None,
                        },
                        cell,
                    ),
            )
        })
    }

    pub(crate) fn pay_front(
        &self,
        world: World<'_>,
        position: Pos,
        actor: Entity<'_>,
        inventory: Inventory,
        payout: &[u8],
    ) -> Option<bool> {
        // Called only by the live, ray-checked front attack after resolving
        // this exact member. The host settles debit, inventory and overflow
        // from one archive revision; there is no second player/drop step.
        self.commit_using(world, position, inventory, |edit| {
            Some(
                player_transactions::require_durable_overflow_give()
                    .ok()?
                    .give_archive(
                        world,
                        actor,
                        payout,
                        edit.key,
                        edit.expected?,
                        edit.replacement,
                    ),
            )
        })
    }

    pub(crate) fn commit_workshop_experience(
        &self,
        world: World<'_>,
        container: &Container,
        inventory: Inventory,
        capability: moddedmc_api::inventory_menu::ManagedContentExperience,
        change: &mut moddedmc_api::inventory_menu::ManagedChange<'_>,
        amount: u32,
    ) -> bool {
        self.commit_using(world, container.position, inventory, |edit| {
            Some(capability.commit(
                change,
                &container.unchanged_participants(),
                Some(edit),
                amount,
            ))
        })
        .unwrap_or(false)
    }

    fn commit_using(
        &self,
        world: World<'_>,
        pos: Pos,
        inventory: Inventory,
        persist: impl FnOnce(OutputArchive<'_>) -> Option<bool>,
    ) -> Option<bool> {
        self.commit_using_or(world, pos, inventory, |settlement| match settlement {
            BankSettlement::Edit(archive) => persist(archive),
            BankSettlement::Unchanged(_) => Some(false),
        })
    }

    fn commit_using_or(
        &self,
        world: World<'_>,
        pos: Pos,
        mut inventory: Inventory,
        persist: impl FnOnce(BankSettlement<'_>) -> Option<bool>,
    ) -> Option<bool> {
        let current = self.inventory()?;
        if inventory.capacity() != current.capacity() {
            return None;
        }
        let upgrades_changed = current.entity_data().get("UpgradeItems")
            != inventory.entity_data().get("UpgradeItems");
        crate::locking::copy_shell_settings(current.entity_data(), inventory.entity_data_mut());
        let saved = inventory.encode_bank(self.profile())?;
        let mut archive = self.archive.clone();
        let bank = archive.banks.get_mut(&self.id)?;
        if fastnbt::from_bytes::<Compound>(crate::inventory::bank_payload(&bank.data).0).ok()?
            == fastnbt::from_bytes::<Compound>(crate::inventory::bank_payload(&saved).0).ok()?
        {
            return persist(BankSettlement::Unchanged(containers::ArchiveWitness {
                key: *KEY.get()?,
                expected: &self.before,
            }));
        }
        bank.data = saved;
        let replacement = archive.encode()?;
        let committed = persist(BankSettlement::Edit(OutputArchive {
            key: *KEY.get()?,
            expected: Some(&self.before),
            replacement: &replacement,
        }))?;
        if committed {
            if upgrades_changed && self.is_primary() {
                crate::hopper_upgrades::changed(world, pos);
                sustenance_changed(world, pos);
                crate::magnets::changed(world, pos);
            }
            if self.profile().is_limited() {
                crate::limited_visual::changed(world, pos);
                world.update_comparator_output(pos);
            }
            self.refresh_peers(world, pos, upgrades_changed);
        }
        Some(committed)
    }

    fn refresh_peers(&self, world: World<'_>, origin: Pos, upgrades_changed: bool) {
        self.bank()
            .refresh_placed(world, self.id, Some(origin), upgrades_changed);
    }
}

impl Bank {
    /// Refresh only loaded cells that still bear their member mark. A carried
    /// mutation has no placed origin, so its existing viewers all get the update.
    fn refresh_placed(
        &self,
        world: World<'_>,
        group: u64,
        origin: Option<Pos>,
        upgrades_changed: bool,
    ) {
        let source = world.dimension_id();
        for (&member, endpoint) in &self.endpoints {
            if endpoint.carried {
                continue;
            }
            endpoint.in_loaded_dimension(world, |there| {
                for pos in endpoint.positions() {
                    let mark = Mark { group, member };
                    if (source != there.dimension_id() || Some(pos) != origin)
                        && live_marker(there, pos) == Some(mark)
                    {
                        if upgrades_changed && member == group {
                            crate::hopper_upgrades::changed(there, pos);
                            sustenance_changed(there, pos);
                            crate::magnets::changed(there, pos);
                        }
                        crate::pages::schedule_refresh(there, pos);
                        if self.profile.is_limited() {
                            crate::limited_visual::changed(there, pos);
                        }
                        there.update_comparator_output(pos);
                    }
                }
            });
        }
    }
}

fn sustenance_changed(world: World<'_>, pos: Pos) {
    crate::feeding::changed(world, pos);
    crate::alchemy::changed(world, pos);
}

fn live_marker(world: World<'_>, pos: Pos) -> Option<Mark> {
    let cell = world.entity_snapshot(pos)?;
    let data = fastnbt::from_bytes(&cell.nbt).ok()?;
    Mark::read(&data)
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let data = saved_data::require()?;
    multi_entity_cas::require_archive()?;
    player_transactions::require_archive_cell_transfers()?;
    let _ = SAVED.set(data);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = SAVED
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(registry, "linked_storage_banks")?;
    let _ = KEY.set(key);
    item::register(registry, key)?;
    let fluid = fluid::register(registry)?;
    item::register_crafting(registry, key, fluid)?;
    fluid::crafting::register_tiers(registry, fluid)
}

fn linker(stack: &Compound) -> Option<Linker> {
    linker_for(stack, WIRE)
}

fn linker_for(stack: &Compound, wire: &[u8; 4]) -> Option<Linker> {
    if filters::item_id(stack)? != ITEM {
        return None;
    }
    let bytes = filters::compound(stack, "components")
        .and_then(|parts| filters::compound(parts, "minecraft:custom_data"))
        .and_then(|custom| custom.get(DATA));
    match bytes {
        None => Some(Linker::Blank),
        Some(Value::ByteArray(bytes)) => {
            let bytes: Vec<_> = bytes.iter().map(|&byte| byte as u8).collect();
            let id = u64::from_le_bytes(bytes.strip_prefix(wire)?.try_into().ok()?);
            (id != 0).then_some(Linker::Bank(id))
        }
        Some(_) => None,
    }
}

fn count(stack: &Compound) -> Option<u32> {
    match stack.get("count")? {
        Value::Int(count) => u32::try_from(*count).ok().filter(|n| (1..=64).contains(n)),
        _ => None,
    }
}

fn counted(stack: &Compound, count: u32) -> Option<Vec<u8>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let mut stack = stack.clone();
    stack.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&stack).ok()
}

fn target(stack: &Compound, id: u64, wire: &[u8; 4]) -> Option<Compound> {
    let mut stack = stack.clone();
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let bytes = wire
        .iter()
        .copied()
        .chain(id.to_le_bytes())
        .map(|b| b as i8)
        .collect();
    custom.insert(DATA.into(), Value::ByteArray(ByteArray::new(bytes)));
    Some(stack)
}

fn pay(raw: &Compound, kind: Linker, id: u64, wire: &[u8; 4]) -> Option<HeldPayment> {
    let count = count(raw)?;
    match kind {
        Linker::Blank => {
            let item = counted(&target(raw, id, wire)?, 1)?;
            if count == 1 {
                Some(HeldPayment {
                    hand: item,
                    additional: None,
                })
            } else {
                Some(HeldPayment {
                    hand: counted(raw, count - 1)?,
                    additional: Some(item),
                })
            }
        }
        Linker::Bank(_) => Some(HeldPayment {
            hand: counted(raw, count - 1)?,
            additional: None,
        }),
    }
}

// Project the canonical name only into an actual newly bound singleton.
// The unchanged blank/charged stack remainder retains its physical components.
fn pay_for_bank<P: BankProfile>(
    archive: &Archive<P>,
    raw: &Compound,
    kind: Linker,
    mark: Mark,
    wire: &[u8; 4],
) -> Option<HeldPayment> {
    let mut payment = pay(raw, kind, mark.group, wire)?;
    if matches!(kind, Linker::Blank) && archive.supports_name(mark) {
        let name = archive.banks.get(&mark.group)?.display_name.as_deref();
        let bound = payment.additional.as_mut().unwrap_or(&mut payment.hand);
        *bound = crate::linker_presentation::named_target(std::mem::take(bound), name);
    }
    Some(payment)
}

/// The inventory tick supplies an ordinary live slot, not an archive shell.
/// Re-read its complete player image and journal only the canonical descriptor
/// after checking unique local and foreign custody. No stack is rewritten.
fn commit_observed_name(
    event: &moddedmc_api::carried_item_ticks::InventoryTick<'_>,
    raw: &[u8],
    key: moddedmc_api::saved_data::Key,
    before: &[u8],
    after: &[u8],
    conflicts: impl Fn(&[u8]) -> bool,
) -> Option<bool> {
    use moddedmc_api::player_transactions::{self, ArchiveEdit, SlotEdit, StackEdit};

    if before == after {
        return Some(false);
    }
    let transfers = player_transactions::require_archive_transfers().ok()?;
    let snapshot = transfers.snapshot(event.player)?;
    let current = snapshot.slots.get(usize::try_from(event.slot).ok()?)?;
    if current.as_slice() != raw
        && fastnbt::from_bytes::<Compound>(current).ok()?
            != fastnbt::from_bytes::<Compound>(raw).ok()?
    {
        return None;
    }
    if !conflicts(current)
        || snapshot
            .slots
            .iter()
            .chain([&snapshot.cursor])
            .filter(|stack| conflicts(stack))
            .count()
            != 1
        || !player_transactions::require_player_custody()
            .ok()?
            .foreign_clear(event.world, Some(event.player.id()), &conflicts)
    {
        return None;
    }
    let slots: Vec<_> = snapshot
        .slots
        .iter()
        .enumerate()
        .map(|(slot, stack)| {
            Some(SlotEdit {
                slot: u32::try_from(slot).ok()?,
                expected: stack,
                replacement: stack,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(transfers.compare(
        event.world,
        event.player,
        ArchiveEdit {
            key,
            expected: Some(before),
            replacement: after,
            slots: &slots,
            selected: Some(snapshot.selected),
            selected_after: None,
            cursor: Some(StackEdit {
                expected: &snapshot.cursor,
                replacement: &snapshot.cursor,
            }),
            item: None,
        },
    ))
}

// A valid owner with an unresolved presentation is distinct from an
// invalid carrier. It clears an obsolete label without creating authority.
struct ObservedName(Option<String>);

/// Observe the real ordinary player slot through the existing inventory tick.
/// Only changed metadata reaches the same archive/player witness transaction.
fn observe_carried_name<P: BankProfile>(
    event: &moddedmc_api::carried_item_ticks::InventoryTick<'_>,
    key: Key,
    marker: impl Fn(&Compound) -> Option<Mark>,
    authority: impl Fn(&Archive<P>, &Compound, Mark) -> Option<ObservedName>,
) -> Option<bool> {
    if event.count != 1 || event.slot > 40 || mobs::require().ok()?.game_mode(event.player)? != 0 {
        return None;
    }
    let raw = event.player.player_inventory_stack(event.slot)?;
    let carrier = decode_stack(&raw)?;
    if count(&carrier)? != 1 || filters::item_id(&carrier) != Some(event.item) {
        return None;
    }
    let mark = marker(&carrier)?;
    if mark.member != mark.group {
        return None;
    }
    let before = SAVED.get()?.read(&event.world, key)?;
    let mut archive = Archive::<P>::decode(&before)?;
    if !archive.supports_name(mark) {
        return None;
    }
    let ObservedName(name) = authority(&archive, &carrier, mark)?;
    if archive.banks.get(&mark.group)?.display_name == name {
        return Some(false);
    }
    archive.remember_primary_name(mark, name);
    commit_observed_name(event, &raw, key, &before, &archive.encode()?, |candidate| {
        decode_stack(candidate).as_ref().and_then(&marker) == Some(mark)
    })
}

// Core's placed-use cues are presentation of the already paid decision,
// never part of choosing/claiming a linked bank or dispatching another use.
enum FieldLinkFeedback<'a> {
    Committed(Pos),
    Refused(&'a str),
}

fn field_link_feedback(
    world: World<'_>,
    player: moddedmc_api::Player<'_>,
    outcome: FieldLinkFeedback<'_>,
) {
    let effects = moddedmc_api::effects::require().ok();
    let source = moddedmc_api::effects::SOUND_PLAYERS;
    match outcome {
        FieldLinkFeedback::Committed(pos) => {
            if let Some(effects) = effects {
                let center = [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5);
                effects.play_sound(
                    world,
                    center,
                    "minecraft:entity.enderman.teleport",
                    source,
                    0.5,
                    1.15,
                );
                effects.particles(world, "minecraft:witch", center, [0.2, 0.25, 0.2], 0.01, 8);
            }
        }
        FieldLinkFeedback::Refused(reason) => {
            if let Some(effects) = effects {
                let p = player.position();
                effects.play_sound(
                    world,
                    [p.x, p.y, p.z],
                    "minecraft:block.note_block.bass",
                    source,
                    1.0,
                    0.7,
                );
            }
            player.action_bar(reason);
        }
    }
}

fn in_reach(actor: Entity<'_>, position: Pos) -> bool {
    actor
        .as_player()
        .is_some_and(|player| crate::within_storage_reach(&player, position))
}

pub(crate) fn use_tool(
    event: &mut UseBlock<'_>,
    snapshot: &EntitySnapshot,
    linked: bool,
) -> Option<BlockUseResult> {
    if !event.with_item {
        return None;
    }
    let raw = event.stack.read()?;
    let item = decode_stack(&raw)?;
    let id = filters::item_id(&item)?;
    let gesture = if id == ITEM {
        Gesture::Linker
    } else if linked && tiers::upgrade_path(id).is_some() {
        Gesture::Tier
    } else {
        return None;
    };
    let schedule = || {
        let actor = event.player?;
        if !actor.may_build() || !in_reach(actor, event.position) {
            return None;
        }
        let player = actor.as_player()?;
        if matches!(gesture, Gesture::Linker) && (linker(&item).is_none() || count(&item).is_none())
        {
            field_link_feedback(
                event.world,
                player,
                FieldLinkFeedback::Refused(
                    "That Ender Linker belongs to a different storage family.",
                ),
            );
            return None;
        }
        enqueue(event, snapshot, gesture, raw)
    };
    Some(if schedule().is_some() {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn use_front(
    event: &UseBlock<'_>,
    snapshot: &EntitySnapshot,
    shell: &Storage,
) -> Option<BlockUseResult> {
    let (front, raw) = crate::limited::front_gesture(event, snapshot, shell)?;
    let _ = enqueue(event, snapshot, Gesture::Limited(front), raw);
    // A recognized front click must not fall through into placing the item.
    Some(BlockUseResult::Consume)
}

fn enqueue(
    event: &UseBlock<'_>,
    snapshot: &EntitySnapshot,
    gesture: Gesture,
    raw: Vec<u8>,
) -> Option<()> {
    let targets = if matches!(gesture, Gesture::Tier) {
        vec![TierTarget::from(&Container::load(
            event.world,
            event.position,
        )?)?]
    } else {
        Vec::new()
    };
    queue(event, snapshot, gesture, raw, (targets, Vec::new()))
}

pub(crate) fn queue_controller(
    event: &UseBlock<'_>,
    clicked: &EntitySnapshot,
    raw: Vec<u8>,
    linked_targets: Vec<TierTarget>,
    refusals: Vec<String>,
) -> Option<()> {
    queue(
        event,
        clicked,
        Gesture::ControllerTier,
        raw,
        (linked_targets, refusals),
    )
}

fn queue(
    event: &UseBlock<'_>,
    snapshot: &EntitySnapshot,
    gesture: Gesture,
    raw: Vec<u8>,
    tier: (Vec<TierTarget>, Vec<String>),
) -> Option<()> {
    queue_at(
        (event.world, event.player?, event.main_hand),
        event.position,
        snapshot,
        gesture,
        raw,
        tier,
    )
}

fn queue_at(
    (world, actor, main_hand): (World<'_>, Entity<'_>, bool),
    position: Pos,
    snapshot: &EntitySnapshot,
    gesture: Gesture,
    raw: Vec<u8>,
    (linked_targets, prior_tier_refusals): (Vec<TierTarget>, Vec<String>),
) -> Option<()> {
    if !actor.may_build() || !in_reach(actor, position) {
        return None;
    }
    let slot = if main_hand {
        u8::try_from(actor.player_selected_slot()?)
            .ok()
            .filter(|slot| *slot < 9)?
    } else {
        40
    };
    let column =
        if matches!(gesture, Gesture::FluidLink) && crate::tanks::is_group_data(&snapshot.nbt) {
            crate::tanks::packing_cells(world, position, false)?
                .into_iter()
                .map(|(p, c)| (p, c.incarnation))
                .collect()
        } else {
            Vec::new()
        };
    let request = Request {
        gesture,
        column,
        linked_targets,
        prior_tier_refusals,
        uuid: mobs::require().ok()?.uuid(actor)?,
        position,
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        slot,
        raw,
    };
    let mut pending = REQUESTS.try_lock().ok()?;
    let queue = pending.entry((world.id(), actor.id())).or_default();
    if matches!(gesture, Gesture::Limited(_)) {
        // Preserve the first and second native click even if both arrived
        // before the next content tick. Normal clients need no longer queue.
        if queue.len() >= 2 {
            return None;
        }
    } else {
        queue.clear();
    }
    queue.push(request);
    PENDING.store(true, Ordering::Release);
    Some(())
}

pub(crate) fn tick(world: World<'_>) {
    relocate_carried(world);
    if !PENDING.load(Ordering::Acquire) {
        return;
    }
    let Ok(entities) = entities::require() else {
        return;
    };
    let pending = {
        let Ok(mut requests) = REQUESTS.try_lock() else {
            return;
        };
        if requests.is_empty() {
            return;
        }
        let ids: Vec<_> = requests
            .keys()
            .filter(|(w, _)| *w == world.id())
            .copied()
            .collect();
        let pending = ids
            .into_iter()
            .filter_map(|key| Some((key.1, requests.remove(&key)?)))
            .collect::<Vec<_>>();
        PENDING.store(!requests.is_empty(), Ordering::Release);
        pending
    };
    for (id, requests) in pending {
        entities.with_entity(world, id, |actor| {
            let Some(player) = actor.as_player() else {
                return;
            };
            for request in requests {
                let gesture = request.gesture;
                let clicked = request.position;
                let Some((selected, hand)) = live_request_hand(actor, &request) else {
                    continue;
                };
                let refusal = field_refusal_if_live(world, &request, &hand);
                let completed = establish(world, actor, request, selected, hand).is_some();
                if completed
                    && matches!(gesture, Gesture::Linker)
                    && let Some(source) = Container::load(world, clicked)
                    && source.is_tick_owner()
                {
                    sustenance_changed(world, source.position);
                    crate::cooking::changed(world, source.position);
                }
                if completed && matches!(gesture, Gesture::Linker) {
                    crate::magnets::changed(world, clicked);
                }
                match (gesture, completed) {
                    (Gesture::Linker | Gesture::FluidLink, true) => {
                        field_link_feedback(world, player, FieldLinkFeedback::Committed(clicked));
                    }
                    (Gesture::Linker | Gesture::FluidLink, false) => {
                        if let Some(reason) = refusal {
                            field_link_feedback(world, player, FieldLinkFeedback::Refused(reason));
                        }
                    }
                    (Gesture::Tier, true) => player.action_bar("Linked storage tier upgraded."),
                    // Tier refusals and other managed gestures give their own feedback.
                    _ => {}
                }
            }
        });
    }
}

fn destination(
    actor: Entity<'_>,
    selected: u8,
    source: u8,
    raw: &[u8],
) -> Option<(u8, Vec<u8>, Vec<u8>)> {
    let item = decode_stack(raw)?;
    let api = API.get()?;
    let max = api.stacks.info(raw)?.max_count;
    [selected, 40u8]
        .into_iter()
        .chain(0..36)
        .filter(|&i| i != source)
        .find_map(|slot| {
            let before = actor.player_inventory_stack(u32::from(slot))?;
            let old = decode_stack(&before)?;
            let amount = count(&old)?;
            if amount >= max || counted(&old, 1).and_then(|raw| decode_stack(&raw))? != item {
                return None;
            }
            Some((slot, before, counted(&item, amount + 1)?))
        })
        .or_else(|| {
            (0..36).filter(|&i| i != source).find_map(|slot| {
                let before = actor
                    .player_inventory_stack(u32::from(slot))
                    .unwrap_or_default();
                before.is_empty().then_some((slot, before, raw.to_vec()))
            })
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Compatibility {
    Standard,
    Limited(usize),
}

fn compatibility(storage: &Storage) -> Option<Compatibility> {
    if storage.is_limited() {
        Some(Compatibility::Limited(storage.slots))
    } else {
        // These carriers share a standard key. The primary profile still
        // controls the canonical bank's admission rules.
        matches!(
            storage.family,
            Family::Barrel | Family::Chest | Family::Shulker
        )
        .then_some(Compatibility::Standard)
    }
}

fn compatible(left: &Storage, right: &Storage) -> bool {
    compatibility(left).is_some_and(|key| Some(key) == compatibility(right))
}

fn live_request_hand(actor: Entity<'_>, request: &Request) -> Option<(u8, Vec<u8>)> {
    let selected = u8::try_from(actor.player_selected_slot()?).ok()?;
    if (request.slot != 40 && request.slot != selected)
        || !actor.may_build()
        || !in_reach(actor, request.position)
        || mobs::require().ok()?.uuid(actor)? != request.uuid
    {
        return None;
    }
    let hand = actor
        .player_inventory_stack(u32::from(request.slot))
        .unwrap_or_default();
    Some((selected, hand))
}

fn field_refusal_if_live(world: World<'_>, request: &Request, hand: &[u8]) -> Option<&'static str> {
    let reason = match request.gesture {
        Gesture::FluidLink => "Could not link this tank. Check its contents and the Linker.",
        Gesture::Linker => {
            "Could not link this storage. Check the type, contents and your inventory."
        }
        _ => return None,
    };
    // A switched hand or replaced block is a lost observation, not a
    // refusal by the same endpoint. Do not announce it to the player.
    let cell = world.entity_snapshot(request.position)?;
    (cell.state == request.state
        && cell.incarnation == request.incarnation
        && decode_stack(hand)? == decode_stack(&request.raw)?)
    .then_some(reason)
}

fn establish(
    world: World<'_>,
    actor: Entity<'_>,
    request: Request,
    selected: u8,
    hand_now: Vec<u8>,
) -> Option<()> {
    let Request {
        gesture,
        column,
        linked_targets,
        prior_tier_refusals,
        position,
        state,
        incarnation,
        slot,
        raw,
        ..
    } = request;
    if matches!(
        gesture,
        Gesture::FluidLink
            | Gesture::FluidUpgrade
            | Gesture::FluidContainer
            | Gesture::CarriedFluid
            | Gesture::CarriedProvider(_)
    ) {
        return fluid::apply(
            world,
            actor,
            &raw,
            &hand_now,
            FluidClick {
                gesture,
                position,
                state,
                incarnation,
                slot,
                selected,
            },
            &column,
        );
    }
    if matches!(gesture, Gesture::ControllerTier) {
        // An archived bank transaction is handled on the content tick, like
        // a direct Ender Linker interaction. Recheck the actual clicked
        // Controller, the precise hand, and membership; never pay a stale target.
        let clicked = world.entity_snapshot(position)?;
        if clicked.state != state
            || clicked.incarnation != incarnation
            || !crate::controller::is_controller(state)
            || decode_stack(&raw)? != decode_stack(&hand_now)?
        {
            return None;
        }
        let reachable = crate::controller::network(world, position, &clicked.nbt);
        let mut failures = prior_tier_refusals;
        for target in linked_targets {
            let pos = target.position;
            if !reachable.contains(&pos)
                && !target
                    .other
                    .is_some_and(|(other, _)| reachable.contains(&other))
            {
                continue;
            }
            let Some(container) = Container::load(world, pos) else {
                continue;
            };
            if TierTarget::from(&container).as_ref() != Some(&target)
                || !container.shared_bank().is_some_and(SharedBank::is_primary)
            {
                continue;
            }
            let Some(raw) = actor.player_inventory_stack(u32::from(slot)) else {
                break;
            };
            let Some(stack) = decode_stack(&raw) else {
                break;
            };
            tiers::record_refusal(
                &mut failures,
                grow(
                    world,
                    actor,
                    &container,
                    HeldTier {
                        slot,
                        selected,
                        raw: &raw,
                        stack,
                    },
                ),
            );
        }
        if !failures.is_empty() {
            tiers::feedback_to(actor, &failures.join("; "));
        }
        return Some(());
    }
    let container = Container::load(world, position)?;
    let clicked = container.cell_at(position)?;
    if clicked.state != state
        || clicked.incarnation != incarnation
        || compatibility(container.storage).is_none()
        || (crate::compression::blocks_fallback(container.data())
            && !match gesture {
                Gesture::Linker => container
                    .inventory()
                    .is_some_and(|i| crate::compression::admits_transfer(&container, &i)),
                // grow validates the paid ranges before it edits the archive.
                Gesture::Tier => true,
                _ => false,
            })
        || (container.other.is_some() && !matches!(gesture, Gesture::Linker | Gesture::Tier))
    {
        return None;
    }
    if let Gesture::Limited(front) = gesture {
        return crate::limited::apply_linked_front(
            world,
            actor,
            &container,
            front,
            crate::limited::FrontHand {
                slot,
                selected,
                clicked: &raw,
                current: &hand_now,
            },
        )
        .filter(|committed| *committed)
        .map(|_| ());
    }
    let original = decode_stack(&raw)?;
    if original != decode_stack(&hand_now)? {
        return None;
    }
    if matches!(gesture, Gesture::Tier) {
        if linked_targets.first() != Some(&TierTarget::from(&container)?) {
            return None;
        }
        return match grow(
            world,
            actor,
            &container,
            HeldTier {
                slot,
                selected,
                raw: &hand_now,
                stack: original,
            },
        ) {
            tiers::Attempt::Applied => Some(()),
            tiers::Attempt::Refused(reason) => {
                tiers::feedback_to(actor, &reason);
                None
            }
            tiers::Attempt::NotApplied => None,
        };
    }
    let kind = linker(&original)?;
    let data = SAVED.get()?;
    let key = *KEY.get()?;
    let before = data.read(&world, key);
    let mut archive = match &before {
        Some(raw) => Archive::<&'static Storage>::decode(raw)?,
        None => Archive::default(),
    };
    let mut physical: Compound = fastnbt::from_bytes(&container.snapshot.nbt).ok()?;
    let existing = Mark::read(&physical);
    let endpoint =
        Endpoint::at(world, container.position)?.paired(container.other.as_ref().map(|(p, _)| *p));
    let other = container.other.as_ref();
    if let Some((_, cell)) = other {
        // Joining normally moves physical upgrades to the main half. An older
        // or incomplete pair may still have a paid upgrade on its tail; merging
        // its stock must never erase that separately owned upgrade.
        let tail: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
        if !empty_list(&tail, "UpgradeItems") {
            return None;
        }
    }
    let mark = match (kind, existing) {
        (Linker::Blank, Some(mark)) => {
            if !archive
                .banks
                .get(&mark.group)?
                .endpoints
                .get(&mark.member)?
                .admits(world, container.position)
            {
                return None;
            }
            archive.allocate()?;
            mark
        }
        (Linker::Blank, None) => {
            let mut canonical = container.inventory()?;
            let count = canonical.capacity();
            crate::upgrade_slots::save_inventory(
                container.storage,
                canonical.entity_data_mut(),
                count,
            );
            let saved = canonical.encode_bank(container.storage)?;
            archive.add(container.storage, saved, endpoint)?
        }
        (Linker::Bank(id), None) => {
            let member = archive.allocate()?;
            let bank = archive.banks.get_mut(&id)?;
            if !compatible(bank.profile, container.storage)
                || bank
                    .endpoints
                    .values()
                    .any(|current| current.blocks_enrollment(&endpoint))
            {
                return None;
            }
            let inventory = container.inventory()?;
            if inventory.occupied().next().is_some()
                || !crate::stack_upgrades::installed(inventory.entity_data()).is_empty()
            {
                return None;
            }
            bank.endpoints.insert(member, endpoint);
            Mark { group: id, member }
        }
        (Linker::Bank(_), Some(_)) => return None,
    };
    if matches!(kind, Linker::Blank)
        && archive.banks.get(&mark.group)?.profile.id == container.storage.id
    {
        archive.remember_primary_name(mark, crate::names::linked_display_name(&physical, None));
    }
    physical.remove("Items");
    physical.remove("UpgradeItems");
    crate::compression::clear_shell_mode(&mut physical);
    mark.write(&mut physical)?;
    if other.is_some() {
        physical.insert(PAIRED.into(), Value::Byte(1));
    }
    let physical = fastnbt::to_bytes(&physical).ok()?;
    let payment = pay_for_bank(&archive, &original, kind, mark, WIRE)?;
    let mut slots = vec![SlotEdit {
        slot: u32::from(slot),
        expected: &hand_now,
        replacement: &payment.hand,
    }];
    let extra = payment
        .additional
        .as_ref()
        .map(|extra| destination(actor, selected, slot, extra));
    if matches!(extra, Some(None)) {
        return None;
    }
    if let Some(Some((slot, before, after))) = &extra {
        slots.push(SlotEdit {
            slot: u32::from(*slot),
            expected: before,
            replacement: after,
        });
    }
    let replacement = archive.encode()?;
    if let Some((side, snapshot)) = other {
        let mut side_after: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        side_after.remove("Items");
        side_after.remove("UpgradeItems");
        mark.write_key(&mut side_after, SIDE)?;
        let side_after = fastnbt::to_bytes(&side_after).ok()?;
        return multi_entity_cas::require_player()
            .ok()?
            .compare_player(
                world,
                actor,
                &slots,
                &[
                    multi_entity_cas::Participant {
                        position: container.position,
                        expected: &container.snapshot,
                        replacement: &physical,
                    },
                    multi_entity_cas::Participant {
                        position: *side,
                        expected: snapshot,
                        replacement: &side_after,
                    },
                ],
                Some(OutputArchive {
                    key,
                    expected: before.as_deref(),
                    replacement: &replacement,
                }),
            )
            .then_some(());
    }
    player_transactions::require_archive_cell_transfers()
        .ok()?
        .compare(
            world,
            actor,
            ArchiveEdit {
                key,
                expected: before.as_deref(),
                replacement: &replacement,
                slots: &slots,
                selected: Some(selected),
                selected_after: None,
                cursor: None,
                item: None,
            },
            CellEdit {
                position,
                state,
                incarnation,
                expected: Some(&container.snapshot.nbt),
                replacement_state: state,
                replacement: Some(&physical),
            },
        )
        .then_some(())
}

struct HeldTier<'a> {
    slot: u8,
    selected: u8,
    raw: &'a [u8],
    stack: Compound,
}

fn grow(
    world: World<'_>,
    actor: Entity<'_>,
    container: &Container,
    hand: HeldTier<'_>,
) -> tiers::Attempt {
    use tiers::Attempt::{Applied, NotApplied, Refused};

    let Some(current) = crate::storage(container.snapshot.state) else {
        return NotApplied;
    };
    let Some(next) = tiers::target(current, &hand.stack) else {
        return NotApplied;
    };
    let Some(bank) = container.shared_bank() else {
        return NotApplied;
    };
    if !bank.is_primary() {
        return Refused(tiers::LINKED_PRIMARY_ONLY.into());
    }
    if current.id != bank.profile().id
        || next.slots <= current.slots && next.multiplier <= current.multiplier
    {
        return NotApplied;
    }
    let Some(mode @ (0 | 1)) = mobs::require().ok().and_then(|api| api.game_mode(actor)) else {
        return NotApplied;
    };
    if tiers::has_viewer(world, container) {
        return Refused(tiers::OPEN_STORAGE.into());
    }
    let cost = if container.other.is_some() { 2 } else { 1 };
    let Some(next_hand) = tiers::paid_hand(hand.raw, hand.stack.clone(), cost, mode == 1) else {
        return tiers::insufficient(&hand.stack, cost);
    };
    let Some(plan) = grown_bank(world, container, (current, next)) else {
        return Refused(tiers::DOES_NOT_FIT.into());
    };
    if settle_growth(world, actor, container, hand, &next_hand, plan).is_some() {
        Applied
    } else {
        NotApplied
    }
}

struct GrownBank {
    current: &'static Storage,
    next: &'static Storage,
    archive: Vec<u8>,
}

fn grown_bank(
    world: World<'_>,
    container: &Container,
    (current, next): (&'static Storage, &'static Storage),
) -> Option<GrownBank> {
    let bank = container.shared_bank()?;
    let position = container.position;
    let cells = 1 + usize::from(container.other.is_some());
    if (cells == 2) != crate::double_chests::is_double(container.snapshot.state)
        || bank.bank().endpoints.get(&bank.member)?
            != &Endpoint::at(world, position)?.paired(container.other.as_ref().map(|(pos, _)| *pos))
    {
        return None;
    }

    // The shared inventory grows separately from the empty physical shell.
    // Both receive the new profile, but only the bank ever owns the cargo.
    let mut canonical = bank.inventory()?;
    let old_limit = if crate::compression::has_mode(canonical.entity_data()) {
        if !crate::compression::admits_view(container, &canonical) {
            return None;
        }
        Some(crate::stack_upgrades::base_limit(
            current,
            canonical.entity_data(),
        ))
    } else {
        None
    };
    let per_cell = tiers::resize_inventory(&mut canonical, current, next, cells)?;
    // The bank has one contiguous slot space, while each body retains only its
    // local profile. Never reopen a truncated bank under a saved one-cell width.
    let total = per_cell.checked_mul(cells)?;
    crate::upgrade_slots::save_inventory(next, canonical.entity_data_mut(), total);
    if let Some(old) = old_limit {
        let data = canonical.entity_data();
        if !crate::compression::active_for_capacity(next, data, total) {
            return None;
        }
        let new = crate::stack_upgrades::base_limit(next, data);
        crate::compression::resize(world, &mut canonical, old, new)?;
    }
    let mut archive = bank.archive.clone();
    let stored = archive.banks.get_mut(&bank.id)?;
    stored.profile = next;
    // An observed paid primary tier change can retain an explicit custom
    // name. An unresolved material-specific default has no label.
    if cells == 1 && !next.is_limited() {
        let physical = fastnbt::from_bytes::<Compound>(&container.snapshot.nbt).ok()?;
        stored.display_name = crate::names::linked_display_name(&physical, None);
    }
    canonical.set_location(next.id, position);
    stored.data = canonical.encode_bank(next)?;
    Some(GrownBank {
        current,
        next,
        archive: archive.encode()?,
    })
}

fn settle_growth(
    world: World<'_>,
    actor: Entity<'_>,
    container: &Container,
    hand: HeldTier<'_>,
    next_hand: &[u8],
    GrownBank {
        current,
        next,
        archive: replacement,
    }: GrownBank,
) -> Option<()> {
    let bank = container.shared_bank()?;
    let cell = &container.snapshot;
    let position = container.position;
    let destination = tiers::upgrade_state(cell.state, current, next)?;
    let shell = |position, snapshot: &EntitySnapshot| -> Option<Vec<u8>> {
        let mut physical = Inventory::read_storage(&snapshot.nbt, current)?;
        if physical.occupied().next().is_some()
            || !crate::stack_upgrades::installed(physical.entity_data()).is_empty()
        {
            return None;
        }
        tiers::resize_inventory(&mut physical, current, next, 1)?;
        physical.encode_at(next.id, position)
    };
    let primary = shell(position, cell)?;
    let slots = [SlotEdit {
        slot: u32::from(hand.slot),
        expected: hand.raw,
        replacement: next_hand,
    }];
    let key = *KEY.get()?;
    if let Some((other, side)) = &container.other {
        if actor.player_selected_slot()? != u32::from(hand.selected) {
            return None;
        }
        let tail = shell(*other, side)?;
        multi_entity_cas::require_player_replacement()
            .ok()?
            .replace(
                world,
                actor,
                &slots,
                &[
                    moddedmc_api::block_output::CellEdit {
                        position,
                        state: cell.state,
                        incarnation: cell.incarnation,
                        expected: Some(&cell.nbt),
                        replacement_state: destination,
                        replacement: Some(&primary),
                    },
                    moddedmc_api::block_output::CellEdit {
                        position: *other,
                        state: side.state,
                        incarnation: side.incarnation,
                        expected: Some(&side.nbt),
                        replacement_state: tiers::upgrade_state(side.state, current, next)?,
                        replacement: Some(&tail),
                    },
                ],
                Some(OutputArchive {
                    key,
                    expected: Some(&bank.before),
                    replacement: &replacement,
                }),
            )
            .then_some(())?;
        world.update_comparator_output(*other);
        crate::hopper_upgrades::changed(world, *other);
        crate::tier_visual::refresh(world, *other);
    } else {
        player_transactions::require_archive_cell_transfers()
            .ok()?
            .compare(
                world,
                actor,
                ArchiveEdit {
                    key,
                    expected: Some(&bank.before),
                    replacement: &replacement,
                    slots: &slots,
                    selected: Some(hand.selected),
                    selected_after: None,
                    cursor: None,
                    item: None,
                },
                CellEdit {
                    position,
                    state: cell.state,
                    incarnation: cell.incarnation,
                    expected: Some(&cell.nbt),
                    replacement_state: destination,
                    replacement: Some(&primary),
                },
            )
            .then_some(())?;
    }
    world.update_comparator_output(position);
    crate::hopper_upgrades::changed(world, position);
    crate::tier_visual::refresh(world, position);
    bank.refresh_peers(world, position, false);
    Some(())
}

/// Called by the native paid placement path only. The item must carry the
/// same membership as the freshly restored portable block entity.
pub(crate) fn placed(event: &BlockItemPlaced<'_>) {
    let schedule = || {
        let original = decode_stack(event.original)?;
        let components = filters::compound(&original, "components")?;
        let custom = filters::compound(components, "minecraft:custom_data")?;
        let payload = filters::compound(custom, PORTABLE)?;
        let cell = event.world.entity_snapshot(event.position)?;
        let mut saved = fastnbt::from_bytes(&cell.nbt).ok()?;
        let is_fluid = crate::tanks::is_state(cell.state);
        let mark = if is_fluid {
            if !event.player.may_build() || mobs::require().ok()?.game_mode(event.player)? != 0 {
                return None;
            }
            let mark = fluid::mark(payload)?;
            if fluid::mark(&saved) != Some(mark) {
                return None;
            }
            // The actual released Tank placement copies the physical item's
            // custom name. Reuse the paid packed-name projection for this
            // direct marked singleton, before the existing relocation runs.
            if let Some(id) = crate::tanks::link_state_profile(cell.state)
                && filters::item_id(&original) == Some(id)
                && filters::item_id(payload) == Some(id)
                && filters::item_id(&saved) == Some(id)
            {
                let block = [id];
                if crate::names::packed(&block).place(id, &original, &mut saved)
                    && let Ok(bytes) = fastnbt::to_bytes(&saved)
                {
                    event.world.compare_entity(event.position, &cell, &bytes);
                }
            }
            mark
        } else {
            let mark = Mark::read(payload)?;
            if Mark::read(&saved)? != mark || compatibility(crate::storage(cell.state)?).is_none() {
                return None;
            }
            mark
        };
        let placement = CarriedPlacement {
            mark,
            fluid: is_fluid,
            incarnation: cell.incarnation,
            attempts: RELOCATE_ATTEMPTS,
        };
        let mut carried = CARRIED.lock().ok()?;
        carried.insert((event.world.id(), event.position), placement);
        HAS_CARRIED.store(true, Ordering::Release);
        Some(())
    };
    let _ = schedule();
}

fn relocate_carried(world: World<'_>) {
    if !HAS_CARRIED.load(Ordering::Acquire) {
        return;
    }
    let relocations = {
        let Ok(mut queue) = CARRIED.lock() else {
            return;
        };
        let positions = queue
            .keys()
            .filter(|(id, _)| *id == world.id())
            .copied()
            .collect::<Vec<_>>();
        let relocations = positions
            .into_iter()
            .filter_map(|key| Some((key.1, queue.remove(&key)?)))
            .collect::<Vec<_>>();
        HAS_CARRIED.store(!queue.is_empty(), Ordering::Release);
        relocations
    };
    for (position, placement) in relocations {
        let result = if placement.fluid {
            fluid::relocate(world, position, placement)
        } else {
            relocate(world, position, placement)
        };
        if let Some(retry) = placement.retry_after(result)
            && let Ok(mut queue) = CARRIED.lock()
        {
            // A newer paid placement at this position owns the slot. Otherwise
            // re-read the archive next tick, but never retarget the native cell.
            queue.entry((world.id(), position)).or_insert(retry);
            HAS_CARRIED.store(true, Ordering::Release);
        }
    }
}

/// Some(false) is the single retriable outcome: an exact archive/cell compare
/// lost after observation. Invalid or replaced placements return None.
fn relocate(world: World<'_>, position: Pos, placement: CarriedPlacement) -> Option<bool> {
    let cell = world.entity_snapshot(position)?;
    let mark = placement.mark;
    let saved: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
    if cell.incarnation != placement.incarnation || Mark::read(&saved)? != mark {
        return None;
    }
    let key = *KEY.get()?;
    let before = SAVED.get()?.read(&world, key)?;
    let mut archive = Archive::<&'static Storage>::decode(&before)?;
    let bank = archive.banks.get_mut(&mark.group)?;
    if !compatible(bank.profile, crate::storage(cell.state)?) {
        return None;
    }
    let previous = bank.endpoints.get_mut(&mark.member)?;
    let endpoint = Endpoint::at(world, position)?;
    let current = previous.admits(world, position);
    if !current
        && !previous.carried
        && (previous.dimension != endpoint.dimension
            || previous
                .positions()
                .any(|pos| live_marker(world, pos) == Some(mark)))
    {
        return None;
    }
    let limited = bank.profile.is_limited();
    let name = crate::names::linked_display_name(&saved, None);
    let name_changed = mark.member == mark.group
        && !bank.profile.is_limited()
        && bank.profile.id == crate::storage(cell.state)?.id
        && previous.partner.is_none()
        && previous.height == 1
        && bank.display_name != name;
    if current && !name_changed {
        return Some(true);
    }
    if !current {
        *previous = endpoint;
    }
    if name_changed {
        bank.display_name = name;
    }
    let replacement = archive.encode()?;
    let committed = multi_entity_cas::require_archive().ok()?.compare_archive(
        world,
        &[multi_entity_cas::Participant {
            position,
            expected: &cell,
            replacement: &cell.nbt,
        }],
        OutputArchive {
            key,
            expected: Some(&before),
            replacement: &replacement,
        },
    );
    if committed {
        if mark.member == mark.group {
            crate::hopper_upgrades::changed(world, position);
        }
        if limited {
            crate::limited_visual::changed(world, position);
        }
        world.update_comparator_output(position);
    }
    Some(committed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_occupancy_includes_dimension_and_preserves_future_wire_fences() {
        let home = Endpoint {
            carried: false,
            dimension: "minecraft:overworld".into(),
            position: [2, 80, 7],
            partner: None,
            height: 2,
        };
        let mut remote = home.clone();
        remote.dimension = "minecraft:the_nether".into();
        assert!(!home.blocks_enrollment(&remote));
        remote.dimension = home.dimension.clone();
        remote.position[1] += 1;
        assert!(home.blocks_enrollment(&remote));
        let mut portable = home.clone();
        portable.carried = true;
        assert!(!portable.blocks_enrollment(&remote));
        portable.dimension = "!future|minecraft:overworld".into();
        assert!(portable.blocks_enrollment(&remote));
    }

    #[test]
    fn only_column_banks_hide_their_contents_and_geometry_from_single_tank_readers() {
        let plain = Endpoint {
            carried: false,
            dimension: "minecraft:overworld".into(),
            position: [2, 80, 7],
            partner: None,
            height: 1,
        };
        let mut column = plain.clone();
        column.height = 3;
        let stored=fastnbt::to_bytes(&fastnbt::nbt!({"id":"sophisticatedstorage:tank","linkedTankBankHeight":3_i8,"tankFluid":{"id":"minecraft:water","amount":17000}})).unwrap();
        let mut archive = Archive::<&'static str>::default();
        let marker = archive
            .add("sophisticatedstorage:tank", stored.clone(), column.clone())
            .unwrap();
        let remote = archive.allocate().unwrap();
        archive
            .banks
            .get_mut(&marker.group)
            .unwrap()
            .endpoints
            .insert(remote, plain.clone());
        let ordinary =
            fastnbt::to_bytes(&fastnbt::nbt!({"id":"sophisticatedstorage:tank"})).unwrap();
        let old_bank = archive
            .add("sophisticatedstorage:tank", ordinary.clone(), plain.clone())
            .unwrap();
        let wire = archive.encode().unwrap();
        let raw: Compound = fastnbt::from_bytes(&wire).unwrap();
        let Some(Value::List(banks)) = raw.get("Banks") else {
            panic!("bank list")
        };
        let Value::Compound(first) = &banks[0] else {
            panic!("bank")
        };
        let Some(Value::ByteArray(bytes)) = first.get("Data") else {
            panic!("protected contents")
        };
        assert!(
            fastnbt::from_bytes::<Compound>(&bytes.iter().map(|&x| x as u8).collect::<Vec<_>>())
                .is_err()
        );
        let Some(Value::List(members)) = first.get("Endpoints") else {
            panic!("members")
        };
        for member in members {
            let old = Endpoint::decode(member, false, false).unwrap();
            assert_ne!(old.dimension, "minecraft:overworld");
            let roundtripped = old.encode(false, false);
            assert!(Endpoint::decode(&roundtripped, true, true).is_some());
        }
        let restored = Archive::<&'static str>::decode(&wire).unwrap();
        let Value::Compound(old) = &banks[1] else {
            panic!("ordinary bank")
        };
        let Some(Value::ByteArray(legacy)) = old.get("Data") else {
            panic!("unchanged ordinary data")
        };
        assert_eq!(
            legacy.iter().map(|&x| x as u8).collect::<Vec<_>>(),
            ordinary
        );
        assert!(restored.banks[&old_bank.group].endpoints[&old_bank.member] == plain);
        let bank = &restored.banks[&marker.group];
        assert_eq!(bank.data, stored);
        assert!(bank.endpoints[&marker.member] == column);
        assert!(bank.endpoints[&remote] == plain);
    }

    #[test]
    fn canonical_name_survives_archive_roundtrip_but_alias_cannot_set_it()
    -> Result<(), &'static str> {
        let endpoint = Endpoint {
            carried: true,
            dimension: "minecraft:overworld".into(),
            position: [0; 3],
            partner: None,
            height: 1,
        };
        let mut archive = Archive::<&'static str>::default();
        let bank_data = fastnbt::to_bytes(&fastnbt::nbt!({"id":"sophisticatedstorage:tank"}))
            .map_err(|_| "encode data")?;
        let primary = archive
            .add(
                "sophisticatedstorage:tank",
                bank_data.clone(),
                endpoint.clone(),
            )
            .ok_or("add")?;
        let member = archive.allocate().ok_or("alias")?;
        let alias = Mark {
            group: primary.group,
            member,
        };
        archive
            .banks
            .get_mut(&primary.group)
            .ok_or("bank")?
            .endpoints
            .insert(member, endpoint);
        let old = Archive::<&'static str>::decode(&archive.encode().ok_or("old encode")?)
            .ok_or("old decode")?;
        assert!(old.banks[&primary.group].display_name.is_none());
        archive.remember_primary_name(primary, Some("Known owner".into()));
        archive.remember_primary_name(alias, Some("Wrong alias".into()));
        let mut restored =
            Archive::<&'static str>::decode(&archive.encode().ok_or("encode")?).ok_or("decode")?;
        assert_eq!(
            restored.banks[&primary.group].display_name.as_deref(),
            Some("Known owner")
        );
        assert_eq!(restored.banks[&primary.group].data, bank_data);
        assert!(restored.supports_name(alias));
        restored.remember_primary_name(primary, None);
        assert!(restored.banks[&primary.group].display_name.is_none());
        Ok(())
    }

    #[test]
    fn relocation_retries_only_the_same_paid_placement_and_expires() {
        let placement = CarriedPlacement {
            fluid: false,
            mark: Mark {
                group: 3,
                member: 5,
            },
            incarnation: 77,
            attempts: RELOCATE_ATTEMPTS,
        };
        assert!(placement.retry_after(None).is_none());
        assert!(placement.retry_after(Some(true)).is_none());
        let mut retry = placement;
        for attempts in (1..RELOCATE_ATTEMPTS).rev() {
            retry = retry
                .retry_after(Some(false))
                .expect("same placement may retry");
            assert_eq!(retry.attempts, attempts);
            assert_eq!(retry.incarnation, placement.incarnation);
            assert!(retry.mark == placement.mark);
        }
        assert!(retry.retry_after(Some(false)).is_none());
    }
}
