//! Native item input/output for all six placed backpack tiers.

use moddedmc_api::{
    Pos,
    abi::{Str, WorldRef},
    block_output::ArchiveEdit,
    content::{EntitySnapshot, World},
    item_input::{self, HopperTransfer, Offer, OutputQuery, SparseOutput, Take},
    services::{self, fluid_handlers},
};
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let input = item_input::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let blocks = release_machine_owners::BACKPACK_TILE_TYPE_ITEM_PORTS;
    input.register(registry, &blocks, |offer| receive(offer, None))?;
    input.register_hopper_transfer(registry, &blocks, |request| {
        request.dispatch(receive, extract)
    })?;
    // The sparse candidates and paged view expose the actual size, including Inception.
    input.register_sparse_output(
        registry,
        &blocks,
        SparseOutput {
            dense_slots: 1,
            take: |take| extract(take, None),
            candidates,
            page: output_page,
            limit: output_limit,
        },
    )?;
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: FLUIDS is an immutable, permanently allocated provider table.
    unsafe {
        services.publish(
            registry,
            "sophisticated-backpacks:fluid_handlers",
            fluid_handlers::VERSION,
            (&raw const FLUIDS).cast(),
        )
    }
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Connections {
    all_block_connections_disallowed: bool,
    no_connection_blocks: Vec<String>,
}

impl Default for Connections {
    fn default() -> Self {
        Self {
            all_block_connections_disallowed: release_settings::ALL_BLOCK_CONNECTIONS_DISALLOWED,
            no_connection_blocks: crate::release_startup_id_lists::NO_CONNECTION_BLOCKS
                .iter()
                .copied()
                .map(str::to_owned)
                .collect(),
        }
    }
}

static CONNECTIONS: OnceLock<Connections> = OnceLock::new();

// A missing optional file uses released defaults. Invalid or unreadable
// restrictions must not silently enable automation connections.
fn resolve_connections(read: std::io::Result<Vec<u8>>) -> (Connections, bool) {
    let config = match read {
        Ok(data) => serde_json::from_slice::<Connections>(&data)
            .ok()
            .filter(|config| {
                config
                    .no_connection_blocks
                    .iter()
                    .all(|id| storage_config::valid_id(id))
            }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Connections::default()),
        Err(_) => None,
    };
    match config {
        Some(config) => (config, false),
        None => (
            Connections {
                all_block_connections_disallowed: true,
                no_connection_blocks: Vec::new(),
            },
            true,
        ),
    }
}

pub(super) fn configure() {
    let (config, invalid) = resolve_connections(std::fs::read(
        moddedmc_api::data_dir().join("block-connections.json"),
    ));
    if invalid {
        moddedmc_api::warn(
            "Backpacks: invalid or unreadable block-connections.json; connections disabled",
        );
    }
    let _ = CONNECTIONS.set(config);
}

pub(super) fn connects(world: World<'_>, pos: Pos, face: u8) -> bool {
    let Some(&(x, y, z)) = [
        (0, -1, 0),
        (0, 1, 0),
        (0, 0, -1),
        (0, 0, 1),
        (-1, 0, 0),
        (1, 0, 0),
    ]
    .get(usize::from(face)) else {
        return false;
    };
    let Some(config) = CONNECTIONS.get() else {
        return false;
    };
    if config.all_block_connections_disallowed {
        return false;
    }
    if config.no_connection_blocks.is_empty() {
        return true;
    }
    let adjacent = Pos {
        x: pos.x.saturating_add(x),
        y: pos.y.saturating_add(y),
        z: pos.z.saturating_add(z),
    };
    let mut state = [0];
    world.read(&[adjacent], &mut state)
        && content::require()
            .ok()
            .and_then(|content| content.describe_state(state[0]))
            .is_some_and(|name| {
                let name = name.split_once('[').map_or(name.as_str(), |(id, _)| id);
                config.no_connection_blocks.iter().all(|id| id != name)
            })
}

pub(super) fn placed_routes(
    world: World<'_>,
    store: &Store,
    carrier: u64,
    tier: u8,
    enabled: bool,
) -> Vec<u64> {
    inception::placed_routes(store, carrier, tier, enabled, |child, bank| {
        store.idle_upgrade_root(bank) && no_foreign_carrier(world, None, child)
    })
}

struct Backpack {
    expected: Vec<u8>,
    key: Key,
    cell: EntitySnapshot,
    store: Store,
    root: u64,
    members: Vec<u64>,
}

