//! Owner-dispatched Create ScrollValueBehaviour settings for add-on blocks.

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World, entities::Entity,
    interaction::UseBlock, services,
};

pub const NAME: &str = "create:value_settings";
pub const VERSION: u32 = 1;
pub const VERSION_2: u32 = 2;

/// The value box is active with a wrench only.
pub const REQUIRE_WRENCH: u32 = 1;

/// Read the setting for a sided value-box interaction.
pub const EDIT: u32 = 0;
/// Read the setting for ClipboardCloneable (not restricted to the value-box hit).
pub const COPY: u32 = 1;

#[repr(C)]
pub struct Context {
    pub size: usize,
    /// Borrowed world handle, valid only during this synchronous call.
    pub world: abi::WorldRef,
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub purpose: u32,
    /// Vanilla face order: down, up, north, south, west, east.
    pub face: u8,
    /// Block-local hit coordinates.
    pub hit: [f32; 3],
}

/// The released ValueSettings row and value, with the selectable range.
/// Two rows denote negative (0) and positive (1) rotation direction.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub row: i32,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub rows: i32,
}

/// A generated ScrollValueBehaviour control. This is Rust-side planning, not part
/// of the service ABI. World access, face/reach checks and payment stay with the owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollBoard {
    pub clipboard_key: &'static str,
    pub default: i32,
    pub requires_wrench: bool,
    signed: bool,
    fixed_board_max: Option<i32>,
}

impl ScrollBoard {
    pub const fn new(
        clipboard_key: &'static str,
        default: i32,
        requires_wrench: bool,
        signed: bool,
        fixed_board_max: Option<i32>,
    ) -> Self {
        Self {
            clipboard_key,
            default,
            requires_wrench,
            signed,
            fixed_board_max,
        }
    }

    /// The original kinetic selector board can display 256 even if the
    /// machine's server config permits only 64. Clipboard copies the raw value.
    pub fn reading(self, raw: i32, owner_max: i32, purpose: u32) -> Option<Reading> {
        if owner_max < i32::from(self.signed) || !matches!(purpose, EDIT | COPY) {
            return None;
        }
        let max = if purpose == EDIT {
            self.fixed_board_max.unwrap_or(owner_max)
        } else {
            owner_max
        };
        let n = if self.signed {
            raw.saturating_abs()
        } else {
            raw
        };
        Some(Reading {
            row: i32::from(self.signed && raw >= 0),
            value: n.clamp(0, max),
            min: 0,
            max,
            step: 1,
            rows: 1 + i32::from(self.signed),
        })
    }

    /// Signed kinetic selectors map zero to magnitude one, ordinary unsigned
    /// scrolls can stop completely. Values pasted across tiers clamp at the destination.
    pub fn selection(self, owner_max: i32, purpose: u32, row: i32, value: i32) -> Option<i32> {
        let r = self.reading(0, owner_max, purpose)?;
        if !(0..r.rows).contains(&row) || (purpose == EDIT && !(0..=r.max).contains(&value)) {
            return None;
        }
        let n = value.clamp(i32::from(self.signed), owner_max);
        Some(if self.signed && row == 0 { -n } else { n })
    }
}

/// The released sided target predicate, evaluated on actual block facing and hit face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueBoxFaces {
    MotorSides,
    Opposite,
    ExceptOpposite,
    AcrossAxis,
    SameAxis,
}

/// A centered sided ValueBoxTransform lowered from the release's voxel
/// offset, facing translations and strict hit radius. Does not read the world
/// or alter the service ABI; the owning block still validates the actual hit,
/// interaction, incarnation and setting write.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValueBoxTarget {
    faces: ValueBoxFaces,
    radial_voxels: f64,
    facing_voxels: f64,
    radius: f64,
}

impl ValueBoxTarget {
    pub const fn new(
        faces: ValueBoxFaces,
        radial_voxels: f64,
        facing_voxels: f64,
        radius: f64,
    ) -> Self {
        Self {
            faces,
            radial_voxels,
            facing_voxels,
            radius,
        }
    }

