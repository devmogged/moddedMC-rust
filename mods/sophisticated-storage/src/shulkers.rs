use std::{collections::HashSet, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        CloneItemResult, Content, ContentEvent, NativeBlockDrop, NativeBlockLootResult, World,
        WorldExtension,
    },
    crafting::Finish,
    interaction::{Interaction, InteractionExtension, PlayerWillDestroy},
    loaded_volume,
    stack_interactions::{self, Change, WorldInteraction},
};

use crate::{
    API, View,
    blocks::{FACES, Family, STORAGE, Storage, storage},
    inventory::{Compound, Inventory},
    names, packing, wood,
};

pub(crate) const COLORS: &[&str] = &[
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
pub(crate) const CONVERSION_SUFFIX: &str = "_shulker_box_to_sophisticated";
const COLOR: &str = "color";

struct Admission {
    disallowed: HashSet<String>,
    container_items_disallowed: bool,
}

impl Default for Admission {
    fn default() -> Self {
        Self {
            disallowed: crate::release_startup_id_lists::DISALLOWED_ITEMS
                .iter()
                .copied()
                .map(str::to_owned)
                .collect(),
            container_items_disallowed: crate::release_settings::CONTAINER_ITEMS_DISALLOWED,
        }
    }
}

impl Admission {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let mut rules = Self::default();
        let object = json.as_object()?;
        if let Some(value) = object.get("containerItemsDisallowed") {
            rules.container_items_disallowed = value.as_bool()?;
        }
        let Some(entries) = object.get("disallowedItems") else {
            return Some(rules);
        };
        for entry in entries.as_array()? {
            let id = entry.as_str()?;
            let (namespace, path) = id.split_once(':')?;
            let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b);
            if namespace.is_empty()
                || path.is_empty()
                || !namespace.bytes().all(valid)
                || !path.bytes().all(|b| valid(b) || b == b'/')
            {
                return None;
            }
            rules.disallowed.insert(id.to_owned());
        }
        Some(rules)
    }

    fn accepts(&self, id: &str, stack: &[u8]) -> bool {
        !is_shulker_id(id)
            && !self.disallowed.contains(id)
            && !(self.container_items_disallowed
                && API.get().is_some_and(|api| {
                    api.stacks
                        .in_tag(stack, "moddedmc:non_nestable_container_items")
                        == Some(true)
                }))
    }
}

static ADMISSION: OnceLock<Admission> = OnceLock::new();

pub(crate) fn configure() {
    ADMISSION.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("shulker.json")) {
            Ok(bytes) => Admission::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid shulker.json; using release defaults");
                Admission::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Admission::default(),
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read shulker.json; using release defaults");
                Admission::default()
            }
        },
    );
}

pub(crate) fn conversion_color(recipe: &str) -> Option<&str> {
    let color = recipe
        .strip_prefix("sophisticatedstorage:")?
        .strip_suffix(CONVERSION_SUFFIX)?;
    COLORS.contains(&color).then_some(color)
}

pub(crate) fn convert_vanilla(recipe: &Finish<'_>, color: &str) -> Option<Vec<u8>> {
    let source_id = format!("minecraft:{color}_shulker_box");
    let source = recipe.grid.iter().find_map(|stack| {
        let stack: Compound = fastnbt::from_bytes(stack).ok()?;
        matches!(stack.get("id"), Some(Value::String(id)) if *id == source_id).then_some(stack)
    })?;
    let contents = match source.get("components") {
        None => &[][..],
        Some(Value::Compound(components)) => match components.get("minecraft:container") {
            None => &[][..],
            Some(Value::List(contents)) => contents.as_slice(),
            _ => return None,
        },
        _ => return None,
    };

    let result: Compound = fastnbt::from_bytes(recipe.result).ok()?;
    let Value::String(id) = result.get("id")? else {
        return None;
    };
    let storage = STORAGE.iter().find(|storage| storage.id == id)?;
    if contents.len() > 27 {
        return None;
    }
    let mut slots = vec![None; 27];
    for entry in contents {
        let Value::Compound(entry) = entry else {
            return None;
        };
        let (Value::Int(slot), Value::Compound(item)) = (entry.get("slot")?, entry.get("item")?)
        else {
            return None;
        };
        if slots
            .get_mut(usize::try_from(*slot).ok()?)?
            .replace(item)
            .is_some()
        {
            return None;
        }
    }

    let prototype = empty_color(storage, color)?;
    let mut inventory = Inventory::read_storage(&prototype, storage)?;
    let stacks = API.get()?.stacks;
    for item in slots.into_iter().flatten() {
        let item = fastnbt::to_bytes(item).ok()?;
        if !accepts(storage, &item) {
            return None;
        }
        inventory.insert(&item, stacks.info(&item)?.max_count)?;
    }
    let item = colored_item(recipe.result, color)?;
    stacks.portable_block_entity(&item, &inventory.encode()?)
}

