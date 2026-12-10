//! TinyPotatoBlock and TinyPotatoBlockEntity: six independent one-item face slots.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, CollisionBox, ItemDisplay, ShapeBox},
    block_physics::BlockPhysics,
    containers::{self, MixedItemTransfer},
    content::{
        Block, BlockMaterial, CloneItemResult, Content, ContentEvent, NativeBlockDrop, Placement,
        State, World, WorldExtension,
    },
    effects::{self, Effects},
    interaction::{self, BlockItemPlaced, BlockUseResult, InteractionExtension, UseBlock},
    item_input::{self, HopperEntityOutput, HopperTransfer, Offer, Take},
    mobs::{self, Mobs, MobsExtension},
    multi_entity_cas::Participant,
    player_transactions::{self, BlockEntityEdit, SlotEdit, Transactions},
    resources,
    stacks::{self, Displays, ItemStacks},
};

use super::{config, flag};
use crate::{CONTENT, IDENTITY};

mod contributors;
mod item;

pub(crate) const ID: &str = "quark:tiny_potato";
const FACINGS: [(&str, i16); 4] = [("south", 180), ("west", 270), ("north", 0), ("east", 90)];
const SHAPE: [ShapeBox; 1] = [ShapeBox {
    min: [6, 0, 6],
    max: [10, 6, 10],
}];
const COLLISION: [CollisionBox; 1] = [CollisionBox {
    min: [6.0 / 16.0, 0.0, 6.0 / 16.0],
    max: [10.0 / 16.0, 6.0 / 16.0, 10.0 / 16.0],
}];
const ANGRY: &str = "quark:is_angry";
type Compound = HashMap<String, Value>;

struct Host {
    transactions: Transactions,
    stacks: ItemStacks,
    displays: Displays,
    effects: Effects,
    mobs: Mobs,
    mixed: MixedItemTransfer,
}
static HOST: OnceLock<Host> = OnceLock::new();
type DisplayMap = HashMap<(&'static str, Pos), Visual>;
static DISPLAYS: LazyLock<Mutex<DisplayMap>> = LazyLock::new(Mutex::default);
static STATES: OnceLock<HashSet<u32>> = OnceLock::new();
static SOUND_COOLDOWNS: LazyLock<Mutex<HashMap<(&'static str, Pos), u64>>> =
    LazyLock::new(Mutex::default);

fn enabled(resources: resources::Resources) -> bool {
    super::enabled(resources)
        && resources.packaged_mod_present("botania") != Some(true)
        && flag(config("tiny-potato.json").as_ref(), "enabled", true)
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !enabled(resources::require()?) {
        return Ok(());
    }
    let transactions = player_transactions::require()?;
    transactions.require_block_drop()?;
    item::require(transactions)?;
    contributors::require()?;
    content.require_extension(WorldExtension::ContentEntityTransaction)?;
    content.require_extension(WorldExtension::Dimension)?;
    content.require_extension(WorldExtension::FluidId)?;
    content.require_dynamic_comparator_output()?;
    content.require_replaced()?;
    content.require_clone_item()?;
    content.require_content_block_loot()?;
    content.require_state_shapes()?;
    content.require_external_nbt_events()?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::BlockItemPlaced)?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Advancements)?;
    let input = item_input::require()?;
    input.require_output()?;
    input.require_hopper_transfer()?;
    let _ = HOST.set(Host {
        transactions,
        stacks: stacks::require()?,
        displays: stacks::require_displays()?,
        effects: effects::require()?,
        mobs,
        mixed: containers::require_ticking_mixed_item_transfer()?,
    });
    Ok(())
}

pub(crate) fn active() -> bool {
    HOST.get().is_some()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    let resources = resources::require().map_err(invalid)?;
    let active = enabled(resources);
    let heart = crate::module_enabled("stonelings.json")
        && !flag(
            config("tiny-potato.json").as_ref(),
            "neverUseHeartOfDiamond",
            false,
        );
    for (recipe, selected) in [
        ("tiny_potato_heart", heart),
        ("tiny_potato_no_heart", !heart),
    ] {
        if !active || !selected {
            resources.disable_pack_resource(
                reg,
                &format!("quark:recipe/oddities/crafting/{recipe}.json"),
            )?;
            resources.disable_pack_resource(
                reg,
                &format!("quark:advancement/recipes/misc/oddities/crafting/{recipe}.json"),
            )?;
        }
    }
    if !active {
        resources.disable_pack_item(reg, ID)?;
        resources.disable_pack_resource(reg, "quark:advancement/content/pat_potato.json")?;
        return resources.disable_pack_resource(reg, "quark:loot_table/blocks/tiny_potato.json");
    }
    let properties: Vec<_> = FACINGS
        .iter()
        .flat_map(|(facing, _)| {
            [false, true].map(|wet| format!("facing={facing},waterlogged={wet}"))
        })
        .collect();
    let states: Vec<_> = properties
        .iter()
        .enumerate()
        .map(|(i, properties)| State {
            properties,
            physical: if i % 2 == 1 {
                "minecraft:stone_slab[type=bottom,waterlogged=true]"
            } else {
                "minecraft:stone_slab[type=bottom,waterlogged=false]"
            },
            model: "quark:block/tiny_potato_carrier",
            rotating_model: "",
            x: 0,
            y: FACINGS[i / 2].1,
            orientation: IDENTITY,
            shape: &SHAPE,
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Tiny Potato",
            entity: ID,
            item_model: "quark:item/tiny_potato_native",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    item::register_ground_tick(reg)?;
    contributors::register(reg)?;
    for properties in &properties {
        content.set_state_shapes(
            reg,
            &format!("{ID}[{properties}]"),
            &COLLISION,
            &COLLISION,
            None,
        )?;
    }
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:white_wool",
            hardness: None,
            map_color: None,
        },
    )?;
    physics.set(reg, ID, 0.25, 0.25, false, "minecraft:white_wool")?;
    content.on_replaced(reg, replaced)?;
    content.on_clone_item(reg, clone_item)?;
    content.on_content_block_loot(reg, drop_item)?;
    let interaction = interaction::require().map_err(invalid)?;
    interaction.on_block_item_placed(reg, placed)
}

