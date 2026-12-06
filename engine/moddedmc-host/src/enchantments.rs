//! Read the merged network registry and stage native enchantment admission.

use std::{collections::BTreeSet, ffi::c_void, io::Cursor};

use moddedmc_api::abi::{self, EnchantmentMetadata, EnchantmentVisit, Reg, Str, code};
use pumpkin_core::data::datapack::DatapackManager;
use pumpkin_data::{
    Enchantment, data_component_impl::EnchantableImpl, item::Item, item_stack::ItemStack,
    tag_overlay,
};
use pumpkin_nbt::{
    Nbt,
    compound::NbtCompound,
    deserializer::{NbtReadHelperJava, NbtStreamReader},
    tag::NbtTag,
};

use crate::{native::SERVER, tags};

const REGISTRY: &str = "minecraft:enchantment";
const MAX_ENTRIES: usize = 4096;
const MAX_DEFINITION_BYTES: usize = 64 * 1024;

struct Entry {
    id: String,
    metadata: EnchantmentMetadata,
    exclusive: BTreeSet<String>,
}

pub enum Support {
    Item {
        enchantment: String,
        item: String,
        primary: bool,
    },
    TagRule {
        item: String,
        namespace: String,
        tag_prefix: String,
        supported_as_primary: bool,
    },
}

pub fn commit(support: Vec<Support>) {
    for rule in support {
        match rule {
            Support::Item {
                enchantment,
                item,
                primary,
            } => {
                tag_overlay::add_enchantment_support(enchantment, item, primary);
            }
            Support::TagRule {
                item,
                namespace,
                tag_prefix,
                supported_as_primary,
            } => {
                tag_overlay::add_enchantment_tag_rule(
                    item,
                    namespace,
                    tag_prefix,
                    supported_as_primary,
                );
            }
        }
    }
}

unsafe extern "C" fn add_enchantment_tag_rule(
    reg: Reg,
    item: Str,
    namespace: Str,
    tag_prefix: Str,
    supported_as_primary: bool,
) -> i32 {
    if item.len > 256 || namespace.len > 256 || tag_prefix.len > 256 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration borrows the staging handle and byte slices for this call.
    let (staging, item, namespace, tag_prefix) = unsafe {
        (
            crate::native::staging(reg),
            std::str::from_utf8(item.bytes()),
            std::str::from_utf8(namespace.bytes()),
            std::str::from_utf8(tag_prefix.bytes()),
        )
    };
    let (Ok(item), Ok(namespace), Ok(tag_prefix)) = (item, namespace, tag_prefix) else {
        return code::INVALID_DEFINITION;
    };
    if !crate::content::staged_item(staging, item)
        || !crate::resources::valid_namespace(namespace)
        || !tag_prefix.ends_with('/')
        || !crate::valid_resource_id(tag_prefix)
    {
        return code::INVALID_DEFINITION;
    }
    if staging
        .enchantment_support
        .iter()
        .any(|rule| matches!(rule, Support::TagRule { item: existing, .. } if existing == item))
    {
        return code::DUPLICATE_ID;
    }
    staging.enchantment_support.push(Support::TagRule {
        item: item.into(),
        namespace: namespace.into(),
        tag_prefix: tag_prefix.into(),
        supported_as_primary,
    });
    code::OK
}

unsafe extern "C" fn add_enchantment_support(
    reg: Reg,
    enchantment: Str,
    item: Str,
    primary: bool,
) -> i32 {
    // SAFETY: staging and both borrowed strings are valid for the registration call.
    let (staging, enchantment, item) =
        unsafe { (crate::native::staging(reg), enchantment.str(), item.str()) };
    let Some(enchantment) = canonical(enchantment) else {
        return code::INVALID_DEFINITION;
    };
    if Enchantment::from_name(&enchantment).is_none() || !crate::content::staged_item(staging, item)
    {
        return code::INVALID_DEFINITION;
    }
    staging.enchantment_support.push(Support::Item {
        enchantment,
        item: item.into(),
        primary,
    });
    code::OK
}

