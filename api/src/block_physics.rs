//! Override custom block physics, including native landing damage.
use std::{ptr, sync::OnceLock};

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    block_output::ArchiveEdit, content::World, entities::Entity, guard, s,
};

/// A released single-neighbor placement/survival predicate. Down is 0 and
/// opposite directions are paired (down/up, north/south, west/east).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupportRule {
    BelowNonAir,
    BelowCenter,
    BelowSturdy,
    MountSturdy,
    MountNotReplaceable,
    MountCollision,
}

impl SupportRule {
    /// Read only a loaded neighbor. The supplied state filter classifies air
    /// or replaceability for the two value predicates; other modes use their
    /// exact native geometry operation. Never use the carrier's own shape.
    pub fn check(
        self,
        world: World<'_>,
        pos: Pos,
        toward_support: u8,
        disallowed: impl FnOnce(u32) -> bool,
    ) -> Option<bool> {
        let side = match self {
            Self::BelowNonAir | Self::BelowCenter | Self::BelowSturdy => 0,
            _ => toward_support,
        };
        let (x, y, z) = *[
            (0, -1, 0),
            (0, 1, 0),
            (0, 0, -1),
            (0, 0, 1),
            (-1, 0, 0),
            (1, 0, 0),
        ]
        .get(usize::from(side))?;
        let support = pos.offset(x, y, z);
        match self {
            Self::BelowNonAir | Self::MountNotReplaceable => {
                world.block_state(support).map(|state| !disallowed(state))
            }
            Self::BelowCenter => world.center_support(support, side ^ 1),
            Self::BelowSturdy | Self::MountSturdy => {
                world.block_state(support)?;
                Some(world.face_sturdy(support, side ^ 1))
            }
            Self::MountCollision => world
                .collision_shape(support)
                .map(|shape| !shape.is_empty()),
        }
    }

    /// Shape-based callers decline a value predicate unless they provide its
    /// state classifier explicitly with `check`.
    pub fn check_shape(self, world: World<'_>, pos: Pos, toward_support: u8) -> Option<bool> {
        self.check(world, pos, toward_support, |_| true)
    }
}

type Step = fn(World<'_>, Pos, u32, Entity<'_>, bool);
static STEP: OnceLock<Step> = OnceLock::new();
type Land = fn(World<'_>, Pos, u32, Entity<'_>, f64);
static LAND: OnceLock<Land> = OnceLock::new();

unsafe extern "C" fn landed(
    world: abi::WorldRef,
    pos: Pos,
    state: u32,
    entity: abi::EntityRef,
    distance: f64,
) {
    guard("block landing", (), || {
        if let (Some(world), Some(entity), Some(callback)) =
            (World::borrowed(world), Entity::borrowed(entity), LAND.get())
        {
            callback(world, pos, state, entity, distance);
        }
    });
}

