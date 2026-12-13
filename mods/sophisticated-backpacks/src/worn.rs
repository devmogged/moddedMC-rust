//! CuriosCompat prepends its inventory handler to PlayerInventoryProvider.
//! Worn slots belong to Curios and never appear in the 41 physical player slots.
use super::*;
use moddedmc_api::services::curios::{self, storage};

pub(super) struct Worn {
    pub slot: String,
    pub index: u32,
    pub raw: Vec<u8>,
}

pub(super) fn bags(world: World<'_>, uuid: &[u8; 16]) -> Vec<Worn> {
    // A slot-only provider cannot check offline owners or journal a new ID.
    let (Some(service), Some(_), Some(host)) = (curios::lookup(), storage::lookup(), HOST.get())
    else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for slot in service.slots(world, uuid) {
        if slot != "curio"
            && !host.tags.contains(
                "item",
                &format!("curios:{slot}"),
                "sophisticatedbackpacks:backpack",
            )
        {
            continue;
        }
        for (index, raw) in service.equipped(world, uuid, &slot) {
            // Keep malformed stacks with a backpack ID for duplicate detection.
            if item_id(&raw).as_deref().and_then(tier).is_some() {
                result.push(Worn {
                    slot: slot.clone(),
                    index,
                    raw,
                });
            }
        }
    }
    result
}

pub(super) fn carried(world: World<'_>, player: Entity<'_>) -> Vec<Worn> {
    Owner::capture(player).map_or_else(Vec::new, |owner| bags(world, &owner.uuid))
}

pub(super) fn unique(
    world: World<'_>,
    player: Entity<'_>,
    slots: &[Vec<u8>],
    id: u64,
    tier: u8,
) -> bool {
    let worn = carried(world, player);
    unique_carrier(
        slots.iter().chain(worn.iter().map(|bag| &bag.raw)),
        id,
        tier,
    )
}

pub(super) fn foreign_clear(world: World<'_>, except: Option<Entity<'_>>, id: u64) -> bool {
    let Some(service) = storage::lookup() else {
        return true;
    };
    let owner = except.and_then(Owner::capture);
    service.foreign_clear(world, owner.as_ref().map(|owner| &owner.uuid), |raw| {
        stack_bag(raw).is_some_and(|(other, _)| other == id)
    })
}

pub(super) enum Location {
    Inventory(u32),
    Accessory(String, u32),
}

pub(super) struct Selected {
    pub location: Location,
    pub raw: Vec<u8>,
    pub tier: u8,
    pub identity: Identity,
}

pub(super) fn first(
    world: World<'_>,
    player: Entity<'_>,
    mut at: impl FnMut(u32) -> Stack,
) -> Option<Selected> {
    let worn = carried(world, player)
        .into_iter()
        .map(|bag| (Location::Accessory(bag.slot, bag.index), bag.raw));
    let inventory = [38, 40]
        .into_iter()
        .chain(0..36)
        .filter_map(|slot| Some((Location::Inventory(slot), at(slot)?)));
    worn.chain(inventory).find_map(|(location, raw)| {
        let (tier, identity) = carrier(&raw)?;
        Some(Selected {
            location,
            raw,
            tier,
            identity,
        })
    })
}

pub(super) fn initialize(
    world: World<'_>,
    owner: Owner,
    slot: &str,
    index: u32,
    raw: &[u8],
    tier: u8,
) -> Option<u64> {
    let service = storage::lookup()?;
    let _lock = STORE_LOCK.try_lock().ok()?;
    let host = HOST.get()?;
    let key = *KEY.get()?;
    // The journal compares two durable preimages. When the first bag in a
    // world is worn, create only an empty record before planning the exchange.
    let before = match host.transfers.read(world, key)? {
        Some(bytes) => bytes,
        None => {
            let empty = Store::default().encode()?;
            host.saved.commit(&world, key, &empty)?.then_some(empty)?
        }
    };
    let mut store = Store::decode(&before)?;
    let (id, replacement) = store.bind_fresh(raw, tier)?;
    let after = store.encode()?;
    service
        .exchange(
            world,
            storage::Exchange {
                player: &owner.uuid,
                slot,
                index,
                expected: raw,
                replacement: &replacement,
                archive: (key, &before, &after),
            },
        )
        .then_some(id)
}
