//! Storage item clicks can start, target or enroll a carried shared-bank member.
use super::*;
use moddedmc_api::crafting;
use moddedmc_api::stack_interactions::{
    self, ArchiveCommitObserver, ArchiveCommitted, ArchiveDecision, ArchiveFeedback,
    ArchiveFeedbackObserver, ArchiveInteraction, ArchivePress, ArchiveSplitBindingDecision,
    SplitArchiveBinding, SplitArchiveDecision, SplitArchiveInteraction, WorldArchiveInteraction,
};

pub(super) fn register(reg: &mut Registry<'_>, key: Key) -> Result<(), RegistrationError> {
    if !stack_interactions::archive_available() {
        return Ok(());
    }
    let (first, other) = STORAGE
        .split_first()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let live = stack_interactions::world_available();
    let register_item = |reg: &mut Registry<'_>, item| {
        if live {
            stack_interactions::register_world_archive::<CarriedItem>(reg, item, key)
        } else {
            stack_interactions::register_archive::<CarriedItem>(reg, item, key)
        }
    };
    match register_item(reg, first.id) {
        // Old V2 Hosts accept only standalone items. Keep the placed Storage
        // routes active there; none of the new block item rules are installed.
        Err(RegistrationError::InvalidDefinition) => {
            moddedmc_api::warn("Storage: this host cannot link unplaced block items");
            return Ok(());
        }
        result => result?,
    }
    for storage in other {
        register_item(reg, storage.id)?;
    }
    if let Ok(ticks) = moddedmc_api::carried_item_ticks::require() {
        for storage in STORAGE.iter().filter(|storage| !storage.is_limited()) {
            ticks.register::<CanonicalNameTick>(reg, storage.id)?;
        }
    }
    if stack_interactions::archive_binding_available() {
        for storage in STORAGE {
            stack_interactions::register_archive_binding::<BlankLink>(reg, storage.id, ITEM, key)?;
        }
    }
    if stack_interactions::archive_split_binding_available() {
        for storage in STORAGE {
            stack_interactions::register_archive_split_binding::<SplitBlankLink>(
                reg, storage.id, ITEM, key,
            )?;
        }
    }
    if stack_interactions::archive_feedback_available() {
        stack_interactions::on_archive_feedback::<CarriedItem>(reg, key, ITEM)?;
    }
    if stack_interactions::archive_commit_available() {
        stack_interactions::on_archive_committed::<CarriedItem>(reg, key)?;
    }
    if stack_interactions::archive_split_available() {
        for storage in STORAGE {
            stack_interactions::register_archive_split::<SplitLink>(reg, storage.id, ITEM, key)?;
        }
    }
    Ok(())
}

const ENDPOINT_RECIPE: &str = "sophisticatedcore:ender_linker_endpoint";

pub(super) fn register_crafting(
    registry: &mut Registry<'_>,
    items: Key,
    fluids: Key,
) -> Result<(), RegistrationError> {
    let Ok(sdk) = crafting::require() else {
        return Ok(());
    };
    if sdk.require_paid_recipe().is_err() {
        return Ok(());
    }
    // One SDK dispatcher per package. The registered physical anchor selects
    // the owned archive independently of whatever target the Linker claims.
    let routes: Vec<_> = STORAGE
        .iter()
        .filter(|storage| compatibility(storage).is_some())
        .map(|storage| (ENDPOINT_RECIPE, storage.id, items))
        .chain(crate::tanks::ids().map(|id| (ENDPOINT_RECIPE, id, fluids)))
        .collect();
    sdk.register_paid_recipes(registry, &routes, craft_preview, craft_take)
}

fn craft_inputs(grid: &[&[u8]]) -> Option<(usize, Compound, Compound)> {
    let [(ai, a), (bi, b)] = crafting::exact_pair(grid)?;
    let (a, b) = (decode_stack(a)?, decode_stack(b)?);
    let (slot, mut key, shell) = if filters::item_id(&a)? == ITEM {
        (bi, a, b)
    } else {
        (ai, b, a)
    };
    (filters::item_id(&key)? == ITEM).then_some(())?;
    count(&key)?;
    key.insert("count".into(), Value::Int(1));
    Some((slot, key, shell))
}

fn item_anchor(shell: &Compound) -> Option<Vec<u8>> {
    let id = filters::item_id(shell)?;
    compatibility(STORAGE.iter().find(|storage| storage.id == id)?)?;
    let units = count(shell)?;
    if units > 1 {
        let portable = filters::compound(shell, "components")
            .and_then(|parts| filters::compound(parts, "minecraft:custom_data"))
            .and_then(|custom| custom.get(PORTABLE));
        if portable.is_some_and(|shell| {
            !matches!(shell, Value::Compound(shell) if !is_marked(shell) && body_is_empty(shell))
        }) {
            return None;
        }
    }
    counted(shell, 1)
}