unsafe extern "C" fn stepped(
    world: abi::WorldRef,
    pos: Pos,
    state: u32,
    entity: abi::EntityRef,
    careful: bool,
) {
    guard("block step", (), || {
        if let (Some(world), Some(entity), Some(callback)) =
            (World::borrowed(world), Entity::borrowed(entity), STEP.get())
        {
            callback(world, pos, state, entity, careful);
        }
    });
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PistonConnection {
    #[default]
    Default = 0,
    Connect = 1,
    Deny = 2,
}

pub type PistonConnectionPolicy = fn(u32, u32, u8) -> PistonConnection;
static PISTON_CONNECTION_POLICY: OnceLock<PistonConnectionPolicy> = OnceLock::new();

unsafe extern "C" fn piston_connection_policy(from: u32, to: u32, face: u8) -> u8 {
    crate::guard(
        "piston connections",
        PistonConnection::Default as u8,
        || {
            PISTON_CONNECTION_POLICY
                .get()
                .map_or(PistonConnection::Default, |policy| policy(from, to, face))
                as u8
        },
    )
}

static PISTON_BLOCK_ENTITY_POLICY: OnceLock<fn(u32) -> bool> = OnceLock::new();

unsafe extern "C" fn piston_block_entity_policy(state: u32) -> bool {
    crate::guard("piston block-entity policy", false, || {
        PISTON_BLOCK_ENTITY_POLICY
            .get()
            .is_some_and(|policy| policy(state))
    })
}

/// Mining, blast, sound and map properties, independent of a block's model,
/// collision, block entity, loot table and mining-tag membership.
pub struct MaterialProfile {
    id: &'static str,
    template: &'static str,
    color: Option<&'static str>,
    hardness: f32,
    resistance: f32,
    tool: bool,
    sound: &'static str,
}

impl MaterialProfile {
    pub const fn new(
        id: &'static str,
        template: &'static str,
        color: Option<&'static str>,
        hardness: f32,
        resistance: f32,
        tool: bool,
        sound: &'static str,
    ) -> Self {
        Self {
            id,
            template,
            color,
            hardness,
            resistance,
            tool,
            sound,
        }
    }

    /// Call after the owning port has registered its blocks and their states.
    pub fn register(
        rows: &[Self],
        content: crate::content::Content,
        registry: &mut Registry<'_>,
    ) -> Result<(), RegistrationError> {
        let physics = require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for row in rows {
            content.set_block_material(
                registry,
                row.id,
                &crate::content::BlockMaterial {
                    template: row.template,
                    hardness: Some(row.hardness),
                    map_color: row.color,
                },
            )?;
            physics.set(
                registry,
                row.id,
                row.hardness,
                row.resistance,
                row.tool,
                row.sound,
            )?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct BlockPhysics(InterfacePrefix<abi::BlockPhysicsV1>);

/// Borrowed native actor and cell for a registered stateless falling block.
pub struct StatelessFlight<'a> {
    pub world: World<'a>,
    pub actor: Entity<'a>,
    pub pos: Pos,
    pub carried: u32,
    pub resident: u32,
    pub landed: bool,
}

pub use abi::StatelessFallPlacement;

/// Rules for an owned stateless falling block. Ordinary settlement remains native.
pub trait StatelessFallingBlock {
    fn placement(
        world: World<'_>,
        pos: Pos,
        carried: u32,
        resident: u32,
    ) -> Option<StatelessFallPlacement>;

    /// Return true to consume the actor during flight; after landing this is an observation.
    fn contact(flight: StatelessFlight<'_>) -> bool;
}

unsafe extern "C" fn stateless_placement<B: StatelessFallingBlock>(
    raw: abi::WorldRef,
    pos: Pos,
    carried: u32,
    resident: u32,
    out: *mut StatelessFallPlacement,
) -> bool {
    guard("stateless falling placement", false, || {
        // SAFETY: Host lends synchronous output space and a borrowed world.
        let (Some(world), Some(out)) = (World::borrowed(raw), unsafe { out.as_mut() }) else {
            return false;
        };
        let Some(placement) = B::placement(world, pos, carried, resident) else {
            return false;
        };
        *out = placement;
        true
    })
}

unsafe extern "C" fn stateless_contact<B: StatelessFallingBlock>(
    raw: abi::WorldRef,
    actor: abi::EntityRef,
    pos: Pos,
    carried: u32,
    resident: u32,
    landed: bool,
) -> bool {
    guard("stateless falling contact", false, || {
        let (Some(world), Some(actor)) = (World::borrowed(raw), Entity::borrowed(actor)) else {
            return false;
        };
        B::contact(StatelessFlight {
            world,
            actor,
            pos,
            carried,
            resident,
            landed,
        })
    })
}

#[derive(Clone, Copy)]
pub struct StateLanding(&'static abi::StateLandingV1);

pub fn require_state_landing() -> Result<StateLanding, InterfaceUnavailable> {
    // SAFETY: this is the complete v1 table.
    unsafe { crate::require_interface(abi::STATE_LANDING, 1) }.map(StateLanding)
}

impl StateLanding {
    /// Override one state's fall distance before, and damage after, the safe-fall threshold.
    /// Sneaking suppresses any rebound independently of these scales.
    pub fn set(
        self,
        registry: &mut Registry<'_>,
        state: &str,
        distance: f32,
        damage: f32,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the staged registry and selector are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.set)(registry.reg, s(state), distance, damage)
        })
    }
}

pub fn require() -> Result<BlockPhysics, InterfaceUnavailable> {
    // SAFETY: the original version-one prefix ends before the appended landing field.
    unsafe {
        InterfacePrefix::require(
            abi::BLOCK_PHYSICS,
            1,
            std::mem::offset_of!(abi::BlockPhysicsV1, set_landing_damage_multiplier),
        )
    }
    .map(BlockPhysics)
}

/// A synchronous landing decision for a journaled falling block entity.
pub struct Landing<'a> {
    pub world: World<'a>,
    pub from: Pos,
    pub to: Pos,
    pub state: u32,
    pub nbt: &'a [u8],
    raw: &'a abi::FallingLanding,
}

impl Landing<'_> {
    /// Consume the falling entity and install its block entity. An optional
    /// saved-data CAS from the registering mod commits in the same journal.
    /// A false result leaves the participants available for a later attempt.
    pub fn commit(self, archive: Option<ArchiveEdit<'_>>) -> bool {
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        // SAFETY: the host supplies a live synchronous context and borrows the edit.
        unsafe {
            (self.raw.commit)(
                self.raw.context,
                archive.as_ref().map_or(ptr::null(), ptr::from_ref),
            )
        }
    }
}

