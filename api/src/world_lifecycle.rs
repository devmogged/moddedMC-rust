//! Native sleep, night skip and raid notifications.

use std::sync::OnceLock;

pub use crate::abi::{NightSkip, SleepingPlace};
use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World, entities::Entity,
    guard, require_interface,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaidPhase {
    Started,
    Wave,
    Victory,
    Loss,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RaidEvent {
    pub id: i32,
    pub center: Pos,
    pub waves_spawned: i32,
    pub phase: RaidPhase,
}

impl RaidEvent {
    fn decode(event: abi::RaidTransition) -> Option<Self> {
        let phase = match event.phase {
            abi::raid_phase::STARTED => RaidPhase::Started,
            abi::raid_phase::WAVE => RaidPhase::Wave,
            abi::raid_phase::VICTORY => RaidPhase::Victory,
            abi::raid_phase::LOSS => RaidPhase::Loss,
            abi::raid_phase::STOPPED => RaidPhase::Stopped,
            _ => return None,
        };
        Some(Self {
            id: event.id,
            center: event.center,
            waves_spawned: event.waves_spawned,
            phase,
        })
    }
}

pub type SleepObserver = fn(World<'_>, Entity<'_>, Pos, bool);
pub type NightSkipVeto = fn(World<'_>, NightSkip) -> bool;
pub type NightSkipObserver = fn(World<'_>, NightSkip);
pub type RaidObserver = fn(World<'_>, RaidEvent);

#[derive(Clone, Copy, Default)]
pub struct Hooks {
    pub sleep: Option<SleepObserver>,
    pub veto_night_skip: Option<NightSkipVeto>,
    pub night_skipped: Option<NightSkipObserver>,
    pub raid: Option<RaidObserver>,
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct TemporaryBeds(&'static abi::TemporaryBedsV1);

pub fn require_temporary_beds() -> Result<TemporaryBeds, InterfaceUnavailable> {
    // SAFETY: the interface ID and version identify TemporaryBedsV1.
    unsafe { require_interface(abi::TEMPORARY_BEDS, 1) }.map(TemporaryBeds)
}

impl TemporaryBeds {
    /// Recheck both supports, the sleeping space and a possible stand-up position.
    pub fn safe(self, player: &crate::Player<'_>, bed: SleepingPlace) -> bool {
        // SAFETY: player is borrowed for this call and bed is passed by value.
        unsafe { (self.0.safe)(player.raw, bed) }
    }

    /// Attempt normal player sleep without setting a respawn point or exploding.
    /// The mod owns the pairing, break policy and occupied block states.
    pub fn start(self, player: &crate::Player<'_>, bed: SleepingPlace) -> bool {
        // SAFETY: player is borrowed for this call and bed is passed by value.
        unsafe { (self.0.start)(player.raw, bed) }
    }

    /// Whether a player in this world is sleeping at this exact head.
    pub fn occupied(self, world: World<'_>, head: Pos) -> bool {
        // SAFETY: world is borrowed for this call.
        unsafe { (self.0.occupied)(world.raw(), head) }
    }

    /// End player sleep at a removed or unsafe head, even after its block is gone.
    pub fn wake(self, world: World<'_>, head: Pos) -> bool {
        // SAFETY: world is borrowed for this call.
        unsafe { (self.0.wake)(world.raw(), head) }
    }
}

#[derive(Clone, Copy)]
pub struct WorldLifecycle(&'static abi::WorldLifecycleV1);

pub fn require() -> Result<WorldLifecycle, InterfaceUnavailable> {
    // SAFETY: this is the published world_lifecycle v1 table.
    let table = unsafe { require_interface(abi::WORLD_LIFECYCLE, 1) }?;
    crate::content::require()?;
    crate::entities::require()?;
    Ok(WorldLifecycle(table))
}

impl WorldLifecycle {
    pub fn subscribe(
        self,
        registry: &mut Registry<'_>,
        hooks: Hooks,
    ) -> Result<(), RegistrationError> {
        HOOKS
            .set(hooks)
            .map_err(|_| RegistrationError::DuplicateId)?;
        let callbacks = abi::WorldLifecycleCallbacks {
            sleep: hooks.sleep.map(|_| sleep as abi::SleepObserver),
            veto_night_skip: hooks
                .veto_night_skip
                .map(|_| veto_night_skip as abi::NightSkipVeto),
            night_skipped: hooks
                .night_skipped
                .map(|_| night_skipped as abi::NightSkipObserver),
            raid: hooks.raid.map(|_| raid as abi::RaidObserver),
        };
        // SAFETY: the registration handle is live and these callbacks stay loaded.
        RegistrationError::from_code(unsafe { (self.0.subscribe)(registry.reg, callbacks) })
    }
}

unsafe extern "C" fn sleep(world: abi::WorldRef, entity: abi::EntityRef, bed: Pos, sleeping: bool) {
    if let (Some(world), Some(entity), Some(observer)) = (
        World::borrowed(world),
        Entity::borrowed(entity),
        HOOKS.get().and_then(|hooks| hooks.sleep),
    ) {
        guard("sleep observer", (), || {
            observer(world, entity, bed, sleeping)
        });
    }
}

unsafe extern "C" fn veto_night_skip(world: abi::WorldRef, skip: NightSkip) -> bool {
    if let (Some(world), Some(veto)) = (
        World::borrowed(world),
        HOOKS.get().and_then(|hooks| hooks.veto_night_skip),
    ) {
        return guard("night skip veto", false, || veto(world, skip));
    }
    false
}

unsafe extern "C" fn night_skipped(world: abi::WorldRef, skip: NightSkip) {
    if let (Some(world), Some(observer)) = (
        World::borrowed(world),
        HOOKS.get().and_then(|hooks| hooks.night_skipped),
    ) {
        guard("night skip observer", (), || observer(world, skip));
    }
}

unsafe extern "C" fn raid(world: abi::WorldRef, event: abi::RaidTransition) {
    if let (Some(world), Some(event), Some(observer)) = (
        World::borrowed(world),
        RaidEvent::decode(event),
        HOOKS.get().and_then(|hooks| hooks.raid),
    ) {
        guard("raid observer", (), || observer(world, event));
    }
}
