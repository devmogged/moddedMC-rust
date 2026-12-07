//! External fluid and FE access through an observed, physically held carrier.

use super::*;
use moddedmc_api::{
    abi::{self, Str},
    player_transactions::InventorySnapshot,
    services::{self, carried_storage as capability, fluid_handlers},
};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
};

static TABLE: capability::Table = capability::Table {
    size: size_of::<capability::Table>(),
    fluids,
    transfer_fluid,
    energy,
    transfer_energy,
    items,
    transfer_items,
    fluid_resources,
    transfer_fluid_resource,
};

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the shared table is immutable and has process lifetime.
    unsafe {
        services.publish(
            reg,
            "sophisticated-backpacks:carried_storage",
            capability::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    item_fluid_handler_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            item_fluid_handler_enabled: true,
        }
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(|| {
        std::fs::read(moddedmc_api::data_dir().join("carried-capabilities.json"))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    });
}

fn fluids_enabled() -> bool {
    CONFIG
        .get()
        .is_some_and(|cfg| cfg.item_fluid_handler_enabled)
}

struct Held {
    key: Key,
    expected: Vec<u8>,
    store: Store,
    inventory: InventorySnapshot,
    root: u64,
    members: Vec<u64>,
    view: Option<Context>,
}

// Admit one matching carried view, never a competing endpoint of the same
// linked archive. The host compares the inventory/cursor and archive together.
fn admitted_view(
    store: &Store,
    id: u64,
    owner: Owner,
    views: impl IntoIterator<Item = Context>,
) -> Option<Option<Context>> {
    let root = store.canonical(id);
    let mut matching = views
        .into_iter()
        .filter(|context| store.canonical(context.root().0) == root);
    let Some(view) = matching.next() else {
        return Some(None);
    };
    (matching.next().is_none()
        && view.owner == owner
        && view.placed.is_none()
        && view.root().0 == id
        && store.valid_context(view))
    .then_some(Some(view))
}

impl Held {
    fn load(world: World<'_>, player: Entity<'_>, slot: u32, expected: &[u8]) -> Option<Self> {
        let host = HOST.get()?;
        let key = *KEY.get()?;
        if Some(player.as_player()?.dimension()) != world.dimension_id() {
            return None;
        }
        let before = host.transfers.read(world, key)??;
        let store = Store::decode(&before)?;
        let inventory = host.transfers.snapshot(player)?;
        if !same_stack(
            &Some(inventory.slots.get(slot as usize)?.clone()),
            &Some(expected.to_vec()),
        ) {
            return None;
        }
        let (id, tier) = single_bag(expected)?;
        let root = store.canonical(id);
        if store.root_lockout(id, tier).is_some()
            || !unique_carrier(inventory.slots.iter().cloned(), id, tier)
            || stack_bag(&inventory.cursor).is_some_and(|(other, _)| other == id)
            || !no_foreign_carrier(world, Some(player.id()), id)
        {
            return None;
        }
        let view = {
            let views = ACTIVE.try_lock().ok()?;
            admitted_view(
                &store,
                id,
                Owner::capture(player)?,
                views.values().map(|v| v.context),
            )?
        };
        let mut members = inception::held_members(&store, root, &inventory);
        members.retain(|&member| member == root || no_foreign_carrier(world, None, member));
        Some(Self {
            key,
            expected: before,
            store,
            inventory,
            root,
            members,
            view,
        })
    }

    fn ordered(&self, include_nested: bool) -> Vec<u64> {
        inception::ordered(&self.store, self.root, &self.members, include_nested)
    }

    fn item_allowed(
        &self,
        target: u64,
        raw: &[u8],
        insertion: bool,
        native: &moddedmc_api::stacks::ItemStacks,
    ) -> bool {
        filters::processing_allowed(&self.store.bags[&self.root], true, raw, insertion, native)
            && filters::processing_allowed(
                &self.store.bags[&target],
                target != self.root,
                raw,
                insertion,
                native,
            )
    }

    fn commit(&self, world: World<'_>, player: Entity<'_>) -> Option<()> {
        if !transfers::commit(
            world,
            player,
            HOST.get()?,
            self.key,
            Some(&self.expected),
            &self.store,
            &self.inventory,
            &self.inventory.slots,
            None,
            None,
        )? {
            return None;
        }
        if let Some(view) = self.view {
            queue_capability_refresh(world, view);
        }
        Some(())
    }
}