fn canonical(id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let valid = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.');
    if id.len() > 512
        || namespace.is_empty()
        || path.is_empty()
        || !namespace.bytes().all(valid)
        || !path.bytes().all(|b| valid(b) || b == b'/')
    {
        return None;
    }
    Some(format!("{namespace}:{path}"))
}

fn holder_set(manager: &DatapackManager, registry: &str, tag: &NbtTag) -> Option<BTreeSet<String>> {
    match tag {
        NbtTag::String(id) => {
            if let Some(tag) = id.strip_prefix('#') {
                tags::resolve_with_manager(manager, registry, &canonical(tag)?)
            } else {
                Some(BTreeSet::from([canonical(id)?]))
            }
        }
        NbtTag::List(values) => values
            .iter()
            .map(|value| canonical(value.extract_string()?))
            .collect(),
        _ => None,
    }
}

fn cost(root: &NbtCompound, key: &str) -> Option<(i32, i32)> {
    let cost = root.get_compound(key)?;
    Some((
        cost.get_int("base")?,
        cost.get_int("per_level_above_first")?,
    ))
}

fn decode(
    manager: &DatapackManager,
    id: String,
    data: &[u8],
    item: Option<&Item>,
    flags: u32,
) -> Option<Entry> {
    if data.len() > MAX_DEFINITION_BYTES {
        return None;
    }
    let mut cursor = Cursor::new(data);
    let mut reader = NbtReadHelperJava::new(NbtStreamReader(&mut cursor));
    let root = Nbt::read_unnamed(&mut reader).ok()?.root_tag;
    let max_level = root.get_int("max_level")?;
    let weight = root.get_int("weight")?;
    let anvil_cost = root.get_int("anvil_cost")?;
    let (min_cost_base, min_cost_per_level) = cost(&root, "min_cost")?;
    let (max_cost_base, max_cost_per_level) = cost(&root, "max_cost")?;
    if max_level < 1 || weight < 1 || anvil_cost < 0 {
        return None;
    }
    let supported = holder_set(manager, "item", root.get("supported_items")?)?;
    let primary = match root.get("primary_items") {
        Some(value) => holder_set(manager, "item", value)?,
        None => supported.clone(),
    };
    let exclusive = match root.get("exclusive_set") {
        Some(value) => holder_set(manager, "enchantment", value)?,
        None => BTreeSet::new(),
    };
    if exclusive.len() > MAX_ENTRIES {
        return None;
    }
    let mut flags = flags;
    if let Some(item) = item {
        let item_id = item.identifier();
        let supported = supported.contains(item_id.as_ref());
        let primary = primary.contains(item_id.as_ref());
        if item == &Item::BOOK
            || tag_overlay::effective_enchantment_admission(&id, item, false, supported, || false)
        {
            flags |= abi::ENCHANTMENT_SUPPORTED;
        }
        if item == &Item::BOOK
            || tag_overlay::effective_enchantment_admission(&id, item, true, primary, || supported)
        {
            flags |= abi::ENCHANTMENT_PRIMARY;
        }
    }
    Some(Entry {
        id,
        metadata: EnchantmentMetadata {
            min_level: 1,
            max_level,
            weight,
            min_cost_base,
            min_cost_per_level,
            max_cost_base,
            max_cost_per_level,
            anvil_cost,
            flags,
        },
        exclusive,
    })
}

fn entries(manager: &DatapackManager, item: Option<&Item>) -> Option<Vec<Entry>> {
    let generation = manager.generation();
    if generation == 0 {
        return None;
    }
    let entries = manager.get_dynamic_registry_entries(REGISTRY);
    if entries.is_empty() || entries.len() > MAX_ENTRIES {
        return None;
    }
    let tag_flags = [
        ("minecraft:curse", abi::ENCHANTMENT_CURSE),
        ("minecraft:treasure", abi::ENCHANTMENT_TREASURE),
        (
            "minecraft:in_enchanting_table",
            abi::ENCHANTMENT_DISCOVERABLE,
        ),
    ]
    .map(|(tag, flag)| {
        (
            tags::resolve_with_manager(manager, "enchantment", tag).unwrap_or_default(),
            flag,
        )
    });
    let entries: Vec<_> = entries
        .into_iter()
        .map(|entry| {
            let id = canonical(&entry.entry_id)?;
            let flags = tag_flags.iter().fold(0, |flags, (members, flag)| {
                if members.contains(&id) {
                    flags | flag
                } else {
                    flags
                }
            });
            decode(manager, id, entry.data.as_deref()?, item, flags)
        })
        .collect::<Option<_>>()?;
    (manager.generation() == generation).then_some(entries)
}