fn craft_preview(input: &crafting::NativeRecipe<'_>) -> Option<crafting::Finished> {
    let (_, key, shell) = craft_inputs(&input.grid)?;
    if filters::item_id(&shell).is_some_and(crate::tanks::is_id) {
        return fluid::crafting::preview(&key, &shell);
    }
    let kind = linker(&key)?;
    let shell = item_anchor(&shell)?;
    Some(crafting::Finished {
        result: if matches!(kind, Linker::Blank) {
            crate::linker_presentation::pending(counted(&key, 1)?)
        } else {
            shell
        },
        remainders: Vec::new(),
    })
}

fn craft_take(input: &crafting::PaidCrafting<'_>) -> Option<crafting::PaidCraftingResult> {
    let (slot, key, shell) = craft_inputs(&input.grid)?;
    if filters::item_id(&shell).is_some_and(crate::tanks::is_id) {
        return fluid::crafting::take(slot, &key, &shell, input.archive);
    }
    let kind = linker(&key)?;
    let shell = item_anchor(&shell)?;
    let (bound, paid, archive) = enroll(&shell, &key, input.archive, kind, KeyPresentation::Named)?;
    let finished = match kind {
        Linker::Blank => {
            let carrier = decode_stack(&bound)?;
            let canonical = item_marker(&carrier).is_some_and(|mark| mark.group == mark.member);
            let limited = STORAGE
                .iter()
                .find(|storage| Some(storage.id) == filters::item_id(&carrier))?
                .is_limited();
            let result = if canonical && limited {
                if let Some(name) = crate::linker_presentation::carrier_custom_name(&carrier) {
                    crate::linker_presentation::named_target(paid, Some(&name))
                } else {
                    paid
                }
            } else {
                paid
            };
            crafting::Finished {
                result,
                remainders: vec![(slot, bound)],
            }
        }
        Linker::Bank(_) if paid.is_empty() => crafting::Finished {
            result: bound,
            remainders: Vec::new(),
        },
        _ => return None,
    };
    Some(crafting::PaidCraftingResult { finished, archive })
}

struct CanonicalNameTick;

impl moddedmc_api::carried_item_ticks::CarriedItem for CanonicalNameTick {
    fn inventory_tick(event: moddedmc_api::carried_item_ticks::InventoryTick<'_>) {
        let Some(&key) = KEY.get() else {
            return;
        };
        let _ = observe_carried_name::<&Storage>(&event, key, item_marker, primary_name_authority);
    }
}

fn item_marker(carrier: &Compound) -> Option<Mark> {
    let parts = filters::compound(carrier, "components")?;
    let custom = filters::compound(parts, "minecraft:custom_data")?;
    Mark::read(filters::compound(custom, PORTABLE)?)
}

fn primary_name_authority(
    archive: &Archive<&Storage>,
    carrier: &Compound,
    marker: Mark,
) -> Option<ObservedName> {
    let bank = archive.banks.get(&marker.group)?;
    let parts = filters::compound(carrier, "components")?;
    let custom = filters::compound(parts, "minecraft:custom_data")?;
    let shell = filters::compound(custom, PORTABLE)?;
    let endpoint = bank.endpoints.get(&marker.member)?;
    (marker.member == marker.group
        && filters::item_id(carrier) == Some(bank.profile.id)
        && stashing_member(bank.profile, shell, count(carrier)?) == Some(marker)
        && endpoint.carried
        && crate::resource_id(&endpoint.dimension)
        && endpoint.partner.is_none()
        && Inventory::read_bank(&bank.data, bank.profile).is_some())
    .then(|| ObservedName(crate::names::linked_item_name(carrier, None)))
}

struct CarriedItem;

impl ArchiveInteraction for CarriedItem {
    fn secondary(press: ArchivePress<'_>) -> ArchiveDecision {
        secondary(None, press)
    }
}

impl WorldArchiveInteraction for CarriedItem {
    fn secondary(world: World<'_>, press: ArchivePress<'_>) -> ArchiveDecision {
        secondary(Some(world), press)
    }
}

