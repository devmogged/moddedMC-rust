use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{CloneItemResult, Content, NativeBlockDrop, NativeBlockLootResult, World},
    interaction::{Interaction, InteractionExtension, PlayerWillDestroy},
    items, loaded_volume,
};

use crate::{
    API, View,
    blocks::{FACES, Family, STORAGE, Storage, storage},
    inventory::{Compound, Inventory},
    packing,
};

pub(crate) fn require(
    content: Content,
    interaction: Interaction,
) -> Result<(), InterfaceUnavailable> {
    content.require_native_block_loot()?;
    content.require_clone_item()?;
    interaction.require_extension(InteractionExtension::PlayerWillDestroy)?;
    items::require_block_defaults()?;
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
    interaction.on_player_will_destroy(reg, creative_drop)
}

pub(crate) fn set_item_defaults(
    reg: &mut Registry<'_>,
    storage: &Storage,
) -> Result<(), RegistrationError> {
    let mut components = Compound::from([("minecraft:max_stack_size".into(), Value::Int(1))]);
    if storage.id == "sophisticatedstorage:netherite_shulker_box" {
        components.insert(
            "minecraft:damage_resistant".into(),
            Value::Compound(Compound::from([(
                "types".into(),
                Value::String("#minecraft:is_fire".into()),
            )])),
        );
    }
    let bytes = fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("components".into(), Value::Compound(components)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_block_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(reg, storage.id, &bytes)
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

pub(crate) fn allows_menu(context: &[u8], _: u8, stack: &[u8]) -> bool {
    let Some(view) = View::decode(context) else {
        return false;
    };
    !view.reject_shulkers || is_regular_stack(stack)
}

fn is_regular_stack(stack: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(stack).ok().is_some_and(
        |stack| matches!(stack.get("id"), Some(Value::String(id)) if !is_shulker_id(id)),
    )
}

pub(crate) fn can_open(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let description = API.get()?.content.describe_state(state)?;
    let (_, face) = description.strip_suffix(']')?.rsplit_once("facing=")?;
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
        return NativeBlockLootResult::Keep;
    };
    if !has_portable_contents(storage, saved) {
        return NativeBlockLootResult::Keep;
    }
    attach(storage, drop.stack, saved)
        .map_or(NativeBlockLootResult::Keep, NativeBlockLootResult::Replace)
}

fn has_contents(saved: &[u8], storage: &Storage) -> bool {
    Inventory::read(saved, storage.slots)
        .is_some_and(|inventory| inventory.occupied().next().is_some())
}

pub(crate) fn has_portable_contents(storage: &Storage, saved: &[u8]) -> bool {
    if storage.family == Family::Shulker {
        has_contents(saved, storage)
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

pub(crate) fn portable(storage: &Storage, saved: &[u8]) -> Option<Vec<u8>> {
    attach(storage, &box_item(storage)?, saved)
}

fn attach(storage: &Storage, item: &[u8], saved: &[u8]) -> Option<Vec<u8>> {
    let stacks = API.get()?.stacks;
    if storage.family == Family::Shulker {
        stacks.portable_block_entity(item, saved)
    } else {
        stacks.portable_block_entity(&packing::wrap_item(item)?, &packing::unpack(saved)?)
    }
}

fn clone_item(world: World<'_>, pos: Pos, state: u32, with_data: bool) -> CloneItemResult {
    let Some(storage) = storage(state) else {
        return CloneItemResult::Default;
    };
    if !with_data {
        return CloneItemResult::Default;
    }
    world
        .block_entity(pos)
        .filter(|saved| storage.family == Family::Shulker || packing::is_packed_bytes(saved))
        .and_then(|saved| portable(storage, &saved))
        .map_or(CloneItemResult::Default, CloneItemResult::Stack)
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
    let Some(stack) = portable(storage, &saved) else {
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
