//! Paid Tank enrollment through the genuine Survival crafting result.
//! Preview cannot publish a marker or move the portable body's contents.
use super::*;
use moddedmc_api::crafting::{
    self, Finish, Finished, MatchedPaidCraftingRoute, MatchedPaidPreview, PaidCrafting,
    PaidCraftingResult,
};
use moddedmc_api::stack_interactions::{
    self, ArchiveDecision, ArchiveFeedback, ArchiveFeedbackObserver, ArchiveInteraction,
    ArchivePress, ArchiveSplitBindingDecision, SplitArchiveBinding, SplitArchiveDecision,
    SplitArchiveInteraction,
};

/// A physical Tank item uses the same owned bank plan as a real crafting take.
/// Old Hosts cannot accept the shared Linker's additional Tank-only domain.
pub(in crate::linked_storage) fn register_inventory(
    registry: &mut Registry<'_>,
    archive: Key,
) -> Result<(), RegistrationError> {
    if !stack_interactions::archive_feedback_available() {
        return Ok(());
    }
    for id in tanks::ids() {
        stack_interactions::register_archive::<TankLinker>(registry, id, archive)?;
        stack_interactions::register_archive_binding::<TankLinker>(registry, id, ITEM, archive)?;
        stack_interactions::register_archive_split_binding::<TankLinker>(
            registry, id, ITEM, archive,
        )?;
        stack_interactions::register_archive_split::<TankLinker>(registry, id, ITEM, archive)?;
    }
    stack_interactions::on_archive_feedback::<TankLinker>(registry, archive, ITEM)
}

struct TankLinker;

impl ArchiveInteraction for TankLinker {
    fn secondary(press: ArchivePress<'_>) -> ArchiveDecision {
        let Some(inputs) = InventoryPair::read(&press) else {
            return ArchiveDecision::Pass;
        };
        let Some(kind) = inputs.kind() else {
            return ArchiveDecision::Refuse;
        };
        let Some(edit) = inputs.edit(press.archive, kind) else {
            return ArchiveDecision::Refuse;
        };
        let (cursor, slot) = inputs.orient(edit.body, edit.linker);
        ArchiveDecision::Commit {
            cursor,
            slot,
            archive: edit.archive,
        }
    }
}

impl SplitArchiveBinding for TankLinker {
    fn secondary(press: ArchivePress<'_>) -> ArchiveSplitBindingDecision {
        let Some(inputs) = InventoryPair::read(&press) else {
            return ArchiveSplitBindingDecision::Pass;
        };
        if !matches!(inputs.kind(), Some(Linker::Blank)) {
            return ArchiveSplitBindingDecision::Pass;
        }
        let Some(Payment {
            body,
            linker,
            archive,
        }) = inputs.edit(press.archive, Linker::Blank)
        else {
            return ArchiveSplitBindingDecision::Refuse;
        };
        // Host retains the native old stacks and delivers each paid singleton.
        ArchiveSplitBindingDecision::Commit {
            carrier: body,
            peer: linker,
            archive,
        }
    }
}

impl SplitArchiveInteraction for TankLinker {
    fn secondary(press: ArchivePress<'_>) -> SplitArchiveDecision {
        let Some(inputs) = InventoryPair::read(&press) else {
            return SplitArchiveDecision::Pass;
        };
        let Some(kind @ Linker::Bank(_)) = inputs.kind() else {
            return SplitArchiveDecision::Pass;
        };
        let Some(edit) = inputs.edit(press.archive, kind) else {
            return SplitArchiveDecision::Refuse;
        };
        let Some(left) = count(&inputs.body)
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| counted(&inputs.body, n))
        else {
            return SplitArchiveDecision::Refuse;
        };
        let (cursor, slot) = inputs.orient(left, edit.linker);
        SplitArchiveDecision::Commit {
            cursor,
            slot,
            output: edit.body,
            archive: edit.archive,
        }
    }
}

