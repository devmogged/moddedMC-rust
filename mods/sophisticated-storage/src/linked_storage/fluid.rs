//! Placed Tank Ender links use their own release factory. Native portable
//! items carry an endpoint, never a second copy of the payable liquid.
use super::*;
use crate::tanks;
use moddedmc_api::block_output::{self, BreakDecision, PlayerBreak};

pub(super) mod crafting;

fn held_member(hand: &Compound) -> Option<(Mark, u8)> {
    if count(hand)? != 1 || !filters::item_id(hand).is_some_and(tanks::is_id) {
        return None;
    }
    let components = filters::compound(hand, "components")?;
    let custom = filters::compound(components, "minecraft:custom_data")?;
    if crate::group_packing::has_group(custom) {
        let cells = crate::group_packing::tank_cells(hand)?;
        let id = filters::item_id(hand)?;
        if custom.contains_key(PORTABLE) || !valid_column_shells(id, &cells) {
            return None;
        }
        return Some((mark(cells.first()?)?, u8::try_from(cells.len()).ok()?));
    }
    let native = filters::compound(custom, PORTABLE)?;
    if filters::item_id(native)? != filters::item_id(hand)?
        || filters::compound(native, FLUID)?.len() != 2
    {
        return None;
    }
    Some((mark(native)?, 1))
}

fn authorized_carrier(archive: &FluidArchive, hand: &Compound) -> Option<Mark> {
    let (marker, height) = held_member(hand)?;
    let bank = archive.banks.get(&marker.group)?;
    let ep = bank.endpoints.get(&marker.member)?;
    (ep.carried
        && crate::resource_id(&ep.dimension)
        && ep.height == height
        && (marker.group != marker.member || filters::item_id(hand)? == bank.profile))
        .then_some(marker)
}

const WIRE: &[u8; 4] = b"SST1";
const FLUID: &str = "tankFluid";
static FLUID_KEY: OnceLock<Key> = OnceLock::new();
type FluidArchive = Archive<&'static str>;

impl BankProfile for &'static str {
    const COLUMN_WIRE: Option<&'static [u8]> = Some(b"SSTC1\0");
    fn valid_column(data: &[u8], height: u8) -> bool {
        tanks::valid_bank_height(data, height)
    }
    fn resolve(name: &str) -> Option<Self> {
        tanks::link_profile(name)
    }
    fn profile_id(self) -> &'static str {
        self
    }
    fn wide(_: &[u8]) -> bool {
        false
    }
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<Key, RegistrationError> {
    let key = SAVED
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(registry, "linked_tank_banks")?;
    let _ = FLUID_KEY.set(key);
    crafting::register_inventory(registry, key)?;
    if let Ok(ticks) = moddedmc_api::carried_item_ticks::require() {
        for id in tanks::ids() {
            ticks.register::<CanonicalNameTick>(registry, id)?;
        }
    }
    Ok(key)
}

struct CanonicalNameTick;

impl moddedmc_api::carried_item_ticks::CarriedItem for CanonicalNameTick {
    fn inventory_tick(event: moddedmc_api::carried_item_ticks::InventoryTick<'_>) {
        let Some(&key) = FLUID_KEY.get() else {
            return;
        };
        let _ = observe_carried_name::<&str>(&event, key, item_marker, primary_name_authority);
    }
}

fn item_marker(carrier: &Compound) -> Option<Mark> {
    let parts = filters::compound(carrier, "components")?;
    let custom = filters::compound(parts, "minecraft:custom_data")?;
    if crate::group_packing::has_group(custom) {
        return None;
    }
    mark(filters::compound(custom, PORTABLE)?)
}

fn primary_name_authority(
    archive: &FluidArchive,
    carrier: &Compound,
    marker: Mark,
) -> Option<ObservedName> {
    if marker.member != marker.group || authorized_carrier(archive, carrier)? != marker {
        return None;
    }
    let bank = archive.banks.get(&marker.group)?;
    if bank.endpoints.get(&marker.member)?.height != 1 {
        return None;
    }
    Some(ObservedName(crate::names::linked_item_name(
        carrier,
        Some(tanks::link_name(bank.profile)?),
    )))
}

pub(super) fn mark(data: &Compound) -> Option<Mark> {
    Mark::read_key(data, FLUID)
}

pub(crate) fn is_column_shell(raw: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(raw).is_ok_and(|nbt| {
        mark(&nbt).is_some() && matches!(nbt.get("tankJoints"), Some(Value::Byte(1..=3)))
    })
}

pub(crate) fn is_endpoint(raw: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(raw)
        .ok()
        .and_then(|nbt| mark(&nbt))
        .is_some()
}

/// Reuse the validated physical block hit. A recognized linked item never
/// falls through to the ordinary item-storage codec, even when permission,
/// bank membership or the provider's current face cannot authorize payment.
pub(crate) fn queue_carried_provider(
    ctx: &moddedmc_api::interaction::PreUseRay<'_>,
    (pos, face): (Pos, u8),
    expected: &EntitySnapshot,
    held: &Compound,
) -> bool {
    if held_member(held).is_none() {
        return false;
    }
    if ctx.may_build && ctx.block == Some((pos, face)) {
        let _ = queue_at(
            (ctx.world, ctx.player, ctx.main_hand),
            pos,
            expected,
            Gesture::CarriedProvider(face),
            ctx.stack_nbt.to_owned(),
            (Vec::new(), Vec::new()),
        );
    }
    true
}