/// The SDK owns a single input callback per library; dispatch Quark's
/// existing chute and optional potato through it rather than registering twice.
pub(crate) fn register_item_input(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    use super::pipe_routing::runtime as pipes;
    let mut blocks = Vec::new();
    if crate::chute::active() {
        blocks.push(crate::chute::ID);
    }
    if HOST.get().is_some() {
        blocks.push(ID);
    }
    blocks.extend_from_slice(pipes::active_ids());
    if blocks.is_empty() {
        return Ok(());
    }
    let input = item_input::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    input.register(reg, &blocks, |offer| {
        if is_potato(offer.state) {
            receive(offer)
        } else if pipes::is_pipe(offer.state) {
            pipes::receive(offer)
        } else {
            crate::chute::receive(offer)
        }
    })?;
    if HOST.get().is_some() {
        input.register_output(reg, ID, 6, take)?;
        input.register_hopper_entity_output(reg, &[ID], plan_entity_output)?;
    }
    let mut journaled = pipes::active_ids().to_vec();
    if HOST.get().is_some() {
        journaled.push(ID);
    }
    if !journaled.is_empty() {
        input.register_hopper_transfer(reg, &journaled, |transfer| {
            if pipes::is_pipe(transfer.state) {
                pipes::transfer_hopper(transfer)
            } else {
                transfer_hopper(transfer)
            }
        })?;
    }
    Ok(())
}

fn is_potato(state: u32) -> bool {
    let Some(content) = CONTENT.get() else {
        return false;
    };
    STATES
        .get_or_init(|| {
            FACINGS
                .iter()
                .flat_map(|(facing, _)| {
                    [false, true].into_iter().filter_map(move |wet| {
                        content.state(&format!("{ID}[facing={facing},waterlogged={wet}]"))
                    })
                })
                .collect()
        })
        .contains(&state)
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    if !is_potato(args.state) {
        return None;
    }
    let facing = ["north", "east", "south", "west"]
        [((args.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize];
    let wet = args.world.fluid_id(args.position).as_deref() == Some("minecraft:water");
    CONTENT
        .get()?
        .state(&format!("{ID}[facing={facing},waterlogged={wet}]"))
}

#[derive(Clone, Debug, PartialEq)]
struct Stack(Compound);
impl Stack {
    fn read(bytes: &[u8]) -> Option<Self> {
        let fields = fastnbt::from_bytes(bytes).ok()?;
        Self::from_fields(fields)
    }
    fn from_fields(fields: Compound) -> Option<Self> {
        if !matches!(fields.get("id"),Some(Value::String(id)) if !id.is_empty()) {
            return None;
        }
        let stack = Self(fields);
        (stack.count() > 0).then_some(stack)
    }
    fn count(&self) -> u32 {
        match self.0.get("count") {
            Some(Value::Int(n)) => (*n).try_into().unwrap_or(0),
            _ => 0,
        }
    }
    fn with_count(&self, count: u32) -> Self {
        let mut clone = self.clone();
        clone.0.insert("count".into(), Value::Int(count as i32));
        clone
    }
    fn bytes(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&self.0).ok()
    }
    fn components(&self) -> Option<&Compound> {
        match self.0.get("components")? {
            Value::Compound(fields) => Some(fields),
            _ => None,
        }
    }
    fn id(&self) -> &str {
        match self.0.get("id") {
            Some(Value::String(id)) => id,
            _ => "",
        }
    }
}

#[derive(Clone)]
struct Potato {
    root: Compound,
    slots: [Option<Stack>; 6],
}
impl Potato {
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut root: Compound = fastnbt::from_bytes(bytes).ok()?;
        let mut slots: [Option<Stack>; 6] = Default::default();
        if let Some(items) = root.remove("Items") {
            let Value::List(items) = items else {
                return None;
            };
            for item in items {
                let Value::Compound(mut fields) = item else {
                    return None;
                };
                let Value::Byte(slot) = fields.remove("Slot")? else {
                    return None;
                };
                let destination = slots.get_mut(usize::try_from(slot).ok()?)?;
                let stack = Stack::from_fields(fields)?;
                if destination.is_some() || stack.count() != 1 {
                    return None;
                }
                *destination = Some(stack);
            }
        }
        Some(Self { root, slots })
    }
    fn bytes(&self) -> Option<Vec<u8>> {
        let mut root = self.root.clone();
        let items = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, stack)| {
                let mut fields = stack.as_ref()?.0.clone();
                fields.insert("Slot".into(), Value::Byte(slot as i8));
                Some(Value::Compound(fields))
            })
            .collect();
        root.insert("Items".into(), Value::List(items));
        fastnbt::to_bytes(&root).ok()
    }
    fn occupied(&self) -> usize {
        self.slots.iter().flatten().count()
    }
    fn named_item(&self, mut stack: Stack) -> Option<Vec<u8>> {
        let components = stack
            .0
            .entry("components".into())
            .or_insert_with(|| Value::Compound(Compound::new()));
        let Value::Compound(components) = components else {
            return None;
        };
        if let Some(name) = self.root.get("name") {
            components.insert("minecraft:custom_name".into(), name.clone());
        }
        if self.root.get("angery") == Some(&Value::Byte(1)) {
            let custom = components
                .entry("minecraft:custom_data".into())
                .or_insert_with(|| Value::Compound(Compound::new()));
            let Value::Compound(custom) = custom else {
                return None;
            };
            custom.insert(ANGRY.into(), Value::Byte(1));
        }
        item::normalize(&mut stack);
        stack.bytes()
    }
}