fn empty_color(storage: &Storage, color: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(storage.id.into())),
        (COLOR.into(), Value::String(color.into())),
    ]))
    .ok()
}

fn saved_color(saved: &[u8]) -> Option<String> {
    let mut saved: Compound = fastnbt::from_bytes(saved).ok()?;
    let Value::String(color) = saved.remove(COLOR)? else {
        return None;
    };
    COLORS.contains(&color.as_str()).then_some(color)
}

fn colored_item(item: &[u8], color: &str) -> Option<Vec<u8>> {
    let mut item: Compound = fastnbt::from_bytes(item).ok()?;
    let Value::Compound(components) = item
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    components.insert(
        "minecraft:item_model".into(),
        Value::String(format!("sophisticatedstorage:{color}_shulker_box")),
    );
    // The Java wire ItemModel is the logical registry identity. An explicit
    // alias survives in native NBT but cannot select the stock render by
    // itself. Reserve only an unused suffix of visual flags, with a witness
    // that lets a real cauldron wash retire exactly our own projection.
    let index = COLORS.iter().position(|&candidate| candidate == color)?;
    project_legacy_color(components, index);
    fastnbt::to_bytes(&item).ok()
}

const COLOR_VISUAL: &str = "sophisticatedstorage:legacy_shulker_visual";
const MODEL_DATA: &str = "minecraft:custom_model_data";
const CUSTOM_DATA: &str = "minecraft:custom_data";
// 48: has legacy color, 49..=52: little-endian index into COLORS.
// This optional presentation suffix cannot overwrite an existing flag.
const COLOR_FLAG: usize = 48;
const COLOR_END: usize = COLOR_FLAG + 5;

fn color_flags(index: usize) -> [Value; 5] {
    std::array::from_fn(|bit| {
        let enabled = if bit == 0 {
            true
        } else {
            index & (1 << (bit - 1)) != 0
        };
        Value::Byte(i8::from(enabled))
    })
}

fn project_legacy_color(parts: &mut Compound, color: usize) {
    if parts.contains_key("!minecraft:custom_model_data")
        || parts.contains_key("!minecraft:custom_data")
    {
        return;
    }
    let mut model = match parts.get(MODEL_DATA) {
        None => Compound::new(),
        Some(Value::Compound(model)) => model.clone(),
        _ => return,
    };
    let mut custom = match parts.get(CUSTOM_DATA) {
        None => Compound::new(),
        Some(Value::Compound(custom)) if !custom.contains_key(COLOR_VISUAL) => custom.clone(),
        _ => return,
    };
    let mut flags = match model.get("flags") {
        None => Vec::new(),
        Some(Value::List(flags))
            if flags.len() <= COLOR_FLAG
                && flags.iter().all(|flag| matches!(flag, Value::Byte(0 | 1))) =>
        {
            flags.clone()
        }
        _ => return,
    };
    // Save the previous prefix length and whether the whole component was
    // present, without leaking the source stack or losing authored fields.
    let Ok(saved) = i32::try_from(
        color
            | (flags.len() << 4)
            | if parts.contains_key(MODEL_DATA) {
                1024
            } else {
                0
            },
    ) else {
        return;
    };
    flags.resize(COLOR_FLAG, Value::Byte(0));
    flags.extend(color_flags(color));
    model.insert("flags".into(), Value::List(flags));
    custom.insert(COLOR_VISUAL.into(), Value::Int(saved));
    parts.insert(MODEL_DATA.into(), Value::Compound(model));
    parts.insert(CUSTOM_DATA.into(), Value::Compound(custom));
}