type LandingCallback = fn(Landing<'_>);
static LANDING: OnceLock<LandingCallback> = OnceLock::new();

unsafe extern "C" fn landing(raw: *const abi::FallingLanding) {
    guard("falling block landing", (), || {
        // SAFETY: the host lends the landing context and its NBT to this callback.
        let Some(raw) = (unsafe { raw.as_ref() }) else {
            return;
        };
        if let (Some(world), Some(callback)) = (World::borrowed(raw.world), LANDING.get()) {
            callback(Landing {
                world,
                from: raw.from,
                to: raw.to,
                state: raw.state,
                // SAFETY: the host lends the complete NBT for the callback.
                nbt: unsafe { raw.nbt.bytes() },
                raw,
            });
        }
    });
}

/// The native reaction to a piston moving this exact state.
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub enum PistonReaction {
    Normal = 0,
    Destroy = 1,
    Block = 2,
    Ignore = 3,
    PushOnly = 4,
}

/// Each absent value inherits its physical template independently.
#[derive(Clone, Copy, Debug, Default)]
pub struct StatePredicates {
    pub piston: Option<PistonReaction>,
    pub opacity: Option<u8>,
    pub solid: Option<bool>,
    pub conductor: Option<bool>,
    pub solid_render: Option<bool>,
    pub can_occlude: Option<bool>,
}

/// Independent native vanilla sound events, in their respective gameplay roles.
#[derive(Clone, Copy, Debug)]
pub struct SoundProfile<'a> {
    pub break_sound: &'a str,
    pub step_sound: &'a str,
    pub place_sound: &'a str,
    pub hit_sound: &'a str,
    pub fall_sound: &'a str,
    pub volume: f32,
    pub pitch: f32,
}