impl Backpack {
    fn load(
        world: World<'_>,
        pos: Pos,
        state: Option<u32>,
        routes: impl FnOnce(&Store, u64, u8) -> Vec<u64>,
    ) -> Option<Self> {
        let key = *KEY.get()?;
        let expected = HOST.get()?.saved.read(&world, key)?;
        let store = Store::decode(&expected)?;
        let dimension = world.dimension_id()?;
        let point = [pos.x, pos.y, pos.z];
        let (&carrier, placement) = store
            .placed
            .iter()
            .find(|(_, p)| p.dimension == dimension && p.position == point)?;
        let (_, tier) = single_bag(&placement.stack)?;
        let cell = placed_transfer::live_carrier_snapshot(world, &store, carrier, tier, point)?;
        let root = store.canonical(carrier);
        if state.is_some_and(|state| cell.state != state) || !store.idle_upgrade_root(root) {
            return None;
        }
        if !no_foreign_carrier(world, None, carrier) {
            return None;
        }
        let members = routes(&store, carrier, tier);
        Some(Self {
            expected,
            key,
            cell,
            store,
            root,
            members,
        })
    }

    fn items(world: World<'_>, pos: Pos, state: u32, face: u8) -> Option<Self> {
        if !connects(world, pos, face) {
            return None;
        }
        Self::load(world, pos, Some(state), |store, carrier, tier| {
            placed_routes(
                world,
                store,
                carrier,
                tier,
                inception::inventories_enabled(),
            )
        })
    }

    fn fluids(world: World<'_>, pos: Pos, face: u8) -> Option<Self> {
        if !connects(world, pos, face) {
            return None;
        }
        Self::load(world, pos, None, |store, carrier, tier| {
            placed_routes(world, store, carrier, tier, inception::upgrades_enabled())
        })
    }

    fn commit(
        &self,
        world: World<'_>,
        pos: Pos,
        hopper: Option<&HopperTransfer<'_>>,
    ) -> Option<()> {
        let bytes = self.store.encode()?;
        let edit = ArchiveEdit {
            key: self.key,
            expected: Some(&self.expected),
            replacement: &bytes,
        };
        if let Some(request) = hopper {
            HOST.get()?.automation.compare_at(
                world,
                request.hopper,
                moddedmc_api::containers::NO_FACE,
                request.hopper_slot,
                request.hopper_state,
                request.expected,
                request.item,
                request.output_slot.is_some(),
                (pos, &self.cell),
                edit,
            )
        } else {
            world.compare_entity_archive(pos, &self.cell, &self.cell.nbt, edit)
        }
        .then_some(())
    }

    fn commit_unchanged(&mut self, request: &HopperTransfer<'_>) -> Option<()> {
        self.store.transfer_revision = self.store.transfer_revision.checked_add(1)?;
        self.commit(request.world, request.position, Some(request))
    }

    fn slots(&self) -> impl Iterator<Item = (u64, usize, &Stack)> {
        self.members.iter().flat_map(|&id| {
            self.store.bags[&id]
                .items
                .iter()
                .enumerate()
                .map(move |(slot, stack)| (id, slot, stack))
        })
    }

    fn allowed(&self, id: u64, raw: &[u8], input: bool) -> bool {
        let Some(host) = HOST.get() else {
            return false;
        };
        filters::processing_allowed(&self.store.bags[&self.root], true, raw, input, &host.stacks)
            && filters::processing_allowed(
                &self.store.bags[&id],
                id != self.root,
                raw,
                input,
                &host.stacks,
            )
    }
}

fn receive(offer: Offer<'_>, hopper: Option<&HopperTransfer<'_>>) -> u32 {
    let accept = || {
        let host = HOST.get()?;
        let item = host.stacks.info(offer.stack)?;
        if item.count != 1 {
            return None;
        }
        let _guard = STORE_LOCK.try_lock().ok()?;
        let mut pack = Backpack::items(offer.world, offer.position, offer.state, offer.face)?;
        for &id in &pack.members {
            if !pack.allowed(id, offer.stack, true) {
                continue;
            }
            let bag = &pack.store.bags[&id];
            let mut trial = bag.clone();
            if transfers::insert(&mut trial, offer.stack, 1, item.max_count, &host.stacks)? != 0 {
                continue;
            }
            if !offer.simulate && trial.items != bag.items {
                processing::schedule_insert_compaction(&mut trial, &bag.items);
                processing::automatic_compaction(offer.world, &mut trial);
                pack.store.bags.insert(id, trial);
                pack.commit(offer.world, offer.position, hopper)?;
            } else if let Some(request) = hopper {
                // A void filter accepted the item without retaining it.
                pack.commit_unchanged(request)?;
            }
            return Some(());
        }
        None
    };
    u32::from(accept().is_some())
}

