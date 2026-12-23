//! CuriosCompat prepends its inventory handler to PlayerInventoryProvider.
//! Worn slots belong to Curios and never appear in the 41 physical player slots.
use super::*;
use moddedmc_api::{
    block_output,
    services::curios::{self, storage},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ReturnSlot {
    player: [u8; 16],
    slot: String,
    index: u32,
}

impl ReturnSlot {
    pub(super) fn read(
        world: World<'_>,
        actor: Entity<'_>,
        slot: &str,
        index: u32,
    ) -> Option<(Self, Vec<u8>)> {
        storage::lookup_cells()?;
        let player = Owner::capture(actor)?.uuid;
        let paid = bags(world, &player)
            .into_iter()
            .find(|look| look.slot == slot && look.index == index)?;
        let origin = Self {
            player,
            slot: paid.slot,
            index,
        };
        Some((origin, paid.raw))
    }

    pub(super) fn for_bag(
        world: World<'_>,
        actor: Entity<'_>,
        id: u64,
        tier: u8,
    ) -> Option<Location> {
        storage::lookup_cells()?;
        carried(world, actor).into_iter().find_map(|bag| {
            (single_bag(&bag.raw) == Some((id, tier)))
                .then_some(Location::Accessory(bag.slot, bag.index))
        })
    }

    pub(super) fn uses(&self, actor: Entity<'_>) -> bool {
        Owner::capture(actor).is_some_and(|owner| owner.uuid == self.player)
    }

    pub(super) fn exchange(
        &self,
        world: World<'_>,
        actor: Entity<'_>,
        stack: (bool, &[u8]),
        archive: block_output::ArchiveEdit<'_>,
        cells: &[block_output::CellEdit<'_>],
        collision: u8,
    ) -> bool {
        let (consuming, bytes) = stack;
        let (Some(service), Some(before)) = (storage::lookup_cells(), archive.expected) else {
            return false;
        };
        if !self.uses(actor) || consuming != (collision != 0) {
            return false;
        }
        let (expected, replacement) = if consuming {
            (bytes, &[][..])
        } else {
            (&[][..], bytes)
        };
        service.exchange_cells(
            world,
            actor,
            storage::Exchange {
                player: &self.player,
                slot: &self.slot,
                index: self.index,
                expected,
                replacement,
                archive: (archive.key, before, archive.replacement),
            },
            cells,
            collision,
        )
    }
}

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
    at: impl FnMut(u32) -> Stack,
) -> Option<Selected> {
    find(world, player, at, |_| true)
}

pub(super) fn find(
    world: World<'_>,
    player: Entity<'_>,
    mut at: impl FnMut(u32) -> Stack,
    mut eligible: impl FnMut(&Selected) -> bool,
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
        let selected = Selected {
            location,
            raw,
            tier,
            identity,
        };
        eligible(&selected).then_some(selected)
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

fn first_worn(world: World<'_>, entity: Entity<'_>) -> Option<Selected> {
    // Normal inventory bags and the offhand are not visible on the wearer's back.
    first(world, entity, |slot| {
        (slot == 38)
            .then(|| entity.player_inventory_stack(slot))
            .flatten()
    })
}

fn in_reach(viewer: Entity<'_>, wearer: Entity<'_>) -> bool {
    let (Some(viewer), Some(wearer)) = (viewer.as_player(), wearer.as_player()) else {
        return false;
    };
    let a = viewer.position();
    let b = wearer.position();
    let delta = [a.x - b.x, a.y - b.y, a.z - b.z];
    delta.into_iter().map(|x| x * x).sum::<f64>() <= 16.0
}

// Native validity can run with the viewer screen locked. It is a display
// lease check, not settlement authority. Open and changed each add the full
// foreign custody check; changed uses the host's fenced native viewer images.
pub(super) fn guest_can_view(
    world: World<'_>,
    viewer: Entity<'_>,
    holder: Owner,
    id: u64,
    tier: u8,
) -> bool {
    guest_access(world, viewer, holder, id, tier, false)
}

pub(super) fn guest_allowed(
    world: World<'_>,
    viewer: Entity<'_>,
    holder: Owner,
    id: u64,
    tier: u8,
) -> bool {
    guest_access(world, viewer, holder, id, tier, true)
}

fn guest_access(
    world: World<'_>,
    viewer: Entity<'_>,
    holder: Owner,
    id: u64,
    tier: u8,
    check_custody: bool,
) -> bool {
    if !storage_config::allows_opening_other_player_backpacks()
        || viewer.as_player().is_none()
        || holder.matches(viewer)
    {
        return false;
    }
    let Some(host) = HOST.get() else {
        return false;
    };
    let live = host
        .entities
        .with_entity(world, holder.entity, |wearer| {
            holder.matches(wearer)
                && wearer.is_attackable() == Some(true)
                && in_reach(viewer, wearer)
                && first_worn(world, wearer).is_some_and(|bag| {
                    matches!(bag.identity, Identity::Existing(existing) if existing == id)
                        && bag.tier == tier
                })
                && has_bag(world, wearer, id, tier)
                && (!check_custody || no_foreign_carrier(world, Some(wearer), id))
        })
        .unwrap_or(false);
    live && with_cached_store(world, |store| {
        store
            .bags
            .get(&store.canonical(id))
            .is_some_and(|bag| bag.settings.another_player_can_open)
    })
    .unwrap_or(false)
}

pub(super) fn initialize_for_guest(
    world: World<'_>,
    viewer: Entity<'_>,
    holder: Owner,
    tier: u8,
    expected: &[u8],
) -> Option<u64> {
    if !storage_config::allows_opening_other_player_backpacks() || holder.matches(viewer) {
        return None;
    }
    HOST.get()?
        .entities
        .with_entity(world, holder.entity, |wearer| {
            if !holder.matches(wearer)
                || wearer.is_attackable() != Some(true)
                || !in_reach(viewer, wearer)
            {
                return None;
            }
            let worn = first_worn(world, wearer)?;
            if worn.tier != tier || worn.identity != Identity::Fresh || worn.raw != expected {
                return None;
            }
            match worn.location {
                Location::Inventory(slot) => {
                    transfers::initialize_slot(world, wearer, slot, expected, tier)
                }
                Location::Accessory(slot, index) => {
                    initialize(world, holder, &slot, index, expected, tier)
                }
            }
        })?
}

fn rear_torso_hit(hit: moddedmc_api::abi::EntityUseHit, dx: f64, dz: f64) -> bool {
    let yaw = f64::from(hit.target_yaw).to_radians();
    let pitch = f64::from(hit.target_pitch).to_radians();
    (0.9..1.6).contains(&hit.relative.0[1]) && pitch.cos() * (dz * yaw.cos() - dx * yaw.sin()) > 0.0
}

pub(super) fn guest_click(event: &mut interaction::UseMob<'_>) -> interaction::UseResult {
    use interaction::UseResult;
    let (Some(viewer), Some(wearer), Some(hit)) = (event.player, event.mob, event.hit()) else {
        return UseResult::Pass;
    };
    let (Some(a), Some(b)) = (viewer.as_player(), wearer.as_player()) else {
        return UseResult::Pass;
    };
    let a = a.position();
    let b = b.position();
    if !storage_config::allows_opening_other_player_backpacks()
        || !rear_torso_hit(hit, b.x - a.x, b.z - a.z)
    {
        return UseResult::Pass;
    }
    let (Some(guest), Some(holder)) = (Owner::capture(viewer), Owner::capture(wearer)) else {
        return UseResult::Pass;
    };
    let Some(worn) = first_worn(event.world, wearer) else {
        return UseResult::Pass;
    };
    let tier = worn.tier;
    let request = match worn.identity {
        Identity::Existing(bag) => {
            if !guest_can_view(event.world, viewer, holder, bag, tier) {
                if let Some(player) = viewer.as_player() {
                    player.action_bar("That backpack is not available to other players.");
                }
                return UseResult::Pass;
            }
            OpenRequest::Guest { bag, tier, holder }
        }
        Identity::Fresh => OpenRequest::GuestFresh {
            tier,
            holder,
            raw: worn.raw,
        },
    };
    queue(event.world, guest, request);
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::rear_torso_hit;
    use moddedmc_api::abi::{EntityUseHit, Vec3};

    #[test]
    fn worn_access_uses_rear_torso_and_live_facing() {
        let hit = |y, yaw| EntityUseHit {
            relative: Vec3([0.0, y, 0.0]),
            target_yaw: yaw,
            target_pitch: 0.0,
        };
        assert!(rear_torso_hit(hit(0.9, 0.0), 0.0, 2.0));
        assert!(rear_torso_hit(hit(1.599, 180.0), 0.0, -2.0));
        assert!(rear_torso_hit(hit(1.1, 90.0), -2.0, 0.0));
        assert!(!rear_torso_hit(hit(1.1, 0.0), 0.0, -2.0));
        assert!(!rear_torso_hit(hit(1.6, 0.0), 0.0, 2.0));
        assert!(!rear_torso_hit(hit(0.899, 0.0), 0.0, 2.0));
        assert!(!rear_torso_hit(hit(1.1, 0.0), 2.0, 0.0));
    }
}