/// Retire the exact owner-created color suffix, not arbitrary client or
/// player-authored CustomModelData. Keep unrelated flags, strings, floats
/// and colors. Older raw color aliases without our witness are unchanged.
pub(crate) fn clear_legacy_visual(parts: &mut Compound) -> Option<()> {
    let Some(Value::Compound(custom)) = parts.get(CUSTOM_DATA) else {
        return Some(());
    };
    let Some(saved) = custom.get(COLOR_VISUAL) else {
        return Some(());
    };
    let Value::Int(saved) = saved else {
        return None;
    };
    let saved = usize::try_from(*saved).ok()?;
    if saved >= 2048 {
        return None;
    }
    let original_len = (saved >> 4) & 63;
    let had_model = saved & 1024 != 0;
    let color = saved & 15;
    if original_len > COLOR_FLAG || color >= COLORS.len() {
        return None;
    }
    let Some(Value::Compound(model)) = parts.get_mut(MODEL_DATA) else {
        return None;
    };
    let Some(Value::List(flags)) = model.get_mut("flags") else {
        return None;
    };
    if flags.get(COLOR_FLAG..COLOR_END)? != color_flags(color).as_slice() {
        return None;
    }
    if flags.len() == COLOR_END
        && flags[original_len..COLOR_FLAG]
            .iter()
            .all(|flag| *flag == Value::Byte(0))
    {
        flags.truncate(original_len);
    } else {
        // Keep later additions or newly authored padding in place.
        flags[COLOR_FLAG..COLOR_END].fill(Value::Byte(0));
    }
    let empty = !had_model
        && model.iter().all(|(key, field)| {
            matches!(key.as_str(), "flags" | "floats" | "strings" | "colors")
                && matches!(field, Value::List(values) if values.is_empty())
        });
    if empty {
        parts.remove(MODEL_DATA);
    }
    let Some(Value::Compound(custom)) = parts.get_mut(CUSTOM_DATA) else {
        return None;
    };
    custom.remove(COLOR_VISUAL);
    Some(())
}

#[cfg(test)]
#[test]
fn legacy_shulker_visual_preserves_existing_model_fields_and_unrelated_flags() {
    let Value::Compound(mut parts) = fastnbt::nbt!({
        "minecraft:custom_model_data":{"flags":[1i8,0i8],"strings":["keep"],"colors":[7i32]},
        "minecraft:custom_data":{"Other":18}
    }) else {
        panic!("compound")
    };
    let before = parts.clone();
    project_legacy_color(&mut parts, 14);
    let Value::Compound(model) = &parts[MODEL_DATA] else {
        panic!("model")
    };
    let Value::List(flags) = &model["flags"] else {
        panic!("flags")
    };
    assert_eq!(&flags[..2], &[Value::Byte(1), Value::Byte(0)]);
    assert_eq!(&flags[COLOR_FLAG..COLOR_END], &color_flags(14));
    clear_legacy_visual(&mut parts).unwrap();
    assert_eq!(parts, before);

    let mut fresh = Compound::new();
    project_legacy_color(&mut fresh, 14);
    clear_legacy_visual(&mut fresh).unwrap();
    assert!(!fresh.contains_key(MODEL_DATA));
    let Some(Value::Compound(custom)) = fresh.get(CUSTOM_DATA) else {
        panic!("custom")
    };
    assert!(custom.is_empty());
}

pub(crate) fn restore_color(world: World<'_>, event: &ContentEvent) {
    let color_state = || {
        let api = API.get()?;
        let storage = storage(event.state)?;
        if storage.family != Family::Shulker {
            return None;
        }
        let description = api.content.describe_state(event.state)?;
        let face = facing(&description)?;
        let snapshot = world.entity_snapshot(event.position)?;
        if snapshot.state != event.state {
            return None;
        }
        let color = saved_color(&snapshot.nbt)?;
        api.content
            .state(&format!("{}[color={color},facing={face}]", storage.id))
    };
    if let Some(destination) = color_state()
        && destination != event.state
    {
        world.compare_state(event.position, event.state, destination);
    }
}

fn facing(description: &str) -> Option<&str> {
    description
        .strip_suffix(']')?
        .rsplit_once("facing=")
        .map(|(_, face)| face)
}

pub(crate) fn require(
    content: Content,
    interaction: Interaction,
) -> Result<(), InterfaceUnavailable> {
    content.require_native_block_loot()?;
    content.require_clone_item()?;
    content.require_extension(WorldExtension::CompareState)?;
    interaction.require_extension(InteractionExtension::PlayerWillDestroy)?;
    loaded_volume::require()?;
    Ok(())
}