pub(crate) fn comparator(world: World<'_>, pos: Pos, state: u32) -> u8 {
    if !is_potato(state) {
        return 0;
    }
    world
        .entity_snapshot(pos)
        .and_then(|s| Potato::read(&s.nbt))
        .map_or(0, |p| {
            let count = p.occupied();
            if count == 0 {
                0
            } else {
                (1 + count * 14 / 6) as u8
            }
        })
}

// Zeta exposes every slot from every face. Unlike a click on a particular
// face, automated insertion takes the first empty slot in container order.
fn plan_automation(potato: &mut Potato, item: &Stack, output: Option<u32>) -> bool {
    if item.count() != 1 {
        return false;
    }
    if let Some(slot) = output {
        let Some(stored) = potato.slots.get_mut(slot as usize) else {
            return false;
        };
        if stored.as_ref() != Some(item) {
            return false;
        }
        *stored = None;
    } else {
        let Some(slot) = potato.slots.iter_mut().find(|slot| slot.is_none()) else {
            return false;
        };
        *slot = Some(item.clone());
    }
    true
}

fn changed(world: World<'_>, pos: Pos, potato: &Potato) {
    world.update_comparator_output(pos);
    refresh(world, pos, potato);
}

fn receive(offer: Offer<'_>) -> u32 {
    let Some(snapshot) = offer
        .world
        .entity_snapshot(offer.position)
        .filter(|s| s.state == offer.state)
    else {
        return 0;
    };
    let Some(mut potato) = Potato::read(&snapshot.nbt) else {
        return 0;
    };
    let Some(item) = Stack::read(offer.stack) else {
        return 0;
    };
    if !plan_automation(&mut potato, &item, None) {
        return 0;
    }
    if offer.simulate {
        return 1;
    }
    let Some(bytes) = potato.bytes() else {
        return 0;
    };
    if !offer
        .world
        .compare_entity(offer.position, &snapshot, &bytes)
    {
        return 0;
    }
    changed(offer.world, offer.position, &potato);
    1
}

fn take(take: Take<'_>) -> Option<Vec<u8>> {
    let snapshot = take.world.entity_snapshot(take.position)?;
    if snapshot.state != take.state || !is_potato(take.state) {
        return None;
    }
    let mut potato = Potato::read(&snapshot.nbt)?;
    let item = potato.slots.get(take.slot as usize)?.as_ref()?.clone();
    let bytes = item.bytes()?;
    if let Some(expected) = take.expected {
        if Stack::read(expected)? != item || !plan_automation(&mut potato, &item, Some(take.slot)) {
            return None;
        }
        if !take
            .world
            .compare_entity(take.position, &snapshot, &potato.bytes()?)
        {
            return None;
        }
        changed(take.world, take.position, &potato);
    }
    Some(bytes)
}

fn transfer_hopper(transfer: HopperTransfer<'_>) -> bool {
    let Some(host) = HOST.get() else { return false };
    let Some(snapshot) = transfer
        .world
        .entity_snapshot(transfer.position)
        .filter(|s| s.state == transfer.state && is_potato(s.state))
    else {
        return false;
    };
    let Some(mut potato) = Potato::read(&snapshot.nbt) else {
        return false;
    };
    let Some(item) = Stack::read(transfer.item) else {
        return false;
    };
    if !plan_automation(&mut potato, &item, transfer.output_slot) {
        return false;
    }
    let Some(replacement) = potato.bytes() else {
        return false;
    };
    let committed = host.mixed.compare_at(
        transfer.world,
        transfer.hopper,
        containers::NO_FACE,
        transfer.hopper_slot,
        transfer.hopper_state,
        transfer.expected,
        transfer.item,
        transfer.output_slot.is_some(),
        &[Participant {
            position: transfer.position,
            expected: &snapshot,
            replacement: &replacement,
        }],
    );
    if committed {
        changed(transfer.world, transfer.position, &potato);
    }
    committed
}

fn plan_entity_output(output: HopperEntityOutput<'_>) -> Option<Vec<u8>> {
    if !is_potato(output.state) {
        return None;
    }
    if output.committed {
        if let Some(snapshot) = output
            .world
            .entity_snapshot(output.position)
            .filter(|s| s.state == output.state && s.incarnation == output.incarnation)
            && let Some(potato) = Potato::read(&snapshot.nbt)
        {
            changed(output.world, output.position, &potato);
        }
        return None;
    }
    let mut potato = Potato::read(output.saved)?;
    let item = Stack::read(output.item)?;
    if !plan_automation(&mut potato, &item, Some(output.slot)) {
        return None;
    }
    potato.bytes()
}

fn placed(event: &mut BlockItemPlaced<'_>) {
    if !is_potato(event.state) {
        return;
    }
    let Some(stack) = Stack::read(event.original) else {
        return;
    };
    let Some(components) = stack.components() else {
        return;
    };
    let Some(snapshot) = event.world.entity_snapshot(event.position) else {
        return;
    };
    let Some(mut potato) = Potato::read(&snapshot.nbt) else {
        return;
    };
    if let Some(name) = components.get("minecraft:custom_name") {
        potato.root.insert("name".into(), name.clone());
    }
    if item::is_angry(&stack) {
        potato.root.insert("angery".into(), Value::Byte(1));
    }
    if let Some(bytes) = potato.bytes()
        && event
            .world
            .compare_entity(event.position, &snapshot, &bytes)
    {
        refresh(event.world, event.position, &potato);
    }
}

