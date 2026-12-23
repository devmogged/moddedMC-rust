//! Opt-in native living-death observers and bounded independent drops.
use std::{cell::Cell, ffi::c_void, ptr};

use moddedmc_api::abi::{self, LivingDeathObserver, Reg, Str, code};
use pumpkin_core::{entity::EntityBase, world::World};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_nbt::Nbt;

use crate::native::{self, HookList};

const MAX_DROPS: usize = 64;
static OBSERVERS: HookList<LivingDeathObserver> = HookList::new();

pub static TABLE: abi::LivingDeathV1 = abi::LivingDeathV1 {
    size: size_of::<abi::LivingDeathV1>(),
    subscribe,
};

pub static TABLE_V2: abi::LivingDeathV2 = abi::LivingDeathV2 {
    base: abi::LivingDeathV1 {
        size: size_of::<abi::LivingDeathV2>(),
        subscribe,
    },
    charged_creeper_head,
};

thread_local! {
    static DEATH_VICTIM: Cell<Option<i32>> = const { Cell::new(None) };
}

unsafe extern "C" fn charged_creeper_head(raw: abi::EntityRef, output: abi::Sink) -> bool {
    // SAFETY: the registered observer only lends its current victim reference.
    let Some(victim) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    if DEATH_VICTIM.get() != Some(victim.get_entity().entity_id) || victim.get_mob().is_none() {
        return false;
    }
    if let Some(head) = pumpkin_core::entity::mob::creeper::charged_creeper_head(victim)
        && let Some(saved) = head.to_nbt()
    {
        let bytes = Nbt::from(saved).write_canonical();
        // SAFETY: the bytes are borrowed until the synchronous sink returns.
        unsafe { (output.put)(output.ctx, 0, Str::new(&bytes)) };
    }
    true
}

const unsafe extern "C" fn subscribe(reg: Reg, observer: LivingDeathObserver) -> i32 {
    // SAFETY: registration is live during the mod's register call.
    let stage = unsafe { native::staging(reg) };
    if stage.living_death.is_some() {
        return code::DUPLICATE_ID;
    }
    stage.living_death = Some(observer);
    code::OK
}

pub fn commit(observer: Option<LivingDeathObserver>) {
    if let Some(observer) = observer {
        OBSERVERS.push(observer);
    }
}

pub fn active() -> bool {
    OBSERVERS.has_any()
}

#[derive(Default)]
struct Drops {
    stacks: Vec<ItemStack>,
    invalid: bool,
}

unsafe extern "C" fn put_drop(ctx: *mut c_void, key: u64, value: Str) {
    // SAFETY: ctx is the host's temporary Drops record and the stack bytes
    // are borrowed until this synchronous sink call returns.
    let drops = unsafe { &mut *ctx.cast::<Drops>() };
    if drops.invalid {
        return;
    }
    if drops.stacks.len() >= MAX_DROPS || key != drops.stacks.len() as u64 {
        drops.invalid = true;
        return;
    }
    let Some(stack) = crate::stacks::read_stack(value) else {
        drops.invalid = true;
        return;
    };
    if stack.is_empty() || stack.item_count > stack.get_max_stack_size() {
        drops.invalid = true;
        return;
    }
    drops.stacks.push(stack);
}

pub fn dispatch(
    world: &World,
    victim: &dyn EntityBase,
    direct_id: Option<i32>,
    causing_id: Option<i32>,
    damage_type: Option<&str>,
) {
    let Some(observers) = OBSERVERS.snapshot() else {
        return;
    };
    let direct = direct_id.and_then(|id| world.get_entity_by_id(id));
    let causing = causing_id.and_then(|id| world.get_entity_by_id(id));
    let direct = direct.as_deref();
    let causing = causing.as_deref();
    let direct_ref = direct
        .as_ref()
        .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast());
    let causing_ref = causing
        .as_ref()
        .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast());
    let world_ref = ptr::from_ref(world).cast();
    let victim_ref = ptr::from_ref(&victim).cast();
    let damage = Str::from(damage_type.unwrap_or_default());
    for &observer in observers.iter() {
        let mut drops = Drops::default();
        let sink = abi::Sink {
            ctx: ptr::from_mut(&mut drops).cast(),
            put: put_drop,
        };
        let previous = DEATH_VICTIM.replace(Some(victim.get_entity().entity_id));
        // SAFETY: all handles and the drop sink are borrowed for this call.
        unsafe { observer(world_ref, victim_ref, direct_ref, causing_ref, damage, sink) };
        DEATH_VICTIM.set(previous);
        if drops.invalid {
            tracing::warn!("moddedmc: rejected invalid living-death drop batch");
            continue;
        }
        for stack in drops.stacks {
            victim.get_entity().spawn_at_location(stack);
        }
    }
}