impl ArchiveFeedbackObserver for TankLinker {
    fn present(event: ArchiveFeedback<'_>) {
        use crate::linker_presentation::{InventoryFeedback, inventory};
        if event.paid {
            inventory(&event, InventoryFeedback::Paid);
        } else if let Some(reason) =
            InventoryPair::read(&event.press).and_then(|pair| pair.refusal(event.press.archive))
        {
            inventory(&event, reason);
        }
    }
}

struct InventoryPair {
    body: Compound,
    linker: Compound,
    on_cursor: bool,
}

struct Payment {
    body: Vec<u8>,
    linker: Vec<u8>,
    archive: Vec<u8>,
}

impl InventoryPair {
    fn read(press: &ArchivePress<'_>) -> Option<Self> {
        let (body, linker) = if press.registered_on_cursor {
            (press.cursor, press.slot)
        } else {
            (press.slot, press.cursor)
        };
        let linker = decode_stack(linker)?;
        (filters::item_id(&linker)? == ITEM).then_some(())?;
        Some(Self {
            body: decode_stack(body)?,
            linker,
            on_cursor: press.registered_on_cursor,
        })
    }

    fn kind(&self) -> Option<Linker> {
        linker_for(&self.linker, WIRE)
    }

    fn unit(&self) -> Option<(Compound, Carrier)> {
        let units = count(&self.body)?;
        let mut body = self.body.clone();
        body.insert("count".into(), Value::Int(1));
        let decoded = Carrier::read(&body)?;
        // A packed column is not a bare release TankBlockItem. Splitting a
        // stack may not copy an already paid member or inline fluid.
        if !matches!(decoded.body, Body::Single(_))
            || (units > 1 && (decoded.linked.is_some() || decoded.body.linkable(true).is_none()))
        {
            return None;
        }
        Some((body, decoded))
    }

    fn edit(&self, prior: Option<&[u8]>, kind: Linker) -> Option<Payment> {
        let (body, _) = self.unit()?;
        let n = count(&self.linker)?;
        let mut single = self.linker.clone();
        single.insert("count".into(), Value::Int(1));
        // The Host's inventory peer grant accepts only SST1 on otherwise
        // identical authored components. Craft may project extra name text.
        let PaidCraftingResult {
            mut finished,
            archive,
        } = take_carrier(0, &single, &body, prior, false)?;
        let (body, linker) = match kind {
            Linker::Blank => (finished.remainders.pop()?.1, finished.result),
            Linker::Bank(_) => (finished.result, counted(&self.linker, n.checked_sub(1)?)?),
        };
        Some(Payment {
            body,
            linker,
            archive,
        })
    }

    fn orient(&self, body: Vec<u8>, linker: Vec<u8>) -> (Vec<u8>, Vec<u8>) {
        if self.on_cursor {
            (body, linker)
        } else {
            (linker, body)
        }
    }

    fn refusal(
        &self,
        prior: Option<&[u8]>,
    ) -> Option<crate::linker_presentation::InventoryFeedback> {
        use crate::linker_presentation::{InventoryFeedback, other_owner};
        let (body, carrier) = self.unit()?;
        if other_owner(&self.linker, WIRE) {
            return Some(InventoryFeedback::Incompatible);
        }
        let Linker::Bank(group) = self.kind()? else {
            return None;
        };
        let archive = FluidArchive::decode(prior?)?;
        if authorized_carrier(&archive, &body).is_some() {
            return Some(InventoryFeedback::AlreadyLinked);
        }
        archive.banks.get(&group)?;
        carrier.body.linkable(false)?;
        carrier
            .body
            .linkable(true)
            .is_none()
            .then_some(InventoryFeedback::HasContents)
    }
}

struct Carrier {
    profile: &'static str,
    body: Body,
    linked: Option<Mark>,
}

enum Body {
    Single(Compound),
    Column(Vec<Compound>),
}

impl Body {
    fn height(&self) -> Option<u8> {
        match self {
            Self::Single(_) => Some(1),
            Self::Column(shells) => u8::try_from(shells.len()).ok(),
        }
    }