fn clone_item(world: World<'_>, pos: Pos, state: u32, _include_data: bool) -> CloneItemResult {
    if !is_potato(state) {
        return CloneItemResult::Default;
    }
    let stack = Stack(Compound::from([
        ("id".into(), Value::String(ID.into())),
        ("count".into(), Value::Int(1)),
    ]));
    world
        .entity_snapshot(pos)
        .and_then(|s| Potato::read(&s.nbt))
        .and_then(|p| p.named_item(stack))
        .map_or(CloneItemResult::Default, CloneItemResult::Stack)
}

fn drop_item(drop: NativeBlockDrop<'_>) -> Option<Vec<Vec<u8>>> {
    if !is_potato(drop.state) {
        return None;
    }
    let stack = Stack::read(drop.stack)?;
    if stack.id() != ID {
        return None;
    }
    Some(vec![Potato::read(drop.block_entity?)?.named_item(stack)?])
}

pub(crate) fn use_block(event: &mut UseBlock<'_>) -> BlockUseResult {
    if !is_potato(event.state) {
        return BlockUseResult::Pass;
    }
    if event.with_item && event.stack.count() == 0 {
        return BlockUseResult::TryEmptyHand;
    }
    match exchange(event) {
        Some(potato) => {
            pat(event, &potato);
            BlockUseResult::Success
        }
        None => BlockUseResult::Fail,
    }
}

fn exchange(event: &UseBlock<'_>) -> Option<Potato> {
    let host = HOST.get()?;
    let player = event.player?;
    let snapshot = event.world.entity_snapshot(event.position)?;
    if snapshot.state != event.state {
        return None;
    }
    let mut potato = Potato::read(&snapshot.nbt)?;
    let before = if event.with_item {
        event.stack.read()?
    } else {
        Vec::new()
    };
    let held = if before.is_empty() {
        None
    } else {
        Some(Stack::read(&before)?)
    };
    let hand = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let slot = potato.slots.get_mut(usize::from(event.face))?;
    let old = slot.clone();
    *slot = held.as_ref().map(|s| s.with_count(1));
    let (mut after, displaced) = match held.as_ref() {
        Some(held) if held.count() > 1 => (held.with_count(held.count() - 1).bytes()?, old.clone()),
        _ => (
            old.as_ref().map(Stack::bytes).unwrap_or(Some(Vec::new()))?,
            None,
        ),
    };
    if old == *slot && displaced.is_none() && before == after {
        return Some(potato);
    }
    let mut other = None;
    let mut overflow = None;
    if let Some(displaced) = displaced {
        let bytes = displaced.bytes()?;
        if Stack::read(&after).is_some_and(|s| s.id() == displaced.id())
            && host.stacks.matches_components(&after, &bytes, true, true) == Some(true)
        {
            let stack = Stack::read(&after)?;
            if host.stacks.info(&after)?.max_count > stack.count() {
                after = stack.with_count(stack.count() + 1).bytes()?;
            } else {
                overflow = Some(bytes);
            }
        } else {
            let mut empty = None;
            // The source returns displaced items to the inventory, falling back to a drop only when full.
            for index in (0..36).chain(std::iter::once(40)).filter(|&i| i != hand) {
                match player
                    .player_inventory_stack(index)
                    .and_then(|b| Stack::read(&b).map(|s| (b, s)))
                {
                    Some((existing, stack))
                        if stack.id() == displaced.id()
                            && host
                                .stacks
                                .info(&existing)
                                .is_some_and(|info| info.count < info.max_count)
                            && host
                                .stacks
                                .matches_components(&existing, &bytes, true, true)
                                == Some(true) =>
                    {
                        other = Some((
                            index,
                            existing,
                            stack.with_count(stack.count() + 1).bytes()?,
                        ));
                        break;
                    }
                    None if index < 36 && empty.is_none() => empty = Some(index),
                    _ => {}
                }
            }
            if other.is_none() {
                if let Some(index) = empty {
                    other = Some((index, Vec::new(), bytes));
                } else {
                    overflow = Some(bytes);
                }
            }
        }
    }
    // Exact no-op (same item offered to an occupied face) is still a successful pat.
    if old == potato.slots[usize::from(event.face)]
        && before == after
        && other.is_none()
        && overflow.is_none()
    {
        return Some(potato);
    }
    let replacement = potato.bytes()?;
    let edit = BlockEntityEdit {
        position: event.position,
        expected: &snapshot,
        replacement: &replacement,
    };
    let hand_edit = SlotEdit {
        slot: hand,
        expected: &before,
        replacement: &after,
    };
    let ok = if let Some(overflow) = overflow {
        host.transactions
            .compare_block_drop(event.world, player, hand_edit, edit, &overflow)
    } else if let Some((index, expected, replacement)) = other.as_ref() {
        host.transactions.compare(
            event.world,
            player,
            &[
                hand_edit,
                SlotEdit {
                    slot: *index,
                    expected,
                    replacement,
                },
            ],
            Some(edit),
        )
    } else {
        host.transactions
            .compare(event.world, player, &[hand_edit], Some(edit))
    };
    if !ok {
        return None;
    }
    changed(event.world, event.position, &potato);
    Some(potato)
}

