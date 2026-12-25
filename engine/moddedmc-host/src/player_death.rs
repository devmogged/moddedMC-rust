use std::{ffi::c_void, ptr};

use moddedmc_api::abi::{self, PlayerRef, Reg, Str, code};
use pumpkin_core::{
    entity::player::{
        Player, PlayerDeathCause, PlayerInventoryDrop, install_player_death_drop_hook,
        install_player_death_with_kept_inventory_hook,
    },
    world::World,
};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::vector3::Vector3;

use crate::{
    menu_checkpoint::transfer::{Edit, Target},
    native, player_transactions, saved_data,
};

#[derive(Clone, Copy)]
pub enum Callback {
    Legacy(abi::PlayerDeathCallback),
    Context(abi::PlayerDeathCauseCallback),
    Combined(abi::PlayerDeathCauseCallback),
    Inventory {
        key: u64,
        plan: abi::DeathInventoryPlan,
        unclaimed: abi::DeathInventoryFallback,
    },
}

static CALLBACKS: native::HookList<(&'static str, Callback)> = native::HookList::new();
static KEPT_INVENTORY_CALLBACKS: native::HookList<abi::PlayerDeathWithKeptInventoryCallback> =
    native::HookList::new();

pub static PLAYER_DEATH: abi::PlayerDeathV1Context = abi::PlayerDeathV1Context {
    base: abi::PlayerDeathV1 {
        size: size_of::<abi::PlayerDeathV1Context>(),
        on_drops,
    },
    on_drops_with_context,
};

pub static DEATH_INVENTORIES: abi::DeathInventoriesV1 = abi::DeathInventoriesV1 {
    size: size_of::<abi::DeathInventoriesV1>(),
    provide,
    on_drops: on_combined,
};

unsafe extern "C" fn provide(
    reg: Reg,
    key: u64,
    plan: abi::DeathInventoryPlan,
    unclaimed: abi::DeathInventoryFallback,
) -> i32 {
    // SAFETY: this is the live registrar for the provider.
    unsafe {
        stage(
            reg,
            Callback::Inventory {
                key,
                plan,
                unclaimed,
            },
        )
    }
}

unsafe extern "C" fn on_combined(reg: Reg, callback: abi::PlayerDeathCauseCallback) -> i32 {
    // SAFETY: the live registrar and callback belong to the requesting mod.
    unsafe { stage(reg, Callback::Combined(callback)) }
}

pub static PLAYER_DEATH_WITH_KEPT_INVENTORY: abi::PlayerDeathWithKeptInventoryV1 =
    abi::PlayerDeathWithKeptInventoryV1 {
        size: size_of::<abi::PlayerDeathWithKeptInventoryV1>(),
        observe: stage_kept_inventory,
    };

unsafe extern "C" fn stage_kept_inventory(
    reg: Reg,
    callback: abi::PlayerDeathWithKeptInventoryCallback,
) -> i32 {
    // SAFETY: the handle belongs to this mod's live registration.
    let stage = unsafe { native::staging(reg) };
    if stage.player_death_with_kept_inventory.is_some() {
        return code::DUPLICATE_ID;
    }
    stage.player_death_with_kept_inventory = Some(callback);
    code::OK
}

pub fn register_kept_inventory(callback: Option<abi::PlayerDeathWithKeptInventoryCallback>) {
    let Some(callback) = callback else {
        return;
    };
    if !KEPT_INVENTORY_CALLBACKS.push_if_installed(callback, || {
        install_player_death_with_kept_inventory_hook(dispatch_kept_inventory)
    }) {
        tracing::error!("moddedmc: player death with kept inventory hook is already installed");
    }
}

fn damage_type_name(world: &World, cause: PlayerDeathCause) -> String {
    world.server.upgrade().map_or_else(
        || pumpkin_data::data_component_impl::IDSetContent::to_string(&cause.damage_type),
        |server| crate::mob_ai::damage_type_name(&server, &cause.damage_type),
    )
}

fn dispatch_kept_inventory(
    player: &Player,
    world: &World,
    position: Vector3<f64>,
    cause: PlayerDeathCause,
) {
    let Some(callbacks) = KEPT_INVENTORY_CALLBACKS.snapshot() else {
        return;
    };
    let damage_type = damage_type_name(world, cause);
    let causing_player = cause.causing_player.map(|uuid| *uuid.as_bytes());
    let context = abi::PlayerDeathWithKeptInventoryContext {
        world: ptr::from_ref(world).cast(),
        player: PlayerRef(ptr::from_ref(player).cast()),
        player_uuid: *player.gameprofile.id.as_bytes(),
        position: [position.x, position.y, position.z],
        causing_player_uuid: causing_player.as_ref().map_or(ptr::null(), ptr::from_ref),
        damage_type: Str::from(damage_type.as_str()),
    };
    for &callback in callbacks.iter() {
        // SAFETY: the context and all borrowed fields are live for the callback.
        unsafe { callback(&raw const context) };
    }
}

unsafe extern "C" fn on_drops(reg: Reg, callback: abi::PlayerDeathCallback) -> i32 {
    // SAFETY: forwarded from the registration entry point.
    unsafe { stage(reg, Callback::Legacy(callback)) }
}

unsafe extern "C" fn on_drops_with_context(
    reg: Reg,
    callback: abi::PlayerDeathCauseCallback,
) -> i32 {
    // SAFETY: forwarded from the registration entry point.
    unsafe { stage(reg, Callback::Context(callback)) }
}

const unsafe fn stage(reg: Reg, callback: Callback) -> i32 {
    // SAFETY: the handle belongs to the mod's live registration.
    let stage = unsafe { native::staging(reg) };
    if stage.player_death.is_some() {
        return code::DUPLICATE_ID;
    }
    stage.player_death = Some(callback);
    code::OK
}

pub fn register(owner: &'static str, callback: Option<Callback>) {
    let Some(callback) = callback else { return };
    if !CALLBACKS.push_if_installed((owner, callback), || {
        install_player_death_drop_hook(dispatch)
    }) {
        tracing::error!("moddedmc: player death drop hook is already installed");
    }
}

struct Claim<'a> {
    player: &'a Player,
    world: &'a World,
    drops: &'a [PlayerInventoryDrop],
    inventories: &'a [Edit],
    owner: &'static str,
    committed: bool,
}