/// Keep world, player and expected stack borrowed inside the provider callback.
unsafe fn with_carrier<R>(
    carrier: *const capability::Carrier,
    f: impl FnOnce(World<'_>, Entity<'_>, Held) -> Option<R>,
) -> Option<R> {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller supplies a live carrier descriptor and handles.
        let carrier = unsafe { carrier.as_ref() }?;
        if carrier.slot > 40
            || carrier.expected.len == 0
            || carrier.expected.len > abi::MAX_STACK_BYTES
            || carrier.expected.ptr.is_null()
        {
            return None;
        }
        let _lock = STORE_LOCK.try_lock().ok()?;
        // SAFETY: the validated descriptor and all borrowed inputs remain live.
        unsafe {
            services::with_borrowed_world(carrier.world, |world| {
                services::with_borrowed_entity(carrier.player, |player| {
                    let held = Held::load(world, player, carrier.slot, carrier.expected.bytes())?;
                    f(world, player, held)
                })
                .flatten()
            })
            .flatten()
        }
    }))
    .ok()
    .flatten()
}

unsafe extern "C" fn fluids(
    carrier: *const capability::Carrier,
    context: *mut c_void,
    visit: fluid_handlers::TankVisit,
) -> bool {
    if !fluids_enabled() {
        return false;
    }
    // SAFETY: the carrier and synchronous output visitor are borrowed by the caller.
    unsafe {
        with_carrier(carrier, |_, _, held| {
            let mut present = false;
            for id in held.ordered(inception::upgrades_enabled()) {
                let bag = held.store.bags.get(&id)?;
                let capacity = tank::capacity(bag, &bag.upgrades);
                for tank in bag
                    .upgrades
                    .iter()
                    .flatten()
                    .filter_map(|raw| tank::Tank::decode(raw))
                {
                    if capacity > 0 && tank.amount <= capacity && tank.components.is_empty() {
                        visit(
                            context,
                            Str::from(tank.fluid.as_deref().unwrap_or_default()),
                            tank.amount,
                            capacity,
                        );
                        present = true;
                    }
                }
            }
            Some(present)
        })
    }
    .unwrap_or(false)
}

unsafe extern "C" fn transfer_fluid(
    carrier: *const capability::Carrier,
    fluid: Str,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    // SAFETY: forward the same synchronous carrier and resource descriptors.
    unsafe { transfer_fluid_resource(carrier, fluid, Str::EMPTY, amount, insert, simulate) }
}

unsafe extern "C" fn fluid_resources(
    carrier: *const capability::Carrier,
    context: *mut c_void,
    visit: capability::FluidVisit,
) -> bool {
    if !fluids_enabled() {
        return false;
    }
    // SAFETY: the carrier and synchronous output visitor are borrowed by the caller.
    unsafe {
        with_carrier(carrier, |_, _, held| {
            let mut present = false;
            for id in held.ordered(inception::upgrades_enabled()) {
                let bag = held.store.bags.get(&id)?;
                let capacity = tank::capacity(bag, &bag.upgrades);
                for tank in bag
                    .upgrades
                    .iter()
                    .flatten()
                    .filter_map(|raw| tank::Tank::decode(raw))
                {
                    if capacity > 0 && tank.amount <= capacity {
                        visit(
                            context,
                            Str::from(tank.fluid.as_deref().unwrap_or_default()),
                            Str::new(&tank.components),
                            tank.amount,
                            capacity,
                        );
                        present = true;
                    }
                }
            }
            Some(present)
        })
    }
    .unwrap_or(false)
}

unsafe extern "C" fn transfer_fluid_resource(
    carrier: *const capability::Carrier,
    fluid: Str,
    components: Str,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    if components.len > capability::MAX_FLUID_COMPONENTS
        || (components.len > 0 && components.ptr.is_null())
    {
        return 0;
    }
    if fluid.len == 0 || fluid.len > 1024 || fluid.ptr.is_null() || amount == 0 || !fluids_enabled()
    {
        return 0;
    }
    // SAFETY: the caller borrows the carrier and fluid ID for this call.
    unsafe {
        with_carrier(carrier, |world, player, mut held| {
            let fluid = std::str::from_utf8(fluid.bytes())
                .ok()
                .filter(|f| storage_config::valid_id(f))?;
            let mut remaining = amount;
            let mut changed = false;
            for id in held.ordered(inception::upgrades_enabled()) {
                let bag = held.store.bags.get_mut(&id)?;
                let before = bag.upgrades.clone();
                remaining -=
                    tank::transfer_resource(bag, fluid, components.bytes(), remaining, insert)?;
                changed |= bag.upgrades != before;
                if remaining == 0 {
                    break;
                }
            }
            if changed && !simulate {
                held.commit(world, player)?;
            }
            Some(amount - remaining)
        })
    }
    .unwrap_or_default()
}