pub(crate) fn register(
    content: Content,
    interaction: Interaction,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    content.on_native_block_loot(reg, customize_drop)?;
    content.on_clone_item(reg, clone_item)?;
    interaction.on_player_will_destroy(reg, creative_drop)?;
    let interactions =
        stack_interactions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let live = stack_interactions::world_available();
    for storage in STORAGE
        .iter()
        .filter(|storage| storage.family == Family::Shulker)
    {
        if live {
            stack_interactions::register_world::<QuickStash>(reg, storage.id)?;
        } else {
            interactions.register::<QuickStash>(reg, storage.id)?;
        }
    }
    Ok(())
}

struct QuickStash;

impl stack_interactions::Interaction for QuickStash {
    fn click(stack: &[u8], other: &[u8], _on_cursor: bool, secondary: bool) -> Option<Change> {
        quick_stash(None, stack, other, secondary)
    }
}

impl WorldInteraction for QuickStash {
    fn click(
        world: World<'_>,
        stack: &[u8],
        other: &[u8],
        _on_cursor: bool,
        secondary: bool,
    ) -> Option<Change> {
        quick_stash(Some(world), stack, other, secondary)
    }
}

fn quick_stash(
    world: Option<World<'_>>,
    stack: &[u8],
    other: &[u8],
    secondary: bool,
) -> Option<Change> {
    if !secondary {
        return None;
    }
    let mut shell = crate::inventory::decode_stack(stack)?;
    let storage = STORAGE
        .iter()
        .find(|s| s.family == Family::Shulker && Some(s.id) == crate::filters::item_id(&shell))?;
    if shell.get("count") != Some(&Value::Int(1)) {
        return None;
    }
    let components = crate::filters::compound(&shell, "components");
    let custom = components.and_then(|c| crate::filters::compound(c, "minecraft:custom_data"));
    let data = match custom.and_then(|c| c.get("pumpkin:portable_block_entity")) {
        Some(Value::Compound(data)) => data.clone(),
        Some(_) => return None,
        None => Compound::from([("id".into(), Value::String(storage.id.into()))]),
    };
    if crate::filters::item_id(&data) != Some(storage.id)
        || crate::linked_storage::is_marked(&data)
        || crate::linked_storage::is_pair_primary(&data)
        || crate::linked_storage::belongs_to_pair(&data)
    {
        return None;
    }
    if components.is_some_and(|c| {
        c.contains_key("minecraft:container") || c.contains_key("minecraft:block_entity_data")
    }) {
        return None;
    }
    let mut inventory = Inventory::read_storage(&fastnbt::to_bytes(&data).ok()?, storage)?;
    let carried_auxiliary =
        world.is_some() && inventory.admit_carried_iron_shulker_layout(storage, &data);
    let StashQuote::Admitted(rest) = stash_offer_in(
        world,
        storage,
        &mut inventory,
        other,
        carried_auxiliary,
        true,
        false,
    )?
    else {
        return None;
    };
    // The host's attach operation only accepts a bare stack. Reattach
    // precisely the validated body we just edited, leaving all other item
    // components from the original physical Shulker intact.
    if let Some(Value::Compound(components)) = shell.get_mut("components")
        && let Some(Value::Compound(custom)) = components.get_mut("minecraft:custom_data")
    {
        custom.remove("pumpkin:portable_block_entity");
    }
    let packed = attach(
        storage,
        &fastnbt::to_bytes(&shell).ok()?,
        &inventory.encode()?,
    )?;
    Some(Change {
        stack: packed,
        other: rest,
        event: 0,
    })
}

fn supported_stash_upgrade(
    entry: &Value,
    live_compacting: bool,
    live_compression: bool,
    carried_auxiliary: bool,
) -> bool {
    let Value::Compound(upgrade) = entry else {
        return false;
    };
    let Some(item) = crate::filters::item_id(upgrade) else {
        return false;
    };
    // Compression ordinarily owns its partition-aware layout. Only the
    // exact locally observed Iron Shulker pair can carry a validated passive
    // Stonecutter or Crafting grid. Other block-side filters, tickers and
    // workstations do not intercept
    // manual insertion; Void and Compacting are handled below.
    if live_compression {
        return crate::compression::is_upgrade(upgrade)
            || crate::compression::accepts_beside_partition(upgrade)
            || carried_auxiliary && crate::compression::passive_shulker::is_auxiliary(upgrade);
    }
    crate::stack_upgrades::supports_ordinary(upgrade)
        && (live_compacting || crate::compacting::label(item).is_none())
}

