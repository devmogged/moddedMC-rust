//! Paid Tank enrollment through the genuine Survival crafting result.
//! Preview cannot publish a marker or move the portable body's contents.
use super::*;
use moddedmc_api::crafting::{
    self, Finish, Finished, MatchedPaidCraftingRoute, MatchedPaidPreview, PaidCrafting,
    PaidCraftingResult,
};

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
            blank_result(slot, key, item, counted(item, 1)?, marker)?
        }
        (Linker::Blank, None) => {
            let canonical = carrier.body.linkable(false)?;
            let marker =
                archive.add(carrier.profile, canonical, unplaced(carrier.body.height()?))?;
            blank_result(slot, key, item, carrier.new_shell(item, marker)?, marker)?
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
    carrier: &Compound,
    shell: Vec<u8>,
    marker: Mark,
) -> Option<Finished> {
    let paid = pay(key, Linker::Blank, marker.group, WIRE)?.hand;
    Some(Finished {
        result: if marker.group == marker.member {
            crate::linker_presentation::named_target(paid, carrier)
        } else {
            paid
        },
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
