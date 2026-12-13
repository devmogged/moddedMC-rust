//! SeedPouchModule and SeedPouchItem from Quark 4.1-490.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::{Value, nbt};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    containers::{self, Containers},
    content::{Content, World, WorldExtension},
    effects::{self, Effects, SOUND_PLAYERS},
    entities::{self, EntitiesExtension, Entity},
    hotbar_placement::{self, StoredItemInsert, StoredItemPlacement},
    interaction::{UseOnBlock, UseResult},
    items::{self, ItemGauge, Items},
    mobs::{self, Mobs, MobsExtension},
    player_transactions::{
        self, ArchiveEdit, ArchiveTransfers, DroppedItemEdit, SlotEdit, StackEdit, TransferHooks,
    },
    saved_data::{self, Key, SavedData},
    stack_interactions::{self, Change, Interaction, StackInteractions},
    stacks::{self, ItemStacks, StacksExtension},
};
use serde::Deserialize;

pub(crate) const ID: &str = "quark:seed_pouch";
const CONFIG: &str = "seed-pouch.json";
const SEEDS: &str = "quark:seed_pouch_holdable";
const FERTILIZERS: &str = "quark:seed_pouch_fertilizers";
const VERTICAL: &str = "quark:seed_pouch_vertical_placement";
const STORED: &str = "quark:stored_item";
const COUNT: &str = "quark:item_count";
const INSERT: u32 = 1;
const REMOVE: u32 = 2;
const INSERT_SOUND: &str = "minecraft:item.bundle.insert";
type Compound = HashMap<String, Value>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Config {
    max_items: i32,
    shift_range: i32,
    allow_fertilizer: bool,
    fertilizer_shift_range: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_items: 640,
            shift_range: 3,
            allow_fertilizer: true,
            fertilizer_shift_range: 3,
        }
    }
}

struct Host {
    config: Config,
    content: Content,
    items: Items,
    clicks: StackInteractions,
    placement: StoredItemPlacement,
    stacks: ItemStacks,
    transfers: ArchiveTransfers,
    hooks: TransferHooks,
    data: SavedData,
    mobs: Mobs,
    effects: Effects,
    containers: Containers,
}

static HOST: OnceLock<Host> = OnceLock::new();
static PICKUP: OnceLock<Key> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !crate::module_enabled(CONFIG) {
        return Ok(());
    }
    let config = std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let stacks = stacks::require()?;
    let items = items::require()?;
    items.require_item_gauge()?;
    stacks.require_extension(StacksExtension::Component)?;
    stacks.require_extension(StacksExtension::Match)?;
    content.require_extension(WorldExtension::Bonemeal)?;
    content.require_extension(WorldExtension::DescribeState)?;
    content.require_extension(WorldExtension::RandomDistributions)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = HOST.set(Host {
        config,
        content,
        items,
        stacks,
        mobs,
        clicks: stack_interactions::require()?,
        placement: hotbar_placement::require_stored()?,
        transfers: player_transactions::require_archive_transfers()?,
        hooks: player_transactions::require_transfer_hooks()?,
        data: saved_data::require()?,
        effects: effects::require()?,
        containers: containers::require()?,
    });
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return Ok(());
    };
    host.clicks.register::<Pouch>(reg, ID)?;
    host.items.item_gauge(
        reg,
        ID,
        &ItemGauge {
            data_key: COUNT,
            capacity: host.config.max_items.max(1),
            bar_color: 0x6666ff,
            text_color: 0xaaaaaa,
            unit: "",
        },
    )?;
    let key = host.data.register(reg, "seed_pouch_pickup")?;
    PICKUP
        .set(key)
        .map_err(|_| RegistrationError::DuplicateId)?;
    host.hooks.on_pickup(reg, pickup)
}

fn field<'a>(map: &'a mut Compound, key: &str) -> Option<&'a mut Compound> {
    match map
        .entry(key.into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(fields) => Some(fields),
        _ => None,
    }
}

/// Keep a single complete item image. The quantity can exceed a native stack.
struct Pouch {
    stack: Compound,
    seed: Vec<u8>,
    count: i32,
}