fn secondary(world: Option<World<'_>>, press: ArchivePress<'_>) -> ArchiveDecision {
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
        return stash_linked(world, &press, end, other);
    }
    let Some(kind @ Linker::Bank(_)) = linker(&paid) else {
        return ArchiveDecision::Refuse;
    };
    settle_enrollment(&press, end, &paid, kind)
}

/// The owned carrier can move its inline body into its archive, and the
/// counterpart gains only the approved, previously absent singleton target.
struct BlankLink;

impl ArchiveInteraction for BlankLink {
    fn secondary(press: ArchivePress<'_>) -> ArchiveDecision {
        let (end, other) = if press.registered_on_cursor {
            (press.cursor, press.slot)
        } else {
            (press.slot, press.cursor)
        };
        let Some(paid) = decode_stack(other) else {
            return ArchiveDecision::Pass;
        };
        let Some(Linker::Blank) = linker(&paid) else {
            return ArchiveDecision::Pass;
        };
        // Two physical participants cannot deliver a split Linker separately.
        if count(&paid) != Some(1) {
            return ArchiveDecision::Refuse;
        }
        settle_enrollment(&press, end, &paid, Linker::Blank)
    }
}

/// The released blank-Linker route binds one unit of each participant. Host
/// keeps both physical remainders and delivers separately split singleton items.
struct SplitBlankLink;

impl SplitArchiveBinding for SplitBlankLink {
    fn secondary(press: ArchivePress<'_>) -> ArchiveSplitBindingDecision {
        let (carrier, peer) = if press.registered_on_cursor {
            (press.cursor, press.slot)
        } else {
            (press.slot, press.cursor)
        };
        let Some(key) = decode_stack(peer).filter(|key| matches!(linker(key), Some(Linker::Blank)))
        else {
            return ArchiveSplitBindingDecision::Pass;
        };
        let bind = || {
            let endpoint = decode_stack(carrier)?;
            let endpoint_count = count(&endpoint)?;
            let key_count = count(&key)?;
            if endpoint_count == 1 && key_count == 1 {
                return Some(ArchiveSplitBindingDecision::Pass);
            }
            if endpoint_count > 1 {
                // Only an unbound, empty carrier can split. A tagged shell can
                // keep cosmetic fields, but cannot multiply live bank contents.
                let portable = filters::compound(&endpoint, "components")
                    .and_then(|parts| filters::compound(parts, "minecraft:custom_data"))
                    .and_then(|custom| custom.get(PORTABLE));
                if portable.is_some_and(|shell| {
                    !matches!(shell, Value::Compound(shell) if !is_marked(shell) && body_is_empty(shell))
                }) {
                    return None;
                }
            }
            let mut key = key;
            key.insert("count".into(), Value::Int(1));
            let unit = counted(&endpoint, 1)?;
            let (carrier, peer, archive) = enroll(
                &unit,
                &key,
                press.archive,
                Linker::Blank,
                KeyPresentation::Raw,
            )?;
            Some(ArchiveSplitBindingDecision::Commit {
                carrier,
                peer,
                archive,
            })
        };
        bind().unwrap_or(ArchiveSplitBindingDecision::Refuse)
    }
}

/// Keep the original endpoint remainder and spend just one charged key. The separate
/// linked singleton is published by the Host after projecting both click participants.
struct SplitLink;

impl SplitArchiveInteraction for SplitLink {
    fn secondary(press: ArchivePress<'_>) -> SplitArchiveDecision {
        let (end, key) = if press.registered_on_cursor {
            (press.cursor, press.slot)
        } else {
            (press.slot, press.cursor)
        };
        let Some(paid) = decode_stack(key).filter(|key| filters::item_id(key) == Some(ITEM)) else {
            return SplitArchiveDecision::Pass;
        };
        let Some(kind @ Linker::Bank(_)) = linker(&paid) else {
            return SplitArchiveDecision::Pass;
        };
        let Some(stack) = decode_stack(end) else {
            return SplitArchiveDecision::Refuse;
        };
        let Some(amount) = count(&stack) else {
            return SplitArchiveDecision::Refuse;
        };
        if amount == 1 {
            return SplitArchiveDecision::Pass;
        }
        let plan = || {
            let unit = counted(&stack, 1)?;
            // Use the exact singleton enrollment checks: family/width, unlinked empty
            // shell, valid group and no private cargo or upgrades on the prospective member.
            let (output, key, archive) =
                enroll(&unit, &paid, press.archive, kind, KeyPresentation::Raw)?;
            let rest = counted(&stack, amount.checked_sub(1)?)?;
            let (cursor, slot) = if press.registered_on_cursor {
                (rest, key)
            } else {
                (key, rest)
            };
            Some(SplitArchiveDecision::Commit {
                cursor,
                slot,
                archive,
                output,
            })
        };
        plan().unwrap_or(SplitArchiveDecision::Refuse)
    }
}