    pub fn matches(self, facing: u8, face: u8, local_hit: [f32; 3]) -> bool {
        const NORMALS: [[f64; 3]; 6] = [
            [0., -1., 0.],
            [0., 1., 0.],
            [0., 0., -1.],
            [0., 0., 1.],
            [-1., 0., 0.],
            [1., 0., 0.],
        ];
        let Some(facing_normal) = NORMALS.get(usize::from(facing)) else {
            return false;
        };
        let Some(face_normal) = NORMALS.get(usize::from(face)) else {
            return false;
        };
        let active = match self.faces {
            ValueBoxFaces::MotorSides => face / 2 != facing / 2 && face != 0,
            ValueBoxFaces::Opposite => face == facing ^ 1,
            ValueBoxFaces::ExceptOpposite => face != facing ^ 1,
            ValueBoxFaces::AcrossAxis => face / 2 != facing / 2,
            ValueBoxFaces::SameAxis => face / 2 == facing / 2,
        };
        active
            && local_hit
                .into_iter()
                .enumerate()
                .map(|(i, hit)| {
                    let center = 0.5
                        + face_normal[i] * (self.radial_voxels / 16.)
                        + facing_normal[i] * (self.facing_voxels / 16.);
                    (f64::from(hit) - center).powi(2)
                })
                .sum::<f64>()
                < self.radius.powi(2)
    }
}

#[cfg(test)]
mod value_box_target_tests {
    use super::{ValueBoxFaces, ValueBoxTarget};

    #[test]
    fn released_sided_plate_checks_both_the_face_and_strict_distance() {
        let motor = ValueBoxTarget::new(ValueBoxFaces::Opposite, 7.5, 0., 0.25);
        assert!(motor.matches(5, 4, [0., 0.5, 0.5]));
        assert!(!motor.matches(5, 5, [1., 0.5, 0.5]));
        assert!(!motor.matches(5, 4, [0.03125, 0.75, 0.5]));
        assert!(!motor.matches(6, 4, [0., 0.5, 0.5]));

        let plate = ValueBoxTarget::new(ValueBoxFaces::MotorSides, 4.5, -1., 0.25);
        assert!(plate.matches(5, 3, [0.4375, 0.5, 0.78125]));
        assert!(!plate.matches(5, 0, [0.4375, 0.21875, 0.5]));
        assert!(plate.matches(1, 4, [0.21875, 0.4375, 0.5]));
        assert!(!plate.matches(1, 4, [f32::NAN, 0.4375, 0.5]));
    }
}

/// Return false for an inactive behavior, unsupported face/hit, or stale entity.
/// Only EDIT requires the value-box hit test; COPY is the clipboard read.
pub type Read = unsafe extern "C" fn(*const Context, *mut Reading) -> bool;
/// Validate the live state/incarnation and expected reading, then commit the
/// requested row/value through the owning mod's guarded setting update.
/// The owner applies its released clamping, callbacks and state changes.
pub type Write = unsafe extern "C" fn(*const Context, *const Reading, i32, i32) -> bool;

/// Local adapter to the existing V2 read/write ABI. Implementations check the
/// live target and perform their own guarded save and post-commit notifications.
pub trait BoardOwner {
    fn read(world: World<'_>, context: &Context) -> Option<Reading>;
    fn write(
        world: World<'_>,
        context: &Context,
        expected: Reading,
        row: i32,
        value: i32,
    ) -> Option<bool>;
}

/// # Safety
/// The service must lend a live context, world and output for this synchronous call.
pub unsafe extern "C" fn read_board<T: BoardOwner>(ctx: *const Context, out: *mut Reading) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: service lends both pointers for the synchronous callback.
        let Some((ctx, out)) = unsafe { ctx.as_ref() }.zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the service lends the world for the duration of read.
        let Some(value) =
            (unsafe { services::with_borrowed_world(ctx.world, |world| T::read(world, ctx)) })
                .flatten()
        else {
            return false;
        };
        *out = value;
        true
    }))
    .unwrap_or(false)
}

/// # Safety
/// The service must lend a live context, world and expected reading for this synchronous call.
pub unsafe extern "C" fn write_board<T: BoardOwner>(
    ctx: *const Context,
    expected: *const Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: service lends both pointers and the world for this callback.
        let Some((ctx, expected)) = unsafe { ctx.as_ref() }.zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        // SAFETY: the service lends the world for the duration of write.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                T::write(world, ctx, *expected, row, value)
            })
        }
        .flatten()
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, Read, Write) -> i32,
}

/// Version 2 keeps the v1 callback layouts and adds owner-selected input policy.
pub type OpenEmpty =
    unsafe extern "C" fn(abi::WorldRef, abi::EntityRef, Pos, u8, *const [f32; 3]) -> bool;

#[repr(C)]
pub struct TableV2 {
    pub size: usize,
    pub register:
        unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, u32, Read, Write) -> i32,
    pub open_empty: OpenEmpty,
}

