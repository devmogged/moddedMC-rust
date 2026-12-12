use std::ptr;

use moddedmc_api::abi::{
    self, NightSkip, RaidTransition, WorldLifecycleCallbacks, code, raid_phase,
};
use pumpkin_core::{
    entity::EntityBase,
    world::{
        World,
        raid::{self, RaidEvent, RaidPhase, RaidStatus},
        sleep,
    },
};
use pumpkin_util::math::position::BlockPos;

use crate::native::{self, HookList};

pub static LIFECYCLE: abi::WorldLifecycleV1 = abi::WorldLifecycleV1 {
    size: size_of::<abi::WorldLifecycleV1>(),
    subscribe,
};

static CALLBACKS: HookList<WorldLifecycleCallbacks> = HookList::new();

const unsafe extern "C" fn subscribe(reg: abi::Reg, callbacks: WorldLifecycleCallbacks) -> i32 {
    // SAFETY: registration is borrowed during the mod's register call.
    let staging = unsafe { native::staging(reg) };
    if staging.world_lifecycle.is_some() {
        return code::DUPLICATE_ID;
    }
    staging.world_lifecycle = Some(callbacks);
    code::OK
}

pub fn commit(callbacks: Option<WorldLifecycleCallbacks>) {
    let Some(callbacks) = callbacks else {
        return;
    };
    CALLBACKS.push(callbacks);
    if callbacks.sleep.is_some() {
        sleep::install_sleep_observer(sleep_changed);
    }
    if callbacks.veto_night_skip.is_some() {
        sleep::install_night_skip_veto(veto_night_skip);
    }
    if callbacks.night_skipped.is_some() {
        sleep::install_night_skip_observer(night_skipped);
    }
    if callbacks.raid.is_some() {
        raid::install_raid_observer(raid_changed);
    }
}

fn sleep_changed(world: &World, sleeper: &dyn EntityBase, bed: BlockPos, sleeping: bool) {
    let Some(callbacks) = CALLBACKS.snapshot() else {
        return;
    };
    for observer in callbacks.iter().filter_map(|hooks| hooks.sleep) {
        // SAFETY: the world and entity are borrowed for the call, and the mod stays loaded.
        unsafe {
            observer(
                ptr::from_ref(world).cast(),
                ptr::from_ref(&sleeper).cast(),
                native::pos(bed),
                sleeping,
            );
        }
    }
}

fn veto_night_skip(world: &World, from: i64, to: i64) -> bool {
    let Some(callbacks) = CALLBACKS.snapshot() else {
        return false;
    };
    let mut vetoed = false;
    for veto in callbacks.iter().filter_map(|hooks| hooks.veto_night_skip) {
        // SAFETY: the world is borrowed for the call and the mod stays loaded.
        vetoed |= unsafe { veto(ptr::from_ref(world).cast(), NightSkip { from, to }) };
    }
    vetoed
}

fn night_skipped(world: &World, from: i64, to: i64) {
    let Some(callbacks) = CALLBACKS.snapshot() else {
        return;
    };
    for observer in callbacks.iter().filter_map(|hooks| hooks.night_skipped) {
        // SAFETY: the world is borrowed for the call and the mod stays loaded.
        unsafe {
            observer(ptr::from_ref(world).cast(), NightSkip { from, to });
        }
    }
}

fn raid_changed(world: &World, event: RaidEvent) {
    let phase = match event.phase {
        RaidPhase::Started => raid_phase::STARTED,
        RaidPhase::Wave => raid_phase::WAVE,
        RaidPhase::Ended(RaidStatus::Victory) => raid_phase::VICTORY,
        RaidPhase::Ended(RaidStatus::Loss) => raid_phase::LOSS,
        RaidPhase::Ended(RaidStatus::Stopped) => raid_phase::STOPPED,
        RaidPhase::Ended(RaidStatus::Ongoing) => return,
    };
    let transition = RaidTransition {
        id: event.id,
        center: native::pos(event.center),
        waves_spawned: event.waves_spawned,
        phase,
    };
    let Some(callbacks) = CALLBACKS.snapshot() else {
        return;
    };
    for observer in callbacks.iter().filter_map(|hooks| hooks.raid) {
        // SAFETY: the world is borrowed for the call and the mod stays loaded.
        unsafe {
            observer(ptr::from_ref(world).cast(), transition);
        }
    }
}
