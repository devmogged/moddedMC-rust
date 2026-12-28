use super::{
    Action, Control, Pos, Runtime, STORAGE_ACCESS, STORAGE_CLEAR, STORAGE_EXTRACT_DOWN,
    STORAGE_EXTRACT_UP, STORAGE_FILTER, STORAGE_FUZZY, STORAGE_INSERT_DOWN, STORAGE_INSERT_UP,
    STORAGE_REDSTONE, STORAGE_REMOVE, STORAGE_RESOURCE, STORAGE_VOID, Stack, World,
    cursor_ghost, decorated, fluid_storage, storage_policy,
};

pub(super) fn storage_controls(
    world: World<'_>,
    site: Pos,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> bool {
    use storage_policy::{Access, Redstone};
    let Some(policy) = storage_policy::load(world, site) else {
        return false;
    };
    for (index, filter) in policy.filters.iter().enumerate() {
        slots[9 + index] = if let Some(fluid) = &policy.fluid_filters[index] {
            let label = format!("Fluid: {}", fluid.id);
            Stack::of(
                fluid_storage::bucket_item(fluid)
                    .as_deref()
                    .unwrap_or("minecraft:bucket"),
            )
            .and_then(|item| decorated(&item, Some(&label), &[], false))
        } else if policy.legacy_bucket(index) {
            filter.as_ref().and_then(|item| {
                decorated(
                    item,
                    Some("Legacy item/fluid bucket ghost (edit to select one type)"),
                    &[],
                    false,
                )
            })
        } else {
            filter.as_ref().map(|filter| filter.raw.clone())
        };
        controls.push(Control {
            slot: (9 + index) as u8,
            tag: STORAGE_REMOVE + index as u64,
        });
    }
    let buttons = [
        (
            36,
            STORAGE_INSERT_UP,
            "minecraft:gold_nugget",
            format!("Insert priority + ({})", policy.insert_priority),
        ),
        (
            37,
            STORAGE_INSERT_DOWN,
            "minecraft:iron_nugget",
            format!("Insert priority - ({})", policy.insert_priority),
        ),
        (
            38,
            STORAGE_EXTRACT_UP,
            "minecraft:gold_nugget",
            format!("Extract priority + ({})", policy.extract_priority),
        ),
        (
            39,
            STORAGE_EXTRACT_DOWN,
            "minecraft:iron_nugget",
            format!("Extract priority - ({})", policy.extract_priority),
        ),
        (
            45,
            STORAGE_FILTER,
            if policy.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            },
            if policy.allowlist {
                "Allow list"
            } else {
                "Block list"
            }
            .into(),
        ),
        (
            46,
            STORAGE_ACCESS,
            match policy.access {
                Access::Both => "minecraft:chest",
                Access::Insert => "minecraft:hopper",
                Access::Extract => "minecraft:dropper",
            },
            policy.access.name().into(),
        ),
        (
            47,
            STORAGE_FUZZY,
            if policy.fuzzy {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            },
            format!("Fuzzy mode: {}", if policy.fuzzy { "On" } else { "Off" }),
        ),
        (
            48,
            STORAGE_VOID,
            if policy.void_excess && policy.allowlist {
                "minecraft:lava_bucket"
            } else {
                "minecraft:bucket"
            },
            format!(
                "Void excess: {}",
                if policy.void_excess && policy.allowlist {
                    "On (allowed items)"
                } else {
                    "Off"
                }
            ),
        ),
        (
            49,
            STORAGE_REDSTONE,
            match policy.redstone {
                Redstone::Ignore => "minecraft:lever",
                Redstone::High => "minecraft:redstone_torch",
                Redstone::Low => "minecraft:redstone",
            },
            policy.redstone.name().into(),
        ),
        (
            50,
            STORAGE_RESOURCE,
            "minecraft:bucket",
            if policy.fluid_edit {
                "Ghost input: fluid alternative"
            } else {
                "Ghost input: item"
            }
            .into(),
        ),
        (
            53,
            STORAGE_CLEAR,
            "minecraft:barrier",
            "Clear filters".into(),
        ),
    ];
    for (slot, tag, icon, label) in buttons {
        slots[slot] = Stack::of(icon).and_then(|icon| decorated(&icon, Some(&label), &[], false));
        controls.push(Control {
            slot: slot as u8,
            tag,
        });
    }
    true
}

pub(super) fn storage_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    let tag = ctx.tag;
    if !(STORAGE_ACCESS..=STORAGE_RESOURCE).contains(&tag) {
        return false;
    }
    if (STORAGE_REMOVE..STORAGE_REMOVE + storage_policy::SLOTS as u64).contains(&tag) {
        let index = (tag - STORAGE_REMOVE) as usize;
        return cursor_ghost(&api, ctx).is_some_and(|held| {
            storage_policy::update(ctx.world, site, |policy| {
                policy.set_filter(index, held.as_ref())
            })
        });
    }
    storage_policy::update(ctx.world, site, |policy| {
        match tag {
            STORAGE_ACCESS => policy.access = policy.access.next(),
            STORAGE_FILTER => policy.allowlist = !policy.allowlist,
            STORAGE_FUZZY => policy.fuzzy = !policy.fuzzy,
            STORAGE_VOID => policy.void_excess = !policy.void_excess,
            STORAGE_REDSTONE => policy.redstone = policy.redstone.next(),
            STORAGE_INSERT_UP => policy.insert_priority = policy.insert_priority.saturating_add(1),
            STORAGE_INSERT_DOWN => {
                policy.insert_priority = policy.insert_priority.saturating_sub(1)
            }
            STORAGE_EXTRACT_UP => {
                policy.extract_priority = policy.extract_priority.saturating_add(1)
            }
            STORAGE_EXTRACT_DOWN => {
                policy.extract_priority = policy.extract_priority.saturating_sub(1)
            }
            STORAGE_CLEAR => return policy.clear_filters(),
            STORAGE_RESOURCE => policy.fluid_edit = !policy.fluid_edit,
            _ => return false,
        }
        true
    })
}