fn settle_enrollment(
    press: &ArchivePress<'_>,
    end: &[u8],
    paid: &Compound,
    kind: Linker,
) -> ArchiveDecision {
    let Some((end, left, archive)) = enroll(end, paid, press.archive, kind, KeyPresentation::Raw)
    else {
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

impl ArchiveFeedbackObserver for CarriedItem {
    fn present(event: ArchiveFeedback<'_>) {
        use crate::linker_presentation::{InventoryFeedback, inventory};
        if event.paid {
            // Carried Storage never accepts an Ender Linker as stashed cargo.
            inventory(&event, InventoryFeedback::Paid);
        } else if let Some(reason) = enrollment_refusal(&event.press) {
            inventory(&event, reason);
        }
    }
}

fn enrollment_refusal(
    press: &ArchivePress<'_>,
) -> Option<crate::linker_presentation::InventoryFeedback> {
    use crate::linker_presentation::{InventoryFeedback, other_owner};
    let (raw, paid) = if press.registered_on_cursor {
        (press.cursor, press.slot)
    } else {
        (press.slot, press.cursor)
    };
    let key = decode_stack(paid)?;
    let item = decode_stack(raw)?;
    let id = filters::item_id(&item)?;
    let storage = STORAGE.iter().find(|storage| storage.id == id)?;
    compatibility(storage)?;
    let components = filters::compound(&item, "components");
    let native = components
        .and_then(|p| filters::compound(p, "minecraft:custom_data"))
        .and_then(|custom| filters::compound(custom, PORTABLE));
    if other_owner(&key, WIRE) {
        return Some(InventoryFeedback::Incompatible);
    }
    let Linker::Bank(group) = linker(&key)? else {
        return None;
    };
    let archive = Archive::<&Storage>::decode(press.archive?)?;
    if let Some(marker) = native.and_then(Mark::read)
        && archive
            .banks
            .get(&marker.group)?
            .endpoints
            .get(&marker.member)?
            .carried
    {
        return Some(InventoryFeedback::AlreadyLinked);
    }
    let bank = archive.banks.get(&group)?;
    if !compatible(bank.profile, storage) {
        return Some(InventoryFeedback::Incompatible);
    }
    native
        .filter(|shell| !body_is_empty(shell))
        .map(|_| InventoryFeedback::HasContents)
}

impl ArchiveCommitObserver for CarriedItem {
    fn committed(event: ArchiveCommitted<'_>) {
        let carried = |raw| {
            let (storage, shell, count) = marked_shulker(raw)?;
            Some((storage.id, stashing_member(storage, &shell, count)?))
        };
        let Some((storage, mark)) = carried(event.registered_after) else {
            return;
        };
        // Only a deposit through the same paid member changes a pre-existing
        // placed bank's contents; ignore ordinary single-item enrollment here.
        if carried(event.registered_before) != Some((storage, mark)) {
            return;
        }
        let Some(bank) = SAVED
            .get()
            .and_then(|data| data.read(&event.world, event.archive))
            .and_then(|bytes| Archive::<&Storage>::decode(&bytes))
            .and_then(|mut archive| archive.banks.remove(&mark.group))
        else {
            return;
        };
        if bank
            .endpoints
            .get(&mark.member)
            .is_some_and(|endpoint| endpoint.carried)
        {
            // Host already released the actor's save, cursor, and screen locks.
            bank.refresh_placed(event.world, mark.group, None, false);
        }
    }
}

fn marked_shulker(raw: &[u8]) -> Option<(&'static Storage, Compound, u32)> {
    let stack = decode_stack(raw)?;
    let id = filters::item_id(&stack)?;
    let storage = STORAGE
        .iter()
        .find(|storage| storage.id == id && storage.family == Family::Shulker)?;
    let components = filters::compound(&stack, "components")?;
    let custom = filters::compound(components, "minecraft:custom_data")?;
    let shell = filters::compound(custom, PORTABLE)?;
    is_marked(shell).then_some((storage, shell.clone(), count(&stack)?))
}

fn stashing_member(storage: &Storage, shell: &Compound, count: u32) -> Option<Mark> {
    if count != 1
        || filters::item_id(shell) != Some(storage.id)
        || is_pair_primary(shell)
        || belongs_to_pair(shell)
        || !body_is_empty(shell)
    {
        return None;
    }
    Mark::read(shell)
}

fn stash_linked(
    world: Option<World<'_>>,
    press: &ArchivePress<'_>,
    raw: &[u8],
    cargo: &[u8],
) -> ArchiveDecision {
    let Some((storage, shell, shell_count)) = marked_shulker(raw) else {
        // Standalone ordinary Shulkers still use the native two-stack path.
        return ArchiveDecision::Pass;
    };
    let settle = || {
        let mark = stashing_member(storage, &shell, shell_count)?;
        let mut archive = Archive::<&Storage>::decode(press.archive?)?;
        let bank = archive.banks.get_mut(&mark.group)?;
        // A known carried member is not a second copy of an active placed cell.
        if !compatible(bank.profile, storage) || !bank.endpoints.get(&mark.member)?.carried {
            return None;
        }
        let singleton = decode_stack(cargo).as_ref().and_then(count) == Some(1);
        if singleton && !crate::shulkers::accepts(bank.profile, cargo) {
            // The release defers a rejected singleton offer to the vanilla
            // gesture. Leave both physical items exact and publish no bank edit.
            return Some(ArchiveDecision::Pass);
        }
        // Keep the new callback grant tied to the real carried secondary
        // and one ordinary canonical primary of this same two-member bank.
        // The quote still edits only the private archive trial and settles it
        // together with the original physical cursor/slot below.
        let ordinary_canonical_member = storage.id == "sophisticatedstorage:shulker_box"
            && mark.member != mark.group
            && bank.endpoints.len() == 2
            && !crate::inventory::bank_payload(&bank.data).1
            && world.is_some_and(|world| {
                let Some(primary) = bank.endpoints.get(&mark.group) else {
                    return false;
                };
                let [x, y, z] = primary.position;
                let pos = Pos { x, y, z };
                if primary.height != 1 || primary.partner.is_some() || !primary.admits(world, pos) {
                    return false;
                }
                let Some(cell) = world.entity_snapshot(pos) else {
                    return false;
                };
                if !crate::blocks::storage(cell.state)
                    .is_some_and(|profile| std::ptr::eq(profile, bank.profile))
                {
                    return false;
                }
                let Ok(shell) = fastnbt::from_bytes::<Compound>(&cell.nbt) else {
                    return false;
                };
                Mark::read(&shell)
                    == Some(Mark {
                        group: mark.group,
                        member: mark.group,
                    })
                    && body_is_empty(&shell)
                    && !is_pair_primary(&shell)
                    && !belongs_to_pair(&shell)
                    && matches!(shell.get("locked"), None | Some(Value::Byte(0)))
                    && matches!(
                        shell.get(crate::packing::PACKED),
                        None | Some(Value::Byte(0))
                    )
            });
        let mut inventory = bank.inventory()?;
        let rest = match crate::shulkers::stash_offer(
            world,
            bank.profile,
            &mut inventory,
            cargo,
            ordinary_canonical_member,
        )? {
            crate::shulkers::StashQuote::NoRoom if singleton => {
                return Some(ArchiveDecision::Pass);
            }
            crate::shulkers::StashQuote::NoRoom => return None,
            crate::shulkers::StashQuote::Admitted(rest) => rest,
        };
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

enum KeyPresentation {
    Raw,
    Named,
}

fn enroll(
    raw: &[u8],
    paid: &Compound,
    prior: Option<&[u8]>,
    kind: Linker,
    presentation: KeyPresentation,
) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let mut end = decode_stack(raw)?;
    let id = filters::item_id(&end)?;
    let storage = STORAGE.iter().find(|s| s.id == id)?;
    let label = crate::names::linked_item_name(&end, None);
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
            // Never strip a malformed upgrade list from an ordinary shell.
            crate::stack_upgrades::movable_slots(
                shell,
                crate::upgrade_slots::count(storage, shell),
            )?;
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
    if matches!(kind, Linker::Blank) && archive.banks.get(&mark.group)?.profile.id == storage.id {
        archive.remember_primary_name(mark, label);
    }
    let paid = match presentation {
        KeyPresentation::Raw => pay(paid, kind, mark.group, WIRE)?,
        KeyPresentation::Named => pay_for_bank(&archive, paid, kind, mark, WIRE)?,
    };
    // This gesture owns exactly two slots; a split linker needs a third.
    if paid.additional.is_some() {
        return None;
    }
    shell.remove("Items");
    shell.remove("UpgradeItems");
    mark.write(shell)?;
    Some((fastnbt::to_bytes(&end).ok()?, paid.hand, archive.encode()?))
}
