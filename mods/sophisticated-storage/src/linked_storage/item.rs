//! The released funded Ender Linker can enroll an unplaced Storage block item.
use super::*;
use moddedmc_api::stack_interactions::{self, ArchiveDecision, ArchiveInteraction, ArchivePress};

pub(super) fn register(reg: &mut Registry<'_>, key: Key) -> Result<(), RegistrationError> {
    if !stack_interactions::archive_available() {
        return Ok(());
    }
    let (first, other) = STORAGE
        .split_first()
        .ok_or(RegistrationError::InvalidDefinition)?;
    match stack_interactions::register_archive::<FundedLink>(reg, first.id, key) {
        // Old V2 Hosts accept only standalone items. Keep the placed Storage
        // routes active there; none of the new block item rules are installed.
        Err(RegistrationError::InvalidDefinition) => {
            moddedmc_api::warn("Storage: this host cannot link unplaced block items");
            return Ok(());
        }
        result => result?,
    }
    for storage in other {
        stack_interactions::register_archive::<FundedLink>(reg, storage.id, key)?;
    }
    Ok(())
}

struct FundedLink;

impl ArchiveInteraction for FundedLink {
    fn secondary(press: ArchivePress<'_>) -> ArchiveDecision {
        // ShulkerBoxItem excludes Ender Linkers from stash on both sides.
        let (end, paid) = if press.registered_on_cursor {
            (press.cursor, press.slot)
        } else {
            (press.slot, press.cursor)
        };
        let Some(paid) = decode_stack(paid) else {
            return ArchiveDecision::Pass;
        };
        if filters::item_id(&paid) != Some(ITEM) {
            return ArchiveDecision::Pass;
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

fn enroll(
    raw: &[u8],
    paid: &Compound,
    prior: Option<&[u8]>,
) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let Linker::Bank(group) = linker(paid)? else {
        return None;
    };
    let mut end = decode_stack(raw)?;
    let id = filters::item_id(&end)?;
    let storage = STORAGE.iter().find(|s| s.id == id)?;
    // A stack of compatible endpoints needs a third physical destination:
    // never bulk-bind the stack or consume a paid Linker without delivering it.
    if count(&end)? != 1 {
        return None;
    }

    let mut archive = Archive::<&Storage>::decode(prior?)?;
    let bank = archive.banks.get(&group)?;
    if !compatible(bank.profile, storage) {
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
    if filters::string(shell, "id", "") != storage.id
        || !body_is_empty(shell)
        || is_marked(shell)
        || is_pair_primary(shell)
        || belongs_to_pair(shell)
    {
        return None;
    }
    let member = archive.allocate()?;
    Mark { group, member }.write(shell)?;
    archive
        .banks
        .get_mut(&group)?
        .endpoints
        .insert(member, carried);
    let left = counted(paid, count(paid)?.checked_sub(1)?)?;
    Some((fastnbt::to_bytes(&end).ok()?, left, archive.encode()?))
}