#[derive(Clone, Copy)]
pub struct ValueSettingsV2(&'static TableV2);

pub fn require_v2() -> Result<ValueSettingsV2, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION_2 identify the immutable C table below.
    unsafe { services::require(NAME, VERSION_2) }.map(ValueSettingsV2)
}

impl ValueSettingsV2 {
    #[allow(
        clippy::too_many_arguments,
        reason = "Mirrors the stable C registration contract"
    )]
    pub fn register(
        self,
        registration: &mut Registry<'_>,
        block_id: &str,
        clipboard_key: &str,
        label: &str,
        flags: u32,
        read: Read,
        write: Write,
    ) -> Result<(), RegistrationError> {
        // SAFETY: strings and registration are live for the call; callbacks are static.
        RegistrationError::from_code(unsafe {
            (self.0.register)(
                registration.reg,
                abi::Str::from(block_id),
                abi::Str::from(clipboard_key),
                abi::Str::from(label),
                flags,
                read,
                write,
            )
        })
    }

    /// Call from the owning block's useWithoutItem callback. Only main-hand,
    /// non-sneaking, empty-hand interactions are forwarded.
    pub fn open_empty(self, context: &UseBlock<'_>) -> bool {
        if !context.main_hand || context.with_item || context.sneaking || context.stack.count() != 0
        {
            return false;
        }
        let Some(player) = context.player else {
            return false;
        };
        // SAFETY: the handles and coordinates are borrowed for this call only.
        unsafe {
            (self.0.open_empty)(
                context.world.raw(),
                player.raw(),
                context.position,
                context.face,
                &raw const context.hit,
            )
        }
    }
}

/// Borrow the handles received by a version-2 open callback.
/// # Safety
/// Both handles must be live for this synchronous service call only.
pub unsafe fn with_open_context<R>(
    world: abi::WorldRef,
    player: abi::EntityRef,
    call: impl for<'a> FnOnce(World<'a>, Entity<'a>) -> R,
) -> Option<R> {
    Some(call(World::borrowed(world)?, Entity::borrowed(player)?))
}

#[derive(Clone, Copy)]
pub struct ValueSettings(&'static Table);

pub fn require() -> Result<ValueSettings, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable C table below.
    unsafe { services::require(NAME, VERSION) }.map(ValueSettings)
}

impl ValueSettings {
    /// Register one ScrollValueBehaviour per block ID during Mod::register.
    /// `clipboard_key` is the released key, normally Settings or Speed.
    /// Callbacks must not retain either context or output pointers or unwind.
    pub fn register(
        self,
        registration: &mut Registry<'_>,
        block_id: &str,
        clipboard_key: &str,
        label: &str,
        read: Read,
        write: Write,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the strings and registration are live for the call, callbacks are static.
        let result = unsafe {
            (self.0.register)(
                registration.reg,
                abi::Str::from(block_id),
                abi::Str::from(clipboard_key),
                abi::Str::from(label),
                read,
                write,
            )
        };
        RegistrationError::from_code(result)
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    #[test]
    fn source_board_and_machine_limit_are_distinct() {
        let motor = ScrollBoard::new("Speed", 32, false, true, Some(256));
        let reading = motor.reading(-64, 64, EDIT).unwrap();
        assert_eq!(
            (reading.row, reading.value, reading.max, reading.rows),
            (0, 64, 256, 2)
        );
        assert_eq!(motor.selection(64, EDIT, 0, 240), Some(-64));
        assert_eq!(motor.selection(64, EDIT, 0, 0), Some(-1));
        assert_eq!(motor.selection(64, EDIT, 1, 257), None);
        assert_eq!(motor.reading(-192, 512, COPY).unwrap().value, 192);
        assert_eq!(motor.selection(64, COPY, 0, 192), Some(-64));
        assert_eq!(motor.selection(64, COPY, 2, 1), None);
    }

    #[test]
    fn ordinary_scrolls_can_stop_and_owner_signed_limits_are_live() {
        let pump = ScrollBoard::new("Settings", 32, false, false, None);
        assert_eq!(pump.selection(48, EDIT, 0, 0), Some(0));
        assert_eq!(pump.selection(48, EDIT, 1, 0), None);
        assert_eq!(pump.selection(48, COPY, 0, 128), Some(48));
        let tier = ScrollBoard::new("Speed", 16, true, true, None);
        assert_eq!(tier.reading(16, 128, EDIT).unwrap().max, 128);
        assert_eq!(tier.reading(16, 512, EDIT).unwrap().max, 512);
        assert_eq!(tier.selection(0, EDIT, 0, 1), None);
    }
}