#[test]
fn carried_auxiliary_stash_requires_the_exact_existing_local_grant() {
    let wrapper = |id: &str| {
        Value::Compound(Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
        ]))
    };
    let crafting = wrapper("sophisticatedstorage:crafting_upgrade");
    let stonecutter = wrapper("sophisticatedstorage:stonecutter_upgrade");
    let unrelated = wrapper("sophisticatedstorage:feeding_upgrade");
    for entry in [&crafting, &stonecutter] {
        assert!(supported_stash_upgrade(entry, false, true, true));
        assert!(!supported_stash_upgrade(entry, false, true, false));
    }
    assert!(!supported_stash_upgrade(&unrelated, false, true, true));
    let Value::Compound(mut malformed) = crafting else {
        unreachable!()
    };
    malformed.insert(
        "components".into(),
        Value::Compound(Compound::from([(
            "minecraft:custom_data".into(),
            Value::Compound(Compound::from([(
                "sophisticatedstorage:crafting".into(),
                Value::String("invalid".into()),
            )])),
        )])),
    );
    assert!(!supported_stash_upgrade(
        &Value::Compound(malformed),
        false,
        true,
        true,
    ));
}

pub(crate) enum StashQuote {
    NoRoom,
    Admitted(Vec<u8>),
}

/// The released portable and canonical wrappers share upgrade-processing
/// admission. The new carried auxiliary grant is deliberately private to
/// quick_stash, not any canonical or linked caller of this function.
/// A valid quote that fits nothing is distinct from an unavailable rule or
/// invalid stack; only the former can return to the vanilla gesture.
pub(crate) fn stash_offer(
    world: Option<World<'_>>,
    storage: &Storage,
    inventory: &mut Inventory,
    item: &[u8],
    ordinary_canonical_member: bool,
) -> Option<StashQuote> {
    let canonical_ordered =
        ordinary_canonical_member && canonical_single_compactor(storage, inventory);
    stash_offer_in(
        world,
        storage,
        inventory,
        item,
        false,
        false,
        canonical_ordered,
    )
}

// The already-validated canonical linked member can use the same paid per-slot
// callback as an ordinary carrier, but only for the exact ordinary one-wrapper
// bank. Do not accidentally grant the separate local-carrier Always route or
// a passive Compression layout to a canonical linked quote.
fn canonical_single_compactor(storage: &Storage, inventory: &Inventory) -> bool {
    let data = inventory.entity_data();
    if storage.id != "sophisticatedstorage:barrel"
        || storage.family != Family::Barrel
        || storage.is_limited()
        || inventory.capacity() != storage.slots
        || !matches!(data.get(packing::PACKED), None | Some(Value::Byte(0)))
        || crate::compression::has_mode(data)
        || !matches!(data.get("locked"), None | Some(Value::Byte(0)))
    {
        return false;
    }
    let [Value::Compound(upgrade)] = crate::stack_upgrades::installed(data) else {
        return false;
    };
    if crate::filters::item_id(upgrade) != Some(crate::compacting::BASIC)
        || upgrade.get("count") != Some(&Value::Int(1))
    {
        return false;
    }
    let Some(settings) = crate::filters::settings(upgrade) else {
        return false;
    };
    matches!(settings.get("enabled"), None | Some(Value::Byte(1)))
        && settings.get("compact_non_uncraftable") == Some(&Value::Byte(1))
        && settings.get("should_work_in_gui") == Some(&Value::Byte(0))
        && settings.get("is_allow_list") == Some(&Value::Byte(1))
        && matches!(settings.get("filter_items"), Some(Value::Compound(samples)) if !samples.is_empty())
        && crate::compacting::active(inventory)
}

