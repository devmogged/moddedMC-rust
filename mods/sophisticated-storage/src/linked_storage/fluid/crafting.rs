//! Paid single-Tank enrollment through the genuine Survival crafting result.
//! Preview cannot publish a marker or move the portable body's contents.
use super::*;
use moddedmc_api::crafting::{Finished, PaidCraftingResult};

struct Carrier {
    profile: &'static str,
    body: Compound,
    linked: Option<Mark>,
}

impl Carrier {
    fn read(stack: &Compound) -> Option<Self> {
        let profile = tanks::link_profile(filters::item_id(stack)?)?;
        // The release's Tank adapter admits exactly one TankBlockItem.
        (count(stack)? == 1).then_some(())?;
        let custom = filters::compound(stack, "components")
            .and_then(|components| filters::compound(components, "minecraft:custom_data"));
        if custom.is_some_and(crate::group_packing::has_group) {
            return None;
        }
        let body = match custom.and_then(|data| data.get(PORTABLE)) {
            None => Compound::from([("id".into(), Value::String(profile.into()))]),
            Some(Value::Compound(body)) if filters::item_id(body) == Some(profile) => body.clone(),
            _ => return None,
        };
        let linked = mark(&body);
        Some(Self {
            profile,
            body,
            linked,
        })
    }

    fn new_shell(mut self, item: &Compound, marker: Mark) -> Option<Vec<u8>> {
        tanks::clear_admitted_contents(&mut self.body);
        marker.write_key(&mut self.body, FLUID)?;
        let mut unbound = item.clone();
        if let Some(custom) = filters::make_compound(&mut unbound, "components")
            .and_then(|components| filters::make_compound(components, "minecraft:custom_data"))
        {
            custom.remove(PORTABLE);
        }
        API.get()?
            .stacks
            .portable_block_entity(&counted(&unbound, 1)?, &fastnbt::to_bytes(&self.body).ok()?)
    }
}

pub(in crate::linked_storage) fn preview(key: &Compound, item: &Compound) -> Option<Finished> {
    let kind = linker_for(key, WIRE)?;
    let carrier = Carrier::read(item)?;
    let result = match kind {
        Linker::Blank => counted(key, 1)?,
        Linker::Bank(_) if carrier.linked.is_none() => {
            tanks::carried_linkable(&carrier.body, true)?;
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
            carrier.body.remove(FLUID);
            tanks::carried_linkable(&carrier.body, true)?;
            // A fresh paid binding gives the existing marker back unchanged.
            // The sequence makes this payment an archive CAS, not a free preview.
            archive.allocate()?;
            blank_result(slot, key, counted(item, 1)?, marker)?
        }
        (Linker::Blank, None) => {
            let canonical = tanks::carried_linkable(&carrier.body, false)?;
            let marker = archive.add(carrier.profile, canonical, unplaced())?;
            blank_result(slot, key, carrier.new_shell(item, marker)?, marker)?
        }
        (Linker::Bank(group), None) => {
            tanks::carried_linkable(&carrier.body, true)?;
            let address = unplaced();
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

fn blank_result(slot: usize, key: &Compound, shell: Vec<u8>, marker: Mark) -> Option<Finished> {
    Some(Finished {
        result: pay(key, Linker::Blank, marker.group, WIRE)?.hand,
        remainders: vec![(slot, shell)],
    })
}

fn unplaced() -> Endpoint {
    Endpoint {
        carried: true,
        // A recipe has no real world address. The first placement replaces
        // this internal placeholder, which is never visited as a dimension.
        dimension: "sophisticatedstorage:unplaced".into(),
        position: [0; 3],
        partner: None,
        height: 1,
    }
}