    fn linkable(&self, secondary: bool) -> Option<Vec<u8>> {
        match self {
            Self::Single(shell) => tanks::carried_linkable(shell, secondary),
            Self::Column(shells) => tanks::carried_column_linkable(shells, secondary),
        }
    }

    fn marker_only(&mut self) -> Option<()> {
        // The carried-column decoder already refused any inline contents in
        // an enrolled member; a portable singleton uses the native body.
        if let Self::Single(shell) = self {
            shell.remove(FLUID);
            tanks::carried_linkable(shell, true)?;
        }
        Some(())
    }
}

impl Carrier {
    fn read(stack: &Compound) -> Option<Self> {
        let profile = tanks::link_profile(filters::item_id(stack)?)?;
        // The release's Tank adapter admits exactly one TankBlockItem.
        (count(stack)? == 1).then_some(())?;
        let custom = filters::compound(stack, "components")
            .and_then(|components| filters::compound(components, "minecraft:custom_data"));
        let native = custom.and_then(|data| data.get(PORTABLE));
        if custom.is_some_and(crate::group_packing::has_group) {
            if native.is_some() {
                return None;
            }
            let shells = crate::group_packing::tank_cells(stack)?;
            let linked = shells.first().and_then(mark);
            if shells.iter().any(|shell| mark(shell).is_some())
                && !valid_column_shells(profile, &shells)
            {
                return None;
            }
            return Some(Self {
                profile,
                body: Body::Column(shells),
                linked,
            });
        }
        let body = match native {
            None => Compound::from([("id".into(), Value::String(profile.into()))]),
            Some(Value::Compound(body)) if filters::item_id(body) == Some(profile) => body.clone(),
            _ => return None,
        };
        let linked = mark(&body);
        Some(Self {
            profile,
            body: Body::Single(body),
            linked,
        })
    }

    fn new_shell(self, item: &Compound, marker: Mark) -> Option<Vec<u8>> {
        let mut output = item.clone();
        let components = filters::make_compound(&mut output, "components")?;
        match self.body {
            Body::Single(mut shell) => {
                strip_cargo(&mut shell, marker)?;
                filters::make_compound(components, "minecraft:custom_data")?.remove(PORTABLE);
                API.get()?
                    .stacks
                    .portable_block_entity(&counted(&output, 1)?, &fastnbt::to_bytes(&shell).ok()?)
            }
            Body::Column(mut shells) => {
                // The packed render carrier represented inline cargo. Members
                // now use the existing linked-column item with the same height.
                if matches!(components.get("minecraft:item_model"), Some(Value::String(model))
                    if model == crate::packing::PACKED_MODEL)
                {
                    components.remove("minecraft:item_model");
                }
                for shell in &mut shells {
                    strip_cargo(shell, marker)?;
                }
                crate::group_packing::replace_cells(&mut output, shells)?;
                counted(&output, 1)
            }
        }
    }
}

fn strip_cargo(shell: &mut Compound, marker: Mark) -> Option<()> {
    tanks::clear_admitted_contents(shell);
    marker.write_key(shell, FLUID)
}

pub(in crate::linked_storage) fn preview(key: &Compound, item: &Compound) -> Option<Finished> {
    let kind = linker_for(key, WIRE)?;
    let carrier = Carrier::read(item)?;
    let result = match kind {
        Linker::Blank => crate::linker_presentation::pending(counted(key, 1)?),
        Linker::Bank(_) if carrier.linked.is_none() => {
            carrier.body.linkable(true)?;
            counted(item, 1)?
        }
        _ => return None,
    };
    Some(Finished {
        result,
        remainders: Vec::new(),
    })
}

pub(in crate::linked_storage) fn take(
    slot: usize,
    key: &Compound,
    item: &Compound,
    before: Option<&[u8]>,
) -> Option<PaidCraftingResult> {
    take_carrier(slot, key, item, before, true)
}