unsafe extern "C" fn snapshot(item: Str, ctx: *mut c_void, visit: EnchantmentVisit) -> bool {
    let Some(server) = SERVER.get() else {
        return false;
    };
    // SAFETY: the caller borrows the ID for the call.
    let Ok(item) = std::str::from_utf8(unsafe { item.bytes() }) else {
        return false;
    };
    let item = if item.is_empty() {
        None
    } else {
        let Some(item) = canonical(item).and_then(|id| Item::from_registry_key(&id)) else {
            return false;
        };
        Some(item)
    };
    let Some(entries) = entries(&server.datapack_manager, item) else {
        return false;
    };
    for entry in entries {
        let exclusive: Vec<_> = entry
            .exclusive
            .iter()
            .map(|id| Str::from(id.as_str()))
            .collect();
        // SAFETY: the ID, exclusion slice and its strings live through the synchronous callback.
        unsafe {
            visit(
                ctx,
                entry.id.as_str().into(),
                entry.metadata,
                exclusive.as_ptr(),
                exclusive.len(),
            );
        }
    }
    true
}

unsafe extern "C" fn item_enchantability(item: Str) -> i32 {
    // SAFETY: the caller borrows the item ID for this call.
    let Some(item) = canonical(unsafe { item.str() }).and_then(|id| Item::from_registry_key(&id))
    else {
        return -1;
    };
    ItemStack::new(1, item)
        .get_data_component::<EnchantableImpl>()
        .map_or(0, |component| component.value)
}