impl Pouch {
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut stack: Compound = fastnbt::from_bytes(bytes).ok()?;
        if !matches!(stack.get("id"), Some(Value::String(id)) if id == ID)
            || stack.get("count") != Some(&Value::Int(1))
        {
            return None;
        }
        let data = field(field(&mut stack, "components")?, "minecraft:custom_data")?;
        let (seed, count) = match (data.get(STORED), data.get(COUNT)) {
            (None, None) => (Vec::new(), 0),
            (Some(Value::Compound(item)), Some(Value::Int(n @ 1..)))
                if item.get("count") == Some(&Value::Int(1)) =>
            {
                (fastnbt::to_bytes(item).ok()?, *n)
            }
            _ => return None,
        };
        Some(Self { stack, seed, count })
    }

    fn image(&self, host: &Host, count: i32) -> Option<Vec<u8>> {
        let mut stack = self.stack.clone();
        let parts = field(&mut stack, "components")?;
        let data = field(parts, "minecraft:custom_data")?;
        if count == 0 {
            data.remove(STORED);
            data.remove(COUNT);
            if data.is_empty() {
                parts.remove("minecraft:custom_data");
            }
        } else {
            data.insert(
                STORED.into(),
                Value::Compound(fastnbt::from_bytes(&self.seed).ok()?),
            );
            data.insert(COUNT.into(), Value::Int(count));
        }
        let model = field(parts, "minecraft:custom_model_data")?;
        // The native component serializes all four lists, even empty ones.
        for key in ["colors", "strings", "floats"] {
            model
                .entry(key.into())
                .or_insert_with(|| Value::List(Vec::new()));
        }
        let Value::List(flags) = model
            .entry("flags".into())
            .or_insert_with(|| Value::List(Vec::new()))
        else {
            return None;
        };
        if flags.is_empty() {
            flags.push(Value::Byte(0));
        }
        flags[0] = Value::Byte(i8::from(count != 0));
        if count == 0
            && flags.len() == 1
            && ["colors", "strings", "floats"]
                .iter()
                .all(|k| matches!(model.get(*k),Some(Value::List(v)) if v.is_empty()))
        {
            parts.remove("minecraft:custom_model_data");
        }
        let name = "minecraft:custom_name";
        if matches!(parts.get(name), Some(Value::Compound(value)) if matches!(value.get("translate"),Some(Value::String(key)) if key=="item.quark.seed_pouch"))
        {
            parts.remove(name);
        }
        if count > 0 && !parts.contains_key(name) {
            let text = ["minecraft:custom_name", "minecraft:item_name"]
                .iter()
                .find_map(|key| {
                    let raw = host.stacks.component(&self.seed, key)?;
                    fastnbt::from_bytes::<Compound>(&raw).ok()?.remove("value")
                });
            if let Some(text) = text {
                let text = if let Value::String(s) = text {
                    nbt!({"text":s,"italic":0_i8})
                } else {
                    text
                };
                parts.insert(
                    name.into(),
                    nbt!({
                        "translate":"item.quark.seed_pouch", "italic":0_i8,
                        "extra":[{"text":" (","italic":0_i8},text,{"text":")","italic":0_i8}]
                    }),
                );
            }
        }
        fastnbt::to_bytes(&stack).ok()
    }

    fn absorb(&mut self, host: &Host, other: &[u8]) -> Option<Vec<u8>> {
        let count = i32::try_from(host.stacks.info(other)?.count).ok()?;
        let accepted = count.min(host.config.max_items.checked_sub(self.count)?);
        if accepted <= 0 {
            return None;
        }
        if self.count == 0 {
            if !(host.stacks.in_tag(other, SEEDS)?
                || host.config.allow_fertilizer && host.stacks.in_tag(other, FERTILIZERS)?)
            {
                return None;
            }
            self.seed = crate::change_count(other, 1 - count)?;
        } else if crate::item_id(&self.seed)? != crate::item_id(other)?
            || !host
                .stacks
                .matches_components(&self.seed, other, true, true)?
        {
            return None;
        }
        self.count += accepted;
        crate::change_count(other, -accepted)
    }

    fn extract(&mut self, host: &Host) -> Option<Vec<u8>> {
        let max = i32::try_from(host.stacks.info(&self.seed)?.max_count).ok()?;
        let taken = self.count.min(max);
        if taken <= 0 {
            return None;
        }
        self.count -= taken;
        crate::change_count(&self.seed, taken - 1)
    }
}