fn pat(event: &UseBlock<'_>, potato: &Potato) {
    let Some(host) = HOST.get() else { return };
    let p = event.position;
    if let Some(dimension) = event.world.dimension_id() {
        let mut visuals = DISPLAYS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(visual) = visuals.get_mut(&(dimension, p))
            && visual.jump == 0
        {
            visual.jump = 20;
        }
    }
    host.effects.particles(
        event.world,
        "minecraft:heart",
        [
            f64::from(p.x) + 0.375 + rand::random::<f64>() * 0.25,
            f64::from(p.y) + 0.375,
            f64::from(p.z) + 0.375 + rand::random::<f64>() * 0.25,
        ],
        [0.0; 3],
        0.0,
        1,
    );
    if let Some(player) = event.player {
        host.mobs
            .award_advancement(player, "quark:content/pat_potato", "pat_potato");
    }
    if let Some(sound) = potato
        .root
        .get("name")
        .map(potato_name)
        .as_deref()
        .and_then(|name| match name {
            "shia labeouf" => Some("quark:block.potato.do_it"),
            "joe biden" => Some("quark:block.potato.soda"),
            "yungnickyoung" => Some("quark:block.potato.yung"),
            _ => None,
        })
        && let Some(dimension) = event.world.dimension_id()
    {
        let now = moddedmc_api::tick_count();
        let mut cooldowns = SOUND_COOLDOWNS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cooldowns
            .get(&(dimension, p))
            .is_none_or(|last| now.saturating_sub(*last) >= 20)
            && host
                .effects
                .play_sound(event.world, center(p), sound, abi::SOUND_BLOCKS, 1.0, 1.0)
        {
            cooldowns.insert((dimension, p), now);
        }
    }
    let mut children = potato
        .slots
        .iter()
        .flatten()
        .filter(|stack| stack.id() == ID);
    if let Some(child) = children.next() {
        let relation = if children.next().is_some() {
            "children"
        } else {
            let name = child
                .components()
                .and_then(|c| c.get("minecraft:custom_name"))
                .map(potato_name)
                .unwrap_or_default();
            child_relation(&name)
        };
        if let Some(player) = event.player.and_then(|entity| entity.as_player()) {
            item::child_message(player, relation);
        }
    }
}

fn component_text(component: &Value) -> String {
    fn append(value: &Value, out: &mut String) {
        match value {
            Value::String(text) => out.push_str(text),
            Value::Compound(fields) => {
                if let Some(text) = fields.get("text") {
                    append(text, out);
                }
                if let Some(extra) = fields.get("extra") {
                    append(extra, out);
                }
            }
            Value::List(values) => {
                for value in values {
                    append(value, out);
                }
            }
            _ => {}
        }
    }
    let mut text = String::new();
    append(component, &mut text);
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        // ChatFormatting.stripFormatting removes only the defined legacy
        // formatting codes, not arbitrary text following a section sign.
        if c == '§'
            && chars.peek().is_some_and(
                |next| matches!(next.to_ascii_lowercase(), '0'..='9' | 'a'..='f' | 'k'..='o' | 'r'),
            )
        {
            chars.next();
        } else {
            plain.push(c);
        }
    }
    plain
}

fn name_text(component: &Value) -> String {
    component_text(component).trim().to_lowercase()
}

fn potato_name(component: &Value) -> String {
    potato_info(component).name
}

struct PotatoInfo {
    name: String,
    enchanted: bool,
}

fn potato_info(component: &Value) -> PotatoInfo {
    let plain = name_text(component);
    for prefix in ["enchanted", "glowy", "shiny", "gay"] {
        if plain == prefix {
            return PotatoInfo {
                name: String::new(),
                enchanted: true,
            };
        }
        if let Some(rest) = plain.strip_prefix(prefix).and_then(|s| s.strip_prefix(' ')) {
            let rest = rest.trim();
            for color in [
                "light blue",
                "light gray",
                "light grey",
                "gay homosexual",
                "white",
                "orange",
                "magenta",
                "yellow",
                "lime",
                "pink",
                "gray",
                "grey",
                "cyan",
                "purple",
                "blue",
                "brown",
                "green",
                "red",
                "black",
                "blank",
                "rainbow",
                "lgbtq+",
                "lgbtq",
                "lgbt",
                "gay",
            ] {
                if rest == color {
                    return PotatoInfo {
                        name: String::new(),
                        enchanted: true,
                    };
                }
                if let Some(name) = rest.strip_prefix(color).and_then(|s| s.strip_prefix(' ')) {
                    return PotatoInfo {
                        name: name.trim().into(),
                        enchanted: true,
                    };
                }
            }
            return PotatoInfo {
                name: rest.into(),
                enchanted: true,
            };
        }
    }
    PotatoInfo {
        name: plain,
        enchanted: false,
    }
}

fn child_relation(name: &str) -> &'static str {
    match name {
        "girlstater" | "lesbiabtater" | "lesbiamtater" | "lesbiantater" | "lesbitater"
        | "lessbientater" => "daughter",
        "agendertater" | "enbytater" | "nbtater" | "nonbinarytater" | "robotater" | "wiretater"
        | "eutrotater" | "bob" | "snences" | "genderfluidtater" | "taterfluid" | "eggtater"
        | "tategg" | "transtater" => "child",
        "manytater" | "pluraltater" | "snorps" | "systater" | "systemtater" => "children",
        "tomater" => "tomato",
        _ => "son",
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.1875,
        f64::from(pos.z) + 0.5,
    ]
}
static MODELS: LazyLock<std::collections::HashSet<Box<str>>> = LazyLock::new(|| {
    let parsed: HashMap<String, serde_json::Value> = serde_json::from_str(include_str!(
        "../../resources/assets/quark/moddedmc/display_parts.json"
    ))
    .expect("Tiny Potato release model manifest");
    parsed
        .into_iter()
        .filter_map(|(k, v)| {
            v.is_string()
                .then(|| k.strip_prefix("tiny_potato/").map(Box::<str>::from))
                .flatten()
        })
        .collect()
});

fn model_name(name: &str, angry: bool) -> String {
    let normalized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '/' | '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if MODELS.contains(normalized.as_str()) {
        normalized
    } else if angry {
        "fallback/angry".into()
    } else {
        "fallback/default".into()
    }
}