fn take_carrier(
    slot: usize,
    key: &Compound,
    item: &Compound,
    before: Option<&[u8]>,
    crafting_hint: bool,
) -> Option<PaidCraftingResult> {
    let kind = linker_for(key, WIRE)?;
    let mut carrier = Carrier::read(item)?;
    let mut archive = match before {
        Some(raw) => FluidArchive::decode(raw)?,
        None => FluidArchive::default(),
    };
    let finished = match (kind, carrier.linked) {
        (Linker::Blank, Some(_)) => {
            let marker = authorized_carrier(&archive, item)?;
            carrier.body.marker_only()?;
            // A fresh paid binding gives the existing marker back unchanged.
            // The sequence makes this payment an archive CAS, not a free preview.
            archive.allocate()?;
            archive.remember_primary_name(
                marker,
                crate::names::linked_item_name(item, Some(tanks::link_name(carrier.profile)?)),
            );
            blank_result(
                slot,
                key,
                &archive,
                counted(item, 1)?,
                marker,
                crafting_hint.then_some(item),
            )?
        }
        (Linker::Blank, None) => {
            let canonical = carrier.body.linkable(false)?;
            let marker =
                archive.add(carrier.profile, canonical, unplaced(carrier.body.height()?))?;
            archive.remember_primary_name(
                marker,
                crate::names::linked_item_name(item, Some(tanks::link_name(carrier.profile)?)),
            );
            blank_result(
                slot,
                key,
                &archive,
                carrier.new_shell(item, marker)?,
                marker,
                crafting_hint.then_some(item),
            )?
        }
        (Linker::Bank(group), None) => {
            carrier.body.linkable(true)?;
            let address = unplaced(carrier.body.height()?);
            let bank = archive.banks.get(&group)?;
            if bank
                .endpoints
                .values()
                .any(|other| other.blocks_enrollment(&address))
            {
                return None;
            }
            let member = archive.allocate()?;
            archive
                .banks
                .get_mut(&group)?
                .endpoints
                .insert(member, address);
            Finished {
                result: carrier.new_shell(item, Mark { group, member })?,
                remainders: Vec::new(),
            }
        }
        _ => return None,
    };
    Some(PaidCraftingResult {
        finished,
        archive: archive.encode()?,
    })
}

fn blank_result(
    slot: usize,
    key: &Compound,
    archive: &FluidArchive,
    shell: Vec<u8>,
    marker: Mark,
    carrier: Option<&Compound>,
) -> Option<Finished> {
    let mut paid = if carrier.is_some() && archive.supports_name(marker) {
        pay_for_bank(archive, key, Linker::Blank, marker, WIRE)?
    } else {
        pay(key, Linker::Blank, marker.group, WIRE)?
    }
    .hand;
    // A packed column retains its previously qualified direct primary hint.
    // It does not receive a new canonical presentation grant.
    if !archive.supports_name(marker)
        && marker.group == marker.member
        && let Some(name) = carrier.and_then(crate::linker_presentation::carrier_custom_name)
    {
        paid = crate::linker_presentation::named_target(paid, Some(&name));
    }
    Some(Finished {
        result: paid,
        remainders: vec![(slot, shell)],
    })
}

fn unplaced(height: u8) -> Endpoint {
    Endpoint {
        carried: true,
        // A recipe has no real world address. The first placement replaces
        // this internal placeholder, which is never visited as a dimension.
        dimension: "sophisticatedstorage:unplaced".into(),
        position: [0; 3],
        partner: None,
        height,
    }
}

// These are the actual packaged Tank tier recipes, including the released
// shapeless Netherite upgrade. The native grid must already match the recipe.
const TIER_ROUTES: &[(&str, &str, &str)] = &[
    (
        "sophisticatedstorage:copper_tank",
        "sophisticatedstorage:tank",
        "sophisticatedstorage:copper_tank",
    ),
    (
        "sophisticatedstorage:iron_tank",
        "sophisticatedstorage:tank",
        "sophisticatedstorage:iron_tank",
    ),
    (
        "sophisticatedstorage:iron_tank_from_copper_tank",
        "sophisticatedstorage:copper_tank",
        "sophisticatedstorage:iron_tank",
    ),
    (
        "sophisticatedstorage:gold_tank",
        "sophisticatedstorage:iron_tank",
        "sophisticatedstorage:gold_tank",
    ),
    (
        "sophisticatedstorage:diamond_tank",
        "sophisticatedstorage:gold_tank",
        "sophisticatedstorage:diamond_tank",
    ),
    (
        "sophisticatedstorage:netherite_tank",
        "sophisticatedstorage:diamond_tank",
        "sophisticatedstorage:netherite_tank",
    ),
];