#[test]
fn canonical_single_compactor_grant_is_only_the_exact_ordinary_bank() {
    let barrel = STORAGE
        .iter()
        .find(|storage| storage.id == "sophisticatedstorage:barrel")
        .unwrap();
    let shulker = STORAGE
        .iter()
        .find(|storage| storage.id == "sophisticatedstorage:shulker_box")
        .unwrap();
    let upgrade = fastnbt::nbt!({
        "id": crate::compacting::BASIC,
        "count": 1i32,
        "components": {"minecraft:custom_data": {
            "sophisticatedstorage:filter_settings": {
                "compact_non_uncraftable": 1i8,
                "should_work_in_gui": 0i8,
                "is_allow_list": 1i8,
                "filter_items": {"0": {"id": "minecraft:honeycomb", "count": 1i32}},
            },
        }},
    });
    let make = |entries: Vec<Value>, locked: Value, packed: Value, capacity| {
        let data = Compound::from([
            ("UpgradeItems".into(), Value::List(entries)),
            ("locked".into(), locked),
            (packing::PACKED.into(), packed),
        ]);
        Inventory::read(&fastnbt::to_bytes(&data).unwrap(), capacity).unwrap()
    };
    let valid = make(
        vec![upgrade.clone()],
        Value::Byte(0),
        Value::Byte(0),
        barrel.slots,
    );
    assert!(canonical_single_compactor(barrel, &valid));
    assert!(!canonical_single_compactor(shulker, &valid));
    let negatives = [
        (Value::Byte(1), Value::Byte(0), barrel.slots),
        (Value::String("bad".into()), Value::Byte(0), barrel.slots),
        (Value::Byte(0), Value::Byte(1), barrel.slots),
        (Value::Byte(0), Value::String("bad".into()), barrel.slots),
        (Value::Byte(0), Value::Byte(0), barrel.slots + 9),
    ];
    for (lock, packed, capacity) in negatives {
        let inventory = make(vec![upgrade.clone()], lock, packed, capacity);
        assert!(!canonical_single_compactor(barrel, &inventory));
    }
    let doubled = make(
        vec![upgrade.clone(), upgrade],
        Value::Byte(0),
        Value::Byte(0),
        barrel.slots,
    );
    assert!(!canonical_single_compactor(barrel, &doubled));
}

fn stash_offer_in(
    world: Option<World<'_>>,
    storage: &Storage,
    inventory: &mut Inventory,
    item: &[u8],
    carried_auxiliary: bool,
    local_carried: bool,
    canonical_ordered: bool,
) -> Option<StashQuote> {
    if !accepts(storage, item) {
        return None;
    }
    let data = inventory.entity_data();
    let compressed = crate::compression::has_mode(data);
    let active_compression = || {
        if carried_auxiliary {
            crate::compression::passive_shulker::paid_pair(storage, data)
                && crate::compression::active_inventory(storage, inventory)
        } else {
            crate::compression::active_for_capacity(storage, data, inventory.capacity())
        }
    };
    if (compressed && (world.is_none() || !active_compression()))
        || data.get("UpgradeItems").is_some_and(|upgrades| {
            !matches!(upgrades, Value::List(entries) if entries.iter().all(|entry| {
                supported_stash_upgrade(entry, world.is_some() && !compressed, compressed, carried_auxiliary)
            }))
        })
    {
        return None;
    }
    let mut offer = crate::inventory::decode_stack(item)?;
    let Value::Int(original) = *offer.get("count")? else {
        return None;
    };
    if crate::filters::item_id(&offer) == Some("sophisticatedcore:ender_linker") {
        return None;
    }
    let native = API.get()?.stacks.info(item)?.max_count;
    if !(1..=i32::try_from(native).ok()?).contains(&original) {
        return None;
    }
    let base = crate::stack_upgrades::base_limit(storage, data);
    let limit = crate::inventory::stack_limit(base, item, native);
    if compressed {
        let rest =
            crate::compression::quote_stash_offer(world?, storage, inventory, base, limit, item)?;
        if !rest.is_empty()
            && crate::inventory::decode_stack(&rest)?.get("count") == Some(&Value::Int(original))
        {
            return Some(StashQuote::NoRoom);
        }
        return Some(StashQuote::Admitted(rest));
    }
    let (_, remaining) = crate::voiding::offer_stash(
        world,
        inventory,
        storage,
        item,
        limit,
        local_carried,
        canonical_ordered,
    )?;
    if remaining == original {
        return Some(StashQuote::NoRoom);
    }
    if remaining == 0 {
        Some(StashQuote::Admitted(Vec::new()))
    } else {
        offer.insert("count".into(), Value::Int(remaining));
        fastnbt::to_bytes(&offer).ok().map(StashQuote::Admitted)
    }
}

fn is_shulker_id(id: &str) -> bool {
    id.strip_prefix("minecraft:")
        .is_some_and(|id| id.ends_with("shulker_box"))
        || STORAGE
            .iter()
            .any(|storage| storage.family == Family::Shulker && storage.id == id)
}