fn body_stack(potato: &Potato, name: &str) -> Vec<u8> {
    let glint_name = potato.root.get("name").map(name_text).unwrap_or_default();
    let enchanted = potato
        .root
        .get("name")
        .is_some_and(|value| potato_info(value).enchanted);
    let model = model_name(name, potato.root.get("angery") == Some(&Value::Byte(1)));
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:item_model": format!("quark:moddedmc/parts/tiny_potato/{model}"),
            "minecraft:enchantment_glint_override": i8::from(enchanted),
            "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8, "quark:potato_glint_name": glint_name}
        }
    }))
    .expect("fixed Tiny Potato display stack")
}

#[derive(Default)]
struct Visual {
    body: Option<i32>,
    body_bytes: Vec<u8>,
    label: Option<i32>,
    label_bytes: Option<Vec<u8>>,
    name: String,
    facing: usize,
    jump: u8,
    slots: [Option<i32>; 6],
    items: [Option<Attachment>; 6],
}

fn label_stack(potato: &Potato, name: &str) -> Option<Vec<u8>> {
    if name.is_empty() {
        return None;
    }
    let component = potato.root.get("name")?.clone();
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:item_model": "quark:moddedmc/parts/tiny_potato_name_label",
            "minecraft:custom_name": component,
            "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8}
        }
    }))
    .ok()
}

fn facing_index(state: u32) -> Option<usize> {
    let content = CONTENT.get()?;
    let description = content.describe_state(state)?;
    let (_, properties) = description.split_once('[')?;
    let facing = properties
        .trim_end_matches(']')
        .split(',')
        .find_map(|prop| prop.strip_prefix("facing="))?;
    FACINGS.iter().position(|(value, _)| *value == facing)
}

fn rotate_y([x, y, z]: [f32; 3], angle: f32) -> [f32; 3] {
    let (s, c) = angle.sin_cos();
    [c * x + s * z, y, -s * x + c * z]
}

fn rotate_z([x, y, z]: [f32; 3], angle: f32) -> [f32; 3] {
    let (s, c) = angle.sin_cos();
    [c * x - s * y, s * x + c * y, z]
}

fn quaternion_mul([x, y, z, w]: [f32; 4], [a, b, c, d]: [f32; 4]) -> [f32; 4] {
    [
        w * a + x * d + y * c - z * b,
        w * b - x * c + y * d + z * a,
        w * c + x * b - y * a + z * d,
        w * d - x * a - y * b - z * c,
    ]
}

fn jump_wave(ticks: u8) -> f32 {
    if ticks.is_multiple_of(10) {
        0.0
    } else {
        (f32::from(ticks) / 10.0 * std::f32::consts::PI).sin()
    }
}

fn transform(
    pos: Pos,
    facing: usize,
    jump: u8,
    local: [f32; 3],
    item_yaw: f32,
    scale: f32,
    context: u8,
) -> ItemDisplay {
    let yaw = -f32::from(FACINGS[facing].1).to_radians();
    let wave = jump_wave(jump);
    let roll = (wave * 2.0).to_radians();
    let mut local = rotate_z(local, roll);
    local[0] += wave * 0.05;
    local[1] += wave.abs() * 0.2;
    let offset = rotate_y(local, yaw);
    let (ys, yc) = (yaw * 0.5).sin_cos();
    let (zs, zc) = (roll * 0.5).sin_cos();
    let (is, ic) = (item_yaw * 0.5).sin_cos();
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5 + f64::from(offset[0]),
            f64::from(pos.y) + f64::from(offset[1]),
            f64::from(pos.z) + 0.5 + f64::from(offset[2]),
        ],
        rotation: quaternion_mul(
            quaternion_mul([0., ys, 0., yc], [0., 0., zs, zc]),
            [0., is, 0., ic],
        ),
        scale,
        context,
        interpolation: 1,
    }
}

struct Attachment {
    bytes: Vec<u8>,
    local: [f32; 3],
    yaw: f32,
    scale: f32,
}

fn attachment(host: &Host, facing: usize, face: usize, stack: &Stack) -> Option<Attachment> {
    // Direction.toYRot order is south, west, north, east. The source
    // expresses face offsets relative to the potato's own facing.
    let side = match face {
        2..=5 => {
            let side = [2, 0, 1, 3][face - 2];
            [3, 4, 2, 5][(side + 4 - facing) % 4]
        }
        _ => face,
    };
    let child = stack.id() == ID;
    let bytes = stack.bytes()?;
    let block = child || host.stacks.info(&bytes).is_some_and(|info| info.block);
    let (mut offset, mut yaw) = match side {
        0 => ([0., -2.3, -0.88], 0.0),
        1 => ([0., -0.5, -0.4], 0.0),
        2 => ([0., -1.9, 0.02], 0.0),
        3 => ([0., -1.6, -0.89], 0.0),
        4 => ([-0.3, -1.9, -0.92], 0.0),
        _ => ([-0.3, -1.9, 0.04], 0.0),
    };
    let extra = if child {
        match side {
            0 => [0., 1.25, 0.5],
            1 => [0., -0.375, 0.5],
            2 => [0., -0.29, 0.6],
            3 => [0., -0.59, 0.26],
            4 => {
                let name = stack
                    .components()
                    .and_then(|c| c.get("minecraft:custom_name"))
                    .map(potato_name);
                [
                    0.95 + if name.as_deref() == Some("kingdaddydmac") {
                        0.55
                    } else {
                        0.
                    },
                    -0.29,
                    0.9,
                ]
            }
            _ => [-0.35, -0.29, -0.06],
        }
    } else if block {
        match side {
            0 | 2 => [0., 1., 0.6],
            1 => [0., 0.3, 0.5],
            3 => [0., 1., 0.5],
            4 => [1., 0.8, 1.],
            _ => [-0.4, 0.8, 0.],
        }
    } else {
        if matches!(side, 4 | 5) {
            yaw = -std::f32::consts::FRAC_PI_2;
            offset = rotate_y(offset, yaw);
        }
        [0.; 3]
    };
    for axis in 0..3 {
        offset[axis] += extra[axis];
    }
    if block && side == 2 {
        yaw = std::f32::consts::PI;
    }
    let scale = 1.0 / 3.5;
    let local = [
        offset[0] * scale,
        0.5 + offset[1] * scale,
        offset[2] * scale,
    ];
    Some(Attachment {
        bytes,
        local,
        yaw,
        scale: scale
            * if child {
                1.1
            } else if block {
                0.5
            } else {
                1.
            },
    })
}