pub(in crate::linked_storage) fn register_tiers(
    registry: &mut Registry<'_>,
    archive: Key,
) -> Result<(), RegistrationError> {
    let Ok(sdk) = crafting::require() else {
        return Ok(());
    };
    if sdk.require_matched_paid_recipe().is_err() {
        return Ok(());
    }
    let routes = TIER_ROUTES
        .iter()
        .map(|&(recipe, anchor, result)| MatchedPaidCraftingRoute {
            recipe,
            anchor,
            result,
            archive,
        })
        .collect::<Vec<_>>();
    sdk.register_matched_paid_recipes(registry, &routes, tier_preview, tier_take)
}

fn tier_input(recipe: &str, grid: &[&[u8]]) -> Option<(Compound, &'static str)> {
    let &(_, expected, target) = TIER_ROUTES.iter().find(|row| row.0 == recipe)?;
    let mut anchors = grid.iter().filter_map(|raw| {
        let stack = decode_stack(raw)?;
        (filters::item_id(&stack)? == expected).then_some(stack)
    });
    let anchor = anchors.next()?;
    anchors.next().is_none().then_some((anchor, target))
}

fn upgraded_shell(
    mut carrier: Carrier,
    item: &Compound,
    target: &str,
    marker: Mark,
) -> Option<Finished> {
    let mut output = item.clone();
    output.insert("id".into(), Value::String(target.into()));
    match &mut carrier.body {
        Body::Single(shell) => tanks::retier_linked_shell(shell, carrier.profile, target)?,
        Body::Column(shells) => {
            for shell in shells {
                tanks::retier_linked_shell(shell, carrier.profile, target)?;
            }
        }
    }
    carrier.body.marker_only()?;
    Some(Finished {
        result: carrier.new_shell(&output, marker)?,
        remainders: Vec::new(),
    })
}

fn tier_preview(recipe: &Finish<'_>) -> MatchedPaidPreview {
    let Some((item, target)) = tier_input(recipe.recipe, &recipe.grid) else {
        return MatchedPaidPreview::Rejected;
    };
    let Some(carrier) = Carrier::read(&item) else {
        // Old plain finishers still own ordinary unlinked and stacked inputs.
        return MatchedPaidPreview::Ordinary;
    };
    let Some(marker) = carrier.linked else {
        return MatchedPaidPreview::Ordinary;
    };
    if marker.group != marker.member || held_member(&item).is_none() {
        return MatchedPaidPreview::Rejected;
    }
    upgraded_shell(carrier, &item, target, marker)
        .map_or(MatchedPaidPreview::Rejected, MatchedPaidPreview::Paid)
}

fn tier_take(recipe: &PaidCrafting<'_>) -> Option<PaidCraftingResult> {
    let (item, target) = tier_input(recipe.recipe, &recipe.grid)?;
    let mut archive = FluidArchive::decode(recipe.archive?)?;
    let marker = authorized_carrier(&archive, &item)?;
    if marker.group != marker.member {
        return None;
    }
    let carrier = Carrier::read(&item)?;
    let bank = archive.banks.get_mut(&marker.group)?;
    bank.data = tanks::retier_linked_bank(
        bank.profile,
        &bank.data,
        target,
        usize::from(carrier.body.height()?),
    )?;
    bank.profile = tanks::link_profile(target)?;
    Some(PaidCraftingResult {
        finished: upgraded_shell(carrier, &item, target, marker)?,
        archive: archive.encode()?,
    })
}