unsafe extern "C" fn energy(
    carrier: *const capability::Carrier,
    out: *mut capability::Energy,
) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: the output and carrier descriptor are borrowed for the call.
    unsafe {
        with_carrier(carrier, |_, _, held| {
            out.write(battery_external::carried_energy(
                &held.store,
                &held.ordered(inception::upgrades_enabled()),
            )?);
            Some(())
        })
    }
    .is_some()
}

unsafe extern "C" fn transfer_energy(
    carrier: *const capability::Carrier,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    if amount == 0 {
        return 0;
    }
    // SAFETY: the carrier descriptor and its handles are borrowed for this call.
    unsafe {
        with_carrier(carrier, |world, player, mut held| {
            let members = held.ordered(inception::upgrades_enabled());
            let moved =
                battery_external::move_carried_energy(&mut held.store, &members, amount, insert)?;
            if moved != 0 && !simulate {
                held.commit(world, player)?;
            }
            Some(moved)
        })
    }
    .unwrap_or_default()
}

unsafe extern "C" fn items(carrier: *const capability::Carrier, sink: abi::Sink) -> bool {
    // SAFETY: the carrier and sink are borrowed for this call.
    unsafe {
        with_carrier(carrier, |_, _, held| {
            let native = &HOST.get()?.stacks;
            let mut offset = 0;
            for id in held.ordered(inception::inventories_enabled()) {
                let bag = held.store.bags.get(&id)?;
                for (slot, raw) in bag.items.iter().enumerate() {
                    if let Some(raw) = raw.as_deref().filter(|raw| {
                        processing::safe_stack(raw) && held.item_allowed(id, raw, false, native)
                    }) {
                        (sink.put)(sink.ctx, offset + slot as u64, Str::new(raw));
                    }
                }
                offset += bag.items.len() as u64;
            }
            Some(())
        })
    }
    .is_some()
}

unsafe extern "C" fn transfer_items(
    carrier: *const capability::Carrier,
    raw: Str,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    if amount == 0 || raw.len == 0 || raw.len > abi::MAX_STACK_BYTES || raw.ptr.is_null() {
        return 0;
    }
    // SAFETY: the carrier and bounded stack are borrowed for the call.
    unsafe {
        with_carrier(carrier, |world, player, mut held| {
            let stack = raw.bytes();
            if !processing::safe_stack(stack) {
                return None;
            }
            let native = &HOST.get()?.stacks;
            let sample = filters::ghost(stack)?;
            let limit = native.info(&sample)?.max_count;
            let mut remaining = amount.min(limit);
            let requested = remaining;
            let mut changed = false;
            for id in held.ordered(inception::inventories_enabled()) {
                if !held.item_allowed(id, stack, insert, native) {
                    continue;
                }
                let bag = held.store.bags.get_mut(&id)?;
                let before = bag.items.clone();
                if insert {
                    remaining = transfers::insert(bag, &sample, remaining, limit, native)?;
                    if bag.items != before {
                        processing::schedule_insert_compaction(bag, &before);
                        processing::automatic_compaction(world, bag);
                    }
                } else {
                    remaining -= transfers::extract(bag, &sample, remaining, native)?;
                    if bag.items != before {
                        processing::schedule_extraction_compaction(world, bag, &before);
                    }
                }
                changed |= bag.items != before;
                if remaining == 0 {
                    break;
                }
            }
            let moved = requested - remaining;
            if moved != 0 && changed && !simulate {
                held.commit(world, player)?;
            }
            Some(moved)
        })
    }
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_carrier_access_requires_the_exact_owned_endpoint() {
        let mut store = Store::default();
        store.bags.insert(1, Bag::new(0));
        let owner = Owner {
            entity: 7,
            uuid: [7; 16],
        };
        let context = Context {
            bag: 1,
            owner,
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        assert!(matches!(admitted_view(&store, 1, owner, []), Some(None)));
        assert!(admitted_view(&store, 1, owner, [context]).is_some_and(|v| v == Some(context)));
        assert!(admitted_view(&store, 1, owner, [context, context]).is_none());
        let stranger = Owner {
            entity: 8,
            uuid: [8; 16],
        };
        assert!(admitted_view(&store, 1, stranger, [context]).is_none());
        // A lower tier cannot claim a higher-tier archive.
        store.bags.insert(1, Bag::new(5));
        assert!(admitted_view(&store, 1, owner, [context]).is_none());
    }
}