pub(crate) fn use_tank(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !tanks::is_state(event.state) {
        return None;
    }
    let cell = event.world.entity_snapshot(event.position)?;
    let marked = is_endpoint(&cell.nbt);
    let raw = event.with_item.then(|| event.stack.read()).flatten();
    let item = raw.as_deref().and_then(decode_stack);
    let id = item.as_ref().and_then(filters::item_id);
    if marked
        && (!event.with_item || (matches!(id, None | Some("minecraft:air")) && event.main_hand))
    {
        if let Some(player) = event.player.and_then(|entity| entity.as_player()) {
            let _ = tanks::menu::open_linked(event.world, &player, event.position);
        }
        return Some(BlockUseResult::Consume);
    }
    if marked && id.and_then(tiers::upgrade_path).is_some() {
        if let (Some(raw), Some(held)) = (raw.as_deref(), &item)
            && let Some(tiers::Attempt::Refused(reason)) =
                tier_tank(event, event.position, &cell, raw, held)
        {
            tiers::feedback(event, &reason);
        }
        return Some(BlockUseResult::Consume);
    }
    let gesture = if id == Some(ITEM) {
        Gesture::FluidLink
    } else if item
        .as_ref()
        .is_some_and(|hand| tanks::held::transfer_mode(hand) && held_member(hand).is_some())
    {
        Gesture::CarriedFluid
    } else if !marked {
        return None;
    } else if item.as_ref().is_some_and(tanks::linked_upgrade) {
        Gesture::FluidUpgrade
    } else if id.is_some_and(tanks::is_link_bucket)
        || item.as_ref().is_some_and(tanks::held::transfer_mode)
    {
        Gesture::FluidContainer
    } else {
        return Some(BlockUseResult::Consume);
    };
    if matches!(gesture, Gesture::CarriedFluid)
        && (is_column_shell(&cell.nbt) || tanks::is_group_data(&cell.nbt))
    {
        // A transfer-mode member never becomes a placement when the receiving
        // column is full, the bank is empty or the exact payment is refused.
        if let Some(hand) = raw.as_deref() {
            let _ = transfer_column(event, &cell, hand);
        }
        return Some(BlockUseResult::Consume);
    }
    let accepted = raw
        .and_then(|raw| enqueue(event, &cell, gesture, raw))
        .is_some();
    Some(if accepted {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

/// Both the clicked primary and the Controller's eligible network member
/// settle the kit, physical tier, and shared contents in one block-use decision.
pub(crate) fn tier_tank(
    event: &UseBlock<'_>,
    pos: Pos,
    cell: &EntitySnapshot,
    raw: &[u8],
    held: &Compound,
) -> Option<tiers::Attempt> {
    let kit = filters::item_id(held)?;
    tiers::upgrade_path(kit)?;
    let actor = event.player?;
    let mode = mobs::require().ok()?.game_mode(actor)?;
    if !actor.may_build()
        || !matches!((event.creative, mode), (false, 0) | (true, 1))
        || !crate::within_storage_reach(&actor.as_player()?, event.position)
    {
        return Some(tiers::Attempt::NotApplied);
    }
    let mut view = FluidView::load(event.world, pos, &cell.nbt)?;
    // A hit anywhere on the primary column buys the entire member. A remote
    // endpoint of the same bank never buys a cheaper local tier.
    let target_state = tanks::upgraded_tank_state(kit, cell.state)?;
    if view.marker.group != view.marker.member {
        return Some(if event.position == pos {
            tiers::Attempt::Refused(tiers::LINKED_PRIMARY_ONLY.into())
        } else {
            tiers::Attempt::NotApplied
        });
    }
    let bank = view.archive.banks.get_mut(&view.marker.group)?;
    let ep = bank.endpoints.get(&view.marker.member)?;
    let cells = if ep.height == 1 {
        vec![(pos, cell.clone())]
    } else {
        placed_column_cells(event.world, pos, cell, view.marker, bank.profile, ep)?
    };
    let cost = i32::from(ep.height);
    let offered = match held.get("count") {
        None => 1,
        Some(Value::Int(n)) if *n > 0 => *n,
        _ => return None,
    };
    if offered < cost {
        return Some(tiers::insufficient(held, cost));
    }
    let slot = if event.main_hand {
        actor.player_selected_slot()?
    } else {
        40
    };
    let next_hand = tiers::paid_hand(raw, held.clone(), cost, event.creative)?;
    let Some(upgraded) = tanks::linked_tier(&cells, bank.profile, &bank.data, target_state, kit)
    else {
        return Some(tiers::Attempt::Refused(tiers::DOES_NOT_FIT.into()));
    };
    let edits = cells
        .iter()
        .zip(&upgraded.cells)
        .map(|((p, saved), (state, shell))| block_output::CellEdit {
            position: *p,
            state: saved.state,
            incarnation: saved.incarnation,
            expected: Some(&saved.nbt),
            replacement_state: *state,
            replacement: Some(shell),
        })
        .collect::<Vec<_>>();
    if ep.height == 1 {
        let (_, primary) = upgraded.cells.first()?;
        let primary: Compound = fastnbt::from_bytes(primary).ok()?;
        bank.display_name =
            crate::names::linked_display_name(&primary, Some(tanks::link_name(upgraded.id)?));
    }
    bank.profile = upgraded.id;
    bank.data = upgraded.data;
    let after = view.archive.encode()?;
    let committed = multi_entity_cas::require_player_replacement()
        .ok()?
        .replace(
            event.world,
            actor,
            &[SlotEdit {
                slot,
                expected: raw,
                replacement: &next_hand,
            }],
            &edits,
            Some(view.edit(&after)),
        );
    if !committed {
        return Some(tiers::Attempt::NotApplied);
    }
    view.refresh(event.world);
    Some(tiers::Attempt::Applied)
}

#[derive(Clone, Copy)]
pub(super) struct FluidClick {
    pub(super) gesture: Gesture,
    pub(super) position: Pos,
    pub(super) state: u32,
    pub(super) incarnation: u64,
    pub(super) slot: u8,
    pub(super) selected: u8,
}

pub(super) fn apply(
    world: World<'_>,
    actor: Entity<'_>,
    original: &[u8],
    now: &[u8],
    click: FluidClick,
    column: &[(Pos, u64)],
) -> Option<()> {
    let FluidClick {
        gesture,
        position,
        state,
        incarnation,
        slot,
        selected,
    } = click;
    let cell = world.entity_snapshot(position)?;
    let hand = decode_stack(now)?;
    let valid_target = match gesture {
        Gesture::CarriedProvider(_) => !tanks::is_state(state),
        _ => tanks::is_state(state),
    };
    if !valid_target
        || cell.state != state
        || cell.incarnation != incarnation
        || decode_stack(original)? != hand
        || mobs::require().ok()?.game_mode(actor)? != 0
    {
        return None;
    }
    let key = *FLUID_KEY.get()?;
    let prior = SAVED.get()?.read(&world, key);
    let mut archive = match &prior {
        Some(raw) => FluidArchive::decode(raw)?,
        None => FluidArchive::default(),
    };
    if matches!(gesture, Gesture::CarriedFluid | Gesture::CarriedProvider(_)) {
        return transfer_carried(
            world,
            actor,
            &cell,
            (&hand, now),
            click,
            &mut archive,
            prior.as_deref(),
        );
    }
    if !column.is_empty() {
        if !matches!(gesture, Gesture::FluidLink) {
            return None;
        }
        return enroll_column(
            world,
            actor,
            click,
            (&hand, now),
            column,
            &mut archive,
            prior.as_deref(),
        );
    }
    let mut shell: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
    let existing = mark(&shell);
    let here = match existing {
        Some(marker) => {
            let address = archive
                .banks
                .get(&marker.group)?
                .endpoints
                .get(&marker.member)?;
            if address.carried || !address.admits(world, position) {
                return None;
            }
            address.clone()
        }
        None => Endpoint::at(world, position)?,
    };
    let profile = tanks::link_profile(filters::item_id(&shell)?)?;
    let mut effect = None;
    let (bank_mark, payment) = match gesture {
        Gesture::FluidLink => {
            let kind = linker_for(&hand, WIRE)?;
            let marker = match (kind, existing) {
                (Linker::Blank, Some(marker)) => {
                    let bank = archive.banks.get(&marker.group)?;
                    if bank.endpoints.get(&marker.member)? != &here {
                        return None;
                    }
                    marker
                }
                (Linker::Blank, None) => {
                    let saved = tanks::linkable(world, position, &cell, false)?;
                    archive.add(profile, saved, here)?
                }
                (Linker::Bank(group), None) => {
                    tanks::linkable(world, position, &cell, true)?;
                    let member = archive.allocate()?;
                    let bank = archive.banks.get_mut(&group)?;
                    if bank
                        .endpoints
                        .values()
                        .any(|other| other.blocks_enrollment(&here))
                    {
                        return None;
                    }
                    bank.endpoints.insert(member, here);
                    Mark { group, member }
                }
                _ => return None,
            };
            if existing.is_none() {
                tanks::clear_admitted_contents(&mut shell);
            }
            marker.write_key(&mut shell, FLUID)?;
            if matches!(kind, Linker::Blank)
                && archive.banks.get(&marker.group)?.profile == profile
            {
                archive.remember_primary_name(
                    marker,
                    crate::names::linked_display_name(&shell, Some(tanks::link_name(profile)?)),
                );
            }
            (marker, pay_for_bank(&archive, &hand, kind, marker, WIRE)?)
        }
        Gesture::FluidUpgrade => {
            let marker = existing?;
            let bank = archive.banks.get_mut(&marker.group)?;
            if bank.endpoints.get(&marker.member)? != &here {
                return None;
            }
            let amount = count(&hand)?.checked_sub(1)?;
            bank.data = tanks::install_linked(&bank.data, &hand)?;
            (
                marker,
                HeldPayment {
                    hand: counted(&hand, amount)?,
                    additional: None,
                },
            )
        }
        Gesture::FluidContainer => {
            let marker = existing?;
            let bank = archive.banks.get_mut(&marker.group)?;
            if bank.endpoints.get(&marker.member)? != &here {
                return None;
            }
            let quote = if tanks::held::transfer_mode(&hand) {
                tanks::held::linked_transfer(&bank.data, &hand)?
            } else {
                tanks::linked_bucket(&bank.data, &hand)?
            };
            effect = Some((quote.fluid, quote.insert));
            let next = quote.item;
            bank.data = quote.data;
            let count = count(&hand)?;
            let payment = if count == 1 {
                HeldPayment {
                    hand: next,
                    additional: None,
                }
            } else {
                HeldPayment {
                    hand: counted(&hand, count - 1)?,
                    additional: Some(next),
                }
            };
            (marker, payment)
        }
        _ => return None,
    };
    let physical = fastnbt::to_bytes(&shell).ok()?;
    let after = archive.encode()?;
    let mut slots = vec![SlotEdit {
        slot: u32::from(slot),
        expected: now,
        replacement: &payment.hand,
    }];
    let additional = match &payment.additional {
        Some(item) => Some(destination(actor, selected, slot, item)?),
        None => None,
    };
    if let Some((slot, old, new)) = &additional {
        slots.push(SlotEdit {
            slot: u32::from(*slot),
            expected: old,
            replacement: new,
        });
    }
    let committed = player_transactions::require_archive_cell_transfers()
        .ok()?
        .compare(
            world,
            actor,
            ArchiveEdit {
                key,
                expected: prior.as_deref(),
                replacement: &after,
                slots: &slots,
                selected: Some(selected),
                selected_after: None,
                cursor: None,
                item: None,
            },
            CellEdit {
                position,
                state,
                incarnation,
                expected: Some(&cell.nbt),
                replacement_state: state,
                replacement: Some(&physical),
            },
        );
    if !committed {
        return None;
    }
    if let Some((fluid, insert)) = effect {
        tanks::fluid_effects(world, position, Some(actor.id()), &fluid, insert);
    }
    refresh_bank(world, &archive, bank_mark.group);
    Some(())
}

/// A column is physically partitioned before enrollment. The observed loaded
/// cells, original linker and optional delivery slot settle with the bank once.
fn enroll_column(
    world: World<'_>,
    actor: Entity<'_>,
    click: FluidClick,
    (hand, raw): (&Compound, &[u8]),
    observed: &[(Pos, u64)],
    archive: &mut FluidArchive,
    prior: Option<&[u8]>,
) -> Option<()> {
    let kind = linker_for(hand, WIRE)?;
    let plan = tanks::link_column(world, click.position, matches!(kind, Linker::Bank(_)))?;
    if !plan
        .cells
        .iter()
        .map(|(p, c)| (*p, c.incarnation))
        .eq(observed.iter().copied())
    {
        return None;
    }
    let (root, image) = plan.cells.first()?;
    let profile = tanks::link_profile(filters::item_id(&fastnbt::from_bytes(&image.nbt).ok()?)?)?;
    let mut address = Endpoint::at(world, *root)?;
    address.height = u8::try_from(plan.cells.len()).ok()?;
    let marker = match kind {
        Linker::Blank => archive.add(profile, plan.data, address)?,
        Linker::Bank(group) => {
            let member = archive.allocate()?;
            let bank = archive.banks.get_mut(&group)?;
            if bank
                .endpoints
                .values()
                .any(|old| old.blocks_enrollment(&address))
            {
                return None;
            }
            bank.endpoints.insert(member, address);
            Mark { group, member }
        }
    };
    let payment = pay(hand, kind, marker.group, WIRE)?;
    let extra = match &payment.additional {
        Some(item) => Some(destination(actor, click.selected, click.slot, item)?),
        None => None,
    };
    let mut slots = vec![SlotEdit {
        slot: u32::from(click.slot),
        expected: raw,
        replacement: &payment.hand,
    }];
    if let Some((i, before, after)) = &extra {
        slots.push(SlotEdit {
            slot: u32::from(*i),
            expected: before,
            replacement: after,
        });
    }
    let outputs = plan
        .cells
        .iter()
        .map(|(_, old)| {
            let mut shell = fastnbt::from_bytes(&old.nbt).ok()?;
            if mark(&shell).is_some() {
                return None;
            }
            tanks::clear_admitted_contents(&mut shell);
            marker.write_key(&mut shell, FLUID)?;
            fastnbt::to_bytes(&shell).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    let participants = plan
        .cells
        .iter()
        .zip(&outputs)
        .map(|((p, c), out)| multi_entity_cas::Participant {
            position: *p,
            expected: c,
            replacement: out,
        })
        .collect::<Vec<_>>();
    let after = archive.encode()?;
    multi_entity_cas::require_player()
        .ok()?
        .compare_player(
            world,
            actor,
            &slots,
            &participants,
            Some(OutputArchive {
                key: *FLUID_KEY.get()?,
                expected: prior,
                replacement: &after,
            }),
        )
        .then_some(())?;
    refresh_bank(world, archive, marker.group);
    Some(())
}

/// Every member shell has the same link and an exact physical index. A payload
/// carries only the link; the bank remains the sole owner of fluid and items.
pub(crate) fn valid_column_shells(id: &str, shells: &[Compound]) -> bool {
    let Some(marker) = shells.first().and_then(mark) else {
        return false;
    };
    let n = shells.len();
    (2..=tanks::MAX_COLUMN_HEIGHT).contains(&n)
        && shells.iter().enumerate().all(|(i, shell)| {
            let joints = i8::from(i != 0) | (i8::from(i + 1 < n) << 1);
            filters::item_id(shell) == Some(id)
                && mark(shell) == Some(marker)
                && filters::compound(shell, FLUID).is_some_and(|f| f.len() == 2)
                && shell.get("tankJoints") == Some(&Value::Byte(joints))
                && !shell.contains_key("tankContainerQueue")
                && body_is_empty(shell)
        })
}

pub(crate) fn prepare_column_move(
    world: World<'_>,
    root: Pos,
    shells: &[Compound],
) -> Option<Option<PairMove>> {
    if !shells.iter().any(|s| s.get(FLUID).is_some_and(|f| matches!(f, Value::Compound(v) if v.contains_key("Group") || v.contains_key("Member")))) {
        return Some(None);
    }
    let first = shells.first()?;
    let id = filters::item_id(first)?;
    if !valid_column_shells(id, shells) {
        return None;
    }
    let marker = mark(first)?;
    let key = *FLUID_KEY.get()?;
    let before = SAVED.get()?.read(&world, key)?;
    let mut archive = FluidArchive::decode(&before)?;
    let bank = archive.banks.get_mut(&marker.group)?;
    if marker.group == marker.member && bank.profile != id {
        return None;
    }
    let ep = bank.endpoints.get_mut(&marker.member)?;
    if !ep.carried || !crate::resource_id(&ep.dimension) || usize::from(ep.height) != shells.len() {
        return None;
    }
    ep.position = [root.x, root.y, root.z];
    ep.dimension = world.dimension_id()?.into();
    ep.carried = false;
    Some(Some(PairMove {
        key,
        before,
        after: archive.encode()?,
    }))
}

pub(crate) struct ColumnPickup {
    pub cells: Vec<(Pos, EntitySnapshot)>,
    pub moved: PairMove,
}

/// Read every physical participant from its saved address; neither a clicked
/// segment alone nor a currently matching tier grants access to a fluid bank.
fn placed_column_cells(
    world: World<'_>,
    pos: Pos,
    clicked: &EntitySnapshot,
    marker: Mark,
    profile: &str,
    ep: &Endpoint,
) -> Option<Vec<(Pos, EntitySnapshot)>> {
    if ep.height < 2 || ep.carried || !ep.admits(world, pos) {
        return None;
    }
    let cells = ep
        .positions()
        .map(|p| Some((p, world.entity_snapshot(p)?)))
        .collect::<Option<Vec<_>>>()?;
    let shells = cells
        .iter()
        .map(|(_, s)| fastnbt::from_bytes::<Compound>(&s.nbt).ok())
        .collect::<Option<Vec<_>>>()?;
    let id = filters::item_id(shells.first()?)?;
    if !valid_column_shells(id, &shells)
        || mark(shells.first()?) != Some(marker)
        || (marker.group == marker.member && profile != id)
        || !cells.iter().all(|(_, c)| {
            tanks::is_state(c.state)
                && API
                    .get()
                    .and_then(|api| api.content.describe_state(c.state))
                    .is_some_and(|d| d.split('[').next() == Some(id))
        })
        || !cells.iter().any(|(p, c)| {
            *p == pos
                && c.incarnation == clicked.incarnation
                && c.state == clicked.state
                && c.nbt == clicked.nbt
        })
    {
        return None;
    }
    Some(cells)
}

/// Only a non-bottom secondary cell with ordinary (non-packed) drops splits.
pub(crate) fn secondary_segment(raw: &[u8]) -> bool {
    if crate::general_config::drop_packed() {
        return false;
    }
    fastnbt::from_bytes::<Compound>(raw).is_ok_and(|shell| {
        mark(&shell).is_some_and(|m| m.group != m.member)
            && matches!(shell.get("tankJoints"), Some(Value::Byte(1 | 3)))
    })
}

pub(crate) struct ColumnSplit {
    pub cells: Vec<(Pos, EntitySnapshot)>,
    pub survivors: Vec<(usize, u32, Vec<u8>)>,
    pub moved: PairMove,
}

pub(crate) fn split_secondary_column(
    world: World<'_>,
    pos: Pos,
    clicked: &EntitySnapshot,
) -> Option<ColumnSplit> {
    if !secondary_segment(&clicked.nbt) {
        return None;
    }
    let marker = mark(&fastnbt::from_bytes(&clicked.nbt).ok()?)?;
    let key = *FLUID_KEY.get()?;
    let before = SAVED.get()?.read(&world, key)?;
    let mut archive = FluidArchive::decode(&before)?;
    let bank = archive.banks.get_mut(&marker.group)?;
    let ep = bank.endpoints.get_mut(&marker.member)?;
    let cells = placed_column_cells(world, pos, clicked, marker, bank.profile, ep)?;
    let hit = cells.iter().position(|(p, _)| *p == pos)?;
    if hit == 0 {
        return None;
    }
    // The lower column alone remains at this paid endpoint. The upper group
    // is ordinary and empty; the bank's fluid, queue and upgrades never move.
    let mut survivors = Vec::with_capacity(cells.len() - 1);
    for (i, (_, cell)) in cells.iter().enumerate() {
        if i == hit {
            continue;
        }
        let mut shell: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
        let (index, height) = if i < hit {
            (i, hit)
        } else {
            shell.remove(FLUID);
            (i - hit - 1, cells.len() - hit - 1)
        };
        let state = tanks::split_segment_form(cell.state, &mut shell, index, height)?;
        survivors.push((i, state, fastnbt::to_bytes(&shell).ok()?));
    }
    ep.height = u8::try_from(hit).ok()?;
    Some(ColumnSplit {
        cells,
        survivors,
        moved: PairMove {
            key,
            before,
            after: archive.encode()?,
        },
    })
}

pub(crate) fn column_pickup(
    world: World<'_>,
    pos: Pos,
    clicked: &EntitySnapshot,
) -> Option<ColumnPickup> {
    let marker = mark(&fastnbt::from_bytes(&clicked.nbt).ok()?)?;
    let key = *FLUID_KEY.get()?;
    let before = SAVED.get()?.read(&world, key)?;
    let mut archive = FluidArchive::decode(&before)?;
    let bank = archive.banks.get_mut(&marker.group)?;
    let ep = bank.endpoints.get_mut(&marker.member)?;
    let cells = placed_column_cells(world, pos, clicked, marker, bank.profile, ep)?;
    // .2257 removes a linked primary whole from any segment. A secondary does
    // so at the bottom, or with dropPacked; otherwise it needs a survivor edit.
    if marker.group != marker.member
        && ep.position != [pos.x, pos.y, pos.z]
        && !crate::general_config::drop_packed()
    {
        return None;
    }
    ep.carried = true;
    Some(ColumnPickup {
        cells,
        moved: PairMove {
            key,
            before,
            after: archive.encode()?,
        },
    })
}

pub(crate) fn remove_player(event: &PlayerBreak<'_>, cell: &EntitySnapshot) -> BreakDecision {
    if !event.allowed || cell.state != event.state || is_column_shell(&cell.nbt) {
        // Never issue a one-segment carried authorization for a whole column.
        return BreakDecision::Denied;
    }
    // Wrong-tool/creative behavior is still the native outcome. It never
    // creates a carried-member authorization.
    if !event.drop_block || mobs::require().ok().and_then(|m| m.game_mode(event.player)) != Some(0)
    {
        return BreakDecision::Pass;
    }
    let apply = || {
        let mut view = FluidView::load(event.world, event.position, &cell.nbt)?;
        let ep = view
            .archive
            .banks
            .get_mut(&view.marker.group)?
            .endpoints
            .get_mut(&view.marker.member)?;
        ep.carried = true;
        let after = view.archive.encode()?;
        let drop = tanks::carried_member_shell(cell.state, &cell.nbt)?;
        let content = API.get()?.content;
        let selector = content.describe_state(cell.state)?;
        let waterlogged = selector
            .split(['[', ',', ']'])
            .any(|p| p == "waterlogged=true");
        let removal = moddedmc_api::block_output::CellEdit {
            position: event.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: Some(&cell.nbt),
            replacement_state: content.state(if waterlogged {
                "minecraft:water"
            } else {
                "minecraft:air"
            })?,
            replacement: None,
        };
        block_output::require()
            .ok()?
            .break_drops_archive(event.world, removal, &[&drop], view.edit(&after))
            .then_some(())
    };
    if apply().is_some() {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

/// A real item-use callback pins the active hand for the existing multi-cell
/// transaction. No deferred read of a merely occupied hotbar slot pays fluid.
fn transfer_column(event: &UseBlock<'_>, cell: &EntitySnapshot, raw: &[u8]) -> Option<()> {
    let world = event.world;
    let actor = event.player?;
    if !actor.may_build()
        || !in_reach(actor, event.position)
        || mobs::require().ok()?.game_mode(actor)? != 0
        || cell.state != event.state
    {
        return None;
    }
    let hand = decode_stack(raw)?;
    let key = *FLUID_KEY.get()?;
    let prior = SAVED.get()?.read(&world, key)?;
    let mut archive = FluidArchive::decode(&prior)?;
    let marker = authorized_carrier(&archive, &hand)?;
    let slot = if event.main_hand {
        let selected = actor.player_selected_slot()?;
        if selected >= 9 {
            return None;
        }
        selected
    } else {
        40
    };
    let dispense = tanks::held::mode(&hand) == 2;
    let shell: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
    if let Some(other) = mark(&shell) {
        if other.group == marker.group {
            return None;
        }
        let target = archive.banks.get(&other.group)?;
        let physical = placed_column_cells(
            world,
            event.position,
            cell,
            other,
            target.profile,
            target.endpoints.get(&other.member)?,
        )?;
        let next = tanks::move_between(
            &archive.banks.get(&marker.group)?.data,
            &target.data,
            dispense,
            true,
        )?;
        archive.banks.get_mut(&marker.group)?.data = next.carried;
        archive.banks.get_mut(&other.group)?.data = next.target;
        let after = archive.encode()?;
        let cells = physical
            .iter()
            .map(|(p, s)| multi_entity_cas::Participant {
                position: *p,
                expected: s,
                replacement: &s.nbt,
            })
            .collect::<Vec<_>>();
        multi_entity_cas::require_player()
            .ok()?
            .compare_player(
                world,
                actor,
                &[SlotEdit {
                    slot,
                    expected: raw,
                    replacement: raw,
                }],
                &cells,
                Some(OutputArchive {
                    key,
                    expected: Some(&prior),
                    replacement: &after,
                }),
            )
            .then_some(())?;
        refresh_bank(world, &archive, other.group);
        refresh_bank(world, &archive, marker.group);
        tanks::fluid_effects(
            world,
            event.position,
            Some(actor.id()),
            &next.fluid,
            dispense,
        );
        return Some(());
    }
    let bank = archive.banks.get_mut(&marker.group)?;
    let (changed, cells, fluid) =
        tanks::move_bank_column(world, event.position, cell, &bank.data, dispense)?;
    bank.data = changed;
    let after = archive.encode()?;
    if !cells.commit_with_archive(
        world,
        actor,
        SlotEdit {
            slot,
            expected: raw,
            replacement: raw,
        },
        OutputArchive {
            key,
            expected: Some(&prior),
            replacement: &after,
        },
    ) {
        return None;
    }
    cells.refresh(world);
    refresh_bank(world, &archive, marker.group);
    tanks::fluid_effects(world, event.position, Some(actor.id()), &fluid, dispense);
    Some(())
}

fn transfer_carried(
    world: World<'_>,
    actor: Entity<'_>,
    cell: &EntitySnapshot,
    (held, now): (&Compound, &[u8]),
    click: FluidClick,
    archive: &mut FluidArchive,
    before: Option<&[u8]>,
) -> Option<()> {
    let marker = authorized_carrier(archive, held)?;
    let bank = archive.banks.get(&marker.group)?;
    let dispense = tanks::held::mode(held) == 2;
    let (remote, next) = if let Gesture::CarriedProvider(face) = click.gesture {
        (
            None,
            tanks::held::bank_provider_quote(
                world,
                (click.position, face, cell),
                &bank.data,
                dispense,
            )?,
        )
    } else {
        let shell: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
        let remote = mark(&shell);
        let target = if let Some(other) = remote {
            if other.group == marker.group {
                return None;
            }
            let remote_bank = archive.banks.get(&other.group)?;
            if remote_bank.endpoints.get(&other.member)? != &Endpoint::at(world, click.position)? {
                return None;
            }
            remote_bank.data.clone()
        } else {
            tanks::standalone_transfer_data(cell)?
        };
        (
            remote,
            tanks::move_between(&bank.data, &target, dispense, remote.is_some())?,
        )
    };
    archive.banks.get_mut(&marker.group)?.data = next.carried;
    let physical = if let Some(other) = remote {
        archive.banks.get_mut(&other.group)?.data = next.target;
        &cell.nbt
    } else {
        &next.target
    };
    let after = archive.encode()?;
    let key = *FLUID_KEY.get()?;
    let committed = player_transactions::require_archive_cell_transfers()
        .ok()?
        .compare(
            world,
            actor,
            ArchiveEdit {
                key,
                expected: before,
                replacement: &after,
                slots: &[SlotEdit {
                    slot: u32::from(click.slot),
                    expected: now,
                    replacement: now,
                }],
                selected: Some(click.selected),
                selected_after: None,
                cursor: None,
                item: None,
            },
            CellEdit {
                position: click.position,
                state: cell.state,
                incarnation: cell.incarnation,
                expected: Some(&cell.nbt),
                replacement_state: cell.state,
                replacement: Some(physical),
            },
        );
    if !committed {
        return None;
    }
    refresh_bank(world, archive, marker.group);
    if let Some(remote) = remote {
        refresh_bank(world, archive, remote.group);
    } else if matches!(click.gesture, Gesture::CarriedProvider(_)) {
        world.update_comparator_output(click.position);
    } else {
        tanks::refresh_contents(world, click.position);
    }
    tanks::fluid_effects(
        world,
        click.position,
        Some(actor.id()),
        &next.fluid,
        dispense,
    );
    Some(())
}

fn refresh_bank(world: World<'_>, archive: &FluidArchive, group: u64) {
    let Some(bank) = archive.banks.get(&group) else {
        return;
    };
    for (&member, ep) in &bank.endpoints {
        if ep.carried {
            continue;
        }
        ep.in_loaded_dimension(world, |there| {
            for pos in ep.positions() {
                if there
                    .entity_snapshot(pos)
                    .and_then(|cell| fastnbt::from_bytes(&cell.nbt).ok())
                    .and_then(|shell| mark(&shell))
                    == Some(Mark { group, member })
                {
                    tanks::refresh_contents(there, pos);
                    if member == group && [pos.x, pos.y, pos.z] == ep.position {
                        tanks::linked_primary_changed(there, pos, &bank.data);
                    }
                    crate::pages::schedule_refresh(there, pos);
                }
            }
        });
    }
}

pub(crate) struct FluidView {
    key: Key,
    before: Vec<u8>,
    archive: FluidArchive,
    marker: Mark,
    at_root: bool,
}

impl FluidView {
    pub(crate) fn load(world: World<'_>, pos: Pos, raw: &[u8]) -> Option<Self> {
        let shell = fastnbt::from_bytes(raw).ok()?;
        let marker = mark(&shell)?;
        let key = *FLUID_KEY.get()?;
        let before = SAVED.get()?.read(&world, key)?;
        let archive = FluidArchive::decode(&before)?;
        let bank = archive.banks.get(&marker.group)?;
        let endpoint = bank.endpoints.get(&marker.member)?;
        if endpoint.carried || !endpoint.admits(world, pos) {
            return None;
        }
        let at_root = endpoint.position == [pos.x, pos.y, pos.z];
        Some(Self {
            key,
            before,
            archive,
            marker,
            at_root,
        })
    }
    pub(crate) fn display_segment(&self, pos: Pos) -> Option<(usize, usize)> {
        let endpoint = self
            .archive
            .banks
            .get(&self.marker.group)?
            .endpoints
            .get(&self.marker.member)?;
        let index = usize::try_from(pos.y.checked_sub(endpoint.position[1])?).ok()?;
        (index < usize::from(endpoint.height)).then_some((usize::from(endpoint.height), index))
    }
    pub(crate) fn is_primary(&self) -> bool {
        self.at_root && self.marker.group == self.marker.member
    }
    pub(crate) fn data(&self) -> &[u8] {
        &self.archive.banks[&self.marker.group].data
    }
    pub(crate) fn stage(&mut self, data: Vec<u8>) -> Option<Vec<u8>> {
        self.archive.banks.get_mut(&self.marker.group)?.data = data;
        self.archive.encode()
    }
    pub(crate) fn edit<'a>(&'a self, after: &'a [u8]) -> OutputArchive<'a> {
        OutputArchive {
            key: self.key,
            expected: Some(&self.before),
            replacement: after,
        }
    }
    /// Guard every cell belonging to this physical member. The fluid is saved
    /// in the bank, never edited on a member shell.
    pub(crate) fn provider_guards(
        &self,
        world: World<'_>,
        position: Pos,
        expected: &EntitySnapshot,
    ) -> Option<Vec<(Pos, EntitySnapshot)>> {
        let member = self
            .archive
            .banks
            .get(&self.marker.group)?
            .endpoints
            .get(&self.marker.member)?;
        let mut guards = Vec::with_capacity(usize::from(member.height));
        let mut shells = Vec::with_capacity(usize::from(member.height));
        for site in member.positions() {
            let live = world.entity_snapshot(site)?;
            if !tanks::is_state(live.state)
                || (site == position
                    && (live.state != expected.state
                        || live.incarnation != expected.incarnation
                        || live.nbt != expected.nbt))
            {
                return None;
            }
            let shell: Compound = fastnbt::from_bytes(&live.nbt).ok()?;
            if mark(&shell) != Some(self.marker)
                || filters::compound(&shell, FLUID)?.len() != 2
                || !filters::item_id(&shell).is_some_and(tanks::is_id)
            {
                return None;
            }
            shells.push(shell);
            guards.push((site, live));
        }
        if !guards.iter().any(|(site, _)| *site == position)
            || guards.len() != usize::from(member.height)
            || (guards.len() > 1
                && !valid_column_shells(filters::item_id(shells.first()?)?, &shells))
        {
            return None;
        }
        Some(guards)
    }

    pub(crate) fn compare_shell(
        &self,
        world: World<'_>,
        position: Pos,
        cell: &EntitySnapshot,
        after: &[u8],
    ) -> bool {
        multi_entity_cas::require_archive().is_ok_and(|api| {
            api.compare_archive(
                world,
                &[multi_entity_cas::Participant {
                    position,
                    expected: cell,
                    replacement: &cell.nbt,
                }],
                self.edit(after),
            )
        })
    }
    pub(crate) fn refresh(&self, world: World<'_>) {
        refresh_bank(world, &self.archive, self.marker.group);
    }
    pub(crate) fn current(&self, world: World<'_>) -> bool {
        SAVED
            .get()
            .and_then(|s| s.read(&world, self.key))
            .as_deref()
            == Some(&self.before)
    }
}

/// Read-only projection. Never use this view as a native Tank preimage.
pub(crate) fn contents(world: World<'_>, pos: Pos, raw: &[u8]) -> Option<Vec<u8>> {
    Some(FluidView::load(world, pos, raw)?.data().to_owned())
}

/// A mined shell carries only the native endpoint. Move the admitted location
/// after a real Survival placement, never by reading a marker off an arbitrary
/// loaded block. A still-present old member cannot be redirected.
pub(super) fn relocate(world: World<'_>, pos: Pos, placed: CarriedPlacement) -> Option<bool> {
    let cell = world.entity_snapshot(pos)?;
    let shell = fastnbt::from_bytes(&cell.nbt).ok()?;
    if !tanks::is_state(cell.state)
        || cell.incarnation != placed.incarnation
        || mark(&shell)? != placed.mark
    {
        return None;
    }
    let key = *FLUID_KEY.get()?;
    let before = SAVED.get()?.read(&world, key)?;
    let mut archive = FluidArchive::decode(&before)?;
    let bank = archive.banks.get_mut(&placed.mark.group)?;
    let ep = bank.endpoints.get_mut(&placed.mark.member)?;
    let dest = Endpoint::at(world, pos)?;
    let current = *ep == dest;
    if ep.height != 1
        || (placed.mark.member == placed.mark.group && filters::item_id(&shell)? != bank.profile)
        || (!crate::resource_id(&ep.dimension) || (!ep.carried && ep.dimension != dest.dimension))
        || (!current
            && !ep.carried
            && ep.positions().any(|p| {
                world
                    .entity_snapshot(p)
                    .and_then(|old| fastnbt::from_bytes(&old.nbt).ok())
                    .and_then(|old| mark(&old))
                    == Some(placed.mark)
            }))
    {
        return None;
    }
    let name = crate::names::linked_display_name(&shell, Some(tanks::link_name(bank.profile)?));
    let name_changed = placed.mark.member == placed.mark.group && bank.display_name != name;
    if current && !name_changed {
        return Some(true);
    }
    if !current {
        *ep = dest;
    }
    if name_changed {
        bank.display_name = name;
    }
    let after = archive.encode()?;
    let success = multi_entity_cas::require_archive().ok()?.compare_archive(
        world,
        &[multi_entity_cas::Participant {
            position: pos,
            expected: &cell,
            replacement: &cell.nbt,
        }],
        OutputArchive {
            key,
            expected: Some(&before),
            replacement: &after,
        },
    );
    if success {
        tanks::refresh_contents(world, pos);
    }
    Some(success)
}