fn extract(take: Take<'_>, hopper: Option<&HopperTransfer<'_>>) -> Option<Vec<u8>> {
    let host = HOST.get()?;
    let _guard = STORE_LOCK.try_lock().ok()?;
    let mut pack = Backpack::items(take.world, take.position, take.state, take.face)?;
    let (id, slot, raw) = pack.slots().nth(take.slot as usize)?;
    let raw = raw.as_deref()?;
    if tier(&item_id(raw)?).is_some() || !pack.allowed(id, raw, false) {
        return None;
    }
    let item = filters::ghost(raw)?;
    if let Some(expected) = take.expected {
        if stack_count(expected) != Some(1)
            || item_id(expected) != item_id(&item)
            || host.stacks.matches_components(expected, &item, true, true) != Some(true)
        {
            return None;
        }
        let bag = &pack.store.bags[&id];
        if bag.infinity() == 0 {
            let mut trial = transfers::deposit_debit(bag, slot, 1)?;
            processing::schedule_extraction_compaction(take.world, &mut trial, &bag.items);
            pack.store.bags.insert(id, trial);
            pack.commit(take.world, take.position, hopper)?;
        } else if let Some(request) = hopper {
            pack.commit_unchanged(request)?;
        }
    }
    Some(item)
}

fn candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    let Ok(_guard) = STORE_LOCK.try_lock() else {
        return;
    };
    if let Some(pack) = Backpack::items(query.world, query.position, query.state, query.face) {
        for (index, (id, _, raw)) in pack.slots().enumerate() {
            if let Some(raw) = raw
                && item_id(raw).is_some_and(|name| tier(&name).is_none())
                && pack.allowed(id, raw, false)
            {
                emit(index as u32);
            }
        }
    }
}

fn output_page(
    query: OutputQuery<'_>,
    start: u32,
    max: u32,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    let _guard = STORE_LOCK.try_lock().ok()?;
    let pack = Backpack::items(query.world, query.position, query.state, query.face)?;
    let total = pack.slots().count() as u32;
    let start = start.min(total);
    for (offset, (_, _, stack)) in pack
        .slots()
        .skip(start as usize)
        .take(max as usize)
        .enumerate()
    {
        if let Some(raw) = stack {
            emit(start + offset as u32, raw);
        }
    }
    Some(total)
}

fn output_limit(query: OutputQuery<'_>, slot: u32) -> u32 {
    let limit = || {
        let host = HOST.get()?;
        let _guard = STORE_LOCK.try_lock().ok()?;
        let pack = Backpack::items(query.world, query.position, query.state, query.face)?;
        let (id, _, raw) = pack.slots().nth(slot as usize)?;
        let raw = raw.as_deref()?;
        let one = filters::ghost(raw)?;
        let native = host.stacks.info(&one)?.max_count;
        Some(stack_effects::limit(
            &item_id(raw)?,
            native,
            stack_effects::base_limit(&pack.store.bags[&id].upgrades),
        ))
    };
    limit().unwrap_or(64)
}

static FLUIDS: fluid_handlers::ResourceTable = fluid_handlers::ResourceTable {
    base: fluid_handlers::Table {
        size: size_of::<fluid_handlers::ResourceTable>(),
        query: query_fluid,
        transfer: transfer_fluid,
    },
    query_resources,
};

unsafe extern "C" fn query_fluid(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    context: *mut c_void,
    visit: fluid_handlers::TankVisit,
) -> bool {
    query_fluid_tanks(raw, pos, face, |tank, capacity| {
        if !tank.components.is_empty() {
            return false;
        }
        // SAFETY: the host lends the visitor and context for this call.
        unsafe {
            visit(
                context,
                Str::from(tank.fluid.as_deref().unwrap_or_default()),
                tank.amount,
                capacity,
            );
        }
        true
    })
}

