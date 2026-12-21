//! Storage item clicks can start, target or enroll a carried shared-bank member.
use super::*;
use moddedmc_api::stack_interactions::{self, ArchiveDecision, ArchiveInteraction, ArchivePress};

pub(super) fn register(reg: &mut Registry<'_>, key: Key) -> Result<(), RegistrationError> {
    if !stack_interactions::archive_available() {
        return Ok(());
    }
    let (first, other) = STORAGE
        .split_first()
        .ok_or(RegistrationError::InvalidDefinition)?;
    match stack_interactions::register_archive::<CarriedItem>(reg, first.id, key) {
        // Old V2 Hosts accept only standalone items. Keep the placed Storage
        // routes active there; none of the new block item rules are installed.
        Err(RegistrationError::InvalidDefinition) => {
            moddedmc_api::warn("Storage: this host cannot link unplaced block items");
            return Ok(());
        }
        result => result?,
    }
    for storage in other {
        stack_interactions::register_archive::<CarriedItem>(reg, storage.id, key)?;
    }
    Ok(())
}

struct CarriedItem;

impl ArchiveInteraction for CarriedItem {
    fn secondary(press: ArchivePress<'_>) -> ArchiveDecision {
        // ShulkerBoxItem excludes Ender Linkers from stash on both sides.
        let (end, other) = if press.registered_on_cursor {
            (press.cursor, press.slot)
        } else {
            (press.slot, press.cursor)
        };
        let Some(paid) = decode_stack(other) else {
            return ArchiveDecision::Pass;
        };
        if filters::item_id(&paid) != Some(ITEM) {
            return stash_linked(&press, end, other);
        }
        let Some((end, left, archive)) = enroll(end, &paid, press.archive) else {
            return ArchiveDecision::Refuse;
        };
        let (cursor, slot) = if press.registered_on_cursor {
            (end, left)
        } else {
            (left, end)
        };
        ArchiveDecision::Commit {
            cursor,
            slot,
            archive,
        }
    }
}

fn stash_linked(press: &ArchivePress<'_>, raw: &[u8], cargo: &[u8]) -> ArchiveDecision {
    let examine = || {
        let stack = decode_stack(raw)?;
        let id = filters::item_id(&stack)?;
        let storage = STORAGE
            .iter()
            .find(|storage| storage.id == id && storage.family == Family::Shulker)?;
        let components = filters::compound(&stack, "components")?;
        let custom = filters::compound(components, "minecraft:custom_data")?;
        let shell = filters::compound(custom, PORTABLE)?;
        is_marked(shell).then_some((storage, shell.clone(), count(&stack)?))
    };
    let Some((storage, shell, count)) = examine() else {
        // Standalone ordinary Shulkers still use the native two-stack path.
        return ArchiveDecision::Pass;
    };
    let settle = || {
        let mark = Mark::read(&shell)?;
        if count != 1
            || filters::item_id(&shell) != Some(storage.id)
            || is_pair_primary(&shell)
            || belongs_to_pair(&shell)
            || !body_is_empty(&shell)
        {
            return None;
        }
        let mut archive = Archive::<&Storage>::decode(press.archive?)?;
        let bank = archive.banks.get_mut(&mark.group)?;
        // A known carried member is not a second copy of an active placed cell.
        if !compatible(bank.profile, storage) || !bank.endpoints.get(&mark.member)?.carried {
            return None;
        }
        let mut inventory = bank.inventory()?;
        let rest = crate::shulkers::stash_offer(bank.profile, &mut inventory, cargo)?;
        bank.data = inventory.encode_bank(bank.profile)?;
        archive.allocate()?;
        let (cursor, slot) = if press.registered_on_cursor {
            (raw.to_vec(), rest)
        } else {
            (rest, raw.to_vec())
        };
        Some(ArchiveDecision::Commit {
            cursor,
            slot,
            archive: archive.encode()?,
        })
    };
    settle().unwrap_or(ArchiveDecision::Refuse)
}

fn enroll(
    raw: &[u8],
    paid: &Compound,
    prior: Option<&[u8]>,
) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let kind = linker(paid)?;
    let mut end = decode_stack(raw)?;
    let id = filters::item_id(&end)?;
    let storage = STORAGE.iter().find(|s| s.id == id)?;
    // A stack of compatible endpoints needs a third physical destination:
    // never bulk-bind the stack or consume a paid Linker without delivering it.
    if count(&end)? != 1 {
        return None;
    }

    let Value::Compound(components) = end
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    // Do not discard another physical representation of contents.
    if !empty_list(components, "minecraft:container")
        || components.contains_key("minecraft:block_entity_data")
    {
        return None;
    }
    components.remove("!minecraft:custom_data");
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(shell) = custom.entry(PORTABLE.into()).or_insert_with(|| {
        Value::Compound(Compound::from([(
            "id".into(),
            Value::String(storage.id.into()),
        )]))
    }) else {
        return None;
    };
    if filters::item_id(shell) != Some(storage.id)
        || is_pair_primary(shell)
        || belongs_to_pair(shell)
        || compatibility(storage).is_none()
    {
        return None;
    }

    let mut archive = match prior {
        Some(raw) => Archive::<&Storage>::decode(raw)?,
        None => Archive::default(),
    };
    let existing = if is_marked(shell) {
        Some(Mark::read(shell)?)
    } else {
        None
    };
    let mark = match (kind, existing) {
        (Linker::Blank, Some(mark)) => {
            let bank = archive.banks.get(&mark.group)?;
            if !body_is_empty(shell)
                || !compatible(bank.profile, storage)
                || !bank.endpoints.get(&mark.member)?.carried
            {
                return None;
            }
            archive.allocate()?;
            mark
        }
        (Linker::Blank, None) => {
            let mut inventory =
                Inventory::read_storage(&fastnbt::to_bytes(&*shell).ok()?, storage)?;
            let slots = inventory.capacity();
            crate::upgrade_slots::save_inventory(storage, inventory.entity_data_mut(), slots);
            let canonical = inventory.encode_bank(storage)?;
            // No address is owned until this carried primary is placed.
            let carried = Endpoint {
                carried: true,
                dimension: "minecraft:overworld".into(),
                position: [0; 3],
                partner: None,
                height: 1,
            };
            archive.add(storage, canonical, carried)?
        }
        (Linker::Bank(group), None) => {
            let bank = archive.banks.get(&group)?;
            if !body_is_empty(shell) || !compatible(bank.profile, storage) {
                return None;
            }
            let primary = bank.endpoints.get(&group)?;
            let carried = Endpoint {
                carried: true,
                dimension: primary.dimension.clone(),
                position: primary.position,
                partner: None,
                height: 1,
            };
            if bank
                .endpoints
                .values()
                .any(|ep| ep.blocks_enrollment(&carried))
            {
                return None;
            }
            let member = archive.allocate()?;
            archive
                .banks
                .get_mut(&group)?
                .endpoints
                .insert(member, carried);
            Mark { group, member }
        }
        (Linker::Bank(_), Some(_)) => return None,
    };
    let paid = pay(paid, kind, mark.group, WIRE)?;
    // This gesture owns exactly two slots; a split linker needs a third.
    if paid.additional.is_some() {
        return None;
    }
    shell.remove("Items");
    shell.remove("UpgradeItems");
    mark.write(shell)?;
    Some((fastnbt::to_bytes(&end).ok()?, paid.hand, archive.encode()?))
}
