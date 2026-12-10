use std::{
    ptr,
    sync::{Arc, RwLock},
};

use moddedmc_api::abi::{self, Reg, SpawnerTickObserver, code};
use pumpkin_core::{block::entities::mob_spawner::install_spawner_tick_observer, world::World};
use pumpkin_util::math::position::BlockPos;

use crate::{native, read, write};

static OBSERVERS: RwLock<Option<Arc<[SpawnerTickObserver]>>> = RwLock::new(None);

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
    let mut observers = write(&OBSERVERS);
    let first = observers.is_none();
    let mut next = observers.as_deref().unwrap_or_default().to_vec();
    next.push(observer);
    *observers = Some(Arc::from(next));
    drop(observers);
    if first {
        install_spawner_tick_observer(tick);
    }
}

fn tick(world: &World, pos: BlockPos) {
    let Some(observers) = read(&OBSERVERS).clone() else {
        return;
    };
    for observer in observers.iter() {
        // SAFETY: the world is borrowed through this synchronous call and the mod stays loaded.
        unsafe { observer(ptr::from_ref(world).cast(), native::pos(pos)) };
    }
}
