pub(super) mod basket;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{LOADED, MOVED_STATE_CHANGED, UNLOADED},
    block_physics::{self, SoundProfile},
    container_loot::{self, ContainerLoot},
    containers::{self, MixedItemTransfer},
    content::{Block, Content, ContentEvent, EntitySnapshot, Placement, State, World},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{self, Access, Cursor, Managed, ManagedChange, ManagedSlots, Validity},
    item_input::{self, HopperTransfer, Offer, Take},
    multi_entity_cas::Participant,
    stacks::{self, ItemStacks},
};
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::pot::{SavedItem, Stack};

pub(super) const IDS: [&str; 11] = [
    "farmersdelight:oak_cabinet",
    "farmersdelight:birch_cabinet",
    "farmersdelight:spruce_cabinet",
    "farmersdelight:jungle_cabinet",
    "farmersdelight:acacia_cabinet",
    "farmersdelight:dark_oak_cabinet",
    "farmersdelight:mangrove_cabinet",
    "farmersdelight:cherry_cabinet",
    "farmersdelight:bamboo_cabinet",
    "farmersdelight:crimson_cabinet",
    "farmersdelight:warped_cabinet",
];
const WOODS: [&str; IDS.len()] = [
    "Oak", "Birch", "Spruce", "Jungle", "Acacia", "Dark Oak", "Mangrove", "Cherry", "Bamboo",
    "Crimson", "Warped",
];
const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
const DIRECTIONS: [[f64; 2]; 4] = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
const SIZE: usize = 27;
pub(super) const ALL_SLOTS: u64 = (1 << SIZE) - 1;
const MENU_PREFIX: u8 = 1;
const ACCESS: [Access; SIZE] = [Access {
    take: true,
    insert: true,
}; SIZE];

struct Host {
    menus: Managed,
    automation: MixedItemTransfer,
    cursor: Cursor,
    stacks: ItemStacks,
    effects: Effects,
    loot: ContainerLoot,
    entities: Entities,
}
static HOST: OnceLock<Host> = OnceLock::new();
type OpenCabinets = HashMap<&'static str, HashSet<Pos>>;
static OPEN: LazyLock<Mutex<OpenCabinets>> = LazyLock::new(Mutex::default);
static HAS_OPEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct CabinetState {
    wood: usize,
    facing: usize,
    open: bool,
}

impl CabinetState {
    fn selector(self) -> String {
        format!(
            "{}[facing={},open={}]",
            IDS[self.wood], FACINGS[self.facing], self.open
        )
    }
    fn state(self) -> Option<u32> {
        crate::CONTENT.get()?.state(&self.selector())
    }
}

static STATES: OnceLock<HashMap<u32, CabinetState>> = OnceLock::new();

fn variant(state: u32) -> Option<CabinetState> {
    STATES
        .get_or_init(|| {
            let mut states = HashMap::new();
            for wood in 0..IDS.len() {
                for facing in 0..FACINGS.len() {
                    for open in [false, true] {
                        let variant = CabinetState { wood, facing, open };
                        if let Some(state) = variant.state() {
                            states.insert(state, variant);
                        }
                    }
                }
            }
            states
        })
        .get(&state)
        .copied()
}

fn storage_id(state: u32) -> Option<&'static str> {
    variant(state)
        .map(|cabinet| IDS[cabinet.wood])
        .or_else(|| basket::variant(state).map(basket::Basket::id))
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Saved {
    #[serde(rename = "Items", skip_serializing_if = "Vec::is_empty")]
    items: Vec<SavedItem>,
    #[serde(rename = "LootTable", skip_serializing_if = "Option::is_none")]
    table: Option<String>,
    #[serde(rename = "LootTableSeed", skip_serializing_if = "Option::is_none")]
    seed: Option<i64>,
    #[serde(rename = "TransferCooldown", skip_serializing_if = "Option::is_none")]
    cooldown: Option<i32>,
    #[serde(flatten)]
    other: HashMap<String, Value>,
}

type Slots = [Option<Stack>; SIZE];

impl Saved {
    fn decode(bytes: &[u8]) -> Option<(Self, Slots)> {
        let mut data: Self = fastnbt::from_bytes(bytes).ok()?;
        let mut slots: Slots = Default::default();
        for item in std::mem::take(&mut data.items) {
            let slot = slots.get_mut(item.slot)?;
            if slot.is_some() {
                return None;
            }
            if item.stack.count > 0 {
                *slot = Some(item.stack)
            }
        }
        Some((data, slots))
    }