fn project(
    displays: Displays,
    world: World<'_>,
    id: &mut Option<i32>,
    stack: &[u8],
    pose: &ItemDisplay,
    changed: bool,
) {
    if id.is_some_and(|old| {
        (!changed || displays.set_item(world, old, stack)) && displays.update(world, old, pose)
    }) {
        return;
    }
    if let Some(old) = id.take() {
        displays.remove(world, old);
    }
    *id = displays.spawn_item(world, stack, pose);
}

fn render(host: &Host, world: World<'_>, pos: Pos, visual: &mut Visual, changed: bool) {
    let visible = !matches!(visual.name.as_str(), "mami" | "soaryn")
        && (visual.name != "eloraam" || visual.jump == 0);
    if visible {
        let pose = transform(pos, visual.facing, visual.jump, [0., 0.5, 0.], 0., 1., 0);
        project(
            host.displays,
            world,
            &mut visual.body,
            &visual.body_bytes,
            &pose,
            changed,
        );
    } else if let Some(old) = visual.body.take() {
        host.displays.remove(world, old);
    }
    // The release shows names even when an easter egg hides the potato body.
    if let Some(bytes) = &visual.label_bytes {
        let pose = transform(pos, visual.facing, visual.jump, [0., 0.5, 0.], 0., 1., 0);
        project(
            host.displays,
            world,
            &mut visual.label,
            bytes,
            &pose,
            changed,
        );
    } else if let Some(old) = visual.label.take() {
        host.displays.remove(world, old);
    }
    for face in 0..6 {
        if let Some(part) = &visual.items[face] {
            let pose = transform(
                pos,
                visual.facing,
                visual.jump,
                part.local,
                part.yaw,
                part.scale,
                5,
            );
            project(
                host.displays,
                world,
                &mut visual.slots[face],
                &part.bytes,
                &pose,
                changed,
            );
        } else if let Some(old) = visual.slots[face].take() {
            host.displays.remove(world, old);
        }
    }
}

fn refresh(world: World<'_>, pos: Pos, potato: &Potato) {
    let Some((host, dimension)) = HOST.get().zip(world.dimension_id()) else {
        return;
    };
    let mut state = [abi::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return;
    }
    let Some(facing) = facing_index(state[0]) else {
        return;
    };
    let mut all = DISPLAYS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let visual = all.entry((dimension, pos)).or_default();
    visual.facing = facing;
    visual.name = potato.root.get("name").map(potato_name).unwrap_or_default();
    visual.body_bytes = body_stack(potato, &visual.name);
    visual.label_bytes = label_stack(potato, &visual.name);
    visual.items =
        std::array::from_fn(|face| attachment(host, facing, face, potato.slots[face].as_ref()?));
    render(host, world, pos, visual, true);
}

fn clear_displays(world: World<'_>, pos: Pos) {
    let Some((host, dimension)) = HOST.get().zip(world.dimension_id()) else {
        return;
    };
    SOUND_COOLDOWNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&(dimension, pos));
    if let Some(visual) = DISPLAYS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&(dimension, pos))
    {
        for id in visual
            .slots
            .into_iter()
            .chain(std::iter::once(visual.body))
            .chain(std::iter::once(visual.label))
            .flatten()
        {
            host.displays.remove(world, id);
        }
    }
}

pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let Some((host, dimension)) = HOST.get().zip(world.dimension_id()) else {
        return;
    };
    item::tick_players(world);
    for event in events {
        if is_potato(event.previous) && (event.reason == abi::UNLOADED || !is_potato(event.state)) {
            clear_displays(world, event.position);
        }
        if matches!(
            event.reason,
            abi::LOADED | abi::STATE_CHANGED | abi::MOVED_STATE_CHANGED | abi::EXTERNAL_NBT_CHANGED
        ) && is_potato(event.state)
            && let Some(potato) = world
                .entity_snapshot(event.position)
                .and_then(|s| Potato::read(&s.nbt))
        {
            refresh(world, event.position, &potato);
        }
    }
    let mut all = DISPLAYS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (&(id, pos), visual) in all.iter_mut() {
        if id != dimension {
            continue;
        }
        let moving = visual.jump != 0;
        visual.jump = visual.jump.saturating_sub(1);
        if visual.jump == 0 && rand::random_range(0..100) == 0 {
            visual.jump = 20;
        }
        if moving || visual.jump != 0 || time.is_multiple_of(20) {
            render(host, world, pos, visual, false);
        }
    }
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    // The SDK exposes one replacement callback per library. Dispatch pipe
    // inventory drops through the same hook when both Oddities modules run.
    super::pipe_routing::runtime::replaced(world, event);
    if !is_potato(event.previous)
        || is_potato(event.state)
        || matches!(event.reason, abi::MOVED_STATE_CHANGED | abi::UNLOADED)
    {
        return;
    }
    clear_displays(world, event.position);
    let Some((host, potato)) = HOST.get().zip(
        world
            .block_entity(event.position)
            .and_then(|b| Potato::read(&b)),
    ) else {
        return;
    };
    for stack in potato.slots.into_iter().flatten().filter_map(|s| s.bytes()) {
        host.stacks
            .spawn(world, center(event.position), [0.0, 0.1, 0.0], &stack);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn label_keeps_original_component_and_requires_nonempty_parsed_name() {
        let name = Value::String("Shiny Blank Bob".into());
        let potato = Potato {
            root: [("name".into(), name.clone())].into_iter().collect(),
            slots: Default::default(),
        };
        let stack = Stack::read(&label_stack(&potato, "bob").unwrap()).unwrap();
        assert_eq!(
            stack.components().unwrap().get("minecraft:custom_name"),
            Some(&name)
        );
        assert!(label_stack(&potato, "").is_none());
    }
    #[test]
    fn named_models_have_release_priority_and_client_local_date_fallback() {
        assert_eq!(model_name("bob", true), "bob");
        assert_eq!(model_name("kyle hyde", false), "kyle_hyde");
        assert_eq!(model_name("unknown", true), "fallback/angry");
        assert_eq!(model_name("", false), "fallback/default");
        assert_eq!(model_name("fallback/angry", false), "fallback/default");
    }

    #[test]
    fn jump_pose_preserves_pivot_and_two_release_bounces() {
        let pos = Pos { x: 0, y: 64, z: 0 };
        let rest = transform(pos, 2, 0, [0., 0.5, 0.], 0., 1., 0);
        assert_eq!(rest.position, [0.5, 64.5, 0.5]);
        assert_eq!(jump_wave(20), 0.);
        assert_eq!(jump_wave(10), 0.);
        assert!((jump_wave(15) + 1.).abs() < 1e-6);
        assert!((jump_wave(5) - 1.).abs() < 1e-6);
        let first = transform(pos, 2, 15, [0., 0.5, 0.], 0., 1., 0);
        let second = transform(pos, 2, 5, [0., 0.5, 0.], 0., 1., 0);
        assert!((first.position[1] - 64.7).abs() < 0.001);
        assert!((first.position[1] - second.position[1]).abs() < 1e-6);
        assert!((first.position[0] + second.position[0] - 1.).abs() < 1e-6);
        assert!((first.rotation.iter().map(|x| x * x).sum::<f32>() - 1.).abs() < 1e-6);
    }
    #[test]
    fn child_names_follow_release_prefixes_and_relations() {
        assert_eq!(
            child_relation(&potato_name(&Value::String(
                " Shiny Light Grey Bob ".into()
            ))),
            "child"
        );
        assert_eq!(
            child_relation(&potato_name(&Value::String("tomater".into()))),
            "tomato"
        );
        assert_eq!(child_relation("unknown"), "son");
        assert_eq!(child_relation("girlstater"), "daughter");
    }
    #[test]
    fn blank_rune_and_plain_color_names_follow_release() {
        let blank = potato_info(&Value::String(" Shiny Blank Bob ".into()));
        assert!(blank.enchanted);
        assert_eq!(blank.name, "bob");
        let plain = potato_info(&Value::String("Blank Bob".into()));
        assert!(!plain.enchanted);
        assert_eq!(plain.name, "blank bob");
        let prefix_only = potato_info(&Value::String("Glowy Blank".into()));
        assert!(prefix_only.enchanted);
        assert!(prefix_only.name.is_empty());
    }
    #[test]
    fn formatting_does_not_discard_literal_section_signs() {
        assert_eq!(
            potato_name(&Value::String("§AShiny Blank §rBob".into())),
            "bob"
        );
        assert_eq!(potato_name(&Value::String("§xBob".into())), "§xbob");
        assert_eq!(component_text(&Value::String("Bob§".into())), "Bob§");
        assert_eq!(
            model_name(&potato_name(&Value::String("§xBob".into())), false),
            "fallback/default"
        );
    }
    #[test]
    fn automation_fills_all_slots_in_order_and_requires_exact_output() {
        let mut potato = Potato {
            root: Compound::new(),
            slots: Default::default(),
        };
        let item = Stack(Compound::from([
            ("id".into(), Value::String("minecraft:diamond".into())),
            ("count".into(), Value::Int(1)),
        ]));
        let other = Stack(Compound::from([
            ("id".into(), Value::String("minecraft:emerald".into())),
            ("count".into(), Value::Int(1)),
        ]));
        for filled in 1..=6 {
            assert!(plan_automation(&mut potato, &item, None));
            assert!(potato.slots[..filled].iter().all(Option::is_some));
            assert!(potato.slots[filled..].iter().all(Option::is_none));
        }
        assert!(!plan_automation(&mut potato, &other, None));
        assert!(!plan_automation(&mut potato, &other, Some(2)));
        assert!(!plan_automation(&mut potato, &item, Some(6)));
        assert!(plan_automation(&mut potato, &item, Some(2)));
        assert!(plan_automation(&mut potato, &other, None));
        assert_eq!(potato.slots[2].as_ref(), Some(&other));
        assert!(!plan_automation(&mut potato, &item.with_count(2), Some(0)));
    }
    #[test]
    fn face_storage_keeps_components_and_rejects_duplicate_slots() {
        let mut potato = Potato {
            root: Compound::new(),
            slots: Default::default(),
        };
        let stack=Stack::read(&fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:diamond","count":1i32,"components":{"minecraft:custom_data":{"marker":17i32}}})).unwrap()).unwrap();
        potato.slots[2] = Some(stack.clone());
        potato.slots[5] = Some(stack.clone());
        let read = Potato::read(&potato.bytes().unwrap()).unwrap();
        assert_eq!(read.slots, potato.slots);
        assert_eq!(read.occupied(), 2);
        let mut bad: Compound = fastnbt::from_bytes(&potato.bytes().unwrap()).unwrap();
        if let Some(Value::List(items)) = bad.get_mut("Items") {
            items.push(items[0].clone());
        }
        assert!(Potato::read(&fastnbt::to_bytes(&bad).unwrap()).is_none());
    }
}
