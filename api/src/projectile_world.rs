//! Native dispenser actions and TNT priming.
use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    entities::Entity,
    interaction::Stack,
    player_transactions::StackEdit,
    require_interface, s,
};

#[derive(Clone, Copy)]
pub struct ProjectileWorld(&'static abi::ProjectileWorldV1);

pub fn require() -> Result<ProjectileWorld, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::PROJECTILE_WORLD, 1) }.map(ProjectileWorld)
}

/// A registered content item's dispenser action. The stack is an immutable saved stack.
/// Return zero to fail; otherwise return the exact number consumed. Do not access the
/// firing dispenser's inventory from this callback.
pub trait DispenseBehaviour {
    fn dispense(world: World<'_>, position: Pos, facing: u8, stack: &[u8]) -> u8;
}

impl ProjectileWorld {
    /// Register an action for an item already staged by this mod. Facing uses the
    /// vanilla direction IDs: down, up, north, south, west, east (0 through 5).
    pub fn register_dispense<B: DispenseBehaviour>(
        self,
        registry: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn callback<B: DispenseBehaviour>(
            world: abi::WorldRef,
            position: Pos,
            facing: u8,
            stack: abi::Str,
        ) -> u8 {
            let Some(world) = World::borrowed(world) else {
                return 0;
            };
            // SAFETY: the host borrows the saved stack for this synchronous call.
            crate::guard("dispenser action", 0, || {
                B::dispense(world, position, facing, unsafe { stack.bytes() })
            })
        }
        // SAFETY: the registrar and ID are borrowed for the call; callback is static.
        RegistrationError::from_code(unsafe {
            (self.0.register_dispense)(registry.reg, s(item), callback::<B>)
        })
    }

    /// Replace a loaded TNT block with native primed TNT. Fuse is measured in ticks.
    pub fn prime_tnt(
        self,
        world: World<'_>,
        position: Pos,
        fuse: u32,
        igniter: Option<i32>,
    ) -> bool {
        // SAFETY: the world handle is borrowed from the current callback.
        unsafe { (self.0.prime_tnt)(world.raw(), position, fuse, igniter.unwrap_or(-1)) }
    }

    /// Spawn a leased native projectile with no owner, for dispenser-like sources.
    pub fn spawn_ownerless_controlled(
        self,
        world: World<'_>,
        kind: &str,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> Option<i32> {
        // SAFETY: the world and kind are borrowed for the call.
        let id = unsafe {
            (self.0.spawn_ownerless_controlled)(
                world.raw(),
                s(kind),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        };
        (id >= 0).then_some(id)
    }
}

/// A native controlled projectile with a stable, caller-chosen UUID.
pub struct ControlledSpawn<'a> {
    pub uuid: [u8; 16],
    pub kind: &'a str,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
}

#[derive(Clone, Copy)]
pub struct JournaledLaunch(&'static abi::JournaledProjectileLaunchV1);

pub fn require_journaled_launch() -> Result<JournaledLaunch, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 table.
    unsafe { require_interface(abi::JOURNALED_PROJECTILE_LAUNCH, 1) }.map(JournaledLaunch)
}

impl JournaledLaunch {
    /// Commit an exact staged hand-stack edit and queue a batch of fresh UUIDs.
    /// The projectiles appear asynchronously. Resolve them by UUID and renew
    /// their ordinary controlled leases as soon as they are live.
    pub fn compare_hand(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &mut Stack<'_>,
        edit: StackEdit<'_>,
        shots: &[ControlledSpawn<'_>],
    ) -> bool {
        if !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&shots.len()) {
            return false;
        }
        let shots: Vec<_> = shots
            .iter()
            .map(|shot| abi::ControlledProjectileSpawn {
                uuid: shot.uuid,
                kind: s(shot.kind),
                position: abi::Vec3(shot.position),
                velocity: abi::Vec3(shot.velocity),
            })
            .collect();
        // SAFETY: the two images, descriptors and live handles are borrowed for this call.
        unsafe {
            (self.0.compare_hand)(
                world.raw(),
                player.raw(),
                stack.raw(),
                abi::Str::new(edit.expected),
                abi::Str::new(edit.replacement),
                shots.as_ptr(),
                shots.len(),
            )
        }
    }
}

/// A lease-controlled native projectile that owns its mod state across saves.
pub struct StatefulSpawn<'a> {
    pub kind: &'a str,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub state: &'a [u8],
}

impl StatefulSpawn<'_> {
    fn raw(&self) -> abi::StatefulProjectileSpawn {
        abi::StatefulProjectileSpawn {
            kind: s(self.kind),
            position: abi::Vec3(self.position),
            velocity: abi::Vec3(self.velocity),
            state: abi::Str::new(self.state),
        }
    }
}

#[derive(Clone, Copy)]
pub struct ProjectileState(&'static abi::ProjectileStateV1);

pub fn require_state() -> Result<ProjectileState, InterfaceUnavailable> {
    // SAFETY: this is the published complete version-one table.
    unsafe { require_interface(abi::PROJECTILE_STATE, 1) }.map(ProjectileState)
}

pub trait ResumeProjectile {
    /// Called once on the first native tick after admission or reload, before the lease expires.
    fn resume(world: World<'_>, projectile: Entity<'_>, state: &[u8]);
}

impl ProjectileState {
    pub fn register_resume<B: ResumeProjectile>(
        self,
        reg: &mut Registry<'_>,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn resume<B: ResumeProjectile>(
            world: abi::WorldRef,
            entity: abi::EntityRef,
            state: abi::Str,
        ) {
            let (Some(world), Some(entity)) = (World::borrowed(world), Entity::borrowed(entity))
            else {
                return;
            };
            // SAFETY: the state is borrowed for the synchronous callback.
            crate::guard("resume controlled projectile", (), || {
                B::resume(world, entity, unsafe { state.bytes() })
            });
        }
        // SAFETY: the registrar is borrowed for the call and the callback is static.
        RegistrationError::from_code(unsafe { (self.0.register_resume)(reg.reg, resume::<B>) })
    }

    pub fn spawn(
        self,
        world: World<'_>,
        mod_id: &str,
        owner: Option<i32>,
        shot: &StatefulSpawn<'_>,
    ) -> Option<i32> {
        let shot = shot.raw();
        // SAFETY: the world, ID and descriptor are borrowed for the call.
        let id =
            unsafe { (self.0.spawn)(world.raw(), s(mod_id), owner.unwrap_or(-1), &raw const shot) };
        (id >= 0).then_some(id)
    }

    pub fn set_state(self, projectile: Entity<'_>, state: &[u8]) -> bool {
        // SAFETY: the entity and state are borrowed for the call.
        unsafe { (self.0.set_state)(projectile.raw(), abi::Str::new(state)) }
    }

    pub fn compare_hand(
        self,
        world: World<'_>,
        mod_id: &str,
        player: Entity<'_>,
        stack: &mut Stack<'_>,
        edit: StackEdit<'_>,
        shots: &[StatefulSpawn<'_>],
    ) -> bool {
        if !(1..=abi::MAX_PROJECTILE_BATCH).contains(&shots.len()) {
            return false;
        }
        let shots: Vec<_> = shots.iter().map(StatefulSpawn::raw).collect();
        // SAFETY: all handles, saved images and descriptors are borrowed for the call.
        unsafe {
            (self.0.compare_hand)(
                world.raw(),
                s(mod_id),
                player.raw(),
                stack.raw(),
                abi::Str::new(edit.expected),
                abi::Str::new(edit.replacement),
                shots.as_ptr(),
                shots.len(),
            )
        }
    }
}