    fn encode(mut self, slots: &Slots) -> Option<Vec<u8>> {
        self.items = slots
            .iter()
            .enumerate()
            .filter_map(|(slot, stack)| {
                Some(SavedItem {
                    slot,
                    stack: stack.clone()?,
                })
            })
            .collect();
        fastnbt::to_bytes(&self).ok()
    }
}

fn images(slots: &Slots) -> Option<Vec<Option<Vec<u8>>>> {
    slots
        .iter()
        .map(|stack| match stack {
            Some(stack) => Some(Some(stack.bytes()?)),
            None => Some(None),
        })
        .collect()
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    block_physics::require()?.require_sound_profile()?;
    inventory_menu::require_durable_checkpoint()?;
    inventory_menu::require_before_slots()?;
    item_input::require()?.require_hopper_transfer()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Players)?;
    let _ = HOST.set(Host {
        menus: inventory_menu::require_managed()?,
        automation: containers::require_ticking_mixed_item_transfer()?,
        cursor: inventory_menu::require_cursor()?,
        stacks: stacks::require()?,
        effects: effects::require()?,
        loot: container_loot::require()?,
        entities,
    });
    Ok(())
}

// The released cabinets otherwise copy BARREL. Only these four declarations
// replace its wood sound type; do not override hardness, shape or storage.
fn cabinet_sound_profile(id: &str) -> Option<SoundProfile<'static>> {
    let [break_sound, step_sound, place_sound, hit_sound, fall_sound] = match id {
        "farmersdelight:cherry_cabinet" => [
            "minecraft:block.cherry_wood.break",
            "minecraft:block.cherry_wood.step",
            "minecraft:block.cherry_wood.place",
            "minecraft:block.cherry_wood.hit",
            "minecraft:block.cherry_wood.fall",
        ],
        "farmersdelight:bamboo_cabinet" => [
            "minecraft:block.bamboo_wood.break",
            "minecraft:block.bamboo_wood.step",
            "minecraft:block.bamboo_wood.place",
            "minecraft:block.bamboo_wood.hit",
            "minecraft:block.bamboo_wood.fall",
        ],
        "farmersdelight:crimson_cabinet" | "farmersdelight:warped_cabinet" => [
            "minecraft:block.nether_wood.break",
            "minecraft:block.nether_wood.step",
            "minecraft:block.nether_wood.place",
            "minecraft:block.nether_wood.hit",
            "minecraft:block.nether_wood.fall",
        ],
        _ => return None,
    };
    Some(SoundProfile {
        break_sound,
        step_sound,
        place_sound,
        hit_sound,
        fall_sound,
        volume: 1.0,
        pitch: 1.0,
    })
}

