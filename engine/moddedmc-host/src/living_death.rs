//! Opt-in native living-death observers and bounded independent drops.
use std::{
    ffi::c_void,
    ptr,
    sync::{OnceLock, RwLock},
};

use moddedmc_api::abi::{self, LivingDeathObserver, Reg, Str, code};
use pumpkin_core::{entity::EntityBase, world::World};
use pumpkin_data::item_stack::ItemStack;

use crate::{native, read, write};

const MAX_DROPS: usize = 64;
static OBSERVERS: OnceLock<RwLock<Vec<LivingDeathObserver>>> = OnceLock::new();

pub static TABLE: abi::LivingDeathV1 = abi::LivingDeathV1 {
    size: size_of::<abi::LivingDeathV1>(),
    subscribe,
};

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
        write(OBSERVERS.get_or_init(RwLock::default)).push(observer);
    }
}

pub fn active() -> bool {
    OBSERVERS.get().is_some()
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
    let Some(observers) = OBSERVERS.get() else {
        return;
    };
    // Release the lock before the callback (a native callback may reenter).
    let observers = read(observers).clone();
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
    for observer in observers {
        let mut drops = Drops::default();
        // SAFETY: all handles and the drop sink are borrowed for this call.
        unsafe {
            observer(
                ptr::from_ref(world).cast(),
                ptr::from_ref(&victim).cast(),
                direct_ref,
                causing_ref,
                Str::from(damage_type.unwrap_or_default()),
                abi::Sink {
                    ctx: ptr::from_mut(&mut drops).cast(),
                    put: put_drop,
                },
            )
        };
        if drops.invalid {
            tracing::warn!("moddedmc: rejected invalid living-death drop batch");
            continue;
        }
        for stack in drops.stacks {
            victim.get_entity().spawn_at_location(stack);
        }
    }
}