pub(crate) fn accepts(storage: &Storage, stack: &[u8]) -> bool {
    storage.family != Family::Shulker || is_regular_stack(stack)
}

pub(crate) fn allows_menu(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    let Some(view) = View::decode(context) else {
        return false;
    };
    if view.upgrade_range().contains(&usize::from(slot)) {
        if view.is_tank() {
            crate::inventory::decode_stack(stack)
                .as_ref()
                .is_some_and(crate::tanks::accepts_upgrade)
        } else {
            crate::stack_upgrades::accepts(view, stack)
        }
    } else {
        allows_contents(view.kind, stack)
    }
}

pub(crate) fn allows_contents(kind: crate::upgrade_limits::Kind, stack: &[u8]) -> bool {
    kind != crate::upgrade_limits::Kind::Shulker || is_regular_stack(stack)
}

fn is_regular_stack(stack: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(stack).ok().is_some_and(|fields| {
        matches!(fields.get("id"), Some(Value::String(id)) if ADMISSION.get_or_init(Admission::default).accepts(id, stack))
    })
}

pub(crate) fn can_open(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let description = API.get()?.content.describe_state(state)?;
    let face = facing(&description)?;
    let direction = FACES.iter().position(|(name, _, _)| *name == face)?;
    let axis = [1, 1, 2, 2, 0, 0][direction];
    let origin = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    let mut min = origin.map(|coordinate| coordinate + 1e-6);
    let mut max = origin.map(|coordinate| coordinate + 1.0 - 1e-6);
    if direction.is_multiple_of(2) {
        min[axis] -= 0.5;
        max[axis] -= 1.0;
    } else {
        min[axis] += 1.0;
        max[axis] += 0.5;
    }
    Some(
        !loaded_volume::require()
            .ok()?
            .inspect(world, min, max, &[])?
            .blocked,
    )
}

fn customize_drop(drop: NativeBlockDrop<'_>) -> NativeBlockLootResult {
    let Some(saved) = drop.block_entity else {
        return NativeBlockLootResult::Keep;
    };
    let Some(storage) = storage(drop.state) else {
        if crate::tanks::is_state(drop.state)
            && crate::linked_storage::is_secondary_tank_segment(saved)
            && moddedmc_api::block_output::require_non_player_split().is_ok()
        {
            // Keep the native count/decay and any unrelated loot. This removed
            // segment is not a portable copy of the still-placed endpoint.
            return NativeBlockLootResult::Keep;
        }
        return crate::barrel_material_brush::decorate_holder(drop.state, drop.stack, saved)
            .or_else(|| crate::tanks::portable(drop.state, drop.stack, saved))
            .map_or(NativeBlockLootResult::Keep, NativeBlockLootResult::Replace);
    };
    let secondary = storage.family == Family::Chest
        && crate::double_chests::is_double(drop.state)
        && crate::linked_storage::secondary_pair_shell(saved)
        && moddedmc_api::block_output::require_non_player_split().is_ok();
    if secondary
        && crate::inventory::decode_stack(drop.stack)
            .is_none_or(|s| crate::filters::item_id(&s) != Some(storage.id))
    {
        return NativeBlockLootResult::Keep;
    }
    let decorated = wood::decorate_drop(drop.state, storage, drop.stack);
    let named = names::decorate_item(
        storage.id,
        decorated.as_deref().unwrap_or(drop.stack),
        saved,
    );
    let item = named.or(decorated);
    let item =
        crate::decoration::decorate_drop(item.as_deref().unwrap_or(drop.stack), saved).or(item);
    if secondary {
        return item.map_or(NativeBlockLootResult::Keep, NativeBlockLootResult::Replace);
    }
    let linked = crate::linked_storage::has_marker(saved);
    let result = if linked && storage.family != Family::Shulker {
        API.get()
            .and_then(|api| {
                api.stacks
                    .portable_block_entity(item.as_deref().unwrap_or(drop.stack), saved)
            })
            .or(item)
    } else if linked || has_portable_contents(storage, saved) {
        // A linked Shulker carries its color and endpoint, not the shared bank.
        attach(storage, item.as_deref().unwrap_or(drop.stack), saved).or(item)
    } else {
        item
    };
    result.map_or(NativeBlockLootResult::Keep, NativeBlockLootResult::Replace)
}

fn has_contents(saved: &[u8], storage: &Storage) -> bool {
    Inventory::read_storage(saved, storage)
        .is_some_and(|inventory| inventory.occupied().next().is_some())
}