unsafe extern "C" fn claim(transaction: *mut c_void, key: u64, value: Str) -> bool {
    // SAFETY: this opaque handle borrows the current callback's claim.
    let Some(transaction) = (unsafe { transaction.cast::<Claim<'_>>().as_mut() }) else {
        return false;
    };
    if transaction.committed
        || (transaction.drops.is_empty() && transaction.inventories.is_empty())
        || value.len > abi::MAX_SAVED_DATA_BYTES
        || (value.len != 0 && value.ptr.is_null())
    {
        return false;
    }
    let Some((key, expected)) =
        saved_data::owned_archive_image(transaction.world, transaction.owner, key)
    else {
        return false;
    };
    // SAFETY: the bounded record is borrowed for this synchronous call.
    let replacement = unsafe { value.bytes() }.to_vec();
    transaction.committed = player_transactions::commit_death_claim(
        transaction.world,
        transaction.player,
        transaction.drops,
        transaction.inventories,
        key,
        expected,
        replacement,
    )
    .is_some();
    transaction.committed
}

#[derive(Default)]
struct Offer {
    replacement: Option<Vec<u8>>,
    stacks: Vec<Vec<u8>>,
}

unsafe extern "C" fn receive_inventory(
    ctx: *mut c_void,
    replacement: Str,
    stacks: *const Str,
    count: usize,
) {
    // SAFETY: the host supplies this exclusive output for the synchronous plan.
    let offer = unsafe { &mut *ctx.cast::<Offer>() };
    if offer.replacement.is_some()
        || !(1..=abi::MAX_ADDITIONAL_DEATH_DROPS).contains(&count)
        || stacks.is_null()
        || replacement.len > abi::MAX_SAVED_DATA_BYTES
        || (replacement.len != 0 && replacement.ptr.is_null())
    {
        return;
    }
    // SAFETY: the provider lends this bounded slice and its stack bytes.
    let stacks = unsafe { std::slice::from_raw_parts(stacks, count) };
    let mut bytes = 0;
    for &stack in stacks {
        if crate::stacks::read_exact_stack(stack).is_none_or(|s| s.is_empty()) {
            return;
        }
        bytes += stack.len;
        if bytes > abi::MAX_SAVED_DATA_BYTES {
            return;
        }
    }
    // SAFETY: all images were length checked and are copied before returning.
    unsafe {
        offer.replacement = Some(replacement.bytes().to_vec());
        offer.stacks = stacks.iter().map(|stack| stack.bytes().to_vec()).collect();
    }
}

#[derive(Default)]
struct Inventories {
    edits: Vec<Edit>,
    stacks: Vec<Vec<u8>>,
    owners: Vec<&'static str>,
}

impl Inventories {
    fn collect(world: &World, player: &[u8; 16], callbacks: &[(&'static str, Callback)]) -> Self {
        let mut result = Self::default();
        if !callbacks
            .iter()
            .any(|(_, cb)| matches!(cb, Callback::Combined(_)))
        {
            return result;
        }
        let mut remaining_images = abi::MAX_SAVED_DATA_BYTES;
        let mut remaining_drops = abi::MAX_SAVED_DATA_BYTES;
        for &(owner, callback) in callbacks {
            let Callback::Inventory { key, plan, .. } = callback else {
                continue;
            };
            let Some((name, Some(before))) = saved_data::owned_archive_image(world, owner, key)
            else {
                continue;
            };
            let mut offer = Offer::default();
            let ctx = (&raw mut offer).cast();
            // SAFETY: the UUID, preimage and exclusive output live for this call.
            unsafe { plan(player, Str::new(&before), ctx, receive_inventory) };
            let Some(after) = offer.replacement else {
                continue;
            };
            let images = before.len() + after.len();
            let drops = offer.stacks.iter().map(Vec::len).sum::<usize>();
            if before == after
                || images > remaining_images
                || drops > remaining_drops
                || result.stacks.len() + offer.stacks.len() > abi::MAX_ADDITIONAL_DEATH_DROPS
            {
                continue;
            }
            remaining_images -= images;
            remaining_drops -= drops;
            result.edits.push(Edit {
                target: Target::Archive(name),
                before: Some(before),
                after: Some(after),
            });
            result.stacks.extend(offer.stacks);
            result.owners.push(owner);
        }
        result
    }
}

fn dispatch(
    player: &Player,
    world: &World,
    position: Vector3<f64>,
    cause: PlayerDeathCause,
    drops: &[PlayerInventoryDrop],
) -> bool {
    let Some(callbacks) = CALLBACKS.snapshot() else {
        return false;
    };

    let Some(saved): Option<Vec<_>> = drops
        .iter()
        .map(|drop| {
            drop.stack
                .to_nbt()
                .map(|stack| Nbt::from(stack).write_canonical())
        })
        .collect()
    else {
        return false;
    };
    let mut entries: Vec<_> = drops
        .iter()
        .zip(&saved)
        .map(|(drop, stack)| abi::PlayerDeathStack {
            slot: drop.slot,
            stack: Str::new(stack),
        })
        .collect();
    let uuid = player.gameprofile.id.as_bytes();
    let inventories = Inventories::collect(world, uuid, &callbacks);
    entries.extend(inventories.stacks.iter().enumerate().map(|(index, stack)| {
        abi::PlayerDeathStack {
            slot: abi::FIRST_ADDITIONAL_DEATH_SLOT + index as u32,
            stack: Str::new(stack),
        }
    }));
    let damage_type = damage_type_name(world, cause);
    let causing_player = cause.causing_player.map(|uuid| *uuid.as_bytes());
    let raw_world = ptr::from_ref(world).cast();
    let mut combined = false;
    let claimed = callbacks.iter().copied().any(|(owner, callback)| {
        if drops.is_empty() && matches!(callback, Callback::Legacy(_)) {
            return false;
        }
        let include = matches!(callback, Callback::Combined(_));
        let mut transaction = Claim {
            player,
            world,
            drops,
            inventories: if include { &inventories.edits } else { &[] },
            owner,
            committed: false,
        };
        let context = abi::PlayerDeathContext {
            world: raw_world,
            player: PlayerRef(ptr::from_ref(player).cast()),
            player_uuid: *player.gameprofile.id.as_bytes(),
            position: [position.x, position.y, position.z],
            drops: entries.as_ptr(),
            count: if include { entries.len() } else { drops.len() },
            transaction: (&raw mut transaction).cast(),
            claim,
        };
        match callback {
            Callback::Legacy(callback) => {
                // SAFETY: the world, player, transaction and saved stacks are live for this call.
                unsafe { callback(&raw const context) };
            }
            Callback::Inventory { .. } => return false,
            Callback::Context(callback) | Callback::Combined(callback) => {
                let extended = abi::PlayerDeathContextWithCause {
                    base: context,
                    causing_player_uuid: causing_player.as_ref().map_or(ptr::null(), ptr::from_ref),
                    damage_type: Str::from(damage_type.as_str()),
                };
                // SAFETY: the base and added attribution values are borrowed for this call.
                unsafe { callback(&raw const extended) };
            }
        }
        combined = include && transaction.committed;
        transaction.committed
    });
    // Legacy recipients only claim the player's own slots. Settle independent
    // inventories once, even when an earlier recipient stopped dispatch.
    for &(owner, callback) in callbacks.iter() {
        if let Callback::Inventory { unclaimed, .. } = callback
            && !(combined && inventories.owners.contains(&owner))
        {
            // SAFETY: the world and UUID are live for this callback.
            unsafe {
                unclaimed(
                    raw_world,
                    uuid,
                    abi::Vec3([position.x, position.y, position.z]),
                );
            }
        }
    }
    claimed
}