pub(super) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, wood) in IDS.into_iter().zip(WOODS) {
        let path = id.trim_start_matches("farmersdelight:");
        let model = format!("farmersdelight:block/{path}");
        let open_model = format!("{model}_open");
        let properties: [[String; 2]; 4] =
            FACINGS.map(|facing| [false, true].map(|open| format!("facing={facing},open={open}")));
        let states: Vec<_> = properties
            .iter()
            .enumerate()
            .flat_map(|(direction, variants)| {
                variants.iter().enumerate().map({
                    let model = &model;
                    let open_model = &open_model;
                    move |(open, properties)| State {
                        properties,
                        model: if open == 0 { model } else { open_model },
                        physical: "minecraft:barrel[facing=north,open=false]",
                        rotating_model: "",
                        x: 0,
                        y: direction as i16 * 90,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }
                })
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: &format!("{wood} Cabinet"),
                entity: "farmersdelight:cabinet",
                item_model: &format!("farmersdelight:item/{path}"),
                states: &states,
            },
            Some(crate::place_block),
        )?;
        if let Some(profile) = cabinet_sound_profile(id) {
            physics.set_sound_profile(reg, id, profile)?;
        }
    }
    Ok(())
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let previous = variant(context.state)?;
    let facing = ((context.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
    CabinetState {
        facing,
        open: false,
        ..previous
    }
    .state()
}

#[derive(Deserialize, Serialize)]
struct View {
    position: [i32; 3],
    incarnation: u64,
}

impl View {
    fn decode(bytes: &[u8]) -> Option<Self> {
        fastnbt::from_bytes(bytes.strip_prefix(&[MENU_PREFIX])?).ok()
    }
    fn pos(&self) -> Pos {
        let [x, y, z] = self.position;
        Pos { x, y, z }
    }

    fn snapshot(&self, world: World<'_>) -> Option<EntitySnapshot> {
        let snapshot = world.entity_snapshot(self.pos())?;
        (snapshot.incarnation == self.incarnation && storage_id(snapshot.state).is_some())
            .then_some(snapshot)
    }
}

pub(super) fn menu_context(context: &[u8]) -> bool {
    context.first() == Some(&MENU_PREFIX)
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

pub(super) fn menu_valid(event: Validity<'_>) -> bool {
    let Some(view) = View::decode(event.context) else {
        return false;
    };
    let position = event.player.position();
    let [x, y, z] = center(view.pos());
    (position.x - x).powi(2) + (position.y - y).powi(2) + (position.z - z).powi(2) <= 64.0
        && view.snapshot(event.world).is_some()
}

pub(super) fn menu_change(event: &mut ManagedChange<'_>) -> Option<()> {
    let view = View::decode(event.context)?;
    let snapshot = view.snapshot(event.change.world)?;
    let (data, current) = Saved::decode(&snapshot.nbt)?;
    let before = event.change.before_slots()?;
    if before.len() != SIZE
        || event.change.slots().len() != SIZE
        || !current
            .iter()
            .zip(before)
            .all(|(stored, observed)| *stored == observed.and_then(Stack::read))
    {
        return None;
    }
    let mut slots: Slots = Default::default();
    for (slot, stack) in event.change.slots().enumerate() {
        if let Some(stack) = stack {
            slots[slot] = Some(Stack::read(stack)?);
        }
    }
    if !event.commit_block_entity(view.pos(), &snapshot, &data.encode(&slots)?) {
        return None;
    }
    event.change.world.update_comparator_output(view.pos());
    Some(())
}

fn change_open(world: World<'_>, pos: Pos, before: u32, open: bool) -> Option<()> {
    let variant = variant(before)?;
    if open == variant.open {
        return Some(());
    }
    let after = CabinetState { open, ..variant }.state()?;
    if !world.compare_state(pos, before, after) {
        return None;
    }
    let [x, y, z] = center(pos);
    let [dx, dz] = DIRECTIONS[variant.facing];
    HOST.get()?.effects.play_sound(
        world,
        [x + dx * 0.5, y, z + dz * 0.5],
        if open {
            "farmersdelight:block.cabinet.open"
        } else {
            "farmersdelight:block.cabinet.close"
        },
        effects::SOUND_BLOCKS,
        0.5,
        rand::rng().random_range(0.9..1.0),
    );
    Some(())
}

pub(super) fn use_block(args: &UseBlock<'_>) -> Option<BlockUseResult> {
    storage_id(args.state)?;
    let cabinet = variant(args.state).is_some();
    if args.with_item {
        return Some(BlockUseResult::TryEmptyHand);
    }
    let host = HOST.get()?;
    let menu = crate::pot::menu_kind()?;
    let player = args.player?.as_player()?;
    let snapshot = args.world.entity_snapshot(args.position)?;
    let (mut data, mut slots) = Saved::decode(&snapshot.nbt)?;
    if let Some(table) = data.table.take() {
        let generated = host.loot.generate(
            args.world,
            &player,
            &table,
            data.seed.take().unwrap_or(0),
            args.position,
            SIZE,
        )?;
        for (slot, stack) in generated.iter().enumerate() {
            slots[slot] = stack.as_deref().and_then(Stack::read);
        }
        if !args
            .world
            .compare_entity(args.position, &snapshot, &data.encode(&slots)?)
        {
            return Some(BlockUseResult::Fail);
        }
        if !cabinet {
            basket::note_dirty(args.world, args.position);
        }
    }
    let pos = args.position;
    let mut view = vec![MENU_PREFIX];
    view.extend(
        fastnbt::to_bytes(&View {
            position: [pos.x, pos.y, pos.z],
            incarnation: snapshot.incarnation,
        })
        .ok()?,
    );
    if !host.menus.open(
        &player,
        menu,
        snapshot.incarnation,
        if cabinet { "Cabinet" } else { "Basket" },
        ManagedSlots {
            world: args.world,
            access: &ACCESS,
            controls: &[],
            context: &view,
        },
        || images(&slots),
    ) {
        return Some(BlockUseResult::Consume);
    }
    if !cabinet {
        return Some(BlockUseResult::Consume);
    }
    if let Some(dimension) = args.world.dimension_id() {
        OPEN.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(dimension)
            .or_default()
            .insert(pos);
        HAS_OPEN.store(true, Ordering::Release);
    }
    change_open(args.world, pos, snapshot.state, true);
    Some(BlockUseResult::Consume)
}

pub(super) fn tick(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    let check_open = tick.is_multiple_of(5) && HAS_OPEN.load(Ordering::Acquire);
    if !check_open && events.is_empty() {
        return;
    }
    let Some((host, menu, dimension)) = HOST
        .get()
        .zip(crate::pot::menu_kind())
        .zip(world.dimension_id())
        .map(|((h, m), d)| (h, m, d))
    else {
        return;
    };
    for event in events.iter().filter(|event| event.reason == LOADED) {
        if variant(event.state).is_some_and(|state| state.open) {
            change_open(world, event.position, event.state, false);
        }
    }
    if !check_open {
        return;
    }
    let open = {
        let mut all = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        let removed = all.remove(dimension).unwrap_or_default();
        HAS_OPEN.store(
            all.values().any(|positions| !positions.is_empty()),
            Ordering::Release,
        );
        removed
    };
    if open.is_empty() {
        return;
    }
    let players = host.entities.players(world);
    let mut remaining = HashSet::new();
    for pos in open {
        let Some(snapshot) = world.entity_snapshot(pos) else {
            continue;
        };
        if variant(snapshot.state).is_none() {
            continue;
        }
        let viewed = players.iter().any(|id| {
            host.entities.with_entity(world, *id, |entity| {
                entity.as_player().is_some_and(|player| {
                    host.cursor
                        .get(&player, menu, snapshot.incarnation)
                        .is_some()
                })
            }) == Some(true)
        });
        if viewed {
            remaining.insert(pos);
        } else {
            change_open(world, pos, snapshot.state, false);
        }
    }
    if !remaining.is_empty() {
        OPEN.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(dimension)
            .or_default()
            .extend(remaining);
        HAS_OPEN.store(true, Ordering::Release);
    }
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some(previous) = storage_id(event.previous) else {
        return;
    };
    if storage_id(event.state) == Some(previous)
        || matches!(event.reason, UNLOADED | MOVED_STATE_CHANGED)
    {
        return;
    }
    let Some((host, (_, slots))) = HOST.get().zip(
        world
            .block_entity(event.position)
            .and_then(|bytes| Saved::decode(&bytes)),
    ) else {
        return;
    };
    for stack in slots.iter().flatten().filter_map(Stack::bytes) {
        host.stacks
            .spawn(world, center(event.position), [0.0, 0.15, 0.0], &stack);
    }
    world.update_comparator_output(event.position);
}

pub(super) fn comparator(world: World<'_>, pos: Pos, state: u32) -> Option<u8> {
    storage_id(state)?;
    let host = HOST.get()?;
    let (_, slots) = Saved::decode(&world.block_entity(pos)?)?;
    let mut fullness = 0.0_f32;
    for info in slots
        .iter()
        .flatten()
        .filter_map(|stack| host.stacks.info(&stack.bytes()?))
    {
        fullness += info.count as f32 / info.max_count.clamp(1, 99) as f32;
    }
    Some(if fullness > 0.0 {
        (fullness * 14.0 / SIZE as f32).floor() as u8 + 1
    } else {
        0
    })
}

fn commit(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    data: Saved,
    slots: &Slots,
    transfer: Option<&HopperTransfer<'_>>,
) -> Option<()> {
    let bytes = data.encode(slots)?;
    let automation = HOST.get()?.automation;
    refresh_slots(world, pos, before, slots, || {
        let Some(request) = transfer else {
            return world.compare_entity(pos, before, &bytes);
        };
        // The menu revision and comparator change only if both exact inventories commit.
        automation.compare_at(
            world,
            request.hopper,
            containers::NO_FACE,
            request.hopper_slot,
            request.hopper_state,
            request.expected,
            request.item,
            request.output_slot.is_some(),
            &[Participant {
                position: pos,
                expected: before,
                replacement: &bytes,
            }],
        )
    })
}

fn refresh_slots(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    slots: &Slots,
    persist: impl FnOnce() -> bool,
) -> Option<()> {
    let (host, menu) = HOST.get().zip(crate::pot::menu_kind())?;
    if !host.menus.mutate(
        world,
        menu,
        before.incarnation,
        &ACCESS,
        &images(slots)?,
        persist,
    ) {
        return None;
    }
    world.update_comparator_output(pos);
    Some(())
}

pub(super) fn receive(offer: Offer<'_>, transfer: Option<&HopperTransfer<'_>>) -> Option<u32> {
    storage_id(offer.state)?;
    let host = HOST.get()?;
    let before = offer.world.entity_snapshot(offer.position)?;
    if before.state != offer.state {
        return None;
    }
    let (mut data, mut slots) = Saved::decode(&before.nbt)?;
    if data.table.is_some() {
        return None;
    }
    let item = Stack::read(offer.stack)?;
    let limit = host.stacks.info(offer.stack)?.max_count;
    let slot = slots
        .iter()
        .position(|slot| {
            slot.as_ref()
                .is_some_and(|stored| stored.same_item(&item) && stored.count < limit)
        })
        .or_else(|| slots.iter().position(Option::is_none))?;
    if !offer.simulate {
        let mut set_basket_cooldown = false;
        if basket::variant(offer.state).is_some()
            && slots.iter().all(Option::is_none)
            && data.cooldown.unwrap_or_default() <= basket::TRANSFER_COOLDOWN
        {
            data.cooldown = Some(basket::TRANSFER_COOLDOWN);
            set_basket_cooldown = true;
        }
        let count = slots[slot].as_ref().map_or(1, |stack| stack.count + 1);
        slots[slot] = Some(item.with_count(count));
        commit(offer.world, offer.position, &before, data, &slots, transfer)?;
        if set_basket_cooldown {
            basket::note_dirty(offer.world, offer.position);
        }
    }
    Some(1)
}

pub(super) fn extract(take: Take<'_>, transfer: Option<&HopperTransfer<'_>>) -> Option<Vec<u8>> {
    storage_id(take.state)?;
    let before = take.world.entity_snapshot(take.position)?;
    if before.state != take.state {
        return None;
    }
    let (data, mut slots) = Saved::decode(&before.nbt)?;
    let slot = slots.get_mut(take.slot as usize)?;
    let current = slot.as_ref()?;
    let extracted = current.clone().with_count(1).bytes()?;
    // Hoppers inspect candidates before checking destination capacity and
    // event cancellation. Only the second call supplies the selected item.
    let Some(expected) = take.expected else {
        return Some(extracted);
    };
    if !current.same_item(&Stack::read(expected)?) {
        return None;
    }
    *slot = (current.count > 1).then(|| current.clone().with_count(current.count - 1));
    commit(take.world, take.position, &before, data, &slots, transfer)?;
    Some(extracted)
}

#[cfg(test)]
mod tests {
    use super::{IDS, cabinet_sound_profile};

    #[test]
    fn only_released_special_cabinets_override_the_barrel_sound_profile() {
        let explicit = [
            ("farmersdelight:cherry_cabinet", "cherry_wood"),
            ("farmersdelight:bamboo_cabinet", "bamboo_wood"),
            ("farmersdelight:crimson_cabinet", "nether_wood"),
            ("farmersdelight:warped_cabinet", "nether_wood"),
        ];
        let mut observed = 0;
        for id in IDS {
            let expected = explicit.iter().find(|(name, _)| *name == id);
            match (expected, cabinet_sound_profile(id)) {
                (None, None) => {}
                (Some((_, family)), Some(profile)) => {
                    observed += 1;
                    for (sound, role) in [
                        (profile.break_sound, "break"),
                        (profile.step_sound, "step"),
                        (profile.place_sound, "place"),
                        (profile.hit_sound, "hit"),
                        (profile.fall_sound, "fall"),
                    ] {
                        assert_eq!(sound, format!("minecraft:block.{family}.{role}"));
                    }
                    assert_eq!(profile.volume, 1.0);
                    assert_eq!(profile.pitch, 1.0);
                }
                _ => panic!("unexpected cabinet sound declaration for {id}"),
            }
        }
        assert_eq!(observed, explicit.len());
        assert!(cabinet_sound_profile("farmersdelight:bamboo_basket").is_none());
        assert!(cabinet_sound_profile("minecraft:barrel").is_none());
    }
}