pub(crate) fn has_portable_contents(storage: &Storage, saved: &[u8]) -> bool {
    if storage.family == Family::Shulker {
        saved_color(saved).is_some()
            || has_contents(saved, storage)
            || fastnbt::from_bytes(saved).ok().is_some_and(|data| {
                crate::locking::preserves_settings(&data)
                    || crate::sort_order::SortBy::preserves_settings(&data)
                    || crate::memory::no_sort_slots(&data).next().is_some()
                    || crate::stack_upgrades::has_installed(&data)
                    || crate::upgrade_slots::count(storage, &data)
                        > crate::upgrade_slots::configured(storage)
                    || crate::upgrade_slots::inventory_count(storage, &data)
                        > crate::upgrade_slots::configured_inventory(storage)
            })
    } else {
        packing::is_packed_bytes(saved)
    }
}

fn box_item(storage: &Storage) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(storage.id.into())),
        ("count".into(), Value::Int(1)),
    ]))
    .ok()
}

/// Native single chest loot after a linked secondary pair is split: preserve
/// the physical shell's wood, name and decoration, but no endpoint or cargo.
pub(crate) fn ordinary_shell(state: u32, saved: &[u8]) -> Option<Vec<u8>> {
    let storage = storage(state)?;
    let plain = box_item(storage)?;
    let wood = wood::decorate_drop(state, storage, &plain).unwrap_or(plain);
    let named = names::decorate_item(storage.id, &wood, saved).unwrap_or(wood);
    Some(crate::decoration::decorate_drop(&named, saved).unwrap_or(named))
}

pub(crate) fn portable(storage: &Storage, saved: &[u8], state: u32) -> Option<Vec<u8>> {
    let item = box_item(storage)?;
    let decorated = wood::decorate_drop(state, storage, &item);
    let item = decorated.as_deref().unwrap_or(&item);
    let named = names::decorate_item(storage.id, item, saved);
    let item = named.as_deref().unwrap_or(item);
    let tinted = crate::decoration::decorate_drop(item, saved);
    attach(storage, tinted.as_deref().unwrap_or(item), saved)
}

fn attach(storage: &Storage, item: &[u8], saved: &[u8]) -> Option<Vec<u8>> {
    let stacks = API.get()?.stacks;
    if storage.family == Family::Shulker {
        let colored = saved_color(saved).and_then(|color| colored_item(item, &color));
        stacks.portable_block_entity(colored.as_deref().unwrap_or(item), saved)
    } else {
        stacks.portable_block_entity(&packing::wrap_item(item)?, &packing::unpack(saved)?)
    }
}

fn clone_item(world: World<'_>, pos: Pos, state: u32, with_data: bool) -> CloneItemResult {
    let Some(storage) = storage(state) else {
        return CloneItemResult::Default;
    };
    let clone = || {
        let saved = world.block_entity(pos)?;
        if with_data && (storage.family == Family::Shulker || packing::is_packed_bytes(&saved)) {
            return portable(storage, &saved, state);
        }
        let base = box_item(storage)?;
        let decorated = wood::decorate_drop(state, storage, &base);
        let named = names::decorate_item(storage.id, decorated.as_deref().unwrap_or(&base), &saved);
        let item = named.or(decorated);
        let item =
            crate::decoration::decorate_drop(item.as_deref().unwrap_or(&base), &saved).or(item);
        if storage.family == Family::Shulker
            && let Some(color) = saved_color(&saved)
        {
            return colored_item(item.as_deref().unwrap_or(&base), &color);
        }
        item
    };
    clone().map_or(CloneItemResult::Default, CloneItemResult::Stack)
}

fn creative_drop(event: &PlayerWillDestroy<'_>) {
    if !event.creative {
        return;
    }
    let Some(storage) = storage(event.state) else {
        return;
    };
    let Some(saved) = event
        .world
        .block_entity(event.position)
        .filter(|saved| has_portable_contents(storage, saved) && has_contents(saved, storage))
    else {
        return;
    };
    let Some(stack) = portable(storage, &saved, event.state) else {
        // Oversized inventories spill through the ordinary replacement callback.
        return;
    };
    let pos = event.position;
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    if API
        .get()
        .and_then(|api| api.stacks.spawn(event.world, center, [0.0; 3], &stack))
        .is_none()
    {
        moddedmc_api::error("sophisticated-storage: failed to drop packed storage");
    }
}
