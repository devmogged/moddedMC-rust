use std::ptr;

use moddedmc_api::abi::{self, Reg, SpawnerTickObserver, code};
use pumpkin_core::{block::entities::mob_spawner::install_spawner_tick_observer, world::World};
use pumpkin_util::math::position::BlockPos;

use crate::native::{self, HookList};

static OBSERVERS: HookList<SpawnerTickObserver> = HookList::new();

pub static TABLE: abi::SpawnerTicksV1 = abi::SpawnerTicksV1 {
    size: size_of::<abi::SpawnerTicksV1>(),
    subscribe,
};

const unsafe extern "C" fn subscribe(reg: Reg, observer: SpawnerTickObserver) -> i32 {
    // SAFETY: registration is live during the mod's register call.
    let stage = unsafe { native::staging(reg) };
    if stage.spawner_tick.is_some() {
        return code::DUPLICATE_ID;
    }
    stage.spawner_tick = Some(observer);
    code::OK
}

pub fn commit(observer: Option<SpawnerTickObserver>) {
    let Some(observer) = observer else { return };
    if OBSERVERS.push(observer) {
        install_spawner_tick_observer(tick);
    }
}

fn tick(world: &World, pos: BlockPos) {
    let Some(observers) = OBSERVERS.snapshot() else {
        return;
    };
    for observer in observers.iter() {
        // SAFETY: the world is borrowed through this synchronous call and the mod stays loaded.
        unsafe { observer(ptr::from_ref(world).cast(), native::pos(pos)) };
    }
}