unsafe extern "C" fn apply_tagged(stack: Str, tag: Str, cost: i32, out: abi::Sink) -> bool {
    use pumpkin_data::enchantment_provider::EnchantmentProvider;

    if !(1..=255).contains(&cost) || tag.len > 512 || tag.len == 0 || tag.ptr.is_null() {
        return false;
    }
    // SAFETY: the caller borrows the tag identifier synchronously.
    let Some(tag) = canonical(unsafe { tag.str() }.trim_start_matches('#')) else {
        return false;
    };
    let (Some(server), Some(mut stack)) = (SERVER.get(), crate::stacks::read_stack(stack)) else {
        return false;
    };
    let Some(values) = tags::resolve_with_manager(&server.datapack_manager, "enchantment", &tag)
    else {
        return false;
    };
    let entries: Vec<_> = values
        .iter()
        .filter_map(|id| Enchantment::from_name(id))
        .collect();
    for (enchantment, level) in EnchantmentProvider::select_by_cost(stack.item, &entries, cost) {
        stack.enchant(enchantment, level);
    }
    let Some(nbt) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(nbt).write_canonical();
    // SAFETY: the sink borrows the serialized result synchronously.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub static ENCHANTMENTS: abi::EnchantmentsV1 = abi::EnchantmentsV1 {
    size: size_of::<abi::EnchantmentsV1>(),
    snapshot,
    item_enchantability,
    add_enchantment_support,
    add_enchantment_tag_rule,
    apply_tagged,
};

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_core::server::recipe::RecipeManager;
    use std::fs;

    #[test]
    #[expect(clippy::expect_used, reason = "fixture assertions")]
    fn effective_registry_includes_custom_definitions_and_tags() -> std::io::Result<()> {
        let world =
            std::env::temp_dir().join(format!("moddedmc-enchantments-{}", std::process::id()));
        let pack = world.join("datapacks/custom");
        let defs = pack.join("data/test/enchantment");
        let enchantment_tags = pack.join("data/minecraft/tags/enchantment");
        let item_tags = pack.join("data/test/tags/item");
        fs::create_dir_all(&defs)?;
        fs::create_dir_all(&enchantment_tags)?;
        fs::create_dir_all(&item_tags)?;
        fs::write(
            pack.join("pack.mcmeta"),
            r#"{"pack":{"pack_format":80,"description":""}}"#,
        )?;
        fs::write(
            defs.join("custom.json"),
            r##"{
            "description":{"text":"Custom"},"supported_items":"#test:allowed",
            "exclusive_set":["minecraft:sharpness"],"weight":4,"max_level":3,
            "min_cost":{"base":2,"per_level_above_first":3},
            "max_cost":{"base":8,"per_level_above_first":4},
            "anvil_cost":2,"slots":["mainhand"],"effects":{}
        }"##,
        )?;
        fs::write(
            item_tags.join("allowed.json"),
            r#"{"values":["minecraft:stick"]}"#,
        )?;
        fs::write(
            enchantment_tags.join("curse.json"),
            r#"{"replace":true,"values":["test:custom"]}"#,
        )?;
        let manager = DatapackManager::new();
        assert!(entries(&manager, None).is_none());
        manager.load_all(&world, &["file/custom".to_owned()], &RecipeManager::new());
        fs::remove_dir_all(&world)?;
        let stick = entries(&manager, Some(&Item::STICK)).expect("loaded registry");
        assert_eq!(
            stick.first().expect("vanilla entry").id,
            "minecraft:aqua_affinity"
        );
        let custom = stick.last().expect("custom entry");
        assert_eq!(custom.id, "test:custom");
        assert_eq!(custom.metadata.max_level, 3);
        assert_eq!(custom.metadata.min_cost_per_level, 3);
        assert_eq!(
            custom.metadata.flags
                & (abi::ENCHANTMENT_CURSE | abi::ENCHANTMENT_SUPPORTED | abi::ENCHANTMENT_PRIMARY),
            abi::ENCHANTMENT_CURSE | abi::ENCHANTMENT_SUPPORTED | abi::ENCHANTMENT_PRIMARY
        );
        assert!(custom.exclusive.contains("minecraft:sharpness"));
        let book = entries(&manager, Some(&Item::BOOK)).expect("book registry");
        assert!(
            book.iter()
                .all(|entry| entry.metadata.flags & abi::ENCHANTMENT_SUPPORTED != 0)
        );
        let dirt = entries(&manager, Some(&Item::DIRT)).expect("unsupported item registry");
        assert_eq!(
            dirt.last().expect("custom entry").metadata.flags & abi::ENCHANTMENT_SUPPORTED,
            0
        );
        assert!(canonical("test:bad?").is_none());
        commit(vec![Support::Item {
            enchantment: "minecraft:sharpness".into(),
            item: "minecraft:dirt".into(),
            primary: false,
        }]);
        let tool = entries(&manager, Some(&Item::DIRT)).expect("native item registry");
        let sharpness = tool
            .iter()
            .find(|entry| entry.id == "minecraft:sharpness")
            .expect("sharpness");
        assert_eq!(
            sharpness.metadata.flags & (abi::ENCHANTMENT_SUPPORTED | abi::ENCHANTMENT_PRIMARY),
            abi::ENCHANTMENT_SUPPORTED
        );
        commit(vec![Support::Item {
            enchantment: "minecraft:sharpness".into(),
            item: "minecraft:dirt".into(),
            primary: true,
        }]);
        let tool = entries(&manager, Some(&Item::DIRT)).expect("native item registry");
        let sharpness = tool
            .iter()
            .find(|entry| entry.id == "minecraft:sharpness")
            .expect("sharpness");
        assert_eq!(
            sharpness.metadata.flags & (abi::ENCHANTMENT_SUPPORTED | abi::ENCHANTMENT_PRIMARY),
            abi::ENCHANTMENT_SUPPORTED | abi::ENCHANTMENT_PRIMARY
        );
        Ok(())
    }
}