impl BlockPhysics {
    pub fn require_stateless_falling(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, can_fall_through))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:block_physics.stateless_falling",
                version: 1,
            })
    }

    /// Register native contact and landing behavior for a staged block without block-entity data.
    pub fn set_stateless_falling<B: StatelessFallingBlock>(
        self,
        reg: &mut Registry<'_>,
        block: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_stateless_falling
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table suffix is size checked and the staging registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_stateless_falling).read())(
                reg.reg,
                s(block),
                stateless_placement::<B>,
                stateless_contact::<B>,
            )
        })
    }

    /// Start a fall in the owning tick only if the two observed states are still exact.
    pub fn start_stateless_fall(
        self,
        world: World<'_>,
        pos: Pos,
        state: u32,
        support: u32,
    ) -> bool {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                start_stateless_fall
            ))
            .is_some_and(|table| {
                // SAFETY: the table suffix is size checked and the world is borrowed synchronously.
                unsafe {
                    ((&raw const (*table).start_stateless_fall).read())(
                        world.raw(),
                        pos,
                        state,
                        support,
                    )
                }
            })
    }

    /// Read the native supporting-cell predicate for a loaded, valid state.
    pub fn can_fall_through(self, state: u32) -> bool {
        self.0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, can_fall_through))
            .is_some_and(|table| {
                // SAFETY: the table suffix is size checked and no buffers are borrowed.
                unsafe { ((&raw const (*table).can_fall_through).read())(state) }
            })
    }

    pub fn require_piston_motion(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, piston_motion))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:block_physics.piston_motion",
                version: 1,
            })
    }

    /// A pushed or pulled block at its loaded destination. Progress runs from zero to one.
    pub fn piston_motion(self, world: World<'_>, to: Pos) -> Option<abi::PistonMotion> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, piston_motion))?;
        let mut motion = abi::PistonMotion::default();
        // SAFETY: the checked field borrows the world and fills the stack output synchronously.
        unsafe { ((&raw const (*table).piston_motion).read())(world.raw(), to, &raw mut motion) }
            .then_some(motion)
    }

    pub fn require_land(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, on_land))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    /// Observe native landings on staged blocks without replacing their fall damage calculation.
    pub fn on_land(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        callback: Land,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, on_land))
            .ok_or(RegistrationError::InvalidDefinition)?;
        LAND.set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the field is present and registration and block ID are borrowed.
            RegistrationError::from_code(unsafe {
                ((&raw const (*table).on_land).read())(registry.reg, s(block), landed)
            })?;
        }
        Ok(())
    }

    pub fn require_step(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, on_step))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    pub fn require_piston_connection_policy(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                on_piston_connection_policy
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:block_physics.on_piston_connection_policy",
                version: 1,
            })
    }

    /// Observe native step events on the listed staged blocks with one callback.
    pub fn on_step(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        callback: Step,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, on_step))
            .ok_or(RegistrationError::InvalidDefinition)?;
        STEP.set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the table includes the field and registration borrows last for the call.
            RegistrationError::from_code(unsafe {
                ((&raw const (*table).on_step).read())(registry.reg, s(block), stepped)
            })?;
        }
        Ok(())
    }

    pub fn require_mining_experience(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_mining_experience
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    /// Register an inclusive experience range for an eligible mining drop.
    pub fn set_mining_experience(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        min: u16,
        max: u16,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_mining_experience
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field exists and the registry and ID are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_mining_experience).read())(registry.reg, s(block), min, max)
        })
    }

    /// Set the relation from one state to its neighbor in the given vanilla face direction.
    pub fn on_piston_connection_policy(
        self,
        registry: &mut Registry<'_>,
        policy: PistonConnectionPolicy,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                on_piston_connection_policy
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        PISTON_CONNECTION_POLICY
            .set(policy)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the appended field is size checked and the registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_piston_connection_policy).read())(
                registry.reg,
                piston_connection_policy,
            )
        })
    }

    pub fn require_falling(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, set_falling))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    /// Make a staged block schedule falling checks through the native block tick queue.
    pub fn set_falling(
        self,
        registry: &mut Registry<'_>,
        block: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, set_falling))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field exists and the registry and id are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_falling).read())(registry.reg, s(block))
        })
    }

    pub fn require_falling_with_entity(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_falling_with_entity
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    pub fn require_piston_block_entity_policy(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                on_piston_block_entity_policy
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:block_physics.on_piston_block_entity_policy",
                version: 1,
            })
    }

    /// Register one landing callback for these staged blocks. It may commit
    /// each proposed landing once, with an optional archive replacement.
    /// Disabling new falls still lets actors already in flight land.
    pub fn set_falling_with_entity(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        enabled: bool,
        callback: LandingCallback,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_falling_with_entity
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        LANDING
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the size check admits the appended function, and the ID is borrowed.
            RegistrationError::from_code(unsafe {
                ((&raw const (*table).set_falling_with_entity).read())(
                    registry.reg,
                    s(block),
                    enabled,
                    landing,
                )
            })?;
        }
        Ok(())
    }

    /// Permit block-entity movement after the native piston checks succeed.
    pub fn on_piston_block_entity_policy(
        self,
        registration: &mut Registry<'_>,
        policy: fn(u32) -> bool,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                on_piston_block_entity_policy
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        PISTON_BLOCK_ENTITY_POLICY
            .set(policy)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the appended field is size checked and the registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_piston_block_entity_policy).read())(
                registration.reg,
                piston_block_entity_policy,
            )
        })
    }

    pub fn require_sound_profile(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, set_sound_profile))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    /// Set a sound profile once on a staged block, independently of its physical template.
    pub fn set_sound_profile(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        profile: SoundProfile<'_>,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::BlockPhysicsV1, set_sound_profile))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field exists and all strings are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_sound_profile).read())(
                registry.reg,
                s(block),
                s(profile.break_sound),
                s(profile.step_sound),
                s(profile.place_sound),
                s(profile.hit_sound),
                s(profile.fall_sound),
                profile.volume,
                profile.pitch,
            )
        })
    }

    pub fn set(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        hardness: f32,
        blast_resistance: f32,
        tool_required: bool,
        sound_from: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and both strings live through the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).set).read())(
                registry.reg,
                s(block),
                hardness,
                blast_resistance,
                tool_required,
                s(sound_from),
            )
        })
    }

    pub fn require_landing_bounce(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_landing_bounce
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:block_physics.set_landing_bounce",
                version: 1,
            })
    }

    /// Override vertical rebound for the staged block. Sneaking suppresses rebound.
    pub fn set_landing_bounce(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        living: f64,
        nonliving: f64,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_landing_bounce
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the prefix exists and the registry and block name are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_landing_bounce).read())(
                registry.reg,
                s(block),
                living,
                nonliving,
            )
        })
    }

    pub fn require_landing_damage_multiplier(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_landing_damage_multiplier
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    /// Override the landing damage multiplier for every state of a staged block.
    /// Finite nonnegative values are accepted; 0 prevents damage and 1 is normal damage.
    pub fn set_landing_damage_multiplier(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        multiplier: f32,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_landing_damage_multiplier
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field exists and registration and block ID are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_landing_damage_multiplier).read())(
                registry.reg,
                s(block),
                multiplier,
            )
        })
    }
    pub fn require_state_predicates(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_state_predicates
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    pub fn require_connection_overrides(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_connection_overrides
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::BLOCK_PHYSICS,
                version: 1,
            })
    }

    /// Select and set horizontal connection decisions for panes/bars and walls independently.
    /// Bits 0-3 denote north, south, west, east on the target block. Unselected bits inherit.
    pub fn set_connection_overrides(
        self,
        registry: &mut Registry<'_>,
        state: &str,
        pane_mask: u8,
        pane_values: u8,
        wall_mask: u8,
        wall_values: u8,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_connection_overrides
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the appended field exists and the selector is borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_connection_overrides).read())(
                registry.reg,
                s(state),
                pane_mask,
                pane_values,
                wall_mask,
                wall_values,
            )
        })
    }

    /// Override predicates on one already staged exact state selector.
    pub fn set_state_predicates(
        self,
        registry: &mut Registry<'_>,
        state: &str,
        predicates: StatePredicates,
    ) -> Result<(), RegistrationError> {
        if predicates.opacity.is_some_and(|value| value > 15) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::BlockPhysicsV1,
                set_state_predicates
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let mut mask = 0;
        let mut values = 0;
        for (bit, value) in [
            (1, predicates.solid),
            (2, predicates.conductor),
            (4, predicates.solid_render),
            (8, predicates.can_occlude),
        ] {
            if let Some(enabled) = value {
                mask |= bit;
                if enabled {
                    values |= bit;
                }
            }
        }
        // SAFETY: the appended field exists and the selector is borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).set_state_predicates).read())(
                registry.reg,
                s(state),
                predicates.piston.map_or(255, |p| p as u8),
                predicates.opacity.unwrap_or(255),
                mask,
                values,
            )
        })
    }
}