impl Interaction for Pouch {
    fn click(stack: &[u8], other: &[u8], _: bool, secondary: bool) -> Option<Change> {
        if !secondary {
            return None;
        }
        let host = HOST.get()?;
        let mut pouch = Pouch::read(stack)?;
        let (other, event) = if other.is_empty() {
            (pouch.extract(host)?, REMOVE)
        } else {
            (pouch.absorb(host, other)?, INSERT)
        };
        Some(Change {
            stack: pouch.image(host, pouch.count)?,
            other,
            event,
        })
    }

    fn committed(world: World<'_>, player: Entity<'_>, event: u32) {
        if let (Some(host), Some(view), Some(pitch)) =
            (HOST.get(), player.view(), world.random_float())
        {
            let sound = if event == INSERT {
                INSERT_SOUND
            } else {
                "minecraft:item.bundle.remove_one"
            };
            host.effects.play_sound(
                world,
                view.position,
                sound,
                SOUND_PLAYERS,
                0.8,
                0.8 + pitch * 0.4,
            );
        }
    }
}

fn pickup(world: World<'_>, player: Entity<'_>, entity: Entity<'_>, raw: &[u8]) -> bool {
    let Some(host) = HOST.get() else { return false };
    let Some(selected) = player.player_selected_slot() else {
        return false;
    };
    for slot in [selected, 40] {
        if player.player_inventory_item(slot).as_deref() == Some(ID)
            && collect(host, world, player, slot, entity, raw) == Some(true)
        {
            if let (Some(view), Some(a), Some(b)) =
                (player.view(), world.random_float(), world.random_float())
            {
                host.effects.play_sound(
                    world,
                    view.position,
                    INSERT_SOUND,
                    SOUND_PLAYERS,
                    0.2,
                    (a - b) * 1.4 + 2.0,
                );
            }
            return true;
        }
    }
    false
}

fn collect(
    host: &Host,
    world: World<'_>,
    player: Entity<'_>,
    slot: u32,
    entity: Entity<'_>,
    raw: &[u8],
) -> Option<bool> {
    let before = player.player_inventory_stack(slot)?;
    let mut pouch = Pouch::read(&before)?;
    if pouch.count == 0 {
        return None;
    }
    let remaining = pouch.absorb(host, raw)?;
    let after = pouch.image(host, pouch.count)?;
    let key = *PICKUP.get()?;
    // The transfer journal requires a changed archive image on every pickup,
    // including a second debit from the same partially collected entity.
    let journal = host.transfers.read(world, key)?;
    let revision = match journal.as_deref() {
        Some(bytes) => u64::from_le_bytes(bytes.try_into().ok()?),
        None => 0,
    };
    Some(host.transfers.compare(
        world,
        player,
        ArchiveEdit {
            key,
            expected: journal.as_deref(),
            replacement: &revision.wrapping_add(1).to_le_bytes(),
            slots: &[SlotEdit {
                slot,
                expected: &before,
                replacement: &after,
            }],
            selected: if slot == 40 {
                None
            } else {
                Some(u8::try_from(slot).ok()?)
            },
            selected_after: None,
            cursor: None,
            item: Some(DroppedItemEdit {
                entity,
                uuid: host.mobs.uuid(entity)?,
                stack: StackEdit {
                    expected: raw,
                    replacement: &remaining,
                },
            }),
        },
    ))
}

fn planting_area(origin: Pos, face: u8, vertical: bool, range: i32) -> Vec<Pos> {
    let range = range.clamp(0, 16);
    let mut positions = Vec::new();
    for i in 0..range * range {
        let a = i % range - range / 2;
        let b = i / range - range / 2;
        let [x, y, z] = match (vertical, face) {
            (true, 2 | 3) => [a, b, 0],
            (true, 4 | 5) => [0, a, b],
            (true, _) => [0, 0, 0],
            (false, _) => [a, 0, b],
        };
        positions.push(Pos {
            x: origin.x + x,
            y: origin.y + y,
            z: origin.z + z,
        });
    }
    positions
}

pub(crate) fn use_pouch(args: &mut UseOnBlock<'_>) -> UseResult {
    use_inner(args).unwrap_or(UseResult::Pass)
}