unsafe extern "C" fn query_resources(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    context: *mut c_void,
    visit: moddedmc_api::services::item_fluid::Visit,
) -> bool {
    query_fluid_tanks(raw, pos, face, |tank, capacity| {
        // SAFETY: the host lends the visitor and context for this call.
        unsafe {
            visit(
                context,
                Str::from(tank.fluid.as_deref().unwrap_or_default()),
                Str::new(&tank.components),
                tank.amount,
                capacity,
            );
        }
        true
    })
}

fn query_fluid_tanks(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    mut visit: impl FnMut(&tank::Tank, u32) -> bool,
) -> bool {
    let query = || {
        // SAFETY: the host lends the world and visitor for this synchronous callback.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let _guard = STORE_LOCK.try_lock().ok()?;
                let pack = Backpack::fluids(world, pos, face)?;
                let mut present = false;
                for id in pack.members {
                    let bag = &pack.store.bags[&id];
                    let cap = tank::capacity(bag, &bag.upgrades);
                    for tank in bag
                        .upgrades
                        .iter()
                        .flatten()
                        .filter_map(|raw| tank::Tank::decode(raw))
                    {
                        if cap > 0 && tank.amount <= cap {
                            present |= visit(&tank, cap);
                        }
                    }
                }
                Some(present)
            })
            .flatten()
        }
    };
    catch_unwind(AssertUnwindSafe(query))
        .ok()
        .flatten()
        .unwrap_or(false)
}

unsafe extern "C" fn transfer_fluid(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    fluid: Str,
    requested: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    if fluid.len == 0 || fluid.len > 1024 || fluid.ptr.is_null() || requested == 0 {
        return 0;
    }
    let transfer = || {
        // SAFETY: the host lends both the world and the fluid identifier for the call.
        unsafe {
            let fluid = std::str::from_utf8(fluid.bytes()).ok()?;
            if !fluid.contains(':') {
                return None;
            }
            services::with_borrowed_world(raw, |world| {
                let _guard = STORE_LOCK.try_lock().ok()?;
                let mut pack = Backpack::fluids(world, pos, face)?;
                let mut remaining = requested;
                let mut changed = false;
                for &id in &pack.members {
                    let bag = pack.store.bags.get_mut(&id)?;
                    let before = bag.upgrades.clone();
                    remaining -= tank::transfer_bag(bag, fluid, remaining, insert)?;
                    changed |= bag.upgrades != before;
                    if remaining == 0 {
                        break;
                    }
                }
                if !simulate && changed {
                    pack.commit(world, pos, None)?;
                }
                Some(requested - remaining)
            })
            .flatten()
        }
    };
    catch_unwind(AssertUnwindSafe(transfer))
        .ok()
        .flatten()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_valid_connection_settings_keep_released_controls() {
        let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
        let (config, invalid) = resolve_connections(Err(missing));
        assert!(!invalid);
        assert_eq!(
            config.all_block_connections_disallowed,
            release_settings::ALL_BLOCK_CONNECTIONS_DISALLOWED
        );
        assert_eq!(
            config.no_connection_blocks,
            Connections::default().no_connection_blocks
        );

        for all in [false, true] {
            let data = serde_json::json!({
                "allBlockConnectionsDisallowed": all,
                "noConnectionBlocks": ["minecraft:chest", "custom:valid/path"]
            });
            let (config, invalid) = resolve_connections(Ok(data.to_string().into_bytes()));
            assert!(!invalid);
            assert_eq!(config.all_block_connections_disallowed, all);
            assert_eq!(
                config.no_connection_blocks,
                ["minecraft:chest", "custom:valid/path"]
            );
        }
    }

    #[test]
    fn malformed_or_unreadable_connection_settings_disable_all_connections() {
        for data in [
            r#"{"allBlockConnectionsDisallowed":false,"noConnectionBlocks":["chest"]}"#,
            r#"{"allBlockConnectionsDisallowed":false,"noConnectionBlocks":["minecraft:Bad"]}"#,
            r#"{"allBlockConnectionsDisallowed":true,"noConnectionBlocks":"minecraft:chest"}"#,
            r#"{"allBlockConnectionsDisallowed":"false"}"#,
            r#"{"allBlockConnectionsDisallowed":true,"noConnectionBlocks":[}"#,
        ] {
            let (config, invalid) = resolve_connections(Ok(data.as_bytes().to_vec()));
            assert!(invalid, "accepted {data}");
            assert!(config.all_block_connections_disallowed);
        }
        let unreadable = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let (config, invalid) = resolve_connections(Err(unreadable));
        assert!(invalid);
        assert!(config.all_block_connections_disallowed);
    }
}