fn deposit(args: &UseOnBlock<'_>, host: &Host, pouch: &Pouch, before: &[u8]) -> Option<bool> {
    // Quark asks the chest's north-side handler and fills in slot order.
    const NORTH: u8 = 2;
    if !host
        .containers
        .player_may_access(args.world, args.player?, args.position)
    {
        return Some(false);
    }
    let chest = host.containers.at(args.world, args.position, NORTH)?;
    let max = i32::try_from(host.stacks.info(&pouch.seed)?.max_count).ok()?;
    let mut remaining = pouch.count;
    let mut edits = Vec::new();
    for slot in 0..chest.slots()? {
        let take = remaining.min(max);
        let expected = chest.stack(slot).unwrap_or_default();
        let stack = crate::change_count(&pouch.seed, take - 1)?;
        let rest = chest.insert(slot, &stack, true)?;
        let moved = if rest.is_empty() {
            take
        } else {
            take - i32::try_from(host.stacks.info(&rest)?.count).ok()?
        };
        if moved <= 0 {
            continue;
        }
        remaining -= moved;
        edits.push(StoredItemInsert {
            slot,
            expected,
            offered: crate::change_count(&pouch.seed, moved - 1)?,
            hand_after: pouch.image(host, remaining)?,
        });
        if remaining == 0 {
            break;
        }
    }
    if edits.is_empty() {
        args.action_bar("The inventory you are trying to insert into is full...");
        return Some(false);
    }
    Some(host.placement.insert(args, NORTH, before, &edits) > 0)
}

fn use_inner(args: &mut UseOnBlock<'_>) -> Option<UseResult> {
    let host = HOST.get()?;
    let mut before = args.stack.read()?;
    let mut pouch = Pouch::read(&before)?;
    if pouch.count == 0 {
        return None;
    }
    let mut deposited = false;
    if args.sneaking
        && let Some(state) = args.world.block_state(args.position)
        && let Some(block) = host.content.describe_state(state)
        && matches!(
            block.split('[').next(),
            Some("minecraft:chest" | "minecraft:trapped_chest")
        )
        && deposit(args, host, &pouch, &before).unwrap_or(false)
    {
        deposited = true;
        // An inventory may have accepted only part of the pouch. Quark
        // still attempts the surrounding planting area with what remains.
        before = args.stack.read()?;
        pouch = Pouch::read(&before)?;
        if pouch.count == 0 {
            return Some(UseResult::Consume);
        }
    }
    let is_seed = host.stacks.in_tag(&pouch.seed, SEEDS)?;
    let range = if !args.sneaking {
        1
    } else if is_seed {
        host.config.shift_range
    } else {
        host.config.fertilizer_shift_range
    };
    let vertical = host.stacks.in_tag(&pouch.seed, VERTICAL)?;
    let positions = planting_area(args.position, args.face, vertical, range);
    let mut used = 0;
    if crate::item_id(&pouch.seed)? == "minecraft:bone_meal" {
        let player = args.player?;
        for pos in positions {
            if !host.containers.player_may_access(args.world, player, pos) {
                continue;
            }
            if let Some(state) = args.world.block_state(pos)
                && args.world.bonemeal(pos, state)
            {
                used += 1;
                host.effects.particles(
                    args.world,
                    "minecraft:happy_villager",
                    pos.center(),
                    [0.5; 3],
                    0.02,
                    15,
                );
                if !args.creative && used == pouch.count {
                    break;
                }
            }
        }
        if used > 0 && !args.creative {
            args.stack.write(&pouch.image(host, pouch.count - used)?);
        }
    } else {
        let limit = if args.creative {
            positions.len()
        } else {
            positions.len().min(pouch.count as usize)
        };
        let hands: Vec<_> = (1..=limit)
            .map(|i| {
                if args.creative {
                    Some(before.clone())
                } else {
                    pouch.image(host, pouch.count - i as i32)
                }
            })
            .collect::<Option<_>>()?;
        used = host
            .placement
            .place(args, &pouch.seed, &before, &positions, &hands) as i32;
    }
    Some(if used > 0 || deposited {
        UseResult::Consume
    } else if args.sneaking {
        UseResult::Fail
    } else {
        UseResult::Pass
    })
}
